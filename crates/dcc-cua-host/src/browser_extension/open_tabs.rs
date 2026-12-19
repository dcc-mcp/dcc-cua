use dcc_cua_browser::tab_groups::validate_http_url_hint;
use serde::Deserialize;
use serde_json::{Value, json};
use url::Url;

use super::{
    BrowserExtensionRegistry, HostError, MAX_EXTENSION_CALL_TIMEOUT_MS, exchange_provider_command,
    valid_extension_tab_id,
};
use crate::HostProtocolErrorCode;

const CAPABILITY: &str = "autonomous_tab_control_v1";
const MAX_OPEN_TABS: usize = 128;
const MAX_TAB_TITLE_CHARS: usize = 256;

pub fn is_browser_open_tab_command(method: &str) -> bool {
    matches!(
        method,
        "list_open_tabs" | "claim_tab" | "activate_tab" | "close_tab"
    )
}

pub fn validate_browser_open_tab_command(method: &str, params: &Value) -> Result<(), HostError> {
    TaskOpenTabCommand::parse(method, params).map(|_| ())
}

#[allow(clippy::too_many_arguments)]
pub(super) async fn authorize_tab_control_scope(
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
    action: &str,
) -> Result<(), HostError> {
    let confirmation = crate::action_confirmation::TrustedActionConfirmationRequest::for_bound_window_action_value(
        crate::action_confirmation::ConfirmationBinding::window(
            session_id,
            task_grant_id,
            window_capability,
            crate::action_confirmation::ConfirmationWindowIdentity {
                process_id: target_process_id,
                window_handle: target_window_handle,
            },
            "browser-extension-tab-control",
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
                "browser tab control requires a task authorization lease",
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
                "browser tab control requires trusted confirmation",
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
            "browser tab control requires its exact-origin task action scope",
        ));
    }
    let Some(authorization_host) = authorization_host else {
        return Err(HostError::coded_protocol(
            HostProtocolErrorCode::TaskAuthorizationDenied,
            "browser tab control requires a task authorization host",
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
            "browser tab control is outside or revoked from the trusted task authorization",
        ));
    }
    Ok(())
}

pub(super) enum TaskOpenTabCommand {
    List,
    Claim {
        tab_id: u64,
        title: String,
        url: String,
        origin: String,
    },
    Activate {
        tab_id: Option<u64>,
    },
    Close {
        tab_id: u64,
    },
}

impl TaskOpenTabCommand {
    pub(super) fn parse(method: &str, params: &Value) -> Result<Self, HostError> {
        let object = params.as_object().ok_or_else(|| {
            HostError::Protocol("open-tab control params must be a JSON object".into())
        })?;
        match method {
            "close_tab" if object.len() == 1 && object.contains_key("tab_id") => {
                let tab_id = object["tab_id"]
                    .as_u64()
                    .filter(|id| valid_extension_tab_id(*id))
                    .ok_or_else(|| {
                        HostError::Protocol("close_tab requires a positive tab_id".into())
                    })?;
                Ok(Self::Close { tab_id })
            }
            "list_open_tabs" if object.is_empty() => Ok(Self::List),
            "list_open_tabs" => Err(HostError::Protocol(
                "list_open_tabs accepts only an empty params object".into(),
            )),
            "claim_tab" if object.len() == 3 => {
                let tab_id = object
                    .get("tab_id")
                    .and_then(Value::as_u64)
                    .filter(|id| valid_extension_tab_id(*id))
                    .ok_or_else(|| {
                        HostError::Protocol("claim_tab requires a valid positive tab_id".into())
                    })?;
                let title = object
                    .get("title")
                    .and_then(Value::as_str)
                    .filter(|title| {
                        title.chars().count() <= MAX_TAB_TITLE_CHARS
                            && !title.chars().any(char::is_control)
                    })
                    .ok_or_else(|| {
                        HostError::Protocol(
                            "claim_tab requires a bounded printable title string".into(),
                        )
                    })?;
                let raw_url = object.get("url").and_then(Value::as_str).ok_or_else(|| {
                    HostError::Protocol("claim_tab requires an exact HTTP(S) url".into())
                })?;
                let url = validate_http_url_hint(raw_url)
                    .map_err(|error| HostError::Protocol(error.message))?;
                let origin = Url::parse(&url)
                    .map_err(|_| invalid_response())?
                    .origin()
                    .ascii_serialization();
                Ok(Self::Claim {
                    tab_id,
                    title: title.to_owned(),
                    url,
                    origin,
                })
            }
            "claim_tab" => Err(HostError::Protocol(
                "claim_tab requires exact tab_id, title, and url fields".into(),
            )),
            "activate_tab" if object.is_empty() => Ok(Self::Activate { tab_id: None }),
            "activate_tab" if object.len() == 1 && object.contains_key("tab_id") => {
                let tab_id = object
                    .get("tab_id")
                    .and_then(Value::as_u64)
                    .filter(|id| valid_extension_tab_id(*id))
                    .ok_or_else(|| {
                        HostError::Protocol("activate_tab tab_id must be a positive integer".into())
                    })?;
                Ok(Self::Activate {
                    tab_id: Some(tab_id),
                })
            }
            "activate_tab" => Err(HostError::Protocol(
                "activate_tab accepts only an optional tab_id".into(),
            )),
            _ => Err(HostError::Protocol(
                "unsupported open-tab extension method".into(),
            )),
        }
    }

    pub(super) fn requires_browser_input(&self) -> bool {
        matches!(self, Self::Activate { .. } | Self::Close { .. })
    }

    pub(super) fn authorization_action(&self) -> &'static str {
        if matches!(self, Self::Close { .. }) {
            "browser_extension_close_tab"
        } else {
            "browser_activate_tab"
        }
    }

    pub(super) fn require_origin(
        &self,
        is_allowed: impl FnOnce(&str) -> bool,
    ) -> Result<(), HostError> {
        if let Self::Claim { origin, .. } = self
            && !is_allowed(origin)
        {
            return Err(HostError::coded_protocol(
                HostProtocolErrorCode::TaskAuthorizationDenied,
                "claim_tab URL is outside the task's allowed_browser_origins",
            ));
        }
        Ok(())
    }

    fn wire_request(&self) -> (&'static str, Value) {
        match self {
            Self::Close { tab_id } => ("close_tab", json!({"target_tab_id": tab_id})),
            Self::List => ("list_open_tabs", json!({})),
            Self::Claim {
                tab_id, title, url, ..
            } => (
                "claim_tab",
                json!({
                    "target_tab_id": tab_id,
                    "title": title,
                    "url": url,
                }),
            ),
            Self::Activate { tab_id: Some(id) } => (
                "activate_tab",
                json!({
                    "target_tab_id": id,
                }),
            ),
            Self::Activate { tab_id: None } => ("activate_tab", json!({})),
        }
    }

    fn project(&self, result: &Value, window_id: u64) -> Result<Value, HostError> {
        match self {
            Self::Close { .. } => {
                let receipt: CloseTabReceipt =
                    serde_json::from_value(result.clone()).map_err(|_| invalid_response())?;
                let closed = receipt.reason == CloseTabReason::Closed;
                if receipt.closed != u8::from(closed)
                    || receipt.kept != u8::from(!closed)
                    || receipt.refused != u8::from(!closed)
                {
                    return Err(invalid_response());
                }
                Ok(serde_json::to_value(receipt).map_err(|_| invalid_response())?)
            }
            Self::List => {
                let listing: OpenTabList =
                    serde_json::from_value(result.clone()).map_err(|_| invalid_response())?;
                if listing.window_id != window_id
                    || listing.tabs.len() > MAX_OPEN_TABS
                    || listing.tabs.iter().any(|tab| {
                        !valid_extension_tab_id(tab.tab_id) || tab.window_id != window_id
                    })
                {
                    return Err(invalid_response());
                }
                Ok(serde_json::to_value(listing).map_err(|_| invalid_response())?)
            }
            Self::Claim {
                tab_id, title, url, ..
            } => {
                let claimed: ClaimedTabReceipt =
                    serde_json::from_value(result.clone()).map_err(|_| invalid_response())?;
                if !claimed.claimed
                    || claimed.window_id != window_id
                    || claimed.tab_id != *tab_id
                    || claimed.title != *title
                    || claimed.url != *url
                {
                    return Err(invalid_response());
                }
                Ok(serde_json::to_value(claimed).map_err(|_| invalid_response())?)
            }
            Self::Activate { tab_id } => {
                let activated: ActivatedTabReceipt =
                    serde_json::from_value(result.clone()).map_err(|_| invalid_response())?;
                if !activated.activated
                    || activated.window_id != window_id
                    || !valid_extension_tab_id(activated.tab_id)
                    || tab_id.is_some_and(|expected| activated.tab_id != expected)
                {
                    return Err(invalid_response());
                }
                Ok(serde_json::to_value(activated).map_err(|_| invalid_response())?)
            }
        }
    }
}

fn invalid_response() -> HostError {
    HostError::Protocol("invalid paired-window open-tab control response".into())
}

#[derive(Deserialize, serde::Serialize)]
struct OpenTabSummary {
    tab_id: u64,
    window_id: u64,
    title: String,
    url: String,
    active: bool,
    group_id: Option<u64>,
    #[serde(default)]
    opened_by: TabOrigin,
}

#[derive(Default, Deserialize, serde::Serialize)]
#[serde(rename_all = "snake_case")]
enum TabOrigin {
    Task,
    PageFromTaskTab,
    #[default]
    UserOrUnknown,
}

#[derive(PartialEq, Deserialize, serde::Serialize)]
#[serde(rename_all = "snake_case")]
enum CloseTabReason {
    Closed,
    TabNotOwned,
    TabIdentityChanged,
    TabCloseFailed,
}

#[derive(Deserialize, serde::Serialize)]
struct CloseTabReceipt {
    closed: u8,
    kept: u8,
    refused: u8,
    reason: CloseTabReason,
}

#[derive(Deserialize, serde::Serialize)]
struct OpenTabList {
    window_id: u64,
    tabs: Vec<OpenTabSummary>,
    truncated: bool,
}

#[derive(Deserialize, serde::Serialize)]
struct ClaimedTabReceipt {
    claimed: bool,
    tab_id: u64,
    window_id: u64,
    title: String,
    url: String,
    active: bool,
    group_id: Option<u64>,
}

#[derive(Deserialize, serde::Serialize)]
struct ActivatedTabReceipt {
    activated: bool,
    tab_id: u64,
    window_id: u64,
    title: String,
    url: String,
    active: bool,
    group_id: Option<u64>,
}

impl BrowserExtensionRegistry {
    #[allow(clippy::too_many_arguments)]
    pub(super) async fn execute_task_open_tab_command(
        &self,
        provider_id: &str,
        expected_process_id: u32,
        expected_window_handle: u64,
        expected_origin: &str,
        owner: &str,
        method: &str,
        command: &TaskOpenTabCommand,
        timeout_ms: u64,
    ) -> Result<Value, HostError> {
        if !(1..=MAX_EXTENSION_CALL_TIMEOUT_MS).contains(&timeout_ms) {
            return Err(HostError::Protocol(
                "open-tab command is outside the allowed timeout or task lease".into(),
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
        if matches!(command, TaskOpenTabCommand::Close { .. })
            && !provider
                .capabilities
                .iter()
                .any(|capability| capability == "task_tab_cleanup_v1")
        {
            return Err(HostError::Protocol(
                "task tab cleanup unsupported; update and re-pair".into(),
            ));
        }
        if !provider
            .capabilities
            .iter()
            .any(|capability| capability == CAPABILITY)
        {
            return Err(HostError::Protocol(
                "autonomous_tab_control_unsupported: update and re-pair the browser extension"
                    .into(),
            ));
        }
        let (wire_method, params) = command.wire_request();
        let response = exchange_provider_command(
            &provider,
            wire_method,
            params.as_object().expect("open-tab object").clone(),
            timeout_ms,
        )
        .await?;
        if !std::sync::Arc::ptr_eq(&provider, &self.provider(provider_id).await?) {
            return Err(HostError::Protocol(
                "open-tab control provider was replaced".into(),
            ));
        }
        let result = command.project(&response["result"], provider.pairing.window_id)?;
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
