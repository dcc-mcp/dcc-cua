use std::future::Future;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use crate::FenceError;
use crate::contracts::*;
use crate::execution_fence::{FenceTarget, SessionExecutionFence, localized_control_label};
use base64::Engine;
use cua_driver_sdk::CuaDriver;
use serde_json::{Value, json};

use crate::interactive_desktop;
use crate::live_observation::{LiveObservation, LiveObservationFence, observation_sequence_fence};
use crate::observation::semantic_observation;
use crate::policy::*;
use crate::window_target::WindowTarget;
#[cfg(windows)]
use crate::windows_uia_fallback::WindowsUiaFallback;
use dcc_cua_showcase::{ShowcaseRecorder, fit_dimensions_with_bounds};

fn map_showcase_error(error: dcc_cua_showcase::ShowcaseError) -> ComputerUseError {
    ComputerUseError::new(
        if error.code == dcc_cua_showcase::ShowcaseErrorCode::CleanupUnknown {
            ComputerUseErrorCode::CompletionUnknown
        } else {
            ComputerUseErrorCode::CaptureFailed
        },
        error.message,
    )
}

mod action_result;
#[cfg(any(windows, test))]
mod element_fallback;
mod exact_capture;
#[cfg(target_os = "linux")]
mod linux_pixels;
#[cfg(target_os = "macos")]
mod macos_pixels;
mod sdk_action_compat;
#[cfg(any(target_os = "linux", target_os = "macos"))]
mod unix_pixels;
use exact_capture::*;
#[cfg(windows)]
pub(crate) use exact_capture::{
    capture_verified_visible_bgra, live_native_evidence, map_capture_identity_error,
    map_root_bounds_failure, native_wgc_frame_geometry, next_exact_capture_generation,
    validate_exact_bgra_dimensions, validate_live_native_evidence,
};
#[cfg(any(windows, test))]
mod drag_sequences;
#[cfg(test)]
mod tests;
#[cfg(any(windows, test))]
pub(crate) use drag_sequences::*;
pub(crate) mod application;
mod capture_popup;
mod menu_commands;
mod native_menu_commands;
mod pixel_observation;
use pixel_observation::*;
mod recording;
pub(crate) use recording::{
    LocalSessionCleanup, RecordingHealth, RecordingKeepalive, RecordingVideoTerminalEvidence,
    aggregate_recording_state, call_recording_tool_without_refresh, probe_recording_state,
};
pub(crate) mod session;
#[cfg(any(windows, test))]
pub(crate) use session::map_capture_preparation_error;
mod session_status;
#[allow(unused_imports)]
pub(crate) use session::{
    ensure_target_available_for_action, gated_cursor_operation, gated_exact_window_observation,
    gated_exact_window_publication, preflight_live_observation_start, resolved_application_name,
};
#[cfg(windows)]
pub(crate) mod windows_held_key;
#[cfg(any(windows, test))]
mod windows_input;
#[cfg(any(windows, test))]
pub(crate) use windows_input::*;
#[cfg(any(windows, target_os = "linux", target_os = "macos", test))]
mod pixel_input_policy;
mod window_commands;
#[cfg(any(windows, test))]
mod windows_pixel_input;

#[cfg(any(not(windows), test))]
pub(crate) fn activation_completion_unknown(error: ComputerUseError) -> ComputerUseError {
    let timed_out = error.details.as_ref().and_then(|details| details.timed_out);
    ComputerUseError::new(ComputerUseErrorCode::CompletionUnknown, error.message).with_details(
        ComputerUseErrorDetails {
            timed_out,
            phase: Some(ComputerUseErrorPhase::ActivationDispatch),
            action_attempted: Some(false),
            focus_mutation_attempted: Some(true),
            input_sent: Some(ComputerUseInputState::NotSent),
            completion: Some(ComputerUseCompletionState::Unknown),
            effect_unknown: Some(true),
            automatic_input: Some(false),
            blind_retry: Some(false),
            fresh_observation_required: Some(true),
            ..Default::default()
        },
    )
}

#[cfg(windows)]
pub(crate) use interactive_desktop::{
    windows_platform_input_gate, windows_platform_window_activation_gate,
};

impl ComputerUseSession {
    #[cfg(windows)]
    fn action_uses_local_window_coordinates(action: &ComputerUseAction) -> bool {
        action.input_backend_id.is_some() || uses_windows_local_foreground_path(action)
    }

    #[cfg(not(windows))]
    fn action_uses_local_window_coordinates(action: &ComputerUseAction) -> bool {
        // On Linux X11, Driver 0.86.0's window-bound click(button="none")
        // ignores delivery_mode="foreground" and refuses occluded targets as
        // a background virtual-pointer hover. Route foreground move through
        // the windowless overlay hover branch to preserve pre-0.86.0 parity.
        action.input_backend_id.is_some()
            || (cfg!(target_os = "linux")
                && action.action == "move"
                && action.delivery_mode.as_deref() == Some("foreground"))
    }

    #[cfg(windows)]
    fn action_requires_current_upstream_evidence(
        &self,
        action: &ComputerUseAction,
        observation: &ComputerUseObservation,
    ) -> bool {
        matches!(self.upstream_session_state, UpstreamSessionState::Active)
            && !is_windows_uia_semantic_action(action, observation)
            && observation.capture_provenance["accessibility_available"] != false
            && action.input_backend_id.is_none()
            && !uses_windows_local_foreground_path(action)
    }

    #[cfg(not(windows))]
    fn action_requires_current_upstream_evidence(
        &self,
        _action: &ComputerUseAction,
        _observation: &ComputerUseObservation,
    ) -> bool {
        matches!(self.upstream_session_state, UpstreamSessionState::Active)
    }
}

#[cfg(windows)]
pub(crate) fn windows_activation_stop_gate(
    started: u64,
    mut generation: impl FnMut() -> u64,
    gate: impl FnOnce() -> Result<(), dcc_cua_platform_windows::UiaError>,
) -> Result<(), dcc_cua_platform_windows::UiaError> {
    if generation() != started {
        return Err(dcc_cua_platform_windows::UiaError::UserInterrupted);
    }
    let result = gate();
    if generation() != started {
        return Err(dcc_cua_platform_windows::UiaError::UserInterrupted);
    }
    result
}

#[cfg(windows)]
pub(crate) fn activate_windows_with_interrupt_gate(
    target: dcc_cua_platform_windows::UiaTarget,
    gate: impl FnMut() -> Result<(), dcc_cua_platform_windows::UiaError>,
) -> Result<(), dcc_cua_platform_windows::UiaError> {
    activate_windows_with_interrupt_gate_reporting_input(target, gate).map(|_| ())
}

#[cfg(windows)]
pub(crate) fn activate_windows_with_interrupt_gate_reporting_input(
    target: dcc_cua_platform_windows::UiaTarget,
    mut gate: impl FnMut() -> Result<(), dcc_cua_platform_windows::UiaError>,
) -> Result<bool, dcc_cua_platform_windows::UiaError> {
    let started = dcc_cua_interrupt::interrupt_generation();
    let result = dcc_cua_platform_windows::activate_window_reporting_input(target, || {
        windows_activation_stop_gate(started, dcc_cua_interrupt::interrupt_generation, &mut gate)
    });
    if dcc_cua_interrupt::interrupt_generation() != started {
        return Err(interactive_desktop::mark_post_input_interrupt(&result));
    }
    result
}

#[cfg(windows)]
pub(crate) fn map_windows_window_mutation_error(
    context: &str,
    error: dcc_cua_platform_windows::UiaError,
) -> ComputerUseError {
    if let dcc_cua_platform_windows::UiaError::PostInput(source) = error {
        return interactive_desktop::mark_error_after_input(map_windows_window_mutation_error(
            context, *source,
        ));
    }
    let details = match &error {
        dcc_cua_platform_windows::UiaError::ActivationProbeFailed(diagnostic) => {
            Some(ComputerUseErrorDetails {
                activation_probe: Some(diagnostic.clone()),
                ..Default::default()
            })
        }
        dcc_cua_platform_windows::UiaError::ForegroundActivationRefused {
            background_delivery_viable,
            suggested_delivery_mode,
            diagnostic,
            ..
        } => Some(ComputerUseErrorDetails {
            background_delivery_viable: Some(*background_delivery_viable),
            suggested_delivery_mode: suggested_delivery_mode.clone(),
            foreground_activation: diagnostic
                .as_deref()
                .map(map_foreground_activation_diagnostic),
            ..Default::default()
        }),
        dcc_cua_platform_windows::UiaError::InteractiveDesktopUnavailable {
            recovery: Some(recovery),
            ..
        } => Some(interactive_desktop::from_windows_recovery_details(recovery)),
        _ => None,
    };
    let code = match &error {
        dcc_cua_platform_windows::UiaError::UserInterrupted => {
            ComputerUseErrorCode::UserInterrupted
        }
        dcc_cua_platform_windows::UiaError::ForegroundActivationRefused { .. } => {
            ComputerUseErrorCode::ForegroundActivationRefused
        }
        dcc_cua_platform_windows::UiaError::InteractiveDesktopUnavailable { .. } => {
            ComputerUseErrorCode::InteractiveDesktopUnavailable
        }
        dcc_cua_platform_windows::UiaError::TargetMinimized(_) => {
            ComputerUseErrorCode::TargetMinimized
        }
        dcc_cua_platform_windows::UiaError::InvalidTarget(_) => {
            ComputerUseErrorCode::TargetUnavailable
        }
        _ => ComputerUseErrorCode::InputFailed,
    };
    let error = ComputerUseError::new(code, format!("{context}: {error}"));
    match details {
        Some(details) => error.with_details(details),
        None => error,
    }
}

#[cfg(windows)]
fn map_foreground_activation_diagnostic(
    diagnostic: &dcc_cua_platform_windows::WindowsForegroundActivationDiagnostic,
) -> ComputerUseForegroundActivationDiagnostic {
    use dcc_cua_platform_windows::WindowsForegroundActivationPhase as NativePhase;
    let identity = |value: dcc_cua_platform_windows::WindowsWindowIdentity| {
        ComputerUseForegroundWindowIdentity {
            window_handle: value.window_handle,
            process_id: value.process_id,
        }
    };
    ComputerUseForegroundActivationDiagnostic {
        caller_process_id: diagnostic.caller_process_id,
        caller_thread_id: diagnostic.caller_thread_id,
        target: identity(diagnostic.target),
        target_thread_id: diagnostic.target_thread_id,
        target_root_window_handle: diagnostic.target_root_window_handle,
        target_owner_window_handle: diagnostic.target_owner_window_handle,
        initial_foreground: diagnostic.initial_foreground.map(identity),
        final_foreground: diagnostic.final_foreground.map(identity),
        attempts: diagnostic
            .attempts
            .iter()
            .map(|attempt| {
                let phase = match attempt.phase {
                    NativePhase::RestoreWindow => {
                        ComputerUseForegroundActivationPhase::RestoreWindow
                    }
                    NativePhase::InitialForegroundRequest => {
                        ComputerUseForegroundActivationPhase::InitialForegroundRequest
                    }
                    NativePhase::NonTopmostRaise => {
                        ComputerUseForegroundActivationPhase::NonTopmostRaise
                    }
                    NativePhase::RaisedForegroundRequest => {
                        ComputerUseForegroundActivationPhase::RaisedForegroundRequest
                    }
                    NativePhase::AttachForegroundInput => {
                        ComputerUseForegroundActivationPhase::AttachForegroundInput
                    }
                    NativePhase::AttachTargetInput => {
                        ComputerUseForegroundActivationPhase::AttachTargetInput
                    }
                    NativePhase::BringTargetToTop => {
                        ComputerUseForegroundActivationPhase::BringTargetToTop
                    }
                    NativePhase::AttachedForegroundRequest => {
                        ComputerUseForegroundActivationPhase::AttachedForegroundRequest
                    }
                    NativePhase::DetachTargetInput => {
                        ComputerUseForegroundActivationPhase::DetachTargetInput
                    }
                    NativePhase::DetachForegroundInput => {
                        ComputerUseForegroundActivationPhase::DetachForegroundInput
                    }
                    NativePhase::QueuedShowWindowRequest => {
                        ComputerUseForegroundActivationPhase::QueuedShowWindowRequest
                    }
                    NativePhase::RestoreTargetFrame => {
                        ComputerUseForegroundActivationPhase::RestoreTargetFrame
                    }
                };
                ComputerUseForegroundActivationAttempt {
                    phase,
                    api_return: attempt.api_return,
                    related_thread_id: attempt.related_thread_id,
                    os_error: attempt.os_error,
                }
            })
            .collect(),
        foreground_poll_count: diagnostic.foreground_poll_count,
        semantic_root_focus: diagnostic.semantic_root_focus.as_ref().map(|focus| {
            use ComputerUseSemanticRootFocusStatus as Public;
            use dcc_cua_platform_windows::WindowsSemanticRootFocusStatus as Native;
            ComputerUseSemanticRootFocusDiagnostic {
                status: match focus.status {
                    Native::UnavailableContext => Public::UnavailableContext,
                    Native::StaleContext => Public::StaleContext,
                    Native::PrerequisiteRejected => Public::PrerequisiteRejected,
                    Native::NotFocusable => Public::NotFocusable,
                    Native::ProviderRejected => Public::ProviderRejected,
                    Native::DispatchUnknown => Public::DispatchUnknown,
                    Native::ForegroundRefused => Public::ForegroundRefused,
                    Native::PostconditionFailed => Public::PostconditionFailed,
                    Native::Activated => Public::Activated,
                },
                focus_attempted: focus.focus_attempted,
                provider_completed: focus.provider_completed,
                foreground_observed: focus.foreground_observed,
            }
        }),
        attached_focus: diagnostic
            .attached_focus
            .map(|focus| ComputerUseAttachedFocusDiagnostic {
                previous_focus_window_handle: focus.previous_focus_window_handle,
                last_error_on_null: focus.last_error_on_null,
                foreground_observed: focus.foreground_observed,
            }),
    }
}

const INPUT_CALL_TIMEOUT: Duration = Duration::from_secs(15);
// The Windows SDK bounds app-name resolution, ShellExecute, and late-window
// discovery separately. Keep our outer fence above their combined worst case
// so the SDK can return its typed launch failure instead of racing a generic
// 15-second InputFailed, while retaining a hard process-level deadline.
const APPLICATION_LAUNCH_CALL_TIMEOUT: Duration = Duration::from_secs(35);
const CURSOR_GLIDE_MS: u64 = 60;

#[cfg(windows)]
pub(crate) fn cursor_glide_ms() -> u64 {
    const MAX_MS: u64 = 500;
    std::env::var("DCC_CUA_CURSOR_GLIDE_MS")
        .ok()
        .and_then(|value| value.trim().parse::<u64>().ok())
        .map(|value| value.min(MAX_MS))
        .unwrap_or(CURSOR_GLIDE_MS)
}
const SESSION_REFRESH_INTERVAL: Duration = Duration::from_secs(30);
const RECORDING_KEEPALIVE_INTERVAL: Duration = Duration::from_secs(30);
#[cfg(any(windows, test))]
const RAW_DRAG_PRE_DOWN_SETTLE: Duration = Duration::from_millis(50);
#[cfg(any(windows, test))]
const RAW_DRAG_DROP_SETTLE: Duration = Duration::from_millis(75);
#[cfg(any(windows, test))]
const RAW_DRAG_POST_UP_SETTLE: Duration = Duration::from_millis(50);
#[cfg(windows)]
pub(crate) const RELATIVE_DRAG_MAX_ATTEMPTS_PER_WAYPOINT: usize = 6;
#[cfg(windows)]
const RELATIVE_DRAG_ENDPOINT_TOLERANCE_PX: i32 = 0;
#[cfg(windows)]
const RELATIVE_DRAG_QUANTIZED_STALL_TOLERANCE_PX: i32 = 1;
#[cfg(windows)]
const RELATIVE_DRAG_INTERMEDIATE_TOLERANCE_PX: i32 = 1;
#[cfg(windows)]
const RELATIVE_DRAG_DAMPING_MIN_EFFECTIVE_COMMAND_PX: i32 = 2;
#[cfg(windows)]
const RELATIVE_DRAG_STAGNATION_ESCAPE_MAX_RESIDUAL_PX: i32 = 3;
#[cfg(windows)]
const RELATIVE_DRAG_STAGNATION_ESCAPE_MAX_COMMAND_PX: i32 = 4;

pub(crate) fn explicit_input_backend_rejection(action: &ComputerUseAction) -> Option<String> {
    action.input_backend_id.as_ref()?;
    #[cfg(windows)]
    {
        select_windows_foreground_drag_backend(action).err()
    }
    #[cfg(not(windows))]
    {
        Some(format!(
            "input backend {:?} is not supported on this platform",
            action.input_backend_id.as_deref().unwrap_or_default()
        ))
    }
}

fn input_target_fence(target: &WindowTarget, foreground_verified: bool) -> Value {
    json!({
        "process_id": target.pid,
        "window_handle": target.window_id,
        "exact_window": true,
        "foreground_required": true,
        "foreground_verified": foreground_verified,
    })
}

pub(crate) fn input_backend_rejection_result(
    backend_id: &str,
    reason: &str,
    target: &WindowTarget,
) -> ComputerUseToolResult {
    ComputerUseToolResult {
        status: ComputerUseToolStatus::Rejected,
        value: json!({
            "success": false,
            "route": "input_backend_selection",
            "delivery": {
                "mode": "foreground",
                "backend_id": backend_id,
                "api_accepted": false,
                "consumer_effect_confirmed": false,
                "completion_known": false,
                "verification_required": true,
                "retry_safe": false,
                "fallback_attempted": false,
                "rejection_reason": reason,
                "target_fence": input_target_fence(target, target.is_foreground),
            },
            "effect": "not_attempted",
        }),
        text: format!("Rejected input backend {backend_id:?} without attempting input: {reason}"),
        images: Vec::new(),
        degraded: true,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LiveObservationStartDisposition {
    ReuseExisting,
    StartedNew,
}

pub(crate) fn live_observation_start_disposition(
    state: Option<&Value>,
) -> LiveObservationStartDisposition {
    if state.is_some_and(|state| state["active"] == true && state["terminal_reason"].is_null()) {
        LiveObservationStartDisposition::ReuseExisting
    } else {
        LiveObservationStartDisposition::StartedNew
    }
}

pub(crate) fn attach_banner_status(mut value: Value, banner: Value) -> Value {
    if let Some(object) = value.as_object_mut() {
        object.insert("banner".into(), banner);
        value
    } else {
        json!({"cua": value, "banner": banner})
    }
}

pub(crate) fn attach_indicator_motion_to_activation(
    mut activation: Value,
    banner: &Value,
) -> Value {
    let Some(motion) = banner.get("motion") else {
        return activation;
    };
    if let Some(object) = activation.as_object_mut() {
        object.insert("indicator_motion".into(), motion.clone());
        activation
    } else {
        json!({"cua": activation, "indicator_motion": motion})
    }
}

pub(crate) fn map_indicator_error(context: &str, error: FenceError) -> ComputerUseError {
    let code = match error {
        FenceError::InvalidTarget(_) => ComputerUseErrorCode::InvalidTarget,
        FenceError::CaptureExclusion(_) => ComputerUseErrorCode::OverlayExclusionUnavailable,
        FenceError::Backend(_) | FenceError::Rendering(_) => {
            ComputerUseErrorCode::BackendUnavailable
        }
    };
    ComputerUseError::new(code, format!("{context}: {error}"))
}

pub(crate) fn held_coordinate_click_as_drag(
    action: &ComputerUseAction,
) -> Option<ComputerUseAction> {
    let (Some(duration_ms), Some(x), Some(y)) = (action.duration_ms, action.x, action.y) else {
        return None;
    };
    if action.action != "click" || duration_ms == 0 {
        return None;
    }

    let mut drag = action.clone();
    drag.action = "drag".into();
    drag.x = None;
    drag.y = None;
    drag.path = vec![ComputerUsePoint { x, y }; 2];
    drag.steps = Some(20);
    Some(drag)
}

async fn call_driver_tool(
    driver: &CuaDriver,
    name: impl Into<String>,
    arguments: String,
    operation: &str,
) -> ComputerUseResult<cua_driver_sdk::ToolResult> {
    let name = name.into();
    let timeout = driver_call_timeout(&name);
    call_driver_tool_with_timeout(driver, name, arguments, operation, timeout).await
}

pub(crate) fn driver_call_timeout(tool_name: &str) -> Duration {
    if tool_name == "launch_app" {
        APPLICATION_LAUNCH_CALL_TIMEOUT
    } else {
        INPUT_CALL_TIMEOUT
    }
}

async fn call_driver_tool_with_timeout(
    driver: &CuaDriver,
    name: impl Into<String>,
    arguments: String,
    operation: &str,
    timeout: Duration,
) -> ComputerUseResult<cua_driver_sdk::ToolResult> {
    let name = name.into();
    let result = await_input_call(driver.call_tool(name, arguments), timeout, operation).await?;
    result.map_err(|error| map_driver_error(operation, error))
}

pub(crate) async fn await_input_call<T>(
    future: impl Future<Output = T>,
    timeout: Duration,
    operation: &str,
) -> ComputerUseResult<T> {
    tokio::time::timeout(timeout, future).await.map_err(|_| {
        ComputerUseError::new(
            ComputerUseErrorCode::InputFailed,
            format!("CUA {operation} timed out after {} ms", timeout.as_millis()),
        )
        .with_details(ComputerUseErrorDetails {
            timed_out: Some(true),
            ..Default::default()
        })
    })
}

pub(crate) fn action_dispatch_completion_unknown(error: ComputerUseError) -> ComputerUseError {
    let timed_out = error.details.as_ref().and_then(|details| details.timed_out);
    ComputerUseError::new(ComputerUseErrorCode::CompletionUnknown, error.message).with_details(
        ComputerUseErrorDetails {
            timed_out,
            phase: Some(ComputerUseErrorPhase::ActionDispatch),
            action_attempted: Some(true),
            input_sent: Some(ComputerUseInputState::Unknown),
            completion: Some(ComputerUseCompletionState::Unknown),
            local_session_invalidated: Some(true),
            session_remains_active: Some(false),
            automatic_input: Some(false),
            blind_retry: Some(false),
            fresh_observation_required: Some(true),
            ..Default::default()
        },
    )
}

/// One shared CUA runtime. Create it once per host process.
#[derive(Clone)]
pub struct ComputerUseDriver {
    driver: Arc<CuaDriver>,
    upstream_cursor_renderer_enabled: bool,
    read_only_pixels: bool,
    #[cfg(windows)]
    require_buddy_cursor: bool,
    // ponytail: cache the static tool registry for this driver; recreate the
    // driver if a future SDK supports runtime tool registration.
    tool_inventory: Arc<tokio::sync::OnceCell<Value>>,
}

impl ComputerUseDriver {
    pub fn create() -> ComputerUseResult<Self> {
        crate::driver_factory::ensure_bundled_cursor_theme()?;
        crate::driver_factory::create_embedded()
            .map(Self::from_driver)
            .map_err(|error| map_driver_error("create CUA runtime", error))
    }

    /// A local, exact-window Host with one explicit companion as the sole
    /// cursor renderer. The independent execution fence and Escape hub stay on.
    #[cfg(windows)]
    pub fn create_for_buddy_window() -> ComputerUseResult<Self> {
        let mut runtime = crate::driver_factory::create_with_buddy_cursor()
            .map(Self::from_driver)
            .map_err(|e| map_driver_error("create DCC Buddy window runtime", e))?;
        runtime.require_buddy_cursor = true;
        Ok(runtime)
    }

    #[cfg(windows)]
    pub fn requires_buddy_cursor(&self) -> bool {
        self.require_buddy_cursor
    }

    /// Create a short-lived Linux pixels-only runtime without desktop
    /// preparation, accessibility startup, cursor overlays or theme writes.
    /// Its native SDK registry is empty: only start_pixels_only's local X11
    /// adapter can observe a window, and upstream tools cannot be dispatched.
    /// Use a dedicated process: mixing this with a general CUA runtime is
    /// refused for the process lifetime, including after runtime shutdown.
    pub fn create_read_only_pixels() -> ComputerUseResult<Self> {
        #[cfg(target_os = "linux")]
        {
            crate::driver_factory::create_read_only_pixels()
                .map(|driver| Self::from_driver(driver).mark_read_only_pixels())
                .map_err(|error| map_driver_error("create read-only X11 runtime", error))
        }
        #[cfg(not(target_os = "linux"))]
        Err(ComputerUseError::new(
            ComputerUseErrorCode::BackendUnavailable,
            "read-only X11 runtime is available only on Linux",
        ))
    }

    /// Create a short-lived runtime for terminating one externally launched
    /// exact-window process after the caller has explicitly acknowledged that
    /// this runtime does not own its launch.
    ///
    /// Callers must confine this driver to the termination command. Target
    /// resolution, live PID/window revalidation, process fingerprint checks,
    /// termination, and session cleanup remain inside the upstream CUA
    /// boundary.
    pub fn create_external_process_termination_with_acknowledged_risk() -> ComputerUseResult<Self> {
        crate::driver_factory::ensure_bundled_cursor_theme()?;
        crate::driver_factory::create_external_process_termination()
            .map(Self::from_driver)
            .map_err(|error| {
                map_driver_error("create acknowledged external termination runtime", error)
            })
    }

    /// Create a directly supervised official CUA worker.
    ///
    /// The packaged macOS Host uses this upstream-owned process boundary so
    /// CUA can keep AppKit on the worker's main thread and render its native
    /// per-session cursor without turning the Host itself into an app bundle.
    pub fn create_private_worker(options: PrivateWorkerOptions) -> ComputerUseResult<Self> {
        crate::driver_factory::ensure_bundled_cursor_theme()?;
        crate::driver_factory::create_private_worker(options)
            .map(Self::from_driver)
            .map_err(|error| map_driver_error("create CUA private worker", error))
    }

    /// Create a configured runtime with a trusted host authorization callback.
    ///
    /// The callback is constructor-only and must be owned by Core or another
    /// trusted embedding host. It is never exposed through CUA tools or Host
    /// IPC, and returning `Allow` must require an explicit user decision.
    pub fn create_with_authorization_host(
        options: ConfiguredDriverOptions,
        host: Arc<dyn DriverAuthorizationHost>,
    ) -> ComputerUseResult<Self> {
        crate::driver_factory::ensure_bundled_cursor_theme()?;
        crate::driver_factory::create_authorized(options, host)
            .map(Self::from_driver)
            .map_err(|error| map_driver_error("create authorized CUA runtime", error))
    }

    /// Build a test-only driver over a synthetic authenticated transport.
    ///
    /// This constructor is feature-gated so downstream boundary tests can
    /// prove that refused actions never reach the driver without touching a
    /// real desktop, process, or window.
    #[cfg(feature = "test-support")]
    #[doc(hidden)]
    pub fn from_test_remote_channel(
        channel: Arc<dyn cua_driver_sdk::remote::DriverEnvelopeChannel>,
    ) -> ComputerUseResult<Self> {
        CuaDriver::connect_remote(channel)
            .map(|driver| Self::from_driver((driver, false)))
            .map_err(|error| map_driver_error("create synthetic CUA test runtime", error))
    }

    fn from_driver((driver, upstream_cursor_renderer_enabled): (Arc<CuaDriver>, bool)) -> Self {
        Self {
            driver,
            upstream_cursor_renderer_enabled,
            read_only_pixels: false,
            #[cfg(windows)]
            require_buddy_cursor: false,
            tool_inventory: Arc::new(tokio::sync::OnceCell::new()),
        }
    }

    #[cfg(target_os = "linux")]
    fn mark_read_only_pixels(mut self) -> Self {
        self.read_only_pixels = true;
        self
    }

    #[must_use]
    pub const fn upstream_cursor_renderer_enabled(&self) -> bool {
        self.upstream_cursor_renderer_enabled
    }

    pub fn session(
        &self,
        scope: ComputerUseTargetScope,
        app_name: impl Into<String>,
        session_id: impl Into<String>,
    ) -> ComputerUseResult<ComputerUseSession> {
        self.session_with_agent(scope, app_name, "Agent", session_id)
    }

    pub fn session_with_agent(
        &self,
        scope: ComputerUseTargetScope,
        app_name: impl Into<String>,
        agent_name: impl Into<String>,
        session_id: impl Into<String>,
    ) -> ComputerUseResult<ComputerUseSession> {
        ComputerUseSession::new(
            self.clone(),
            scope,
            app_name.into(),
            agent_name.into(),
            session_id.into(),
        )
    }

    /// Launch a new isolated Chromium profile and promote its derived native
    /// identity into one exact-window session.
    ///
    /// The caller cannot supply a PID, window handle, executable, profile path,
    /// or CDP endpoint. The same upstream session owns the browser lifecycle and
    /// the returned exact-window session, so stopping the task reaps the browser.
    pub async fn owned_browser_session_with_agent(
        &self,
        launch: ComputerUseOwnedBrowserLaunchSpec,
        app_name: impl Into<String>,
        agent_name: impl Into<String>,
        session_id: impl Into<String>,
        start_request: &ComputerUseSessionStartRequest,
    ) -> ComputerUseResult<(ComputerUseSession, Value)> {
        self.owned_browser_session_with_agent_with_marker(
            launch,
            app_name,
            agent_name,
            session_id,
            start_request,
            false,
        )
        .await
    }

    /// Launch an owned browser session, optionally suppressing the upstream
    /// cursor marker when `dcc-buddy` owns visual companion rendering.
    pub async fn owned_browser_session_with_agent_with_marker(
        &self,
        launch: ComputerUseOwnedBrowserLaunchSpec,
        app_name: impl Into<String>,
        agent_name: impl Into<String>,
        session_id: impl Into<String>,
        start_request: &ComputerUseSessionStartRequest,
        suppress_upstream_cursor_marker: bool,
    ) -> ComputerUseResult<(ComputerUseSession, Value)> {
        if start_request.activate_before {
            return Err(confirm_startup_cleanup_not_needed(ComputerUseError::new(
                ComputerUseErrorCode::InvalidTarget,
                "owned-browser bootstrap derives its exact target and cannot activate a caller-nominated window",
            )));
        }
        let session_id = session_id.into();
        if session_id.trim().is_empty() {
            return Err(confirm_startup_cleanup_not_needed(ComputerUseError::new(
                ComputerUseErrorCode::InvalidAction,
                "owned-browser session_id must not be empty",
            )));
        }
        let app_name = app_name.into();
        let agent_name = agent_name.into();
        let label = localized_control_label(&agent_name, &app_name);
        let result: ComputerUseResult<(ComputerUseSession, Value)> = async {
            let binding = launch_owned_browser_target(self, launch, &session_id, &label).await?;
            let scope = ComputerUseTargetScope {
                process_id: Some(binding.process_id),
                window_handle: Some(binding.window_handle),
                window_title: None,
            };
            let mut session = ComputerUseSession::new(
                self.clone(),
                scope,
                app_name,
                agent_name,
                session_id.clone(),
            )?;
            session.set_suppress_upstream_cursor_marker(suppress_upstream_cursor_marker)?;
            let target = session.resolve_target().await?;
            session.upstream_session_state = UpstreamSessionState::Active;
            session.last_upstream_session_refresh = Some(Instant::now());
            if suppress_upstream_cursor_marker {
                disable_session_marker(self, &session_id, "suppress owned-browser CUA marker")
                    .await?;
            } else {
                enable_session_marker(self, &session_id, "start owned-browser CUA session").await?;
            }
            let mut started = session
                .finish_started_session(target, start_request, None)
                .await?;
            started["owned_browser"] = json!({
                "browser": launch.browser,
                "profile": launch.profile,
                "ownership": "task",
                "target_id": binding.target_id,
                "derived": true,
            });
            Ok((session, started))
        }
        .await;
        match result {
            Ok(started) => Ok(started),
            Err(mut error) => {
                let confirmed = cleanup_started_session(self, &session_id).await;
                error
                    .details
                    .get_or_insert_default()
                    .startup_cleanup_confirmed = Some(confirmed);
                Err(error)
            }
        }
    }

    pub fn desktop_session(
        &self,
        session_id: impl Into<String>,
    ) -> ComputerUseResult<ComputerUseDesktopSession> {
        self.desktop_session_with_agent("Agent", session_id)
    }

    pub fn desktop_session_with_agent(
        &self,
        agent_name: impl Into<String>,
        session_id: impl Into<String>,
    ) -> ComputerUseResult<ComputerUseDesktopSession> {
        ComputerUseDesktopSession::new(self.clone(), agent_name.into(), session_id.into())
    }

    pub fn raw(&self) -> &Arc<CuaDriver> {
        &self.driver
    }

    /// List the currently visible native windows through the CUA runtime.
    pub async fn list_windows(&self) -> ComputerUseResult<Vec<Value>> {
        self.list_windows_filtered(None, false).await
    }

    /// Enumerate windows with filters applied by the native CUA backend.
    pub async fn list_windows_filtered(
        &self,
        pid: Option<u32>,
        on_screen_only: bool,
    ) -> ComputerUseResult<Vec<Value>> {
        list_windows_with_driver(&self.driver, pid, on_screen_only).await
    }

    #[cfg(not(windows))]
    pub(crate) async fn capture_exact_window_png(
        &self,
        process_id: u32,
        window_handle: u64,
        session_id: &str,
    ) -> ComputerUseResult<Vec<u8>> {
        let matches_target = |windows: &[Value]| {
            windows.iter().any(|window| {
                WindowTarget::from_value(window).is_some_and(|target| {
                    target.pid == process_id && target.window_id == window_handle
                })
            })
        };
        let before = self.list_windows_filtered(Some(process_id), false).await?;
        if !matches_target(&before) {
            return Err(ComputerUseError::new(
                ComputerUseErrorCode::InvalidTarget,
                "live observation target identity changed",
            ));
        }
        let result = call_driver_tool(
            &self.driver,
            "get_window_state",
            json!({
                "window_id": window_handle,
                "pid": process_id,
                "include_screenshot": true,
                "max_elements": 1,
                "max_depth": 1,
                "session": session_id,
            })
            .to_string(),
            "capture portable live window frame",
        )
        .await?;
        ensure_tool_ok("capture portable live window frame", &result)?;
        let after = self.list_windows_filtered(Some(process_id), false).await?;
        if !matches_target(&after) {
            return Err(ComputerUseError::new(
                ComputerUseErrorCode::InvalidTarget,
                "live observation target identity changed during capture",
            ));
        }
        let image = result.images.first().ok_or_else(|| {
            ComputerUseError::new(
                ComputerUseErrorCode::CaptureFailed,
                "CUA live window state returned no screenshot",
            )
        })?;
        base64::engine::general_purpose::STANDARD
            .decode(&image.data_base64)
            .map_err(|error| {
                ComputerUseError::new(ComputerUseErrorCode::CaptureFailed, error.to_string())
            })
    }

    /// Wait until the bounded native window query returns at least one row.
    pub async fn wait_for_window(
        &self,
        request: &ComputerUseWindowWaitRequest,
    ) -> ComputerUseResult<Value> {
        let (timeout_ms, interval_ms) = request.limits()?;
        let started = Instant::now();
        let deadline = tokio::time::Instant::now() + Duration::from_millis(timeout_ms);
        loop {
            let windows = match wait_for_window_probe_until(
                deadline,
                self.list_windows_filtered(request.query.process_id, request.query.on_screen_only),
            )
            .await
            {
                WindowWaitProbeOutcome::TimedOut => return Err(window_wait_timeout()),
                WindowWaitProbeOutcome::Completed(result) => result?,
            };
            let windows = request.query.filter_inventory(windows)?;
            if !windows.is_empty() {
                return Ok(json!({
                    "windows": windows,
                    "count": windows.len(),
                    "waited_ms": started.elapsed().as_millis(),
                }));
            }
            if matches!(
                wait_for_window_probe_until(
                    deadline,
                    tokio::time::sleep(Duration::from_millis(interval_ms)),
                )
                .await,
                WindowWaitProbeOutcome::TimedOut
            ) {
                return Err(window_wait_timeout());
            }
        }
    }

    /// Enumerate installed and currently running applications through CUA.
    pub async fn list_apps(&self) -> ComputerUseResult<Value> {
        let result =
            call_driver_tool(&self.driver, "list_apps", "{}".into(), "call CUA list_apps").await?;
        ensure_tool_ok("call CUA list_apps", &result)?;
        tool_structured_content(&result, "list_apps")
    }

    /// Return the CUA tool inventory for adapter capability discovery.
    /// The registry is cached for the lifetime of this shared driver so Host
    /// calls do not re-fetch it just to validate one tool schema.
    pub async fn list_tools(&self) -> ComputerUseResult<Value> {
        Ok(self.cached_tool_inventory().await?.clone())
    }

    /// Probe the embedded CUA runtime without creating a second process.
    ///
    /// Diagnostics are always returned as data so supervisors can distinguish
    /// a live-but-unready Host from a transport failure.
    pub async fn diagnostics(&self) -> Value {
        let (metadata, windows, permissions, health) = tokio::join!(
            self.driver.metadata(),
            self.list_windows(),
            self.call_global_tool("check_permissions", json!({})),
            self.call_global_tool("health_report", json!({})),
        );
        let interactive_desktop = interactive_desktop::diagnostic();
        let driver = match metadata {
            Ok(result) => json!({"success": true, "result": result}),
            Err(error) => json!({"success": false, "message": error.to_string()}),
        };
        let window_inventory = match windows {
            Ok(result) => json!({"success": true, "count": result.len()}),
            Err(error) => json!({
                "success": false,
                "code": error.code,
                "message": error.message,
            }),
        };
        let permissions = diagnostic_tool_check(permissions);
        let health = diagnostic_tool_check(health);
        let base_ready = driver["success"] == true
            && window_inventory["success"] == true
            && permissions["success"] == true
            && health["success"] == true;
        let visual_ready = base_ready
            && diagnostic_health_check_passes(&health, "screen_capture_capability")
            && interactive_desktop["success"] == true
            && interactive_desktop["observation_ready"] == true
            && interactive_desktop["input_ready"] == true;
        let semantic = diagnostic_semantic_route(base_ready, &permissions, &health, cfg!(windows));
        // Preserve the strict aggregate while exposing route-specific readiness.
        // A hung UIA provider must remain visible without incorrectly rejecting
        // healthy WGC/Win32 control of a custom-rendered DCC surface.
        let ready = base_ready
            && health["result"]["overall"] == "ok"
            && interactive_desktop["success"] == true
            && interactive_desktop["input_ready"] == true;
        json!({
            "type": "diagnostics",
            "schema_version": 1,
            "backend": "cua-driver-sdk",
            "ready": ready,
            "routes": {
                "full": {"ready": ready},
                "visual": {"ready": visual_ready},
                "semantic": semantic,
            },
            "checks": {
                "driver": driver,
                "window_inventory": window_inventory,
                "permissions": permissions,
                "health": health,
                "interactive_desktop": interactive_desktop,
            },
        })
    }

    /// Call an allowlisted non-window-bound CUA tool from the local CLI surface.
    /// Dedicated and window-bound tools must use their typed routes instead.
    pub async fn call_tool(
        &self,
        name: &str,
        arguments: Value,
    ) -> ComputerUseResult<ComputerUseToolResult> {
        validate_native_tool_request(name, &arguments)?;
        self.call_unscoped_tool(name, arguments).await
    }

    /// Call a CUA tool that is not bound to an exact native window.
    ///
    /// Host IPC callers must use the grant-gated global route. Dedicated
    /// application, input, browser, recording, and lifecycle routes stay out
    /// of this escape hatch.
    pub async fn call_global_tool(
        &self,
        name: &str,
        arguments: Value,
    ) -> ComputerUseResult<ComputerUseToolResult> {
        validate_native_tool_request(name, &arguments)?;
        self.call_unscoped_tool(name, arguments).await
    }

    async fn call_unscoped_tool(
        &self,
        name: &str,
        arguments: Value,
    ) -> ComputerUseResult<ComputerUseToolResult> {
        validate_unscoped_native_tool_route(name)?;
        let schema = self.tool_schema(name).await?;
        if schema["properties"].get("pid").is_some()
            || schema["properties"].get("window_id").is_some()
        {
            return Err(ComputerUseError::new(
                ComputerUseErrorCode::InvalidTarget,
                format!("CUA tool {name:?} requires an exact window session"),
            ));
        }
        let result = call_driver_tool(
            &self.driver,
            name,
            arguments.to_string(),
            &format!("call CUA {name}"),
        )
        .await?;
        ensure_tool_ok(&format!("call CUA {name}"), &result)?;
        native_tool_result(result)
    }

    /// Capture the full desktop without widening any window-scoped session.
    pub async fn desktop_snapshot(&self) -> ComputerUseResult<ComputerUseDesktopSnapshot> {
        self.desktop_snapshot_for(None).await
    }

    async fn desktop_snapshot_for(
        &self,
        session: Option<&str>,
    ) -> ComputerUseResult<ComputerUseDesktopSnapshot> {
        interactive_desktop::require_desktop_observation_available().map_err(|error| {
            if session.is_some() {
                interactive_desktop::with_session_status(error, true)
            } else {
                error
            }
        })?;
        let mut arguments = json!({});
        if let Some(session) = session {
            arguments["session"] = Value::String(session.to_owned());
        }
        let result = call_driver_tool(
            &self.driver,
            "get_desktop_state",
            arguments.to_string(),
            "capture CUA desktop state",
        )
        .await?;
        ensure_tool_ok("capture CUA desktop state", &result)?;
        let image = result.images.first().ok_or_else(|| {
            ComputerUseError::new(
                ComputerUseErrorCode::CaptureFailed,
                "CUA desktop state returned no screenshot",
            )
        })?;
        let data = base64::engine::general_purpose::STANDARD
            .decode(&image.data_base64)
            .map_err(|error| {
                ComputerUseError::new(ComputerUseErrorCode::CaptureFailed, error.to_string())
            })?;
        let state = result
            .structured_json
            .as_deref()
            .and_then(|json| serde_json::from_str(json).ok())
            .unwrap_or_else(|| json!({}));
        Ok(ComputerUseDesktopSnapshot {
            data,
            state,
            observation_id: format!(
                "desktop-{}",
                OBSERVATION_COUNTER.fetch_add(1, Ordering::Relaxed)
            ),
        })
    }

    pub async fn screen_size(&self) -> ComputerUseResult<Value> {
        self.call_tool_value("get_desktop_state", json!({"metadata_only": "display"}))
            .await
    }

    pub async fn cursor_position(&self) -> ComputerUseResult<Value> {
        self.call_tool_value("get_desktop_state", json!({"metadata_only": "pointer"}))
            .await
    }

    async fn call_tool_value(&self, name: &str, arguments: Value) -> ComputerUseResult<Value> {
        let result = call_driver_tool(
            &self.driver,
            name,
            arguments.to_string(),
            &format!("call CUA {name}"),
        )
        .await?;
        ensure_tool_ok(&format!("call CUA {name}"), &result)?;
        serde_json::from_str(&result.raw_json).map_err(|error| {
            ComputerUseError::new(
                ComputerUseErrorCode::BackendUnavailable,
                format!("CUA {name} returned invalid JSON: {error}"),
            )
        })
    }

    async fn tool_schema(&self, name: &str) -> ComputerUseResult<Value> {
        tool_schema_from_inventory(self.cached_tool_inventory().await?, name)
    }

    async fn cached_tool_inventory(&self) -> ComputerUseResult<&Value> {
        self.tool_inventory
            .get_or_try_init(|| async {
                let raw = self
                    .driver
                    .list_tools_json()
                    .await
                    .map_err(|error| map_driver_error("list CUA tools", error))?;
                serde_json::from_str::<Value>(&raw)
                    .map_err(|error| {
                        ComputerUseError::new(
                            ComputerUseErrorCode::BackendUnavailable,
                            format!("CUA tool inventory returned invalid JSON: {error}"),
                        )
                    })
                    .map(|mut inventory| {
                        if self.read_only_pixels
                            && let Some(object) = inventory.as_object_mut()
                        {
                            object.insert("tools".into(), Value::Array(Vec::new()));
                        }
                        inventory
                    })
            })
            .await
    }
}

struct OwnedBrowserBinding {
    process_id: u32,
    window_handle: u64,
    target_id: String,
}

async fn launch_owned_browser_target(
    driver: &ComputerUseDriver,
    launch: ComputerUseOwnedBrowserLaunchSpec,
    session_id: &str,
    label: &str,
) -> ComputerUseResult<OwnedBrowserBinding> {
    let started = call_driver_tool_with_timeout(
        &driver.driver,
        "start_session",
        json!({
            "session": session_id,
            "cursor_theme": {"theme_id": MOUSE_CURSOR_THEME, "reduced_motion": "auto"},
            "_public_session_label": label,
        })
        .to_string(),
        "start owned-browser bootstrap session",
        Duration::from_secs(60),
    )
    .await?;
    ensure_tool_ok("start owned-browser bootstrap session", &started)?;

    let profile_mode = match launch.profile {
        ComputerUseOwnedBrowserProfile::IsolatedNew => "isolated_new",
    };
    let browser = match launch.browser {
        ComputerUseOwnedBrowserFamily::Chromium => "chromium",
    };
    let prepared = call_driver_tool_with_timeout(
        &driver.driver,
        "browser_prepare",
        json!({
            "session": session_id,
            "allow_launch": true,
            "profile": {"mode": profile_mode},
        })
        .to_string(),
        "launch task-owned isolated browser",
        Duration::from_secs(60),
    )
    .await?;
    ensure_tool_ok("launch task-owned isolated browser", &prepared)?;
    let prepared = tool_structured_content(&prepared, "browser_prepare")?;
    let process_id = owned_browser_prepare_pid(&prepared)?;

    // Native/CDP proof can spend 32 seconds on the SDK's bounded reconnect.
    let deadline = tokio::time::Instant::now() + session::BROWSER_TOOL_CALL_TIMEOUT;
    let mut last_binding_failure = "no_visible_window";
    while tokio::time::Instant::now() < deadline {
        let windows = call_driver_tool_with_timeout(
            &driver.driver,
            "list_windows",
            json!({"pid": process_id, "on_screen_only": true}).to_string(),
            "list task-owned browser windows",
            Duration::from_secs(10)
                .min(deadline.saturating_duration_since(tokio::time::Instant::now())),
        )
        .await?;
        ensure_tool_ok("list task-owned browser windows", &windows)?;
        let windows = tool_structured_content(&windows, "list_windows")?["windows"]
            .as_array()
            .cloned()
            .ok_or_else(|| {
                ComputerUseError::new(
                    ComputerUseErrorCode::BackendUnavailable,
                    "CUA list_windows omitted task-owned browser windows",
                )
            })?;
        for window in windows {
            let Some(target) = WindowTarget::from_value(&window) else {
                continue;
            };
            if target.pid != process_id || target.window_id == 0 {
                continue;
            }
            let state = call_driver_tool_with_timeout(
                &driver.driver,
                "get_browser_state",
                json!({
                    "pid": process_id,
                    "window_id": target.window_id,
                    "session": session_id,
                })
                .to_string(),
                "derive task-owned browser target",
                deadline.saturating_duration_since(tokio::time::Instant::now()),
            )
            .await;
            let state = state.map_err(|error| ComputerUseError {
                message: format!("task-owned browser state request failed: {:?}", error.code),
                ..error
            })?;
            ensure_tool_ok("derive task-owned browser target", &state).map_err(|error| {
                ComputerUseError::new(error.code, "task-owned browser state tool failed")
            })?;
            let state = tool_structured_content(&state, "get_browser_state")?;
            if let Some(reason) = owned_browser_binding_failure(&state) {
                if state["status"] == "refused" {
                    return Err(ComputerUseError::new(
                        ComputerUseErrorCode::BrowserRefused,
                        reason,
                    ));
                }
                last_binding_failure = reason;
                continue;
            }
            return Ok(OwnedBrowserBinding {
                process_id,
                window_handle: target.window_id,
                target_id: state["target_id"].as_str().unwrap().to_owned(),
            });
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    Err(ComputerUseError::new(
        ComputerUseErrorCode::BackendUnavailable,
        format!(
            "the task-owned {browser} browser did not expose one exact PID/window/CDP binding within {} seconds; last_binding_failure={last_binding_failure}",
            session::BROWSER_TOOL_CALL_TIMEOUT.as_secs()
        ),
    ))
}

fn owned_browser_binding_failure(state: &Value) -> Option<&'static str> {
    if state["status"] == "refused" {
        return Some(match state["refusal"]["code"].as_str() {
            Some("browser_consent_required") => "browser_consent_required",
            Some("browser_consent_revoked") => "browser_consent_revoked",
            Some("browser_route_unavailable") => "browser_route_unavailable",
            Some("browser_endpoint_owner_mismatch") => "browser_endpoint_owner_mismatch",
            Some("browser_binding_ambiguous") => "browser_binding_ambiguous",
            Some("browser_wrong_target_refused") => "browser_wrong_target_refused",
            Some("browser_requires_setup") => "browser_requires_setup",
            _ => "browser_state_refused",
        });
    }
    if state["binding_quality"] != "exact" {
        return Some("binding_not_exact");
    }
    if state["mutation_allowed"] != true {
        return Some("mutation_not_allowed");
    }
    if state["target_id"]
        .as_str()
        .is_none_or(|value| value.trim().is_empty())
    {
        return Some("target_id_missing");
    }
    let active_tabs = state["tabs"].as_array().map_or(0, |tabs| {
        tabs.iter().filter(|tab| tab["active"] == true).count()
    });
    (active_tabs != 1).then_some("active_tab_not_unique")
}

fn owned_browser_prepare_pid(prepared: &Value) -> ComputerUseResult<u32> {
    // Browser refusals are successful MCP calls with status=refused, not
    // isError=true. Preserve the stable reason without copying upstream
    // messages/details, which can contain profile paths or endpoints.
    let required = [
        ("/status", json!("ok")),
        ("/action", json!("launched_isolated_browser")),
        ("/side_effects/launched_browser", json!(true)),
        ("/side_effects/created_profile", json!(true)),
    ];
    let mismatches = required
        .iter()
        .filter(|(path, expected)| prepared.pointer(path) != Some(expected))
        .map(|(path, _)| {
            let observed = match prepared.pointer(path) {
                None => "missing",
                Some(Value::Null) => "null",
                Some(Value::Bool(false)) => "false",
                Some(Value::String(value)) if value == "refused" => "refused",
                Some(_) => "unexpected_value",
            };
            format!("{path}={observed}")
        })
        .collect::<Vec<_>>();
    if !mismatches.is_empty() {
        let refusal = match prepared["refusal"]["code"].as_str() {
            Some(
                code @ ("browser_route_unavailable"
                | "browser_requires_setup"
                | "browser_endpoint_owner_mismatch"
                | "browser_consent_required"
                | "browser_consent_revoked"
                | "browser_origin_outside_scope"),
            ) => code,
            Some(_) => "unrecognized_refusal",
            None => "no_refusal_code",
        };
        let recovery = if cfg!(windows) && refusal == "browser_route_unavailable" {
            " If the runtime is elevated on Windows, use a standard-user runtime: the protected-installation check requires vendor-signed Chrome or Edge files and parent directories that the runtime cannot modify."
        } else {
            ""
        };
        return Err(ComputerUseError::new(
            ComputerUseErrorCode::BrowserRefused,
            format!(
                "CUA did not create the authorized isolated browser profile: {refusal}; {}.{recovery}",
                mismatches.join(", ")
            ),
        ));
    }
    prepared["prepared_pid"]
        .as_u64()
        .and_then(|value| u32::try_from(value).ok())
        .filter(|value| *value > 0)
        .ok_or_else(|| {
            ComputerUseError::new(
                ComputerUseErrorCode::BackendUnavailable,
                "CUA browser_prepare returned a missing or invalid derived browser PID",
            )
        })
}

fn tool_structured_content(
    result: &cua_driver_sdk::ToolResult,
    tool: &str,
) -> ComputerUseResult<Value> {
    let value: Value = serde_json::from_str(result.structured_json.as_deref().unwrap_or("null"))
        .map_err(|error| {
            ComputerUseError::new(
                ComputerUseErrorCode::BackendUnavailable,
                format!("CUA {tool} returned invalid JSON: {error}"),
            )
        })?;
    if value.is_object() {
        Ok(value)
    } else {
        Err(ComputerUseError::new(
            ComputerUseErrorCode::BackendUnavailable,
            format!("CUA {tool} omitted structuredContent"),
        ))
    }
}

pub(crate) fn diagnostic_tool_check(result: ComputerUseResult<ComputerUseToolResult>) -> Value {
    match result {
        Ok(result) => json!({
            "success": result.status == ComputerUseToolStatus::Succeeded,
            "status": result.status,
            "degraded": result.degraded,
            "summary": result.text,
            "result": result.value.get("structuredContent").unwrap_or(&result.value),
        }),
        Err(error) => json!({
            "success": false,
            "code": error.code,
            "message": error.message,
        }),
    }
}

pub(crate) fn diagnostic_health_check_passes(health: &Value, name: &str) -> bool {
    diagnostic_health_check(health, name)
        .and_then(|check| check["status"].as_str())
        .is_some_and(|status| status == "pass" || status == "skip")
}

fn diagnostic_health_check<'a>(health: &'a Value, name: &str) -> Option<&'a Value> {
    health["result"]["checks"].as_array().and_then(|checks| {
        checks
            .iter()
            .find(|check| check["name"].as_str() == Some(name))
    })
}

pub(crate) fn diagnostic_semantic_route(
    base_ready: bool,
    permissions: &Value,
    health: &Value,
    supports_exact_windows_uia: bool,
) -> Value {
    if !base_ready {
        return json!({"ready": false, "degraded": false});
    }
    if diagnostic_health_check_passes(health, "ax_capability") {
        return json!({"ready": true, "degraded": false, "mode": "driver_accessibility"});
    }

    let failure_detail = diagnostic_health_check(health, "ax_capability").and_then(|check| {
        check["data"]["error_detail"]
            .as_str()
            .or_else(|| check["error_detail"].as_str())
            .or_else(|| check["summary"].as_str())
    });
    let global_enumeration_degraded = failure_detail.is_some_and(|detail| {
        let detail = detail.to_ascii_lowercase();
        detail.contains("desktop enumeration exceeded")
            || detail.contains("busy with an earlier timed-out provider call")
    });
    let uia_permission = permissions["result"]["uia"].as_bool() == Some(true);
    if supports_exact_windows_uia && uia_permission && global_enumeration_degraded {
        return json!({
            "ready": true,
            "degraded": true,
            "mode": "exact_window_uia_fallback",
            "global_enumeration_ready": false,
            "reason": "uia_global_enumeration_timeout",
        });
    }

    json!({"ready": false, "degraded": false})
}

pub(crate) fn tool_schema_from_inventory(
    inventory: &Value,
    name: &str,
) -> ComputerUseResult<Value> {
    inventory["tools"]
        .as_array()
        .and_then(|tools| {
            tools
                .iter()
                .find(|tool| tool["name"].as_str() == Some(name))
        })
        .and_then(|tool| tool.get("inputSchema"))
        .cloned()
        .ok_or_else(|| {
            ComputerUseError::new(
                ComputerUseErrorCode::InvalidAction,
                format!("CUA tool {name:?} is not present in the live inventory"),
            )
        })
}

/// Disable the upstream marker during startup. A failure here means the
/// session may be half-started, so it is safe to end the upstream session.
async fn disable_session_marker(
    driver: &ComputerUseDriver,
    session_id: &str,
    context: &str,
) -> ComputerUseResult<()> {
    if let Err(error) = disable_session_marker_without_cleanup(driver, session_id, context).await {
        cleanup_started_session(driver, session_id).await;
        return Err(error);
    }
    Ok(())
}

/// Disable the upstream marker for a live handoff. The session is already
/// active and owned by the Host: a failed marker update must leave it running
/// so retry and subsequent requests still work. Only startup uses the
/// cleanup-triggering variant above.
async fn disable_session_marker_without_cleanup(
    driver: &ComputerUseDriver,
    session_id: &str,
    context: &str,
) -> ComputerUseResult<()> {
    if !driver.upstream_cursor_renderer_enabled() {
        return Ok(());
    }
    let result = call_driver_tool(
        &driver.driver,
        "set_agent_cursor",
        json!({"session": session_id, "enabled": false}).to_string(),
        context,
    )
    .await?;
    ensure_tool_ok(context, &result)?;
    Ok(())
}

async fn enable_session_marker_without_cleanup(
    driver: &ComputerUseDriver,
    session_id: &str,
    context: &str,
) -> ComputerUseResult<()> {
    if !driver.upstream_cursor_renderer_enabled() {
        return Ok(());
    }

    let result = call_driver_tool(
        &driver.driver,
        "set_agent_cursor",
        json!({
            "session": session_id,
            "enabled": true,
            "motion": {"glide_duration_ms": CURSOR_GLIDE_MS},
        })
        .to_string(),
        context,
    )
    .await?;
    ensure_tool_ok(context, &result)?;
    Ok(())
}

async fn enable_session_marker(
    driver: &ComputerUseDriver,
    session_id: &str,
    context: &str,
) -> ComputerUseResult<()> {
    if let Err(error) = enable_session_marker_without_cleanup(driver, session_id, context).await {
        cleanup_started_session(driver, session_id).await;
        return Err(error);
    }
    Ok(())
}

fn confirm_startup_cleanup_not_needed(mut error: ComputerUseError) -> ComputerUseError {
    error
        .details
        .get_or_insert_default()
        .startup_cleanup_confirmed = Some(true);
    error
}

async fn cleanup_started_session(driver: &ComputerUseDriver, session_id: &str) -> bool {
    call_driver_tool(
        &driver.driver,
        "end_session",
        json!({"session": session_id}).to_string(),
        "cleanup CUA session",
    )
    .await
    .and_then(|result| {
        ensure_tool_ok("cleanup CUA session", &result)?;
        tool_structured_content(&result, "end_session")
    })
    .is_ok_and(|state| {
        state["session"] == session_id
            && state["active"] == false
            && state["status"] != "refused"
            && state.get("refusal").is_none()
    })
}

/// A long-lived, exact-window Computer Use session.
struct ActiveShowcase {
    recorder: ShowcaseRecorder,
    owns_live_observation: bool,
}

struct LiveObservationStartOutcome {
    state: Value,
    disposition: LiveObservationStartDisposition,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum UpstreamSessionState {
    Inactive,
    Active,
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    UnixPixelsOnly {
        input_available: bool,
    },
    #[cfg(windows)]
    VisualOnly {
        reason: String,
    },
}

#[cfg(windows)]
fn visual_only_start_degradation(error: &ComputerUseError) -> Option<String> {
    (error.code == ComputerUseErrorCode::InputFailed
        && error
            .details
            .as_ref()
            .is_some_and(|details| details.timed_out == Some(true)))
    .then(|| error.message.clone())
}

pub struct ComputerUseSession {
    driver: ComputerUseDriver,
    scope: ComputerUseTargetScope,
    app_name: String,
    agent_name: String,
    session_id: String,
    marker: ComputerUseMarker,
    execution_fence: Option<SessionExecutionFence>,
    target: Option<WindowTarget>,
    pub(crate) observation: Option<ComputerUseObservation>,
    pub(crate) latest_target_frame_digest: Option<u64>,
    pub(crate) latest_target_frame_png: Option<(String, Vec<u8>)>,
    /// Full accessibility root from the most recent snapshot, retained for
    /// semantic-action authorization. Cleared whenever observations are
    /// invalidated, so actions never authorize against a stale tree.
    pub(crate) last_accessibility_snapshot: Option<Arc<serde_json::Value>>,
    /// Incremental-diff baseline, kept separate from action-authorization
    /// state so an ordinary `snapshot -> action -> diff snapshot` cycle still
    /// reports a delta instead of degrading to a full tree. Bound to the
    /// window identity and cleared on session invalidation.
    pub(crate) diff_baseline: Option<(u32, u64, Arc<serde_json::Value>)>,
    sdk_element_tokens: Option<sdk_action_compat::ObservedSdkElementTokens>,
    #[cfg(any(windows, test))]
    observed_element_bounds: Option<element_fallback::ObservedElementBounds>,
    #[cfg(windows)]
    native_frame_metadata: Option<window_commands::NativeWindowFrameMetadata>,
    #[cfg(windows)]
    native_menu_metadata: Option<native_menu_commands::NativeMenuMetadata>,
    #[cfg(windows)]
    capture_popup_metadata: Option<capture_popup::CapturePopupMetadata>,
    #[cfg(windows)]
    capture_popup_initial_root: Option<dcc_cua_platform_windows::ExactWindowPixelInstanceEvidence>,
    #[cfg(windows)]
    capture_preparation:
        Option<dcc_cua_platform_windows::capture_preparation::CapturePreparationHandle>,
    action_evidence_epoch: ActionEvidenceEpoch,
    #[cfg(windows)]
    snapshot_device: dcc_cua_platform_windows::SnapshotDevice,
    live_observation: Option<LiveObservation>,
    post_action_live_sequence_fence: Option<LiveObservationFence>,
    observation_transition_live_sequence_fence: Option<LiveObservationFence>,
    showcase: Option<ActiveShowcase>,
    last_recording_video: Option<RecordingVideoTerminalEvidence>,
    local_cleanup: LocalSessionCleanup,
    recording_active: bool,
    recording_expected_video: bool,
    recording_health: Option<RecordingHealth>,
    recording_keepalive: Option<RecordingKeepalive>,
    recording_authorization: Option<Arc<dcc_cua_showcase::RecordingAuthorization>>,
    recording_audio_grant: Option<dcc_cua_protocol::recording_audio::ProcessAudioGrant>,
    native_task_authorization: Option<Arc<crate::NativeTaskAuthorization>>,
    #[cfg(windows)]
    pub(crate) windows_uia: Option<WindowsUiaFallback>,
    /// A one-use worker for the next read. Never participates in dispatch.
    #[cfg(windows)]
    pub(crate) uia_readback: Option<crate::windows_uia_fallback::UiaReadback>,
    upstream_session_state: UpstreamSessionState,
    last_upstream_session_refresh: Option<Instant>,
    active: bool,
    escalated: bool,
    pub(crate) uia_timeout_escalated: bool,
    pixel_observation_route: Option<PixelObservationRoute>,
    suppress_upstream_cursor_marker: bool,
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    unix_pixels: Option<unix_pixels::Handle>,
    #[cfg(feature = "test-support")]
    pub(crate) synthetic_test_session: bool,
    #[cfg(feature = "test-support")]
    pub(crate) synthetic_remote_lease_window_state: Option<Value>,
}

impl ComputerUseSession {
    /// Seed immutable synthetic observation evidence for downstream boundary
    /// tests. The session remains inactive, so a policy regression still
    /// cannot send input to a real desktop.
    #[cfg(feature = "test-support")]
    #[doc(hidden)]
    pub fn seed_test_observation(&mut self, observation: ComputerUseObservation) {
        self.observation = Some(observation);
    }

    /// Seed an active exact-window session for downstream transport-boundary
    /// tests without starting a banner or touching a real desktop.
    #[cfg(feature = "test-support")]
    #[doc(hidden)]
    pub fn seed_test_active_window(&mut self, observation: ComputerUseObservation) {
        self.target = Some(WindowTarget {
            pid: observation.process_id,
            window_id: observation.window_handle,
            title: observation.window_title.clone(),
            app_name: "synthetic-test.exe".into(),
            bounds: observation.source_rect,
            is_foreground: true,
            is_minimized: false,
            is_on_screen: true,
            z_index: None,
        });
        self.observation = Some(observation);
        self.upstream_session_state = UpstreamSessionState::Active;
        self.last_upstream_session_refresh = Some(Instant::now());
        self.active = true;
        self.synthetic_test_session = true;
    }

    async fn finish_started_session(
        &mut self,
        target: WindowTarget,
        request: &ComputerUseSessionStartRequest,
        activation: Option<Value>,
    ) -> ComputerUseResult<Value> {
        #[cfg(windows)]
        {
            self.native_frame_metadata = None;
            self.native_menu_metadata = None;
            self.capture_popup_metadata = None;
            self.capture_popup_initial_root =
                dcc_cua_platform_windows::exact_window_native_state(target.pid, target.window_id)
                    .ok()
                    .map(|state| state.instance);
        }
        self.app_name = resolved_application_name(&self.app_name, &target);
        self.marker.label = localized_control_label(&self.agent_name, &self.app_name);
        let execution_fence = match SessionExecutionFence::start_with_motion(
            FenceTarget {
                process_id: target.pid,
                window_handle: target.window_id,
            },
            request.indicator_motion,
        ) {
            Ok(fence) => fence,
            Err(error) => {
                cleanup_started_session(&self.driver, &self.session_id).await;
                return Err(map_indicator_error("start execution fence", error));
            }
        };
        self.target = Some(target.clone());
        self.execution_fence = Some(execution_fence);
        #[cfg(windows)]
        {
            self.windows_uia = None;
            self.uia_readback = None;
        }
        self.active = true;
        self.escalated = false;
        self.uia_timeout_escalated = false;
        if self.suppress_upstream_cursor_marker {
            self.marker.visible = false;
            self.marker.backend = "dcc-buddy";
        } else {
            self.marker.visible = true;
        }
        let banner = self.banner_status();
        let mut started = json!({
            "success": true,
            "target": target,
            "marker": self.marker,
            "banner": banner,
            "cursor_theme": MOUSE_CURSOR_THEME,
            "backend": "cua-driver-sdk",
            "upstream_session": self.upstream_session_status(),
        });
        if let Some(activation) = activation {
            started["activation"] =
                attach_indicator_motion_to_activation(activation, &started["banner"]);
        }
        Ok(started)
    }
}

/// A bounded desktop-scope session for screen-absolute discovery and input.
/// Window-scoped sessions remain the preferred path for semantic controls.
pub struct ComputerUseDesktopSession {
    driver: ComputerUseDriver,
    session_id: String,
    marker: ComputerUseMarker,
    suppress_upstream_cursor_marker: bool,
    active: bool,
    latest_observation_id: Option<String>,
}

impl std::fmt::Debug for ComputerUseDesktopSession {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("ComputerUseDesktopSession")
            .field("session_id", &self.session_id)
            .field("active", &self.active)
            .finish_non_exhaustive()
    }
}

impl ComputerUseDesktopSession {
    fn new(
        driver: ComputerUseDriver,
        agent_name: String,
        session_id: String,
    ) -> ComputerUseResult<Self> {
        if session_id.trim().is_empty() {
            return Err(ComputerUseError::new(
                ComputerUseErrorCode::InvalidAction,
                "desktop session_id must not be empty",
            ));
        }
        Ok(Self {
            driver,
            session_id,
            marker: ComputerUseMarker {
                visible: false,
                label: localized_control_label(&agent_name, "Desktop"),
                backend: "cua-driver-sdk",
            },
            suppress_upstream_cursor_marker: false,
            active: false,
            latest_observation_id: None,
        })
    }

    /// Return the current marker metadata for this desktop session.
    #[must_use]
    pub fn marker(&self) -> &ComputerUseMarker {
        &self.marker
    }

    /// Suppress the fallback upstream purple cursor marker when `dcc-buddy`
    /// renders the live companion overlay instead.
    pub fn set_suppress_upstream_cursor_marker(&mut self, suppress: bool) -> ComputerUseResult<()> {
        if self.active {
            return Err(ComputerUseError::new(
                ComputerUseErrorCode::InvalidAction,
                "cannot change cursor marker suppression while desktop session is active",
            ));
        }
        self.suppress_upstream_cursor_marker = suppress;
        if suppress {
            self.marker.backend = "dcc-buddy";
            self.marker.visible = false;
        } else {
            self.marker.backend = "cua-driver-sdk";
        }
        Ok(())
    }

    /// Restore the fallback upstream cursor marker if a `dcc-buddy` handoff
    /// failed or disconnected during startup.
    pub async fn restore_upstream_cursor_marker(&mut self) -> ComputerUseResult<()> {
        if !self.suppress_upstream_cursor_marker {
            return Ok(());
        }
        if self.active {
            enable_session_marker_without_cleanup(
                &self.driver,
                &self.session_id,
                "restore CUA desktop marker",
            )
            .await?;
            self.marker.visible = self.driver.upstream_cursor_renderer_enabled();
        }
        self.suppress_upstream_cursor_marker = false;
        self.marker.backend = "cua-driver-sdk";
        Ok(())
    }

    /// Delegate only after the Host has confirmed the companion's session.
    pub async fn delegate_upstream_cursor_marker(&mut self) -> ComputerUseResult<()> {
        if self.suppress_upstream_cursor_marker {
            return Ok(());
        }
        if self.active {
            disable_session_marker_without_cleanup(
                &self.driver,
                &self.session_id,
                "delegate CUA desktop marker",
            )
            .await?;
        }
        self.suppress_upstream_cursor_marker = true;
        self.marker.backend = "dcc-buddy";
        self.marker.visible = false;
        Ok(())
    }

    pub async fn start(&mut self) -> ComputerUseResult<Value> {
        if self.active {
            return Err(ComputerUseError::new(
                ComputerUseErrorCode::InvalidAction,
                "desktop session is already active",
            ));
        }
        interactive_desktop::require_desktop_observation_available()
            .map_err(|error| interactive_desktop::with_session_status(error, self.active))?;
        let result = call_driver_tool(
            &self.driver.driver,
            "start_session",
            json!({
                "session": self.session_id,
                "cursor_theme": {"theme_id": MOUSE_CURSOR_THEME, "reduced_motion": "auto"},
                "_public_session_label": self.marker.label,
            })
            .to_string(),
            "start CUA desktop session",
        )
        .await?;
        ensure_tool_ok("start CUA desktop session", &result)?;
        if !self.suppress_upstream_cursor_marker {
            enable_session_marker(&self.driver, &self.session_id, "show CUA desktop marker")
                .await?;
            self.marker.visible = true;
        } else {
            disable_session_marker(
                &self.driver,
                &self.session_id,
                "suppress CUA desktop marker",
            )
            .await?;
            self.marker.visible = false;
            self.marker.backend = "dcc-buddy";
        }
        self.active = true;
        Ok(json!({"success": true, "active": true, "marker": self.marker}))
    }

    pub async fn screenshot(&mut self) -> ComputerUseResult<ComputerUseDesktopSnapshot> {
        if !self.active {
            return Err(ComputerUseError::new(
                ComputerUseErrorCode::InvalidAction,
                "desktop session is not active",
            ));
        }
        let snapshot = tokio::time::timeout(
            INPUT_CALL_TIMEOUT,
            self.driver.desktop_snapshot_for(Some(&self.session_id)),
        )
        .await
        .map_err(|_| {
            ComputerUseError::new(
                ComputerUseErrorCode::InputFailed,
                "CUA desktop snapshot timed out; the desktop session was invalidated",
            )
        })??;
        self.latest_observation_id = Some(snapshot.observation_id.clone());
        Ok(snapshot)
    }

    pub async fn perform_action(
        &mut self,
        action: &ComputerUseAction,
    ) -> ComputerUseResult<ComputerUseToolResult> {
        if !self.active {
            return Err(ComputerUseError::new(
                ComputerUseErrorCode::InvalidAction,
                "desktop session is not active",
            ));
        }
        validate_action_route(action, false)?;
        if action.element_index.is_some()
            || action.element_token.is_some()
            || matches!(action.action.as_str(), "set_text" | "set_value")
        {
            return Err(ComputerUseError::new(
                ComputerUseErrorCode::InvalidAction,
                "desktop actions support only screen-coordinate input",
            ));
        }
        let observation_matches = self
            .latest_observation_id
            .as_deref()
            .zip(action.observation_id.as_deref())
            .is_some_and(|(latest, requested)| latest == requested);
        if !observation_matches {
            return Err(ComputerUseError::new(
                ComputerUseErrorCode::StaleObservation,
                "take a fresh desktop snapshot before acting",
            ));
        }
        interactive_desktop::require_input_available()
            .map_err(|error| interactive_desktop::with_session_status(error, self.active))?;
        let command = desktop_action_arguments(action, &self.session_id)?;
        let tool = command.tool;
        let result = call_driver_tool(
            &self.driver.driver,
            tool,
            command.arguments.to_string(),
            &format!("execute desktop CUA {tool}"),
        )
        .await?;
        ensure_tool_ok(&format!("execute desktop CUA {tool}"), &result)?;
        let mut result = native_tool_result(result)?;
        self.latest_observation_id = None;
        result.value = json!({
            "success": true,
            "action": action,
            "marker": self.marker,
            "cua": result.value,
        });
        Ok(result)
    }

    pub async fn stop(&mut self) -> ComputerUseResult<Value> {
        if !self.active {
            return Ok(json!({"success": true, "active": false}));
        }
        let result = call_driver_tool(
            &self.driver.driver,
            "end_session",
            json!({"session": self.session_id}).to_string(),
            "stop CUA desktop session",
        )
        .await;
        if let Err(error) = &result {
            self.active = false;
            self.marker.visible = false;
            self.latest_observation_id = None;
            return Err(error.clone());
        }
        let result = result?;
        ensure_tool_ok("stop CUA desktop session", &result)?;
        self.active = false;
        self.marker.visible = false;
        self.latest_observation_id = None;
        Ok(json!({"success": true, "active": false, "marker": self.marker}))
    }
}

#[cfg(windows)]
fn mark_foreground_window(windows: &mut [WindowTarget]) {
    let foreground = unsafe { windows_sys::Win32::UI::WindowsAndMessaging::GetForegroundWindow() }
        as usize as u64;
    for window in windows {
        window.is_foreground = window.window_id == foreground;
    }
}

#[cfg(not(windows))]
fn mark_foreground_window(windows: &mut [WindowTarget]) {
    if windows.iter().any(|window| window.is_foreground) {
        return;
    }
    mark_foreground_by_z_index(windows);
}

#[cfg(any(not(windows), test))]
pub(crate) fn mark_foreground_by_z_index(windows: &mut [WindowTarget]) {
    let Some(highest) = windows.iter().filter_map(|window| window.z_index).max() else {
        return;
    };
    for window in windows {
        window.is_foreground = window.z_index == Some(highest);
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum WindowWaitProbeOutcome<T> {
    TimedOut,
    Completed(T),
}

pub(crate) async fn wait_for_window_probe_until<T>(
    deadline: tokio::time::Instant,
    probe: impl std::future::Future<Output = T>,
) -> WindowWaitProbeOutcome<T> {
    tokio::select! {
        biased;
        _ = tokio::time::sleep_until(deadline) => WindowWaitProbeOutcome::TimedOut,
        result = probe => WindowWaitProbeOutcome::Completed(result),
    }
}

fn window_wait_timeout() -> ComputerUseError {
    ComputerUseError::new(
        ComputerUseErrorCode::MissingWindow,
        "window query timed out",
    )
}

async fn list_windows_with_driver(
    driver: &Arc<CuaDriver>,
    pid: Option<u32>,
    on_screen_only: bool,
) -> ComputerUseResult<Vec<Value>> {
    if let Some(windows) = crate::window_target::native_inventory(pid, on_screen_only) {
        return windows;
    }
    let mut arguments = json!({});
    if let Some(pid) = pid {
        arguments["pid"] = json!(pid);
    }
    if on_screen_only {
        arguments["on_screen_only"] = Value::Bool(true);
    }
    let result = call_driver_tool(
        driver,
        "list_windows",
        arguments.to_string(),
        "list CUA windows",
    )
    .await?;
    ensure_tool_ok("list CUA windows", &result)?;
    sdk_window_entries(&result)
}

fn sdk_window_entries(result: &cua_driver_sdk::ToolResult) -> ComputerUseResult<Vec<Value>> {
    let value: Value = serde_json::from_str(result.structured_json.as_deref().unwrap_or("null"))
        .map_err(|error| {
            ComputerUseError::new(ComputerUseErrorCode::BackendUnavailable, error.to_string())
        })?;
    let windows = value["windows"].as_array().cloned().ok_or_else(|| {
        ComputerUseError::new(
            ComputerUseErrorCode::BackendUnavailable,
            "CUA list_windows omitted structuredContent.windows",
        )
    })?;
    Ok(windows
        .into_iter()
        .filter(|row| !crate::window_target::is_ghost_window_row(row))
        .collect())
}
