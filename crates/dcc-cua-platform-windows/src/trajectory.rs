//! Smooth pointer trajectory, cubic Hermite stroke interpolation,
//! high-resolution waitable-timer pacing, and human-cadence keyboard scheduling.
//!
//! All curve & timing math is pure and cross-platform unit-testable:
//! - Logarithmic pointer flight duration:
//!   `d_eff = 600 * ln(1 + d / 100) / ln(7)`
//! - Critically-damped approach easing (`omega = 7`):
//!   `f(u) = (1 - (1 + 7u) * exp(-7u)) / 0.9927049442755639`
//! - Clamped Catmull-Rom / cubic Hermite subdivision for multi-point strokes
//!   (overshoot-safe tangents + arc-length parameterization).

use serde::{Deserialize, Serialize};
use std::time::{Duration, Instant};

const CRITICALLY_DAMPED_OMEGA: f64 = 7.0;
const CRITICALLY_DAMPED_NORM: f64 = 0.992_704_944_275_563_9; // 1 - 8 * e^-7
const LOG_DISTANCE_SCALE: f64 = 600.0;
const LOG_DISTANCE_KNEE: f64 = 100.0;
const LOG_DISTANCE_BASE: f64 = 1.945_910_149_055_313_2; // ln(7)

/// Pointer flight speed preset controlling hover/approach motion before clicks
/// and gesture smoothness.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PointerPacing {
    /// Zero approach flight (direct teleport before press); drags still use
    /// smooth eased interpolation.
    Instant,
    /// Snappy high-throughput approach (`20..=55 ms`), ideal for real-time games
    /// and interactive arenas while remaining visibly smooth on 60fps overlays.
    #[default]
    Fast,
    /// Natural Skydive-balanced approach (`5200 pt/s`, `45..=170 ms`).
    Balanced,
    /// Deliberate showcase/teaching approach (`2600 pt/s`, `90..=340 ms`).
    Deliberate,
}

impl PointerPacing {
    /// Parse a pacing name from strings/env/JSON (`instant`, `fast`, `balanced`, `deliberate`).
    #[must_use]
    pub fn parse(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "instant" | "none" | "raw" => Self::Instant,
            "balanced" | "normal" => Self::Balanced,
            "deliberate" | "slow" | "showcase" => Self::Deliberate,
            _ => Self::Fast,
        }
    }

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Instant => "instant",
            Self::Fast => "fast",
            Self::Balanced => "balanced",
            Self::Deliberate => "deliberate",
        }
    }
}

/// Human-like keyboard timing cadence for key presses, chords, and typed text.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum KeyboardCadence {
    /// Minimal 0-2 ms spacing for batch automation.
    Instant,
    /// Crisp interactive typing (`8 ms` hold, `6 ms` gap).
    #[default]
    Fast,
    /// Natural desktop typing (`18 ms` hold, `14 ms` gap).
    Balanced,
    /// Showcase typing (`32 ms` hold, `26 ms` gap).
    Deliberate,
}

impl KeyboardCadence {
    #[must_use]
    pub fn parse(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "instant" | "none" => Self::Instant,
            "balanced" | "normal" => Self::Balanced,
            "deliberate" | "slow" => Self::Deliberate,
            _ => Self::Fast,
        }
    }

    #[must_use]
    pub const fn key_hold_ms(self) -> u64 {
        match self {
            Self::Instant => 0,
            Self::Fast => 8,
            Self::Balanced => 18,
            Self::Deliberate => 32,
        }
    }

    #[must_use]
    pub const fn inter_key_ms(self) -> u64 {
        match self {
            Self::Instant => 0,
            Self::Fast => 6,
            Self::Balanced => 14,
            Self::Deliberate => 26,
        }
    }

    #[must_use]
    pub const fn modifier_settle_ms(self) -> u64 {
        match self {
            Self::Instant => 2,
            Self::Fast => 8,
            Self::Balanced => 12,
            Self::Deliberate => 20,
        }
    }
}

/// Lifecycle phase emitted to live overlay consumers (such as GuideKit) during
/// pointer and keyboard execution.
#[repr(u32)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TrajectoryPhase {
    Approach = 0,
    PressDown = 1,
    DragMove = 2,
    ReleaseUp = 3,
    Hover = 4,
    Scroll = 5,
    KeyPress = 6,
}

/// Real-time telemetry sample emitted at each pointer/gesture waypoint so
/// companion GPU overlays (GuideKit) stay frame-locked with injected input.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrajectoryEvent {
    /// Physical virtual-screen X coordinate.
    pub x: i32,
    /// Physical virtual-screen Y coordinate.
    pub y: i32,
    /// Current gesture phase.
    pub phase: TrajectoryPhase,
    /// Non-zero while a primary/drag mouse button is physically held down.
    pub button_down: u8,
    /// Elapsed milliseconds since gesture start.
    pub elapsed_ms: u64,
}

/// One scheduled physical-pixel waypoint `(x, y)` at `offset_ms` from gesture start.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ScheduledPoint {
    pub x: i32,
    pub y: i32,
    pub offset_ms: u64,
}

/// Critically-damped unit step response (`omega = 7`) normalized to `[0, 1]`.
/// Fast initial acceleration followed by smooth zero-overshoot deceleration.
#[must_use]
pub fn critically_damped_ease(u: f64) -> f64 {
    if u <= 0.0 {
        return 0.0;
    }
    if u >= 1.0 {
        return 1.0;
    }
    let w = CRITICALLY_DAMPED_OMEGA * u;
    ((1.0 - (1.0 + w) * (-w).exp()) / CRITICALLY_DAMPED_NORM).clamp(0.0, 1.0)
}

/// Logarithmic effective flight distance `d_eff = 600 * ln(1 + d / 100) / ln(7)`.
#[must_use]
pub fn effective_flight_distance(distance_px: f64) -> f64 {
    if !distance_px.is_finite() || distance_px <= 0.0 {
        return 0.0;
    }
    LOG_DISTANCE_SCALE * (1.0 + distance_px / LOG_DISTANCE_KNEE).ln() / LOG_DISTANCE_BASE
}

/// Compute smooth approach flight duration in milliseconds for `distance_px`.
#[must_use]
pub fn flight_duration_ms(distance_px: f64, pacing: PointerPacing) -> u64 {
    if !distance_px.is_finite() || distance_px < 4.0 {
        return 0;
    }
    let d_eff = effective_flight_distance(distance_px);
    match pacing {
        PointerPacing::Instant => 0,
        PointerPacing::Fast => {
            let ms = (d_eff / 13.0).round() as u64;
            ms.clamp(20, 55)
        }
        PointerPacing::Balanced => {
            // 5200 pt/s -> 5.2 px/ms
            let ms = (d_eff / 5.2).round() as u64;
            ms.clamp(45, 175)
        }
        PointerPacing::Deliberate => {
            // 2600 pt/s -> 2.6 px/ms
            let ms = (d_eff / 2.6).round() as u64;
            ms.clamp(90, 340)
        }
    }
}

/// Generate a critically-damped pointer approach flight from `from` to `to`
/// sampled at `hz` (typically 120 Hz). Always ends at the exact `(to.0, to.1)`.
#[must_use]
pub fn sample_approach_flight(
    from: (i32, i32),
    to: (i32, i32),
    pacing: PointerPacing,
    hz: u32,
) -> Vec<ScheduledPoint> {
    let dx = f64::from(to.0 - from.0);
    let dy = f64::from(to.1 - from.1);
    let dist = dx.hypot(dy);
    let duration_ms = flight_duration_ms(dist, pacing);
    if duration_ms == 0 {
        return vec![ScheduledPoint {
            x: to.0,
            y: to.1,
            offset_ms: 0,
        }];
    }
    let hz = hz.clamp(30, 240) as f64;
    let steps = ((duration_ms as f64 / 1000.0) * hz).ceil().clamp(3.0, 48.0) as usize;
    let mut out = Vec::with_capacity(steps);
    for i in 1..=steps {
        let u = i as f64 / steps as f64;
        let e = critically_damped_ease(u);
        let x = if i == steps {
            to.0
        } else {
            (f64::from(from.0) + dx * e).round() as i32
        };
        let y = if i == steps {
            to.1
        } else {
            (f64::from(from.1) + dy * e).round() as i32
        };
        let offset_ms = ((duration_ms as f64) * u).round() as u64;
        if out
            .last()
            .is_some_and(|prev: &ScheduledPoint| prev.x == x && prev.y == y && i < steps)
        {
            continue;
        }
        out.push(ScheduledPoint { x, y, offset_ms });
    }
    if out.last().is_none_or(|p| p.x != to.0 || p.y != to.1) {
        out.push(ScheduledPoint {
            x: to.0,
            y: to.1,
            offset_ms: duration_ms,
        });
    }
    out
}

/// Generate a smooth critically-damped 2-point drag path from `from` to `to`
/// spanning `duration_ms`. Includes both endpoints; never drops below 4 steps
/// for drags > 8px so canvases and UI splitters track smoothly.
#[must_use]
pub fn interpolate_drag_eased(
    from: (i32, i32),
    to: (i32, i32),
    duration_ms: u64,
    hz: u32,
) -> Vec<ScheduledPoint> {
    let duration_ms = duration_ms.clamp(16, 10_000);
    let dx = f64::from(to.0 - from.0);
    let dy = f64::from(to.1 - from.1);
    let dist = dx.hypot(dy);
    if dist < 1.0 {
        return vec![
            ScheduledPoint {
                x: from.0,
                y: from.1,
                offset_ms: 0,
            },
            ScheduledPoint {
                x: to.0,
                y: to.1,
                offset_ms: duration_ms,
            },
        ];
    }
    let hz = hz.clamp(30, 240) as f64;
    let time_steps = ((duration_ms as f64 / 1000.0) * hz).ceil() as usize;
    let dist_steps = (dist / 4.0).ceil() as usize;
    let steps = time_steps.max(dist_steps).clamp(6, 96);

    let mut out = Vec::with_capacity(steps + 1);
    out.push(ScheduledPoint {
        x: from.0,
        y: from.1,
        offset_ms: 0,
    });
    for i in 1..=steps {
        let u = i as f64 / steps as f64;
        // Blend 65% critically-damped + 35% smoothstep so mid-drag velocity stays
        // crisp for physics canvases while start & stop remain silky smooth.
        let smoothstep = u * u * (3.0 - 2.0 * u);
        let e = 0.65 * critically_damped_ease(u) + 0.35 * smoothstep;
        let x = if i == steps {
            to.0
        } else {
            (f64::from(from.0) + dx * e).round() as i32
        };
        let y = if i == steps {
            to.1
        } else {
            (f64::from(from.1) + dy * e).round() as i32
        };
        let offset_ms = ((duration_ms as f64) * u).round() as u64;
        if out.last().is_some_and(|p| p.x == x && p.y == y) && i < steps {
            continue;
        }
        out.push(ScheduledPoint { x, y, offset_ms });
    }
    out
}

/// Clamped Catmull-Rom / cubic Hermite subdivision for multi-point strokes
/// with monotone tangent clamping so curved paths and brush strokes never overshoot.
#[must_use]
pub fn interpolate_stroke_hermite(
    control_points: &[(i32, i32)],
    duration_ms: u64,
    max_points: usize,
) -> Vec<ScheduledPoint> {
    let mut pts: Vec<(f64, f64)> = Vec::with_capacity(control_points.len());
    for &(x, y) in control_points {
        let p = (f64::from(x), f64::from(y));
        if pts
            .last()
            .is_none_or(|prev| (prev.0 - p.0).hypot(prev.1 - p.1) >= 1.0)
        {
            pts.push(p);
        }
    }
    if pts.len() < 2 {
        return control_points
            .iter()
            .map(|&(x, y)| ScheduledPoint { x, y, offset_ms: 0 })
            .collect();
    }
    if pts.len() == 2 {
        return interpolate_drag_eased(
            (pts[0].0 as i32, pts[0].1 as i32),
            (pts[1].0 as i32, pts[1].1 as i32),
            duration_ms,
            120,
        );
    }

    let n = pts.len();
    let max_points = max_points.clamp(n, 200);
    let duration_ms = duration_ms.clamp(24, 10_000);

    // Compute chord lengths and overshoot-clamped Catmull-Rom tangents.
    let seg_lens: Vec<f64> = (0..n - 1)
        .map(|i| (pts[i + 1].0 - pts[i].0).hypot(pts[i + 1].1 - pts[i].1))
        .collect();
    let total_chord: f64 = seg_lens.iter().sum::<f64>().max(1.0);

    let mut tangents = vec![(0.0_f64, 0.0_f64); n];
    for i in 0..n {
        let (tx, ty) = if i == 0 {
            (pts[1].0 - pts[0].0, pts[1].1 - pts[0].1)
        } else if i == n - 1 {
            (pts[n - 1].0 - pts[n - 2].0, pts[n - 1].1 - pts[n - 2].1)
        } else {
            let l0 = seg_lens[i - 1].max(1e-6);
            let l1 = seg_lens[i].max(1e-6);
            let d0 = (
                (pts[i].0 - pts[i - 1].0) / l0,
                (pts[i].1 - pts[i - 1].1) / l0,
            );
            let d1 = (
                (pts[i + 1].0 - pts[i].0) / l1,
                (pts[i + 1].1 - pts[i].1) / l1,
            );
            // Average unit directions scaled by harmonic chord length to prevent loops.
            let avg_x = 0.5 * (d0.0 + d1.0);
            let avg_y = 0.5 * (d0.1 + d1.1);
            let avg_len = avg_x.hypot(avg_y);
            if avg_len < 1e-6 {
                (0.0, 0.0)
            } else {
                let scale = l0.min(l1);
                (avg_x / avg_len * scale, avg_y / avg_len * scale)
            }
        };
        tangents[i] = (tx, ty);
    }

    // Budget per-segment subdivisions proportionally to chord length (~3-5 px step).
    let raw_budget = (total_chord / 4.0).ceil() as usize;
    let target_samples = raw_budget.clamp(n * 2, max_points - 1);

    let mut dense: Vec<(f64, f64)> = Vec::with_capacity(target_samples + 1);
    dense.push(pts[0]);

    for i in 0..n - 1 {
        let p0 = pts[i];
        let p1 = pts[i + 1];
        let seg_len = seg_lens[i];
        let substeps = ((seg_len / total_chord) * target_samples as f64)
            .round()
            .clamp(2.0, 48.0) as usize;

        // Clamp tangent magnitude to <= 1.2 * seg_len so curves never bulge wildly.
        let clamp_vec = |t: (f64, f64)| -> (f64, f64) {
            let m = t.0.hypot(t.1);
            let cap = seg_len * 1.15;
            if m > cap && m > 1e-6 {
                (t.0 * (cap / m), t.1 * (cap / m))
            } else {
                t
            }
        };
        let m0 = clamp_vec(tangents[i]);
        let m1 = clamp_vec(tangents[i + 1]);

        for s in 1..=substeps {
            let t = s as f64 / substeps as f64;
            let t2 = t * t;
            let t3 = t2 * t;
            let h00 = 2.0 * t3 - 3.0 * t2 + 1.0;
            let h10 = t3 - 2.0 * t2 + t;
            let h01 = -2.0 * t3 + 3.0 * t2;
            let h11 = t3 - t2;
            let x = h00 * p0.0 + h10 * m0.0 + h01 * p1.0 + h11 * m1.0;
            let y = h00 * p0.1 + h10 * m0.1 + h01 * p1.1 + h11 * m1.1;
            dense.push((x, y));
        }
    }

    // Arc-length reparameterization so physical pen velocity is uniform & smooth.
    let mut cum_len = Vec::with_capacity(dense.len());
    cum_len.push(0.0_f64);
    for w in dense.windows(2) {
        let d = (w[1].0 - w[0].0).hypot(w[1].1 - w[0].1);
        cum_len.push(cum_len.last().copied().unwrap_or(0.0) + d);
    }
    let total_arc = cum_len.last().copied().unwrap_or(1.0).max(1e-6);

    let last_idx = dense.len() - 1;
    let mut out = Vec::with_capacity(dense.len());
    for (idx, (&(fx, fy), &arc)) in dense.iter().zip(&cum_len).enumerate() {
        let x = fx.round() as i32;
        let y = fy.round() as i32;
        let frac = (arc / total_arc).clamp(0.0, 1.0);
        // Gentle ease-in/out on start/end 10% while keeping constant stroke flow in middle.
        let eased = 0.85 * frac + 0.15 * (frac * frac * (3.0 - 2.0 * frac));
        let offset_ms = if idx == last_idx {
            duration_ms
        } else {
            ((duration_ms as f64) * eased).round() as u64
        };
        if out
            .last()
            .is_some_and(|p: &ScheduledPoint| p.x == x && p.y == y)
            && idx < last_idx
        {
            continue;
        }
        out.push(ScheduledPoint { x, y, offset_ms });
    }
    out
}

/// High-resolution waitable timer for sub-millisecond Windows trajectory pacing.
#[cfg(windows)]
pub struct HighResSleeper {
    timer: windows_sys::Win32::Foundation::HANDLE,
    _guard: Option<crate::HighResolutionTimerGuard>,
}

// SAFETY: `HighResSleeper` owns a private anonymous Win32 waitable timer handle
// safe to move across threads when synchronized by external ownership/locking.
#[cfg(windows)]
unsafe impl Send for HighResSleeper {}

#[cfg(windows)]
impl Default for HighResSleeper {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(windows)]
impl HighResSleeper {
    #[must_use]
    pub fn new() -> Self {
        use windows_sys::Win32::System::Threading::{
            CREATE_WAITABLE_TIMER_HIGH_RESOLUTION, CreateWaitableTimerExW,
        };
        const TIMER_ALL_ACCESS: u32 = 0x001F_0003;
        // SAFETY: Null name/security attributes create a private anonymous timer.
        let timer = unsafe {
            CreateWaitableTimerExW(
                std::ptr::null(),
                std::ptr::null(),
                CREATE_WAITABLE_TIMER_HIGH_RESOLUTION,
                TIMER_ALL_ACCESS,
            )
        };
        let guard = if timer.is_null() {
            Some(crate::HighResolutionTimerGuard::acquire())
        } else {
            None
        };
        Self {
            timer,
            _guard: guard,
        }
    }

    /// Sleep until `deadline` in interruptible `<= 8 ms` slices so human
    /// takeover / focus-loss abort responds immediately.
    /// Returns `false` if `interrupted()` became true before `deadline`.
    pub fn sleep_until(&self, deadline: Instant, mut interrupted: impl FnMut() -> bool) -> bool {
        use windows_sys::Win32::System::Threading::{
            INFINITE, SetWaitableTimer, WaitForSingleObject,
        };
        loop {
            if interrupted() {
                return false;
            }
            let now = Instant::now();
            if now >= deadline {
                return true;
            }
            let slice = deadline
                .saturating_duration_since(now)
                .min(Duration::from_millis(8));
            if !self.timer.is_null() {
                // Relative negative 100ns units for SetWaitableTimer.
                let ticks_100ns = -((slice.as_nanos() / 100).max(1) as i64);
                let ok = unsafe {
                    SetWaitableTimer(
                        self.timer,
                        &raw const ticks_100ns,
                        0,
                        None,
                        std::ptr::null(),
                        0,
                    )
                };
                if ok != 0 {
                    unsafe {
                        let _ = WaitForSingleObject(self.timer, INFINITE);
                    }
                    continue;
                }
            }
            std::thread::sleep(slice);
        }
    }
}

#[cfg(windows)]
impl Drop for HighResSleeper {
    fn drop(&mut self) {
        if !self.timer.is_null() {
            unsafe {
                let _ = windows_sys::Win32::Foundation::CloseHandle(self.timer);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn critically_damped_ease_matches_endpoints_and_is_monotone() {
        assert_eq!(critically_damped_ease(-0.1), 0.0);
        assert_eq!(critically_damped_ease(0.0), 0.0);
        assert_eq!(critically_damped_ease(1.0), 1.0);
        assert_eq!(critically_damped_ease(1.5), 1.0);

        let mut prev = 0.0;
        for i in 1..=100 {
            let v = critically_damped_ease(i as f64 / 100.0);
            assert!(v >= prev && v <= 1.0, "non-monotone at {i}: {v} < {prev}");
            prev = v;
        }
        // Fast start: at u = 0.3, already > 60% of the way.
        assert!(critically_damped_ease(0.3) > 0.60);
    }

    #[test]
    fn flight_duration_scales_logarithmically_by_preset() {
        assert_eq!(flight_duration_ms(400.0, PointerPacing::Instant), 0);
        let fast = flight_duration_ms(400.0, PointerPacing::Fast);
        let bal = flight_duration_ms(400.0, PointerPacing::Balanced);
        let delib = flight_duration_ms(400.0, PointerPacing::Deliberate);
        assert!((20..=55).contains(&fast), "fast={fast}");
        assert!(bal > fast && bal <= 175, "bal={bal}");
        assert!(delib > bal && delib <= 340, "delib={delib}");
    }

    #[test]
    fn approach_flight_reaches_exact_target() {
        let pts = sample_approach_flight((100, 100), (600, 350), PointerPacing::Balanced, 120);
        assert!(pts.len() >= 5);
        assert_eq!((pts.last().unwrap().x, pts.last().unwrap().y), (600, 350));
        // Timestamps strictly non-decreasing
        for w in pts.windows(2) {
            assert!(w[1].offset_ms >= w[0].offset_ms);
        }
    }

    #[test]
    fn hermite_stroke_subdivides_smooth_arc_without_overshoot() {
        let ctrl = [(100, 300), (220, 360), (360, 350), (480, 280)];
        let pts = interpolate_stroke_hermite(&ctrl, 420, 120);
        assert!(pts.len() >= 25 && pts.len() <= 160, "len={}", pts.len());
        assert_eq!((pts.first().unwrap().x, pts.first().unwrap().y), (100, 300));
        assert_eq!((pts.last().unwrap().x, pts.last().unwrap().y), (480, 280));
        assert_eq!(pts.last().unwrap().offset_ms, 420);
        // No wild Y overshoot beyond generous curve envelope
        for p in &pts {
            assert!(p.y >= 240 && p.y <= 400, "unexpected overshoot: {p:?}");
        }
    }
}
