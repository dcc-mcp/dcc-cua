//! Structured browser receipts and CDP navigation helpers.

use base64::Engine;
use dcc_cua_core::{ComputerUseError, ComputerUseErrorCode, ComputerUseResult, ComputerUseSession};
use dcc_cua_protocol::MAX_BINARY_FRAME_BYTES;
use serde::{Deserialize, Deserializer};
use serde_json::{Value, json};

use crate::{
    BrowserImage, BrowserNavigateRequest, BrowserResult, BrowserSnapshotRequest, CDP_METHODS,
    MAX_URL_CHARS, invalid,
};

pub(super) fn unverified_tab_activation_receipt(target_id: &str, tab_id: &str) -> BrowserResult {
    BrowserResult {
        value: json!({"isError":true, "structuredContent":{
            "status":"error", "target_id":target_id, "tab_id":tab_id,
            "error_code":"tab_activation_unverified", "activation_state":"unknown",
            "refs_invalidated":true, "blind_retry":false, "fresh_observation_required":true,
            "error":"tab activation could not be verified; take a fresh observation"
        }}),
        images: Vec::new(),
    }
}

impl BrowserResult {
    pub(super) fn from_prepare_value(mut value: Value) -> ComputerUseResult<Self> {
        // Translate SDK guidance at the public adapter boundary, not its tool
        // routing. Binding still requires a separate authorized snapshot call.
        let structured = &value["structuredContent"];
        if value["isError"] != true
            && structured["status"] == "ok"
            && structured["prepared"] == true
            && structured["refusal"].is_null()
            && structured["attachment"]["kind"] == "existing_profile"
            && structured["attachment"]["next_action"] == "get_browser_state"
        {
            value["structuredContent"]["attachment"]["next_action"] = json!("browser_snapshot");
        }
        Self::from_value(value)
    }

    #[must_use]
    pub fn publishes_snapshot_evidence(&self) -> bool {
        structured_content(&self.value).is_ok_and(|structured| {
            structured["status"] == "ok"
                && structured["mode"] == "snapshot"
                && structured["refusal"].is_null()
                && browser_snapshot_id(&self.value).is_some()
        })
    }

    pub(super) fn from_value(mut value: Value) -> ComputerUseResult<Self> {
        let mut images = Vec::new();
        if let Some(content) = value["content"].as_array_mut() {
            for item in content.iter_mut() {
                if item["type"] != "image" {
                    continue;
                }
                let mime_type = item["mimeType"].as_str().unwrap_or("image/png");
                let data = item["data"].as_str().ok_or_else(|| {
                    ComputerUseError::new(
                        ComputerUseErrorCode::BackendUnavailable,
                        "CUA browser image omitted base64 data",
                    )
                })?;
                let data = base64::engine::general_purpose::STANDARD
                    .decode(data)
                    .map_err(|error| {
                        ComputerUseError::new(
                            ComputerUseErrorCode::BackendUnavailable,
                            format!("CUA browser image is not valid base64: {error}"),
                        )
                    })?;
                if data.len() > MAX_BINARY_FRAME_BYTES {
                    return Err(ComputerUseError::new(
                        ComputerUseErrorCode::CaptureFailed,
                        "CUA browser image exceeds the 64 MiB frame limit",
                    ));
                }
                images.push(BrowserImage {
                    mime_type: mime_type.to_owned(),
                    data,
                });
                if let Some(object) = item.as_object_mut() {
                    object.insert("data".into(), Value::Null);
                }
            }
        }
        Ok(Self { value, images })
    }

    pub(super) fn into_public_navigation_receipt(
        self,
        succeeded: bool,
        requested_delivery_mode: &str,
        activated: bool,
        expected_target_id: &str,
        expected_tab_id: &str,
        expected_url: &str,
    ) -> ComputerUseResult<Self> {
        let structured = structured_content(&self.value)?;
        let upstream_receipt_is_minimal = structured["delivery_mode"].is_null();
        if upstream_receipt_is_minimal && succeeded && requested_delivery_mode == "foreground" {
            // A native window activation cannot establish which browser tab is
            // active. The SDK's minimal receipt proves navigation dispatch only.
            return Ok(Self {
                value: json!({
                    "structuredContent": {
                        "status": "error",
                        "target_id": expected_target_id,
                        "tab_id": expected_tab_id,
                        "url": expected_url,
                        "delivery_mode": requested_delivery_mode,
                        "dispatched": true,
                        "activated": false,
                        "activation_state": "unverified",
                        "window_activated": activated,
                        "readback_state": "not_provided",
                        "refs_invalidated": true,
                        "blind_retry": false,
                        "fresh_observation_required": true,
                        "error_code": "foreground_tab_activation_unverified",
                        "error": "browser navigation was dispatched but foreground tab activation was not verified"
                    },
                    "isError": true,
                }),
                images: Vec::new(),
            });
        }
        let mut public = json!({
            "status": structured["status"],
            "target_id": structured["target_id"],
            "tab_id": structured["tab_id"],
            "url": structured["url"],
            "delivery_mode": structured["delivery_mode"].as_str().unwrap_or(requested_delivery_mode),
            "dispatched": structured["dispatched"],
            "activated": structured["activated"],
            "activation_state": structured["activation_state"],
            "readback_state": structured["readback_state"],
            "refs_invalidated": structured["refs_invalidated"],
        });
        if upstream_receipt_is_minimal {
            public["target_id"] = json!(expected_target_id);
            public["tab_id"] = json!(expected_tab_id);
            public["url"] = json!(expected_url);
            public["dispatched"] = json!(true);
            public["activated"] = json!(activated);
            public["activation_state"] = json!(if activated {
                "succeeded"
            } else {
                "not_requested"
            });
            public["readback_state"] = json!("not_provided");
        }
        if structured["dispatch_state"] == "unknown" {
            public["dispatch_state"] = json!("unknown");
            public["blind_retry"] = json!(structured["blind_retry"].as_bool().unwrap_or(false));
            public["fresh_observation_required"] = json!(
                structured["fresh_observation_required"]
                    .as_bool()
                    .unwrap_or(true)
            );
        }
        if succeeded && structured["delivery_mode"] == "foreground" {
            for key in [
                "current_url",
                "title",
                "heading",
                "visibility_state",
                "ready_state",
            ] {
                public[key] = structured[key].clone();
            }
        } else if !succeeded {
            public["error_code"] = structured["error_code"].clone();
            public["error"] = structured["error"].clone();
        }
        Ok(Self {
            value: json!({
                "structuredContent": public,
                "isError": !succeeded,
            }),
            images: Vec::new(),
        })
    }
}

pub(super) fn unknown_navigation_receipt(
    target_id: &str,
    tab_id: &str,
    url: &str,
    delivery_mode: &str,
) -> BrowserResult {
    BrowserResult {
        value: json!({
            "structuredContent": {
                "status": "error",
                "target_id": target_id,
                "tab_id": tab_id,
                "url": url,
                "delivery_mode": delivery_mode,
                "dispatched": null,
                "dispatch_state": "unknown",
                "activated": false,
                "activation_state": "not_started",
                "readback_state": "not_started",
                "refs_invalidated": true,
                "blind_retry": false,
                "fresh_observation_required": true,
                "error_code": "navigation_completion_unknown",
                "error": "browser navigation completion is unknown; refresh browser state before retrying"
            },
            "isError": true
        }),
        images: Vec::new(),
    }
}

impl BrowserResult {
    /// Preserve the SDK's structured failure receipt verbatim inside the
    /// fail-closed navigation envelope so Host publication checks keep exact
    /// dispatch and error evidence without trusting a caller-supplied payload.
    pub(super) fn with_raw_error(mut self, upstream: &Value) -> Self {
        // Copy only the closed public receipt vocabulary; never forward
        // upstream diagnostics or arbitrary fields into a public response.
        let fields = [
            "status",
            "target_id",
            "tab_id",
            "url",
            "delivery_mode",
            "dispatched",
            "dispatch_state",
            "activated",
            "activation_state",
            "readback_state",
            "refs_invalidated",
            "error",
            "error_code",
            "current_url",
            "title",
            "heading",
            "visibility_state",
            "ready_state",
            "blind_retry",
            "fresh_observation_required",
        ];
        let mut structured = serde_json::Map::new();
        for field in fields {
            if let Some(value) = upstream.get(field)
                && !value.is_null()
            {
                structured.insert(field.to_owned(), value.clone());
            }
        }
        let expected = &self.value["structuredContent"];
        for field in ["target_id", "tab_id", "url", "delivery_mode"] {
            if !upstream[field].is_null() {
                structured.insert(field.to_owned(), upstream[field].clone());
            } else {
                structured.insert(field.to_owned(), expected[field].clone());
            }
        }
        self.value = json!({"structuredContent": structured});
        self
    }
}

#[allow(dead_code)]
pub(super) fn navigation_activation_failure_receipt(
    target_id: &str,
    tab_id: &str,
    url: &str,
    delivery_mode: &str,
    activation_error: &ComputerUseError,
) -> BrowserResult {
    BrowserResult {
        value: json!({
            "structuredContent": {
                "status": "error",
                "target_id": target_id,
                "tab_id": tab_id,
                "url": url,
                "delivery_mode": delivery_mode,
                "dispatched": true,
                "activated": false,
                "activation_state": "failed",
                "readback_state": "not_started",
                "refs_invalidated": true,
                "blind_retry": false,
                "fresh_observation_required": true,
                "window_activation_error_code": activation_error.code,
                "error_code": "target_activation_failed",
                "error": "foreground target activation failed"
            },
            "isError": true
        }),
        images: Vec::new(),
    }
}

pub(super) fn default_snapshot_format() -> String {
    "semantic_v2".into()
}

pub(super) fn structured_content(value: &Value) -> ComputerUseResult<&Value> {
    value["structuredContent"]
        .as_object()
        .map(|_| &value["structuredContent"])
        .ok_or_else(|| {
            ComputerUseError::new(
                ComputerUseErrorCode::BackendUnavailable,
                "CUA browser tool omitted structuredContent",
            )
        })
}

pub(super) fn browser_snapshot_id(value: &Value) -> Option<String> {
    value["structuredContent"]["snapshot_id"]
        .as_str()
        .or_else(|| value["structuredContent"]["snapshot"]["id"].as_str())
        .map(ToOwned::to_owned)
}

pub(super) fn deserialize_optional_nonnull_string<'de, D>(
    deserializer: D,
) -> Result<Option<String>, D::Error>
where
    D: Deserializer<'de>,
{
    match Value::deserialize(deserializer)? {
        Value::String(value) => Ok(Some(value)),
        _ => Err(serde::de::Error::custom(
            "scope_ancestor_role must be a string when present",
        )),
    }
}

pub(super) fn browser_snapshot_args(request: &BrowserSnapshotRequest) -> ComputerUseResult<Value> {
    validate_ancestor_scope_request(request)?;
    // Driver 0.85.0's get_browser_state accepts only pid/window_id/refresh_target_id;
    // public snapshot_format and scope filters are applied by the DCC bridge.
    Ok(json!({}))
}

pub(super) fn validate_ancestor_scope_request(
    request: &BrowserSnapshotRequest,
) -> ComputerUseResult<()> {
    let Some(role) = request.scope_ancestor_role.as_deref() else {
        return Ok(());
    };
    if request.snapshot_format != "semantic_v2" {
        return Err(invalid(
            "scope_ancestor_role requires snapshot_format semantic_v2",
        ));
    }
    if request.target_id.as_deref().is_none_or(str::is_empty)
        || request.tab_id.as_deref().is_none_or(str::is_empty)
    {
        return Err(invalid(
            "scope_ancestor_role requires both target_id and tab_id",
        ));
    }
    if request.scope_ref.as_deref().is_none_or(str::is_empty) || request.query.is_none() {
        return Err(invalid(
            "scope_ancestor_role requires both scope_ref and query",
        ));
    }
    if request.continuation.is_some() {
        return Err(invalid(
            "scope_ancestor_role cannot be combined with continuation",
        ));
    }
    if role.is_empty()
        || role.len() > 128
        || !role.is_ascii()
        || !role.as_bytes()[0].is_ascii_alphabetic()
        || !role
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'))
    {
        return Err(invalid(
            "scope_ancestor_role must be an ASCII accessibility role of 1 to 128 bytes",
        ));
    }
    Ok(())
}

pub(super) fn browser_result_is_structured_refusal(value: &Value) -> ComputerUseResult<bool> {
    let structured = structured_content(value)?;
    Ok(structured["status"] == "refused" || !structured["refusal"].is_null())
}

pub(super) fn validate_url(url: &str) -> ComputerUseResult<()> {
    if url.chars().count() > MAX_URL_CHARS {
        return Err(invalid("browser URL exceeds the 4096-character limit"));
    }
    let lower = url.to_ascii_lowercase();
    if !(lower.starts_with("http://")
        || lower.starts_with("https://")
        || lower.starts_with("about:"))
    {
        return Err(invalid(
            "browser_navigate accepts only http, https, and about URLs",
        ));
    }
    Ok(())
}

pub(super) async fn cdp_call(
    native: &mut ComputerUseSession,
    target_id: &str,
    tab_id: &str,
    method: &str,
    params: Value,
    foreground: bool,
) -> ComputerUseResult<BrowserResult> {
    if !CDP_METHODS.contains(&method) {
        return Err(invalid("unsupported CDP method"));
    }
    let args = json!({
        "target_id": target_id,
        "tab_id": tab_id,
        "method": method,
        "params": params,
        "delivery_mode": if foreground { "foreground" } else { "background" },
    });
    BrowserResult::from_value(native.call_browser_tool("browser_cdp", args).await?)
}

pub(super) fn cdp_structured(result: &BrowserResult) -> ComputerUseResult<&Value> {
    let structured = structured_content(&result.value)?;
    if result.value["isError"] == true || structured["status"] != "ok" {
        return Err(ComputerUseError::new(
            ComputerUseErrorCode::BrowserRefused,
            "browser CDP command was refused",
        ));
    }
    Ok(&structured["result"])
}

pub(super) fn validate_navigate_request(request: &BrowserNavigateRequest) -> ComputerUseResult<()> {
    validate_url(&request.url)?;
    if !matches!(
        request.delivery_mode.as_deref(),
        None | Some("background" | "foreground")
    ) {
        return Err(invalid(
            "browser_navigate delivery_mode must be background or foreground",
        ));
    }
    Ok(())
}

pub(super) fn validate_foreground_navigation_readback(
    value: &Value,
    expected_target_id: &str,
    expected_tab_id: &str,
) -> ComputerUseResult<()> {
    let structured = structured_content(value)?;
    let exact_identity = structured["status"] == "ok"
        && structured["delivery_mode"] == "foreground"
        && structured["activated"] == true
        && structured["target_id"].as_str() == Some(expected_target_id)
        && structured["tab_id"].as_str() == Some(expected_tab_id);
    let exact_readback = structured["visibility_state"] == "visible"
        && matches!(
            structured["ready_state"].as_str(),
            Some("interactive" | "complete")
        )
        && structured["current_url"].as_str().is_some_and(|value| {
            value.starts_with("http://")
                || value.starts_with("https://")
                || value.starts_with("about:")
        })
        && structured["title"].as_str().is_some()
        && structured["heading"].as_str().is_some();
    if !exact_identity || !exact_readback {
        return Err(ComputerUseError::new(
            ComputerUseErrorCode::BackendUnavailable,
            "foreground browser navigation omitted exact activated-tab readback",
        ));
    }
    Ok(())
}

pub(super) fn navigation_response_is_success(
    value: &Value,
    expected_target_id: &str,
    expected_tab_id: &str,
    expected_url: &str,
    expected_delivery_mode: &str,
) -> ComputerUseResult<bool> {
    let structured = structured_content(value)?;
    let exact_identity = structured["target_id"].as_str() == Some(expected_target_id)
        && structured["tab_id"].as_str() == Some(expected_tab_id)
        && structured["url"].as_str() == Some(expected_url);
    if !exact_identity {
        return Err(ComputerUseError::new(
            ComputerUseErrorCode::BackendUnavailable,
            "browser navigation receipt returned inconsistent target, tab, URL, or delivery mode",
        ));
    }
    if structured["delivery_mode"].is_null()
        && structured["dispatched"].is_null()
        && structured["activation_state"].is_null()
        && structured["readback_state"].is_null()
    {
        if structured["status"] == "ok" && structured["refs_invalidated"] == true {
            return Ok(true);
        }
        return Err(ComputerUseError::new(
            ComputerUseErrorCode::BackendUnavailable,
            "browser navigation returned a malformed minimal SDK receipt",
        ));
    }
    if structured["delivery_mode"].as_str() != Some(expected_delivery_mode) {
        return Err(ComputerUseError::new(
            ComputerUseErrorCode::BackendUnavailable,
            "browser navigation receipt returned inconsistent target, tab, URL, or delivery mode",
        ));
    }
    if structured.get("dispatch_state").is_some()
        && (structured["status"] != "error"
            || structured["error_code"] != "navigation_completion_unknown")
    {
        return Err(ComputerUseError::new(
            ComputerUseErrorCode::BackendUnavailable,
            "browser navigation returned inconsistent dispatch evidence",
        ));
    }
    match structured["status"].as_str() {
        Some("ok") => {
            let foreground = expected_delivery_mode == "foreground";
            if structured["dispatched"] != true
                || structured["refs_invalidated"] != true
                || structured["activated"] != foreground
            {
                return Err(ComputerUseError::new(
                    ComputerUseErrorCode::BackendUnavailable,
                    "successful browser navigation receipt omitted completion evidence",
                ));
            }
            if foreground {
                validate_foreground_navigation_readback(
                    value,
                    expected_target_id,
                    expected_tab_id,
                )?;
                if structured["activation_state"] != "succeeded"
                    || structured["readback_state"] != "succeeded"
                {
                    return Err(ComputerUseError::new(
                        ComputerUseErrorCode::BackendUnavailable,
                        "successful foreground navigation receipt omitted completion states",
                    ));
                }
            } else if structured["activation_state"] != "not_requested"
                || structured["readback_state"] != "not_requested"
            {
                return Err(ComputerUseError::new(
                    ComputerUseErrorCode::BackendUnavailable,
                    "successful background navigation receipt claimed foreground completion",
                ));
            }
            Ok(true)
        }
        Some("error") => {
            // An untyped CDP failure can follow a delivered mutation whose
            // reply was lost. Accept only the SDK's exact redacted unknown
            // receipt, never manufacture a false "not dispatched" result.
            if structured["error_code"] == "navigation_completion_unknown" {
                let valid_unknown = structured.get("dispatched") == Some(&Value::Null)
                    && structured["dispatch_state"] == "unknown"
                    && structured["refs_invalidated"] == true
                    && structured["activated"] == false
                    && structured["activation_state"] == "not_started"
                    && structured["readback_state"] == "not_started"
                    && structured["error"]
                        == "browser navigation completion is unknown; refresh browser state before retrying";
                if valid_unknown {
                    return Ok(false);
                }
                return Err(ComputerUseError::new(
                    ComputerUseErrorCode::BackendUnavailable,
                    "browser navigation returned a malformed unknown completion receipt",
                ));
            }
            let dispatched = structured["dispatched"].as_bool().ok_or_else(|| {
                ComputerUseError::new(
                    ComputerUseErrorCode::BackendUnavailable,
                    "failed browser navigation receipt omitted dispatch state",
                )
            })?;
            let activation_state = structured["activation_state"].as_str();
            let readback_state = structured["readback_state"].as_str();
            let error_code = structured["error_code"].as_str();
            let stable_error = structured["error"].as_str();
            let refs_match_dispatch = structured["refs_invalidated"].as_bool() == Some(dispatched);
            let activated_matches_state = structured["activated"].as_bool()
                == activation_state.map(|state| state == "succeeded");
            let stable_failure = matches!(
                (
                    expected_delivery_mode,
                    dispatched,
                    activation_state,
                    readback_state,
                    error_code,
                    stable_error,
                ),
                (
                    "foreground" | "background",
                    false,
                    Some("not_started"),
                    Some("not_started"),
                    Some("navigation_dispatch_failed"),
                    Some("browser navigation dispatch failed"),
                ) | (
                    "foreground" | "background",
                    true,
                    Some("not_started"),
                    Some("not_started"),
                    Some("navigation_rejected"),
                    Some("browser navigation was rejected"),
                ) | (
                    "foreground",
                    true,
                    Some("failed"),
                    Some("not_started"),
                    Some("target_activation_failed"),
                    Some("foreground target activation failed"),
                ) | (
                    "foreground",
                    true,
                    Some("succeeded"),
                    Some("failed"),
                    Some("navigation_identity_missing"),
                    Some("browser navigation did not return a frame identity"),
                ) | (
                    "foreground",
                    true,
                    Some("succeeded"),
                    Some("stale_document"),
                    Some("navigation_commit_not_observed"),
                    Some("foreground readback did not reach the dispatched navigation"),
                ) | (
                    "foreground",
                    true,
                    Some("succeeded"),
                    Some("failed"),
                    Some("foreground_readback_failed"),
                    Some("foreground browser readback failed"),
                ) | (
                    "foreground",
                    true,
                    Some("succeeded"),
                    Some("timeout"),
                    Some("foreground_readback_timeout"),
                    Some("foreground browser readback timed out"),
                ) | (
                    "foreground",
                    true,
                    Some("succeeded"),
                    Some("succeeded"),
                    Some("target_drift_after_navigation"),
                    Some("browser target identity changed after navigation"),
                )
            );
            if !refs_match_dispatch || !activated_matches_state || !stable_failure {
                return Err(ComputerUseError::new(
                    ComputerUseErrorCode::BackendUnavailable,
                    "browser navigation returned a malformed partial failure receipt",
                ));
            }
            Ok(false)
        }
        _ => Err(ComputerUseError::new(
            ComputerUseErrorCode::BackendUnavailable,
            "browser navigation receipt omitted a deterministic status",
        )),
    }
}
