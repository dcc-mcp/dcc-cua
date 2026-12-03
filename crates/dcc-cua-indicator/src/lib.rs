//! User-visible control-session indicator owned by the Host.
//!
//! CUA owns native input and its semantic mouse cursor. This crate owns the
//! separate, non-activating safety banner that tells the operator which app is
//! under agent control and provides the Escape stop boundary.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use dcc_cua_interrupt::{interrupt_generation, interrupt_generation_changed};
use dcc_cua_protocol::swarm_cursors::{
    SwarmCompanionMode, SwarmCursorEffect, SwarmCursorEvent, SwarmCursorImpression,
    SwarmCursorSpace, SwarmDockMode, SwarmGoopMood, SwarmOverlaySettings, SwarmSignalDomain,
    SwarmSignalSlot,
};
use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Process-wide memory of the last window center a companion occupied, enabling
/// automatic directional portal jump-in animations when switching between windows
/// (e.g. Maya main window → Render View / Hypershade, or Maya → VS Code / Chrome).
static LAST_COMPANION_WINDOW_CENTER: Mutex<Option<(u64, [f64; 2])>> = Mutex::new(None);

#[cfg(any(windows, test))]
mod input_capture;

pub mod swarm_cursors;

#[allow(dead_code)]
mod theme_tokens {
    include!(concat!(env!("OUT_DIR"), "/theme_tokens.rs"));
}

const MAX_DISPLAY_NAME_CHARS: usize = 80;

/// Register the process-lifetime singleton cursor renderer configured by this
/// runtime. Pass the returned opaque ID to its CursorConfig before creation.
/// Registration does not inspect or mutate any native window.
#[must_use]
#[cfg(windows)]
pub fn register_cursor_renderer_id(id: String) -> String {
    let id = platform::cursor_registration::register(id);
    platform::capture_exclusion::ensure_cursor_watcher();
    id
}

/// Wait for every owned cursor window to receive a visible restoration ACK.
/// Call this before reporting a successful session cleanup receipt.
#[cfg(windows)]
pub fn wait_for_cursor_restorations() -> Result<(), IndicatorError> {
    platform::wait_for_cursor_restorations()
}
/// Nominal target-frame thickness in device-independent pixels.
///
/// Windows scales this value using the exact target window's current monitor
/// DPI, preserving the same visual thickness when the target crosses displays.
pub const TARGET_FRAME_THICKNESS_DIP: i32 = theme_tokens::FRAME_THICKNESS_DIP;
/// Number of bands used to approximate the target-frame gradient.
pub const TARGET_FRAME_GRADIENT_STEPS: usize = theme_tokens::FRAME_GRADIENT_STEPS;
/// Duration of one complete target-frame breathing cycle.
pub const TARGET_FRAME_PULSE_PERIOD: Duration =
    Duration::from_millis(theme_tokens::FRAME_PULSE_PERIOD_MS);
/// Lowest target-frame opacity during a breathing cycle.
pub const TARGET_FRAME_ALPHA_MIN: u8 = theme_tokens::FRAME_ALPHA_MIN;
/// Highest target-frame opacity during a breathing cycle.
pub const TARGET_FRAME_ALPHA_MAX: u8 = theme_tokens::FRAME_ALPHA_MAX;
/// Cursor theme selected by the shared DCC CUA product-theme contract.
pub const SHARED_CURSOR_THEME_ID: &str = theme_tokens::CURSOR_THEME_ID;
/// Reduced-motion policy selected by the shared DCC CUA product-theme contract.
pub const SHARED_REDUCED_MOTION_POLICY: &str = theme_tokens::REDUCED_MOTION;

/// Per-session target-frame motion preference.
///
/// `Auto` preserves the accessible default by following the operating-system
/// animation preference. Overrides apply only to this control session.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IndicatorMotionPolicy {
    #[default]
    Auto,
    Reduce,
    Animate,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ResolvedIndicatorMotion {
    Reduce,
    Animate,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum IndicatorMotionSource {
    SystemPreference,
    SessionOverride,
    SafeFallback,
    PlatformUnavailable,
}

/// Auditable resolution of a requested per-session indicator motion policy.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct IndicatorMotionStatus {
    pub requested: IndicatorMotionPolicy,
    pub resolved: ResolvedIndicatorMotion,
    pub motion_enabled: bool,
    pub source: IndicatorMotionSource,
}

impl IndicatorMotionStatus {
    #[must_use]
    pub const fn resolve(requested: IndicatorMotionPolicy, system_animations: bool) -> Self {
        match requested {
            IndicatorMotionPolicy::Auto => Self::from_enabled(
                requested,
                system_animations,
                IndicatorMotionSource::SystemPreference,
            ),
            IndicatorMotionPolicy::Reduce => {
                Self::from_enabled(requested, false, IndicatorMotionSource::SessionOverride)
            }
            IndicatorMotionPolicy::Animate => {
                Self::from_enabled(requested, true, IndicatorMotionSource::SessionOverride)
            }
        }
    }

    #[must_use]
    pub const fn resolve_from_system(
        requested: IndicatorMotionPolicy,
        system_animations: Option<bool>,
    ) -> Self {
        match requested {
            IndicatorMotionPolicy::Auto => match system_animations {
                Some(enabled) => Self::resolve(requested, enabled),
                None => Self::from_enabled(requested, false, IndicatorMotionSource::SafeFallback),
            },
            IndicatorMotionPolicy::Reduce => Self::resolve(requested, false),
            IndicatorMotionPolicy::Animate => Self::resolve(requested, true),
        }
    }

    #[must_use]
    pub const fn platform_unavailable(requested: IndicatorMotionPolicy) -> Self {
        Self::from_enabled(requested, false, IndicatorMotionSource::PlatformUnavailable)
    }

    const fn from_enabled(
        requested: IndicatorMotionPolicy,
        motion_enabled: bool,
        source: IndicatorMotionSource,
    ) -> Self {
        Self {
            requested,
            resolved: if motion_enabled {
                ResolvedIndicatorMotion::Animate
            } else {
                ResolvedIndicatorMotion::Reduce
            },
            motion_enabled,
            source,
        }
    }
}

#[must_use]
/// Compute the breathing opacity for a point in the shared theme cycle.
pub fn breathing_frame_alpha(elapsed: Duration) -> u8 {
    let phase = elapsed.as_secs_f64() / TARGET_FRAME_PULSE_PERIOD.as_secs_f64();
    let wave = (phase * std::f64::consts::TAU).cos().mul_add(0.5, 0.5);
    f64::from(TARGET_FRAME_ALPHA_MIN)
        .mul_add(1.0 - wave, f64::from(TARGET_FRAME_ALPHA_MAX) * wave)
        .round() as u8
}

#[cfg(any(test, windows))]
#[must_use]
pub(crate) fn indicator_frame_alpha(motion: IndicatorMotionStatus, elapsed: Duration) -> u8 {
    if motion.motion_enabled {
        breathing_frame_alpha(elapsed)
    } else {
        TARGET_FRAME_ALPHA_MAX
    }
}

#[must_use]
/// Compute the opacity of one gradient band from the current edge opacity.
pub fn target_frame_band_alpha(alpha: u8, band: usize) -> u8 {
    let remaining = TARGET_FRAME_GRADIENT_STEPS
        .saturating_sub(band)
        .min(TARGET_FRAME_GRADIENT_STEPS);
    let divisor = TARGET_FRAME_GRADIENT_STEPS * TARGET_FRAME_GRADIENT_STEPS;
    (usize::from(alpha) * remaining * remaining / divisor) as u8
}

#[must_use]
/// Compute the outer and inner inset of one gradient band.
pub fn target_frame_band_insets(thickness: i32, band: usize) -> Option<(i32, i32)> {
    if thickness <= 0 || band >= TARGET_FRAME_GRADIENT_STEPS {
        return None;
    }
    let steps = TARGET_FRAME_GRADIENT_STEPS as i32;
    let outer = thickness * band as i32 / steps;
    let inner = thickness * (band as i32 + 1) / steps;
    Some((outer, inner))
}

#[cfg(any(test, windows))]
pub(crate) fn visible_target_frame_band(thickness: i32, band: usize) -> Option<(i32, i32)> {
    target_frame_band_insets(thickness, band).filter(|(outer, inner)| outer < inner)
}

#[cfg(any(test, windows))]
#[must_use]
pub(crate) fn target_frame_has_visible_band(thickness: i32) -> bool {
    (0..TARGET_FRAME_GRADIENT_STEPS)
        .any(|band| visible_target_frame_band(thickness, band).is_some())
}

#[derive(Debug, Clone)]
pub struct BannerTarget {
    pub process_id: u32,
    pub window_handle: u64,
    pub agent_name: String,
    pub application_name: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct BannerColor {
    pub red: u8,
    pub green: u8,
    pub blue: u8,
}

/// Cursor accent selected by the shared DCC CUA product-theme contract.
pub const SHARED_CURSOR_ACCENT: BannerColor = color_from_token(theme_tokens::CURSOR_ACCENT);

const fn color_from_token((red, green, blue): (u8, u8, u8)) -> BannerColor {
    BannerColor { red, green, blue }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
#[repr(u8)]
pub enum BannerActivity {
    Connecting,
    #[default]
    Ready,
    Observing,
    PointerInput,
    KeyboardInput,
    Navigating,
    Waiting,
    Recording,
    Stopping,
    Operating,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum BannerBadge {
    Recording,
    LiveObservation,
}

/// Long-lived control signals that remain true while the current operation changes.
///
/// Recording and continuous observation are capabilities of the session, not
/// mutually-exclusive activities. Keeping them separate prevents a click or a
/// screenshot from hiding the fact that showcase recording is still active.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct BannerIndicators {
    pub recording: bool,
    pub live_observation: bool,
}

impl BannerIndicators {
    #[must_use]
    pub const fn badges(self) -> [Option<BannerBadge>; 2] {
        [
            if self.recording {
                Some(BannerBadge::Recording)
            } else {
                None
            },
            if self.live_observation {
                Some(BannerBadge::LiveObservation)
            } else {
                None
            },
        ]
    }
}

impl BannerActivity {
    /// Project an operation and the persistent session indicators into the
    /// primary label shown by the compact banner.
    #[must_use]
    pub const fn presented_with(self, indicators: BannerIndicators) -> Self {
        if !matches!(self, Self::Ready) {
            return self;
        }
        if indicators.live_observation {
            Self::Observing
        } else if indicators.recording {
            Self::Recording
        } else {
            Self::Ready
        }
    }

    #[must_use]
    pub const fn color(self) -> BannerColor {
        match self {
            Self::Connecting | Self::Observing | Self::Navigating => {
                color_from_token(theme_tokens::STATUS_INFORMATION)
            }
            Self::Ready => color_from_token(theme_tokens::STATUS_READY),
            Self::PointerInput | Self::KeyboardInput | Self::Waiting => {
                color_from_token(theme_tokens::STATUS_ACTION)
            }
            Self::Operating => color_from_token(theme_tokens::STATUS_ACTION),
            Self::Recording => color_from_token(theme_tokens::STATUS_RECORDING),
            Self::Stopping => color_from_token(theme_tokens::STATUS_STOPPING),
        }
    }

    #[must_use]
    pub(crate) const fn from_code(code: u8) -> Self {
        match code {
            0 => Self::Connecting,
            2 => Self::Observing,
            3 => Self::PointerInput,
            4 => Self::KeyboardInput,
            5 => Self::Navigating,
            6 => Self::Waiting,
            7 => Self::Recording,
            8 => Self::Stopping,
            9 => Self::Operating,
            _ => Self::Ready,
        }
    }

    #[must_use]
    pub(crate) fn localized_label(self, language_tag: &str) -> &'static str {
        let chinese = language_tag
            .split(['-', '_'])
            .next()
            .is_some_and(|language| language.eq_ignore_ascii_case("zh"));
        if chinese {
            match self {
                Self::Connecting => "正在连接…",
                Self::Ready => "已连接 · 等待操作",
                Self::Observing => "正在观察画面",
                Self::PointerInput => "正在使用鼠标",
                Self::KeyboardInput => "正在输入文本",
                Self::Navigating => "正在切换界面",
                Self::Waiting => "正在等待应用",
                Self::Recording => "正在录制",
                Self::Stopping => "正在停止…",
                Self::Operating => "正在操作",
            }
        } else {
            match self {
                Self::Connecting => "Connecting…",
                Self::Ready => "Connected · Ready",
                Self::Observing => "Observing screen",
                Self::PointerInput => "Using pointer",
                Self::KeyboardInput => "Entering text",
                Self::Navigating => "Navigating",
                Self::Waiting => "Waiting for application",
                Self::Recording => "Recording",
                Self::Stopping => "Stopping…",
                Self::Operating => "Operating",
            }
        }
    }
}

/// Build the human-facing control label in the operating system language.
#[must_use]
pub fn localized_control_label(agent_name: &str, app_name: &str) -> String {
    localized_control_label_for_language(&system_language_tag(), agent_name, app_name)
}

fn localized_control_label_for_language(
    language_tag: &str,
    agent_name: &str,
    app_name: &str,
) -> String {
    let agent = display_name(agent_name, "Agent");
    let app = display_name(app_name, "application");
    match language_tag
        .split(['-', '_'])
        .next()
        .unwrap_or("en")
        .to_ascii_lowercase()
        .as_str()
    {
        "zh" => format!("{agent} 正在操作 {app}"),
        "ja" => format!("{agent} が {app} を操作中"),
        "ko" => format!("{agent}이(가) {app}을(를) 조작 중"),
        "fr" => format!("{agent} contrôle {app}"),
        "de" => format!("{agent} steuert {app}"),
        "es" => format!("{agent} está controlando {app}"),
        _ => format!("{agent} is controlling {app}"),
    }
}

fn display_name(value: &str, fallback: &str) -> String {
    let value: String = value
        .trim()
        .chars()
        .filter(|character| !character.is_control())
        .take(MAX_DISPLAY_NAME_CHARS)
        .collect();
    if value.is_empty() {
        fallback.into()
    } else {
        value
    }
}

#[cfg(windows)]
fn system_language_tag() -> String {
    platform::system_language_tag()
}

#[cfg(not(windows))]
fn system_language_tag() -> String {
    ["LC_ALL", "LC_MESSAGES", "LANGUAGE", "LANG"]
        .iter()
        .find_map(|key| std::env::var(key).ok().filter(|value| !value.is_empty()))
        .unwrap_or_else(|| "en".into())
}

impl BannerTarget {
    fn validate(&self) -> Result<(), IndicatorError> {
        if self.process_id == 0 || self.window_handle == 0 {
            return Err(IndicatorError::InvalidTarget(
                "control banner requires an exact process and window".into(),
            ));
        }
        display_name(&self.agent_name, "Agent");
        display_name(&self.application_name, "application");
        Ok(())
    }

    fn identity(&self) -> String {
        format!(
            "DCC-CUA · {} · {}",
            display_name(&self.agent_name, "Agent"),
            display_name(&self.application_name, "application")
        )
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct BannerStatus {
    pub backend: &'static str,
    pub healthy: bool,
    pub running: bool,
    pub last_error: Option<String>,
    pub failure: Option<BannerFailure>,
    pub visible: bool,
    pub target_frame_visible: bool,
    pub interrupted: bool,
    pub stop_key: &'static str,
    pub label: String,
    pub activity: BannerActivity,
    pub activity_label: String,
    pub recording: bool,
    pub live_observation: bool,
    pub placement: &'static str,
    pub color: BannerColor,
    pub motion: IndicatorMotionStatus,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum BannerFailureKind {
    TargetLost,
    Backend,
    Rendering,
}

impl BannerFailureKind {
    #[must_use]
    pub const fn is_session_fatal(self) -> bool {
        !matches!(self, Self::Rendering)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct BannerFailure {
    pub kind: BannerFailureKind,
    pub message: String,
}

#[derive(Debug, Clone, Error)]
pub enum IndicatorError {
    #[error("invalid banner target: {0}")]
    InvalidTarget(String),
    #[error("control banner backend failed: {0}")]
    Backend(String),
    #[error("control banner capture exclusion blocked: {0}")]
    CaptureExclusion(String),
    #[error("control banner rendering degraded: {0}")]
    Rendering(String),
}

impl From<&IndicatorError> for BannerFailure {
    fn from(error: &IndicatorError) -> Self {
        Self {
            kind: match error {
                IndicatorError::InvalidTarget(_) => BannerFailureKind::TargetLost,
                IndicatorError::Backend(_) | IndicatorError::CaptureExclusion(_) => {
                    BannerFailureKind::Backend
                }
                IndicatorError::Rendering(_) => BannerFailureKind::Rendering,
            },
            message: error.to_string(),
        }
    }
}

pub struct ControlBanner {
    generation: u64,
    label: String,
    agent_name: String,
    app_name: String,
    #[cfg_attr(not(windows), allow(dead_code))]
    window_handle: u64,
    platform: platform::PlatformBanner,
    companion: Option<swarm_cursors::SwarmOverlayHandle>,
}

const ACTIVITY_CODE_BITS: u32 = 8;
const ACTIVITY_CODE_MASK: u64 = (1 << ACTIVITY_CODE_BITS) - 1;

struct BannerActivitySignal {
    state: AtomicU64,
}

impl BannerActivitySignal {
    fn new(activity: BannerActivity) -> Self {
        Self {
            state: AtomicU64::new(u64::from(activity as u8)),
        }
    }

    fn load(&self) -> BannerActivity {
        BannerActivity::from_code((self.state.load(Ordering::Acquire) & ACTIVITY_CODE_MASK) as u8)
    }

    fn set(&self, activity: BannerActivity) -> u64 {
        let mut current = self.state.load(Ordering::Acquire);
        loop {
            let generation = (current >> ACTIVITY_CODE_BITS).wrapping_add(1);
            let next = (generation << ACTIVITY_CODE_BITS) | u64::from(activity as u8);
            match self.state.compare_exchange_weak(
                current,
                next,
                Ordering::AcqRel,
                Ordering::Acquire,
            ) {
                Ok(_) => return next,
                Err(observed) => current = observed,
            }
        }
    }

    fn clear_if_current(&self, token: u64) {
        let ready = (token & !ACTIVITY_CODE_MASK) | u64::from(BannerActivity::Ready as u8);
        let _ = self
            .state
            .compare_exchange(token, ready, Ordering::AcqRel, Ordering::Acquire);
    }
}

/// Restores the banner to its projected idle state on every return path.
///
/// The guard owns the shared activity signal rather than borrowing the banner,
/// so callers can safely keep it across async suspension points.
#[must_use = "keep the guard alive for the duration of the visible operation"]
pub struct BannerActivityGuard {
    activity: Arc<BannerActivitySignal>,
    token: u64,
}

/// Keeps the user-visible banner out of a verified desktop crop.
///
/// The platform guard owns the suppression request and restores presentation
/// on drop. Construction succeeds only after the platform confirms that every
/// banner surface is hidden.
#[must_use = "keep the guard alive until exact-window desktop capture is published"]
pub struct BannerCaptureExclusionGuard {
    _platform: platform::PlatformCaptureExclusionGuard,
    #[cfg(windows)]
    _companion: Option<swarm_cursors::SwarmOverlaySuppressionGuard>,
}

/// Native input owns only the configured process-local cursor registration;
/// peer presentations and foreign/unregistered cursor windows remain visible.
#[cfg(windows)]
#[must_use = "hold until native input cleanup and postcheck finish"]
pub struct BannerInputCursorGuard {
    _platform: platform::PlatformInputCursorGuard,
}

/// Opaque capability for this session's exact banner/frame renderer. Unlike
/// capture exclusion, it cannot hide any peer presentation or shared cursor.
#[cfg(windows)]
#[derive(Clone)]
pub struct BannerInputSuppressionSource {
    platform: platform::PlatformInputSuppressionSource,
    companion: Option<swarm_cursors::SwarmOverlaySuppressionSource>,
}

#[cfg(windows)]
#[must_use = "the native worker must hold this until input cleanup and postcheck finish"]
pub struct BannerInputSuppressionGuard {
    _platform: platform::PlatformInputSuppressionGuard,
    _companion: Option<swarm_cursors::SwarmOverlaySuppressionGuard>,
}

/// An exact renderer/cursor lease that its own capture source may borrow.
#[cfg(windows)]
#[must_use = "hold through native key release and final input postcheck"]
pub struct BannerInputCaptureGuard {
    _platform: platform::cooperative_capture::OwnedEpoch,
    _companion: Option<swarm_cursors::SwarmOverlaySuppressionGuard>,
}

#[cfg(windows)]
impl BannerInputSuppressionSource {
    pub fn execution_frame_visible(&self) -> bool {
        self.platform.execution_frame_visible()
    }
    pub fn begin_with_capture(
        &self,
        process_id: u32,
        window_handle: u64,
    ) -> Result<BannerInputCaptureGuard, IndicatorError> {
        let _companion = self
            .companion
            .as_ref()
            .map(swarm_cursors::SwarmOverlaySuppressionSource::begin)
            .transpose()?;
        Ok(BannerInputCaptureGuard {
            _platform: self
                .platform
                .begin_with_capture(process_id, window_handle)?,
            _companion,
        })
    }
    pub fn validate_active(&self) -> Result<(), IndicatorError> {
        self.platform.validate_active()
    }

    pub fn begin(
        &self,
        process_id: u32,
        window_handle: u64,
    ) -> Result<BannerInputSuppressionGuard, IndicatorError> {
        let _companion = self
            .companion
            .as_ref()
            .map(swarm_cursors::SwarmOverlaySuppressionSource::begin)
            .transpose()?;
        Ok(BannerInputSuppressionGuard {
            _platform: self.platform.begin(process_id, window_handle)?,
            _companion,
        })
    }
}

/// Cloneable live-capture lease source; it does not extend a control session.
/// Revalidate with `validate_active` after readback and before publication.
#[derive(Clone)]
pub struct BannerCaptureExclusionSource {
    platform: platform::PlatformCaptureExclusionSource,
    #[cfg(windows)]
    companion: Option<swarm_cursors::SwarmOverlaySuppressionSource>,
}

impl BannerCaptureExclusionSource {
    pub fn validate_active(&self) -> Result<(), IndicatorError> {
        self.platform.validate_active()
    }

    pub fn begin(&self) -> Result<BannerCaptureExclusionGuard, IndicatorError> {
        #[cfg(windows)]
        let _companion = self
            .companion
            .as_ref()
            .map(swarm_cursors::SwarmOverlaySuppressionSource::begin)
            .transpose()?;
        Ok(BannerCaptureExclusionGuard {
            _platform: self.platform.begin()?,
            #[cfg(windows)]
            _companion,
        })
    }

    #[cfg(windows)]
    pub fn begin_input_cursor(&self) -> Result<BannerInputCursorGuard, IndicatorError> {
        Ok(BannerInputCursorGuard {
            _platform: self.platform.begin_input_cursor()?,
        })
    }
}

impl BannerActivityGuard {
    fn begin(activity: Arc<BannerActivitySignal>, next: BannerActivity) -> Self {
        let token = activity.set(next);
        Self { activity, token }
    }
}

impl Drop for BannerActivityGuard {
    fn drop(&mut self) {
        self.activity.clear_if_current(self.token);
    }
}

impl ControlBanner {
    pub fn start(target: BannerTarget) -> Result<Self, IndicatorError> {
        Self::start_with_motion(target, IndicatorMotionPolicy::Auto)
    }

    pub fn start_with_motion(
        target: BannerTarget,
        motion: IndicatorMotionPolicy,
    ) -> Result<Self, IndicatorError> {
        Self::start_inner(target, motion, false)
    }

    /// Start the control banner together with the unified default Swarm
    /// Companion (Voxy / configured skin) unless `--companion off` is configured.
    pub fn start_with_companion(
        target: BannerTarget,
        motion: IndicatorMotionPolicy,
    ) -> Result<Self, IndicatorError> {
        Self::start_inner(target, motion, true)
    }

    fn start_inner(
        target: BannerTarget,
        motion: IndicatorMotionPolicy,
        enable_companion: bool,
    ) -> Result<Self, IndicatorError> {
        target.validate()?;
        let generation = interrupt_generation();
        let label = target.identity();
        let agent_name = display_name(&target.agent_name, "Agent");
        let app_name = display_name(&target.application_name, "Application");
        let window_handle = target.window_handle;
        let resolved_cfg =
            swarm_cursors::resolve_cua_config(&swarm_cursors::CliConfigOverrides::default()).ok();
        let resolved_skin = resolved_cfg
            .as_ref()
            .and_then(|cfg| swarm_cursors::resolve_skin_from_config(cfg).ok())
            .map(|(skin, _, _)| skin);
        let companion_mode = resolved_cfg
            .as_ref()
            .and_then(|cfg| cfg.effective.companion_mode)
            .unwrap_or_default();
        #[cfg(windows)]
        if let Some(ref skin) = resolved_skin {
            let (pr, pg, pb) = skin.primary_rgb();
            platform::set_active_frame_accent_rgb(pr, pg, pb);
        }
        let platform = platform::PlatformBanner::start(target, motion, generation)?;

        let companion =
            if enable_companion && companion_mode != SwarmCompanionMode::Off && cfg!(windows) {
                let initial_settings = SwarmOverlaySettings {
                    skin: resolved_skin,
                    dock: Some(SwarmDockMode::Off),
                    cursor_scale: resolved_cfg.as_ref().and_then(|c| c.effective.cursor_scale),
                    font_scale: resolved_cfg.as_ref().and_then(|c| c.effective.font_scale),
                    adaptive_resolution: resolved_cfg
                        .as_ref()
                        .and_then(|c| c.effective.adaptive_resolution),
                    reference_height: resolved_cfg
                        .as_ref()
                        .and_then(|c| c.effective.reference_height),
                    safe_zone_patrol: Some(true),
                    ..SwarmOverlaySettings::default()
                };
                match swarm_cursors::SwarmOverlayHandle::start(swarm_cursors::SwarmOverlayConfig {
                    target_window_handle: window_handle,
                    capture_visible: false,
                    export_frame_path: None,
                    initial_settings,
                }) {
                    Ok(handle) => {
                        let portal_from = LAST_COMPANION_WINDOW_CENTER
                            .lock()
                            .ok()
                            .and_then(|guard| *guard)
                            .and_then(|(prev_hwnd, prev_center)| {
                                (prev_hwnd != window_handle).then_some(prev_center)
                            });
                        let thought = if portal_from.is_some() {
                            format!("Warped into {app_name}")
                        } else {
                            format!("Hanging out in {app_name}")
                        };
                        let _ = handle.push_event(SwarmCursorEvent {
                            agent_id: "cua-companion".into(),
                            name: Some(agent_name.clone()),
                            space: SwarmCursorSpace::WindowNormalized,
                            x: 0.5,
                            y: 0.055,
                            latch_anchor: Some([0.5, 0.0]),
                            dock_anchor: Some([0.5, 0.055]),
                            safe_zone_patrol: Some(true),
                            portal_from,
                            mood: Some(SwarmGoopMood::Idle),
                            effect: if portal_from.is_some() {
                                SwarmCursorEffect::Pulse
                            } else {
                                SwarmCursorEffect::None
                            },
                            thought: Some(thought),
                            signal: Some(SwarmSignalSlot {
                                domain: SwarmSignalDomain::Generic,
                                impression: if portal_from.is_some() {
                                    SwarmCursorImpression::SwitchWindow
                                } else {
                                    SwarmCursorImpression::Patrol
                                },
                                ..SwarmSignalSlot::default()
                            }),
                            ttl_ms: Some(60_000),
                            ..SwarmCursorEvent::default()
                        });
                        Some(handle)
                    }
                    Err(_) => None,
                }
            } else {
                None
            };

        Ok(Self {
            generation,
            label,
            agent_name,
            app_name,
            window_handle,
            platform,
            companion,
        })
    }

    /// Push a fire-and-forget live telemetry update directly into the unified
    /// window-bound Swarm Companion (zero blocking on action execution).
    pub fn push_companion_event(&self, event: SwarmCursorEvent) {
        if let Some(ref companion) = self.companion {
            let _ = companion.push_event(event);
        }
    }

    #[must_use]
    pub fn status(&self) -> BannerStatus {
        let mut status = self.platform.status();
        status.interrupted = self.interrupted();
        status.label = self.label.clone();
        status
    }

    #[must_use]
    pub fn interrupted(&self) -> bool {
        interrupt_generation_changed(self.generation, interrupt_generation())
            || self.platform.interrupted()
    }

    #[must_use]
    pub fn failure(&self) -> Option<BannerFailure> {
        let status = self.status();
        if status.backend == "unavailable"
            || status.interrupted
            || (status.healthy && status.running)
            || (status.running
                && status
                    .failure
                    .as_ref()
                    .is_some_and(|failure| !failure.kind.is_session_fatal()))
        {
            return None;
        }
        status.failure.or_else(|| {
            Some(BannerFailure {
                kind: BannerFailureKind::Backend,
                message: status
                    .last_error
                    .unwrap_or_else(|| "control-banner presenter stopped unexpectedly".into()),
            })
        })
    }

    pub fn set_activity(&self, activity: BannerActivity) {
        self.platform.set_activity(activity);
        if let Some(ref companion) = self.companion {
            let (mood, impression, verb, thought) = match activity {
                BannerActivity::Observing => (
                    SwarmGoopMood::Look,
                    SwarmCursorImpression::Select,
                    Some("Observing"),
                    Some(format!("Checking {}", self.app_name)),
                ),
                BannerActivity::Navigating => (
                    SwarmGoopMood::Work,
                    SwarmCursorImpression::Web,
                    Some("Navigating"),
                    Some(format!("Opening {}", self.app_name)),
                ),
                BannerActivity::Waiting => (
                    SwarmGoopMood::Idle,
                    SwarmCursorImpression::Wait,
                    Some("Waiting"),
                    Some(format!("Letting {} cook…", self.app_name)),
                ),
                BannerActivity::Recording => (
                    SwarmGoopMood::Work,
                    SwarmCursorImpression::Render,
                    Some("Recording"),
                    Some("Rolling capture".to_owned()),
                ),
                BannerActivity::KeyboardInput => (
                    SwarmGoopMood::Work,
                    SwarmCursorImpression::Type,
                    Some("Typing"),
                    Some("Typing away…".to_owned()),
                ),
                BannerActivity::Stopping => (
                    SwarmGoopMood::Happy,
                    SwarmCursorImpression::Done,
                    Some("Done"),
                    Some("Wrapping up!".to_owned()),
                ),
                BannerActivity::Ready | BannerActivity::Connecting => (
                    SwarmGoopMood::Idle,
                    SwarmCursorImpression::Patrol,
                    None,
                    None,
                ),
                BannerActivity::Operating | BannerActivity::PointerInput => return,
            };
            let _ = companion.push_event(SwarmCursorEvent {
                agent_id: "cua-companion".into(),
                name: Some(self.agent_name.clone()),
                space: SwarmCursorSpace::WindowNormalized,
                x: 0.5,
                y: 0.055,
                latch_anchor: Some([0.5, 0.0]),
                dock_anchor: Some([0.5, 0.055]),
                safe_zone_patrol: Some(true),
                mood: Some(mood),
                verb: verb.map(str::to_owned),
                thought,
                signal: Some(SwarmSignalSlot {
                    domain: SwarmSignalDomain::Generic,
                    impression,
                    ..SwarmSignalSlot::default()
                }),
                ttl_ms: Some(60_000),
                ..SwarmCursorEvent::default()
            });
        }
    }

    pub fn begin_activity(&self, activity: BannerActivity) -> BannerActivityGuard {
        BannerActivityGuard::begin(self.platform.activity_handle(), activity)
    }

    #[must_use]
    pub fn capture_exclusion_source(&self) -> BannerCaptureExclusionSource {
        BannerCaptureExclusionSource {
            platform: self.platform.capture_exclusion_source(),
            #[cfg(windows)]
            companion: self
                .companion
                .as_ref()
                .map(swarm_cursors::SwarmOverlayHandle::suppression_source),
        }
    }

    #[cfg(windows)]
    #[must_use]
    pub fn input_suppression_source(&self) -> BannerInputSuppressionSource {
        BannerInputSuppressionSource {
            platform: self.platform.input_suppression_source(),
            companion: self
                .companion
                .as_ref()
                .map(swarm_cursors::SwarmOverlayHandle::suppression_source),
        }
    }

    pub fn begin_capture_exclusion(&self) -> Result<BannerCaptureExclusionGuard, IndicatorError> {
        #[cfg(windows)]
        let _companion = self
            .companion
            .as_ref()
            .map(|c| c.suppression_source().begin())
            .transpose()?;
        Ok(BannerCaptureExclusionGuard {
            _platform: self.platform.begin_capture_exclusion()?,
            #[cfg(windows)]
            _companion,
        })
    }

    pub fn set_recording(&self, recording: bool) {
        self.platform.set_recording(recording);
    }

    pub fn set_live_observation(&self, live_observation: bool) {
        self.platform.set_live_observation(live_observation);
    }
}

impl Drop for ControlBanner {
    fn drop(&mut self) {
        #[cfg(windows)]
        if let Some(center) = platform::query_window_center(self.window_handle)
            && let Ok(mut guard) = LAST_COMPANION_WINDOW_CENTER.lock()
        {
            *guard = Some((self.window_handle, center));
        }
        if let Some(mut companion) = self.companion.take() {
            let _ = companion.push_event(SwarmCursorEvent {
                agent_id: "cua-companion".into(),
                remove: true,
                ..SwarmCursorEvent::default()
            });
            companion.stop();
        }
    }
}

#[cfg(windows)]
mod platform;

#[cfg(not(windows))]
mod platform {
    #[derive(Clone)]
    pub(super) struct PlatformCaptureExclusionSource;

    impl PlatformCaptureExclusionSource {
        pub(super) fn validate_active(&self) -> Result<(), crate::IndicatorError> {
            Ok(())
        }

        pub(super) fn begin(&self) -> Result<PlatformCaptureExclusionGuard, crate::IndicatorError> {
            Ok(PlatformCaptureExclusionGuard)
        }
    }

    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};

    use super::{
        BannerActivity, BannerActivitySignal, BannerFailure, BannerFailureKind, BannerIndicators,
        BannerStatus, BannerTarget, IndicatorError, IndicatorMotionPolicy, IndicatorMotionStatus,
        system_language_tag,
    };

    pub(super) struct PlatformBanner {
        activity: Arc<BannerActivitySignal>,
        recording: AtomicBool,
        live_observation: AtomicBool,
        motion: IndicatorMotionStatus,
    }

    pub(super) struct PlatformCaptureExclusionGuard;

    impl PlatformBanner {
        pub(super) fn start(
            _target: BannerTarget,
            motion: IndicatorMotionPolicy,
            _generation: u64,
        ) -> Result<Self, IndicatorError> {
            Ok(Self {
                activity: Arc::new(BannerActivitySignal::new(BannerActivity::Ready)),
                recording: AtomicBool::new(false),
                live_observation: AtomicBool::new(false),
                motion: IndicatorMotionStatus::platform_unavailable(motion),
            })
        }

        pub(super) fn status(&self) -> BannerStatus {
            let indicators = BannerIndicators {
                recording: self.recording.load(Ordering::Acquire),
                live_observation: self.live_observation.load(Ordering::Acquire),
            };
            let activity = self.activity.load().presented_with(indicators);
            BannerStatus {
                backend: "unavailable",
                healthy: false,
                running: false,
                last_error: Some("no native control-banner presenter is available".into()),
                failure: Some(BannerFailure {
                    kind: BannerFailureKind::Backend,
                    message: "no native control-banner presenter is available".into(),
                }),
                visible: false,
                target_frame_visible: false,
                interrupted: false,
                stop_key: "Escape",
                label: String::new(),
                activity,
                activity_label: activity.localized_label(&system_language_tag()).into(),
                recording: indicators.recording,
                live_observation: indicators.live_observation,
                placement: "unavailable",
                color: activity.color(),
                motion: self.motion,
            }
        }

        pub(super) fn interrupted(&self) -> bool {
            false
        }

        pub(super) fn set_activity(&self, activity: BannerActivity) {
            self.activity.set(activity);
        }

        pub(super) fn capture_exclusion_source(&self) -> PlatformCaptureExclusionSource {
            PlatformCaptureExclusionSource
        }

        pub(super) fn begin_capture_exclusion(
            &self,
        ) -> Result<PlatformCaptureExclusionGuard, IndicatorError> {
            Ok(PlatformCaptureExclusionGuard)
        }

        pub(super) fn activity_handle(&self) -> Arc<BannerActivitySignal> {
            Arc::clone(&self.activity)
        }

        pub(super) fn set_recording(&self, recording: bool) {
            self.recording.store(recording, Ordering::Release);
        }

        pub(super) fn set_live_observation(&self, live_observation: bool) {
            self.live_observation
                .store(live_observation, Ordering::Release);
        }
    }
}

#[cfg(target_os = "macos")]
pub mod macos_frame;
#[cfg(test)]
mod tests;
