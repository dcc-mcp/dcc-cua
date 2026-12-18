//! Pure task contract checks shared by attachment and owned workflow admission.
use super::*;

/// Only public categories may cross the workbench boundary. In particular
/// do not copy a Host message, unknown code, nested error or window metadata.
pub(super) fn automatic_failure_reason(code: &str) -> &'static str {
    match code {
        "invalid_target" | "target_unavailable" | "missing_window" | "target_minimized" => "target",
        "target_modal_changed" => "modal",
        "foreground_activation_refused" => "focus_lost",
        "stale_observation" => "stale",
        "user_interrupted" => "interrupted",
        "interactive_desktop_unavailable" => "desktop_unavailable",
        "overlay_exclusion_unavailable" => "overlay_exclusion",
        "session_refresh_required" | "invalid_session" | "unknown_session" => "session",
        "no_accessibility_provider" => "uia_unavailable",
        "invalid_action" | "unsupported_action" | "invalid_request" => "method",
        "timeout" | "timed_out" => "timeout",
        "task_authorization_required"
        | "task_authorization_denied"
        | "task_authorization_expired"
        | "task_authorization_revoked"
        | "permission_denied"
        | "forbidden" => "authorization",
        "completion_unknown" => "completion_unknown",
        "backend_unavailable" => "backend_unavailable",
        _ => "host",
    }
}

// Classify the typed error before its message, target or cleanup receipt can
// be formatted. These constants pass through the shared startup error path.
pub(super) fn navigation_open_failure(error: &HostClientError) -> &'static str {
    match error {
        HostClientError::Timeout { .. } => "navigation: timeout",
        HostClientError::Remote { code, .. } => match code.as_str() {
            "task_authorization_required"
            | "task_authorization_denied"
            | "task_authorization_expired"
            | "task_authorization_revoked"
            | "forbidden"
            | "permission_denied" => "navigation: authorization",
            "missing_window"
            | "target_unavailable"
            | "target_minimized"
            | "invalid_target"
            | "interactive_desktop_unavailable" => "navigation: target",
            "user_interrupted" => "navigation: interrupted",
            "timeout" | "timed_out" => "navigation: timeout",
            _ => "navigation: host",
        },
        _ => "navigation: host",
    }
}

/// Only fixed stage names may leave the process. Never interpolate rejected
/// arguments or forward a provider or broker diagnostic to the caller.
pub(super) fn navigation_refusal_stage(message: &str) -> &'static str {
    let reason = message
        .split_once("; startup cleanup")
        .map_or(message, |(first, _)| first);
    match reason {
        "navigation: authorization" => "authorization",
        "navigation: interrupted" => "interrupted",
        "navigation: target"
        | "target_exited"
        | "target_unavailable"
        | "task authorization registration is invalid: guide window identity unavailable"
        | "task authorization registration is invalid: guide requires a verified process and window lifetime" => {
            "target_unavailable"
        }
        "task authorization registration is invalid: navigation profile does not cover the target executable" => {
            "profile_mismatch"
        }
        "navigation: timeout" | "queue_timeout" => "timeout",
        s if s.starts_with("DCC-CUA task startup timed out during ") => "timeout",
        "local Host lacks scoped_navigation_hints_v1"
        | "local Host lacks scoped_navigation_v1"
        | "local Host lacks scoped_navigation_bot_v1"
        | "local Host lacks workbench_region_v1"
        | "local Host lacks workbench_auto_v1" => "capability",
        "task authorization registration is invalid: automatic navigation requires a live presenter" => {
            "presenter_unavailable"
        }
        "workbench region requires interactive task-jsonl"
        | "guide_target requires explicit --via local and a directly bound task"
        | "guide_target requires the local task Host" => "local_route",
        "navigation requires a fixed profile, exact semantic window and only its dedicated action and methods" => {
            "scope"
        }
        "navigation: host" => "host_startup",
        _ => "unavailable",
    }
}

pub(super) fn validate_task_start(
    input: &PrepareTaskInput,
    host_derived_target: bool,
) -> Result<Vec<String>, String> {
    if input.application_label.is_empty()
        || input.application_label != input.application_label.trim()
        || input.application_label.chars().count() > dcc_cua_host::MAX_APPLICATION_LABEL_CHARS
        || input.application_label.chars().any(char::is_control)
    {
        return Err(
            "application_label must be bounded printable text without surrounding whitespace"
                .into(),
        );
    }
    let actions = input
        .allowed_actions
        .iter()
        .collect::<std::collections::BTreeSet<_>>();
    if actions.len() != input.allowed_actions.len() || actions.len() > 32 {
        return Err("allowed actions must be unique and bounded".into());
    }
    if !(1..=MAX_TTL_MINUTES).contains(&input.ttl_minutes) {
        return Err(format!(
            "ttl_minutes must be between 1 and {MAX_TTL_MINUTES}"
        ));
    }
    validate_allowed_methods(input.surface, &input.allowed_methods)?;
    let navigation = input.navigation_profile.is_some();
    let requests_navigation = navigation
        || input.allowed_methods.iter().any(|m| {
            m.starts_with("navigation_")
                || m.starts_with("workbench_region_")
                || m.starts_with("workbench_auto_")
        })
        || input
            .allowed_actions
            .iter()
            .any(TrustedTaskActionScope::is_navigation);
    if requests_navigation
        && (!input.navigation_profile.is_some_and(|profile| {
            dcc_cua_host::valid_profile_scope(
                profile,
                &input.allowed_methods,
                &input.allowed_actions,
            )
        }) || input.guide_targets.is_some()
            || host_derived_target
            || input.surface != TaskSurface::Window
            || input.observation_mode != TaskObservationMode::Semantic
            || input.target_process_id.unwrap_or_default() == 0
            || input.target_window_handle.unwrap_or_default() == 0
            || input.owned_browser_launch.is_some()
            || !input.allowed_browser_origins.is_empty()
            || input.allow_recording
            || input.recording_audio.is_some()
            || input.allow_capture_preparation
            || input.allow_native_capture_popup_keyboard)
    {
        return Err("navigation requires a fixed profile, exact semantic window and only its dedicated action and methods".into());
    }
    let guide = input.allowed_methods.iter().any(|m| m == "guide_target");
    if guide != input.guide_targets.is_some()
        || (guide
            && (host_derived_target
                || input.surface != TaskSurface::Window
                || input.observation_mode != TaskObservationMode::Semantic
                || input.target_process_id.unwrap_or_default() == 0
                || input.target_window_handle.unwrap_or_default() == 0
                || input.owned_browser_launch.is_some()
                || !input.allowed_browser_origins.is_empty()
                || input.allowed_methods.len() != 1
                || !input.allowed_actions.is_empty()
                || input.allow_recording
                || input.recording_audio.is_some()
                || input.allow_capture_preparation
                || input.allow_native_capture_popup_keyboard))
    {
        return Err(
            "guide_target requires an isolated exact semantic window task with fixed selectors"
                .into(),
        );
    }
    if let Some(targets) = &input.guide_targets {
        dcc_cua_protocol::guide::validate_targets(targets)?;
    }
    validate_native_lifecycle_methods(&input.allowed_methods)?;
    capture_popup::validate_start(input)?;
    let preparation_requested = input
        .allowed_methods
        .iter()
        .any(|method| method.starts_with("capture_preparation_"));
    let preparation_action = input
        .allowed_actions
        .iter()
        .any(TrustedTaskActionScope::is_capture_preparation);
    if input.allow_capture_preparation != preparation_requested
        || input.allow_capture_preparation != preparation_action
        || (input.allow_capture_preparation
            && (input.surface != TaskSurface::Window
                || input.observation_mode != TaskObservationMode::PixelsOnly
                || ![
                    "get_window_state",
                    "capture_preparation_begin",
                    "capture_preparation_state",
                    "capture_preparation_stop",
                ]
                .iter()
                .all(|required| {
                    input
                        .allowed_methods
                        .iter()
                        .any(|method| method == required)
                })))
    {
        return Err("capture preparation requires explicit allow_capture_preparation=true, pixels_only exact window, get_window_state, complete begin/state/stop and its closed action scope".into());
    }
    let requested_recording = input
        .allowed_methods
        .iter()
        .any(|method| method.starts_with("recording_"));
    if input.allow_recording != requested_recording
        || (input.allow_recording
            && (input.observation_mode != TaskObservationMode::PixelsOnly
                || input.surface != TaskSurface::Window
                || !["recording_start", "recording_state", "recording_stop"]
                    .iter()
                    .all(|required| {
                        input
                            .allowed_methods
                            .iter()
                            .any(|method| method == required)
                    })))
    {
        return Err(
            "recording methods require explicit allow_recording=true on a pixels_only window task"
                .into(),
        );
    }
    let audio_action = input
        .allowed_actions
        .iter()
        .any(TrustedTaskActionScope::is_recording_audio);
    if input.recording_audio.is_some() != audio_action
        || (audio_action
            && (!input.allow_recording
                || input.observation_mode != TaskObservationMode::PixelsOnly
                || input.surface != TaskSurface::Window))
    {
        return Err("audio requires an independent playback_audio action on a pixels_only recording window task".into());
    }
    if let Some(audio) = &input.recording_audio {
        audio.validate()?;
    }
    if input.observation_mode == TaskObservationMode::PixelsOnly {
        if input.surface != TaskSurface::Window
            || (!host_derived_target && !matches!(input.target_process_id, Some(pid) if pid != 0))
            || (!host_derived_target
                && !matches!(input.target_window_handle, Some(hwnd) if hwnd != 0))
            || input.owned_browser_launch.is_some()
            || !input.allowed_browser_origins.is_empty()
        {
            return Err("pixels_only requires the window surface with an exact PID/HWND".into());
        }
        if input
            .allowed_methods
            .iter()
            .any(|method| !input.observation_mode.permits_method(method))
            || input.allowed_actions.iter().any(|action| {
                !action.is_window_minimize()
                    && !action.is_window_frame()
                    && !action.is_native_menu_dismiss()
                    && !action.is_capture_preparation()
                    && !action.is_recording_audio()
                    && !action.is_pixels_input()
            })
        {
            return Err(
                "pixels_only permits only closed native window_state or covered raw_input scopes, without semantic/browser methods or secrets"
                    .into(),
            );
        }
        if input
            .allowed_methods
            .iter()
            .any(|method| method == "execute_action")
            && !input
                .allowed_actions
                .iter()
                .any(TrustedTaskActionScope::is_pixels_input)
        {
            return Err(
                "pixels_only execute_action requires an actual supported raw_input action scope"
                    .into(),
            );
        }
    }
    if input
        .allowed_actions
        .iter()
        .any(TrustedTaskActionScope::is_native_menu_dismiss)
        && (input.observation_mode != TaskObservationMode::PixelsOnly
            || input.surface != TaskSurface::Window
            || !["get_window_state", "change_window_state"]
                .iter()
                .all(|required| {
                    input
                        .allowed_methods
                        .iter()
                        .any(|method| method == required)
                }))
    {
        return Err("dismiss_menu requires explicit pixels_only exact window, get_window_state, change_window_state and its independent window_state action scope".into());
    }
    if input
        .allowed_methods
        .iter()
        .any(|method| method == "set_window_frame")
        && (input.observation_mode != TaskObservationMode::PixelsOnly
            || !input
                .allowed_actions
                .iter()
                .any(TrustedTaskActionScope::is_window_frame)
            || !input
                .allowed_methods
                .iter()
                .any(|method| method == "get_window_state"))
    {
        return Err("set_window_frame requires explicit pixels_only, get_window_state, and its closed window_state action scope".into());
    }
    if input
        .allowed_methods
        .iter()
        .any(|method| method == "minimize_window")
        && !input
            .allowed_actions
            .iter()
            .any(TrustedTaskActionScope::is_window_minimize)
    {
        return Err(
            "minimize_window requires the closed window_state/minimize_window action scope".into(),
        );
    }
    let allowed_browser_origins = input
        .allowed_browser_origins
        .iter()
        .cloned()
        .chain(
            input
                .allowed_actions
                .iter()
                .filter_map(|action| action.browser_origin.clone()),
        )
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .collect::<Vec<_>>();
    Ok(allowed_browser_origins)
}

impl TaskAuthorizationServer {
    pub(super) fn ensure_task_capacity(&mut self) -> Result<(), String> {
        let now = unix_time_millis();
        self.proposals.retain(|_, proposal| {
            proposal.session.is_some()
                || proposal
                    .host_task
                    .as_ref()
                    .is_some_and(OwnedHostTask::is_pending)
                || proposal.registration.expires_at_unix_ms > now
        });
        if self.proposals.len() >= MAX_PENDING_TASKS {
            return Err("too many live tasks".into());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
