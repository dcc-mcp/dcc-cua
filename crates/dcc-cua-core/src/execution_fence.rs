//! Non-overlay execution fences, motion policy, cursor registration, and
//! capture/input exclusion boundaries relocated from `dcc-cua-indicator`.
//!
//! All user-visible companion/banner/swarm overlays now live in `dcc-buddy`.
//! This module retains only:
//! - `IndicatorMotionPolicy` & resolved motion status
//! - Process-local `Cua.AgentCursorOverlay` registration & capture-exclusion fences
//! - Windows WGC-excluded exterior `ExecutionFrame` (`DccCuaExteriorControlFrame`)
//! - Global `Escape` keyboard interrupt hub (`dcc-cua-interrupt`)

use dcc_cua_interrupt::{interrupt_generation, interrupt_generation_changed};
use serde::{Deserialize, Serialize};
use thiserror::Error;

#[cfg(any(windows, test))]
mod input_capture;

const MAX_DISPLAY_NAME_CHARS: usize = 80;

/// Register the process-lifetime singleton cursor renderer configured by this
/// runtime. Pass the returned opaque ID to its `CursorConfig` before creation.
/// Registration does not inspect or mutate any native window.
#[must_use]
#[cfg(windows)]
pub fn register_cursor_renderer_id(id: String) -> String {
    let id = windows::cursor_registration::register(id);
    windows::capture_exclusion::ensure_cursor_watcher();
    id
}

/// Wait for every owned cursor window to receive a visible restoration ACK.
/// Call this before reporting a successful session cleanup receipt.
#[cfg(windows)]
pub fn wait_for_cursor_restorations() -> Result<(), FenceError> {
    windows::wait_for_cursor_restorations()
}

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
    RemoteSession,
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
    pub const fn resolve_from_environment(
        requested: IndicatorMotionPolicy,
        system_animations: Option<bool>,
        remote_session: bool,
    ) -> Self {
        match requested {
            IndicatorMotionPolicy::Auto if remote_session => {
                Self::from_enabled(requested, false, IndicatorMotionSource::RemoteSession)
            }
            _ => Self::resolve_from_system(requested, system_animations),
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

/// Build the human-facing control label in the operating system language.
#[must_use]
pub(crate) fn localized_control_label(agent_name: &str, app_name: &str) -> String {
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
    windows::system_language_tag()
}

#[cfg(not(windows))]
fn system_language_tag() -> String {
    ["LC_ALL", "LC_MESSAGES", "LANGUAGE", "LANG"]
        .iter()
        .find_map(|key| std::env::var(key).ok().filter(|value| !value.is_empty()))
        .unwrap_or_else(|| "en".into())
}

#[derive(Debug, Clone)]
pub(crate) struct FenceTarget {
    pub process_id: u32,
    pub window_handle: u64,
}

impl FenceTarget {
    fn validate(&self) -> Result<(), FenceError> {
        if self.process_id == 0 || self.window_handle == 0 {
            return Err(FenceError::InvalidTarget(
                "execution fence requires an exact process and window".into(),
            ));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum FenceFailureKind {
    TargetLost,
    Backend,
    Rendering,
}

impl FenceFailureKind {
    #[allow(dead_code)]
    #[must_use]
    pub const fn is_session_fatal(self) -> bool {
        !matches!(self, Self::Rendering)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct FenceFailure {
    pub kind: FenceFailureKind,
    pub message: String,
}

#[derive(Debug, Clone, Error)]
pub enum FenceError {
    #[error("invalid fence target: {0}")]
    InvalidTarget(String),
    #[error("execution fence backend failed: {0}")]
    Backend(String),
    #[error("capture exclusion blocked: {0}")]
    CaptureExclusion(String),
    #[error("execution frame rendering degraded: {0}")]
    Rendering(String),
}

impl From<&FenceError> for FenceFailure {
    fn from(error: &FenceError) -> Self {
        Self {
            kind: match error {
                FenceError::InvalidTarget(_) => FenceFailureKind::TargetLost,
                FenceError::Backend(_) | FenceError::CaptureExclusion(_) => {
                    FenceFailureKind::Backend
                }
                FenceError::Rendering(_) => FenceFailureKind::Rendering,
            },
            message: error.to_string(),
        }
    }
}

/// Keeps process-local registered cursor windows out of a verified desktop crop.
#[must_use = "keep the guard alive until exact-window desktop capture is published"]
pub(crate) struct CaptureExclusionGuard {
    _platform: windows::PlatformCaptureExclusionGuard,
}

/// Native input owns only the configured process-local cursor registration.
#[cfg(windows)]
#[must_use = "hold until native input cleanup and postcheck finish"]
pub(crate) struct InputCursorGuard {
    _platform: windows::PlatformInputCursorGuard,
}

/// Opaque capability for this session's exact execution-frame fence.
#[cfg(windows)]
#[derive(Clone)]
pub(crate) struct InputSuppressionSource {
    platform: windows::PlatformInputSuppressionSource,
}

#[cfg(windows)]
#[must_use = "the native worker must hold this until input cleanup and postcheck finish"]
pub(crate) struct InputSuppressionGuard {
    _platform: windows::PlatformInputSuppressionGuard,
}

/// An exact execution-frame/cursor lease that its own capture source may borrow.
#[cfg(windows)]
#[must_use = "hold through native key release and final input postcheck"]
pub(crate) struct InputCaptureGuard {
    _platform: windows::cooperative_capture::OwnedEpoch,
}

#[cfg(windows)]
impl InputSuppressionSource {
    pub(crate) fn execution_frame_visible(&self) -> bool {
        self.platform.execution_frame_visible()
    }

    pub(crate) fn begin_with_capture(
        &self,
        process_id: u32,
        window_handle: u64,
        recording: bool,
    ) -> Result<InputCaptureGuard, FenceError> {
        Ok(InputCaptureGuard {
            _platform: self
                .platform
                .begin_with_capture(process_id, window_handle, recording)?,
        })
    }

    pub(crate) fn validate_active(&self) -> Result<(), FenceError> {
        self.platform.validate_active()
    }

    #[allow(dead_code)]
    pub(crate) fn begin(
        &self,
        process_id: u32,
        window_handle: u64,
    ) -> Result<InputSuppressionGuard, FenceError> {
        Ok(InputSuppressionGuard {
            _platform: self.platform.begin(process_id, window_handle)?,
        })
    }
}

/// Cloneable live-capture lease source; it does not extend a control session.
#[cfg_attr(not(windows), allow(dead_code))]
#[derive(Clone)]
pub(crate) struct CaptureExclusionSource {
    platform: windows::PlatformCaptureExclusionSource,
}

#[cfg_attr(not(windows), allow(dead_code))]
impl CaptureExclusionSource {
    #[cfg(windows)]
    pub(crate) fn live_input_blocks_frame(&self) -> Result<bool, FenceError> {
        self.platform.live_input_blocks_frame()
    }

    pub(crate) fn validate_active(&self) -> Result<(), FenceError> {
        self.platform.validate_active()
    }

    pub(crate) fn begin(&self) -> Result<CaptureExclusionGuard, FenceError> {
        Ok(CaptureExclusionGuard {
            _platform: self.platform.begin()?,
        })
    }

    #[cfg(windows)]
    pub(crate) fn begin_until(
        &self,
        deadline: std::time::Instant,
    ) -> Result<CaptureExclusionGuard, FenceError> {
        Ok(CaptureExclusionGuard {
            _platform: self.platform.begin_until(Some(deadline))?,
        })
    }

    #[cfg(windows)]
    #[allow(dead_code)]
    pub(crate) fn begin_input_cursor(&self) -> Result<InputCursorGuard, FenceError> {
        Ok(InputCursorGuard {
            _platform: self.platform.begin_input_cursor()?,
        })
    }
}

#[derive(Debug, Clone, Serialize)]
pub(crate) struct ExecutionFenceStatus {
    pub managed_by: &'static str,
    pub stop_key: &'static str,
    pub interrupted: bool,
    pub target_frame_visible: bool,
    pub motion: IndicatorMotionStatus,
}

/// Non-overlay execution fence owned by a `ComputerUseSession`.
///
/// Manages:
/// - Global `Escape` keyboard interrupt hub (`dcc-cua-interrupt`)
/// - Windows WGC-excluded exterior `ExecutionFrame` (`DccCuaExteriorControlFrame`)
/// - Process-local `Cua.AgentCursorOverlay` capture/input exclusion fences
pub(crate) struct SessionExecutionFence {
    generation: u64,
    platform: windows::PlatformFence,
}

impl SessionExecutionFence {
    pub(crate) fn start_with_motion(
        target: FenceTarget,
        motion: IndicatorMotionPolicy,
    ) -> Result<Self, FenceError> {
        target.validate()?;
        let generation = interrupt_generation();
        let platform = windows::PlatformFence::start(target, motion, generation)?;
        Ok(Self {
            generation,
            platform,
        })
    }

    #[must_use]
    pub(crate) fn status(&self) -> ExecutionFenceStatus {
        let mut status = self.platform.status();
        status.interrupted = self.interrupted();
        status
    }

    #[must_use]
    pub(crate) fn interrupted(&self) -> bool {
        interrupt_generation_changed(self.generation, interrupt_generation())
            || self.platform.interrupted()
    }

    #[must_use]
    pub(crate) fn failure(&self) -> Option<FenceFailure> {
        self.platform.failure(self.interrupted())
    }

    #[must_use]
    pub(crate) fn capture_exclusion_source(&self) -> CaptureExclusionSource {
        CaptureExclusionSource {
            platform: self.platform.capture_exclusion_source(),
        }
    }

    #[cfg(windows)]
    #[must_use]
    pub(crate) fn input_suppression_source(&self) -> InputSuppressionSource {
        InputSuppressionSource {
            platform: self.platform.input_suppression_source(),
        }
    }

    pub(crate) fn begin_capture_exclusion(&self) -> Result<CaptureExclusionGuard, FenceError> {
        Ok(CaptureExclusionGuard {
            _platform: self.platform.begin_capture_exclusion()?,
        })
    }
}

#[cfg(windows)]
mod windows;

#[cfg(not(windows))]
#[allow(dead_code)]
mod windows {
    use super::{
        ExecutionFenceStatus, FenceError, FenceFailure, FenceTarget, IndicatorMotionPolicy,
        IndicatorMotionStatus,
    };

    #[derive(Clone)]
    pub(super) struct PlatformCaptureExclusionSource;

    impl PlatformCaptureExclusionSource {
        pub(super) fn validate_active(&self) -> Result<(), FenceError> {
            Ok(())
        }

        pub(super) fn begin(&self) -> Result<PlatformCaptureExclusionGuard, FenceError> {
            Ok(PlatformCaptureExclusionGuard)
        }
    }

    pub(super) struct PlatformFence {
        motion: IndicatorMotionStatus,
    }

    pub(super) struct PlatformCaptureExclusionGuard;

    impl PlatformFence {
        pub(super) fn start(
            _target: FenceTarget,
            motion: IndicatorMotionPolicy,
            _generation: u64,
        ) -> Result<Self, FenceError> {
            Ok(Self {
                motion: IndicatorMotionStatus::platform_unavailable(motion),
            })
        }

        pub(super) fn status(&self) -> ExecutionFenceStatus {
            ExecutionFenceStatus {
                managed_by: "dcc-cua",
                stop_key: "Escape",
                interrupted: false,
                target_frame_visible: false,
                motion: self.motion,
            }
        }

        pub(super) fn interrupted(&self) -> bool {
            false
        }

        pub(super) fn failure(&self, _interrupted: bool) -> Option<FenceFailure> {
            None
        }

        pub(super) fn capture_exclusion_source(&self) -> PlatformCaptureExclusionSource {
            PlatformCaptureExclusionSource
        }

        pub(super) fn begin_capture_exclusion(
            &self,
        ) -> Result<PlatformCaptureExclusionGuard, FenceError> {
            Ok(PlatformCaptureExclusionGuard)
        }
    }
}

#[cfg(test)]
mod tests;
