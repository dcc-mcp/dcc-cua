//! Host IPC port and snapshot routing for constructor-owned in-process Qt capture.

use std::sync::OnceLock;
use std::time::Duration;

use base64::Engine;
use dcc_cua_core::in_process_qt::{
    InProcessQtAdapterResult, InProcessQtHookHandle, InProcessQtRegistration, InProcessQtRegistry,
    InProcessQtWidgetSelector, QtWidgetDescriptor,
};
use dcc_cua_core::{ComputerUseError, ComputerUseErrorCode, ComputerUseObservation};
use dcc_cua_protocol::in_process_qt::{
    InProcessQtFailure, InProcessQtQueuePolicy, InProcessQtReadiness, InProcessQtTargetBinding,
    QtWidgetIdentity,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use uuid::Uuid;

use crate::action_response::snapshot_image_transport;
use crate::request_handler::buddy::{ObserveGuard, host_target_ref};
use crate::{HostError, HostSession, SnapshotTransport};

static IN_PROCESS_QT_REGISTRY: OnceLock<InProcessQtRegistry> = OnceLock::new();

#[must_use]
pub fn in_process_qt_registry() -> InProcessQtRegistry {
    IN_PROCESS_QT_REGISTRY
        .get_or_init(InProcessQtRegistry::new)
        .clone()
}

#[must_use]
pub(crate) fn discovery_value(process_id: u32, window_handle: u64) -> Value {
    json!(in_process_qt_registry().discovery_for_target(process_id, window_handle))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum SnapshotCaptureMode {
    Default,
    PixelsOnly,
    InProcessQt,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct RegisterParams {
    pub(crate) process_id: u32,
    pub(crate) window_handle: u64,
    #[serde(default = "default_document_generation")]
    pub(crate) document_generation: u64,
    #[serde(default = "default_readiness")]
    pub(crate) readiness: InProcessQtReadiness,
    #[serde(default = "default_queue_policy")]
    pub(crate) queue: InProcessQtQueuePolicy,
    #[serde(default)]
    pub(crate) widgets: Vec<QtWidgetDescriptor>,
    #[serde(default)]
    pub(crate) task_id: Option<String>,
}

const fn default_document_generation() -> u64 {
    1
}

const fn default_readiness() -> InProcessQtReadiness {
    InProcessQtReadiness::Ready
}

const fn default_queue_policy() -> InProcessQtQueuePolicy {
    InProcessQtQueuePolicy {
        max_depth: 8,
        max_command_lifetime_ms: 5_000,
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct UpdateStateParams {
    pub(crate) hook_id: String,
    pub(crate) hook_secret: String,
    pub(crate) document_generation: u64,
    pub(crate) readiness: InProcessQtReadiness,
    #[serde(default)]
    pub(crate) widgets: Vec<QtWidgetDescriptor>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct PollParams {
    pub(crate) hook_id: String,
    pub(crate) hook_secret: String,
    #[serde(default = "default_poll_timeout_ms")]
    pub(crate) timeout_ms: u64,
}

const fn default_poll_timeout_ms() -> u64 {
    5_000
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct CompleteParams {
    pub(crate) hook_id: String,
    pub(crate) hook_secret: String,
    pub(crate) command_id: String,
    pub(crate) target: InProcessQtTargetBinding,
    pub(crate) widget: QtWidgetIdentity,
    #[serde(default)]
    pub(crate) bgra_base64: Option<String>,
    #[serde(default)]
    pub(crate) width: u32,
    #[serde(default)]
    pub(crate) height: u32,
    #[serde(default)]
    pub(crate) failure: Option<InProcessQtFailure>,
    #[serde(default)]
    pub(crate) failure_message: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct UnregisterParams {
    pub(crate) hook_id: String,
    pub(crate) hook_secret: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct CapabilitiesParams {
    #[serde(default)]
    pub(crate) process_id: Option<u32>,
    #[serde(default)]
    pub(crate) window_handle: Option<u64>,
}

pub(crate) fn handle_register(
    connection_id: &str,
    hooks: &mut Vec<InProcessQtHookHandle>,
    params: RegisterParams,
) -> Result<(Value, Option<Vec<u8>>), HostError> {
    let task_id = params
        .task_id
        .unwrap_or_else(|| format!("qt-adapter-{}", connection_id));
    let process_id = params.process_id;
    let window_handle = params.window_handle;
    let handle = in_process_qt_registry().register_capture_hook(InProcessQtRegistration {
        connection_id: connection_id.to_owned(),
        task_id,
        process_id,
        window_handle,
        document_generation: params.document_generation,
        readiness: params.readiness,
        queue: params.queue,
        widgets: params.widgets,
    })?;
    let hook_id = handle.hook_id().to_owned();
    let hook_secret = handle.hook_secret().to_owned();
    hooks.push(handle);
    let discovery = in_process_qt_registry().discovery_for_target(process_id, window_handle);
    Ok((
        json!({
            "type": "in_process_qt_hook_registered",
            "hook_id": hook_id,
            "hook_secret": hook_secret,
            "discovery": discovery,
        }),
        None,
    ))
}

pub(crate) fn handle_update_state(
    params: UpdateStateParams,
) -> Result<(Value, Option<Vec<u8>>), HostError> {
    let invoked = in_process_qt_registry().notify_document_load(
        &params.hook_id,
        &params.hook_secret,
        params.document_generation,
        params.readiness,
        params.widgets,
    )?;
    let discovery = in_process_qt_registry()
        .all_discoveries()
        .into_iter()
        .find(|item| item.hook_id.as_deref() == Some(params.hook_id.as_str()));
    Ok((
        json!({
            "type": "in_process_qt_state_updated",
            "callbacks_invoked": invoked,
            "discovery": discovery,
        }),
        None,
    ))
}

pub(crate) async fn handle_poll_next(
    params: PollParams,
) -> Result<(Value, Option<Vec<u8>>), HostError> {
    let command = in_process_qt_registry()
        .poll_next_command(
            &params.hook_id,
            &params.hook_secret,
            Duration::from_millis(params.timeout_ms),
        )
        .await?;
    Ok((
        json!({
            "type": "in_process_qt_next",
            "command": command,
        }),
        None,
    ))
}

pub(crate) fn handle_complete(
    params: CompleteParams,
) -> Result<(Value, Option<Vec<u8>>), HostError> {
    let bgra = params
        .bgra_base64
        .map(|encoded| {
            base64::engine::general_purpose::STANDARD
                .decode(&encoded)
                .map_err(|error| {
                    HostError::ComputerUse(ComputerUseError::new(
                        ComputerUseErrorCode::CaptureFailed,
                        format!("invalid base64 BGRA payload: {error}"),
                    ))
                })
        })
        .transpose()?;
    let receipt = in_process_qt_registry().complete_command(
        &params.hook_id,
        &params.hook_secret,
        InProcessQtAdapterResult {
            command_id: params.command_id,
            target: params.target,
            widget: params.widget,
            bgra,
            width: params.width,
            height: params.height,
            failure: params.failure,
            failure_message: params.failure_message,
        },
    )?;
    Ok((
        json!({
            "type": "in_process_qt_completed",
            "receipt": receipt,
        }),
        None,
    ))
}

pub(crate) fn handle_unregister(
    hooks: &mut Vec<InProcessQtHookHandle>,
    params: UnregisterParams,
) -> Result<(Value, Option<Vec<u8>>), HostError> {
    if let Some(pos) = hooks
        .iter()
        .position(|handle| handle.hook_id() == params.hook_id)
    {
        if hooks[pos].hook_secret() != params.hook_secret {
            return Err(HostError::ComputerUse(ComputerUseError::new(
                ComputerUseErrorCode::InvalidTarget,
                "in-process Qt hook secret mismatch",
            )));
        }
        let handle = hooks.swap_remove(pos);
        let cancelled = handle.unregister()?;
        return Ok((
            json!({
                "type": "in_process_qt_hook_unregistered",
                "hook_id": params.hook_id,
                "cancelled_commands": cancelled,
            }),
            None,
        ));
    }
    let cancelled =
        in_process_qt_registry().unregister_hook(&params.hook_id, &params.hook_secret)?;
    Ok((
        json!({
            "type": "in_process_qt_hook_unregistered",
            "hook_id": params.hook_id,
            "cancelled_commands": cancelled,
        }),
        None,
    ))
}

pub(crate) fn handle_capabilities(
    params: CapabilitiesParams,
) -> Result<(Value, Option<Vec<u8>>), HostError> {
    match (params.process_id, params.window_handle) {
        (Some(pid), Some(hwnd)) => Ok((
            json!({
                "type": "in_process_qt_capabilities",
                "discovery": in_process_qt_registry().discovery_for_target(pid, hwnd),
            }),
            None,
        )),
        (None, None) => Ok((
            json!({
                "type": "in_process_qt_capabilities",
                "discoveries": in_process_qt_registry().all_discoveries(),
            }),
            None,
        )),
        _ => Err(HostError::Protocol(
            "in_process_qt_capabilities requires both process_id and window_handle, or neither"
                .into(),
        )),
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) async fn handle_snapshot(
    host: &mut HostSession,
    session_id: &str,
    activate_before: bool,
    capture_diagnostics: bool,
    widget: Option<InProcessQtWidgetSelector>,
    capture_timeout_ms: Option<u64>,
    mode: SnapshotTransport,
    buddy_client: &agent_buddy_client::BuddyClient,
) -> Result<(Value, Option<Vec<u8>>), HostError> {
    if activate_before {
        return Err(HostError::Protocol(
            "in_process_qt snapshot does not perform foreground activation".into(),
        ));
    }
    let selector = widget.ok_or_else(|| {
        HostError::ComputerUse(ComputerUseError::new(
            ComputerUseErrorCode::InvalidAction,
            "capture_mode=in_process_qt requires params.widget with widget_path or object_name",
        ))
    })?;
    let observe = ObserveGuard::begin(buddy_client, session_id, Some(host_target_ref(host)));
    // Fail closed with zero active observations or input tokens before attempting in-process grab.
    host.invalidate_observations();
    host.session.invalidate_action_observations();
    host.synchronize_action_evidence_epoch();

    let result = in_process_qt_registry()
        .capture_widget(
            host.target_process_id,
            host.target_window_handle,
            &selector,
            capture_timeout_ms,
        )
        .await;
    if let Some(guard) = observe {
        guard.finish(result.is_ok());
    }
    let output = result?;
    let observation_id = format!("{session_id}-qt-{}", Uuid::new_v4());
    let accessibility = json!({
        "accessibility_available": false,
        "degraded": false,
        "capture_mode": "in_process_qt",
        "widget": output.widget,
        "document_generation": output.document_generation,
    });
    let mut provenance = json!({
        "backend": "in_process_qt",
        "capture_mode": "in_process_qt",
        "observation_mode": host.observation_mode,
        "pixels_captured": true,
        "scope": "widget",
        "whole_desktop_capture": false,
        "accessibility_available": false,
        "process_id": host.target_process_id,
        "window_handle": host.target_window_handle,
        "document_generation": output.document_generation,
        "widget": output.widget,
        "frame_quality": output.assessment,
        "receipt": output.receipt,
    });
    if capture_diagnostics {
        provenance["capture_diagnostics"] = json!({
            "schema": "dcc-cua-in-process-qt-frame-v1",
            "diagnostic_only": true,
            "frame_quality": output.assessment,
        });
    }
    let observation = ComputerUseObservation {
        observation_id: observation_id.clone(),
        window_handle: host.target_window_handle,
        process_id: host.target_process_id,
        window_title: String::new(),
        width: output.width,
        height: output.height,
        source_rect: output.widget.geometry,
        capture_backend: "in_process_qt".into(),
        capture_provenance: provenance,
        session_id: session_id.to_owned(),
    };
    let prepared = match snapshot_image_transport(
        output.png_data,
        &observation,
        Vec::new(),
        &mut Value::Null,
        mode,
        &mut host.latest_shared_image,
    ) {
        Ok(prepared) => prepared,
        Err(error) => {
            host.invalidate_observations();
            return Err(error);
        }
    };
    host.record_snapshot_observation(observation_id.clone(), &accessibility);
    if host.observation_mode != crate::TaskObservationMode::PixelsOnly {
        host.latest_accessibility_state_id = None;
        host.latest_accessibility_root = None;
    }
    Ok((
        json!({
            "type": "snapshot",
            "observation_id": observation_id,
            "accessibility_state_id": host.latest_accessibility_state_id,
            "observation_mode": host.observation_mode,
            "capture_mode": "in_process_qt",
            "capture_backend": "in_process_qt",
            "target": {
                "process_id": host.target_process_id,
                "window_handle": host.target_window_handle,
                "window_title": "",
            },
            "coordinate_space": observation.coordinate_space(),
            "observation": observation,
            "frame_quality": output.assessment,
            "in_process_qt": {
                "widget": output.widget,
                "document_generation": output.document_generation,
                "receipt": output.receipt,
            },
            "root": accessibility,
            "node_count": 0,
            "image": prepared.primary,
            "activation": Value::Null,
        }),
        prepared.attachment,
    ))
}

#[cfg(test)]
mod tests;
