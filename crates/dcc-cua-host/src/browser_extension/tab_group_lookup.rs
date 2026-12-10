use dcc_cua_browser::tab_groups::{
    MAX_TAB_GROUP_TITLE_CHARS, TabGroupColor, TabGroupTrack, validate_http_url_hint,
};
use serde::Deserialize;
use serde_json::{Value, json};
use url::Url;

use super::{
    BrowserExtensionRegistry, HostError, MAX_EXTENSION_CALL_TIMEOUT_MS, exchange_provider_command,
};
use crate::HostProtocolErrorCode;

const CAPABILITY: &str = "task_tab_group_lookup_v1";
const JS_SAFE_ID: u64 = 9_007_199_254_740_991;

pub fn is_browser_task_group_lookup(method: &str) -> bool {
    matches!(method, "list_tab_groups" | "resolve_tab_in_group")
}

pub fn validate_browser_task_group_lookup(method: &str, params: &Value) -> Result<(), HostError> {
    TaskTabGroupLookup::parse(method, params).map(|_| ())
}

pub fn valid_extension_tab_id(id: u64) -> bool {
    (1..=JS_SAFE_ID).contains(&id)
}

pub(super) enum TaskTabGroupLookup {
    List,
    Resolve {
        group: String,
        url: String,
        origin: String,
    },
}

impl TaskTabGroupLookup {
    pub(super) fn parse(method: &str, params: &Value) -> Result<Self, HostError> {
        let object = params.as_object().ok_or_else(|| {
            HostError::Protocol("tab-group lookup params must be a JSON object".into())
        })?;
        match method {
            "list_tab_groups" if object.is_empty() => Ok(Self::List),
            "resolve_tab_in_group" if object.len() == 2 => {
                let group = object
                    .get("group")
                    .and_then(Value::as_str)
                    .filter(|group| {
                        !group.trim().is_empty()
                            && group.chars().count() <= MAX_TAB_GROUP_TITLE_CHARS
                            && !group.chars().any(char::is_control)
                    })
                    .ok_or_else(|| {
                        HostError::Protocol(
                            "resolve_tab_in_group requires a bounded printable group name or key"
                                .into(),
                        )
                    })?;
                let url = object
                    .get("url_hint")
                    .and_then(Value::as_str)
                    .ok_or_else(|| {
                        HostError::Protocol(
                            "resolve_tab_in_group requires an exact HTTP(S) url_hint".into(),
                        )
                    })?;
                let url = validate_http_url_hint(url)
                    .map_err(|error| HostError::Protocol(error.message))?;
                let origin = Url::parse(&url)
                    .map_err(|_| invalid_response())?
                    .origin()
                    .ascii_serialization();
                Ok(Self::Resolve {
                    group: group.into(),
                    url,
                    origin,
                })
            }
            "list_tab_groups" => Err(HostError::Protocol(
                "list_tab_groups accepts only an empty params object".into(),
            )),
            _ => Err(HostError::Protocol(
                "resolve_tab_in_group accepts only group and url_hint; lookup never creates a tab"
                    .into(),
            )),
        }
    }

    pub(super) fn require_origin(
        &self,
        is_allowed: impl FnOnce(&str) -> bool,
    ) -> Result<(), HostError> {
        if let Self::Resolve { origin, .. } = self
            && !is_allowed(origin)
        {
            return Err(HostError::coded_protocol(
                HostProtocolErrorCode::TaskAuthorizationDenied,
                "tab-group lookup URL is outside the task's allowed_browser_origins",
            ));
        }
        Ok(())
    }

    fn wire_request(&self) -> (&'static str, Value) {
        match self {
            Self::List => ("list_task_tab_groups", json!({})),
            Self::Resolve { group, url, .. } => (
                "resolve_existing_task_tab",
                json!({
                    "group": group, "url_hint": url,
                }),
            ),
        }
    }

    fn project(
        &self,
        result: &Value,
        window_id: u64,
        paired_tab_id: u64,
    ) -> Result<Value, HostError> {
        match self {
            Self::List => {
                let listing: GroupList =
                    serde_json::from_value(result.clone()).map_err(|_| invalid_response())?;
                if listing.window_id != window_id || listing.groups.len() > 128 {
                    return Err(invalid_response());
                }
                Ok(serde_json::to_value(listing).map_err(|_| invalid_response())?)
            }
            Self::Resolve { url, .. } => {
                let mut resolution: ResolvedTab =
                    serde_json::from_value(result.clone()).map_err(|_| invalid_response())?;
                if resolution.window_id != window_id {
                    return Err(invalid_response());
                }
                if let Some(tab_id) = resolution.tab_id {
                    if !valid_extension_tab_id(tab_id)
                        || resolution.group.is_none()
                        || resolution.url.as_deref() != Some(url.as_str())
                    {
                        return Err(invalid_response());
                    }
                    resolution.requires_explicit_pairing = tab_id != paired_tab_id;
                } else {
                    resolution.url = None;
                    resolution.title = None;
                    resolution.requires_explicit_pairing = false;
                }
                Ok(serde_json::to_value(resolution).map_err(|_| invalid_response())?)
            }
        }
    }
}

fn invalid_response() -> HostError {
    HostError::Protocol("invalid paired-window tab-group lookup response".into())
}

#[derive(Deserialize, serde::Serialize)]
struct TaskGroupSummary {
    group_key: String,
    title: String,
    color: TabGroupColor,
    collapsed: bool,
    tab_count: usize,
}

#[derive(Deserialize, serde::Serialize)]
struct GroupList {
    track: TabGroupTrack,
    window_id: u64,
    groups: Vec<TaskGroupSummary>,
    truncated: bool,
}

#[derive(Deserialize, serde::Serialize)]
struct ResolvedTab {
    track: TabGroupTrack,
    window_id: u64,
    group: Option<TaskGroupSummary>,
    tab_id: Option<u64>,
    url: Option<String>,
    title: Option<String>,
    requires_explicit_pairing: bool,
    metadata_unavailable: bool,
}

impl BrowserExtensionRegistry {
    #[allow(clippy::too_many_arguments)]
    pub(super) async fn lookup_task_tab_group(
        &self,
        provider_id: &str,
        expected_process_id: u32,
        expected_window_handle: u64,
        expected_origin: &str,
        owner: &str,
        method: &str,
        lookup: &TaskTabGroupLookup,
        timeout_ms: u64,
    ) -> Result<Value, HostError> {
        if !(1..=MAX_EXTENSION_CALL_TIMEOUT_MS).contains(&timeout_ms) {
            return Err(HostError::Protocol(
                "tab-group lookup is outside the allowed timeout or task lease".into(),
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
            .any(|capability| capability == CAPABILITY)
        {
            return Err(HostError::Protocol(
                "tab_group_lookup_unsupported: update and re-pair the browser extension".into(),
            ));
        }
        let (wire_method, params) = lookup.wire_request();
        let response = exchange_provider_command(
            &provider,
            wire_method,
            params.as_object().expect("lookup object").clone(),
            timeout_ms,
        )
        .await?;
        if !std::sync::Arc::ptr_eq(&provider, &self.provider(provider_id).await?) {
            return Err(HostError::Protocol(
                "tab-group lookup provider was replaced".into(),
            ));
        }
        let result = lookup.project(
            &response["result"],
            provider.pairing.window_id,
            provider.pairing.tab_id,
        )?;
        Ok(json!({
            "type": "browser_extension_result", "provider_id": provider_id,
            "origin": provider.pairing.origin, "method": method, "result": result,
        }))
    }
}

#[cfg(test)]
mod tests;
