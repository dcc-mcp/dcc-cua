//! Pure cross-platform 60fps spring-physics, autonomous path/progress ramp,
//! LOD promotion, and 2D anti-collision layout state for parallel Swarm Cursors.
//! Completely decoupled from rendering and input execution.

use std::collections::{BTreeMap, HashSet, VecDeque};
use std::time::{Duration, Instant};

use dcc_cua_protocol::swarm_cursors::{
    DEFAULT_CURSOR_TTL_MS, SwarmCursorEffect, SwarmCursorEvent, SwarmCursorImpression,
    SwarmCursorLod, SwarmCursorSpace, SwarmCursorStyle, SwarmCursorTool, SwarmCustomElement,
    SwarmDockMode, SwarmGoopCrown, SwarmGoopMood, SwarmOverlaySettings, SwarmSignalSlot,
    SwarmSkinSpec, parse_hex_rgb,
};

use super::dynamics::CompanionDynamics;
use super::sprites::SpriteCache;

const MAX_TRAIL_POINTS: usize = 14;
const MAX_PULSES: usize = 4;
const PULSE_DURATION_SECS: f32 = 0.52;
const HANDOFF_DURATION_SECS: f32 = 1.65;
pub(crate) const ENTER_DURATION_SECS: f32 = 0.38;
pub(crate) const EXIT_DURATION_SECS: f32 = 0.36;
const AUTO_WAIT_IDLE_SECS: f32 = 1.8;
pub(crate) const CLICK_RAY_DURATION_SECS: f32 = 0.50;
pub(crate) const PORTAL_WARP_DURATION_SECS: f32 = 0.65;
pub(crate) const TYPING_BURST_DURATION_SECS: f32 = 0.90;
const SAFE_PATROL_WAIT_SECS: f32 = 2.6;
const SAFE_PATROL_WALK_SECS: f32 = 4.2;
const SAFE_PATROL_SPEED_PX_S: f32 = 38.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CursorLifecycle {
    Entering,
    Active,
    Waiting,
    Completing,
    Exiting,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct TrailSample {
    pub x: f32,
    pub y: f32,
    pub age_secs: f32,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct PulseWave {
    pub x: f32,
    pub y: f32,
    pub age_secs: f32,
}

#[derive(Debug, Clone)]
pub(crate) struct ActiveSwarmCursor {
    pub agent_id: String,
    pub name: String,
    pub role: Option<String>,
    pub rgb: (u8, u8, u8),
    pub tool: SwarmCursorTool,
    pub verb: Option<String>,
    pub detail: Option<String>,
    pub target_progress: Option<f32>,
    pub progress_start: f32,
    pub progress_ramp_elapsed: f32,
    pub progress_ramp_duration: f32,
    pub display_progress: f32,
    pub keys: Vec<String>,

    // Current spring-interpolated overlay-local coordinates
    pub x: f64,
    pub y: f64,
    pub vx: f64,
    pub vy: f64,
    pub target_x: f64,
    pub target_y: f64,

    // Autonomous multi-waypoint motion path in overlay-local pixels
    pub path_points: Vec<[f64; 2]>,
    pub path_elapsed: f32,
    pub path_duration: f32,

    // Optional overlay-local target highlight, zone claim, rubber-band & handoff arc
    pub highlight_rect: Option<[f32; 4]>,
    pub zone_rect: Option<[f32; 4]>,
    pub rubber_band_from: Option<[f32; 2]>,
    pub handoff_from: Option<[f32; 2]>,
    pub handoff_age_secs: f32,

    pub trail: VecDeque<TrailSample>,
    pub pulses: Vec<PulseWave>,
    pub last_event_at: Instant,
    pub detail_updated_at: Instant,
    pub ttl: Duration,
    pub opacity: f32,
    pub detail_opacity: f32,
    pub anim_phase: f32,
    /// Monotonic lifetime clock in seconds for smooth spritesheet atlas frame stepping.
    pub elapsed_secs: f32,

    // Companion physics, skin-driven SubD morphing, expression & DCC signal slot state
    pub mood: SwarmGoopMood,
    pub crown: SwarmGoopCrown,
    pub latch_anchor: Option<[f32; 2]>,
    pub look_at: Option<[f32; 2]>,
    pub click_ray_target: Option<[f32; 2]>,
    pub click_ray_age: f32,
    pub hold_progress: Option<f32>,
    pub hold_target: Option<[f32; 2]>,
    pub dock_anchor: Option<[f32; 2]>,
    pub safe_zone_patrol: bool,
    pub patrol_dir: f32,
    pub patrol_clock: f32,
    pub deep_wait_secs: f32,
    pub typing_burst_age: f32,
    pub portal_edge_pos: Option<[f32; 2]>,
    pub portal_entry_age: f32,
    pub window_bounds: [f32; 2],
    pub goop_radius: f32,
    /// Target radius that `goop_radius` smoothly springs toward for dynamic multi-size hierarchies.
    pub target_radius: f32,
    pub parent_id: Option<String>,
    pub signal: Option<SwarmSignalSlot>,
    /// Live declarative custom FX elements attached to this cursor.
    pub custom_fx: Vec<SwarmCustomElement>,
    /// Live spring-interpolated Subdivision roundness ratio (`0.14` = SubD-0 sharp cube .. `0.74` = SubD-3 soft puff).
    pub subd_ratio: f32,
    pub look_dx: f32,
    pub look_dy: f32,
    pub blink_timer: f32,
    /// Seconds elapsed since entering `Happy` / `Done` celebration (drives Voxy's original hop + voxel confetti!).
    pub celebrate_age: f32,
    pub lifecycle: CursorLifecycle,
    pub lifecycle_age: f32,
    pub lifecycle_scale: f32,
    pub lifecycle_y_offset: f32,
    pub was_tethered: bool,
    pub snap_droplet: Option<[f32; 4]>, // [x, y, radius, age_secs]
    /// Second-order soft-body squash/recoil/melt/explode/barrier dynamics.
    pub dynamics: CompanionDynamics,
}

#[derive(Debug)]
pub(crate) struct SwarmSceneState {
    pub cursors: BTreeMap<String, ActiveSwarmCursor>,
    pub cursor_style: SwarmCursorStyle,
    pub skin: SwarmSkinSpec,
    pub sprite_cache: SpriteCache,
    pub lod_mode: SwarmCursorLod,
    pub dock_mode: SwarmDockMode,
    pub hud_title: Option<String>,
    pub metrics_text: Option<String>,
    pub cursor_scale: f32,
    pub font_scale: f32,
    pub adaptive_resolution: bool,
    pub reference_height: u32,
    pub safe_zone_patrol_enabled: bool,
    pub target_is_fullscreen_or_topmost: bool,
}

impl Default for SwarmSceneState {
    fn default() -> Self {
        Self {
            cursors: BTreeMap::new(),
            cursor_style: SwarmCursorStyle::default(),
            skin: SwarmSkinSpec::default(),
            sprite_cache: SpriteCache::default(),
            lod_mode: SwarmCursorLod::default(),
            dock_mode: SwarmDockMode::default(),
            hud_title: None,
            metrics_text: None,
            cursor_scale: 1.0,
            font_scale: 1.0,
            adaptive_resolution: true,
            reference_height: dcc_cua_protocol::swarm_cursors::DEFAULT_REFERENCE_HEIGHT,
            safe_zone_patrol_enabled: false,
            target_is_fullscreen_or_topmost: false,
        }
    }
}

/// Compute the target Subdivision corner-roundness ratio (`0.14` = crisp SubD-0 voxel .. `0.74` = plush SubD-3).
pub(crate) fn target_subd_ratio(
    signal: Option<&SwarmSignalSlot>,
    mood: SwarmGoopMood,
    subd_idle: f32,
    subd_work: f32,
) -> f32 {
    if let Some(sig) = signal {
        if let Some(lvl) = sig.subd_level {
            return match lvl {
                0 => 0.14,
                1 => 0.34,
                2 => 0.54,
                _ => 0.74,
            };
        }
        match sig.impression {
            SwarmCursorImpression::Smooth => return 0.76,
            SwarmCursorImpression::Bevel
            | SwarmCursorImpression::Extrude
            | SwarmCursorImpression::Boolean
            | SwarmCursorImpression::Click => return 0.28,
            SwarmCursorImpression::Sculpt | SwarmCursorImpression::Done => {
                return subd_idle.max(0.62);
            }
            SwarmCursorImpression::Type => return 0.24,
            _ => {}
        }
    }
    match mood {
        SwarmGoopMood::Work | SwarmGoopMood::Warn => subd_work,
        _ => subd_idle,
    }
}

/// Resolve an event point from `space` into overlay-local pixels.
pub(crate) fn resolve_point(
    space: SwarmCursorSpace,
    x: f64,
    y: f64,
    overlay_rect: [i32; 4],
) -> (f64, f64) {
    let [left, top, width, height] = overlay_rect;
    let w = f64::from(width.max(1));
    let h = f64::from(height.max(1));
    match space {
        SwarmCursorSpace::WindowNormalized => (x * w, y * h),
        SwarmCursorSpace::WindowPx => (x, y),
        SwarmCursorSpace::ScreenPx => (x - f64::from(left), y - f64::from(top)),
    }
}

pub(crate) fn resolve_rect(
    space: SwarmCursorSpace,
    rect: [f64; 4],
    overlay_rect: [i32; 4],
) -> [f32; 4] {
    let [left, top, width, height] = overlay_rect;
    let w = f64::from(width.max(1));
    let h = f64::from(height.max(1));
    match space {
        SwarmCursorSpace::WindowNormalized => [
            (rect[0] * w) as f32,
            (rect[1] * h) as f32,
            (rect[2] * w) as f32,
            (rect[3] * h) as f32,
        ],
        SwarmCursorSpace::WindowPx => [
            rect[0] as f32,
            rect[1] as f32,
            rect[2] as f32,
            rect[3] as f32,
        ],
        SwarmCursorSpace::ScreenPx => [
            (rect[0] - f64::from(left)) as f32,
            (rect[1] - f64::from(top)) as f32,
            rect[2] as f32,
            rect[3] as f32,
        ],
    }
}

impl SwarmSceneState {
    pub(crate) fn apply_settings(&mut self, settings: SwarmOverlaySettings) {
        let normalized = settings.normalized();
        if let Some(style) = normalized.cursor_style {
            self.cursor_style = style;
            // Sync built-in preset body shape when style changes without an explicit custom skin
            if normalized.skin.is_none() && normalized.skin_name.is_none() {
                match style {
                    SwarmCursorStyle::Voxy => self.skin = SwarmSkinSpec::voxy_default(),
                    SwarmCursorStyle::Hexie => self.skin = SwarmSkinSpec::hexie_preset(),
                    SwarmCursorStyle::Nody => self.skin = SwarmSkinSpec::nody_preset(),
                    SwarmCursorStyle::Goop => self.skin = SwarmSkinSpec::goop_preset(),
                    SwarmCursorStyle::Classic => {}
                }
            }
        }
        if let Some(skin_name) = normalized.skin_name.as_deref() {
            if let Some(preset) = SwarmSkinSpec::from_preset_name(skin_name) {
                self.skin = preset;
            } else if normalized.skin.is_none()
                && let Ok(loaded) = super::load_skin_spec_source(skin_name)
            {
                self.skin = loaded;
            }
        }
        if let Some(skin) = normalized.skin {
            self.skin = skin;
        }
        self.sprite_cache.sync_for_skin(&self.skin);
        if let Some(lod) = normalized.lod {
            self.lod_mode = lod;
        }
        if let Some(dock) = normalized.dock {
            self.dock_mode = dock;
        }
        if normalized.hud_title.is_some() {
            self.hud_title = normalized.hud_title;
        }
        if normalized.metrics_text.is_some() {
            self.metrics_text = normalized.metrics_text;
        }
        if let Some(cs) = normalized.cursor_scale {
            self.cursor_scale = cs;
        }
        if let Some(patrol) = normalized.safe_zone_patrol {
            self.safe_zone_patrol_enabled = patrol;
        }
        if let Some(fs) = normalized.font_scale {
            self.font_scale = fs;
        }
        if let Some(ar) = normalized.adaptive_resolution {
            self.adaptive_resolution = ar;
        }
        if let Some(rh) = normalized.reference_height {
            self.reference_height = rh;
        }
    }

    /// Resolve effective visual LOD given current active cursor count.
    #[must_use]
    pub(crate) fn effective_lod(&self) -> SwarmCursorLod {
        match self.lod_mode {
            SwarmCursorLod::Auto => {
                let n = self.cursors.len();
                if n <= 4 {
                    SwarmCursorLod::Full
                } else if n <= 9 {
                    SwarmCursorLod::Compact
                } else {
                    SwarmCursorLod::Hive
                }
            }
            explicit => explicit,
        }
    }

    /// Return up to `max_focal` most recently updated active agent IDs.
    #[must_use]
    pub(crate) fn focal_agent_ids(&self, max_focal: usize) -> HashSet<String> {
        let mut ranked: Vec<(&String, Instant)> = self
            .cursors
            .iter()
            .map(|(id, c)| (id, c.detail_updated_at.max(c.last_event_at)))
            .collect();
        ranked.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(b.0)));
        ranked
            .into_iter()
            .take(max_focal)
            .map(|(id, _)| id.clone())
            .collect()
    }

    pub(crate) fn apply_event(
        &mut self,
        event: SwarmCursorEvent,
        overlay_rect: [i32; 4],
        now: Instant,
    ) {
        if event.remove {
            if let Some(cursor) = self.cursors.get_mut(&event.agent_id)
                && cursor.lifecycle != CursorLifecycle::Exiting
            {
                cursor.lifecycle = CursorLifecycle::Exiting;
                cursor.lifecycle_age = 0.0;
                cursor.highlight_rect = None;
                cursor.rubber_band_from = None;
            }
            return;
        }
        let (tx, ty) = resolve_point(event.space, event.x, event.y, overlay_rect);
        let role_hint = event
            .role
            .as_deref()
            .or_else(|| event.signal.as_ref().and_then(|s| s.modifier.as_deref()));
        let imp_override = self.skin.resolve_impression_override(event.signal.as_ref());
        let imp_color_rgb = imp_override
            .and_then(|ov| ov.color.as_deref())
            .and_then(parse_hex_rgb);
        let imp_radius_scale = imp_override.and_then(|ov| ov.radius_scale).unwrap_or(1.0);
        let rgb = if self.cursor_style.uses_sdf_companion() {
            if let Some(explicit_rgb) = event.color.as_deref().and_then(parse_hex_rgb) {
                explicit_rgb
            } else if let Some(override_rgb) = imp_color_rgb {
                override_rgb
            } else {
                self.skin
                    .resolve_agent_rgb(&event.agent_id, None, role_hint)
            }
        } else {
            event.resolved_rgb()
        };
        let name = event.resolved_name().to_owned();
        let ttl = Duration::from_millis(event.ttl_ms.unwrap_or(DEFAULT_CURSOR_TTL_MS));
        let highlight_rect = event
            .highlight_rect
            .map(|r| resolve_rect(event.space, r, overlay_rect));
        let zone_rect = event
            .zone_rect
            .map(|r| resolve_rect(event.space, r, overlay_rect));
        let rubber_band_from = event.rubber_band_from.map(|[rx, ry]| {
            let (px, py) = resolve_point(event.space, rx, ry, overlay_rect);
            [px as f32, py as f32]
        });
        let handoff_from = event.handoff_from.map(|[hx, hy]| {
            let (px, py) = resolve_point(event.space, hx, hy, overlay_rect);
            [px as f32, py as f32]
        });
        let latch_anchor = event.latch_anchor.map(|[lx, ly]| {
            let (px, py) = resolve_point(event.space, lx, ly, overlay_rect);
            [px as f32, py as f32]
        });
        let look_at = event.look_at.map(|[lx, ly]| {
            let (px, py) = resolve_point(event.space, lx, ly, overlay_rect);
            [px as f32, py as f32]
        });
        let click_ray_target = event.click_ray_target.map(|[rx, ry]| {
            let (px, py) = resolve_point(event.space, rx, ry, overlay_rect);
            [px as f32, py as f32]
        });
        let dock_anchor = event.dock_anchor.map(|[dx, dy]| {
            let (px, py) = resolve_point(event.space, dx, dy, overlay_rect);
            [px as f32, py as f32]
        });
        let effective_look_at = look_at.or(click_ray_target);
        let is_hold_signal = event
            .signal
            .as_ref()
            .is_some_and(|s| s.impression == SwarmCursorImpression::Hold);
        let hold_progress = event
            .hold_progress
            .or_else(|| is_hold_signal.then_some(0.12));
        let hold_target = if hold_progress.is_some() {
            click_ray_target.or(Some([tx as f32, ty as f32]))
        } else {
            None
        };
        let win_bounds = [overlay_rect[2].max(1) as f32, overlay_rect[3].max(1) as f32];
        let portal_edge_pos = event.portal_from.map(|[sx, sy]| {
            // Project previous window center onto the nearest edge of this window for portal jump-in!
            let [left, top, width, height] = overlay_rect;
            let local_x = (sx - f64::from(left)) as f32;
            let local_y = (sy - f64::from(top)) as f32;
            let w = width.max(1) as f32;
            let h = height.max(1) as f32;
            let cx = local_x.clamp(16.0, (w - 16.0).max(16.0));
            let cy = local_y.clamp(16.0, (h - 16.0).max(16.0));
            if local_x < 0.0 {
                [8.0, cy]
            } else if local_x > w {
                [(w - 8.0).max(8.0), cy]
            } else if local_y < 0.0 {
                [cx, 8.0]
            } else if local_y > h {
                [cx, (h - 8.0).max(8.0)]
            } else {
                [cx, 8.0]
            }
        });
        let is_typing_ev = event.tool == SwarmCursorTool::Type
            || event
                .signal
                .as_ref()
                .is_some_and(|s| s.impression == SwarmCursorImpression::Type)
            || !event.keys.is_empty();
        // Expressive cartoon thought bubble supersedes raw detail when supplied.
        let effective_detail = event.thought.or(event.detail);
        let path_points: Vec<[f64; 2]> = event
            .path
            .iter()
            .map(|&[px, py]| {
                let (rx, ry) = resolve_point(event.space, px, py, overlay_rect);
                [rx, ry]
            })
            .collect();
        let path_duration = event
            .path_duration_ms
            .map_or(0.0, |ms| (ms as f32) / 1000.0);
        let trigger_pulse = matches!(
            event.effect,
            SwarmCursorEffect::Pulse | SwarmCursorEffect::KeyCombo
        );
        let progress_ramp_duration = event
            .progress_duration_ms
            .map_or(0.0, |ms| (ms as f32) / 1000.0);

        if let Some(cursor) = self.cursors.get_mut(&event.agent_id) {
            cursor.name = name;
            if event.role.is_some() {
                cursor.role = event.role;
            }
            if event.color.is_some() || imp_color_rgb.is_some() {
                cursor.rgb = rgb;
            }
            cursor.tool = event.tool;
            if event.verb.is_some() {
                cursor.verb = event.verb;
            }
            if effective_detail.is_some() {
                cursor.detail = effective_detail;
                cursor.detail_updated_at = now;
                cursor.detail_opacity = 1.0;
            }
            if let Some(target_ramp) = event.progress_target {
                let start_p = event.progress.unwrap_or(cursor.display_progress);
                cursor.display_progress = start_p;
                cursor.progress_start = start_p;
                cursor.target_progress = Some(target_ramp);
                cursor.progress_ramp_elapsed = 0.0;
                cursor.progress_ramp_duration = progress_ramp_duration.max(0.15);
            } else if event.progress.is_some() {
                cursor.target_progress = event.progress;
                cursor.progress_ramp_duration = 0.0;
            }
            cursor.keys = event.keys;
            if path_points.len() >= 2 && path_duration > 0.0 {
                cursor.path_points = path_points;
                cursor.path_elapsed = 0.0;
                cursor.path_duration = path_duration;
                cursor.target_x = cursor.path_points[0][0];
                cursor.target_y = cursor.path_points[0][1];
            } else {
                cursor.path_points.clear();
                cursor.path_duration = 0.0;
                cursor.target_x = tx;
                cursor.target_y = ty;
            }
            cursor.highlight_rect = highlight_rect;
            if zone_rect.is_some() {
                cursor.zone_rect = zone_rect;
            }
            cursor.rubber_band_from = rubber_band_from;
            if handoff_from.is_some() {
                cursor.handoff_from = handoff_from;
                cursor.handoff_age_secs = 0.0;
            }
            if let Some(mood) = event.mood {
                if mood == SwarmGoopMood::Happy && cursor.mood != SwarmGoopMood::Happy {
                    cursor.celebrate_age = 0.0;
                }
                cursor.mood = mood;
            }
            if let Some(crown) = event.crown {
                cursor.crown = crown;
            }
            if latch_anchor.is_some() {
                cursor.latch_anchor = latch_anchor;
            }
            if effective_look_at.is_some() {
                cursor.look_at = effective_look_at;
            }
            if let Some(ray) = click_ray_target {
                let rdx = ray[0] - cursor.x as f32;
                let rdy = ray[1] - cursor.y as f32;
                let rlen = rdx.hypot(rdy).max(1.0);
                cursor.dynamics.trigger_laser_recoil(rdx / rlen, rdy / rlen);
                cursor.click_ray_target = Some(ray);
                cursor.click_ray_age = 0.0;
                if cursor.pulses.len() >= MAX_PULSES {
                    cursor.pulses.remove(0);
                }
                cursor.pulses.push(PulseWave {
                    x: ray[0],
                    y: ray[1],
                    age_secs: 0.0,
                });
            }
            cursor.hold_progress = hold_progress;
            cursor.hold_target = hold_target;
            if dock_anchor.is_some() {
                cursor.dock_anchor = dock_anchor;
            }
            if let Some(patrol) = event.safe_zone_patrol {
                cursor.safe_zone_patrol = patrol;
            }
            cursor.window_bounds = win_bounds;
            cursor.patrol_clock = 0.0;
            cursor.deep_wait_secs = 0.0;
            if is_typing_ev {
                cursor.typing_burst_age = 0.0;
            }
            if let Some(edge) = portal_edge_pos {
                cursor.portal_edge_pos = Some(edge);
                cursor.portal_entry_age = 0.0;
            }
            if let Some(radius) = event.radius {
                cursor.target_radius = (radius * imp_radius_scale).clamp(9.0, 56.0);
            } else if imp_override.and_then(|ov| ov.radius_scale).is_some() {
                let base = if cursor.parent_id.is_some() {
                    self.skin.swarm_split.sub_agent_radius
                } else {
                    self.skin.swarm_split.mother_radius
                };
                cursor.target_radius = (base * imp_radius_scale).clamp(9.0, 56.0);
            }
            if event.parent_id.is_some() {
                cursor.parent_id = event.parent_id;
            }
            let had_signal = event.signal.is_some();
            if let Some(sig) = event.signal {
                match sig.impression {
                    SwarmCursorImpression::Done => {
                        if event.mood.is_none() {
                            if cursor.mood != SwarmGoopMood::Happy {
                                cursor.celebrate_age = 0.0;
                            }
                            cursor.mood = SwarmGoopMood::Happy;
                        }
                        cursor.dynamics.kick_squash(6.0);
                    }
                    SwarmCursorImpression::Warn | SwarmCursorImpression::Glitch => {
                        if event.mood.is_none() {
                            cursor.mood = SwarmGoopMood::Warn;
                        }
                    }
                    SwarmCursorImpression::Permission => {
                        if event.mood.is_none() {
                            cursor.mood = SwarmGoopMood::Warn;
                        }
                        cursor.dynamics.trigger_permission_bump();
                    }
                    SwarmCursorImpression::Explode => {
                        cursor.dynamics.trigger_explode();
                    }
                    _ => {}
                }
                cursor.signal = Some(sig);
            }
            if !event.custom_fx.is_empty() {
                cursor.custom_fx = event.custom_fx;
            } else if had_signal {
                cursor.custom_fx.clear();
            }
            cursor.last_event_at = now;
            cursor.ttl = ttl;
            if cursor.lifecycle == CursorLifecycle::Exiting {
                // Re-awakened mid-exit: smoothly animate back in with ballistic bounce!
                cursor.lifecycle = CursorLifecycle::Entering;
                cursor.lifecycle_age = 0.0;
                cursor.dynamics.reset_for_enter();
            } else if cursor.lifecycle != CursorLifecycle::Entering {
                let is_done = cursor.mood == SwarmGoopMood::Happy
                    || cursor
                        .signal
                        .as_ref()
                        .is_some_and(|s| s.impression == SwarmCursorImpression::Done);
                let is_wait = cursor
                    .signal
                    .as_ref()
                    .is_some_and(|s| s.impression == SwarmCursorImpression::Wait);
                cursor.lifecycle = if is_done {
                    CursorLifecycle::Completing
                } else if is_wait {
                    CursorLifecycle::Waiting
                } else {
                    CursorLifecycle::Active
                };
            }
            cursor.opacity = if cursor.lifecycle == CursorLifecycle::Entering {
                cursor.opacity.max(0.05)
            } else {
                1.0
            };
            if trigger_pulse {
                if cursor.pulses.len() >= MAX_PULSES {
                    cursor.pulses.remove(0);
                }
                cursor.pulses.push(PulseWave {
                    x: cursor.target_x as f32,
                    y: cursor.target_y as f32,
                    age_secs: 0.0,
                });
            }
        } else {
            let mut pulses = Vec::new();
            // When splitting out of a Mother companion (`parent_id`), spawn at Mother's
            // live position so spring + pairwise `smin` physically peels the sub-agent off!
            let parent_origin = event
                .parent_id
                .as_deref()
                .and_then(|pid| self.cursors.get(pid))
                .map(|mother| (mother.x, mother.y));
            let (init_x, init_y, goal_x, goal_y) = if path_points.len() >= 2 && path_duration > 0.0
            {
                let (sx, sy) = parent_origin.unwrap_or((path_points[0][0], path_points[0][1]));
                (sx, sy, path_points[0][0], path_points[0][1])
            } else if let Some((px, py)) = parent_origin {
                (px, py, tx, ty)
            } else if let Some([ex, ey]) = portal_edge_pos {
                // Warp in from the exact window edge facing the previous window!
                (f64::from(ex), f64::from(ey), tx, ty)
            } else {
                (tx, ty, tx, ty)
            };
            if trigger_pulse {
                pulses.push(PulseWave {
                    x: goal_x as f32,
                    y: goal_y as f32,
                    age_secs: 0.0,
                });
            }
            let init_progress = event.progress.unwrap_or(0.0);
            let target_progress = event.progress_target.or(event.progress);
            let ramp_dur = if event.progress_target.is_some() {
                progress_ramp_duration.max(0.15)
            } else {
                0.0
            };
            let default_radius = if event.parent_id.is_some() {
                self.skin.swarm_split.sub_agent_radius
            } else {
                self.skin.swarm_split.mother_radius
            };
            let init_mood =
                event
                    .mood
                    .unwrap_or_else(|| match event.signal.as_ref().map(|s| s.impression) {
                        Some(SwarmCursorImpression::Done) => SwarmGoopMood::Happy,
                        Some(
                            SwarmCursorImpression::Warn
                            | SwarmCursorImpression::Permission
                            | SwarmCursorImpression::Glitch,
                        ) => SwarmGoopMood::Warn,
                        Some(SwarmCursorImpression::Idle) | None => SwarmGoopMood::Idle,
                        Some(_) => SwarmGoopMood::Work,
                    });
            let mut init_dynamics = CompanionDynamics::default();
            match event.signal.as_ref().map(|s| s.impression) {
                Some(SwarmCursorImpression::Explode) => init_dynamics.trigger_explode(),
                Some(SwarmCursorImpression::Permission) => init_dynamics.trigger_permission_bump(),
                Some(SwarmCursorImpression::Liquify) => init_dynamics.melt_amount = 0.25,
                _ => {}
            }
            if let Some(ray) = click_ray_target {
                let rdx = ray[0] - init_x as f32;
                let rdy = ray[1] - init_y as f32;
                let rlen = rdx.hypot(rdy).max(1.0);
                init_dynamics.trigger_laser_recoil(rdx / rlen, rdy / rlen);
            }
            let init_subd = target_subd_ratio(
                event.signal.as_ref(),
                init_mood,
                self.skin.geometry.subd_idle,
                self.skin.geometry.subd_work,
            );
            self.cursors.insert(
                event.agent_id.clone(),
                ActiveSwarmCursor {
                    agent_id: event.agent_id,
                    name,
                    role: event.role,
                    rgb,
                    tool: event.tool,
                    verb: event.verb,
                    detail: effective_detail,
                    target_progress,
                    progress_start: init_progress,
                    progress_ramp_elapsed: 0.0,
                    progress_ramp_duration: ramp_dur,
                    display_progress: init_progress,
                    keys: event.keys,
                    x: init_x,
                    y: init_y,
                    vx: 0.0,
                    vy: 0.0,
                    target_x: goal_x,
                    target_y: goal_y,
                    path_points: if path_points.len() >= 2 && path_duration > 0.0 {
                        path_points
                    } else {
                        Vec::new()
                    },
                    path_elapsed: 0.0,
                    path_duration: if path_duration > 0.0 {
                        path_duration
                    } else {
                        0.0
                    },
                    highlight_rect,
                    zone_rect,
                    rubber_band_from,
                    handoff_from,
                    handoff_age_secs: 0.0,
                    trail: VecDeque::with_capacity(MAX_TRAIL_POINTS),
                    pulses,
                    last_event_at: now,
                    detail_updated_at: now,
                    ttl,
                    opacity: 1.0,
                    detail_opacity: 1.0,
                    anim_phase: 0.0,
                    elapsed_secs: 0.0,
                    mood: init_mood,
                    crown: event.crown.unwrap_or(SwarmGoopCrown::None),
                    latch_anchor,
                    look_at: effective_look_at,
                    click_ray_target,
                    click_ray_age: 0.0,
                    hold_progress,
                    hold_target,
                    dock_anchor,
                    safe_zone_patrol: event
                        .safe_zone_patrol
                        .unwrap_or(self.safe_zone_patrol_enabled),
                    patrol_dir: 1.0,
                    patrol_clock: 0.0,
                    deep_wait_secs: 0.0,
                    typing_burst_age: if is_typing_ev {
                        0.0
                    } else {
                        TYPING_BURST_DURATION_SECS + 1.0
                    },
                    portal_edge_pos,
                    portal_entry_age: 0.0,
                    window_bounds: win_bounds,
                    goop_radius: (event.radius.unwrap_or(default_radius) * imp_radius_scale)
                        .clamp(9.0, 56.0),
                    target_radius: (event.radius.unwrap_or(default_radius) * imp_radius_scale)
                        .clamp(9.0, 56.0),
                    parent_id: event.parent_id,
                    signal: event.signal,
                    custom_fx: event.custom_fx,
                    subd_ratio: init_subd,
                    look_dx: 0.0,
                    look_dy: 0.15,
                    blink_timer: 0.0,
                    celebrate_age: 0.0,
                    lifecycle: CursorLifecycle::Entering,
                    lifecycle_age: 0.0,
                    lifecycle_scale: 1.0,
                    lifecycle_y_offset: 0.0,
                    was_tethered: latch_anchor.is_some(),
                    snap_droplet: None,
                    dynamics: init_dynamics,
                },
            );
        }
    }

    pub(crate) fn clear(&mut self) {
        self.cursors.clear();
    }

    /// Advance autonomous paths, progress ramps, spring physics, trails, pulses, and TTL fade.
    pub(crate) fn step(&mut self, dt_secs: f32, now: Instant) {
        let dt = f64::from(dt_secs.clamp(0.001, 0.05));
        let spring_omega = f64::from(self.skin.motion.spring_omega.clamp(8.0, 48.0));
        let blink_interval = self.skin.motion.blink_interval_secs;
        let mut expired = Vec::new();

        for (id, cursor) in &mut self.cursors {
            cursor.anim_phase = (cursor.anim_phase + dt_secs * 3.0) % std::f32::consts::TAU;
            cursor.elapsed_secs += dt_secs;

            // Advance autonomous multi-waypoint path if active
            if cursor.path_points.len() >= 2 && cursor.path_duration > 0.0 {
                cursor.path_elapsed = (cursor.path_elapsed + dt_secs).min(cursor.path_duration);
                let frac = (cursor.path_elapsed / cursor.path_duration).clamp(0.0, 1.0);
                // Smoothstep easing for organic human-like glide along path
                let eased = frac * frac * (3.0 - 2.0 * frac);
                let seg_f = eased * ((cursor.path_points.len() - 1) as f32);
                let idx = (seg_f.floor() as usize).min(cursor.path_points.len() - 2);
                let local_t = f64::from(seg_f - (idx as f32));
                let a = cursor.path_points[idx];
                let b = cursor.path_points[idx + 1];
                cursor.target_x = a[0] + (b[0] - a[0]) * local_t;
                cursor.target_y = a[1] + (b[1] - a[1]) * local_t;
                // Keep cursor alive while its autonomous path is actively running
                if cursor.path_elapsed < cursor.path_duration {
                    cursor.last_event_at = now;
                }
            }

            // Critically-damped spring integration (exact analytical step, configurable omega)
            let exp_factor = (-spring_omega * dt).exp();
            let dx = cursor.x - cursor.target_x;
            let dy = cursor.y - cursor.target_y;
            let new_dx = (dx + (cursor.vx + spring_omega * dx) * dt) * exp_factor;
            let new_dy = (dy + (cursor.vy + spring_omega * dy) * dt) * exp_factor;
            cursor.vx =
                (cursor.vx - spring_omega * (cursor.vx + spring_omega * dx) * dt) * exp_factor;
            cursor.vy =
                (cursor.vy - spring_omega * (cursor.vy + spring_omega * dy) * dt) * exp_factor;
            cursor.x = cursor.target_x + new_dx;
            cursor.y = cursor.target_y + new_dy;

            // Smooth autonomous progress ramp OR responsive exponential progress blend
            if let Some(target_p) = cursor.target_progress {
                if cursor.progress_ramp_duration > 0.0 {
                    cursor.progress_ramp_elapsed =
                        (cursor.progress_ramp_elapsed + dt_secs).min(cursor.progress_ramp_duration);
                    let u = (cursor.progress_ramp_elapsed / cursor.progress_ramp_duration)
                        .clamp(0.0, 1.0);
                    let eased = u * u * (3.0 - 2.0 * u);
                    cursor.display_progress =
                        cursor.progress_start + (target_p - cursor.progress_start) * eased;
                } else {
                    let blend = (dt_secs * 12.0).min(1.0);
                    cursor.display_progress += (target_p - cursor.display_progress) * blend;
                }
            }

            // Record motion trail sample when moving noticeably
            let speed_sq = cursor.vx * cursor.vx + cursor.vy * cursor.vy;
            if speed_sq > 600.0 {
                let should_push = cursor.trail.back().is_none_or(|last| {
                    let tx = cursor.x as f32 - last.x;
                    let ty = cursor.y as f32 - last.y;
                    tx * tx + ty * ty >= 30.0
                });
                if should_push {
                    if cursor.trail.len() >= MAX_TRAIL_POINTS {
                        cursor.trail.pop_front();
                    }
                    cursor.trail.push_back(TrailSample {
                        x: cursor.x as f32,
                        y: cursor.y as f32,
                        age_secs: 0.0,
                    });
                }
            }
            for sample in &mut cursor.trail {
                sample.age_secs += dt_secs;
            }
            while cursor.trail.front().is_some_and(|s| s.age_secs > 0.42) {
                cursor.trail.pop_front();
            }

            // Smoothly morph Voxy SubD corner ratio & dynamic radius toward active targets!
            let goal_subd = target_subd_ratio(
                cursor.signal.as_ref(),
                cursor.mood,
                self.skin.geometry.subd_idle,
                self.skin.geometry.subd_work,
            );
            let subd_blend = (dt_secs * 10.0).min(1.0);
            cursor.subd_ratio += (goal_subd - cursor.subd_ratio) * subd_blend;
            cursor.goop_radius += (cursor.target_radius - cursor.goop_radius) * subd_blend;
            if cursor.mood == SwarmGoopMood::Happy {
                cursor.celebrate_age = (cursor.celebrate_age + dt_secs).min(12.0);
            } else {
                cursor.celebrate_age = 0.0;
            }

            // Advance organic companion eye gaze, natural blink, and edge-peel snap droplet
            if blink_interval > 0.25 {
                cursor.blink_timer = (cursor.blink_timer + dt_secs) % blink_interval;
            } else {
                cursor.blink_timer = 0.0;
            }
            let (goal_lx, goal_ly) = if let Some([lx, ly]) = cursor.look_at {
                let ddx = lx - cursor.x as f32;
                let ddy = ly - cursor.y as f32;
                let len = ddx.hypot(ddy);
                if len > 4.0 {
                    (ddx / len, ddy / len)
                } else {
                    (0.0, 0.0)
                }
            } else {
                let spd = (cursor.vx as f32).hypot(cursor.vy as f32);
                if spd > 18.0 {
                    ((cursor.vx as f32) / spd, (cursor.vy as f32) / spd)
                } else {
                    (0.0, 0.12)
                }
            };
            let gaze_blend = (dt_secs * 14.0).min(1.0);
            cursor.look_dx += (goal_lx - cursor.look_dx) * gaze_blend;
            cursor.look_dy += (goal_ly - cursor.look_dy) * gaze_blend;

            if let Some([ax, ay]) = cursor.latch_anchor {
                let dist = (cursor.x as f32 - ax).hypot(cursor.y as f32 - ay);
                let snap_threshold = cursor.goop_radius * 4.6;
                let is_tethered = dist < snap_threshold;
                if cursor.was_tethered && !is_tethered {
                    // Just snapped free from window edge: spawn a tiny trailing goo droplet!
                    let mx = ax + (cursor.x as f32 - ax) * 0.58;
                    let my = ay + (cursor.y as f32 - ay) * 0.58;
                    cursor.snap_droplet = Some([mx, my, cursor.goop_radius * 0.24, 0.0]);
                }
                cursor.was_tethered = is_tethered;
            }
            if let Some(ref mut drop) = cursor.snap_droplet {
                drop[3] += dt_secs;
                // Gentle drift toward the Goop while shrinking away
                drop[0] += (cursor.x as f32 - drop[0]) * (dt_secs * 4.0).min(1.0);
                drop[1] += (cursor.y as f32 - drop[1]) * (dt_secs * 4.0).min(1.0);
                if drop[3] >= 0.55 {
                    cursor.snap_droplet = None;
                }
            }

            // Advance click pulse ripples & laser ray beam decay
            for pulse in &mut cursor.pulses {
                pulse.age_secs += dt_secs;
            }
            cursor.pulses.retain(|p| p.age_secs < PULSE_DURATION_SECS);
            if cursor.click_ray_target.is_some() {
                cursor.click_ray_age += dt_secs;
                if cursor.click_ray_age >= CLICK_RAY_DURATION_SECS {
                    cursor.click_ray_target = None;
                }
            }
            if cursor.portal_edge_pos.is_some() {
                cursor.portal_entry_age += dt_secs;
                if cursor.portal_entry_age >= PORTAL_WARP_DURATION_SECS {
                    cursor.portal_edge_pos = None;
                }
            }
            cursor.typing_burst_age =
                (cursor.typing_burst_age + dt_secs).min(TYPING_BURST_DURATION_SECS + 1.0);
            if cursor
                .signal
                .as_ref()
                .is_some_and(|s| s.impression == SwarmCursorImpression::Hold)
            {
                let next_p = (cursor.hold_progress.unwrap_or(0.0) + dt_secs * 0.85).min(1.0);
                cursor.hold_progress = Some(next_p);
                if cursor.hold_target.is_none() {
                    cursor.hold_target = Some([cursor.target_x as f32, cursor.target_y as f32]);
                }
            }

            // Advance handoff arc fade
            if cursor.handoff_from.is_some() {
                cursor.handoff_age_secs += dt_secs;
                if cursor.handoff_age_secs >= HANDOFF_DURATION_SECS {
                    cursor.handoff_from = None;
                }
            }

            // Auto-fade detail comment gently after 2.6s
            let detail_age = now
                .saturating_duration_since(cursor.detail_updated_at)
                .as_secs_f32();
            cursor.detail_opacity = if detail_age <= 2.6 {
                1.0
            } else {
                (1.0 - (detail_age - 2.6) / 0.6).clamp(0.0, 1.0)
            };

            // Lifecycle state machine: Entering -> Active <-> Waiting -> Completing -> Exiting
            cursor.lifecycle_age += dt_secs;
            let idle = now.saturating_duration_since(cursor.last_event_at);
            let idle_secs = idle.as_secs_f32();
            if cursor.lifecycle != CursorLifecycle::Exiting && idle > cursor.ttl {
                cursor.lifecycle = CursorLifecycle::Exiting;
                cursor.lifecycle_age = 0.0;
                cursor.highlight_rect = None;
                cursor.rubber_band_from = None;
            } else if cursor.lifecycle == CursorLifecycle::Entering
                && cursor.lifecycle_age >= ENTER_DURATION_SECS
            {
                let is_done = cursor.mood == SwarmGoopMood::Happy
                    || cursor
                        .signal
                        .as_ref()
                        .is_some_and(|s| s.impression == SwarmCursorImpression::Done);
                let is_wait = cursor
                    .signal
                    .as_ref()
                    .is_some_and(|s| s.impression == SwarmCursorImpression::Wait);
                cursor.lifecycle = if is_done {
                    CursorLifecycle::Completing
                } else if is_wait {
                    CursorLifecycle::Waiting
                } else {
                    CursorLifecycle::Active
                };
                cursor.lifecycle_age = 0.0;
            } else if cursor.lifecycle == CursorLifecycle::Active
                && idle_secs >= AUTO_WAIT_IDLE_SECS
                && cursor.path_elapsed >= cursor.path_duration
                && cursor.mood != SwarmGoopMood::Happy
                && cursor.mood != SwarmGoopMood::Warn
            {
                cursor.lifecycle = CursorLifecycle::Waiting;
                cursor.lifecycle_age = 0.0;
            }

            // Advance second-order soft-body squash, recoil, liquify melt, explode & enter/exit dynamics!
            let cur_impression = cursor.signal.as_ref().map(|s| s.impression);
            cursor.dynamics.step(
                dt_secs,
                [cursor.vx as f32, cursor.vy as f32],
                cursor.lifecycle,
                cursor.lifecycle_age,
                [ENTER_DURATION_SECS, EXIT_DURATION_SECS],
                cur_impression,
                &self.skin.dynamics,
            );

            match cursor.lifecycle {
                CursorLifecycle::Entering => {
                    let u = (cursor.lifecycle_age / ENTER_DURATION_SECS).clamp(0.0, 1.0);
                    let overshoot = 1.0 - (-8.5 * u).exp() * (u * 10.5).cos();
                    cursor.lifecycle_scale = (0.30 + 0.70 * overshoot).clamp(0.25, 1.24);
                    cursor.opacity = (u / 0.35).clamp(0.0, 1.0);
                    cursor.lifecycle_y_offset = 0.0;
                }
                CursorLifecycle::Active | CursorLifecycle::Completing => {
                    let is_holding = cursor.hold_progress.is_some()
                        || cursor
                            .signal
                            .as_ref()
                            .is_some_and(|s| s.impression == SwarmCursorImpression::Hold);
                    let is_dragging = cursor.rubber_band_from.is_some()
                        || cursor
                            .signal
                            .as_ref()
                            .is_some_and(|s| s.impression == SwarmCursorImpression::Drag);
                    if is_holding {
                        let charge = cursor.hold_progress.unwrap_or(0.5);
                        cursor.lifecycle_scale =
                            0.94 + charge * 0.10 + (cursor.elapsed_secs * 24.0).sin() * 0.018;
                        cursor.lifecycle_y_offset = 2.0 * charge;
                    } else if is_dragging {
                        cursor.lifecycle_scale = 0.94;
                        cursor.lifecycle_y_offset = 1.5;
                    } else {
                        cursor.lifecycle_scale = 1.0;
                        cursor.lifecycle_y_offset = 0.0;
                    }
                    cursor.opacity = 1.0;
                }
                CursorLifecycle::Waiting => {
                    cursor.deep_wait_secs += dt_secs;
                    let wait_phase = cursor.elapsed_secs * 3.6;
                    cursor.lifecycle_scale = 1.0 + wait_phase.sin() * 0.038;
                    cursor.opacity = 0.92 + 0.08 * wait_phase.cos();
                    cursor.lifecycle_y_offset = wait_phase.sin() * 2.4;

                    // Autonomous Safe-Zone Idle / Patrol Walk / Wait cycle on docked or
                    // maximized/fullscreen/topmost windows: strolls gently inside safe top
                    // inset without obstructing central content.
                    let patrol_on = cursor.safe_zone_patrol
                        || self.safe_zone_patrol_enabled
                        || self.target_is_fullscreen_or_topmost;
                    if patrol_on && cursor.window_bounds[0] >= 280.0 {
                        let w = f64::from(cursor.window_bounds[0]);
                        let min_x = (w * 0.22).max(56.0);
                        let max_x = (w * 0.78).min(w - 56.0).max(min_x + 16.0);
                        let safe_y = if let Some([_, dy]) = cursor.dock_anchor {
                            f64::from(dy).clamp(28.0, 68.0)
                        } else if self.target_is_fullscreen_or_topmost {
                            46.0
                        } else {
                            36.0
                        };
                        cursor.patrol_clock = (cursor.patrol_clock + dt_secs)
                            % (SAFE_PATROL_WAIT_SECS + SAFE_PATROL_WALK_SECS);
                        if cursor.patrol_clock >= SAFE_PATROL_WAIT_SECS {
                            let next_x = cursor.target_x
                                + f64::from(cursor.patrol_dir * SAFE_PATROL_SPEED_PX_S * dt_secs);
                            if next_x >= max_x {
                                cursor.target_x = max_x;
                                cursor.patrol_dir = -1.0;
                            } else if next_x <= min_x {
                                cursor.target_x = min_x;
                                cursor.patrol_dir = 1.0;
                            } else {
                                cursor.target_x = next_x;
                            }
                            cursor.target_y = safe_y;
                            cursor.look_at = None;
                            if cursor.latch_anchor.is_some() {
                                cursor.latch_anchor = Some([cursor.x as f32, 0.0]);
                            }
                        } else {
                            cursor.target_y = safe_y;
                            cursor.target_x = cursor.target_x.clamp(min_x, max_x);
                            cursor.look_dx = (cursor.elapsed_secs * 0.85).sin() * 0.45;
                            cursor.look_dy = 0.22;
                            if cursor.latch_anchor.is_some() {
                                cursor.latch_anchor = Some([cursor.x as f32, 0.0]);
                            }
                        }
                    }
                }
                CursorLifecycle::Exiting => {
                    let u = (cursor.lifecycle_age / EXIT_DURATION_SECS).clamp(0.0, 1.0);
                    cursor.lifecycle_scale = if u < 0.28 {
                        // Anticipation crouch holds full volume before warp launch!
                        1.0 + (u / 0.28) * 0.06
                    } else {
                        let v = (u - 0.28) / 0.72;
                        1.06 * (1.0 - v * v) + 0.14 * (v * v)
                    };
                    cursor.opacity = if u < 0.28 {
                        1.0
                    } else {
                        let v = (u - 0.28) / 0.72;
                        (1.0 - v).clamp(0.0, 1.0)
                    };
                    cursor.lifecycle_y_offset = 0.0;
                    if cursor.lifecycle_age >= EXIT_DURATION_SECS || cursor.opacity <= 0.001 {
                        expired.push(id.clone());
                    }
                }
            }
        }

        for id in expired {
            self.cursors.remove(&id);
        }
    }
}

/// Resolve overlapping pill bounding boxes via fast O(N^2) 2D repulsion (4 iterations, < 5us for N<=32).
pub(crate) fn resolve_pill_repulsion(
    rects: &mut [[i32; 4]],
    canvas_w: i32,
    canvas_h: i32,
    pad: i32,
    reserved_right: i32,
) {
    let n = rects.len();
    if n <= 1 {
        return;
    }
    let min_x = 10;
    let max_right = (canvas_w - reserved_right - 10).max(200);
    let min_y = 54;
    let max_bottom = (canvas_h - 16).max(160);

    for _ in 0..4 {
        let mut any_overlap = false;
        for i in 0..n {
            for j in (i + 1)..n {
                let a = rects[i];
                let b = rects[j];
                let ox = (a[0] + a[2] + pad).min(b[0] + b[2] + pad) - a[0].max(b[0]);
                let oy = (a[1] + a[3] + pad).min(b[1] + b[3] + pad) - a[1].max(b[1]);
                if ox > 0 && oy > 0 {
                    any_overlap = true;
                    // Prefer vertical separation to preserve left-to-right 3D alignment
                    if oy <= ox + 28 {
                        let push = (oy + 1) / 2;
                        if a[1] <= b[1] {
                            rects[i][1] -= push;
                            rects[j][1] += push;
                        } else {
                            rects[i][1] += push;
                            rects[j][1] -= push;
                        }
                    } else {
                        let push = (ox + 1) / 2;
                        if a[0] <= b[0] {
                            rects[i][0] -= push;
                            rects[j][0] += push;
                        } else {
                            rects[i][0] += push;
                            rects[j][0] -= push;
                        }
                    }
                }
            }
        }
        for r in rects.iter_mut() {
            r[0] = r[0].clamp(min_x, (max_right - r[2]).max(min_x));
            r[1] = r[1].clamp(min_y, (max_bottom - r[3]).max(min_y));
        }
        if !any_overlap {
            break;
        }
    }
}

#[cfg(test)]
mod tests;
