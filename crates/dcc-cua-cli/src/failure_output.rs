//! Fixed, allowlisted one-shot terminal failure envelopes.

use dcc_cua_client::HostClientError;
use dcc_cua_core::{
    BoundsConfidence, ComputerUseError, ComputerUseErrorCode, ComputerUseErrorDetails,
    ComputerUseLaunchFailureCategory, ComputerUseTerminationDiagnostic,
    ComputerUseTerminationFailureCategory, ObservationPoint, ObservationRect,
    observation_point_in_image,
};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::cli_args::CliUsageError;
use crate::host_lifecycle::HostEnsureError;

pub(super) const PUBLIC_FAILURE_MESSAGE: &str = "dcc-cua could not complete the command";
const HOST_NOT_RUNNING_MESSAGE: &str = "No resident Host is listening at the selected endpoint. Run dcc-cua host-ensure first; if --endpoint was supplied, use the same --endpoint for host-ensure.";
const NO_ACCESSIBILITY_PROVIDER_MESSAGE: &str =
    "The exact window has no usable accessibility provider.";
const NATIVE_TOOL_ROUTE_MESSAGE: &str =
    "This tool cannot be called through one-shot call --tool on the selected route.";
const LAUNCH_NON_INTERACTIVE_MESSAGE: &str = "Application launch requires an interactive desktop. Run on an interactive desktop or use the supported owned-browser route for browser automation.";
pub(super) const OVERLAY_EXCLUSION_MESSAGE: &str =
    "Another DCC-CUA cursor overlay did not acknowledge capture exclusion.";
pub(super) const CAPTURE_PROOF_MESSAGE: &str =
    "Exact-window capture was refused; see the content-free native proof details.";
pub(super) const UNSUPPORTED_ACTION_MESSAGE: &str = "The target element does not support the requested semantic action. The observation used for this attempt is no longer valid; take a fresh snapshot and recheck the reported coordinates before any pixel action.";

fn finite_observation_rect(rect: ObservationRect) -> Option<ObservationRect> {
    (rect.x.is_finite()
        && rect.y.is_finite()
        && rect.width.is_finite()
        && rect.height.is_finite()
        && rect.width > 0.0
        && rect.height > 0.0)
        .then_some(rect)
}

fn finite_observation_point(point: ObservationPoint) -> Option<ObservationPoint> {
    (point.x.is_finite() && point.y.is_finite()).then_some(point)
}

fn unsupported_action_fallback_details(
    details: &ComputerUseErrorDetails,
) -> serde_json::Map<String, Value> {
    let mut map = serde_json::Map::new();
    if let Some(rect) = details.bounds_observation.and_then(finite_observation_rect) {
        map.insert("bounds_observation".into(), json!(rect));
    }
    if let Some(center) = details
        .center_observation
        .and_then(finite_observation_point)
    {
        map.insert("center_observation".into(), json!(center));
    }
    if let Some(width) = details.observation_width.filter(|width| *width > 0) {
        map.insert("observation_width".into(), json!(width));
    }
    if let Some(height) = details.observation_height.filter(|height| *height > 0) {
        map.insert("observation_height".into(), json!(height));
    }
    if let Some(confidence) = details.bounds_confidence {
        map.insert("bounds_confidence".into(), json!(confidence));
    }
    if let Some(mismatch) = details.bounds_coordinate_mismatch {
        map.insert("bounds_coordinate_mismatch".into(), json!(mismatch));
    }
    if let Some(scale) = details
        .bounds_estimated_scale
        .filter(|scale| scale.is_finite() && *scale > 0.0)
    {
        map.insert("bounds_estimated_scale".into(), json!(scale));
    }
    let center_usable = details
        .center_observation
        .zip(details.observation_width.zip(details.observation_height))
        .is_some_and(|(center, (width, height))| observation_point_in_image(center, width, height));
    if details.bounds_confidence == Some(BoundsConfidence::High)
        && center_usable
        && details.suggested_fallback.as_deref() == Some("pixel_click")
    {
        map.insert("suggested_fallback".into(), json!("pixel_click"));
    }
    if details.fresh_observation_required == Some(true) {
        map.insert("fresh_observation_required".into(), json!(true));
    }
    map
}

fn unsupported_action_failure(details: Option<&ComputerUseErrorDetails>) -> Value {
    let mut error_obj = json!({
        "code": "unsupported_action",
        "message": UNSUPPORTED_ACTION_MESSAGE,
    });
    if let Some(details) = details {
        let projected = unsupported_action_fallback_details(details);
        if !projected.is_empty() {
            error_obj["details"] = Value::Object(projected);
        }
    }
    json!({
        "success": false,
        "error": error_obj,
    })
}

fn remote_unsupported_action_failure(response: &Value) -> Value {
    let details = response
        .get("details")
        .and_then(|value| serde_json::from_value::<ComputerUseErrorDetails>(value.clone()).ok());
    unsupported_action_failure(details.as_ref())
}

fn launch_failure(
    source: ComputerUseErrorCode,
    category: ComputerUseLaunchFailureCategory,
) -> Value {
    let (code, message, recovery_hint) = match category {
        ComputerUseLaunchFailureCategory::RequestInvalid => (
            "launch_request_invalid",
            "The application launch request is invalid.",
            "Provide exactly one supported application selector or URL and retry.",
        ),
        ComputerUseLaunchFailureCategory::ApplicationResolutionFailed => (
            "launch_application_not_found",
            "The selected application could not be resolved.",
            "Run dcc-cua apps, then retry with an available application name or identifier.",
        ),
        ComputerUseLaunchFailureCategory::ProcessStartFailed => (
            "launch_process_start_failed",
            "The application process could not be started.",
            "Check the launch entry and permissions, then retry.",
        ),
        ComputerUseLaunchFailureCategory::NonInteractiveDesktop => (
            "launch_non_interactive_desktop",
            LAUNCH_NON_INTERACTIVE_MESSAGE,
            "Use an interactive desktop, or use the supported owned-browser route for browser automation.",
        ),
    };
    json!({
        "success": false,
        "error": {
            "code": code,
            "message": message,
            "details": {
                "recovery_hint": recovery_hint,
                "launch_error": source,
            }
        }
    })
}

fn termination_failure(diagnostic: ComputerUseTerminationDiagnostic) -> Value {
    let (code, category, message, recheck_required, recovery_hint) = match diagnostic.category {
        ComputerUseTerminationFailureCategory::OwnershipDenied => (
            "foreign_process_termination_denied",
            "ownership_denied",
            "The target process is not owned by this runtime session, so termination was refused.",
            vec!["session_ownership", "exact_pid_and_window_id"],
            "Verify whether this task launched the target process. Do not widen the termination scope; close it cooperatively, use the original launching session label, or re-verify the exact PID and HWND before an explicitly acknowledged external termination.",
        ),
        ComputerUseTerminationFailureCategory::SelectorAmbiguous => (
            "ambiguous_window_selector",
            "selector_ambiguous",
            "Multiple live windows matched the selector, so termination was refused.",
            vec!["exact_pid_and_window_id", "live_window_inventory"],
            "Refresh the window list and supply both the exact --pid and --window-id for the single target window; do not widen the termination scope.",
        ),
        ComputerUseTerminationFailureCategory::TargetDisappeared => (
            "missing_window",
            "target_disappeared",
            "No live window matched the exact target selector, so termination was not performed.",
            vec!["live_window_inventory", "exact_pid_and_window_id"],
            "Refresh the window list to verify whether the target already exited or its PID/HWND changed; do not widen the termination scope.",
        ),
        ComputerUseTerminationFailureCategory::TerminationFailed => (
            "input_failed",
            "termination_failed",
            "The termination call failed after target checks.",
            vec!["exact_pid_and_window_id", "process_state"],
            "Re-verify the exact PID, HWND, and live process state before retrying; do not widen the termination scope.",
        ),
    };
    let mut details = serde_json::Map::new();
    details.insert("category".into(), json!(category));
    details.insert("recheck_required".into(), json!(recheck_required));
    details.insert("widen_scope_recommended".into(), json!(false));
    details.insert("recovery_hint".into(), json!(recovery_hint));
    if let Some(count) = diagnostic.matched_window_count {
        details.insert("matched_window_count".into(), json!(count));
    }
    json!({
        "success": false,
        "error": {
            "code": code,
            "message": message,
            "details": Value::Object(details),
        }
    })
}

fn remote_launch_failure(code: &str, response: &Value) -> Option<Value> {
    let category = response.pointer("/details/launch/category")?;
    let category = ComputerUseLaunchFailureCategory::deserialize(category).ok()?;
    let source = match code {
        "invalid_request" => ComputerUseErrorCode::InvalidAction,
        _ => serde_json::from_value(json!(code)).ok()?,
    };
    Some(launch_failure(source, category))
}

fn overlay_exclusion_failure() -> Value {
    json!({
        "success": false,
        "error": {
            "code": "overlay_exclusion_unavailable",
            "message": OVERLAY_EXCLUSION_MESSAGE,
            "details": {
                "retryable": true,
                "scope_preserved": "exact_window",
                "whole_desktop_fallback": false,
            }
        }
    })
}

fn completion_unknown_failure(error: &ComputerUseError) -> Value {
    let mut value = crate::lifetime_diagnostics::one_shot_failure("completion_unknown")
        .expect("completion unknown has fixed guidance");
    if let Some(details) = error.details.as_deref() {
        // Project only existing closed facts. Do not serialize all details or
        // infer missing input/effect state from a timeout or the error code.
        let facts = [
            ("phase", json!(details.phase)),
            ("action_attempted", json!(details.action_attempted)),
            (
                "focus_mutation_attempted",
                json!(details.focus_mutation_attempted),
            ),
            ("input_sent", json!(details.input_sent)),
            ("completion", json!(details.completion)),
            ("effect_unknown", json!(details.effect_unknown)),
        ]
        .into_iter()
        .filter(|(_, value)| !value.is_null())
        .map(|(key, value)| (key.to_owned(), value))
        .collect::<serde_json::Map<String, Value>>();
        if !facts.is_empty() {
            value["error"]["details"] = Value::Object(facts);
        }
    }
    value
}

pub(super) fn fatal_error_line(error: &(dyn std::error::Error + 'static)) -> String {
    serde_json::to_string(&fatal_error_value(error)).unwrap_or_else(|_| {
        r#"{"success":false,"error":{"code":"command_failed","message":"dcc-cua could not complete the command"}}"#.into()
    })
}

pub(super) fn internal_failure_line() -> String {
    r#"{"success":false,"error":{"code":"internal_failure","message":"dcc-cua could not complete the command"}}"#.into()
}

pub(super) fn fatal_error_value(error: &(dyn std::error::Error + 'static)) -> Value {
    if let Some(error) = error.downcast_ref::<crate::update::UpdateFailure>() {
        return error.public_value();
    }
    if let Some(error) = error.downcast_ref::<HostEnsureError>() {
        return json!({
            "success": false,
            "error": {
                "code": error.code(),
                "message": PUBLIC_FAILURE_MESSAGE,
                "details": error.details(),
            }
        });
    }
    if let Some(error) = error.downcast_ref::<CliUsageError>() {
        let details = match error {
            CliUsageError::PixelsOnlyRequiresExactWindow => json!({
                "command": "snapshot",
                "mode": "pixels_only",
                "required_selectors": ["--pid", "--window-id"],
            }),
            CliUsageError::PixelsOnlyConflictsWithEscalation => json!({
                "command": "snapshot",
                "mode": "pixels_only",
                "incompatible_options": ["--escalate"],
                "valid_form": "snapshot --pid PID --window-id HWND --pixels-only [--activate] --output FILE",
            }),
        };
        return json!({
            "success": false,
            "error": {
                "code": error.code(),
                "message": error.message(),
                "details": details,
            }
        });
    }
    if let Some(error) = error.downcast_ref::<ComputerUseError>() {
        if let Some(inventory) = error
            .details
            .as_ref()
            .and_then(|details| details.window_inventory.as_ref())
        {
            return json!({"success":false,"error":{
                "code":"window_discovery_unknown",
                "message":"Window discovery is incomplete or incompatible with the executor desktop; an empty result does not prove application absence.",
                "details":{"window_inventory":inventory,"automatic_relaunch":false,"retry_safe":false}
            }});
        }
        if error.code == ComputerUseErrorCode::CompletionUnknown {
            return completion_unknown_failure(error);
        }
        if error.code == ComputerUseErrorCode::OverlayExclusionUnavailable {
            return overlay_exclusion_failure();
        }
        if error.code == ComputerUseErrorCode::NoAccessibilityProvider {
            return json!({
                "success": false,
                "error": {
                    "code": error.code,
                    "message": NO_ACCESSIBILITY_PROVIDER_MESSAGE,
                    "details": {
                        "retryable": false,
                        "permanent_for_window_class": true,
                        "fallback_command": "snapshot --pixels-only",
                        "fallback_requires": "ocr_or_another_perception_layer",
                    }
                }
            });
        }
        if error.code == ComputerUseErrorCode::BlankCapture {
            let mut details = serde_json::Map::new();
            if let Some(frame_quality) = error
                .details
                .as_ref()
                .and_then(|details| details.frame_quality.as_ref())
            {
                details.insert("frame_quality".into(), json!(frame_quality));
            }
            if let Some(capture) = error
                .details
                .as_ref()
                .and_then(|details| details.capture.as_ref())
            {
                details.insert("capture".into(), json!(capture));
                details.insert("whole_desktop_fallback".into(), json!(false));
            }
            let mut err = json!({
                "code": error.code,
                "message": "Captured frame was uniform/blank and refused to publish.",
            });
            if !details.is_empty() {
                err["details"] = serde_json::Value::Object(details);
            }
            return json!({
                "success": false,
                "error": err,
            });
        }
        if let Some(capture) = error
            .details
            .as_ref()
            .and_then(|details| details.capture.as_ref())
        {
            // Only this closed, typed metadata contract may cross the one-shot
            // boundary. Raw messages and arbitrary details can contain UI text.
            return json!({
                "success": false,
                "error": {
                    "code": error.code,
                    "message": CAPTURE_PROOF_MESSAGE,
                    "details": {"capture": capture, "whole_desktop_fallback": false},
                }
            });
        }
        if error.code == ComputerUseErrorCode::StaleObservation {
            return crate::lifetime_diagnostics::one_shot_failure("stale_observation")
                .expect("stale observation has fixed guidance");
        }
        if error.code == ComputerUseErrorCode::FreshObservationRequired {
            return crate::lifetime_diagnostics::one_shot_failure("fresh_observation_required")
                .expect("fresh observation required has fixed guidance");
        }
        if let Some(termination) = error
            .details
            .as_ref()
            .and_then(|details| details.termination)
        {
            return termination_failure(termination);
        }
        if error.code == ComputerUseErrorCode::ForeignProcessTerminationDenied {
            return termination_failure(ComputerUseTerminationDiagnostic {
                category: ComputerUseTerminationFailureCategory::OwnershipDenied,
                matched_window_count: None,
            });
        }
        if error.code == ComputerUseErrorCode::AmbiguousWindowSelector {
            return termination_failure(ComputerUseTerminationDiagnostic {
                category: ComputerUseTerminationFailureCategory::SelectorAmbiguous,
                matched_window_count: None,
            });
        }
        if error.code != ComputerUseErrorCode::UserInterrupted
            && let Some(category) = error
                .details
                .as_ref()
                .and_then(|details| details.launch.as_ref())
                .map(|diagnostic| diagnostic.category)
        {
            return launch_failure(error.code, category);
        }
        if error.code == ComputerUseErrorCode::UnsupportedAction {
            return unsupported_action_failure(error.details.as_deref());
        }
        if let Some(route) = error
            .details
            .as_ref()
            .and_then(|details| details.native_tool_route.as_ref())
        {
            return json!({
                "success": false,
                "error": {
                    "code": "native_tool_route_rejected",
                    "message": NATIVE_TOOL_ROUTE_MESSAGE,
                    "details": {"route": route},
                }
            });
        }
        return json!({
            "success": false,
            "error": {
                "code": error.code,
                "message": PUBLIC_FAILURE_MESSAGE,
            }
        });
    }
    if let Some(error) = error.downcast_ref::<HostClientError>() {
        if let HostClientError::Remote { code, .. } = error
            && code == "app_launch_not_granted"
        {
            return json!({
                "success": false,
                "error": {
                    "code": "launch_host_route_failed",
                    "message": "The selected Host rejected the application launch route.",
                    "details": {
                        "recovery_hint": "Use an authorized Host session with application launch enabled, or use the supported owned-browser route for browser automation."
                    }
                }
            });
        }
        if let HostClientError::Remote { code, response, .. } = error {
            let guidance = crate::lifetime_diagnostics::one_shot_failure(code);
            // Host maps InvalidAction to invalid_request, also used for protocol errors.
            if code != "user_interrupted"
                && (code == "invalid_request" || guidance.is_none())
                && let Some(failure) = remote_launch_failure(code, response)
            {
                return failure;
            }
            if let Some(value) = guidance {
                return value;
            }
        }
        if matches!(
            error,
            HostClientError::Remote { code, .. } if code == "overlay_exclusion_unavailable"
        ) {
            return overlay_exclusion_failure();
        }
        if let HostClientError::Remote { code, response, .. } = error
            && code == "unsupported_action"
        {
            return remote_unsupported_action_failure(response);
        }
        if matches!(
            error,
            HostClientError::Connect(error)
                if matches!(
                    error.kind(),
                    std::io::ErrorKind::NotFound | std::io::ErrorKind::ConnectionRefused
                )
        ) {
            return json!({
                "success": false,
                "error": {
                    "code": "host_not_running",
                    "message": HOST_NOT_RUNNING_MESSAGE,
                    "hint": "dcc-cua host-ensure",
                }
            });
        }
        let code = match error {
            HostClientError::Connect(_) | HostClientError::Io(_) => "host_transport_failed",
            HostClientError::Protocol(_) => "host_protocol_failed",
            HostClientError::Timeout { .. } => "host_timeout",
            HostClientError::Remote { .. } => "host_remote_failed",
        };
        return json!({
            "success": false,
            "error": {"code": code, "message": PUBLIC_FAILURE_MESSAGE},
        });
    }
    json!({
        "success": false,
        "error": {"code": "command_failed", "message": PUBLIC_FAILURE_MESSAGE},
    })
}
