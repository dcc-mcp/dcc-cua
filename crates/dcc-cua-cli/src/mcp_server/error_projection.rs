use serde::Deserialize;
use serde_json::Value;

use super::HostClientError;

#[derive(Debug, Clone, serde::Serialize, Deserialize)]
pub(super) struct TaskRemoteErrorProjection {
    ok: bool,
    error: String,
    code: String,
    error_code: String,
    message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    reason: Option<TaskRemoteErrorReason>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    details: Option<TaskRemoteErrorDetails>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    diagnostic: Option<TaskRemoteErrorDiagnostics>,
}

#[derive(Debug, Clone, serde::Serialize, Deserialize)]
#[serde(untagged)]
enum TaskRemoteErrorReason {
    Capture(dcc_cua_core::ComputerUseCaptureReason),
    CapturePreparation(dcc_cua_protocol::capture_preparation::PreparationFailure),
}

#[derive(Debug, Clone, Default, serde::Serialize, Deserialize)]
struct TaskRemoteErrorDiagnostics {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    capture: Option<dcc_cua_core::ComputerUseCaptureDiagnostic>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    foreground_activation: Option<dcc_cua_core::ComputerUseForegroundActivationDiagnostic>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    activation_probe: Option<dcc_cua_protocol::activation_probe::ActivationProbeDiagnostic>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    capture_preparation: Option<dcc_cua_protocol::capture_preparation::PreparationError>,
}

#[derive(Debug, Clone, serde::Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum TaskRemoteSuggestedDeliveryMode {
    Foreground,
    Background,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum TaskRemoteSuggestedFallback {
    PixelClick,
}

#[derive(Debug, Clone, Default, serde::Serialize, Deserialize)]
struct TaskRemoteErrorDetails {
    #[serde(flatten)]
    diagnostic: TaskRemoteErrorDiagnostics,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    native_input_fence:
        Option<dcc_cua_protocol::native_input_diagnostic::NativeInputFenceDiagnostic>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    timed_out: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    phase: Option<dcc_cua_core::ComputerUseErrorPhase>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    action_attempted: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    focus_mutation_attempted: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    input_sent: Option<dcc_cua_core::ComputerUseInputState>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    completion: Option<dcc_cua_core::ComputerUseCompletionState>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    effect_unknown: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    local_session_invalidated: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    session_remains_active: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    automatic_input: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    blind_retry: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    fresh_observation_required: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    exact_target_revalidation_required: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    automatic_rebind: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    explicit_rebind_required: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    background_delivery_viable: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    suggested_delivery_mode: Option<TaskRemoteSuggestedDeliveryMode>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    bounds_observation: Option<dcc_cua_core::ObservationRect>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    center_observation: Option<dcc_cua_core::ObservationPoint>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    observation_width: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    observation_height: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    bounds_confidence: Option<dcc_cua_core::BoundsConfidence>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    bounds_coordinate_mismatch: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    bounds_estimated_scale: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    suggested_fallback: Option<TaskRemoteSuggestedFallback>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    recovery_reason: Option<String>,
}

pub(super) fn remote_error_field<T: serde::de::DeserializeOwned>(
    details: &Value,
    name: &str,
) -> Option<T> {
    serde_json::from_value(details.get(name)?.clone()).ok()
}

pub(super) fn project_task_remote_error(
    error: &HostClientError,
    method: &str,
) -> Option<TaskRemoteErrorProjection> {
    let HostClientError::Remote {
        code,
        message,
        response,
    } = error
    else {
        return None;
    };
    let remote_details = response.get("details").unwrap_or(&Value::Null);
    let diagnostic = TaskRemoteErrorDiagnostics {
        capture: remote_error_field(remote_details, "capture"),
        foreground_activation: remote_error_field(remote_details, "foreground_activation"),
        activation_probe: remote_error_field(remote_details, "activation_probe"),
        capture_preparation: remote_error_field(remote_details, "capture_preparation"),
    };
    let bounds_confidence: Option<dcc_cua_core::BoundsConfidence> =
        remote_error_field(remote_details, "bounds_confidence");
    let bounds_observation =
        remote_error_field::<dcc_cua_core::ObservationRect>(remote_details, "bounds_observation")
            .filter(|rect| {
                rect.x.is_finite()
                    && rect.y.is_finite()
                    && rect.width.is_finite()
                    && rect.height.is_finite()
                    && rect.width > 0.0
                    && rect.height > 0.0
            });
    let center_observation =
        remote_error_field::<dcc_cua_core::ObservationPoint>(remote_details, "center_observation")
            .filter(|point| point.x.is_finite() && point.y.is_finite());
    let observation_width: Option<u32> =
        remote_error_field::<u32>(remote_details, "observation_width").filter(|width| *width > 0);
    let observation_height: Option<u32> =
        remote_error_field::<u32>(remote_details, "observation_height")
            .filter(|height| *height > 0);
    let center_usable = center_observation
        .zip(observation_width.zip(observation_height))
        .is_some_and(|(center, (width, height))| {
            dcc_cua_core::observation_point_in_image(center, width, height)
        });
    let suggested_fallback = (bounds_confidence == Some(dcc_cua_core::BoundsConfidence::High)
        && center_usable)
        .then(|| remote_error_field(remote_details, "suggested_fallback"))
        .flatten();
    let mut details = TaskRemoteErrorDetails {
        diagnostic: diagnostic.clone(),
        native_input_fence: remote_error_field(remote_details, "native_input_fence")
            .filter(|fence: &dcc_cua_protocol::native_input_diagnostic::NativeInputFenceDiagnostic| {
                fence.schema_version == 1 && fence.redacted_rectangles.len()
                    <= dcc_cua_protocol::native_input_diagnostic::MAX_NATIVE_INPUT_DIAGNOSTIC_REGIONS
            }),
        timed_out: remote_error_field(remote_details, "timed_out"),
        phase: remote_error_field(remote_details, "phase"),
        action_attempted: remote_error_field(remote_details, "action_attempted"),
        focus_mutation_attempted: remote_error_field(remote_details, "focus_mutation_attempted"),
        input_sent: remote_error_field(remote_details, "input_sent"),
        completion: remote_error_field(remote_details, "completion"),
        effect_unknown: remote_error_field(remote_details, "effect_unknown"),
        local_session_invalidated: remote_error_field(remote_details, "local_session_invalidated"),
        session_remains_active: remote_error_field(remote_details, "session_remains_active"),
        automatic_input: remote_error_field(remote_details, "automatic_input"),
        blind_retry: remote_error_field(remote_details, "blind_retry"),
        fresh_observation_required: remote_error_field(
            remote_details,
            "fresh_observation_required",
        ),
        exact_target_revalidation_required: remote_error_field(
            remote_details,
            "exact_target_revalidation_required",
        ),
        automatic_rebind: remote_error_field(remote_details, "automatic_rebind"),
        explicit_rebind_required: remote_error_field(remote_details, "explicit_rebind_required"),
        background_delivery_viable: remote_error_field(
            remote_details,
            "background_delivery_viable",
        ),
        suggested_delivery_mode: remote_error_field(remote_details, "suggested_delivery_mode"),
        bounds_observation,
        center_observation,
        observation_width,
        observation_height,
        bounds_confidence,
        bounds_coordinate_mismatch: remote_error_field(
            remote_details,
            "bounds_coordinate_mismatch",
        ),
        bounds_estimated_scale: remote_error_field::<f64>(
            remote_details,
            "bounds_estimated_scale",
        )
        .filter(|scale| scale.is_finite() && *scale > 0.0),
        suggested_fallback,
        recovery_reason: remote_error_field(remote_details, "recovery_reason"),
    };
    if method == "set_window_frame" {
        details = native_frame_failure_projection(remote_details)
            .and_then(|value| serde_json::from_value(value).ok())
            .unwrap_or_default();
        details.diagnostic = diagnostic.clone();
    }
    let reason = diagnostic
        .capture
        .as_ref()
        .map(|capture| TaskRemoteErrorReason::Capture(capture.reason))
        .or_else(|| {
            diagnostic
                .capture_preparation
                .as_ref()
                .map(|preparation| TaskRemoteErrorReason::CapturePreparation(preparation.reason))
        });
    let has_diagnostic = diagnostic.capture.is_some()
        || diagnostic.activation_probe.is_some()
        || diagnostic.foreground_activation.is_some()
        || diagnostic.capture_preparation.is_some();
    let has_details = !serde_json::to_value(&details).ok()?.as_object()?.is_empty();
    Some(TaskRemoteErrorProjection {
        ok: false,
        error: error.to_string(),
        code: code.clone(),
        error_code: code.clone(),
        message: message.clone(),
        reason,
        details: has_details.then_some(details),
        diagnostic: has_diagnostic.then_some(diagnostic),
    })
}

#[derive(serde::Serialize, Deserialize)]
struct NativeFrameFailureProjection {
    phase: dcc_cua_core::ComputerUseErrorPhase,
    action_attempted: bool,
    input_sent: dcc_cua_core::ComputerUseInputState,
    completion: dcc_cua_core::ComputerUseCompletionState,
    effect_unknown: bool,
    automatic_input: bool,
    blind_retry: bool,
    fresh_observation_required: bool,
}

pub(super) fn native_frame_failure_projection(value: &Value) -> Option<Value> {
    use dcc_cua_core::{ComputerUseCompletionState, ComputerUseErrorPhase, ComputerUseInputState};
    let projection: NativeFrameFailureProjection = serde_json::from_value(value.clone()).ok()?;
    let expected_phase = if projection.action_attempted {
        ComputerUseErrorPhase::LocalMutationDispatch
    } else {
        ComputerUseErrorPhase::PreDispatch
    };
    let expected_completion = if projection.action_attempted {
        ComputerUseCompletionState::Unknown
    } else {
        ComputerUseCompletionState::Known
    };
    if projection.phase != expected_phase
        || projection.completion != expected_completion
        || projection.input_sent != ComputerUseInputState::NotSent
        || projection.effect_unknown != projection.action_attempted
        || projection.automatic_input
        || projection.blind_retry
        || !projection.fresh_observation_required
    {
        return None;
    }
    serde_json::to_value(projection).ok()
}
