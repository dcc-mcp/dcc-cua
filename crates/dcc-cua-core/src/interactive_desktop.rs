#[cfg(windows)]
use crate::desktop_context::{
    process_window_station_name, thread_desktop_name, thread_desktop_receives_input,
};

use serde_json::{Value, json};

use crate::{
    ComputerUseCompletionState, ComputerUseError, ComputerUseErrorCode, ComputerUseErrorDetails,
    ComputerUseErrorPhase, ComputerUseInputState, ComputerUseResult,
};

#[cfg(windows)]
const WINDOWS_SESSION_ACTIVE: i32 = windows_sys::Win32::System::RemoteDesktop::WTSActive;
#[cfg(windows)]
const WINDOWS_SESSION_DISCONNECTED: i32 =
    windows_sys::Win32::System::RemoteDesktop::WTSDisconnected;
#[cfg(all(test, not(windows)))]
const WINDOWS_SESSION_ACTIVE: i32 = 0;
#[cfg(all(test, not(windows)))]
const WINDOWS_SESSION_DISCONNECTED: i32 = 4;

pub(crate) fn diagnostic() -> Value {
    #[cfg(windows)]
    {
        WindowsDesktopProbe::read(true).diagnostic()
    }
    #[cfg(not(windows))]
    platform_managed_diagnostic()
}

/// Return the read-only interactive desktop probe used by remote session
/// continuity checks. Callers must treat this as diagnostic evidence only;
/// it never grants foreground or input authority.
pub fn interactive_desktop_diagnostic() -> Value {
    diagnostic()
}

#[cfg(any(not(windows), test))]
#[allow(dead_code)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum NonWindowsPlatform {
    MacOs,
    Linux,
    Other,
}

#[cfg(not(windows))]
impl NonWindowsPlatform {
    const fn current() -> Self {
        #[cfg(target_os = "macos")]
        {
            Self::MacOs
        }
        #[cfg(target_os = "linux")]
        {
            Self::Linux
        }
        #[cfg(not(any(target_os = "macos", target_os = "linux")))]
        {
            Self::Other
        }
    }
}

#[cfg(any(not(windows), test))]
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct NonWindowsEnvironmentProbe {
    pub app_sandbox_container_id: bool,
    pub ssh_session: bool,
    pub ci: bool,
    pub codex_sandbox: bool,
    pub dockerenv_exists: bool,
    pub container_env: bool,
    pub has_display: bool,
    pub has_wayland_display: bool,
}

#[cfg(any(not(windows), test))]
impl NonWindowsEnvironmentProbe {
    #[cfg(not(windows))]
    fn read() -> Self {
        let env_non_empty = |key: &str| std::env::var_os(key).is_some_and(|val| !val.is_empty());
        Self {
            app_sandbox_container_id: env_non_empty("APP_SANDBOX_CONTAINER_ID"),
            ssh_session: env_non_empty("SSH_CONNECTION") || env_non_empty("SSH_TTY"),
            ci: env_non_empty("CI"),
            codex_sandbox: env_non_empty("CODEX_SANDBOX"),
            dockerenv_exists: std::path::Path::new("/.dockerenv").exists(),
            container_env: env_non_empty("container"),
            has_display: env_non_empty("DISPLAY"),
            has_wayland_display: env_non_empty("WAYLAND_DISPLAY"),
        }
    }

    pub(crate) fn sandbox_reasons(&self, platform: NonWindowsPlatform) -> Vec<&'static str> {
        let mut reasons = Vec::new();
        match platform {
            NonWindowsPlatform::MacOs => {
                if self.app_sandbox_container_id {
                    reasons.push("app_sandbox_container");
                }
                if self.ssh_session {
                    reasons.push("ssh_session");
                }
                if self.ci {
                    reasons.push("ci");
                }
                if self.codex_sandbox {
                    reasons.push("codex_sandbox");
                }
            }
            NonWindowsPlatform::Linux => {
                if self.dockerenv_exists {
                    reasons.push("docker_container");
                }
                if self.container_env {
                    reasons.push("container_env");
                }
                if self.codex_sandbox {
                    reasons.push("codex_sandbox");
                }
                if self.has_wayland_display && !self.has_display {
                    reasons.push("wayland_without_x11_display");
                } else if !self.has_display && !self.has_wayland_display {
                    reasons.push("missing_display");
                }
            }
            NonWindowsPlatform::Other => {
                if self.ci {
                    reasons.push("ci");
                }
                if self.codex_sandbox {
                    reasons.push("codex_sandbox");
                }
            }
        }
        reasons
    }
}

#[cfg(any(not(windows), test))]
pub(crate) fn platform_managed_diagnostic_from_probe(
    platform: NonWindowsPlatform,
    probe: &NonWindowsEnvironmentProbe,
) -> Value {
    let reasons = probe.sandbox_reasons(platform);
    let sandboxed = !reasons.is_empty();
    let message = if sandboxed {
        format!(
            "Interactive desktop readiness is reported by the platform CUA runtime (sandboxed or restricted environment detected: {}; run capture outside the sandbox in a native unlocked desktop session for higher framerate and visual fidelity)",
            reasons.join(", ")
        )
    } else {
        "Interactive desktop readiness is reported by the platform CUA runtime".to_string()
    };
    json!({
        "success": true,
        "code": "interactive_desktop_platform_managed",
        "message": message,
        "observation_ready": true,
        "input_ready": true,
        "input_surface_ready": true,
        "sandboxed": sandboxed,
        "sandbox_reasons": reasons,
    })
}

#[cfg(not(windows))]
pub(crate) fn platform_managed_diagnostic() -> Value {
    let probe = NonWindowsEnvironmentProbe::read();
    platform_managed_diagnostic_from_probe(NonWindowsPlatform::current(), &probe)
}

pub(crate) fn require_desktop_observation_available() -> ComputerUseResult<()> {
    #[cfg(windows)]
    {
        let probe = WindowsDesktopProbe::read(false);
        if probe.desktop_ready() {
            Ok(())
        } else {
            require_desktop_observation_from(&probe.diagnostic())
        }
    }
    #[cfg(not(windows))]
    {
        let report = diagnostic();
        require_desktop_observation_from(&report)
    }
}

pub(crate) fn require_exact_window_observation_available() -> ComputerUseResult<()> {
    #[cfg(windows)]
    {
        let probe = WindowsDesktopProbe::read(false);
        if probe.observation_ready() {
            Ok(())
        } else {
            require_exact_window_observation_from(&probe.diagnostic())
        }
    }
    #[cfg(not(windows))]
    {
        let report = diagnostic();
        require_exact_window_observation_from(&report)
    }
}

pub(crate) fn require_window_activation_available() -> ComputerUseResult<()> {
    #[cfg(windows)]
    {
        let probe = WindowsDesktopProbe::read(false);
        if probe.observation_ready() {
            Ok(())
        } else {
            require_window_activation_from(&probe.diagnostic())
        }
    }
    #[cfg(not(windows))]
    {
        let report = diagnostic();
        require_window_activation_from(&report)
    }
}

pub(crate) fn require_desktop_observation_from(report: &Value) -> ComputerUseResult<()> {
    if report["success"] == true {
        return Ok(());
    }
    Err(interactive_desktop_preflight_error(
        report["message"]
            .as_str()
            .unwrap_or("interactive desktop is unavailable"),
    ))
}

pub(crate) fn require_exact_window_observation_from(report: &Value) -> ComputerUseResult<()> {
    if report["observation_ready"] == true {
        return Ok(());
    }
    Err(interactive_desktop_preflight_error(
        report["message"]
            .as_str()
            .unwrap_or("exact-window observation is unavailable"),
    ))
}

pub(crate) fn require_window_activation_from(report: &Value) -> ComputerUseResult<()> {
    require_exact_window_observation_from(report)
}

pub(crate) fn require_input_available() -> ComputerUseResult<()> {
    #[cfg(windows)]
    {
        let probe = WindowsDesktopProbe::read(true);
        if probe.input_ready() {
            Ok(())
        } else {
            require_input_available_from(&probe.diagnostic())
        }
    }
    #[cfg(not(windows))]
    {
        let report = diagnostic();
        require_input_available_from(&report)
    }
}

#[cfg(windows)]
struct WindowsDesktopProbe {
    state: Result<i32, String>,
    input_desktop: Result<Option<String>, String>,
    thread_desktop: Result<Option<String>, String>,
    input_surface: Result<(), String>,
    foreground: bool,
    receives_input: Result<bool, String>,
    station: Result<Option<String>, String>,
    interactive_session_id: Result<u32, String>,
}

#[cfg(windows)]
impl WindowsDesktopProbe {
    fn read(probe_input_surface: bool) -> Self {
        let desktop = dcc_cua_platform_windows::desktop_state();
        Self {
            state: windows_session_state(),
            input_desktop: desktop
                .input_desktop_error
                .map_or_else(|| Ok(desktop.input_desktop_name), Err),
            thread_desktop: thread_desktop_name(),
            receives_input: thread_desktop_receives_input(),
            station: process_window_station_name(),
            input_surface: if probe_input_surface {
                windows_input_surface()
            } else {
                Ok(())
            },
            foreground: desktop.has_foreground_window,
            interactive_session_id: windows_process_session_id(),
        }
    }

    // All probes still run on every side of each native fence. Avoid
    // constructing the full diagnostic JSON for the common verified case.
    // Nonstandard, failed and fallback probes retain the diagnostic path.
    fn verified_default(&self) -> bool {
        matches!(self.state, Ok(WINDOWS_SESSION_ACTIVE))
            && matches!(self.receives_input, Ok(true))
            && matches!(&self.input_desktop, Ok(Some(name)) if name.eq_ignore_ascii_case("Default"))
            && matches!(&self.thread_desktop, Ok(Some(name)) if name.eq_ignore_ascii_case("Default"))
            && matches!(&self.station, Ok(Some(name)) if name.eq_ignore_ascii_case("WinSta0"))
    }

    fn desktop_ready(&self) -> bool {
        self.verified_default() || self.diagnostic()["success"] == true
    }

    fn observation_ready(&self) -> bool {
        self.verified_default() || self.diagnostic()["observation_ready"] == true
    }

    fn input_ready(&self) -> bool {
        if self.verified_default() {
            self.input_surface.is_ok()
        } else {
            self.diagnostic()["input_ready"] == true
        }
    }

    fn diagnostic(&self) -> Value {
        let mut report = windows_diagnostic_with_thread_fallback(
            self.state.clone(),
            self.input_desktop
                .as_ref()
                .map(|name| name.as_deref())
                .map_err(String::as_str),
            self.thread_desktop
                .as_ref()
                .map(|name| name.as_deref())
                .map_err(String::as_str),
            self.input_surface.as_ref().copied().map_err(String::as_str),
            self.foreground,
        );
        let mut context = windows_execution_context(
            self.station
                .as_ref()
                .map(|name| name.as_deref())
                .map_err(String::as_str),
            self.thread_desktop
                .as_ref()
                .map(|name| name.as_deref())
                .map_err(String::as_str),
            self.receives_input
                .as_ref()
                .copied()
                .map_err(String::as_str),
            self.input_desktop
                .as_ref()
                .map(|name| name.as_deref())
                .map_err(String::as_str),
        );
        context["process_id"] = Value::from(std::process::id());
        // SAFETY: querying our current thread ID does not open or change a desktop.
        context["thread_id"] =
            Value::from(unsafe { windows_sys::Win32::System::Threading::GetCurrentThreadId() });
        apply_execution_context(&mut report, context);
        report["interactive_session_id"] = self
            .interactive_session_id
            .as_ref()
            .map_or(Value::Null, |session_id| Value::from(*session_id));
        report
    }
}

pub(crate) fn require_input_available_from(report: &Value) -> ComputerUseResult<()> {
    if report["success"] == true && report["input_ready"] == true {
        return Ok(());
    }
    Err(interactive_desktop_preflight_error(
        report["input_message"]
            .as_str()
            .or_else(|| report["message"].as_str())
            .unwrap_or("Windows input surface is unavailable"),
    ))
}

/// Convert a desktop ownership/readiness failure into a recoverable pre-dispatch
/// contract. Remote callers must take a fresh observation after rebinding the
/// interactive desktop; they must never replay the pending input blindly.
/// Callers with session context should attach `session_remains_active` via
/// [`with_session_status`]; stateless probes omit session status.
fn interactive_desktop_preflight_error(message: &str) -> ComputerUseError {
    ComputerUseError::new(ComputerUseErrorCode::InteractiveDesktopUnavailable, message)
        .with_details(ComputerUseErrorDetails {
            phase: Some(ComputerUseErrorPhase::PreDispatch),
            action_attempted: Some(false),
            input_sent: Some(ComputerUseInputState::NotSent),
            completion: Some(ComputerUseCompletionState::Known),
            automatic_input: Some(false),
            blind_retry: Some(false),
            fresh_observation_required: Some(true),
            ..Default::default()
        })
}

/// Attach caller-derived session status to a desktop preflight error without
/// overriding an existing `local_session_invalidated` flag.
pub(crate) fn with_session_status(
    mut error: ComputerUseError,
    session_active: bool,
) -> ComputerUseError {
    let details = error.details.get_or_insert_default();
    details.local_session_invalidated.get_or_insert(false);
    details.session_remains_active = Some(session_active);
    error
}

/// Upgrade an error raised after OS input (such as a bare Alt tap) may have
/// already been dispatched so callers never receive `NotSent`/`Known`.
#[cfg(windows)]
pub(crate) fn mark_error_after_input(mut error: ComputerUseError) -> ComputerUseError {
    let details = error.details.get_or_insert_default();
    details.phase = Some(ComputerUseErrorPhase::ActivationDispatch);
    details.focus_mutation_attempted = Some(true);
    details.action_attempted.get_or_insert(false);
    details.input_sent = Some(ComputerUseInputState::Sent);
    details.completion = Some(ComputerUseCompletionState::Unknown);
    details.effect_unknown = Some(true);
    details.automatic_input = Some(false);
    details.blind_retry = Some(false);
    details.fresh_observation_required = Some(true);
    error
}

/// Build the `UserInterrupted` error for an activation interrupted after native
/// completion, preserving post-input status whenever an Alt tap was sent.
#[cfg(windows)]
pub(crate) fn mark_post_input_interrupt(
    result: &Result<bool, dcc_cua_platform_windows::UiaError>,
) -> dcc_cua_platform_windows::UiaError {
    use dcc_cua_platform_windows::{
        InteractiveDesktopInputState, InteractiveDesktopRecoveryDetails, UiaError,
    };
    let sent = matches!(
        result,
        Ok(true)
            | Err(UiaError::PostInput(_))
            | Err(UiaError::InteractiveDesktopUnavailable {
                recovery: Some(InteractiveDesktopRecoveryDetails {
                    input_sent: Some(InteractiveDesktopInputState::Sent),
                    ..
                }),
                ..
            })
    );
    if sent {
        dcc_cua_platform_windows::mark_post_input_desktop_unavailable(UiaError::UserInterrupted)
    } else {
        UiaError::UserInterrupted
    }
}

/// Upgrade a desktop gate error that fired after a driver action returned `Ok`
/// (such as `move_cursor`): input was sent and completion is known.
pub(crate) fn mark_post_dispatch_known_error(mut error: ComputerUseError) -> ComputerUseError {
    let details = error.details.get_or_insert_default();
    details.phase = Some(ComputerUseErrorPhase::ActionDispatch);
    details.action_attempted = Some(true);
    details.input_sent = Some(ComputerUseInputState::Sent);
    details.completion = Some(ComputerUseCompletionState::Known);
    details.automatic_input = Some(false);
    details.blind_retry = Some(false);
    details.fresh_observation_required = Some(true);
    error
}

#[cfg(windows)]
pub(crate) fn to_windows_recovery_details(
    details: &ComputerUseErrorDetails,
) -> dcc_cua_platform_windows::InteractiveDesktopRecoveryDetails {
    use dcc_cua_platform_windows::{
        InteractiveDesktopCompletionState, InteractiveDesktopErrorPhase,
        InteractiveDesktopInputState, InteractiveDesktopRecoveryDetails,
    };
    InteractiveDesktopRecoveryDetails {
        phase: details.phase.map(|phase| match phase {
            ComputerUseErrorPhase::PreDispatch => InteractiveDesktopErrorPhase::PreDispatch,
            ComputerUseErrorPhase::ActionDispatch => InteractiveDesktopErrorPhase::ActionDispatch,
            ComputerUseErrorPhase::LocalMutationDispatch => {
                InteractiveDesktopErrorPhase::LocalMutationDispatch
            }
            ComputerUseErrorPhase::ActivationDispatch => {
                InteractiveDesktopErrorPhase::ActivationDispatch
            }
            ComputerUseErrorPhase::UpstreamSessionRefresh => {
                InteractiveDesktopErrorPhase::UpstreamSessionRefresh
            }
            ComputerUseErrorPhase::EvidenceDispatch => {
                InteractiveDesktopErrorPhase::EvidenceDispatch
            }
        }),
        action_attempted: details.action_attempted,
        focus_mutation_attempted: details.focus_mutation_attempted,
        input_sent: details.input_sent.map(|input| match input {
            ComputerUseInputState::NotSent => InteractiveDesktopInputState::NotSent,
            ComputerUseInputState::Sent => InteractiveDesktopInputState::Sent,
            ComputerUseInputState::Unknown => InteractiveDesktopInputState::Unknown,
        }),
        completion: details.completion.map(|completion| match completion {
            ComputerUseCompletionState::Known => InteractiveDesktopCompletionState::Known,
            ComputerUseCompletionState::Unknown => InteractiveDesktopCompletionState::Unknown,
        }),
        effect_unknown: details.effect_unknown,
        local_session_invalidated: details.local_session_invalidated,
        session_remains_active: details.session_remains_active,
        automatic_input: details.automatic_input,
        blind_retry: details.blind_retry,
        fresh_observation_required: details.fresh_observation_required,
    }
}

#[cfg(windows)]
pub(crate) fn from_windows_recovery_details(
    recovery: &dcc_cua_platform_windows::InteractiveDesktopRecoveryDetails,
) -> ComputerUseErrorDetails {
    use dcc_cua_platform_windows::{
        InteractiveDesktopCompletionState, InteractiveDesktopErrorPhase,
        InteractiveDesktopInputState,
    };
    ComputerUseErrorDetails {
        phase: recovery.phase.map(|phase| match phase {
            InteractiveDesktopErrorPhase::PreDispatch => ComputerUseErrorPhase::PreDispatch,
            InteractiveDesktopErrorPhase::ActionDispatch => ComputerUseErrorPhase::ActionDispatch,
            InteractiveDesktopErrorPhase::LocalMutationDispatch => {
                ComputerUseErrorPhase::LocalMutationDispatch
            }
            InteractiveDesktopErrorPhase::ActivationDispatch => {
                ComputerUseErrorPhase::ActivationDispatch
            }
            InteractiveDesktopErrorPhase::UpstreamSessionRefresh => {
                ComputerUseErrorPhase::UpstreamSessionRefresh
            }
            InteractiveDesktopErrorPhase::EvidenceDispatch => {
                ComputerUseErrorPhase::EvidenceDispatch
            }
        }),
        action_attempted: recovery.action_attempted,
        focus_mutation_attempted: recovery.focus_mutation_attempted,
        input_sent: recovery.input_sent.map(|input| match input {
            InteractiveDesktopInputState::NotSent => ComputerUseInputState::NotSent,
            InteractiveDesktopInputState::Sent => ComputerUseInputState::Sent,
            InteractiveDesktopInputState::Unknown => ComputerUseInputState::Unknown,
        }),
        completion: recovery.completion.map(|completion| match completion {
            InteractiveDesktopCompletionState::Known => ComputerUseCompletionState::Known,
            InteractiveDesktopCompletionState::Unknown => ComputerUseCompletionState::Unknown,
        }),
        effect_unknown: recovery.effect_unknown,
        local_session_invalidated: recovery.local_session_invalidated,
        session_remains_active: recovery.session_remains_active,
        automatic_input: recovery.automatic_input,
        blind_retry: recovery.blind_retry,
        fresh_observation_required: recovery.fresh_observation_required,
        ..Default::default()
    }
}

#[cfg(windows)]
pub(crate) fn windows_platform_input_gate(
    stage: &'static str,
) -> Result<(), dcc_cua_platform_windows::UiaError> {
    require_input_available().map_err(|error| {
        let recovery = error.details.as_deref().map(to_windows_recovery_details);
        dcc_cua_platform_windows::UiaError::InteractiveDesktopUnavailable {
            stage: stage.into(),
            reason: error.to_string(),
            recovery,
        }
    })
}

#[cfg(windows)]
pub(crate) fn windows_platform_window_activation_gate(
    stage: &'static str,
) -> Result<(), dcc_cua_platform_windows::UiaError> {
    require_window_activation_available().map_err(|error| {
        let recovery = error.details.as_deref().map(to_windows_recovery_details);
        dcc_cua_platform_windows::UiaError::InteractiveDesktopUnavailable {
            stage: stage.into(),
            reason: error.to_string(),
            recovery,
        }
    })
}

#[cfg(windows)]
fn windows_input_surface() -> Result<(), String> {
    use windows_sys::Win32::{Foundation::POINT, UI::WindowsAndMessaging::GetCursorPos};

    let mut point = POINT { x: 0, y: 0 };
    // SAFETY: `point` is valid for one synchronous Win32 output write.
    if unsafe { GetCursorPos(&raw mut point) } == 0 {
        let cursor_pos_error = std::io::Error::last_os_error();
        return windows_cursor_info_input_surface().map_err(|cursor_info_error| {
            format!(
                "GetCursorPos failed: {cursor_pos_error}; GetCursorInfo failed: {cursor_info_error}"
            )
        });
    }
    Ok(())
}

#[cfg(windows)]
pub(crate) fn windows_cursor_info_input_surface() -> Result<(), std::io::Error> {
    use windows_sys::Win32::UI::WindowsAndMessaging::{CURSORINFO, GetCursorInfo};

    let mut cursor_info = CURSORINFO {
        cbSize: std::mem::size_of::<CURSORINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: `cursor_info` has the ABI-required cbSize and is valid for one
    // synchronous Win32 output write. This read-only probe does not relax the
    // desktop checks or move the cursor.
    if unsafe { GetCursorInfo(&raw mut cursor_info) } == 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(())
}

#[cfg(any(windows, test))]
pub(crate) fn windows_execution_context(
    station: Result<Option<&str>, &str>,
    thread_desktop: Result<Option<&str>, &str>,
    receives_input: Result<bool, &str>,
    input_desktop: Result<Option<&str>, &str>,
) -> Value {
    fn name_probe(result: Result<Option<&str>, &str>) -> Value {
        match result {
            Ok(name) => json!({"name": name, "error": Value::Null}),
            Err(error) => json!({"name": Value::Null, "error": error}),
        }
    }

    let mut thread = name_probe(thread_desktop);
    thread["receives_input"] = receives_input.ok().map_or(Value::Null, Value::Bool);
    thread["receives_input_error"] = receives_input.err().map_or(Value::Null, Value::from);
    json!({
        "source": "current_process_and_thread",
        "window_station": name_probe(station),
        "thread_desktop": thread,
        "input_desktop": name_probe(input_desktop),
    })
}

#[cfg(any(windows, test))]
pub(crate) fn apply_execution_context(report: &mut Value, context: Value) {
    let thread = context["thread_desktop"]["name"].as_str();
    let input = context["input_desktop"]["name"].as_str();
    let mismatch = matches!((thread, input), (Some(thread), Some(input)) if !thread.eq_ignore_ascii_case(input));
    let owned = context["thread_desktop"]["receives_input"] == true;
    let station = context["window_station"]["name"].as_str();
    let known = owned
        && thread.is_some_and(|name| name.eq_ignore_ascii_case("Default"))
        && station.is_some_and(|name| name.eq_ignore_ascii_case("WinSta0"))
        && !mismatch;
    report["local_inventory_ready"] = Value::Bool(known && report["success"] == true);
    if !known {
        report["success"] = Value::Bool(false);
        report["code"] = Value::from(if mismatch {
            "interactive_desktop_context_mismatch"
        } else {
            "interactive_desktop_context_unverified"
        });
        report["message"] = Value::from(
            "Current executor desktop ownership is incompatible or unverified; window discovery is unknown, not application absence. Exact-window capture requires independent native proof; activation or relaunch cannot repair this execution boundary.",
        );
        report["observation_ready"] = Value::Bool(false);
        report["input_ready"] = Value::Bool(false);
        report["input_code"] = report["code"].clone();
        report["input_message"] = report["message"].clone();
        report["input_attempted"] = Value::Bool(false);
        report["retry_safe"] = Value::Bool(false);
    }
    report["execution_context"] = context;
}

#[cfg(windows)]
fn windows_session_state() -> Result<i32, String> {
    use std::{mem, ptr};
    use windows_sys::Win32::System::RemoteDesktop::{
        WTS_CURRENT_SERVER_HANDLE, WTS_CURRENT_SESSION, WTSConnectState, WTSFreeMemory,
        WTSQuerySessionInformationW,
    };

    let mut buffer = ptr::null_mut();
    let mut bytes = 0;
    // SAFETY: both output pointers are valid for writes for the duration of the call.
    let succeeded = unsafe {
        WTSQuerySessionInformationW(
            WTS_CURRENT_SERVER_HANDLE,
            WTS_CURRENT_SESSION,
            WTSConnectState,
            &mut buffer,
            &mut bytes,
        )
    } != 0;
    if !succeeded {
        return Err(std::io::Error::last_os_error().to_string());
    }
    let result = if buffer.is_null() || bytes < mem::size_of::<i32>() as u32 {
        Err("WTS returned an invalid connection-state buffer".into())
    } else {
        // SAFETY: the successful query returned at least one state-sized value.
        Ok(unsafe { ptr::read_unaligned(buffer.cast::<i32>()) })
    };
    if !buffer.is_null() {
        // SAFETY: WTS owns this successful query buffer and requires WTSFreeMemory.
        unsafe { WTSFreeMemory(buffer.cast()) };
    }
    result
}

#[cfg(windows)]
fn windows_process_session_id() -> Result<u32, String> {
    use windows_sys::Win32::System::RemoteDesktop::ProcessIdToSessionId;
    use windows_sys::Win32::System::Threading::GetCurrentProcessId;

    let process_id = unsafe { GetCurrentProcessId() };
    let mut session_id = 0_u32;
    if unsafe { ProcessIdToSessionId(process_id, &mut session_id) } == 0 {
        return Err(std::io::Error::last_os_error().to_string());
    }
    Ok(session_id)
}

#[cfg(any(windows, test))]
pub(crate) fn windows_diagnostic_with_thread_fallback(
    state: Result<i32, String>,
    input_desktop: Result<Option<&str>, &str>,
    thread_desktop: Result<Option<&str>, &str>,
    input_surface: Result<(), &str>,
    foreground: bool,
) -> Value {
    let fallback_name = match (&input_desktop, &thread_desktop) {
        (Err(_), Ok(Some(name))) if name.eq_ignore_ascii_case("Default") && foreground => {
            Some(*name)
        }
        _ => None,
    };
    if let Some(name) = fallback_name {
        let probe_error = input_desktop.expect_err("fallback requires an input desktop error");
        let mut report = windows_diagnostic_base(state, Ok(Some(name)), input_surface, foreground);
        report["code"] = Value::from("interactive_desktop_ready_thread_fallback");
        report["input_desktop_source"] = Value::from("current_thread_fallback");
        report["input_desktop_probe_error"] = Value::from(probe_error);
        return report;
    }
    windows_diagnostic_base(state, input_desktop, input_surface, foreground)
}

#[cfg(any(windows, test))]
pub(crate) fn windows_diagnostic_base(
    state: Result<i32, String>,
    input_desktop: Result<Option<&str>, &str>,
    input_surface: Result<(), &str>,
    foreground: bool,
) -> Value {
    let observation_ready = matches!(&state, Ok(state) if *state == WINDOWS_SESSION_ACTIVE)
        && match &input_desktop {
            Ok(Some(name)) => name.eq_ignore_ascii_case("Default"),
            Err(_) => true,
            Ok(None) => false,
        };
    let mut report = match (state, input_desktop) {
        (Err(message), input_desktop) => json!({
            "success": false,
            "code": "interactive_session_unknown",
            "message": format!("Windows interactive session state could not be read: {message}"),
            "input_desktop": input_desktop.ok().flatten(),
            "foreground_present": foreground,
        }),
        (Ok(state), input_desktop) if state != WINDOWS_SESSION_ACTIVE => json!({
            "success": false,
            "code": "interactive_session_not_active",
            "message": "Windows session is not actively connected; reconnect it before mouse or keyboard input",
            "session_state": if state == WINDOWS_SESSION_DISCONNECTED { "disconnected" } else { "not_active" },
            "session_state_code": state,
            "input_desktop": input_desktop.ok().flatten(),
            "foreground_present": foreground,
        }),
        (Ok(_), Err(message)) => json!({
            "success": false,
            "code": "interactive_desktop_unknown",
            "message": format!("Windows input desktop could not be read: {message}"),
            "session_state": "active",
            "session_state_code": WINDOWS_SESSION_ACTIVE,
            "input_desktop": Value::Null,
            "input_desktop_error": message,
            "foreground_present": foreground,
        }),
        (Ok(_), Ok(None)) => json!({
            "success": false,
            "code": "interactive_desktop_unknown",
            "message": "Windows input desktop identity is unavailable",
            "session_state": "active",
            "session_state_code": WINDOWS_SESSION_ACTIVE,
            "input_desktop": Value::Null,
            "foreground_present": foreground,
        }),
        (Ok(_), Ok(Some(name))) if !name.eq_ignore_ascii_case("Default") => json!({
            "success": false,
            "code": "interactive_desktop_unavailable",
            "message": "Windows input desktop is not the interactive Default desktop; return to Default before mouse or keyboard input",
            "session_state": "active",
            "session_state_code": WINDOWS_SESSION_ACTIVE,
            "input_desktop": name,
            "foreground_present": foreground,
        }),
        (Ok(_), Ok(Some(name))) => json!({
            "success": true,
            "code": "interactive_desktop_ready",
            "message": if foreground {
                "Windows session is actively connected and has a foreground window"
            } else {
                "Windows session is actively connected on the interactive Default desktop but has no foreground window; exact activation is required before window input"
            },
            "session_state": "active",
            "session_state_code": WINDOWS_SESSION_ACTIVE,
            "input_desktop": name,
            "foreground_present": foreground,
        }),
    };

    let input_ready = report["success"] == true && input_surface.is_ok();
    report["observation_ready"] = Value::Bool(observation_ready);
    report["input_ready"] = Value::Bool(input_ready);
    report["input_surface_ready"] = Value::Bool(input_surface.is_ok());
    report["input_surface_error"] = input_surface.err().map_or(Value::Null, Value::from);
    if report["success"] == true && !input_ready {
        let message = format!(
            "Windows input surface is unavailable: {}",
            input_surface.expect_err("unready input has a probe error")
        );
        report["input_code"] = Value::from("interactive_input_surface_unavailable");
        report["input_message"] = Value::from(message);
        report["input_attempted"] = Value::Bool(false);
        report["retry_safe"] = Value::Bool(true);
    }
    report
}

#[cfg(test)]
mod tests;
