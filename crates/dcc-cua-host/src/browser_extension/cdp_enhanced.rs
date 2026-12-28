use serde_json::{Value, json};

use super::{
    BrowserExtensionRegistry, HostError, MAX_EXTENSION_CALL_TIMEOUT_MS, exchange_provider_command,
    valid_extension_tab_id,
};
use crate::HostProtocolErrorCode;

pub(super) const CAPABILITY_CDP_ENHANCED: &str = "cdp_enhanced_opt_in_v1";
pub(super) const MAX_CDP_AX_NODES: u64 = 512;
pub(super) const MAX_CDP_UPLOAD_FILES: usize = 32;
const MAX_CDP_FILE_PATH_CHARS: usize = 4096;

pub fn is_cdp_enhanced_command(method: &str) -> bool {
    matches!(
        method,
        "cdp_set_focus_emulation" | "cdp_set_file_input_files" | "cdp_ax_snapshot"
    )
}

pub fn validate_cdp_enhanced_command(method: &str, params: &Value) -> Result<(), HostError> {
    CdpEnhancedCommand::parse(method, params).map(|_| ())
}

#[allow(clippy::too_many_arguments)]
pub(super) async fn authorize_cdp_file_upload_scope(
    authorization_host: Option<&dyn crate::TrustedTaskAuthorizationHost>,
    confirmation_host: Option<&dyn crate::TrustedActionConfirmationHost>,
    allow_trusted_confirmation: bool,
    lease: Option<&crate::task_authorization::TrustedTaskAuthorizationLease>,
    session_id: &str,
    task_grant_id: &str,
    window_capability: &str,
    target_process_id: u32,
    target_window_handle: u64,
    expected_origin: &str,
) -> Result<(), HostError> {
    let action = "browser_extension_set_input_files";
    let confirmation =
        crate::action_confirmation::TrustedActionConfirmationRequest::for_bound_window_action_value(
            crate::action_confirmation::ConfirmationBinding::window(
                session_id,
                task_grant_id,
                window_capability,
                crate::action_confirmation::ConfirmationWindowIdentity {
                    process_id: target_process_id,
                    window_handle: target_window_handle,
                },
                "browser-extension-cdp-file-upload",
                None,
            ),
            "browser_extension_input",
            json!({
                "action": action,
                "input_kind": "browser",
                "authorization_category": "external_effect",
                "browser_origin": expected_origin,
            }),
        )?;
    let Some(lease) = lease else {
        if authorization_host.is_some() {
            return Err(HostError::coded_protocol(
                HostProtocolErrorCode::TaskAuthorizationDenied,
                "cdp_set_file_input_files requires a task authorization lease",
            ));
        }
        let outcome = crate::action_confirmation::authorize_action_confirmation(
            confirmation_host,
            allow_trusted_confirmation,
            confirmation,
        )
        .await;
        if outcome != crate::action_confirmation::ActionConfirmationOutcome::Allowed {
            return Err(HostError::coded_protocol(
                HostProtocolErrorCode::TaskAuthorizationDenied,
                "cdp_set_file_input_files requires trusted confirmation",
            ));
        }
        return Ok(());
    };
    if !lease.allowed_actions.iter().any(|scope| {
        scope.action == action
            && scope.input_kind == "browser"
            && !scope.secret_input
            && scope.authorization_category == "external_effect"
            && scope.browser_origin.as_deref() == Some(expected_origin)
    }) {
        return Err(HostError::coded_protocol(
            HostProtocolErrorCode::TaskAuthorizationDenied,
            "cdp_set_file_input_files requires its exact-origin file-upload task action scope",
        ));
    }
    let Some(authorization_host) = authorization_host else {
        return Err(HostError::coded_protocol(
            HostProtocolErrorCode::TaskAuthorizationDenied,
            "cdp_set_file_input_files requires a task authorization host",
        ));
    };
    let outcome = crate::task_authorization::authorize_task_scoped_action(
        Some(authorization_host),
        Some(lease),
        &confirmation,
    )
    .await;
    if outcome != crate::task_authorization::TaskAuthorizationOutcome::Allowed {
        return Err(HostError::coded_protocol(
            HostProtocolErrorCode::TaskAuthorizationDenied,
            "cdp_set_file_input_files is outside or revoked from the trusted task authorization",
        ));
    }
    Ok(())
}

pub(super) enum CdpEnhancedCommand {
    SetFocusEmulation {
        enabled: bool,
    },
    SetFileInputFiles {
        files: Vec<String>,
        backend_node_id: u64,
        intercept_chooser: Option<bool>,
    },
    AxSnapshot {
        max_nodes: Option<u64>,
    },
}

impl CdpEnhancedCommand {
    pub(super) fn parse(method: &str, params: &Value) -> Result<Self, HostError> {
        let object = params.as_object().ok_or_else(|| {
            HostError::Protocol("cdp enhanced command params must be a JSON object".into())
        })?;
        match method {
            "cdp_set_focus_emulation" => {
                if object.len() != 1 || !object.contains_key("enabled") {
                    return Err(HostError::Protocol(
                        "cdp_set_focus_emulation accepts only enabled".into(),
                    ));
                }
                let enabled = object["enabled"].as_bool().ok_or_else(|| {
                    HostError::Protocol("cdp_set_focus_emulation enabled must be a boolean".into())
                })?;
                Ok(Self::SetFocusEmulation { enabled })
            }
            "cdp_set_file_input_files" => {
                for key in object.keys() {
                    if !matches!(
                        key.as_str(),
                        "files" | "backend_node_id" | "intercept_chooser"
                    ) {
                        return Err(HostError::Protocol(format!(
                            "cdp_set_file_input_files does not accept {key}"
                        )));
                    }
                }
                let raw_files = object
                    .get("files")
                    .and_then(Value::as_array)
                    .filter(|files| !files.is_empty() && files.len() <= MAX_CDP_UPLOAD_FILES)
                    .ok_or_else(|| {
                        HostError::Protocol(format!(
                            "cdp_set_file_input_files files must contain between 1 and {MAX_CDP_UPLOAD_FILES} entries"
                        ))
                    })?;
                let mut files = Vec::with_capacity(raw_files.len());
                for item in raw_files {
                    let path = item
                        .as_str()
                        .filter(|s| !s.is_empty() && s.len() <= MAX_CDP_FILE_PATH_CHARS)
                        .ok_or_else(|| {
                            HostError::Protocol(format!(
                                "cdp_set_file_input_files file path must be a non-empty string of at most {MAX_CDP_FILE_PATH_CHARS} bytes"
                            ))
                        })?;
                    files.push(path.to_owned());
                }
                let backend_node_id = object
                    .get("backend_node_id")
                    .and_then(Value::as_u64)
                    .filter(|id| valid_extension_tab_id(*id))
                    .ok_or_else(|| {
                        HostError::Protocol(
                            "cdp_set_file_input_files requires a positive integer backend_node_id"
                                .into(),
                        )
                    })?;
                let intercept_chooser = match object.get("intercept_chooser") {
                    None => None,
                    Some(value) => Some(value.as_bool().ok_or_else(|| {
                        HostError::Protocol(
                            "cdp_set_file_input_files intercept_chooser must be a boolean".into(),
                        )
                    })?),
                };
                Ok(Self::SetFileInputFiles {
                    files,
                    backend_node_id,
                    intercept_chooser,
                })
            }
            "cdp_ax_snapshot" => {
                if object.len() > 1 || object.keys().any(|key| key != "max_nodes") {
                    return Err(HostError::Protocol(
                        "cdp_ax_snapshot accepts only optional max_nodes".into(),
                    ));
                }
                let max_nodes = match object.get("max_nodes") {
                    None => None,
                    Some(value) => {
                        let count = value
                            .as_u64()
                            .filter(|count| (1..=MAX_CDP_AX_NODES).contains(count))
                            .ok_or_else(|| {
                                HostError::Protocol(format!(
                                    "cdp_ax_snapshot max_nodes must be an integer between 1 and {MAX_CDP_AX_NODES}"
                                ))
                            })?;
                        Some(count)
                    }
                };
                Ok(Self::AxSnapshot { max_nodes })
            }
            _ => Err(HostError::Protocol(
                "unsupported cdp enhanced extension method".into(),
            )),
        }
    }

    pub(super) fn requires_browser_input(&self) -> bool {
        matches!(
            self,
            Self::SetFocusEmulation { .. } | Self::SetFileInputFiles { .. }
        )
    }

    pub(super) fn requires_file_upload_authorization(&self) -> bool {
        matches!(self, Self::SetFileInputFiles { .. })
    }

    fn wire_request(&self) -> (&'static str, Value) {
        match self {
            Self::SetFocusEmulation { enabled } => {
                ("cdp_set_focus_emulation", json!({ "enabled": enabled }))
            }
            Self::SetFileInputFiles {
                files,
                backend_node_id,
                intercept_chooser,
            } => {
                let mut params = serde_json::Map::new();
                params.insert("files".into(), json!(files));
                params.insert("backend_node_id".into(), json!(backend_node_id));
                if let Some(intercept) = intercept_chooser {
                    params.insert("intercept_chooser".into(), json!(intercept));
                }
                ("cdp_set_file_input_files", Value::Object(params))
            }
            Self::AxSnapshot { max_nodes } => {
                let mut params = serde_json::Map::new();
                if let Some(count) = max_nodes {
                    params.insert("max_nodes".into(), json!(count));
                }
                ("cdp_ax_snapshot", Value::Object(params))
            }
        }
    }

    fn project(
        &self,
        result: &Value,
        expected_tab_id: u64,
        expected_origin: &str,
    ) -> Result<Value, HostError> {
        let object = result.as_object().ok_or_else(invalid_response)?;
        match self {
            Self::SetFocusEmulation { .. } => {
                if object.get("tab_id").and_then(Value::as_u64) != Some(expected_tab_id)
                    || !object.get("focus_emulated").is_some_and(Value::is_boolean)
                {
                    return Err(invalid_response());
                }
                Ok(result.clone())
            }
            Self::SetFileInputFiles { files, .. } => {
                if object.get("tab_id").and_then(Value::as_u64) != Some(expected_tab_id)
                    || !object.get("attached").is_some_and(Value::is_boolean)
                    || object.get("file_count").and_then(Value::as_u64) != Some(files.len() as u64)
                    || !object
                        .get("intercepted_chooser")
                        .is_some_and(Value::is_boolean)
                {
                    return Err(invalid_response());
                }
                Ok(result.clone())
            }
            Self::AxSnapshot { max_nodes } => {
                let cap = max_nodes.unwrap_or(MAX_CDP_AX_NODES) as usize;
                let nodes = object
                    .get("nodes")
                    .and_then(Value::as_array)
                    .ok_or_else(invalid_response)?;
                if object.get("source").and_then(Value::as_str) != Some("cdp_ax_tree")
                    || object.get("tab_id").and_then(Value::as_u64) != Some(expected_tab_id)
                    || object.get("origin").and_then(Value::as_str) != Some(expected_origin)
                    || nodes.len() > cap
                    || !object.get("total_seen").is_some_and(Value::is_u64)
                    || !object.get("truncated").is_some_and(Value::is_boolean)
                {
                    return Err(invalid_response());
                }
                Ok(result.clone())
            }
        }
    }
}

fn invalid_response() -> HostError {
    HostError::Protocol("invalid cdp enhanced extension response".into())
}

impl BrowserExtensionRegistry {
    #[allow(clippy::too_many_arguments)]
    pub(super) async fn execute_cdp_enhanced_command(
        &self,
        provider_id: &str,
        expected_process_id: u32,
        expected_window_handle: u64,
        expected_origin: &str,
        owner: &str,
        method: &str,
        command: &CdpEnhancedCommand,
        timeout_ms: u64,
    ) -> Result<Value, HostError> {
        if !(1..=MAX_EXTENSION_CALL_TIMEOUT_MS).contains(&timeout_ms) {
            return Err(HostError::Protocol(
                "cdp enhanced command is outside the allowed timeout or task lease".into(),
            ));
        }
        self.prune_stale().await;
        self.claim(
            provider_id,
            expected_process_id,
            expected_window_handle,
            expected_origin,
            owner,
        )
        .await?;
        let provider = self.provider(provider_id).await?;
        if !provider
            .capabilities
            .iter()
            .any(|capability| capability == CAPABILITY_CDP_ENHANCED)
        {
            return Err(HostError::Protocol(format!(
                "cdp_enhanced_unsupported: paired extension lacks {CAPABILITY_CDP_ENHANCED}"
            )));
        }
        let (wire_method, params) = command.wire_request();
        let response = exchange_provider_command(
            &provider,
            wire_method,
            params.as_object().expect("cdp enhanced object").clone(),
            timeout_ms,
        )
        .await?;
        if !std::sync::Arc::ptr_eq(&provider, &self.provider(provider_id).await?) {
            return Err(HostError::Protocol(
                "cdp enhanced command provider was replaced".into(),
            ));
        }
        let result = command.project(
            &response["result"],
            provider.pairing.tab_id,
            &provider.pairing.origin,
        )?;
        Ok(json!({
            "type": "browser_extension_result",
            "provider_id": provider_id,
            "origin": provider.pairing.origin,
            "method": method,
            "result": result,
        }))
    }
}

#[cfg(test)]
mod tests;
