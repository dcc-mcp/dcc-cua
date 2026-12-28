#[cfg(any(not(windows), test))]
use std::io::Cursor;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use dcc_cua_interrupt::{interrupt_generation, interrupt_generation_changed};
use dcc_cua_showcase::FrameCaptureProvenance;
use serde_json::{Value, json};
use tokio::sync::{Notify, watch};
use tokio::task::JoinHandle;

#[cfg(windows)]
use crate::window_target::windows_window_process_id;
use crate::{
    ComputerUseDriver, ComputerUseError, ComputerUseErrorCode,
    ComputerUseLiveObservationStartRequest, ComputerUseResult,
};

mod change_wait;
#[cfg(test)]
mod tests;
#[cfg(windows)]
mod windows_capture;
#[cfg(windows)]
use windows_capture::{WindowsLiveTarget, run_windows_capture_loop};
#[cfg(any(windows, test))]
mod native_publication;
#[cfg(windows)]
pub(crate) use native_publication::NativePublicationPhase;
#[cfg(windows)]
use native_publication::{PublicationController, PublicationInbox};

const FIRST_FRAME_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(3);
const PAUSE_RETRY_INTERVAL: std::time::Duration = std::time::Duration::from_secs(1);
#[cfg(windows)]
const NATIVE_PUBLICATION_TIMEOUT: Duration = Duration::from_secs(1);
static LIVE_OBSERVATION_STREAM_COUNTER: AtomicU64 = AtomicU64::new(1);

fn frame_interval(fps: u32) -> Duration {
    Duration::from_secs_f64(1.0 / f64::from(fps))
}

#[cfg(windows)]
type NativePublicationProofValidator = fn(
    &dcc_cua_showcase::NativeFrameProvenance,
    &crate::window_target::WindowTarget,
) -> ComputerUseResult<()>;
#[cfg(windows)]
type NativePublicationExclusionErrorMapper = fn(crate::FenceError) -> ComputerUseError;

/// A single-use internal request; its proof and target are the caller's original evidence.
#[cfg(windows)]
pub(crate) struct NativePublicationCheck {
    metadata: native_publication::Metadata,
    proof: dcc_cua_showcase::NativeFrameProvenance,
    target: crate::window_target::WindowTarget,
    validate: NativePublicationProofValidator,
    map_exclusion_error: NativePublicationExclusionErrorMapper,
}

#[cfg(windows)]
impl NativePublicationCheck {
    pub(crate) fn new(
        phase: NativePublicationPhase,
        proof: dcc_cua_showcase::NativeFrameProvenance,
        target: crate::window_target::WindowTarget,
        sequence: u64,
        started_generation: u64,
        validate: NativePublicationProofValidator,
        map_exclusion_error: NativePublicationExclusionErrorMapper,
    ) -> Self {
        Self {
            metadata: native_publication::Metadata {
                phase,
                stream_id: proof.stream_id,
                sequence,
                started_generation,
            },
            proof,
            target,
            validate,
            map_exclusion_error,
        }
    }
}

#[cfg(windows)]
fn native_publication_failure(error: native_publication::Failure) -> ComputerUseError {
    use native_publication::Failure;
    let message = match error {
        Failure::Full => "native publication already has an outstanding validation request",
        Failure::Deadline => "native publication validation exceeded its bounded deadline",
        Failure::Stopped => "native publication source stopped before validation completed",
        Failure::Canceled => "native publication validation was canceled",
        Failure::ReplyUnavailable => "native publication owner did not acknowledge validation",
    };
    ComputerUseError::new(ComputerUseErrorCode::CaptureFailed, message)
}

#[derive(Debug, Default)]
struct LiveObservationShutdownState {
    requested: AtomicBool,
    async_waiter: Notify,
    blocking_waiter: Condvar,
    blocking_lock: Mutex<()>,
}

#[derive(Clone, Debug, Default)]
struct LiveObservationShutdown {
    state: Arc<LiveObservationShutdownState>,
}

impl LiveObservationShutdown {
    fn request(&self) {
        let _guard = self
            .state
            .blocking_lock
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if !self.state.requested.swap(true, Ordering::AcqRel) {
            self.state.async_waiter.notify_one();
            self.state.blocking_waiter.notify_all();
        }
    }

    fn is_requested(&self) -> bool {
        self.state.requested.load(Ordering::Acquire)
    }

    #[cfg(any(not(windows), test))]
    async fn cancelled(&self) {
        if !self.is_requested() {
            self.state.async_waiter.notified().await;
        }
    }

    #[cfg(windows)]
    fn wake_blocking(&self) {
        let _guard = self
            .state
            .blocking_lock
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        self.state.blocking_waiter.notify_all();
    }

    #[cfg(windows)]
    fn wait_timeout_or_work(&self, timeout: Duration, has_work: impl Fn() -> bool) -> bool {
        if self.is_requested() {
            return true;
        }
        let guard = self
            .state
            .blocking_lock
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let _ = self
            .state
            .blocking_waiter
            .wait_timeout_while(guard, timeout, |_| !self.is_requested() && !has_work())
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        self.is_requested()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct LiveObservationFence {
    stream_id: u64,
    sequence: u64,
}

impl LiveObservationFence {
    pub(crate) const fn new(stream_id: u64, sequence: u64) -> Self {
        Self {
            stream_id,
            sequence,
        }
    }

    pub(crate) const fn sequence_for(self, stream_id: u64) -> Option<u64> {
        if self.stream_id == stream_id {
            Some(self.sequence)
        } else {
            None
        }
    }

    pub(crate) const fn stream_id(self) -> u64 {
        self.stream_id
    }
}

#[derive(Debug)]
pub(crate) struct LiveObservationFrame {
    #[cfg(target_os = "linux")]
    pub(crate) x11: Option<(crate::window_target::WindowTarget, Value)>,
    sequence: u64,
    bgra: Arc<[u8]>,
    encoded_png: Option<Vec<u8>>,
    width: u32,
    height: u32,
    captured_at_ms: u128,
    captured_at: Instant,
    provenance: FrameCaptureProvenance,
    rgb_digest: OnceLock<u64>,
}

impl LiveObservationFrame {
    #[cfg(target_os = "linux")]
    pub(crate) fn with_x11_proof(
        mut self,
        target: crate::window_target::WindowTarget,
        proof: Value,
    ) -> Self {
        self.x11 = Some((target, proof));
        self
    }

    pub(crate) fn new(
        sequence: u64,
        bgra: impl Into<Arc<[u8]>>,
        width: u32,
        height: u32,
        captured_at: Instant,
    ) -> Self {
        Self {
            sequence,
            bgra: bgra.into(),
            encoded_png: None,
            width,
            height,
            captured_at_ms: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |duration| {
                    duration.saturating_sub(captured_at.elapsed()).as_millis()
                }),
            captured_at,
            provenance: FrameCaptureProvenance::Portable,
            #[cfg(target_os = "linux")]
            x11: None,
            rgb_digest: OnceLock::new(),
        }
    }

    #[cfg(any(windows, test))]
    pub(crate) fn with_provenance(mut self, provenance: FrameCaptureProvenance) -> Self {
        self.provenance = provenance;
        self
    }

    pub(crate) fn provenance(&self) -> &FrameCaptureProvenance {
        &self.provenance
    }

    pub(crate) fn scoped_frame_metadata(&self) -> Option<crate::ScopedFrameMetadata> {
        let (process_id, window_handle, capture_generation, source_rect, window_dpi) =
            match &self.provenance {
                FrameCaptureProvenance::NativeExactWindow(proof) => (
                    proof.process_id,
                    proof.window_handle,
                    proof.capture_generation,
                    proof.source_rect,
                    proof.window_dpi,
                ),
                FrameCaptureProvenance::Portable => {
                    #[cfg(target_os = "linux")]
                    {
                        let (target, proof) = self.x11.as_ref()?;
                        let capture_generation = proof
                            .get("capture_generation")
                            .and_then(Value::as_u64)
                            .filter(|value| *value > 0)?;
                        let window_dpi = proof
                            .get("window_dpi")
                            .and_then(Value::as_u64)
                            .and_then(|value| u32::try_from(value).ok())
                            .filter(|value| *value > 0)?;
                        (
                            target.pid,
                            target.window_id,
                            capture_generation,
                            target.bounds,
                            window_dpi,
                        )
                    }
                    #[cfg(not(target_os = "linux"))]
                    {
                        return None;
                    }
                }
            };
        if process_id == 0 || window_handle == 0 || capture_generation == 0 || window_dpi == 0 {
            return None;
        }
        let target_generation =
            crate::stable_target_generation(process_id, window_handle, source_rect, window_dpi);
        if target_generation == 0 {
            return None;
        }
        let coordinate_mapping =
            crate::FrameCoordinateMapping::new(source_rect, self.width, self.height, window_dpi)
                .ok()?;
        Some(crate::ScopedFrameMetadata {
            source: crate::ScopedFrameSource::LiveFrame,
            timestamp_unix_ms: u64::try_from(self.captured_at_ms).unwrap_or(u64::MAX),
            sequence: self.sequence,
            target_process_id: process_id,
            target_window_handle: window_handle,
            target_generation,
            coordinate_mapping,
            capabilities: crate::ScopedCaptureCapabilities::clean_only(true),
            layers: crate::ScopedFrameLayerReport::excluded(
                crate::ScopedFramePurpose::Observation,
                crate::LayerInclusionStatus::ExcludedDefault,
                None,
                None,
            ),
            annotation_sequence: None,
        })
    }

    #[cfg(any(not(windows), test))]
    pub(crate) fn from_png(
        sequence: u64,
        png: Vec<u8>,
        captured_at: Instant,
    ) -> ComputerUseResult<Self> {
        let (bgra, width, height) = decode_png_to_bgra(&png)?;
        let mut frame = Self::new(sequence, bgra, width, height, captured_at);
        // The whole frame is already shared. Keep the driver's allocation.
        frame.encoded_png = Some(png);
        Ok(frame)
    }

    pub(crate) fn sequence(&self) -> u64 {
        self.sequence
    }

    pub(crate) fn bgra(&self) -> &[u8] {
        &self.bgra
    }

    pub(crate) fn encoded_png(&self) -> Option<&[u8]> {
        self.encoded_png.as_deref()
    }

    pub(crate) fn cached_rgb_digest(&self) -> Option<u64> {
        self.rgb_digest.get().copied()
    }

    pub(crate) fn rgb_digest(&self) -> u64 {
        *self
            .rgb_digest
            .get_or_init(|| dcc_cua_protocol::visual_servo::bgra_rgb_digest(&self.bgra))
    }

    pub(crate) fn seed_rgb_digest(&self, digest: u64) {
        let _ = self.rgb_digest.set(digest);
    }

    pub(crate) fn shared_bgra(&self) -> Arc<[u8]> {
        Arc::clone(&self.bgra)
    }

    pub(crate) fn dimensions(&self) -> (u32, u32) {
        (self.width, self.height)
    }

    pub(crate) fn captured_at_ms(&self) -> u128 {
        self.captured_at_ms
    }

    pub(crate) fn captured_at(&self) -> Instant {
        self.captured_at
    }

    fn captured_after(&self, boundary: Instant) -> bool {
        // Readback can finish after an action even though the compositor
        // sampled the pixels earlier. Require the entire calibration bracket
        // to follow the boundary, including the source clock's resolution.
        let uncertainty = self
            .wgc_timing()
            .map_or(Duration::ZERO, |timing| timing.capture_uncertainty());
        self.captured_at
            .checked_sub(uncertainty)
            .is_some_and(|earliest| earliest > boundary)
    }

    pub(crate) fn age_ms(&self) -> u128 {
        self.captured_at
            .elapsed()
            .saturating_add(
                self.wgc_timing()
                    .map_or(Duration::ZERO, |timing| timing.capture_uncertainty()),
            )
            .as_millis()
    }

    fn wgc_timing(&self) -> Option<dcc_cua_showcase::NativeWgcFrameTiming> {
        match &self.provenance {
            FrameCaptureProvenance::NativeExactWindow(proof) => proof.wgc_timing,
            FrameCaptureProvenance::Portable => None,
        }
    }
}

#[derive(Clone, Debug)]
pub(crate) enum CompositorTiming {
    #[cfg(any(windows, test))]
    Available {
        system_relative_time_100ns: i64,
        compositor_to_publish: Duration,
    },
    Unavailable {
        reason: &'static str,
    },
}

impl CompositorTiming {
    pub(crate) const fn unavailable(reason: &'static str) -> Self {
        Self::Unavailable { reason }
    }

    fn as_json(&self) -> Value {
        match self {
            #[cfg(any(windows, test))]
            Self::Available {
                system_relative_time_100ns,
                compositor_to_publish,
            } => json!({
                "status": "available",
                "system_relative_time_100ns": system_relative_time_100ns,
                "compositor_to_publish_ms": duration_ms(*compositor_to_publish),
            }),
            Self::Unavailable { reason } => json!({
                "status": "unavailable",
                "reason": reason,
            }),
        }
    }
}

#[derive(Clone, Debug)]
pub(crate) struct FrameCaptureMeasurement {
    source_wait: Option<Duration>,
    readback_total: Option<Duration>,
    gpu_copy_map: Option<Duration>,
    cpu_copy: Option<Duration>,
    compositor: CompositorTiming,
}

impl FrameCaptureMeasurement {
    #[cfg(any(windows, test))]
    pub(crate) const fn measured(
        source_wait: Duration,
        readback_total: Duration,
        gpu_copy_map: Duration,
        cpu_copy: Duration,
        compositor: CompositorTiming,
    ) -> Self {
        Self {
            source_wait: Some(source_wait),
            readback_total: Some(readback_total),
            gpu_copy_map: Some(gpu_copy_map),
            cpu_copy: Some(cpu_copy),
            compositor,
        }
    }

    const fn unavailable(reason: &'static str) -> Self {
        Self {
            source_wait: None,
            readback_total: None,
            gpu_copy_map: None,
            cpu_copy: None,
            compositor: CompositorTiming::unavailable(reason),
        }
    }
}

fn duration_ms(duration: Duration) -> u64 {
    u64::try_from(duration.as_millis()).unwrap_or(u64::MAX)
}

fn update_optional_max(maximum: &mut Option<u64>, value: Option<u64>) {
    if let Some(value) = value {
        *maximum = Some(maximum.map_or(value, |current| current.max(value)));
    }
}

#[derive(Clone, Debug, Default)]
pub(crate) struct LiveObservationStatus {
    latest: Option<Arc<LiveObservationFrame>>,
    frames_captured: u64,
    frames_replaced: u64,
    input_overlay_frames_discarded: u64,
    capture_failures: u64,
    first_captured_at: Option<Instant>,
    previous_captured_at: Option<Instant>,
    recent_frame_interval_ms: Option<f64>,
    /// Compatibility metric for the whole capture cycle. It includes source
    /// frame wait, backend readback, and exact-target validation; it is not a
    /// frame-processing latency metric.
    last_capture_duration_ms: Option<u64>,
    max_capture_duration_ms: u64,
    last_source_wait_ms: Option<u64>,
    max_source_wait_ms: Option<u64>,
    last_readback_total_ms: Option<u64>,
    max_readback_total_ms: Option<u64>,
    last_gpu_copy_map_ms: Option<u64>,
    max_gpu_copy_map_ms: Option<u64>,
    last_cpu_copy_ms: Option<u64>,
    max_cpu_copy_ms: Option<u64>,
    last_compositor_timing: Option<CompositorTiming>,
    max_compositor_to_publish_ms: Option<u64>,
    capture_mode: Option<&'static str>,
    last_error: Option<String>,
    pause_reason: Option<LiveObservationReason>,
    pause_sequence_fence: Option<u64>,
    terminal_reason: Option<LiveObservationReason>,
}

#[derive(Clone, Debug)]
struct LiveObservationReason {
    code: ComputerUseErrorCode,
    message: String,
    timestamp_ms: u128,
    last_sequence: Option<u64>,
    details: Option<Box<crate::ComputerUseErrorDetails>>,
}

impl LiveObservationReason {
    fn from_error(error: &ComputerUseError, last_sequence: Option<u64>) -> Self {
        Self {
            code: error.code,
            message: error.message.clone(),
            timestamp_ms: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |duration| duration.as_millis()),
            last_sequence,
            details: error.details.clone(),
        }
    }

    fn as_json(&self) -> Value {
        json!({
            "code": self.code,
            "message": self.message,
            "timestamp_ms": self.timestamp_ms,
            "last_sequence": self.last_sequence,
            "details": self.details,
        })
    }
}

impl LiveObservationStatus {
    fn validate_frame_eligibility(&self, sequence: u64) -> ComputerUseResult<()> {
        if let Some(error) = self.terminal_error().or_else(|| self.pause_error()) {
            return Err(error);
        }
        if self
            .pause_sequence_fence
            .is_some_and(|fence| sequence <= fence)
        {
            return Err(ComputerUseError::new(
                ComputerUseErrorCode::StaleObservation,
                "the live frame predates a pause and cannot be reused after resume",
            ));
        }
        if self
            .latest()
            .is_none_or(|frame| frame.sequence() < sequence)
        {
            return Err(ComputerUseError::new(
                ComputerUseErrorCode::StaleObservation,
                "the live frame no longer belongs to the active stream",
            ));
        }
        Ok(())
    }

    #[cfg(any(not(windows), test))]
    pub(crate) fn publish_frame(
        &mut self,
        frame: LiveObservationFrame,
        capture_duration: Duration,
        capture_mode: &'static str,
    ) {
        self.publish_measured_frame(
            frame,
            capture_duration,
            capture_mode,
            FrameCaptureMeasurement::unavailable("capture_mode_does_not_report_split_timing"),
        );
    }

    pub(crate) fn publish_measured_frame(
        &mut self,
        frame: LiveObservationFrame,
        capture_duration: Duration,
        capture_mode: &'static str,
        measurement: FrameCaptureMeasurement,
    ) {
        if self.terminal_reason.is_some() {
            return;
        }
        if self
            .latest
            .as_ref()
            .is_some_and(|latest| latest.sequence() >= frame.sequence())
        {
            self.record_error("a stale live frame cannot cross the pause or publication fence");
            return;
        }
        if let Some(current) = frame.wgc_timing()
            && self
                .latest
                .as_ref()
                .and_then(|previous| previous.wgc_timing())
                .is_some_and(|previous| {
                    current.compositor_time_100ns <= previous.compositor_time_100ns
                })
        {
            self.record_paused_error(&ComputerUseError::new(
                ComputerUseErrorCode::StaleObservation,
                "WGC compositor time did not advance; refusing to retime source pixels",
            ));
            return;
        }
        self.first_captured_at.get_or_insert(frame.captured_at);
        if let Some(previous) = self.previous_captured_at {
            let interval_ms = frame
                .captured_at
                .saturating_duration_since(previous)
                .as_secs_f64()
                * 1000.0;
            if interval_ms > 0.0 {
                self.recent_frame_interval_ms = Some(
                    self.recent_frame_interval_ms
                        .map_or(interval_ms, |current| current * 0.8 + interval_ms * 0.2),
                );
            }
        }
        self.previous_captured_at = Some(frame.captured_at);
        let capture_duration_ms = duration_ms(capture_duration);
        self.last_capture_duration_ms = Some(capture_duration_ms);
        self.max_capture_duration_ms = self.max_capture_duration_ms.max(capture_duration_ms);
        self.last_source_wait_ms = measurement.source_wait.map(duration_ms);
        self.last_readback_total_ms = measurement.readback_total.map(duration_ms);
        self.last_gpu_copy_map_ms = measurement.gpu_copy_map.map(duration_ms);
        self.last_cpu_copy_ms = measurement.cpu_copy.map(duration_ms);
        update_optional_max(&mut self.max_source_wait_ms, self.last_source_wait_ms);
        update_optional_max(&mut self.max_readback_total_ms, self.last_readback_total_ms);
        update_optional_max(&mut self.max_gpu_copy_map_ms, self.last_gpu_copy_map_ms);
        update_optional_max(&mut self.max_cpu_copy_ms, self.last_cpu_copy_ms);
        let compositor_to_publish_ms = match &measurement.compositor {
            #[cfg(any(windows, test))]
            CompositorTiming::Available {
                compositor_to_publish,
                ..
            } => Some(duration_ms(*compositor_to_publish)),
            CompositorTiming::Unavailable { .. } => None,
        };
        update_optional_max(
            &mut self.max_compositor_to_publish_ms,
            compositor_to_publish_ms,
        );
        self.last_compositor_timing = Some(measurement.compositor);
        self.capture_mode = Some(capture_mode);
        if self.latest.is_some() {
            self.frames_replaced = self.frames_replaced.saturating_add(1);
        }
        self.latest = Some(Arc::new(frame));
        self.frames_captured = self.frames_captured.saturating_add(1);
        self.last_error = None;
        self.pause_reason = None;
    }

    fn record_error(&mut self, message: impl Into<String>) {
        self.capture_failures = self.capture_failures.saturating_add(1);
        self.last_error = Some(message.into());
    }

    pub(crate) fn record_terminal_error(&mut self, error: &ComputerUseError) {
        if pause_capture_error(error) {
            self.record_paused_error(error);
            return;
        }
        self.record_error(error.message.clone());
        self.pause_reason = None;
        self.terminal_reason = Some(LiveObservationReason::from_error(
            error,
            self.latest.as_ref().map(|frame| frame.sequence()),
        ));
    }

    pub(crate) fn record_paused_error(&mut self, error: &ComputerUseError) {
        if self.terminal_reason.is_some() {
            return;
        }
        self.record_error(error.message.clone());
        self.pause_sequence_fence = self
            .pause_sequence_fence
            .max(self.latest.as_ref().map(|frame| frame.sequence()));
        self.pause_reason = Some(LiveObservationReason::from_error(
            error,
            self.latest.as_ref().map(|frame| frame.sequence()),
        ));
    }

    pub(crate) fn pause_reason(&self) -> Option<Value> {
        self.pause_reason
            .as_ref()
            .map(LiveObservationReason::as_json)
    }

    pub(crate) fn terminal_reason(&self) -> Option<Value> {
        self.terminal_reason
            .as_ref()
            .map(LiveObservationReason::as_json)
    }

    fn pause_error(&self) -> Option<ComputerUseError> {
        self.pause_reason.as_ref().map(|reason| {
            let mut error = ComputerUseError::new(reason.code, reason.message.clone());
            error.details = reason.details.clone();
            error
        })
    }

    fn terminal_error(&self) -> Option<ComputerUseError> {
        self.terminal_reason.as_ref().map(|reason| {
            let mut error = ComputerUseError::new(reason.code, reason.message.clone());
            error.details = reason.details.clone();
            error
        })
    }

    /// A pacing hint from the latest validated compositor clock. Never
    /// expose a frame retained across an error, pause or terminal boundary.
    #[cfg(windows)]
    pub(crate) fn brush_clock(&self) -> Option<(u64, u64)> {
        if self.pause_reason.is_some()
            || self.terminal_reason.is_some()
            || self.last_error.is_some()
        {
            return None;
        }
        let frame = self.latest.as_ref()?;
        frame.wgc_timing()?;
        Some((
            frame.sequence(),
            u64::try_from(frame.age_ms()).unwrap_or(u64::MAX),
        ))
    }

    pub(crate) fn latest(&self) -> Option<Arc<LiveObservationFrame>> {
        self.latest.clone()
    }

    pub(crate) fn as_json(&self, active: bool, fps: u32) -> Value {
        let effective_fps = self.latest.as_ref().and_then(|latest| {
            let frame_intervals = self.frames_captured.saturating_sub(1);
            let seconds = latest
                .captured_at
                .saturating_duration_since(self.first_captured_at?)
                .as_secs_f64();
            (frame_intervals > 0 && seconds > 0.0).then(|| frame_intervals as f64 / seconds)
        });
        let recent_effective_fps = self
            .recent_frame_interval_ms
            .filter(|interval_ms| *interval_ms > 0.0)
            .map(|interval_ms| 1000.0 / interval_ms);
        let last_compositor_timing = self.last_compositor_timing.as_ref().map_or_else(
            || CompositorTiming::unavailable("no_frame_observed").as_json(),
            CompositorTiming::as_json,
        );
        json!({
            "active": active,
            "target_fps": fps,
            "effective_fps": effective_fps,
            "recent_effective_fps": recent_effective_fps,
            "source_effective_fps": recent_effective_fps,
            "source_effective_fps_semantics": "published_source_frame_cadence_not_requested_fps",
            "last_capture_duration_ms": self.last_capture_duration_ms,
            "max_capture_duration_ms": self.max_capture_duration_ms,
            "capture_duration_semantics": "capture_cycle_wall_time_including_source_wait_readback_and_target_validation",
            "last_source_wait_ms": self.last_source_wait_ms,
            "max_source_wait_ms": self.max_source_wait_ms,
            "last_readback_total_ms": self.last_readback_total_ms,
            "max_readback_total_ms": self.max_readback_total_ms,
            "readback_total_semantics": "frame_processing_after_source_arrival",
            "last_gpu_copy_map_ms": self.last_gpu_copy_map_ms,
            "max_gpu_copy_map_ms": self.max_gpu_copy_map_ms,
            "last_cpu_copy_ms": self.last_cpu_copy_ms,
            "max_cpu_copy_ms": self.max_cpu_copy_ms,
            "last_compositor_timing": last_compositor_timing,
            "max_compositor_to_publish_ms": self.max_compositor_to_publish_ms,
            "last_capture_pipeline": self.latest.as_ref().and_then(|frame| frame.wgc_timing()).map(|timing| timing.pipeline),
            "capture_pipeline_semantics": "disjoint_wall_microseconds_recording_precheck_exclusion_acquire_source_capture_source_validation_recording_admission_publication_validation; recording_precheck_is_zero_and_post_capture_admission_is_authoritative; source_capture_includes_wait_and_readback; excludes_clock_mapping_owner_handoffs_scheduling_between_cycles_and_status_serialization",
            "capture_mode": self.capture_mode.unwrap_or("initializing"),
            "latest_sequence": self.latest.as_ref().map(|frame| frame.sequence()),
            "latest_frame_age_ms": self.latest.as_ref().map(|frame| frame.age_ms()),
            "frames_captured": self.frames_captured,
            "frames_replaced": self.frames_replaced,
            "input_overlay_frames_discarded": self.input_overlay_frames_discarded,
            "capture_failures": self.capture_failures,
            "last_error": self.last_error,
            "paused": self.pause_reason.is_some(),
            "pause_reason": self.pause_reason(),
            "pause_sequence_fence": self.pause_sequence_fence,
            "terminal_reason": self.terminal_reason(),
            "scoped_frame": self.latest.as_ref().and_then(|frame| frame.scoped_frame_metadata()),
            "scoped_frame_status": match self.latest.as_ref() {
                None => "unavailable_no_frame",
                Some(frame) if frame.scoped_frame_metadata().is_some() => "available",
                Some(_) => "unavailable_missing_native_provenance",
            },
            "scoped_frame_capabilities": crate::ScopedCaptureCapabilities::clean_only(true),
            "layers": crate::ScopedFrameLayerReport::excluded(
                crate::ScopedFramePurpose::Observation,
                crate::LayerInclusionStatus::ExcludedDefault,
                None,
                None,
            ),
            "scoped_frame_sequence": self.latest.as_ref().map(|frame| frame.sequence()),
            "scoped_frame_timestamp_unix_ms": self
                .latest
                .as_ref()
                .map(|frame| u64::try_from(frame.captured_at_ms()).unwrap_or(u64::MAX)),
        })
    }
}

pub(crate) async fn wait_for_latest_frame(
    receiver: &mut watch::Receiver<LiveObservationStatus>,
    after_sequence: Option<u64>,
    wait: Duration,
) -> ComputerUseResult<Arc<LiveObservationFrame>> {
    wait_for_fresh_frame(receiver, after_sequence, None, wait).await
}

async fn wait_for_fresh_frame(
    receiver: &mut watch::Receiver<LiveObservationStatus>,
    after_sequence: Option<u64>,
    captured_after: Option<Instant>,
    wait: Duration,
) -> ComputerUseResult<Arc<LiveObservationFrame>> {
    let deadline = tokio::time::Instant::now() + wait;
    loop {
        {
            let status = receiver.borrow_and_update();
            if let Some(error) = status.terminal_error().or_else(|| status.pause_error()) {
                return Err(error);
            }
            if let Some(frame) = &status.latest
                && after_sequence.is_none_or(|sequence| frame.sequence() > sequence)
                && captured_after.is_none_or(|boundary| frame.captured_after(boundary))
            {
                return Ok(Arc::clone(frame));
            }
        }
        match tokio::time::timeout_at(deadline, receiver.changed()).await {
            Ok(Ok(())) => {}
            Ok(Err(_)) => {
                return Err(ComputerUseError::new(
                    ComputerUseErrorCode::CaptureFailed,
                    "live observation stopped before a frame was available",
                ));
            }
            Err(_) => {
                return Err(ComputerUseError::new(
                    ComputerUseErrorCode::CaptureFailed,
                    receiver.borrow().last_error.clone().unwrap_or_else(|| {
                        "live observation did not produce a fresh frame before the timeout".into()
                    }),
                ));
            }
        }
    }
}

/// Require a live frame newer than every evidence invalidation boundary.
/// Transition fences are independent from post-action fences because input or
/// target suspension preserves the producer while invalidating consumers.
pub(crate) fn observation_sequence_fence(
    stream_id: u64,
    decision: Option<LiveObservationFence>,
    action_completion: Option<LiveObservationFence>,
    transition: Option<LiveObservationFence>,
) -> Option<u64> {
    decision
        .and_then(|fence| fence.sequence_for(stream_id))
        .max(action_completion.and_then(|fence| fence.sequence_for(stream_id)))
        .max(transition.and_then(|fence| fence.sequence_for(stream_id)))
}

/// A cache hit requires byte-identical source pixels and the same output
/// format. The visual-servo RGB digest alone ignores alpha and can collide.
#[derive(Clone)]
pub(crate) struct CachedLivePng {
    pub(crate) frame: Arc<LiveObservationFrame>,
    pub(crate) dimensions: (u32, u32),
    pub(crate) rgb: bool,
    pub(crate) source_digest: u64,
    pub(crate) digest: u64,
    pub(crate) png: Arc<[u8]>,
}
pub(crate) type EncodedPngCache = Arc<Mutex<Option<CachedLivePng>>>;

// The session owns one mutable decision reader. A stalled reader may request
// one fresh WGC delivery. Cancellation and a simultaneous ordinary frame both
// withdraw an unconsumed request.
#[cfg(windows)]
#[derive(Default, Clone)]
struct FrameRefresh {
    requested: Arc<AtomicBool>,
    wake: Arc<Mutex<Option<dcc_cua_platform_windows::FrameWakeHandle>>>,
}

#[cfg(windows)]
impl FrameRefresh {
    // A quiet exact-HWND source has already missed its normal delivery
    // window. Request a fresh WGC surface without another fixed grace period.
    // The receiver still enforces the sequence and compositor-time fences.
    fn grace(fps: u32, after_input: bool, last_wgc_age: Option<Duration>) -> Duration {
        let cadence = frame_interval(fps);
        if last_wgc_age.is_some_and(|age| age >= (cadence * 3).max(Duration::from_millis(100))) {
            Duration::ZERO
        } else if after_input {
            Duration::from_millis(12)
        } else {
            (cadence * 2).max(Duration::from_millis(75))
        }
    }

    fn is_requested(&self) -> bool {
        self.requested.load(Ordering::Acquire)
    }

    fn take(&self) -> bool {
        self.requested.swap(false, Ordering::AcqRel)
    }

    fn set_wake(&self, sender: Option<dcc_cua_platform_windows::FrameWakeHandle>) {
        if let Ok(mut guard) = self.wake.lock() {
            *guard = sender;
        }
    }

    fn notify_wake(&self) {
        if let Ok(guard) = self.wake.lock()
            && let Some(sender) = guard.as_ref()
        {
            sender.notify_wake();
        }
    }

    async fn while_waiting<T>(
        &self,
        delay: Duration,
        ready: impl std::future::Future<Output = T>,
    ) -> T {
        struct Pending<'a>(&'a AtomicBool);
        impl Drop for Pending<'_> {
            fn drop(&mut self) {
                self.0.store(false, Ordering::Release);
            }
        }
        tokio::pin!(ready);
        tokio::select! {
            biased;
            result = &mut ready => result,
            _ = tokio::time::sleep(delay) => {
                self.requested.store(true, Ordering::Release);
                self.notify_wake();
                let _guard = Pending(&self.requested);
                ready.await
            }
        }
    }
}

pub(crate) struct LiveObservation {
    stream_id: u64,
    fps: u32,
    max_dimension: u32,
    decision_boundary: Option<Instant>,
    receiver: watch::Receiver<LiveObservationStatus>,
    shutdown: LiveObservationShutdown,
    task: JoinHandle<()>,
    encoded_cache: EncodedPngCache,
    #[cfg(windows)]
    pixel_snapshot_limit: Option<u32>,
    #[cfg(windows)]
    refresh: FrameRefresh,
    #[cfg(windows)]
    publication: PublicationController<NativePublicationCheck, ComputerUseResult<()>>,
    #[cfg(windows)]
    preparation_id: Option<[u8; 16]>,
}

impl LiveObservation {
    #[cfg(target_os = "linux")]
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) async fn start_x11<F, Fut>(
        request: &ComputerUseLiveObservationStartRequest,
        authorization: Option<Arc<dcc_cua_showcase::RecordingAuthorization>>,
        capture: F,
    ) -> ComputerUseResult<Self>
    where
        F: Fn(u64, Instant, Option<Arc<dcc_cua_showcase::RecordingAuthorization>>) -> Fut
            + Send
            + 'static,
        Fut: std::future::Future<Output = ComputerUseResult<LiveObservationFrame>> + Send,
    {
        let mut stream = Self::start_x11_unchecked(request, authorization, capture)?;
        match stream.wait_for_first_frame().await {
            Ok(()) => Ok(stream),
            Err(error) => {
                // Never drop the stream here: Drop keeps the worker alive so
                // an admitted native read can release its authorization.
                let state = stream.stop().await;
                if state["cleanup_complete"] != true {
                    return Err(capture_error(format!(
                        "{error}; live X11 producer cleanup is pending"
                    )));
                }
                Err(error)
            }
        }
    }

    /// Create the producer without awaiting its first frame.
    ///
    /// A session must retain this value before waiting. If the caller's start
    /// future is canceled while the first native read is in flight, the
    /// session can then stop the retained producer and report its cleanup
    /// receipt instead of treating an unowned read as already cleaned up.
    #[cfg(target_os = "linux")]
    pub(crate) fn start_x11_unchecked<F, Fut>(
        request: &ComputerUseLiveObservationStartRequest,
        authorization: Option<Arc<dcc_cua_showcase::RecordingAuthorization>>,
        capture: F,
    ) -> ComputerUseResult<Self>
    where
        F: Fn(u64, Instant, Option<Arc<dcc_cua_showcase::RecordingAuthorization>>) -> Fut
            + Send
            + 'static,
        Fut: std::future::Future<Output = ComputerUseResult<LiveObservationFrame>> + Send,
    {
        request.validate()?;
        let stream_id = LIVE_OBSERVATION_STREAM_COUNTER.fetch_add(1, Ordering::Relaxed);
        let (sender, receiver) = watch::channel(LiveObservationStatus::default());
        let fps = request.fps;
        let shutdown = LiveObservationShutdown::default();
        let stop = shutdown.clone();
        let generation = interrupt_generation();
        let task = tokio::spawn(async move {
            let mut seq = 0;
            while !stop.is_requested()
                && !sender.is_closed()
                && !interrupt_generation_changed(generation, interrupt_generation())
            {
                let start = Instant::now();
                seq += 1;
                // The native closure owns its admission and drops it before the
                // blocking thread returns, so revocation cannot deadlock a
                // current-thread runtime even if the async owner is never polled.
                let result = capture(seq, start, authorization.clone()).await;
                if stop.is_requested()
                    || interrupt_generation_changed(generation, interrupt_generation())
                {
                    break;
                }
                let frame = match result {
                    Ok(frame) => frame,
                    Err(error) => {
                        sender.send_modify(|state| {
                            state.record_terminal_error(&error);
                            state.latest = None;
                        });
                        break;
                    }
                };
                // The blocking closure released its admission before returning,
                // so revalidate before publishing to avoid serving a frame from
                // a revoked or expired recording authorization.
                let publish =
                    with_portable_capture_authorization(authorization.as_deref(), &sender, || {
                        sender.send_modify(|state| {
                            state.publish_frame(frame, start.elapsed(), "x11-get-image-exact");
                        });
                    });
                if publish.is_none() {
                    break;
                }
                tokio::select! {
                    ()=stop.cancelled()=>break,
                    ()=tokio::time::sleep(frame_interval(fps).saturating_sub(start.elapsed()))=>{}
                }
            }
        });
        Ok(Self {
            stream_id,
            fps,
            max_dimension: request.max_dimension,
            decision_boundary: None,
            receiver,
            shutdown,
            task,
            encoded_cache: Arc::new(Mutex::new(None)),
        })
    }

    #[cfg(target_os = "linux")]
    pub(crate) async fn wait_for_first_frame(&mut self) -> ComputerUseResult<()> {
        wait_for_latest_frame(&mut self.receiver, None, FIRST_FRAME_TIMEOUT)
            .await
            .map(|_| ())
    }

    pub(crate) async fn start(
        driver: ComputerUseDriver,
        session_id: String,
        process_id: u32,
        window_handle: u64,
        request: &ComputerUseLiveObservationStartRequest,
        capture_exclusion: Option<crate::execution_fence::CaptureExclusionSource>,
        recording_authorization: Option<Arc<dcc_cua_showcase::RecordingAuthorization>>,
    ) -> ComputerUseResult<Self> {
        #[cfg(windows)]
        return Self::start_internal(
            driver,
            session_id,
            process_id,
            window_handle,
            request,
            capture_exclusion,
            recording_authorization,
            None,
        )
        .await;
        #[cfg(not(windows))]
        Self::start_internal(
            driver,
            session_id,
            process_id,
            window_handle,
            request,
            capture_exclusion,
            recording_authorization,
        )
        .await
    }

    #[cfg(windows)]
    #[allow(clippy::too_many_arguments)] // Keep the preparation and recording fences on the same source.
    pub(crate) async fn start_prepared(
        driver: ComputerUseDriver,
        session_id: String,
        process_id: u32,
        window_handle: u64,
        request: &ComputerUseLiveObservationStartRequest,
        capture_exclusion: Option<crate::execution_fence::CaptureExclusionSource>,
        recording_authorization: Option<Arc<dcc_cua_showcase::RecordingAuthorization>>,
        preparation: dcc_cua_platform_windows::capture_preparation::PreparedEvidenceGuard,
    ) -> ComputerUseResult<Self> {
        Self::start_internal(
            driver,
            session_id,
            process_id,
            window_handle,
            request,
            capture_exclusion,
            recording_authorization,
            Some(preparation),
        )
        .await
    }

    #[allow(clippy::too_many_arguments)] // Both constructor-owned fences travel into one capture worker.
    async fn start_internal(
        driver: ComputerUseDriver,
        session_id: String,
        process_id: u32,
        window_handle: u64,
        request: &ComputerUseLiveObservationStartRequest,
        capture_exclusion: Option<crate::execution_fence::CaptureExclusionSource>,
        recording_authorization: Option<Arc<dcc_cua_showcase::RecordingAuthorization>>,
        #[cfg(windows)] preparation: Option<
            dcc_cua_platform_windows::capture_preparation::PreparedEvidenceGuard,
        >,
    ) -> ComputerUseResult<Self> {
        request.validate()?;
        let stream_id = LIVE_OBSERVATION_STREAM_COUNTER.fetch_add(1, Ordering::Relaxed);
        #[cfg(not(windows))]
        {
            let _ = capture_exclusion;
            let fps = request.fps;
            let (sender, receiver) = watch::channel(LiveObservationStatus::default());
            let shutdown = LiveObservationShutdown::default();
            let task = tokio::spawn(run_portable_capture_loop(
                PortableCaptureTarget {
                    driver,
                    session_id,
                    process_id,
                    window_handle,
                    recording_authorization,
                },
                fps,
                interrupt_generation(),
                sender,
                shutdown.clone(),
            ));
            let mut observation = Self {
                stream_id,
                fps,
                max_dimension: request.max_dimension,
                decision_boundary: None,
                receiver,
                shutdown,
                task,
                encoded_cache: Arc::new(Mutex::new(None)),
            };
            wait_for_latest_frame(&mut observation.receiver, None, FIRST_FRAME_TIMEOUT).await?;
            Ok(observation)
        }
        #[cfg(windows)]
        {
            let _ = (driver, session_id);
            crate::interactive_desktop::require_exact_window_observation_available()?;
            ensure_window_owner(process_id, window_handle)?;
            let preparation_id = preparation.as_ref()
                .map(dcc_cua_platform_windows::capture_preparation::PreparedEvidenceGuard::preparation_id)
                .transpose().map_err(crate::runtime::map_capture_preparation_error)?;
            let target = match preparation.as_ref() {
                Some(guard) => {
                    WindowsLiveTarget::new_prepared(guard, process_id, window_handle, stream_id)?
                }
                None => WindowsLiveTarget::new(process_id, window_handle, stream_id)?,
            };
            let fps = request.fps;
            let (sender, receiver) = watch::channel(LiveObservationStatus::default());
            let shutdown = LiveObservationShutdown::default();
            let publication_shutdown = shutdown.clone();
            let (publication, publications) = native_publication::channel(Arc::new(move || {
                publication_shutdown.wake_blocking();
            }));
            let refresh = FrameRefresh::default();
            let task = tokio::spawn(run_capture_loop(NativeCaptureLoop {
                refresh: refresh.clone(),
                target,
                preparation,
                capture_exclusion,
                recording_authorization,
                fps,
                started_interrupt_generation: interrupt_generation(),
                sender,
                shutdown: shutdown.clone(),
                publications,
            }));
            let mut observation = Self {
                stream_id,
                fps,
                max_dimension: request.max_dimension,
                decision_boundary: None,
                receiver,
                shutdown,
                task,
                encoded_cache: Arc::new(Mutex::new(None)),
                pixel_snapshot_limit: None,
                refresh,
                publication,
                preparation_id,
            };
            wait_for_latest_frame(&mut observation.receiver, None, FIRST_FRAME_TIMEOUT).await?;
            Ok(observation)
        }
    }

    #[cfg(windows)]
    pub(crate) fn preparation_id(&self) -> Option<[u8; 16]> {
        self.preparation_id
    }

    pub(crate) fn encoded_cache(&self) -> EncodedPngCache {
        Arc::clone(&self.encoded_cache)
    }

    /// Only a caller's explicit live start opts native snapshots into the
    /// producer. A recorder may own the same worker without this permission.
    #[cfg(windows)]
    pub(crate) fn enable_pixel_snapshots(&mut self, max_dimension: u32) {
        self.pixel_snapshot_limit = self.preparation_id.is_none().then_some(max_dimension);
    }

    #[cfg(windows)]
    pub(crate) fn use_for_pixel_snapshot(&self, diagnostics: bool) -> bool {
        !diagnostics && self.pixel_snapshot_source_is_live(&self.receiver.borrow())
    }

    #[cfg(windows)]
    fn pixel_snapshot_source_is_live(&self, status: &LiveObservationStatus) -> bool {
        let Some(limit) = self.pixel_snapshot_limit else {
            return false;
        };
        // Only a known oversized image selects the independent physical
        // capture route. Propagate a paused, revoked or stopped live source.
        !self.is_active()
            || status.pause_reason.is_some()
            || status.terminal_reason.is_some()
            || status.latest.as_ref().is_none_or(|frame| {
                let (width, height) = frame.dimensions();
                width.max(height) <= limit
            })
    }

    pub(crate) async fn latest_after(
        &mut self,
        sequence: Option<u64>,
    ) -> ComputerUseResult<Arc<LiveObservationFrame>> {
        // A producer may stall after publishing a sequence that the consumer
        // has not seen. Freeze the cutoff once so slow readback can catch up.
        let cutoff = Instant::now().checked_sub(frame_interval(self.fps));
        self.latest_after_request(sequence, cutoff).await
    }

    /// The application can paint only once, before input suppression ends.
    /// An input-completion fence is not itself evidence of a new frame.
    /// Allow one real compositor delivery after a short scheduling interval.
    pub(crate) async fn latest_after_input(
        &mut self,
        sequence: Option<u64>,
    ) -> ComputerUseResult<Arc<LiveObservationFrame>> {
        let cutoff = Instant::now().checked_sub(frame_interval(self.fps));
        self.select_fresh(sequence, cutoff, true).await
    }

    pub(crate) async fn latest_after_request(
        &mut self,
        sequence: Option<u64>,
        requested_at: Option<Instant>,
    ) -> ComputerUseResult<Arc<LiveObservationFrame>> {
        self.select_fresh(sequence, requested_at, false).await
    }

    /// Synchronize a completed input mutation against the first post-input
    /// compositor frame matching `fence` (`DisplayFrameFence`).
    #[allow(dead_code)]
    pub(crate) async fn wait_for_display_fence(
        &mut self,
        fence: dcc_cua_protocol::display_fence::DisplayFrameFence,
        input_completed_at: Instant,
    ) -> ComputerUseResult<dcc_cua_protocol::display_fence::DisplayFenceOutcome> {
        use dcc_cua_protocol::display_fence::{
            DisplayFenceEvaluation, DisplayFenceInvalidation, DisplayFenceOutcome,
            DisplayFenceWaitReason, DisplayFrameCandidate,
        };
        fence.validate().map_err(|error| {
            ComputerUseError::new(ComputerUseErrorCode::InvalidAction, error.to_string())
        })?;
        let started = Instant::now();
        let deadline = tokio::time::Instant::now() + Duration::from_millis(fence.max_wait_ms);
        let started_interrupt = interrupt_generation();
        let mut saw_post_input_unchanged = false;
        let mut last_sequence = fence.min_sequence;

        loop {
            if interrupt_generation_changed(started_interrupt, interrupt_generation()) {
                return Ok(DisplayFenceOutcome::Invalidated {
                    reason: DisplayFenceInvalidation::UserInterrupted,
                    elapsed_ms: started.elapsed().as_millis() as u64,
                });
            }
            let (candidate, invalidated) = {
                let status = self.receiver.borrow_and_update();
                if status.terminal_reason.is_some() {
                    (None, Some(DisplayFenceInvalidation::SourceStopped))
                } else if status.pause_reason.is_some() {
                    (None, Some(DisplayFenceInvalidation::SourcePaused))
                } else if self.stream_id != fence.stream_id {
                    (None, Some(DisplayFenceInvalidation::StreamReplaced))
                } else if let Some(frame) = status.latest.as_ref() {
                    last_sequence = frame.sequence();
                    let wgc_timing = frame.wgc_timing();
                    let compositor_time_100ns = wgc_timing.map(|t| t.compositor_time_100ns);
                    let calibration_uncertainty_100ns =
                        wgc_timing.map_or(0, |t| (t.capture_uncertainty().as_nanos() / 100) as i64);
                    let rgb_digest =
                        if fence.require_pixel_change || fence.baseline_rgb_digest.is_some() {
                            Some(frame.rgb_digest())
                        } else {
                            frame.cached_rgb_digest()
                        };
                    (
                        Some(DisplayFrameCandidate {
                            stream_id: self.stream_id,
                            sequence: frame.sequence(),
                            compositor_time_100ns,
                            calibration_uncertainty_100ns,
                            fallback_captured_after_input: frame.captured_after(input_completed_at),
                            rgb_digest,
                        }),
                        None,
                    )
                } else {
                    (None, None)
                }
            };

            if let Some(reason) = invalidated {
                return Ok(DisplayFenceOutcome::Invalidated {
                    reason,
                    elapsed_ms: started.elapsed().as_millis() as u64,
                });
            }
            if let Some(candidate) = candidate {
                match fence.evaluate(candidate) {
                    DisplayFenceEvaluation::Satisfied(receipt) => {
                        return Ok(DisplayFenceOutcome::Satisfied {
                            receipt,
                            elapsed_ms: started.elapsed().as_millis() as u64,
                        });
                    }
                    DisplayFenceEvaluation::Invalidated { reason } => {
                        return Ok(DisplayFenceOutcome::Invalidated {
                            reason,
                            elapsed_ms: started.elapsed().as_millis() as u64,
                        });
                    }
                    DisplayFenceEvaluation::Waiting { reason } => {
                        if reason == DisplayFenceWaitReason::PixelsUnchanged {
                            saw_post_input_unchanged = true;
                        }
                    }
                }
            }
            if tokio::time::Instant::now() >= deadline {
                return Ok(DisplayFenceOutcome::TimedOut {
                    elapsed_ms: started.elapsed().as_millis() as u64,
                    last_sequence,
                    saw_post_input_frame_without_change: saw_post_input_unchanged,
                });
            }
            match tokio::time::timeout_at(deadline, self.receiver.changed()).await {
                Ok(Ok(())) => {}
                Ok(Err(_)) => {
                    return Ok(DisplayFenceOutcome::Invalidated {
                        reason: DisplayFenceInvalidation::SourceStopped,
                        elapsed_ms: started.elapsed().as_millis() as u64,
                    });
                }
                Err(_) => {
                    return Ok(DisplayFenceOutcome::TimedOut {
                        elapsed_ms: started.elapsed().as_millis() as u64,
                        last_sequence,
                        saw_post_input_frame_without_change: saw_post_input_unchanged,
                    });
                }
            }
        }
    }

    async fn select_fresh(
        &mut self,
        sequence: Option<u64>,
        requested_at: Option<Instant>,
        after_input: bool,
    ) -> ComputerUseResult<Arc<LiveObservationFrame>> {
        #[cfg(not(windows))]
        let _ = after_input;
        self.require_active_source()?;
        #[cfg(windows)]
        let grace = {
            let status = self.receiver.borrow();
            let age = status.latest.as_ref().and_then(|frame| {
                frame.wgc_timing()?;
                Some(frame.captured_at.elapsed())
            });
            FrameRefresh::grace(self.fps, after_input, age)
        };
        let wait = wait_for_fresh_frame(
            &mut self.receiver,
            sequence,
            self.decision_boundary.max(requested_at),
            FIRST_FRAME_TIMEOUT,
        );
        #[cfg(windows)]
        let frame = self.refresh.while_waiting(grace, wait).await?;
        #[cfg(not(windows))]
        let frame = wait.await?;
        self.require_active_source()?;
        Ok(frame)
    }

    /// The time floor belongs to this producer only. Replacing a stream
    /// discards both its clock boundary and its sequence space.
    pub(crate) fn mark_decision_boundary(&mut self) -> Option<LiveObservationFence> {
        self.decision_boundary = Some(Instant::now());
        self.latest_fence()
    }

    #[cfg(windows)]
    pub(crate) async fn validate_native_publication(
        &self,
        check: NativePublicationCheck,
    ) -> ComputerUseResult<()> {
        if !self.is_active() || check.metadata.stream_id != self.stream_id {
            return Err(ComputerUseError::new(
                ComputerUseErrorCode::CaptureFailed,
                "native publication belongs to a stopped or different stream",
            ));
        }
        self.validate_frame_eligibility(check.metadata.sequence)?;
        let deadline = Instant::now() + NATIVE_PUBLICATION_TIMEOUT;
        let metadata = check.metadata;
        let pending = self
            .publication
            .submit(check, metadata, deadline)
            .map_err(native_publication_failure)?;
        let result = pending.result().await.map_err(native_publication_failure)?;
        if !self.is_active() {
            return Err(native_publication_failure(
                native_publication::Failure::Stopped,
            ));
        }
        result
    }

    pub(crate) fn latest_fence(&self) -> Option<LiveObservationFence> {
        self.receiver
            .borrow()
            .latest()
            .map(|frame| LiveObservationFence::new(self.stream_id, frame.sequence()))
    }

    pub(crate) fn validate_frame_eligibility(&self, sequence: u64) -> ComputerUseResult<()> {
        self.receiver
            .borrow()
            .validate_frame_eligibility(sequence)?;
        self.require_active_source()
    }

    fn require_active_source(&self) -> ComputerUseResult<()> {
        if self.is_active() {
            return Ok(());
        }
        Err(self.receiver.borrow().terminal_error().unwrap_or_else(|| {
            ComputerUseError::new(
                ComputerUseErrorCode::CaptureFailed,
                "the live observation source stopped before publication",
            )
        }))
    }

    pub(crate) const fn stream_id(&self) -> u64 {
        self.stream_id
    }

    pub(crate) fn state(&self) -> Value {
        // Do not hold the producer's watch lock while serializing diagnostics.
        let status = self.receiver.borrow().clone();
        let mut state = status.as_json(self.is_active(), self.fps);
        state["stream_id"] = json!(self.stream_id);
        #[cfg(windows)]
        if let Some(limit) = self.pixel_snapshot_limit {
            state["pixel_snapshot_limit"] = json!(limit);
            state["pixel_snapshot_source"] =
                json!(if self.pixel_snapshot_source_is_live(&status) {
                    "live_observation"
                } else {
                    "exact_capture"
                });
        }
        state
    }

    #[cfg_attr(not(windows), allow(dead_code))]
    pub(crate) fn is_active(&self) -> bool {
        !self.shutdown.is_requested() && !self.task.is_finished()
    }

    pub(crate) fn subscribe(&self) -> watch::Receiver<LiveObservationStatus> {
        self.receiver.clone()
    }

    pub(crate) fn subscribe_showcase(
        &self,
    ) -> watch::Receiver<dcc_cua_showcase::LiveObservationStatus> {
        showcase_subscription(self.subscribe())
    }

    pub(crate) const fn fps(&self) -> u32 {
        self.fps
    }

    pub(crate) const fn max_dimension(&self) -> u32 {
        #[cfg(windows)]
        if let Some(limit) = self.pixel_snapshot_limit {
            return limit;
        }
        self.max_dimension
    }

    #[cfg(target_os = "linux")]
    pub(crate) fn update_max_dimension(&mut self, max_dimension: u32) {
        self.max_dimension = max_dimension;
    }

    pub(crate) async fn stop(mut self) -> Value {
        self.shutdown.request();
        let joined = (&mut self.task).await;
        let mut state = self.receiver.borrow().as_json(false, self.fps);
        state["stream_id"] = json!(self.stream_id);
        if let Err(error) = joined {
            state["cleanup_complete"] = json!(false);
            state["cleanup_pending"] = json!(true);
            state["cleanup_error"] = json!(format!(
                "live observation worker did not acknowledge shutdown: {error}"
            ));
        } else {
            state["cleanup_complete"] = json!(true);
            state["cleanup_pending"] = json!(false);
        }
        state
    }
}

pub(crate) fn showcase_subscription(
    mut source: watch::Receiver<LiveObservationStatus>,
) -> watch::Receiver<dcc_cua_showcase::LiveObservationStatus> {
    let initial = project_showcase_status(&source.borrow_and_update());
    let (sender, receiver) = watch::channel(initial);
    tokio::spawn(async move {
        loop {
            tokio::select! {
                () = sender.closed() => break,
                changed = source.changed() => {
                    if changed.is_err() {
                        break;
                    }
                    // The recorder can hold its own read lock. Never block
                    // the WGC owner while waiting to publish downstream.
                    let projected = project_showcase_status(&source.borrow_and_update());
                    sender.send_replace(projected);
                }
            }
        }
    });
    receiver
}

pub(crate) fn project_showcase_status(
    status: &LiveObservationStatus,
) -> dcc_cua_showcase::LiveObservationStatus {
    let latest = status.latest().map(|frame| {
        let (width, height) = frame.dimensions();
        Arc::new(
            dcc_cua_showcase::LiveObservationFrame::from_parts(
                frame.sequence(),
                frame.shared_bgra(),
                width,
                height,
                frame.captured_at_ms(),
                frame.captured_at(),
            )
            .with_provenance(frame.provenance().clone()),
        )
    });
    dcc_cua_showcase::LiveObservationStatus::projected(
        latest,
        status.pause_reason(),
        status.terminal_reason(),
    )
    .with_pause_sequence_fence(status.pause_sequence_fence)
}

#[cfg(not(windows))]
struct PortableCaptureTarget {
    driver: ComputerUseDriver,
    session_id: String,
    process_id: u32,
    window_handle: u64,
    recording_authorization: Option<Arc<dcc_cua_showcase::RecordingAuthorization>>,
}

#[cfg(any(not(windows), test))]
fn with_portable_capture_authorization<T>(
    authorization: Option<&dcc_cua_showcase::RecordingAuthorization>,
    sender: &watch::Sender<LiveObservationStatus>,
    work: impl FnOnce() -> T,
) -> Option<T> {
    let result = match authorization {
        Some(authorization) => authorization.with_active(work),
        None => Ok(work()),
    };
    if result.is_err() {
        record_portable_authorization_error(sender);
    }
    result.ok()
}

#[cfg(any(not(windows), test))]
fn record_portable_authorization_error(sender: &watch::Sender<LiveObservationStatus>) {
    sender.send_modify(|status| {
        status.record_terminal_error(&ComputerUseError::new(
            ComputerUseErrorCode::InvalidAction,
            "live capture task authorization expired or was revoked",
        ));
        status.latest = None;
    });
}

#[cfg(not(windows))]
async fn run_portable_capture_loop(
    target: PortableCaptureTarget,
    fps: u32,
    started_interrupt_generation: u64,
    sender: watch::Sender<LiveObservationStatus>,
    shutdown: LiveObservationShutdown,
) {
    let interval = frame_interval(fps);
    let mut sequence = 0_u64;
    let authorization = target.recording_authorization.as_deref();
    loop {
        if shutdown.is_requested()
            || sender.is_closed()
            || interrupt_generation_changed(started_interrupt_generation, interrupt_generation())
        {
            return;
        }
        if with_portable_capture_authorization(authorization, &sender, || ()).is_none() {
            return;
        }
        let capture_started = Instant::now();
        let capture = target.driver.capture_exact_window_png(
            target.process_id,
            target.window_handle,
            &target.session_id,
        );
        let capture = tokio::select! {
            () = shutdown.cancelled() => return,
            result = capture => result.and_then(|png| {
                LiveObservationFrame::from_png(
                    sequence.saturating_add(1),
                    png,
                    capture_started,
                )
            }),
        };
        if with_portable_capture_authorization(authorization, &sender, || ()).is_none() {
            return;
        }
        match capture {
            Ok(frame) => {
                sequence = frame.sequence();
                if with_portable_capture_authorization(authorization, &sender, || {
                    sender.send_modify(|status| {
                        status.publish_frame(
                            frame,
                            capture_started.elapsed(),
                            "driver_png_decode_preserved",
                        );
                    })
                })
                .is_none()
                {
                    return;
                }
            }
            Err(error) => match capture_failure_disposition(error) {
                CaptureFailureDisposition::Terminal(error) => {
                    sender.send_modify(|status| status.record_terminal_error(&error));
                    return;
                }
                CaptureFailureDisposition::Pause(error) => {
                    sender.send_modify(|status| status.record_paused_error(&error));
                    tokio::select! {
                        () = shutdown.cancelled() => return,
                        () = tokio::time::sleep(PAUSE_RETRY_INTERVAL) => {}
                    }
                    continue;
                }
                CaptureFailureDisposition::Retry(error) => {
                    sender.send_modify(|status| status.record_error(error.message));
                }
            },
        }
        tokio::select! {
            () = shutdown.cancelled() => return,
            () = tokio::time::sleep(interval.saturating_sub(capture_started.elapsed())) => {}
        }
    }
}

pub(crate) fn terminal_capture_error(error: &ComputerUseError) -> bool {
    error
        .details
        .as_ref()
        .is_some_and(|details| details.capture_preparation.is_some())
        || matches!(
            error.code,
            ComputerUseErrorCode::MissingWindow | ComputerUseErrorCode::InvalidTarget
        )
}

fn pause_capture_error(error: &ComputerUseError) -> bool {
    error.code == ComputerUseErrorCode::InteractiveDesktopUnavailable
}

#[cfg(any(not(windows), test))]
#[derive(Debug)]
pub(crate) enum CaptureFailureDisposition {
    Retry(ComputerUseError),
    Pause(ComputerUseError),
    Terminal(ComputerUseError),
}

#[cfg(any(not(windows), test))]
pub(crate) fn capture_failure_disposition(error: ComputerUseError) -> CaptureFailureDisposition {
    if pause_capture_error(&error) {
        CaptureFailureDisposition::Pause(error)
    } else if terminal_capture_error(&error) {
        CaptureFailureDisposition::Terminal(error)
    } else {
        CaptureFailureDisposition::Retry(error)
    }
}

#[cfg(any(not(windows), test))]
pub(crate) fn decode_png_to_bgra(data: &[u8]) -> ComputerUseResult<(Vec<u8>, u32, u32)> {
    let mut decoder = png::Decoder::new(Cursor::new(data));
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = decoder.read_info().map_err(capture_error)?;
    let mut decoded = vec![0; reader.output_buffer_size()];
    let info = reader.next_frame(&mut decoded).map_err(capture_error)?;
    let pixels = &decoded[..info.buffer_size()];
    let pixel_count = usize::try_from(info.width)
        .ok()
        .and_then(|width| {
            usize::try_from(info.height)
                .ok()
                .map(|height| width * height)
        })
        .ok_or_else(|| capture_error("PNG dimensions overflow"))?;
    let mut bgra = Vec::with_capacity(pixel_count * 4);
    match info.color_type {
        png::ColorType::Rgba => pixels.as_chunks::<4>().0.iter().for_each(|pixel| {
            bgra.extend_from_slice(&[pixel[2], pixel[1], pixel[0], pixel[3]]);
        }),
        png::ColorType::Rgb => pixels.as_chunks::<3>().0.iter().for_each(|pixel| {
            bgra.extend_from_slice(&[pixel[2], pixel[1], pixel[0], 255]);
        }),
        png::ColorType::Grayscale => pixels.iter().for_each(|value| {
            bgra.extend_from_slice(&[*value, *value, *value, 255]);
        }),
        png::ColorType::GrayscaleAlpha => pixels.as_chunks::<2>().0.iter().for_each(|pixel| {
            bgra.extend_from_slice(&[pixel[0], pixel[0], pixel[0], pixel[1]]);
        }),
        png::ColorType::Indexed => {
            return Err(capture_error("indexed PNG was not expanded by the decoder"));
        }
    }
    if bgra.len() != pixel_count * 4 {
        return Err(capture_error("PNG pixel buffer has an invalid length"));
    }
    Ok((bgra, info.width, info.height))
}

#[cfg(any(not(windows), test))]
fn capture_error(error: impl std::fmt::Display) -> ComputerUseError {
    ComputerUseError::new(ComputerUseErrorCode::CaptureFailed, error.to_string())
}

impl Drop for LiveObservation {
    fn drop(&mut self) {
        self.shutdown.request();
        // Do not abort the async owner. Its blocking native read owns the
        // RecordingAdmission and releases it before returning, so lease
        // revocation cannot acknowledge before that read finishes. The
        // shutdown flag prevents publication after the owner notices it.
    }
}

#[cfg(windows)]
struct NativeCaptureLoop {
    refresh: FrameRefresh,
    target: WindowsLiveTarget,
    preparation: Option<dcc_cua_platform_windows::capture_preparation::PreparedEvidenceGuard>,
    capture_exclusion: Option<crate::execution_fence::CaptureExclusionSource>,
    recording_authorization: Option<Arc<dcc_cua_showcase::RecordingAuthorization>>,
    fps: u32,
    started_interrupt_generation: u64,
    sender: watch::Sender<LiveObservationStatus>,
    shutdown: LiveObservationShutdown,
    publications: PublicationInbox<NativePublicationCheck, ComputerUseResult<()>>,
}

#[cfg(windows)]
async fn run_capture_loop(context: NativeCaptureLoop) {
    let join_error_sender = context.sender.clone();
    if let Err(error) = tokio::task::spawn_blocking(move || {
        if context.fps >= 24 {
            dcc_cua_platform_windows::with_capture_priority(|| run_windows_capture_loop(context))
        } else {
            run_windows_capture_loop(context)
        }
    })
    .await
    {
        let error = ComputerUseError::new(
            ComputerUseErrorCode::CaptureFailed,
            format!("exact-window capture worker failed: {error}"),
        );
        join_error_sender.send_modify(|status| {
            status.record_terminal_error(&error);
        });
    }
}

#[cfg(windows)]
fn ensure_window_owner(process_id: u32, window_handle: u64) -> ComputerUseResult<()> {
    if windows_window_process_id(window_handle)? != process_id {
        return Err(ComputerUseError::new(
            ComputerUseErrorCode::InvalidTarget,
            "live observation target process identity changed",
        ));
    }
    Ok(())
}
