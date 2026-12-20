//! Bounded Host framing, request correlation, and wire error mapping.

use std::sync::Arc;

use dcc_cua_core::ComputerUseErrorCode;
use dcc_cua_protocol::{FrameError, RequestEnvelope, validate_request_id};
use serde_json::{Value, json};
use tokio::io::{AsyncRead, AsyncWrite, AsyncWriteExt};
use tokio::sync::Mutex as AsyncMutex;

use super::{
    HostError, HostSecurityServices, MAX_BINARY_FRAME_BYTES, MAX_JSON_FRAME_BYTES, Request,
    SnapshotTransport,
};

pub(super) fn target_wire(target: &Value) -> Value {
    json!({
        "process_id": target["pid"],
        "window_handle": target["window_id"],
        "window_title": target["title"],
    })
}

pub(super) fn error_code(error: &HostError) -> &'static str {
    match error {
        HostError::ComputerUse(error) => {
            if error
                .details
                .as_ref()
                .and_then(|details| details.recovery_reason.as_ref())
                .is_some()
            {
                return "fresh_observation_required";
            }
            match error.code {
                ComputerUseErrorCode::StaleObservation => "stale_observation",
                ComputerUseErrorCode::UserInterrupted => "user_interrupted",
                ComputerUseErrorCode::InvalidTarget => "invalid_target",
                ComputerUseErrorCode::TargetMinimized => "target_minimized",
                ComputerUseErrorCode::TargetUnavailable => "target_unavailable",
                ComputerUseErrorCode::TargetModalChanged => "target_modal_changed",
                ComputerUseErrorCode::BrowserRefused => "browser_refused",
                ComputerUseErrorCode::ClipboardRefused => "clipboard_refused",
                ComputerUseErrorCode::RecordingRefused => "recording_refused",
                ComputerUseErrorCode::CaptureFailed => "capture_failed",
                ComputerUseErrorCode::BlankCapture => "blank_capture",
                ComputerUseErrorCode::InteractiveDesktopUnavailable => {
                    "interactive_desktop_unavailable"
                }
                ComputerUseErrorCode::InputFailed => "input_failed",
                ComputerUseErrorCode::SessionRefreshRequired => "session_refresh_required",
                ComputerUseErrorCode::CompletionUnknown => "completion_unknown",
                ComputerUseErrorCode::InvalidAction => "invalid_request",
                ComputerUseErrorCode::UnsupportedAction => "unsupported_action",
                ComputerUseErrorCode::MissingWindow => "target_unavailable",
                ComputerUseErrorCode::BackendUnavailable => "backend_unavailable",
                ComputerUseErrorCode::OverlayExclusionUnavailable => {
                    "overlay_exclusion_unavailable"
                }
                ComputerUseErrorCode::NoAccessibilityProvider => "no_accessibility_provider",
                ComputerUseErrorCode::ForegroundActivationRefused => {
                    "foreground_activation_refused"
                }
            }
        }
        HostError::Io(_) | HostError::EndpointHijacked { .. } => "backend_unavailable",
        HostError::CodedProtocol { code, .. } => code.as_wire_code(),
        HostError::Protocol(_) => "invalid_request",
    }
}

pub(super) fn error_response(code: &str, message: impl Into<String>) -> Value {
    json!({"type":"error", "code":code, "message":message.into()})
}

pub(super) fn error_response_with_hint(
    code: &str,
    message: impl Into<String>,
    expected_example: Option<Value>,
) -> Value {
    let mut response = error_response(code, message);
    if let Some(example) = expected_example {
        response["expected_example"] = example;
    }
    response
}

pub(super) fn host_error_response(error: &HostError) -> Value {
    let mut response = error_response(error_code(error), error.to_string());
    if let HostError::ComputerUse(error) = error
        && let Some(details) = &error.details
    {
        response["details"] =
            serde_json::to_value(details).expect("ComputerUseErrorDetails must serialize");
    }
    response
}

pub(super) struct InvalidRequestFrame {
    pub request_id: Option<String>,
    pub message: String,
    pub expected_example: Option<Value>,
}

pub(super) fn parse_request_frame_with_hint(
    frame: &[u8],
) -> Result<(Option<String>, Request), InvalidRequestFrame> {
    let envelope = match serde_json::from_slice::<Value>(frame) {
        Ok(envelope) => envelope,
        Err(error) => {
            return Err(InvalidRequestFrame {
                request_id: None,
                message: error.to_string(),
                expected_example: None,
            });
        }
    };
    let request_id = match request_id_from(&envelope) {
        Ok(request_id) => request_id,
        Err(error) => {
            return Err(InvalidRequestFrame {
                request_id: None,
                message: error,
                expected_example: None,
            });
        }
    };
    let method_hint = crate::wire_hints::expected_example_for_method(
        envelope.get("method").and_then(Value::as_str),
    );
    if let Err(error) = RequestEnvelope::from_value(&envelope) {
        return Err(InvalidRequestFrame {
            request_id,
            message: error.to_string(),
            expected_example: method_hint,
        });
    }
    serde_json::from_value(envelope)
        .map(|request| (request_id.clone(), request))
        .map_err(|error| InvalidRequestFrame {
            request_id,
            message: error.to_string(),
            expected_example: method_hint,
        })
}

#[allow(dead_code)]
pub(super) fn parse_request_frame(
    frame: &[u8],
) -> Result<(Option<String>, Request), (Option<String>, String)> {
    parse_request_frame_with_hint(frame).map_err(|err| (err.request_id, err.message))
}

pub(super) fn request_id_from(value: &Value) -> Result<Option<String>, String> {
    let Some(request_id) = value.get("request_id") else {
        return Ok(None);
    };
    let request_id = request_id
        .as_str()
        .ok_or_else(|| "request_id must be a string".to_owned())?;
    validate_request_id(request_id).map_err(|error| error.to_string())?;
    Ok(Some(request_id.to_owned()))
}

pub(super) fn with_request_id(mut response: Value, request_id: Option<&str>) -> Value {
    if let Some(request_id) = request_id {
        response["request_id"] = Value::String(request_id.to_owned());
    }
    response
}

pub(super) async fn read_frame<R: AsyncRead + Unpin>(
    reader: &mut R,
    max: usize,
) -> Result<Option<Vec<u8>>, HostError> {
    dcc_cua_protocol::read_frame(reader, max)
        .await
        .map_err(frame_error)
}

pub(super) async fn write_json_locked<W: AsyncWrite + Unpin>(
    writer: &Arc<AsyncMutex<W>>,
    value: Value,
) -> Result<(), HostError> {
    let mut writer = writer.lock().await;
    write_json(&mut *writer, value).await
}

pub(super) async fn write_response_locked<W: AsyncWrite + Unpin>(
    writer: &Arc<AsyncMutex<W>>,
    value: Value,
    attachment: Option<&[u8]>,
) -> Result<(), HostError> {
    let mut writer = writer.lock().await;
    write_response(&mut *writer, value, attachment).await
}

pub(super) async fn write_json<W: AsyncWrite + Unpin>(
    writer: &mut W,
    value: Value,
) -> Result<(), HostError> {
    let body =
        serde_json::to_vec(&value).map_err(|error| HostError::Protocol(error.to_string()))?;
    write_frame(writer, &body, MAX_JSON_FRAME_BYTES).await
}

pub(super) async fn write_response<W: AsyncWrite + Unpin>(
    writer: &mut W,
    value: Value,
    attachment: Option<&[u8]>,
) -> Result<(), HostError> {
    let body =
        serde_json::to_vec(&value).map_err(|error| HostError::Protocol(error.to_string()))?;
    write_frame_unflushed(writer, &body, MAX_JSON_FRAME_BYTES).await?;
    if let Some(bytes) = attachment {
        write_frame_unflushed(writer, bytes, MAX_BINARY_FRAME_BYTES).await?;
    }
    writer.flush().await?;
    Ok(())
}

pub(super) async fn write_frame<W: AsyncWrite + Unpin>(
    writer: &mut W,
    body: &[u8],
    max: usize,
) -> Result<(), HostError> {
    dcc_cua_protocol::write_frame(writer, body, max)
        .await
        .map_err(frame_error)
}

pub(super) async fn write_frame_unflushed<W: AsyncWrite + Unpin>(
    writer: &mut W,
    body: &[u8],
    max: usize,
) -> Result<(), HostError> {
    dcc_cua_protocol::write_frame_unflushed(writer, body, max)
        .await
        .map_err(frame_error)
}

pub(super) enum InboundRequestGate {
    Ready,
    Reject(Value),
}

pub(super) async fn prepare_inbound_request<R: AsyncRead + Unpin>(
    reader: &mut R,
    security_services: &HostSecurityServices,
    snapshot_transport: Option<SnapshotTransport>,
    request: &mut Request,
) -> Result<InboundRequestGate, HostError> {
    let expects_binary = matches!(
        request,
        Request::CompleteInProcessQt(params) if params.has_binary_attachment
    );
    if snapshot_transport.is_none() && !matches!(request, Request::Hello(_)) {
        if expects_binary {
            return Err(HostError::Protocol(
                "hello is required before Host requests".into(),
            ));
        }
        return Ok(InboundRequestGate::Reject(error_response(
            "protocol_error",
            "hello is required before Host requests",
        )));
    }
    if let Err(error) = security_services.require_provider_transport_request(request) {
        return if expects_binary {
            Err(error)
        } else {
            Ok(InboundRequestGate::Reject(super::host_error_response(
                &error,
            )))
        };
    }
    if let Request::CompleteInProcessQt(params) = request
        && params.has_binary_attachment
    {
        let bytes = read_frame(reader, MAX_BINARY_FRAME_BYTES)
            .await?
            .ok_or_else(|| {
                HostError::Protocol(
                    "missing binary attachment frame for complete_in_process_qt".into(),
                )
            })?;
        params.binary_bgra = Some(bytes);
    }
    Ok(InboundRequestGate::Ready)
}

fn frame_error(error: FrameError) -> HostError {
    match error {
        FrameError::Io(error) => HostError::Io(error),
        FrameError::Protocol(message) => HostError::Protocol(message),
    }
}
