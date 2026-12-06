//! Typed browser operations built on CUA's exact native-window binding.
//!
//! This crate deliberately owns browser target/tab/ref state. The generic CUA
//! core remains responsible for native-window scope and the allow-listed CUA
//! tool boundary; Host only transports these requests.

use base64::Engine;
use dcc_cua_core::{ComputerUseError, ComputerUseErrorCode, ComputerUseResult, ComputerUseSession};
use dcc_cua_protocol::{
    MAX_BINARY_FRAME_BYTES, validate_absolute_local_path, validate_secret_handle,
};
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::io::Read;
use std::path::{Component, Path, PathBuf};
use url::Url;

pub mod cdp;
mod prepare_recovery;
pub mod tab_groups;

const MAX_URL_CHARS: usize = 4_096;
const MAX_TEXT_CHARS: usize = 4_096;
const MAX_UPLOAD_FILES: usize = 32;
/// Leading bytes inspected to identify a stored download's media type by magic
/// number. Bounds enrichment work regardless of the artifact's total size.
const DOWNLOAD_MAGIC_SNIFF_BYTES: usize = 8_192;

#[derive(Debug)]
pub struct BrowserResult {
    pub value: Value,
    pub images: Vec<BrowserImage>,
}

#[derive(Debug)]
pub struct BrowserImage {
    pub mime_type: String,
    pub data: Vec<u8>,
}

#[derive(Debug, Default)]
pub struct BrowserSession {
    target_id: Option<String>,
    mutation_allowed: bool,
    latest_snapshot_id: Option<String>,
    latest_tab_id: Option<String>,
    latest_origin: Option<String>,
    pending_ancestor_continuation: Option<PendingAncestorContinuation>,
}

#[derive(Clone, Debug)]
struct PendingAncestorContinuation {
    token: String,
    target_id: String,
    tab_id: String,
    snapshot_id: String,
    anchor: Value,
}

#[derive(Clone, Debug)]
enum AncestorScopeExpectation {
    Initial {
        requested_ref: String,
        role: String,
        target_id: String,
        tab_id: String,
    },
    Continuation(PendingAncestorContinuation),
    UntrackedContinuation {
        target_id: String,
        tab_id: String,
    },
}

#[derive(Debug)]
struct ValidatedAncestorScope {
    snapshot_id: String,
    anchor: Value,
    continuation: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct BrowserSnapshotRequest {
    #[serde(default)]
    pub target_id: Option<String>,
    #[serde(default)]
    pub tab_id: Option<String>,
    #[serde(default = "default_snapshot_format")]
    pub snapshot_format: String,
    #[serde(default)]
    pub scope_ref: Option<String>,
    #[serde(default, deserialize_with = "deserialize_optional_nonnull_string")]
    pub scope_ancestor_role: Option<String>,
    #[serde(default)]
    pub query: Option<String>,
    #[serde(default)]
    pub continuation: Option<String>,
    #[serde(default)]
    pub include_screenshot: bool,
}

#[derive(Debug, Deserialize)]
pub struct BrowserPrepareRequest {
    #[serde(default)]
    pub approval_token: Option<String>,
    #[serde(default)]
    pub allow_launch: bool,
    #[serde(default)]
    pub profile: Option<Value>,
    #[serde(default)]
    pub strategy: Option<Value>,
    #[serde(default)]
    pub delivery_mode: Option<String>,
}

impl BrowserPrepareRequest {
    fn into_driver_args(self) -> ComputerUseResult<Value> {
        let delivery_mode = self.delivery_mode.as_deref().unwrap_or("background");
        if !matches!(delivery_mode, "background" | "foreground") {
            return Err(invalid(
                "browser preparation delivery_mode must be background or foreground",
            ));
        }
        if self
            .approval_token
            .as_deref()
            .is_some_and(|value| value.chars().count() > MAX_TEXT_CHARS)
        {
            return Err(invalid(
                "browser approval_token exceeds the 4096-character limit",
            ));
        }
        let mut args = json!({"allow_launch": self.allow_launch, "delivery_mode": delivery_mode});
        if let Some(value) = self.approval_token {
            args["approval_token"] = json!(value);
        }
        if let Some(value) = self.profile {
            args["profile"] = value;
        }
        if let Some(value) = self.strategy {
            args["strategy"] = value;
        }
        Ok(args)
    }
}

#[derive(Debug, Deserialize)]
pub struct BrowserNavigateRequest {
    pub target_id: String,
    pub tab_id: String,
    pub url: String,
    #[serde(default)]
    pub delivery_mode: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct BrowserActivateTabRequest {
    pub target_id: String,
    pub tab_id: String,
    pub snapshot_id: String,
}

#[derive(Debug, Deserialize)]
pub struct BrowserClickRequest {
    pub target_id: String,
    pub tab_id: String,
    pub snapshot_id: String,
    #[serde(rename = "ref", default)]
    pub element_ref: Option<String>,
    #[serde(default)]
    pub x: Option<f64>,
    #[serde(default)]
    pub y: Option<f64>,
    #[serde(default)]
    pub input_route: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct BrowserTypeRequest {
    pub target_id: String,
    pub tab_id: String,
    pub snapshot_id: String,
    #[serde(rename = "ref")]
    pub element_ref: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub secret_handle: Option<String>,
    #[serde(default)]
    pub mode: Option<String>,
    #[serde(default)]
    pub replace: bool,
}

pub struct ResolvedBrowserTypeRequest {
    target_id: String,
    tab_id: String,
    snapshot_id: String,
    element_ref: String,
    text: String,
    mode: Option<String>,
    replace: bool,
}

impl std::fmt::Debug for ResolvedBrowserTypeRequest {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("ResolvedBrowserTypeRequest")
            .field("target_id", &self.target_id)
            .field("tab_id", &self.tab_id)
            .field("snapshot_id", &self.snapshot_id)
            .field("element_ref", &self.element_ref)
            .field("text", &"[REDACTED]")
            .field("mode", &self.mode)
            .field("replace", &self.replace)
            .finish()
    }
}

impl BrowserTypeRequest {
    pub fn validate_source(&self) -> ComputerUseResult<()> {
        match (&self.text, &self.secret_handle) {
            (Some(text), None) => {
                if text.chars().count() > MAX_TEXT_CHARS {
                    return Err(invalid(
                        "browser_type text exceeds the 4096-character limit",
                    ));
                }
            }
            (None, Some(handle)) => {
                validate_secret_handle(handle)
                    .map_err(|_| invalid("browser_type secret_handle is invalid"))?;
            }
            (Some(_), Some(_)) => {
                return Err(invalid(
                    "browser_type text and secret_handle are mutually exclusive",
                ));
            }
            (None, None) => {
                return Err(invalid(
                    "browser_type requires exactly one of text or secret_handle",
                ));
            }
        }
        Ok(())
    }

    #[must_use]
    pub fn secret_handle(&self) -> Option<&str> {
        self.secret_handle.as_deref()
    }

    #[must_use]
    pub fn snapshot_id(&self) -> &str {
        &self.snapshot_id
    }

    #[must_use]
    pub fn tab_id(&self) -> &str {
        &self.tab_id
    }

    pub fn resolve(
        self,
        resolved_secret: Option<&str>,
    ) -> ComputerUseResult<ResolvedBrowserTypeRequest> {
        self.validate_source()?;
        let text = match (self.text, self.secret_handle, resolved_secret) {
            (Some(text), None, None) => text,
            (None, Some(handle), Some(secret)) => {
                debug_assert!(validate_secret_handle(&handle).is_ok());
                secret.to_owned()
            }
            (Some(_), Some(_), _) | (None, None, _) => unreachable!("source was validated"),
            (Some(_), None, Some(_)) | (None, Some(_), None) => {
                return Err(invalid(
                    "browser_type secret resolution does not match its input",
                ));
            }
        };
        if text.chars().count() > MAX_TEXT_CHARS {
            return Err(invalid(
                "browser_type text exceeds the 4096-character limit",
            ));
        }
        Ok(ResolvedBrowserTypeRequest {
            target_id: self.target_id,
            tab_id: self.tab_id,
            snapshot_id: self.snapshot_id,
            element_ref: self.element_ref,
            text,
            mode: self.mode,
            replace: self.replace,
        })
    }
}

#[derive(Debug, Deserialize)]
pub struct BrowserPointerRequest {
    pub target_id: String,
    pub tab_id: String,
    pub snapshot_id: String,
    #[serde(rename = "ref", default)]
    pub element_ref: Option<String>,
    #[serde(rename = "destination_ref", default)]
    pub destination_ref: Option<String>,
    pub action: String,
    #[serde(default)]
    pub input_route: Option<String>,
    #[serde(default)]
    pub delta_x: Option<f64>,
    #[serde(default)]
    pub delta_y: Option<f64>,
    #[serde(default)]
    pub x: Option<f64>,
    #[serde(default)]
    pub y: Option<f64>,
}

#[derive(Debug, Deserialize)]
pub struct BrowserSetInputFilesRequest {
    pub target_id: String,
    pub tab_id: String,
    pub snapshot_id: String,
    #[serde(rename = "ref")]
    pub element_ref: String,
    pub files: Vec<String>,
}

#[derive(Debug, Deserialize)]
pub struct BrowserDownloadRequest {
    pub target_id: String,
    pub tab_id: String,
    pub snapshot_id: String,
    #[serde(rename = "ref")]
    pub element_ref: String,
    pub destination_root: String,
}

#[derive(Debug, Deserialize)]
pub struct BrowserDialogRequest {
    pub target_id: String,
    pub tab_id: String,
    pub action: String,
    #[serde(default)]
    pub dialog_id: Option<String>,
    #[serde(default)]
    pub prompt_text: Option<String>,
    #[serde(default)]
    pub delivery_mode: Option<String>,
}

impl BrowserSession {
    /// Install an exact target retained by a constructor-owned task authorization.
    pub fn bind_authorized_exact_target(&mut self, target_id: &str) -> ComputerUseResult<()> {
        if target_id.is_empty()
            || target_id != target_id.trim()
            || target_id.chars().count() > 256
            || target_id.chars().any(char::is_control)
        {
            return Err(invalid("authorized browser target_id is invalid"));
        }
        if self
            .target_id
            .as_deref()
            .is_some_and(|bound| bound != target_id)
        {
            return Err(ComputerUseError::new(
                ComputerUseErrorCode::StaleObservation,
                "authorized browser target does not match the existing Host binding",
            ));
        }
        self.target_id = Some(target_id.to_owned());
        self.mutation_allowed = true;
        self.clear_snapshot();
        Ok(())
    }

    #[must_use]
    pub fn target_id(&self) -> Option<&str> {
        self.target_id.as_deref()
    }

    #[must_use]
    pub fn latest_tab_id(&self) -> Option<&str> {
        self.latest_tab_id.as_deref()
    }

    #[must_use]
    pub fn latest_snapshot_id(&self) -> Option<&str> {
        self.latest_snapshot_id.as_deref()
    }

    /// Preserve the exact browser binding but fence coordinates from an old viewport.
    pub fn invalidate_snapshot(&mut self) {
        self.clear_snapshot();
    }

    pub async fn prepare(
        &mut self,
        native: &mut ComputerUseSession,
        request: BrowserPrepareRequest,
    ) -> ComputerUseResult<BrowserResult> {
        let args = request.into_driver_args()?;
        let existing_profile = args["strategy"]["kind"] == "existing_profile";
        self.begin_snapshot_sensitive_native_attempt();
        let mut result = BrowserResult::from_prepare_value(
            native.call_browser_tool("browser_prepare", args).await?,
        )?;
        prepare_recovery::annotate(
            &mut result.value,
            existing_profile,
            native.target().as_ref(),
        );
        Ok(result)
    }

    pub async fn snapshot(
        &mut self,
        native: &mut ComputerUseSession,
        request: BrowserSnapshotRequest,
    ) -> ComputerUseResult<BrowserResult> {
        if request.snapshot_format != "dom_refs_v1" && request.snapshot_format != "semantic_v2" {
            return Err(invalid(
                "snapshot_format must be dom_refs_v1 or semantic_v2",
            ));
        }
        let mut args = browser_snapshot_args(&request)?;
        let expected_ancestor_scope = self.ancestor_scope_expectation(&request)?;
        match request.target_id {
            None => {
                if request.tab_id.is_some() {
                    return Err(invalid("tab_id requires target_id"));
                }
                self.begin_snapshot_sensitive_native_attempt();
                let result = BrowserResult::from_value(
                    native.call_browser_tool("get_browser_state", args).await?,
                )?;
                let validated = validate_ancestor_scope_response(
                    &result.value,
                    expected_ancestor_scope.as_ref(),
                )?;
                if validated.is_some() {
                    return Err(ComputerUseError::new(
                        ComputerUseErrorCode::BackendUnavailable,
                        "CUA ancestor-scoped snapshot omitted its exact target and tab",
                    ));
                }
                self.store_binding(&result.value)?;
                Ok(result)
            }
            Some(target_id) => {
                self.require_bound_target(&target_id)?;
                let tab_id = request
                    .tab_id
                    .ok_or_else(|| invalid("tab_id is required for browser snapshot mode"))?;
                if tab_id.trim().is_empty() {
                    return Err(invalid("tab_id must not be empty"));
                }
                args["target_id"] = json!(target_id);
                args["tab_id"] = json!(tab_id);
                self.begin_snapshot_sensitive_native_attempt();
                let result = BrowserResult::from_value(
                    native.call_browser_tool("get_browser_state", args).await?,
                )?;
                if browser_result_is_structured_refusal(&result.value)? {
                    return Ok(result);
                }
                let validated = validate_ancestor_scope_response(
                    &result.value,
                    expected_ancestor_scope.as_ref(),
                )?;
                self.latest_snapshot_id = validated
                    .as_ref()
                    .map(|scope| scope.snapshot_id.clone())
                    .or_else(|| browser_snapshot_id(&result.value));
                self.latest_tab_id = Some(tab_id.clone());
                self.latest_origin = browser_snapshot_origin(&result.value, &tab_id);
                self.pending_ancestor_continuation = validated.and_then(|scope| {
                    scope.continuation.map(|token| PendingAncestorContinuation {
                        token,
                        target_id: target_id.clone(),
                        tab_id: tab_id.clone(),
                        snapshot_id: scope.snapshot_id,
                        anchor: scope.anchor,
                    })
                });
                Ok(result)
            }
        }
    }

    pub async fn navigate(
        &mut self,
        native: &mut ComputerUseSession,
        request: BrowserNavigateRequest,
    ) -> ComputerUseResult<BrowserResult> {
        self.require_exact_target(&request.target_id)?;
        validate_navigate_request(&request)?;
        let delivery_mode = request.delivery_mode.as_deref().unwrap_or("background");
        self.begin_snapshot_sensitive_native_attempt();
        let result = match native
            .call_browser_tool(
                "browser_navigate",
                json!({
                    "target_id": request.target_id,
                    "tab_id": request.tab_id,
                    "url": request.url,
                }),
            )
            .await
        {
            Ok(value) => BrowserResult::from_value(value)?,
            Err(error) if error.code == ComputerUseErrorCode::CompletionUnknown => {
                return Ok(unknown_navigation_receipt(
                    &request.target_id,
                    &request.tab_id,
                    &request.url,
                    delivery_mode,
                ));
            }
            Err(error) => return Err(error),
        };
        if result.value["isError"] == true && result.value["structuredContent"].is_null() {
            return Ok(unknown_navigation_receipt(
                &request.target_id,
                &request.tab_id,
                &request.url,
                delivery_mode,
            ));
        }
        let upstream_receipt_is_minimal = result.value["structuredContent"]["delivery_mode"]
            .is_null()
            && result.value["structuredContent"]["dispatched"].is_null()
            && result.value["structuredContent"]["activation_state"].is_null()
            && result.value["structuredContent"]["readback_state"].is_null();
        let succeeded = navigation_response_is_success(
            &result.value,
            &request.target_id,
            &request.tab_id,
            &request.url,
            delivery_mode,
        )?;
        let activated = if upstream_receipt_is_minimal && succeeded && delivery_mode == "foreground"
        {
            match native.activate().await {
                Ok(_) => true,
                Err(error) => {
                    return Ok(navigation_activation_failure_receipt(
                        &request.target_id,
                        &request.tab_id,
                        &request.url,
                        delivery_mode,
                        &error,
                    ));
                }
            }
        } else {
            false
        };
        result.into_public_navigation_receipt(
            succeeded,
            delivery_mode,
            activated,
            &request.target_id,
            &request.tab_id,
            &request.url,
        )
    }

    /// Select an exact tab without navigating or changing its document.
    pub async fn activate_tab(
        &mut self,
        native: &mut ComputerUseSession,
        request: BrowserActivateTabRequest,
    ) -> ComputerUseResult<BrowserResult> {
        self.require_mutation_target(&request.target_id, &request.tab_id, &request.snapshot_id)?;
        let before = native.window_state().await?;
        if before["foreground"] != true || before["visible"] != true || before["minimized"] != false
        {
            return Err(ComputerUseError::new(
                ComputerUseErrorCode::ForegroundActivationRefused,
                "restore and activate the exact browser window, then take a fresh snapshot",
            ));
        }
        self.begin_snapshot_sensitive_native_attempt();
        let value = native.call_browser_tool("browser_activate_tab", json!({
            "target_id":request.target_id, "tab_id":request.tab_id, "snapshot_id":request.snapshot_id
        })).await?;
        let result = BrowserResult::from_value(value)?;
        let structured = structured_content(&result.value)?;
        if structured["target_id"] != request.target_id || structured["tab_id"] != request.tab_id {
            return Err(ComputerUseError::new(
                ComputerUseErrorCode::BackendUnavailable,
                "browser activation returned an inconsistent target or tab",
            ));
        }
        if structured["status"] == "error"
            && structured["error_code"] == "tab_activation_unverified"
            && result.value["isError"] == true
            && structured["refs_invalidated"] == true
            && structured["blind_retry"] == false
            && structured["fresh_observation_required"] == true
        {
            return Ok(result);
        }
        if result.value["isError"] == true
            || structured["status"] != "ok"
            || structured["activated"] != true
            || structured["visibility_state"] != "visible"
            || structured["refs_invalidated"] != true
            || structured["fresh_observation_required"] != true
        {
            return Err(ComputerUseError::new(
                ComputerUseErrorCode::BackendUnavailable,
                "browser activation omitted exact-tab visibility evidence",
            ));
        }
        let after = match native.window_state().await {
            Ok(after) => after,
            Err(_) => {
                return Ok(unverified_tab_activation_receipt(
                    &request.target_id,
                    &request.tab_id,
                ));
            }
        };
        if after["process_id"] != before["process_id"]
            || after["window_handle"] != before["window_handle"]
            || after["foreground"] != true
            || after["visible"] != true
            || after["minimized"] != false
        {
            return Ok(unverified_tab_activation_receipt(
                &request.target_id,
                &request.tab_id,
            ));
        }
        Ok(result)
    }

    pub async fn click(
        &mut self,
        native: &mut ComputerUseSession,
        request: BrowserClickRequest,
    ) -> ComputerUseResult<BrowserResult> {
        self.require_mutation_target(&request.target_id, &request.tab_id, &request.snapshot_id)?;
        let route = validate_route(request.input_route.as_deref())?;
        if request.element_ref.is_none() && request.x.is_none() {
            return Err(invalid("browser_click requires ref or x/y coordinates"));
        }
        if request.x.is_some() != request.y.is_some() {
            return Err(invalid("browser_click coordinates require both x and y"));
        }
        if route == "dom_event" && request.element_ref.is_none() {
            return Err(invalid("dom_event browser_click requires ref"));
        }
        let mut args = json!({
            "target_id": request.target_id,
            "tab_id": request.tab_id,
            "input_route": route,
        });
        if let Some(value) = request.element_ref {
            args["ref"] = json!(value);
        }
        if let Some(value) = request.x {
            args["x"] = json!(value);
            args["y"] = json!(request.y.expect("x/y pair validated"));
        }
        self.begin_snapshot_sensitive_native_attempt();
        let result =
            BrowserResult::from_value(native.call_browser_tool("browser_click", args).await?)?;
        Ok(result)
    }

    pub async fn type_text(
        &mut self,
        native: &mut ComputerUseSession,
        request: ResolvedBrowserTypeRequest,
    ) -> ComputerUseResult<BrowserResult> {
        self.require_mutation_target(&request.target_id, &request.tab_id, &request.snapshot_id)?;
        if request.element_ref.trim().is_empty() {
            return Err(invalid("browser_type ref must not be empty"));
        }
        let mode = request.mode.as_deref().unwrap_or("insert_text");
        if mode != "insert_text" && mode != "keystrokes" {
            return Err(invalid(
                "browser_type mode must be insert_text or keystrokes",
            ));
        }
        self.begin_snapshot_sensitive_native_attempt();
        let result = BrowserResult::from_value(
            native
                .call_browser_tool(
                    "browser_type",
                    json!({
                        "target_id": request.target_id,
                        "tab_id": request.tab_id,
                        "ref": request.element_ref,
                        "text": request.text,
                        "mode": mode,
                        "replace": request.replace,
                    }),
                )
                .await?,
        )?;
        Ok(result)
    }

    pub fn validate_type_request(&self, request: &BrowserTypeRequest) -> ComputerUseResult<()> {
        request.validate_source()?;
        self.require_mutation_target(&request.target_id, &request.tab_id, &request.snapshot_id)?;
        if request.element_ref.trim().is_empty() {
            return Err(invalid("browser_type ref must not be empty"));
        }
        let mode = request.mode.as_deref().unwrap_or("insert_text");
        if mode != "insert_text" && mode != "keystrokes" {
            return Err(invalid(
                "browser_type mode must be insert_text or keystrokes",
            ));
        }
        Ok(())
    }

    pub async fn pointer(
        &mut self,
        native: &mut ComputerUseSession,
        request: BrowserPointerRequest,
    ) -> ComputerUseResult<BrowserResult> {
        self.require_mutation_target(&request.target_id, &request.tab_id, &request.snapshot_id)?;
        if !matches!(
            request.action.as_str(),
            "hover" | "right_click" | "double_click" | "scroll" | "drag"
        ) {
            return Err(invalid("unsupported browser_pointer action"));
        }
        let route = validate_route(request.input_route.as_deref())?;
        if route == "dom_event" && request.element_ref.is_none() {
            return Err(invalid("dom_event browser_pointer requires ref"));
        }
        if request.action == "drag" && request.destination_ref.is_none() {
            return Err(invalid("browser drag requires destination_ref"));
        }
        let mut args = json!({
            "target_id": request.target_id,
            "tab_id": request.tab_id,
            "action": request.action,
            "input_route": route,
        });
        if let Some(value) = request.element_ref {
            args["ref"] = json!(value);
        }
        if let Some(value) = request.destination_ref {
            args["destination_ref"] = json!(value);
        }
        for (key, value) in [
            ("delta_x", request.delta_x),
            ("delta_y", request.delta_y),
            ("x", request.x),
            ("y", request.y),
        ] {
            if let Some(value) = value {
                args[key] = json!(value);
            }
        }
        self.begin_snapshot_sensitive_native_attempt();
        let result =
            BrowserResult::from_value(native.call_browser_tool("browser_pointer", args).await?)?;
        Ok(result)
    }

    pub async fn set_input_files(
        &mut self,
        native: &mut ComputerUseSession,
        request: BrowserSetInputFilesRequest,
    ) -> ComputerUseResult<BrowserResult> {
        self.require_mutation_target(&request.target_id, &request.tab_id, &request.snapshot_id)?;
        validate_ref(&request.element_ref, "browser_set_input_files ref")?;
        let files = validate_upload_paths(&request.files)?;
        self.begin_snapshot_sensitive_native_attempt();
        let result = BrowserResult::from_value(
            native
                .call_browser_tool(
                    "browser_set_input_files",
                    json!({
                        "target_id": request.target_id,
                        "tab_id": request.tab_id,
                        "ref": request.element_ref,
                        "files": files,
                    }),
                )
                .await?,
        )?;
        Ok(result)
    }

    pub async fn download(
        &mut self,
        native: &mut ComputerUseSession,
        request: BrowserDownloadRequest,
    ) -> ComputerUseResult<BrowserResult> {
        self.require_mutation_target(&request.target_id, &request.tab_id, &request.snapshot_id)?;
        validate_ref(&request.element_ref, "browser_download ref")?;
        let destination_root = validate_destination_root(&request.destination_root)?;
        self.begin_snapshot_sensitive_native_attempt();
        let value = native
            .call_browser_download_tool(json!({
                "target_id": request.target_id,
                "tab_id": request.tab_id,
                "ref": request.element_ref,
                "destination_root": destination_root,
            }))
            .await?;
        let mut result = BrowserResult::from_value(value)?;
        // The driver deliberately omits the stored location for safety; dcc-cua
        // owns the already-validated destination root, so enrich the completion
        // with task-scoped, boundary-checked artifact metadata. Purely additive:
        // never turns a completed download into a failure. The enrichment reads
        // and hashes the stored file, so it runs the blocking work off the async
        // executor (see `enrich_download_completion`).
        enrich_download_completion(&destination_root, &mut result.value).await;
        Ok(result)
    }

    pub async fn dialog(
        &mut self,
        native: &mut ComputerUseSession,
        request: BrowserDialogRequest,
    ) -> ComputerUseResult<BrowserResult> {
        self.require_exact_target(&request.target_id)?;
        validate_dialog_request(&request)?;
        let delivery_mode = request.delivery_mode.as_deref().unwrap_or("background");
        let mut args = json!({
            "target_id": request.target_id,
            "tab_id": request.tab_id,
            "action": request.action,
            "delivery_mode": delivery_mode,
        });
        if let Some(dialog_id) = request.dialog_id {
            args["dialog_id"] = json!(dialog_id);
        }
        if let Some(prompt_text) = request.prompt_text {
            args["prompt_text"] = json!(prompt_text);
        }
        self.begin_dialog_attempt();
        let result =
            BrowserResult::from_value(native.call_browser_tool("browser_dialog", args).await?)?;
        Ok(result)
    }

    fn store_binding(&mut self, value: &Value) -> ComputerUseResult<()> {
        let structured = structured_content(value)?;
        if let Some(refusal) = structured["refusal"].as_object() {
            let code = refusal["code"].as_str().unwrap_or("browser_refused");
            let message = refusal["message"]
                .as_str()
                .unwrap_or("CUA refused the browser binding");
            return Err(ComputerUseError::new(
                ComputerUseErrorCode::BrowserRefused,
                format!("{code}: {message}"),
            ));
        }
        let target_id = structured["target_id"]
            .as_str()
            .filter(|value| !value.is_empty())
            .ok_or_else(|| invalid("browser bind omitted target_id"))?;
        self.target_id = Some(target_id.to_owned());
        self.mutation_allowed =
            structured["binding_quality"] == "exact" && structured["mutation_allowed"] == true;
        self.clear_snapshot();
        Ok(())
    }

    fn require_bound_target(&self, target_id: &str) -> ComputerUseResult<()> {
        if self.target_id.as_deref() != Some(target_id) {
            return Err(ComputerUseError::new(
                ComputerUseErrorCode::StaleObservation,
                "browser target is not bound to this Host session",
            ));
        }
        Ok(())
    }

    fn require_exact_target(&self, target_id: &str) -> ComputerUseResult<()> {
        self.require_bound_target(target_id)?;
        if !self.mutation_allowed {
            return Err(ComputerUseError::new(
                ComputerUseErrorCode::BrowserRefused,
                "browser binding is not exact and is read-only",
            ));
        }
        Ok(())
    }

    fn require_mutation_target(
        &self,
        target_id: &str,
        tab_id: &str,
        snapshot_id: &str,
    ) -> ComputerUseResult<()> {
        self.require_exact_target(target_id)?;
        if self.latest_snapshot_id.is_none() || self.latest_tab_id.as_deref() != Some(tab_id) {
            return Err(ComputerUseError::new(
                ComputerUseErrorCode::StaleObservation,
                "take a fresh browser snapshot before mutating the tab",
            ));
        }
        if self.latest_snapshot_id.as_deref() != Some(snapshot_id) {
            return Err(ComputerUseError::new(
                ComputerUseErrorCode::StaleObservation,
                "browser snapshot_id does not match the latest browser snapshot",
            ));
        }
        Ok(())
    }

    fn clear_snapshot(&mut self) {
        self.latest_snapshot_id = None;
        self.latest_tab_id = None;
        self.latest_origin = None;
        self.pending_ancestor_continuation = None;
    }

    #[must_use]
    pub fn latest_origin(&self) -> Option<&str> {
        self.latest_origin.as_deref()
    }

    fn ancestor_scope_expectation(
        &self,
        request: &BrowserSnapshotRequest,
    ) -> ComputerUseResult<Option<AncestorScopeExpectation>> {
        if let Some(role) = request.scope_ancestor_role.as_deref() {
            return Ok(Some(AncestorScopeExpectation::Initial {
                requested_ref: request.scope_ref.as_deref().unwrap_or_default().to_owned(),
                role: role.to_ascii_lowercase(),
                target_id: request.target_id.as_deref().unwrap_or_default().to_owned(),
                tab_id: request.tab_id.as_deref().unwrap_or_default().to_owned(),
            }));
        }
        let Some(token) = request.continuation.as_deref() else {
            return Ok(None);
        };
        let Some(pending) = self.pending_ancestor_continuation.as_ref() else {
            return Ok(
                match (request.target_id.as_deref(), request.tab_id.as_deref()) {
                    (Some(target_id), Some(tab_id)) => {
                        Some(AncestorScopeExpectation::UntrackedContinuation {
                            target_id: target_id.to_owned(),
                            tab_id: tab_id.to_owned(),
                        })
                    }
                    _ => None,
                },
            );
        };
        if token == pending.token.as_str()
            && request.target_id.as_deref() == Some(pending.target_id.as_str())
            && request.tab_id.as_deref() == Some(pending.tab_id.as_str())
        {
            if request.snapshot_format != "semantic_v2"
                || request.scope_ref.is_some()
                || request.query.is_some()
            {
                return Err(invalid(
                    "tracked ancestor continuation requires semantic_v2 and cannot include scope_ref or query",
                ));
            }
            Ok(Some(AncestorScopeExpectation::Continuation(
                pending.clone(),
            )))
        } else {
            Err(ComputerUseError::new(
                ComputerUseErrorCode::StaleObservation,
                "ancestor-scoped continuation does not match the latest exact tab evidence",
            ))
        }
    }

    fn begin_snapshot_sensitive_native_attempt(&mut self) {
        self.clear_snapshot();
    }

    fn begin_dialog_attempt(&mut self) {
        self.begin_snapshot_sensitive_native_attempt();
    }
}

fn unverified_tab_activation_receipt(target_id: &str, tab_id: &str) -> BrowserResult {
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
    fn from_prepare_value(mut value: Value) -> ComputerUseResult<Self> {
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

    fn from_value(mut value: Value) -> ComputerUseResult<Self> {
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

    fn into_public_navigation_receipt(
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

fn unknown_navigation_receipt(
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

fn navigation_activation_failure_receipt(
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

fn default_snapshot_format() -> String {
    "semantic_v2".into()
}

fn structured_content(value: &Value) -> ComputerUseResult<&Value> {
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

fn browser_snapshot_id(value: &Value) -> Option<String> {
    value["structuredContent"]["snapshot_id"]
        .as_str()
        .or_else(|| value["structuredContent"]["snapshot"]["id"].as_str())
        .map(ToOwned::to_owned)
}

fn browser_snapshot_origin(value: &Value, tab_id: &str) -> Option<String> {
    let structured = &value["structuredContent"];
    let explicit = structured["origin"].as_str();
    if let Some(origin) = explicit.filter(|origin| valid_origin(origin)) {
        return Some(origin.to_owned());
    }
    let url = structured["url"]
        .as_str()
        .or_else(|| structured["snapshot"]["url"].as_str())
        .or_else(|| {
            (structured["tab_id"].as_str() == Some(tab_id))
                .then(|| structured["page"]["url"].as_str())
                .flatten()
        })
        .or_else(|| {
            structured["tabs"].as_array().and_then(|tabs| {
                tabs.iter()
                    .find(|tab| tab["tab_id"].as_str() == Some(tab_id))
                    .and_then(|tab| tab["url"].as_str())
            })
        })?;
    let parsed = url::Url::parse(url).ok()?;
    matches!(parsed.scheme(), "http" | "https").then(|| parsed.origin().ascii_serialization())
}

fn valid_origin(value: &str) -> bool {
    url::Url::parse(value).is_ok_and(|url| {
        matches!(url.scheme(), "http" | "https")
            && url.origin().ascii_serialization() == value
            && url.path() == "/"
            && url.query().is_none()
            && url.fragment().is_none()
    })
}

fn deserialize_optional_nonnull_string<'de, D>(deserializer: D) -> Result<Option<String>, D::Error>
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

fn browser_snapshot_args(request: &BrowserSnapshotRequest) -> ComputerUseResult<Value> {
    validate_ancestor_scope_request(request)?;
    let mut args = json!({
        "snapshot_format": request.snapshot_format,
        "include_screenshot": request.include_screenshot,
    });
    if let Some(value) = request.scope_ref.as_deref() {
        args["scope_ref"] = json!(value);
    }
    if let Some(value) = request.scope_ancestor_role.as_deref() {
        args["scope_ancestor_role"] = json!(value);
    }
    if let Some(value) = request.query.as_deref() {
        args["query"] = json!(value);
    }
    if let Some(value) = request.continuation.as_deref() {
        args["continuation"] = json!(value);
    }
    Ok(args)
}

fn validate_ancestor_scope_request(request: &BrowserSnapshotRequest) -> ComputerUseResult<()> {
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

fn validate_ancestor_scope_response(
    value: &Value,
    expected: Option<&AncestorScopeExpectation>,
) -> ComputerUseResult<Option<ValidatedAncestorScope>> {
    let Some(expected) = expected else {
        // Legacy direct scope_ref snapshots also carry a distance-zero anchor.
        // They predate nearest_ancestor_role_v1 and remain pass-through.
        return Ok(None);
    };
    let structured = structured_content(value)?;
    if structured["status"] != "ok" || !structured["refusal"].is_null() {
        return Err(ComputerUseError::new(
            ComputerUseErrorCode::BackendUnavailable,
            "CUA ancestor-scoped snapshot omitted a successful status",
        ));
    }
    let snapshot = structured["snapshot"].as_object().ok_or_else(|| {
        ComputerUseError::new(
            ComputerUseErrorCode::BackendUnavailable,
            "CUA ancestor-scoped snapshot omitted snapshot evidence",
        )
    })?;
    let (expected_target_id, expected_tab_id) = match expected {
        AncestorScopeExpectation::Initial {
            target_id, tab_id, ..
        }
        | AncestorScopeExpectation::UntrackedContinuation { target_id, tab_id } => {
            (target_id.as_str(), tab_id.as_str())
        }
        AncestorScopeExpectation::Continuation(pending) => {
            (pending.target_id.as_str(), pending.tab_id.as_str())
        }
    };
    if structured["target_id"].as_str() != Some(expected_target_id)
        || structured["tab_id"].as_str() != Some(expected_tab_id)
        || snapshot.get("format").and_then(Value::as_str) != Some("semantic_v2")
    {
        return Err(ComputerUseError::new(
            ComputerUseErrorCode::BackendUnavailable,
            "CUA ancestor-scoped snapshot returned inconsistent target, tab, or format evidence",
        ));
    }
    let snapshot_id = snapshot
        .get("id")
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| {
            ComputerUseError::new(
                ComputerUseErrorCode::BackendUnavailable,
                "CUA ancestor-scoped snapshot omitted its snapshot id",
            )
        })?;
    match structured.get("snapshot_id") {
        None | Some(Value::Null) => {}
        Some(Value::String(legacy_id)) if legacy_id == snapshot_id => {}
        Some(_) => {
            return Err(ComputerUseError::new(
                ComputerUseErrorCode::BackendUnavailable,
                "CUA ancestor-scoped snapshot returned conflicting snapshot ids",
            ));
        }
    }
    if matches!(
        expected,
        AncestorScopeExpectation::UntrackedContinuation { .. }
    ) {
        if snapshot.get("scope").and_then(Value::as_str) != Some("continuation") {
            return Err(ComputerUseError::new(
                ComputerUseErrorCode::BackendUnavailable,
                "CUA untracked continuation returned inconsistent scope evidence",
            ));
        }
        match snapshot.get("scope_anchor") {
            Some(Value::Null) => return Ok(None),
            Some(anchor) => match anchor.get("distance").and_then(Value::as_u64) {
                Some(0) => return Ok(None),
                Some(_) => {
                    return Err(ComputerUseError::new(
                        ComputerUseErrorCode::StaleObservation,
                        "ancestor-scoped continuation is no longer tracked by this Host session",
                    ));
                }
                None => {
                    return Err(ComputerUseError::new(
                        ComputerUseErrorCode::BackendUnavailable,
                        "CUA continuation returned malformed scope anchor evidence",
                    ));
                }
            },
            None => {
                return Err(ComputerUseError::new(
                    ComputerUseErrorCode::BackendUnavailable,
                    "CUA untracked continuation omitted scope anchor evidence",
                ));
            }
        }
    }
    let anchor = snapshot
        .get("scope_anchor")
        .filter(|value| value.is_object())
        .ok_or_else(|| {
            ComputerUseError::new(
                ComputerUseErrorCode::BackendUnavailable,
                "CUA ancestor-scoped snapshot omitted scope_anchor evidence",
            )
        })?;
    let scope = snapshot.get("scope").and_then(Value::as_str);
    let evidence_matches = match expected {
        AncestorScopeExpectation::Initial {
            requested_ref,
            role,
            ..
        } => {
            scope == Some("ancestor_subtree")
                && anchor.get("requested_ref").and_then(Value::as_str)
                    == Some(requested_ref.as_str())
                && anchor.get("role").and_then(Value::as_str) == Some(role.as_str())
                && matches!(
                    anchor.get("frame").and_then(Value::as_str),
                    Some("main" | "iframe" | "oopif")
                )
                && anchor
                    .get("distance")
                    .and_then(Value::as_u64)
                    .is_some_and(|distance| distance > 0)
        }
        AncestorScopeExpectation::Continuation(pending) => {
            scope == Some("continuation")
                && snapshot_id == pending.snapshot_id
                && anchor == &pending.anchor
        }
        AncestorScopeExpectation::UntrackedContinuation { .. } => unreachable!("handled above"),
    };
    if !evidence_matches {
        return Err(ComputerUseError::new(
            ComputerUseErrorCode::BackendUnavailable,
            "CUA ancestor-scoped snapshot returned inconsistent scope evidence",
        ));
    }
    let continuation = match snapshot.get("continuation") {
        None | Some(Value::Null) => None,
        Some(Value::String(token)) if !token.is_empty() => Some(token.clone()),
        Some(_) => {
            return Err(ComputerUseError::new(
                ComputerUseErrorCode::BackendUnavailable,
                "CUA ancestor-scoped snapshot returned an invalid continuation token",
            ));
        }
    };
    if matches!(
        expected,
        AncestorScopeExpectation::Continuation(pending)
            if continuation.as_deref() == Some(pending.token.as_str())
    ) {
        return Err(ComputerUseError::new(
            ComputerUseErrorCode::BackendUnavailable,
            "CUA ancestor-scoped continuation token was not rotated",
        ));
    }
    if continuation.is_some() && snapshot.get("complete").and_then(Value::as_bool) != Some(false) {
        return Err(ComputerUseError::new(
            ComputerUseErrorCode::BackendUnavailable,
            "CUA ancestor-scoped snapshot returned a continuation for a complete page",
        ));
    }
    Ok(Some(ValidatedAncestorScope {
        snapshot_id: snapshot_id.to_owned(),
        anchor: anchor.clone(),
        continuation,
    }))
}

fn browser_result_is_structured_refusal(value: &Value) -> ComputerUseResult<bool> {
    let structured = structured_content(value)?;
    Ok(structured["status"] == "refused" || !structured["refusal"].is_null())
}

fn validate_url(url: &str) -> ComputerUseResult<()> {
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

fn validate_navigate_request(request: &BrowserNavigateRequest) -> ComputerUseResult<()> {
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

fn validate_foreground_navigation_readback(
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

fn navigation_response_is_success(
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

fn validate_route(route: Option<&str>) -> ComputerUseResult<&str> {
    let route = route.unwrap_or("trusted");
    if route != "trusted" && route != "dom_event" {
        return Err(invalid("input_route must be trusted or dom_event"));
    }
    Ok(route)
}

fn validate_ref(value: &str, field: &str) -> ComputerUseResult<()> {
    if value.trim().is_empty() {
        return Err(invalid(format!("{field} must not be empty")));
    }
    Ok(())
}

fn validate_upload_paths(paths: &[String]) -> ComputerUseResult<Vec<String>> {
    if paths.is_empty() || paths.len() > MAX_UPLOAD_FILES {
        return Err(invalid(format!(
            "browser upload requires between 1 and {MAX_UPLOAD_FILES} files"
        )));
    }
    paths
        .iter()
        .map(|raw| {
            validate_local_path(raw, "upload path")?;
            let path = Path::new(raw);
            let metadata = std::fs::symlink_metadata(path).map_err(|_| {
                invalid("browser upload paths must name existing regular files")
            })?;
            if metadata.file_type().is_symlink() || !metadata.is_file() {
                return Err(invalid(
                    "browser upload paths must name regular files directly, not links or directories",
                ));
            }
            std::fs::canonicalize(path)
                .map(|path| path.to_string_lossy().into_owned())
                .map_err(|_| invalid("browser upload path could not be canonicalized"))
        })
        .collect()
}

fn validate_destination_root(raw: &str) -> ComputerUseResult<String> {
    validate_local_path(raw, "browser download destination_root")?;
    let path = Path::new(raw);
    let metadata = std::fs::symlink_metadata(path)
        .map_err(|_| invalid("browser download destination_root must be an existing directory"))?;
    if metadata.file_type().is_symlink() || !metadata.is_dir() {
        return Err(invalid(
            "browser download destination_root must be a direct directory, not a link",
        ));
    }
    std::fs::canonicalize(path)
        .map(|path| path.to_string_lossy().into_owned())
        .map_err(|_| invalid("browser download destination_root could not be canonicalized"))
}

/// Normalize a browser download outcome into a small, stable lifecycle
/// vocabulary that downstream consumers can branch on without parsing
/// driver-specific refusal codes.
///
/// The synchronous driver currently reports `completed` or a refusal;
/// `accepted`/`in_progress` are reserved for any future asynchronous completion
/// and are passed through verbatim. Anything else (including refusals) is
/// reported as `failed`.
fn download_lifecycle_state(status: Option<&str>) -> &'static str {
    match status {
        Some("completed") => "completed",
        Some("accepted") => "accepted",
        Some("in_progress") => "in_progress",
        _ => "failed",
    }
}

/// True when an opaque download id is a single normal path component, mirroring
/// the driver's own containment guard so dcc-cua never joins an id that could
/// traverse out of the destination root.
fn download_id_is_safe_component(download_id: &str) -> bool {
    let mut components = Path::new(download_id).components();
    matches!(components.next(), Some(Component::Normal(_))) && components.next().is_none()
}

/// A stored download proven to be a direct regular file whose canonical
/// location stays inside the already-validated destination root.
///
/// Location and size are always available once the artifact is proven. The
/// content digest and media type are best-effort: they require reading the
/// artifact, so a transient read failure (for example an antivirus briefly
/// locking a just-written file) must not hide the proven, boundary-checked
/// location.
struct ProvenDownload {
    stored_filename: String,
    file_path: String,
    artifact_ref: String,
    bytes: u64,
    sha256: Option<String>,
    mime_type: Option<String>,
}

/// Additively enrich a browser download completion with a lifecycle state and,
/// for a completed artifact that is proven to live inside the validated
/// destination root, task-scoped metadata (stored filename, resolved path,
/// artifact reference, SHA-256, magic-detected media type).
///
/// Existing `status`, `download_id`, and `bytes` are preserved untouched, so
/// this stays backward compatible. Artifact location/digest fields are only
/// emitted after boundary proof, so a path or digest is never reported for a
/// target that could escape the approved directory.
///
/// The boundary proof and content read perform blocking filesystem I/O and an
/// unbounded full-file SHA-256. `BrowserSession::download` runs on the MCP
/// server's single-threaded current-thread runtime, where doing that inline
/// would monopolize the executor: freezing every concurrent session and
/// starving the host's `select!`-based interrupt/cancel loop for the duration
/// of the hash (unbounded for the large DCC assets this feature targets). The
/// blocking work is therefore offloaded to `spawn_blocking` and stays strictly
/// best-effort: a join failure or an unprovable target simply leaves the
/// artifact fields absent.
async fn enrich_download_completion(destination_root: &str, value: &mut Value) {
    let Some(structured) = value
        .get_mut("structuredContent")
        .and_then(Value::as_object_mut)
    else {
        return;
    };
    let status = structured
        .get("status")
        .and_then(Value::as_str)
        .map(str::to_owned);
    structured.insert(
        "download_state".into(),
        json!(download_lifecycle_state(status.as_deref())),
    );

    // Artifact metadata is reported only for a completion whose stored file can
    // be proven inside the boundary. The synchronous driver only ever completes
    // with a present, direct regular file, so this is the normal path.
    if status.as_deref() != Some("completed") {
        return;
    }
    let Some(download_id) = structured
        .get("download_id")
        .and_then(Value::as_str)
        .map(str::to_owned)
    else {
        return;
    };

    // Offload the blocking boundary proof and full-file hash so a large
    // download never stalls the current-thread executor or interrupt handling.
    // Both a join failure and an unprovable target map to "no artifact", which
    // preserves the completion's lifecycle state and proven fields.
    let root = PathBuf::from(destination_root);
    let artifact = tokio::task::spawn_blocking(move || {
        prove_download_artifact(root.as_path(), download_id.as_str())
    })
    .await
    .ok()
    .flatten();

    let Some(artifact) = artifact else {
        return;
    };
    structured.insert("stored_filename".into(), json!(artifact.stored_filename));
    structured.insert("file_path".into(), json!(artifact.file_path));
    structured.insert("artifact_ref".into(), json!(artifact.artifact_ref));
    // `bytes` already comes from the driver; only fill it if it was omitted so
    // the reported size always refers to the proven in-bounds artifact.
    if !structured.contains_key("bytes") {
        structured.insert("bytes".into(), json!(artifact.bytes));
    }
    // SHA-256 and media type are best-effort content enrichments.
    if let Some(sha256) = artifact.sha256 {
        structured.insert("sha256".into(), json!(sha256));
    }
    if let Some(mime_type) = artifact.mime_type {
        structured.insert("mime_type".into(), json!(mime_type));
    }
}

/// Prove that a reported completed download exists as a direct regular file
/// whose canonical location is a child of the validated destination root, then
/// derive boundary-independent metadata from its contents.
///
/// Returns `None` when the artifact cannot be proven inside the boundary, so a
/// claimed completion never leaks a path or digest for an out-of-bounds target.
fn prove_download_artifact(canonical_root: &Path, download_id: &str) -> Option<ProvenDownload> {
    // Defense in depth: re-check the opaque id is a single normal component
    // before touching the filesystem, independent of the driver's own guard.
    if !download_id_is_safe_component(download_id) {
        return None;
    }
    let candidate = canonical_root.join(download_id);
    let metadata = std::fs::symlink_metadata(&candidate).ok()?;
    // Only a direct regular file is an artifact; never follow a link or accept
    // a directory, which could otherwise point outside a single stored file.
    if metadata.file_type().is_symlink() || !metadata.is_file() {
        return None;
    }
    let canonical = std::fs::canonicalize(&candidate).ok()?;
    // The canonical file must be a direct child of the canonical root, proving
    // it did not escape the approved destination directory.
    if canonical.parent() != Some(canonical_root) {
        return None;
    }

    // Content digest and media type are best-effort: a transient read failure
    // must not hide the proven, boundary-checked location and size.
    let (sha256, mime_type) = match read_download_digest_and_type(&canonical) {
        Ok((sha256, mime_type)) => (Some(sha256), Some(mime_type.to_owned())),
        Err(_) => (None, None),
    };

    Some(ProvenDownload {
        stored_filename: download_id.to_owned(),
        file_path: canonical.to_string_lossy().into_owned(),
        artifact_ref: download_artifact_ref(&canonical),
        bytes: metadata.len(),
        sha256,
        mime_type,
    })
}

/// Read a proven, boundary-contained artifact to compute its SHA-256 by
/// streaming (so arbitrarily large downloads do not have to fit in memory) and
/// identify its media type from a bounded leading-byte window.
fn read_download_digest_and_type(path: &Path) -> ComputerUseResult<(String, &'static str)> {
    let mut file = std::fs::File::open(path).map_err(|_| {
        ComputerUseError::new(
            ComputerUseErrorCode::BackendUnavailable,
            "the completed download could not be opened for checksumming",
        )
    })?;
    let mut hasher = Sha256::new();
    let mut buffer = [0u8; 16 * 1024];
    let mut head = Vec::with_capacity(DOWNLOAD_MAGIC_SNIFF_BYTES);
    loop {
        let read = file.read(&mut buffer).map_err(|_| {
            ComputerUseError::new(
                ComputerUseErrorCode::BackendUnavailable,
                "the completed download could not be read for checksumming",
            )
        })?;
        if read == 0 {
            break;
        }
        if head.len() < DOWNLOAD_MAGIC_SNIFF_BYTES {
            let remaining = DOWNLOAD_MAGIC_SNIFF_BYTES - head.len();
            head.extend_from_slice(&buffer[..read.min(remaining)]);
        }
        hasher.update(&buffer[..read]);
    }
    let sha256 = format!("{:x}", hasher.finalize());
    let mime_type = sniff_download_mime_type(&head);
    Ok((sha256, mime_type))
}

/// Build a portable `file://` reference for a proven artifact. Falls back to the
/// path string if the platform path cannot be represented as a URL, so
/// enrichment never fails merely because a reference could not be formed.
fn download_artifact_ref(canonical: &Path) -> String {
    Url::from_file_path(canonical)
        .map(|url| url.to_string())
        .unwrap_or_else(|_| canonical.to_string_lossy().into_owned())
}

/// Identify a stored download's media type from a bounded leading-byte window
/// using magic-number signatures. `browser_download` stores files under an
/// opaque id without an extension, so content type is derived from bytes, never
/// a filename. Unrecognized content falls back to `application/octet-stream`.
fn sniff_download_mime_type(head: &[u8]) -> &'static str {
    fn has(bytes: &[u8], offset: usize, signature: &[u8]) -> bool {
        bytes
            .get(offset..offset + signature.len())
            .is_some_and(|window| window == signature)
    }

    if has(head, 0, b"PK\x03\x04") || has(head, 0, b"PK\x05\x06") || has(head, 0, b"PK\x07\x08") {
        "application/zip"
    } else if has(head, 0, b"\x1F\x8B\x08") {
        "application/gzip"
    } else if has(head, 0, b"7z\xBC\xAF\x27\x1C") {
        "application/x-7z-compressed"
    } else if has(head, 0, b"Rar!\x1A\x07") {
        "application/vnd.rar"
    } else if has(head, 257, b"ustar") {
        "application/x-tar"
    } else if has(head, 0, b"%PDF-") {
        "application/pdf"
    } else if has(head, 0, b"\x89PNG\r\n\x1a\n") {
        "image/png"
    } else if has(head, 0, b"\xFF\xD8\xFF") {
        "image/jpeg"
    } else if has(head, 0, b"GIF87a") || has(head, 0, b"GIF89a") {
        "image/gif"
    } else if has(head, 0, b"RIFF") && has(head, 8, b"WEBP") {
        "image/webp"
    } else if has(head, 0, b"II*\x00") || has(head, 0, b"MM\x00*") {
        "image/tiff"
    } else if has(head, 0, b"\x76\x2f\x31\x01") {
        // OpenEXR magic (0x01312f76 little-endian).
        "image/x-exr"
    } else if has(head, 0, b"glTF") {
        "model/gltf-binary"
    } else if has(head, 0, b"OggS") {
        "application/ogg"
    } else if has(head, 4, b"ftyp") {
        sniff_iso_bmff_mime_type(head)
    } else if has(head, 0, b"\x7fELF") {
        "application/x-executable"
    } else {
        "application/octet-stream"
    }
}

/// Refine an ISO base media file format (`....ftyp....`) download by its major
/// brand so common media downloads report a precise media type rather than a
/// generic MP4 container type.
fn sniff_iso_bmff_mime_type(head: &[u8]) -> &'static str {
    match head.get(8..12) {
        Some(b"qt  ") => "video/quicktime",
        Some(b"avif") | Some(b"avis") => "image/avif",
        Some(b"heic") | Some(b"heix") | Some(b"hevc") | Some(b"hevx") | Some(b"heim")
        | Some(b"heis") | Some(b"hevm") | Some(b"hevs") => "image/heic",
        Some(b"M4A ") | Some(b"M4B ") => "audio/mp4",
        _ => "video/mp4",
    }
}

fn validate_dialog_request(request: &BrowserDialogRequest) -> ComputerUseResult<()> {
    if !matches!(request.action.as_str(), "inspect" | "accept" | "dismiss") {
        return Err(invalid(
            "browser_dialog action must be inspect, accept, or dismiss",
        ));
    }
    if request.action != "inspect" && request.dialog_id.is_none() {
        return Err(invalid("browser_dialog accept/dismiss requires dialog_id"));
    }
    if let Some(prompt_text) = request.prompt_text.as_deref() {
        if request.action != "accept" {
            return Err(invalid(
                "browser_dialog prompt_text is valid only for accept",
            ));
        }
        if prompt_text.chars().count() > MAX_TEXT_CHARS {
            return Err(invalid(
                "browser_dialog prompt_text exceeds the 4096-character limit",
            ));
        }
    }
    if let Some(delivery_mode) = request.delivery_mode.as_deref()
        && delivery_mode != "background"
        && delivery_mode != "foreground"
    {
        return Err(invalid(
            "browser_dialog delivery_mode must be background or foreground",
        ));
    }
    Ok(())
}

fn validate_local_path(raw: &str, field: &str) -> ComputerUseResult<()> {
    validate_absolute_local_path(raw).map_err(|_| {
        invalid(format!(
            "{field} must be a bounded absolute path without NUL bytes"
        ))
    })?;
    Ok(())
}

fn invalid(message: impl Into<String>) -> ComputerUseError {
    ComputerUseError::new(ComputerUseErrorCode::InvalidAction, message)
}

#[cfg(test)]
mod tests;
