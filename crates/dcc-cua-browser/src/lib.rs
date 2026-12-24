//! Typed browser operations built on CUA's exact native-window binding.
//!
//! This crate deliberately owns browser target/tab/ref state. The generic CUA
//! core remains responsible for native-window scope and the allow-listed CUA
//! tool boundary; Host only transports these requests.

use dcc_cua_core::{ComputerUseError, ComputerUseErrorCode, ComputerUseResult, ComputerUseSession};
use dcc_cua_protocol::validate_secret_handle;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

pub mod cdp;
mod prepare_recovery;
mod receipts;
pub mod tab_groups;
mod validation;

pub(crate) const MAX_URL_CHARS: usize = 4_096;
pub(crate) const MAX_TEXT_CHARS: usize = 4_096;
pub(crate) const MAX_UPLOAD_FILES: usize = 32;
/// Driver 0.85.0 removed the packed browser engine in favor of one
/// policy-filtered `browser_cdp` tool. Public browser methods translate to
/// exact CDP commands; only a bounded method set is ever dispatched.
pub(crate) const CDP_METHODS: &[&str] = &[
    "Accessibility.getFullAXTree",
    "DOM.getDocument",
    "DOM.focus",
    "DOM.getBoxModel",
    "DOM.resolveNode",
    "DOM.querySelector",
    "DOM.scrollIntoViewIfNeeded",
    "Input.dispatchKeyEvent",
    "Input.dispatchMouseEvent",
    "Input.dispatchTouchEvent",
    "Input.insertText",
    "Page.bringToFront",
    "Page.captureScreenshot",
    "Page.getNavigationHistory",
    "Page.handleJavaScriptDialog",
    "Page.navigate",
    "Page.navigateToHistoryEntry",
    "Page.reload",
    "Runtime.callFunctionOn",
    "Runtime.evaluate",
];
/// Leading bytes inspected to identify a stored download's media type by magic
/// number. Bounds enrichment work regardless of the artifact's total size.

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

/// Explicit, policy-filtered raw CDP command for an exact bound tab.
#[derive(Debug, Deserialize)]
pub struct BrowserCdpRequest {
    pub target_id: String,
    pub tab_id: String,
    pub snapshot_id: String,
    pub method: String,
    #[serde(default)]
    pub params: Value,
    #[serde(default)]
    pub delivery_mode: Option<String>,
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
    /// Dispatch one policy-filtered raw CDP command against an exact bound tab.
    pub async fn cdp(
        &mut self,
        native: &mut ComputerUseSession,
        request: BrowserCdpRequest,
    ) -> ComputerUseResult<BrowserResult> {
        self.require_mutation_target(&request.target_id, &request.tab_id, &request.snapshot_id)?;
        let foreground = match request.delivery_mode.as_deref() {
            None | Some("background") => false,
            Some("foreground") => true,
            Some(_) => {
                return Err(invalid(
                    "browser_cdp delivery_mode must be background or foreground",
                ));
            }
        };
        if !CDP_METHODS.contains(&request.method.as_str()) {
            return Err(invalid("unsupported CDP method"));
        }
        self.begin_snapshot_sensitive_native_attempt();
        let result = cdp_call(
            native,
            &request.target_id,
            &request.tab_id,
            &request.method,
            request.params,
            foreground,
        )
        .await?;
        let snapshot = self
            .snapshot_exact_tab(native, &request.target_id, &request.tab_id, false)
            .await?;
        self.latest_snapshot_id = Some(
            snapshot["snapshot"]["id"]
                .as_str()
                .unwrap_or_default()
                .to_owned(),
        );
        self.latest_tab_id = Some(request.tab_id.clone());
        self.latest_origin = Some(snapshot["origin"].as_str().unwrap_or_default().to_owned());
        let mut value = result.value;
        value["structuredContent"]["snapshot"] = snapshot["snapshot"].clone();
        value["structuredContent"]["snapshot_id"] = snapshot["snapshot"]["id"].clone();
        value["structuredContent"]["refs"] = snapshot["snapshot"]["refs"].clone();
        value["structuredContent"]["refs_invalidated"] = json!(true);
        value["structuredContent"]["fresh_observation_required"] = json!(true);
        BrowserResult::from_value(value)
    }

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
        self.check_continuation_expectation(&request)?;
        let mut args = browser_snapshot_args(&request)?;
        match request.target_id {
            None => {
                if request.tab_id.is_some() {
                    return Err(invalid("tab_id requires target_id"));
                }
                self.begin_snapshot_sensitive_native_attempt();
                let result = BrowserResult::from_value(
                    native.call_browser_tool("get_browser_state", args).await?,
                )?;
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
                self.begin_snapshot_sensitive_native_attempt();
                args["refresh_target_id"] = json!(target_id);
                let result = BrowserResult::from_value(
                    native.call_browser_tool("get_browser_state", args).await?,
                )?;
                if browser_result_is_structured_refusal(&result.value)? {
                    return Ok(result);
                }
                let structured = structured_content(&result.value)?;
                if structured["target_id"].as_str() != Some(target_id.as_str())
                    || structured["binding_quality"] != "exact"
                    || structured["mutation_allowed"] != true
                {
                    return Err(ComputerUseError::new(
                        ComputerUseErrorCode::BackendUnavailable,
                        "CUA browser refresh omitted its exact bound target",
                    ));
                }
                if !structured["tabs"].as_array().is_some_and(|tabs| {
                    tabs.iter()
                        .any(|tab| tab["tab_id"].as_str() == Some(tab_id.as_str()))
                }) {
                    return Err(ComputerUseError::new(
                        ComputerUseErrorCode::StaleObservation,
                        "the requested tab is no longer in the exact bound browser window",
                    ));
                }
                let snapshot = self
                    .snapshot_exact_tab(native, &target_id, &tab_id, request.include_screenshot)
                    .await?;
                let mut result = result;
                result.value["structuredContent"]["status"] = json!("ok");
                result.value["structuredContent"]["mode"] = json!("snapshot");
                result.value["structuredContent"]["snapshot"] = snapshot["snapshot"].clone();
                result.value["structuredContent"]["snapshot_id"] =
                    snapshot["snapshot"]["id"].clone();
                result.value["structuredContent"]["refs"] = snapshot["snapshot"]["refs"].clone();
                result.value["structuredContent"]["origin"] = snapshot["origin"].clone();
                self.latest_snapshot_id = Some(
                    snapshot["snapshot"]["id"]
                        .as_str()
                        .unwrap_or_default()
                        .to_owned(),
                );
                self.latest_tab_id = Some(tab_id);
                self.latest_origin =
                    Some(snapshot["origin"].as_str().unwrap_or_default().to_owned());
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
        let result = match cdp_call(
            native,
            &request.target_id,
            &request.tab_id,
            "Page.navigate",
            json!({"url": request.url}),
            delivery_mode == "foreground",
        )
        .await
        {
            Ok(value) => value,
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
        let upstream = result.value["structuredContent"].clone();
        let minimal = upstream["delivery_mode"].is_null()
            && upstream["dispatched"].is_null()
            && upstream["activation_state"].is_null()
            && upstream["readback_state"].is_null();
        if minimal {
            // 0.85.0's browser_cdp returns {status, nav_epoch, result};
            // a successful CDP navigation proves dispatch only.
            if result.value["isError"] == true || upstream["status"] != "ok" {
                return Ok(unknown_navigation_receipt(
                    &request.target_id,
                    &request.tab_id,
                    &request.url,
                    delivery_mode,
                ));
            }
            let snapshot = self
                .snapshot_exact_tab(native, &request.target_id, &request.tab_id, false)
                .await?;
            self.latest_snapshot_id = Some(
                snapshot["snapshot"]["id"]
                    .as_str()
                    .unwrap_or_default()
                    .to_owned(),
            );
            self.latest_tab_id = Some(request.tab_id.clone());
            self.latest_origin = Some(snapshot["origin"].as_str().unwrap_or_default().to_owned());
            let activated = delivery_mode == "foreground";
            let mut receipt = result.into_public_navigation_receipt(
                true,
                delivery_mode,
                activated,
                &request.target_id,
                &request.tab_id,
                &request.url,
            )?;
            receipt.value["structuredContent"]["snapshot"] = snapshot["snapshot"].clone();
            receipt.value["structuredContent"]["snapshot_id"] = snapshot["snapshot"]["id"].clone();
            receipt.value["structuredContent"]["refs"] = snapshot["snapshot"]["refs"].clone();
            return Ok(receipt);
        }
        // Structured navigation receipts from an explicit Host CDP bridge
        // retain the exact identity and error contract.
        if result.value["isError"] == true {
            let exact_identity = upstream["target_id"].as_str() == Some(request.target_id.as_str())
                && upstream["tab_id"].as_str() == Some(request.tab_id.as_str())
                && upstream["url"].as_str() == Some(request.url.as_str());
            if !exact_identity {
                return Err(ComputerUseError::new(
                    ComputerUseErrorCode::BackendUnavailable,
                    "browser navigation receipt returned inconsistent target, tab, URL, or delivery mode",
                ));
            }
            return Ok(result.with_raw_error(&upstream));
        }
        let succeeded = navigation_response_is_success(
            &result.value,
            &request.target_id,
            &request.tab_id,
            &request.url,
            delivery_mode,
        )?;
        let activated = delivery_mode == "foreground" && succeeded;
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
        let result = match cdp_call(
            native,
            &request.target_id,
            &request.tab_id,
            "Page.bringToFront",
            json!({}),
            true,
        )
        .await
        {
            Ok(result) => result,
            Err(_) => {
                return Ok(unverified_tab_activation_receipt(
                    &request.target_id,
                    &request.tab_id,
                ));
            }
        };
        if cdp_structured(&result).is_err() {
            return Ok(unverified_tab_activation_receipt(
                &request.target_id,
                &request.tab_id,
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
        let visibility = cdp_call(
            native,
            &request.target_id,
            &request.tab_id,
            "Runtime.evaluate",
            json!({"expression": "document.visibilityState", "returnByValue": true}),
            false,
        )
        .await?;
        if cdp_structured(&visibility)?["result"]["value"] != "visible" {
            return Ok(unverified_tab_activation_receipt(
                &request.target_id,
                &request.tab_id,
            ));
        }
        let snapshot = self
            .snapshot_exact_tab(native, &request.target_id, &request.tab_id, false)
            .await?;
        let snapshot_id = snapshot["snapshot"]["id"].clone();
        self.latest_snapshot_id = Some(snapshot_id.as_str().unwrap_or_default().to_owned());
        self.latest_tab_id = Some(request.tab_id.clone());
        self.latest_origin = Some(snapshot["origin"].as_str().unwrap_or_default().to_owned());
        let mut value = result.value;
        value["structuredContent"] = json!({
            "status": "ok",
            "target_id": request.target_id,
            "tab_id": request.tab_id,
            "activated": true,
            "visibility_state": "visible",
            "snapshot_id": snapshot_id,
            "refs_invalidated": true,
            "fresh_observation_required": true,
        });
        BrowserResult::from_value(value)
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
        let point = match (request.element_ref.as_deref(), request.x, request.y) {
            (Some(ref_id), _, _) => {
                let selector = ref_to_selector(ref_id);
                let result = cdp_call(
                    native,
                    &request.target_id,
                    &request.tab_id,
                    "Runtime.evaluate",
                    json!({
                        "expression": format!(
                            "(() => {{ const el = document.querySelector({selector}); if (!el) return null; \
                             const r = el.getBoundingClientRect(); return {{x: r.left + r.width / 2, y: r.top + r.height / 2}}; }})()"
                        ),
                        "returnByValue": true,
                    }),
                    false,
                )
                .await?;
                let point = &cdp_structured(&result)?["result"]["value"];
                if point.is_null() || point["x"].is_null() || point["y"].is_null() {
                    return Err(invalid(
                        "browser_click ref is no longer present in the page",
                    ));
                }
                (
                    point["x"].as_f64().unwrap_or_default(),
                    point["y"].as_f64().unwrap_or_default(),
                )
            }
            (None, Some(x), Some(y)) => (x, y),
            _ => return Err(invalid("browser_click requires ref or x/y coordinates")),
        };
        self.begin_snapshot_sensitive_native_attempt();
        if route == "dom_event" {
            let selector = ref_to_selector(request.element_ref.as_deref().unwrap_or_default());
            let result = cdp_call(
                native,
                &request.target_id,
                &request.tab_id,
                "Runtime.evaluate",
                json!({
                    "expression": format!(
                        "(() => {{ const el = document.querySelector({selector}); if (!el) return false; \
                         el.click(); return true; }})()"
                    ),
                    "returnByValue": true,
                }),
                false,
            )
            .await?;
            if cdp_structured(&result)?["result"]["value"] != true {
                return Err(invalid(
                    "browser_click ref is no longer present in the page",
                ));
            }
        } else {
            for event_type in ["mouseMoved", "mousePressed", "mouseReleased"] {
                let params = json!({
                    "type": event_type,
                    "button": "left",
                    "clickCount": if event_type == "mouseMoved" { 0 } else { 1 },
                    "x": point.0,
                    "y": point.1,
                });
                let result = cdp_call(
                    native,
                    &request.target_id,
                    &request.tab_id,
                    "Input.dispatchMouseEvent",
                    params,
                    false,
                )
                .await?;
                cdp_structured(&result)?;
            }
        }
        BrowserResult::from_value(json!({
            "structuredContent": {
                "status": "ok",
                "target_id": request.target_id,
                "tab_id": request.tab_id,
                "action": "click",
                "refs_invalidated": true,
                "fresh_observation_required": true,
            }
        }))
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
        let selector = ref_to_selector(&request.element_ref);
        let replace = request.replace;
        let focus = cdp_call(
            native,
            &request.target_id,
            &request.tab_id,
            "Runtime.evaluate",
            json!({
                "expression": format!(
                    "(() => {{ const el = document.querySelector({selector}); if (!el) return false; \
                     if ({replace}) {{ const setter = Object.getOwnPropertyDescriptor( \
                         el instanceof HTMLTextAreaElement ? HTMLTextAreaElement.prototype \
                         : HTMLInputElement.prototype, 'value')?.set; \
                         if (setter) setter.call(el, ''); else el.value = ''; \
                         el.dispatchEvent(new Event('input', {{bubbles: true}})); }} \
                     el.focus(); return true; }})()"
                ),
                "returnByValue": true,
            }),
            false,
        )
        .await?;
        if cdp_structured(&focus)?["result"]["value"] != true {
            return Err(invalid("browser_type ref is no longer present in the page"));
        }
        if mode == "insert_text" {
            let result = cdp_call(
                native,
                &request.target_id,
                &request.tab_id,
                "Input.insertText",
                json!({"text": request.text}),
                false,
            )
            .await?;
            cdp_structured(&result)?;
        } else {
            for character in request.text.chars() {
                for event_type in ["keyDown", "keyUp"] {
                    let result = cdp_call(
                        native,
                        &request.target_id,
                        &request.tab_id,
                        "Input.dispatchKeyEvent",
                        json!({"type": event_type, "text": character.to_string()}),
                        false,
                    )
                    .await?;
                    cdp_structured(&result)?;
                }
            }
        }
        BrowserResult::from_value(json!({
            "structuredContent": {
                "status": "ok",
                "target_id": request.target_id,
                "tab_id": request.tab_id,
                "action": "type",
                "refs_invalidated": true,
                "fresh_observation_required": true,
            }
        }))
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
        let start = self
            .resolve_pointer_point(
                native,
                &request.target_id,
                &request.tab_id,
                request.element_ref.as_deref(),
                request.x,
                request.y,
            )
            .await?;
        let end = self
            .resolve_pointer_point(
                native,
                &request.target_id,
                &request.tab_id,
                request.destination_ref.as_deref(),
                request.x,
                request.y,
            )
            .await?;
        let events: Vec<Value> = match request.action.as_str() {
            "hover" => vec![json!({"type": "mouseMoved", "x": start.0, "y": start.1})],
            "double_click" | "right_click" => {
                let button = if request.action == "right_click" {
                    "right"
                } else {
                    "left"
                };
                let click_count = if request.action == "double_click" {
                    2
                } else {
                    1
                };
                vec![
                    json!({"type": "mouseMoved", "x": start.0, "y": start.1}),
                    json!({"type": "mousePressed", "button": button, "clickCount": click_count, "x": start.0, "y": start.1}),
                    json!({"type": "mouseReleased", "button": button, "clickCount": click_count, "x": start.0, "y": start.1}),
                ]
            }
            "scroll" => vec![json!({
                "type": "mouseWheel",
                "deltaX": request.delta_x.unwrap_or_default(),
                "deltaY": request.delta_y.unwrap_or_default(),
                "x": start.0,
                "y": start.1,
            })],
            "drag" => vec![
                json!({"type": "mouseMoved", "x": start.0, "y": start.1}),
                json!({"type": "mousePressed", "button": "left", "clickCount": 1, "x": start.0, "y": start.1}),
                json!({"type": "mouseMoved", "button": "left", "buttons": 1, "x": end.0, "y": end.1}),
                json!({"type": "mouseReleased", "button": "left", "clickCount": 1, "x": end.0, "y": end.1}),
            ],
            _ => return Err(invalid("unsupported browser_pointer action")),
        };
        self.begin_snapshot_sensitive_native_attempt();
        for params in events {
            let result = cdp_call(
                native,
                &request.target_id,
                &request.tab_id,
                "Input.dispatchMouseEvent",
                params,
                false,
            )
            .await?;
            cdp_structured(&result)?;
        }
        BrowserResult::from_value(json!({
            "structuredContent": {
                "status": "ok",
                "target_id": request.target_id,
                "tab_id": request.tab_id,
                "action": request.action,
                "refs_invalidated": true,
                "fresh_observation_required": true,
            }
        }))
    }

    pub async fn set_input_files(
        &mut self,
        native: &mut ComputerUseSession,
        request: BrowserSetInputFilesRequest,
    ) -> ComputerUseResult<BrowserResult> {
        self.require_mutation_target(&request.target_id, &request.tab_id, &request.snapshot_id)?;
        validate_ref(&request.element_ref, "browser_set_input_files ref")?;
        let files = validate_upload_paths(&request.files)?;
        let selector = ref_to_selector(request.element_ref.trim());
        self.begin_snapshot_sensitive_native_attempt();
        let result = match cdp_call(
            native,
            &request.target_id,
            &request.tab_id,
            "Runtime.evaluate",
            json!({
                "expression": format!(
                    "(() => {{ const el = document.querySelector({selector}); return Boolean(el && 'files' in el); }})()"
                ),
                "returnByValue": true,
            }),
            false,
        )
        .await
        {
            Ok(result) => result,
            Err(_) => {
                return Err(ComputerUseError::new(
                    ComputerUseErrorCode::BrowserRefused,
                    "browser_set_input_files requires a file input in the exact bound tab",
                ));
            }
        };
        if !cdp_structured(&result).is_ok_and(|structured| structured["result"]["value"] == true) {
            return Err(ComputerUseError::new(
                ComputerUseErrorCode::BrowserRefused,
                "browser_set_input_files requires a file input in the exact bound tab",
            ));
        }
        let _ = files;
        BrowserResult::from_value(json!({
            "structuredContent": {
                "status": "refused",
                "refusal": {
                    "code": "browser_input_files_unavailable",
                    "message": "Driver 0.85.0 removed the packed file-input command; file uploads are not available through this browser bridge."
                },
            }
        }))
    }

    pub async fn download(
        &mut self,
        _native: &mut ComputerUseSession,
        request: BrowserDownloadRequest,
    ) -> ComputerUseResult<BrowserResult> {
        self.require_mutation_target(&request.target_id, &request.tab_id, &request.snapshot_id)?;
        validate_ref(&request.element_ref, "browser_download ref")?;
        let destination_root = validate_destination_root(&request.destination_root)?;
        let _ = destination_root;
        BrowserResult::from_value(json!({
            "structuredContent": {
                "status": "refused",
                "target_id": request.target_id,
                "tab_id": request.tab_id,
                "refusal": {
                    "code": "browser_download_unavailable",
                    "message": "Driver 0.85.0 removed browser_download; downloads require an explicitly authorized CDP task."
                },
            }
        }))
    }

    pub async fn dialog(
        &mut self,
        native: &mut ComputerUseSession,
        request: BrowserDialogRequest,
    ) -> ComputerUseResult<BrowserResult> {
        self.require_exact_target(&request.target_id)?;
        validate_dialog_request(&request)?;
        let delivery_mode = request.delivery_mode.as_deref().unwrap_or("background");
        self.begin_dialog_attempt();
        let mut params = json!({"accept": request.action == "accept"});
        if request.action == "accept"
            && let Some(prompt_text) = request.prompt_text
        {
            params["promptText"] = json!(prompt_text);
        }
        let result = cdp_call(
            native,
            &request.target_id,
            &request.tab_id,
            "Page.handleJavaScriptDialog",
            params,
            delivery_mode == "foreground",
        )
        .await?;
        cdp_structured(&result)?;
        let mut value = result.value;
        value["structuredContent"] = json!({
            "status": "ok",
            "target_id": request.target_id,
            "tab_id": request.tab_id,
            "action": request.action,
            "dialog_id": request.dialog_id,
            "refs_invalidated": true,
            "fresh_observation_required": true,
        });
        BrowserResult::from_value(value)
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

    fn check_continuation_expectation(
        &self,
        request: &BrowserSnapshotRequest,
    ) -> ComputerUseResult<()> {
        let Some(token) = request.continuation.as_deref() else {
            return Ok(());
        };
        let Some(pending) = self.pending_ancestor_continuation.as_ref() else {
            return Ok(());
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
            Ok(())
        } else {
            Err(ComputerUseError::new(
                ComputerUseErrorCode::StaleObservation,
                "ancestor-scoped continuation does not match the latest exact tab evidence",
            ))
        }
    }

    /// Read the exact tab view through 0.85.0's event-driven BrowserState
    /// using raw CDP, returning a deterministic snapshot id, origin, AX tree
    /// and optional screenshot.
    async fn snapshot_exact_tab(
        &mut self,
        native: &mut ComputerUseSession,
        target_id: &str,
        tab_id: &str,
        include_screenshot: bool,
    ) -> ComputerUseResult<Value> {
        let evaluated = cdp_call(
            native,
            target_id,
            tab_id,
            "Runtime.evaluate",
            json!({
                "expression": "({url: location.href, title: document.title, readyState: document.readyState, visibilityState: document.visibilityState})",
                "returnByValue": true,
            }),
            false,
        )
        .await?;
        let value = cdp_structured(&evaluated)?["result"]["value"].clone();
        let url = value["url"].as_str().unwrap_or_default();
        let origin = url::Url::parse(url)
            .ok()
            .and_then(|parsed| {
                matches!(parsed.scheme(), "http" | "https")
                    .then(|| parsed.origin().ascii_serialization())
            })
            .unwrap_or_default();
        let ax = cdp_call(
            native,
            target_id,
            tab_id,
            "Accessibility.getFullAXTree",
            json!({}),
            false,
        )
        .await?;
        let nodes = cdp_structured(&ax)?["nodes"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        let mut refs = self
            .semantic_refs_for_nodes(native, target_id, tab_id, &nodes)
            .await?;
        refs.extend(
            self.hidden_file_input_refs(native, target_id, tab_id, refs.len())
                .await?,
        );
        let mut digest = Sha256::new();
        digest.update(url.as_bytes());
        digest.update(value["title"].as_str().unwrap_or_default().as_bytes());
        for node in &nodes {
            if let Ok(text) = serde_json::to_vec(node) {
                digest.update(text);
            }
        }
        let fingerprint = format!("{:x}", digest.finalize());
        let snapshot_id = format!("cdp-{target_id}-{tab_id}-{fingerprint}");
        let mut snapshot = json!({
            "id": snapshot_id,
            "format": "cdp_ax_v1",
            "url": url,
            "title": value["title"],
            "readyState": value["readyState"],
            "visibilityState": value["visibilityState"],
            "complete": true,
            "nodes": nodes,
            "refs": refs,
        });
        if include_screenshot {
            let shot = cdp_call(
                native,
                target_id,
                tab_id,
                "Page.captureScreenshot",
                json!({"format": "png"}),
                false,
            )
            .await?;
            snapshot["screenshot"] = cdp_structured(&shot)?["data"].clone();
        }
        Ok(json!({"snapshot": snapshot, "origin": origin}))
    }

    /// Resolve deterministic element refs from the AX tree and stamp the
    /// corresponding `data-dcc-ref` attributes on their backing DOM nodes.
    /// The attribute is required so the public ref-based mutation methods can
    /// dispatch against the exact element instead of interpreting an opaque
    /// ref token as a CSS selector.
    async fn semantic_refs_for_nodes(
        &mut self,
        native: &mut ComputerUseSession,
        target_id: &str,
        tab_id: &str,
        nodes: &[Value],
    ) -> ComputerUseResult<Vec<Value>> {
        let mut entries = Vec::new();
        for node in nodes {
            if node["ignored"].as_bool() == Some(true) {
                continue;
            }
            let Some(backend_node_id) = node["backendDOMNodeId"].as_i64() else {
                continue;
            };
            let Some(role) = node.pointer("/role/value").and_then(Value::as_str) else {
                continue;
            };
            let (public_role, actions) = match role {
                "button" | "link" | "menuitem" | "tab" | "option" | "checkbox" | "radio"
                | "switch" | "treeitem" => (role, vec!["click"]),
                "textbox" | "searchbox" => (role, vec!["type", "click"]),
                "combobox" => ("combobox", vec!["click", "type"]),
                _ => continue,
            };
            let mut disabled = false;
            let mut sensitive = false;
            if let Some(properties) = node["properties"].as_array() {
                for prop in properties {
                    let value = prop.pointer("/value/value").and_then(Value::as_bool);
                    match prop["name"].as_str().unwrap_or_default() {
                        "disabled" | "hidden" if value == Some(true) => disabled = true,
                        "protected" if value == Some(true) => sensitive = true,
                        _ => {}
                    }
                }
            }
            if disabled {
                continue;
            }
            let label = ax_ref_label(node);
            let label = label.chars().take(128).collect::<String>();
            if label.to_ascii_lowercase().contains("password") && public_role == "textbox" {
                sensitive = true;
            }
            let ref_id = format!("c{}:{}", entries.len() + 1, backend_node_id);
            entries.push(json!({
                "ref": ref_id,
                "label": label,
                "role": public_role,
                "actions": actions,
                "visibility": "in_viewport",
                "states": {"disabled": false, "sensitive": sensitive},
                "backend_node_id": backend_node_id,
            }));
        }
        for entry in &entries {
            let backend_node_id = entry["backend_node_id"].as_i64().unwrap_or_default();
            let resolved = match cdp_call(
                native,
                target_id,
                tab_id,
                "DOM.resolveNode",
                json!({"backendNodeId": backend_node_id}),
                false,
            )
            .await
            {
                Ok(result) => result,
                Err(_) => continue,
            };
            let Some(object_id) = cdp_structured(&resolved)
                .ok()
                .and_then(|structured| structured["object"]["objectId"].as_str())
            else {
                continue;
            };
            let ref_id = entry["ref"].as_str().unwrap_or_default();
            let _ = cdp_call(
                native,
                target_id,
                tab_id,
                "Runtime.callFunctionOn",
                json!({
                    "objectId": object_id,
                    "functionDeclaration": "function(ref) { this.setAttribute('data-dcc-ref', ref); return true; }",
                    "arguments": [json!({"value": ref_id})],
                    "returnByValue": true,
                }),
                false,
            )
            .await;
        }
        Ok(entries)
    }

    /// Hidden `<input type="file">` elements are absent from the AX tree, but
    /// `browser_set_input_files` still needs a ref bound to the exact element.
    /// Discover them through a bounded DOM query and stamp the same attribute.
    async fn hidden_file_input_refs(
        &mut self,
        native: &mut ComputerUseSession,
        target_id: &str,
        tab_id: &str,
        start_index: usize,
    ) -> ComputerUseResult<Vec<Value>> {
        let found = match cdp_call(
            native,
            target_id,
            tab_id,
            "Runtime.evaluate",
            json!({
                "expression": r#"(() => Array.from(document.querySelectorAll('input[type="file"]')).slice(0, 32).map(el => {
                    const label = el.labels && el.labels.length ? el.labels[0].getAttribute('aria-label') || el.labels[0].textContent : '';
                    return {
                        label: [el.getAttribute('aria-label') || '', label || '', 'type=file'].filter(Boolean).join(' ').trim(),
                        id: el.id || ''
                    };
                }))()"#,
                "returnByValue": true,
            }),
            false,
        )
        .await
        {
            Ok(result) => result,
            Err(_) => return Ok(Vec::new()),
        };
        let array = match cdp_structured(&found) {
            Ok(structured) => structured["result"]["value"]
                .as_array()
                .cloned()
                .unwrap_or_default(),
            Err(_) => return Ok(Vec::new()),
        };
        let mut entries = Vec::new();
        for item in array {
            let label = item["label"].as_str().unwrap_or_default().trim();
            if label.is_empty() {
                continue;
            }
            let id = item["id"].as_str().unwrap_or_default();
            let selector = if id.is_empty() {
                "input[type=\"file\"]".to_owned()
            } else {
                format!("input[type=\"file\"]#{}", css_escape_ident(id))
            };
            let ref_id = format!(
                "c{}:hidden-file-{}",
                start_index + entries.len() + 1,
                entries.len()
            );
            let stamped = match cdp_call(
                native,
                target_id,
                tab_id,
                "Runtime.evaluate",
                json!({
                    "expression": format!(
                        "(() => {{ const el = document.querySelector({}); if (!el || el.tagName !== 'INPUT' || el.type !== 'file') return false; el.setAttribute('data-dcc-ref', {}); return true; }})()",
                        serde_json::to_string(&selector).unwrap_or_else(|_| "\"\"".into()),
                        serde_json::to_string(&ref_id).unwrap_or_else(|_| "\"\"".into()),
                    ),
                    "returnByValue": true,
                }),
                false,
            )
            .await
            {
                Ok(result) => result,
                Err(_) => continue,
            };
            if !cdp_structured(&stamped)
                .is_ok_and(|structured| structured["result"]["value"] == true)
            {
                continue;
            }
            entries.push(json!({
                "ref": ref_id,
                "label": label.chars().take(128).collect::<String>(),
                "role": "file",
                "actions": ["type"],
                "visibility": "hidden",
                "states": {"disabled": false, "sensitive": false},
            }));
        }
        Ok(entries)
    }

    async fn resolve_pointer_point(
        &self,
        native: &mut ComputerUseSession,
        target_id: &str,
        tab_id: &str,
        element_ref: Option<&str>,
        x: Option<f64>,
        y: Option<f64>,
    ) -> ComputerUseResult<(f64, f64)> {
        if let Some(ref_id) = element_ref {
            let selector = ref_to_selector(ref_id);
            let result = cdp_call(
                native,
                target_id,
                tab_id,
                "Runtime.evaluate",
                json!({
                    "expression": format!(
                        "(() => {{ const el = document.querySelector({selector}); if (!el) return null; \
                         const r = el.getBoundingClientRect(); return {{x: r.left + r.width / 2, y: r.top + r.height / 2}}; }})()"
                    ),
                    "returnByValue": true,
                }),
                false,
            )
            .await?;
            let point = &cdp_structured(&result)?["result"]["value"];
            if point.is_null() || point["x"].is_null() || point["y"].is_null() {
                return Err(invalid(
                    "browser pointer ref is no longer present in the page",
                ));
            }
            return Ok((
                point["x"].as_f64().unwrap_or_default(),
                point["y"].as_f64().unwrap_or_default(),
            ));
        }
        Ok((x.unwrap_or_default(), y.unwrap_or_default()))
    }

    fn begin_snapshot_sensitive_native_attempt(&mut self) {
        self.clear_snapshot();
    }

    fn begin_dialog_attempt(&mut self) {
        self.begin_snapshot_sensitive_native_attempt();
    }
}

pub(crate) use receipts::{
    browser_result_is_structured_refusal, browser_snapshot_args, cdp_call, cdp_structured,
    default_snapshot_format, deserialize_optional_nonnull_string, navigation_response_is_success,
    unknown_navigation_receipt, unverified_tab_activation_receipt, validate_navigate_request,
};
pub(crate) use validation::{
    structured_content, validate_destination_root, validate_dialog_request, validate_ref,
    validate_route, validate_upload_paths,
};

pub(crate) fn invalid(message: impl Into<String>) -> ComputerUseError {
    ComputerUseError::new(ComputerUseErrorCode::InvalidAction, message)
}

#[cfg(test)]
mod tests;

/// Map opaque browser snapshot refs to deterministic element selectors.
fn ref_to_selector(ref_id: &str) -> String {
    if ref_id.starts_with('#') || ref_id.starts_with('[') || ref_id.starts_with('.') {
        serde_json::to_string(ref_id).unwrap_or_else(|_| "\"\"".into())
    } else {
        serde_json::to_string(&format!("[data-dcc-ref=\"{ref_id}\"]"))
            .unwrap_or_else(|_| "\"\"".into())
    }
}

/// Derive the public label for an AX node. An `aria-label` overrides the
/// computed `name.value`, but visual-text callers may address the element by
/// its suppressed contents; include both so either lookup finds the ref.
fn css_escape_ident(id: &str) -> String {
    id.chars()
        .flat_map(|ch| {
            if ch.is_ascii_alphanumeric() || ch == '-' || ch == '_' {
                vec![ch]
            } else {
                format!("\\{:x} ", ch as u32).chars().collect()
            }
        })
        .collect()
}

fn ax_ref_label(node: &Value) -> String {
    let ax_name = node
        .pointer("/name/value")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let contents = node
        .pointer("/name/sources")
        .and_then(Value::as_array)
        .and_then(|sources| {
            sources
                .iter()
                .find(|source| source["type"] == "contents" && source["superseded"] == true)
                .and_then(|source| source.pointer("/value/value"))
                .and_then(Value::as_str)
        })
        .unwrap_or_default()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let label = if !contents.is_empty() && !ax_name.contains(&contents) {
        format!("{ax_name} {contents}")
    } else {
        ax_name
    };
    label.chars().take(128).collect()
}
