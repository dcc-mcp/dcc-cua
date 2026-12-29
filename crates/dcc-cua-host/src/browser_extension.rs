use std::collections::HashMap;
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tokio::sync::{Mutex, mpsc, oneshot};
use uuid::Uuid;

use crate::{
    HostError, HostEvidencePublication, HostProtocolErrorCode, HostSession, MAX_REQUEST_ID_CHARS,
    Request, authorized_session,
};

mod cdp_enhanced;
mod open_tabs;
mod tab_group_lookup;

use cdp_enhanced::CdpEnhancedCommand;
pub use cdp_enhanced::{is_cdp_enhanced_command, validate_cdp_enhanced_command};
use open_tabs::TaskOpenTabCommand;
pub use open_tabs::{is_browser_open_tab_command, validate_browser_open_tab_command};
use tab_group_lookup::TaskTabGroupLookup;
pub use tab_group_lookup::{
    is_browser_task_group_lookup, valid_extension_tab_id, validate_browser_task_group_lookup,
};

const EXTENSION_SCHEMA: &str = "dcc-cua.browser-extension.v1";
const EXTENSION_PROTOCOL_VERSION: u64 = 1;
const MAX_EXTENSION_CALL_TIMEOUT_MS: u64 = 30_000;
const PROVIDER_STALE_AFTER: Duration = Duration::from_secs(15);
const PROVIDER_QUEUE_CAPACITY: usize = 16;

#[derive(Clone)]
pub(super) struct BrowserExtensionRegistry {
    providers: Arc<Mutex<HashMap<String, Arc<Provider>>>>,
}

struct Provider {
    owner: Mutex<Option<String>>,
    secret: String,
    extension_id: String,
    extension_version: String,
    invocation_origin: String,
    browser_process_id: u32,
    native_window: Option<u64>,
    pairing: ExtensionPairing,
    capabilities: Vec<String>,
    commands_tx: mpsc::Sender<Value>,
    commands_rx: Mutex<mpsc::Receiver<Value>>,
    pending: Mutex<HashMap<String, oneshot::Sender<Value>>>,
    last_seen: Mutex<Instant>,
}

#[derive(Debug, Clone)]
struct ExtensionPairing {
    session_nonce: String,
    tab_id: u64,
    window_id: u64,
    origin: String,
    document_id: String,
}

pub(super) fn browser_extension_registry() -> BrowserExtensionRegistry {
    static REGISTRY: OnceLock<BrowserExtensionRegistry> = OnceLock::new();
    REGISTRY.get_or_init(BrowserExtensionRegistry::new).clone()
}

#[derive(Debug, Clone)]
pub(super) struct ResidentExtensionBinding {
    pub(super) process_id: u32,
    pub(super) window_handle: u64,
    pub(super) window_capability: String,
}

fn resident_extension_bindings()
-> &'static std::sync::Mutex<HashMap<String, ResidentExtensionBinding>> {
    static BINDINGS: OnceLock<std::sync::Mutex<HashMap<String, ResidentExtensionBinding>>> =
        OnceLock::new();
    BINDINGS.get_or_init(|| std::sync::Mutex::new(HashMap::new()))
}

pub(super) struct ResidentExtensionBindingGuard {
    session_id: String,
}

impl Drop for ResidentExtensionBindingGuard {
    fn drop(&mut self) {
        if let Ok(mut guard) = resident_extension_bindings().lock() {
            guard.remove(&self.session_id);
        }
    }
}

pub(super) fn register_resident_extension_binding(
    session_id: String,
    process_id: u32,
    window_handle: u64,
    window_capability: String,
) -> ResidentExtensionBindingGuard {
    if let Ok(mut guard) = resident_extension_bindings().lock() {
        guard.insert(
            session_id.clone(),
            ResidentExtensionBinding {
                process_id,
                window_handle,
                window_capability,
            },
        );
    }
    ResidentExtensionBindingGuard { session_id }
}

pub(super) fn unique_resident_extension_binding(
    process_id: u32,
    window_handle: u64,
) -> Result<Option<ResidentExtensionBinding>, HostError> {
    let guard = resident_extension_bindings().lock().map_err(|_| {
        HostError::Protocol("resident extension binding registry lock poisoned".into())
    })?;
    let mut matches = guard
        .values()
        .filter(|binding| {
            binding.process_id == process_id && binding.window_handle == window_handle
        })
        .cloned();
    let first = matches.next();
    if matches.next().is_some() {
        return Err(HostError::Protocol(
            "multiple active resident extension tasks match this browser window; revoke ambiguity and pair again"
                .into(),
        ));
    }
    Ok(first)
}

/// Task-scoped browser-extension state for MCP/task-jsonl sessions routed to a
/// Resident Host. Enforces the exact same origin, capability, foreground-window,
/// one-shot observation, and revocable task-lease checks as an embedded Host.
pub struct ResidentBrowserExtensionState {
    session_id: String,
    task_grant_id: String,
    window_capability: String,
    target_process_id: u32,
    target_window_handle: u64,
    allow_browser_input: bool,
    allowed_browser_origins: Vec<String>,
    lease: crate::task_authorization::TrustedTaskAuthorizationLease,
    observation: Option<crate::extension_input::ExtensionObservation>,
}

impl ResidentBrowserExtensionState {
    #[allow(clippy::too_many_arguments)]
    pub async fn new(
        authorization_host: &dyn crate::TrustedTaskAuthorizationHost,
        connection_id: &str,
        authorization_id: &str,
        session_id: String,
        task_grant_id: String,
        application_label: &str,
        window_capability: String,
        target_process_id: u32,
        target_window_handle: u64,
        allow_browser_input: bool,
        allowed_browser_origins: Vec<String>,
    ) -> Result<Self, HostError> {
        let lease = crate::task_authorization::issue_task_authorization(
            Some(authorization_host),
            crate::task_authorization::TaskAuthorizationBinding::window(
                connection_id,
                authorization_id,
                &session_id,
                &task_grant_id,
                application_label,
                &window_capability,
                crate::action_confirmation::ConfirmationWindowIdentity {
                    process_id: target_process_id,
                    window_handle: target_window_handle,
                },
            ),
        )
        .await?;
        Ok(Self {
            session_id,
            task_grant_id,
            window_capability,
            target_process_id,
            target_window_handle,
            allow_browser_input,
            allowed_browser_origins,
            lease,
            observation: None,
        })
    }

    pub async fn status(&self) -> Value {
        let mut status = browser_extension_registry()
            .status_for_process(self.target_process_id)
            .await;
        status["window_binding"] = json!({
            "process_id": self.target_process_id,
            "window_handle": self.target_window_handle,
        });
        status
    }

    /// Authorize an exact-origin `browser_extension_pair` attempt against the
    /// revocable task lease before touching browser toolbar UI.
    pub async fn authorize_pair(
        &self,
        authorization_host: &dyn crate::TrustedTaskAuthorizationHost,
        expected_origin: &str,
    ) -> Result<(), HostError> {
        if !self
            .allowed_browser_origins
            .iter()
            .any(|origin| origin == expected_origin)
        {
            return Err(HostError::coded_protocol(
                HostProtocolErrorCode::TaskAuthorizationDenied,
                "expected_origin is outside the task's allowed_browser_origins",
            ));
        }
        if !self.allow_browser_input {
            return Err(HostError::coded_protocol(
                HostProtocolErrorCode::BrowserInputNotGranted,
                "browser input is not granted for the logical task session",
            ));
        }
        let confirmation =
            crate::action_confirmation::TrustedActionConfirmationRequest::for_bound_window_action_value(
                crate::action_confirmation::ConfirmationBinding::window(
                    &self.session_id,
                    &self.task_grant_id,
                    &self.window_capability,
                    crate::action_confirmation::ConfirmationWindowIdentity {
                        process_id: self.target_process_id,
                        window_handle: self.target_window_handle,
                    },
                    "browser-extension-pair",
                    None,
                ),
                "browser_extension_input",
                json!({
                    "action": "browser_extension_pair",
                    "browser_origin": expected_origin,
                }),
            )?;
        let outcome = crate::task_authorization::authorize_task_scoped_action(
            Some(authorization_host),
            Some(&self.lease),
            &confirmation,
        )
        .await;
        if outcome != crate::task_authorization::TaskAuthorizationOutcome::Allowed {
            return Err(HostError::coded_protocol(
                HostProtocolErrorCode::TaskAuthorizationDenied,
                "browser_extension_pair is outside or revoked from the trusted task authorization",
            ));
        }
        Ok(())
    }

    /// Enforce local revocable task authorization and one-shot snapshot fencing
    /// before forwarding a `browser_extension_call` to a Resident Host relay.
    #[allow(clippy::too_many_arguments)]
    pub async fn authorize_remote_call(
        &mut self,
        authorization_host: &dyn crate::TrustedTaskAuthorizationHost,
        provider_id: &str,
        expected_origin: &str,
        method: &str,
        params: &Value,
    ) -> Result<(), HostError> {
        if !self
            .allowed_browser_origins
            .iter()
            .any(|origin| origin == expected_origin)
        {
            return Err(HostError::coded_protocol(
                HostProtocolErrorCode::TaskAuthorizationDenied,
                "expected_origin is outside the task's allowed_browser_origins",
            ));
        }
        if is_browser_task_group_lookup(method) {
            return TaskTabGroupLookup::parse(method, params)?.require_origin(|origin| {
                self.allowed_browser_origins
                    .iter()
                    .any(|allowed| allowed == origin)
            });
        }
        if is_browser_open_tab_command(method) {
            let command = TaskOpenTabCommand::parse(method, params)?;
            command.require_origin(|origin| {
                self.allowed_browser_origins
                    .iter()
                    .any(|allowed| allowed == origin)
            })?;
            if command.requires_browser_input() && !self.allow_browser_input {
                return Err(HostError::coded_protocol(
                    HostProtocolErrorCode::BrowserInputNotGranted,
                    "browser input is not granted for the logical task session",
                ));
            }
            if command.requires_browser_input() {
                open_tabs::authorize_tab_control_scope(
                    Some(authorization_host),
                    None,
                    false,
                    Some(&self.lease),
                    &self.session_id,
                    &self.task_grant_id,
                    &self.window_capability,
                    self.target_process_id,
                    self.target_window_handle,
                    expected_origin,
                    command.authorization_action(),
                )
                .await?;
                self.observation = None;
            }
            return Ok(());
        }
        if is_cdp_enhanced_command(method) {
            let command = CdpEnhancedCommand::parse(method, params)?;
            if command.requires_browser_input() && !self.allow_browser_input {
                return Err(HostError::coded_protocol(
                    HostProtocolErrorCode::BrowserInputNotGranted,
                    "browser input is not granted for the logical task session",
                ));
            }
            if command.requires_file_upload_authorization() {
                cdp_enhanced::authorize_cdp_file_upload_scope(
                    Some(authorization_host),
                    None,
                    false,
                    Some(&self.lease),
                    &self.session_id,
                    &self.task_grant_id,
                    &self.window_capability,
                    self.target_process_id,
                    self.target_window_handle,
                    expected_origin,
                )
                .await?;
            } else if command.requires_browser_input() {
                crate::task_authorization::validate_active_task_authorization(
                    Some(authorization_host),
                    Some(&self.lease),
                )
                .await?;
            }
            if command.requires_browser_input() {
                self.observation = None;
            }
            return Ok(());
        }
        if !matches!(
            method,
            "snapshot" | "click" | "type" | "navigate" | "set_input_files" | "reload_extension"
        ) {
            return Err(HostError::Protocol(
                "unsupported task extension method".into(),
            ));
        }
        if matches!(
            method,
            "click" | "type" | "navigate" | "set_input_files" | "unpair" | "reload_extension"
        ) && !self.allow_browser_input
        {
            return Err(HostError::coded_protocol(
                HostProtocolErrorCode::BrowserInputNotGranted,
                "browser input is not granted for the logical task session",
            ));
        }
        if method == "snapshot" {
            self.observation = None;
            return Ok(());
        }
        if method == "reload_extension" {
            self.observation = None;
            return self
                .authorize_pair(authorization_host, expected_origin)
                .await;
        }
        let check = async {
            let observation = self.observation.as_ref().ok_or_else(|| {
                HostError::Protocol("take a fresh task-owned extension snapshot".into())
            })?;
            let action = if method == "set_input_files" {
                let (action, _files) = observation
                    .prepare_set_input_files(provider_id, expected_origin, params)
                    .await?;
                action
            } else {
                observation.action(provider_id, expected_origin, method, params)?
            };
            let confirmation =
                crate::action_confirmation::TrustedActionConfirmationRequest::for_bound_window_action_value(
                    crate::action_confirmation::ConfirmationBinding::window(
                        &self.session_id,
                        &self.task_grant_id,
                        &self.window_capability,
                        crate::action_confirmation::ConfirmationWindowIdentity {
                            process_id: self.target_process_id,
                            window_handle: self.target_window_handle,
                        },
                        params["snapshot_id"].as_str().unwrap_or(""),
                        None,
                    ),
                    "browser_extension_input",
                    action,
                )?;
            let outcome = crate::task_authorization::authorize_task_scoped_action(
                Some(authorization_host),
                Some(&self.lease),
                &confirmation,
            )
            .await;
            if outcome != crate::task_authorization::TaskAuthorizationOutcome::Allowed {
                return Err(HostError::coded_protocol(
                    HostProtocolErrorCode::TaskAuthorizationDenied,
                    "extension action is outside or revoked from the trusted task authorization",
                ));
            }
            Ok(())
        }
        .await;
        self.observation = None;
        check
    }

    /// Record a freshly returned snapshot from a Resident Host extension relay.
    pub fn record_remote_snapshot(
        &mut self,
        provider_id: &str,
        expected_origin: &str,
        response: &Value,
    ) -> Result<(), HostError> {
        let observation = crate::extension_input::ExtensionObservation::new(
            provider_id,
            expected_origin,
            response["result"].clone(),
        )?;
        self.observation = Some(observation);
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn call(
        &mut self,
        authorization_host: &dyn crate::TrustedTaskAuthorizationHost,
        foreground_ready: bool,
        provider_id: &str,
        expected_origin: &str,
        method: &str,
        params: &Value,
        timeout_ms: u64,
    ) -> Result<Value, HostError> {
        if !self
            .allowed_browser_origins
            .iter()
            .any(|origin| origin == expected_origin)
        {
            return Err(HostError::coded_protocol(
                HostProtocolErrorCode::TaskAuthorizationDenied,
                "expected_origin is outside the task's allowed_browser_origins",
            ));
        }
        if is_browser_task_group_lookup(method) {
            let lookup = TaskTabGroupLookup::parse(method, params)?;
            lookup.require_origin(|origin| {
                self.allowed_browser_origins
                    .iter()
                    .any(|allowed| allowed == origin)
            })?;
            let remaining = self
                .lease
                .expires_at_unix_ms
                .saturating_sub(crate::session_events::observed_at_millis());
            return browser_extension_registry()
                .lookup_task_tab_group(
                    provider_id,
                    self.target_process_id,
                    self.target_window_handle,
                    expected_origin,
                    &self.window_capability,
                    method,
                    &lookup,
                    timeout_ms.min(remaining),
                )
                .await;
        }
        if is_cdp_enhanced_command(method) {
            let command = CdpEnhancedCommand::parse(method, params)?;
            if command.requires_browser_input() && !self.allow_browser_input {
                return Err(HostError::coded_protocol(
                    HostProtocolErrorCode::BrowserInputNotGranted,
                    "browser input is not granted for the logical task session",
                ));
            }
            if command.requires_file_upload_authorization() {
                cdp_enhanced::authorize_cdp_file_upload_scope(
                    Some(authorization_host),
                    None,
                    false,
                    Some(&self.lease),
                    &self.session_id,
                    &self.task_grant_id,
                    &self.window_capability,
                    self.target_process_id,
                    self.target_window_handle,
                    expected_origin,
                )
                .await?;
            } else if command.requires_browser_input() {
                crate::task_authorization::validate_active_task_authorization(
                    Some(authorization_host),
                    Some(&self.lease),
                )
                .await?;
            }
            if command.requires_browser_input() {
                self.observation = None;
            }
            let remaining = self
                .lease
                .expires_at_unix_ms
                .saturating_sub(crate::session_events::observed_at_millis());
            return browser_extension_registry()
                .execute_cdp_enhanced_command(
                    provider_id,
                    self.target_process_id,
                    self.target_window_handle,
                    expected_origin,
                    &self.window_capability,
                    method,
                    &command,
                    timeout_ms.min(remaining),
                )
                .await;
        }
        if !matches!(
            method,
            "snapshot" | "click" | "type" | "navigate" | "set_input_files" | "reload_extension"
        ) {
            return Err(HostError::Protocol(
                "unsupported task extension method".into(),
            ));
        }
        if matches!(
            method,
            "click" | "type" | "navigate" | "set_input_files" | "unpair" | "reload_extension"
        ) && !self.allow_browser_input
        {
            return Err(HostError::coded_protocol(
                HostProtocolErrorCode::BrowserInputNotGranted,
                "browser input is not granted for the logical task session",
            ));
        }
        let registry = browser_extension_registry();
        registry
            .claim(
                provider_id,
                self.target_process_id,
                self.target_window_handle,
                expected_origin,
                &self.window_capability,
            )
            .await?;
        if method == "navigate" {
            registry.require_navigation_capability(provider_id).await?;
        }
        if method == "set_input_files" {
            registry
                .require_set_input_files_capability(provider_id)
                .await?;
        }
        if method == "reload_extension" {
            registry.require_reload_capability(provider_id).await?;
            self.authorize_pair(authorization_host, expected_origin)
                .await?;
            self.observation = None;
            let remaining = self
                .lease
                .expires_at_unix_ms
                .saturating_sub(crate::session_events::observed_at_millis());
            let response = registry
                .call_with_upload_files(
                    provider_id,
                    expected_origin,
                    self.target_process_id,
                    method,
                    &json!({}),
                    None,
                    timeout_ms.min(remaining),
                )
                .await;
            registry.providers.lock().await.remove(provider_id);
            return response;
        }
        let mut validated_upload_files = None;
        if method != "snapshot" {
            let authorized = async {
                if !foreground_ready {
                    return Err(HostError::Protocol(
                        "extension input requires a foreground ready exact window".into(),
                    ));
                }
                let observation = self.observation.as_ref().ok_or_else(|| {
                    HostError::Protocol("take a fresh task-owned extension snapshot".into())
                })?;
                let (action, upload_files) = if method == "set_input_files" {
                    let (action, files) = observation
                        .prepare_set_input_files(provider_id, expected_origin, params)
                        .await?;
                    (action, Some(files))
                } else {
                    let action =
                        observation.action(provider_id, expected_origin, method, params)?;
                    (action, None)
                };
                let confirmation =
                    crate::action_confirmation::TrustedActionConfirmationRequest::for_bound_window_action_value(
                        crate::action_confirmation::ConfirmationBinding::window(
                            &self.session_id,
                            &self.task_grant_id,
                            &self.window_capability,
                            crate::action_confirmation::ConfirmationWindowIdentity {
                                process_id: self.target_process_id,
                                window_handle: self.target_window_handle,
                            },
                            params["snapshot_id"].as_str().unwrap_or(""),
                            None,
                        ),
                        "browser_extension_input",
                        action,
                    )?;
                let outcome = crate::task_authorization::authorize_task_scoped_action(
                    Some(authorization_host),
                    Some(&self.lease),
                    &confirmation,
                )
                .await;
                let action_outcome = match outcome {
                    crate::task_authorization::TaskAuthorizationOutcome::Allowed => {
                        crate::ActionConfirmationOutcome::Allowed
                    }
                    crate::task_authorization::TaskAuthorizationOutcome::OutOfScope => {
                        crate::ActionConfirmationOutcome::TaskAuthorizationOutOfScope
                    }
                    crate::task_authorization::TaskAuthorizationOutcome::Expired => {
                        crate::ActionConfirmationOutcome::TaskAuthorizationExpired
                    }
                    crate::task_authorization::TaskAuthorizationOutcome::Revoked => {
                        crate::ActionConfirmationOutcome::TaskAuthorizationRevoked
                    }
                    crate::task_authorization::TaskAuthorizationOutcome::Required
                    | crate::task_authorization::TaskAuthorizationOutcome::NotConfigured => {
                        crate::ActionConfirmationOutcome::TaskAuthorizationRequired
                    }
                };
                if action_outcome != crate::ActionConfirmationOutcome::Allowed {
                    let refusal = crate::request_contract::action_confirmation_refusal(action_outcome).0;
                    return Err(HostError::Protocol(
                        refusal["error"]
                            .as_str()
                            .unwrap_or("task_authorization_required")
                            .into(),
                    ));
                }
                Ok(upload_files)
            }
            .await;
            match authorized {
                Ok(files) => validated_upload_files = files,
                Err(error) => {
                    self.observation = None;
                    return Err(error);
                }
            }
        }
        self.observation = None;
        let remaining = self
            .lease
            .expires_at_unix_ms
            .saturating_sub(crate::session_events::observed_at_millis());
        let timeout_ms = timeout_ms.min(remaining);
        let response = registry
            .call_with_upload_files(
                provider_id,
                expected_origin,
                self.target_process_id,
                method,
                params,
                validated_upload_files.as_deref(),
                timeout_ms,
            )
            .await;
        if method == "navigate" && navigation_provider_must_revoke(&response) {
            registry.providers.lock().await.remove(provider_id);
        }
        if let Ok(value) = &response {
            if method == "snapshot" {
                let observation = crate::extension_input::ExtensionObservation::new(
                    provider_id,
                    expected_origin,
                    value["result"].clone(),
                )?;
                self.observation = Some(observation);
            } else {
                self.observation = None;
            }
        }
        response
    }
}

pub(super) enum RoutedBrowserExtensionRequest {
    Unhandled(Box<Request>),
    Handled(Result<(Value, Option<Vec<u8>>), HostError>),
}

pub(super) async fn route_host_request(
    request: Request,
    sessions: &mut HashMap<String, HostSession>,
    buddy_client: &crate::request_handler::buddy::BuddyClient,
    reconnect_name: Option<&str>,
    services: &crate::HostSecurityServices,
) -> RoutedBrowserExtensionRequest {
    let result = match request {
        Request::BrowserExtensionTransportBinding {} => services
            .extension_window
            .map(|(pid, hwnd)| json!({"process_id":pid,"window_handle":hwnd}))
            .ok_or_else(|| HostError::Protocol("not a task-owned provider endpoint".into())),
        Request::BrowserExtensionResidentBinding {
            browser_process_id,
            browser_window_handle,
        } => {
            if services.extension_transport_only {
                return RoutedBrowserExtensionRequest::Handled(Err(HostError::Protocol(
                    "provider transport does not serve resident session bindings".into(),
                )));
            }
            match unique_resident_extension_binding(browser_process_id, browser_window_handle) {
                Ok(Some(binding)) => Ok(json!({
                    "matched": true,
                    "process_id": binding.process_id,
                    "window_handle": binding.window_handle,
                })),
                Ok(None) => Ok(json!({
                    "matched": false,
                    "process_id": browser_process_id,
                    "window_handle": browser_window_handle,
                })),
                Err(error) => Err(error),
            }
        }
        Request::RegisterBrowserExtension {
            hello,
            invocation_origin,
            browser_process_id,
            browser_window_handle,
        } => {
            let owner_owned: Option<String>;
            let owner = if let Some(expected) = services.extension_window {
                if Some(expected)
                    != browser_window_handle.map(|window| (browser_process_id, window))
                {
                    return RoutedBrowserExtensionRequest::Handled(Err(HostError::Protocol(
                        "provider window does not match task endpoint".into(),
                    )));
                }
                services.extension_owner.as_deref()
            } else {
                let Some(window_handle) = browser_window_handle else {
                    return RoutedBrowserExtensionRequest::Handled(Err(HostError::Protocol(
                        "resident extension registration requires an exact browser_window_handle"
                            .into(),
                    )));
                };
                match unique_resident_extension_binding(browser_process_id, window_handle) {
                    Ok(Some(binding)) => {
                        owner_owned = Some(binding.window_capability);
                        owner_owned.as_deref()
                    }
                    Ok(None) => {
                        return RoutedBrowserExtensionRequest::Handled(Err(HostError::Protocol(
                            "no active resident extension session matches this browser window"
                                .into(),
                        )));
                    }
                    Err(error) => return RoutedBrowserExtensionRequest::Handled(Err(error)),
                }
            };
            browser_extension_registry()
                .register_with_window(
                    &hello,
                    &invocation_origin,
                    browser_process_id,
                    browser_window_handle,
                    owner,
                )
                .await
        }
        Request::BrowserExtensionNext {
            provider_id,
            provider_secret,
            timeout_ms,
        } => {
            browser_extension_registry()
                .next_command(&provider_id, &provider_secret, timeout_ms)
                .await
        }
        Request::CompleteBrowserExtension {
            provider_id,
            provider_secret,
            response,
        } => {
            browser_extension_registry()
                .complete(&provider_id, &provider_secret, response)
                .await
        }
        Request::UnregisterBrowserExtension {
            provider_id,
            provider_secret,
        } => {
            browser_extension_registry()
                .unregister(&provider_id, &provider_secret)
                .await
        }
        Request::BrowserExtensionStatus {
            session_id,
            task_grant_id,
            window_capability,
        } => {
            let host =
                match authorized_session(sessions, &session_id, &task_grant_id, &window_capability)
                    .await
                {
                    Ok(host) => host,
                    Err(error) => return RoutedBrowserExtensionRequest::Handled(Err(error)),
                };
            if let Err(error) = host.require_task_authorized_method("browser_extension_status") {
                return RoutedBrowserExtensionRequest::Handled(Err(error));
            }
            let mut status = browser_extension_registry()
                .status_for_process(host.target_process_id)
                .await;
            status["window_binding"] = json!({
                "process_id": host.target_process_id,
                "window_handle": host.target_window_handle,
            });
            Ok(status)
        }
        Request::BrowserExtensionCall {
            session_id,
            task_grant_id,
            window_capability,
            provider_id,
            expected_origin,
            method,
            params,
            timeout_ms,
        } => {
            let host =
                match authorized_session(sessions, &session_id, &task_grant_id, &window_capability)
                    .await
                {
                    Ok(host) => host,
                    Err(error) => return RoutedBrowserExtensionRequest::Handled(Err(error)),
                };
            if let Err(error) = host.require_task_authorized_method("browser_extension_call") {
                return RoutedBrowserExtensionRequest::Handled(Err(error));
            }
            if let Err(error) = host.require_allowed_browser_origin(&expected_origin) {
                return RoutedBrowserExtensionRequest::Handled(Err(error));
            }
            if host.task_authorization.is_none()
                && host.allow_browser_extension
                && !host
                    .allowed_browser_origins
                    .iter()
                    .any(|allowed| allowed == &expected_origin)
            {
                return RoutedBrowserExtensionRequest::Handled(Err(HostError::coded_protocol(
                    HostProtocolErrorCode::TaskAuthorizationDenied,
                    "the browser origin is outside the resident session's allowed_browser_origins",
                )));
            }
            if is_browser_task_group_lookup(&method) {
                let lookup = async {
                    let lookup = TaskTabGroupLookup::parse(&method, &params)?;
                    lookup.require_origin(|origin| {
                        host.require_allowed_browser_origin(origin).is_ok()
                            && (host.task_authorization.is_some()
                                || host
                                    .allowed_browser_origins
                                    .iter()
                                    .any(|item| item == origin))
                    })?;
                    let remaining = host
                        .task_authorization
                        .as_ref()
                        .map_or(timeout_ms, |lease| {
                            lease
                                .expires_at_unix_ms
                                .saturating_sub(crate::session_events::observed_at_millis())
                        });
                    browser_extension_registry()
                        .lookup_task_tab_group(
                            &provider_id,
                            host.target_process_id,
                            host.target_window_handle,
                            &expected_origin,
                            &host.capability,
                            &method,
                            &lookup,
                            timeout_ms.min(remaining),
                        )
                        .await
                }
                .await;
                return RoutedBrowserExtensionRequest::Handled(lookup.map(|value| (value, None)));
            }
            if is_browser_open_tab_command(&method) {
                let outcome = async {
                    let command = TaskOpenTabCommand::parse(&method, &params)?;
                    command.require_origin(|origin| {
                        host.require_allowed_browser_origin(origin).is_ok()
                            && (host.task_authorization.is_some()
                                || host
                                    .allowed_browser_origins
                                    .iter()
                                    .any(|item| item == origin))
                    })?;
                    if command.requires_browser_input() && !host.allow_browser_input {
                        return Err(HostError::coded_protocol(
                            HostProtocolErrorCode::BrowserInputNotGranted,
                            "browser input is not granted for the logical task session",
                        ));
                    }
                    if command.requires_browser_input() {
                        open_tabs::authorize_tab_control_scope(
                            services.task_authorization_host.as_deref(),
                            services.confirmation_host.as_deref(),
                            host.allow_trusted_confirmation,
                            host.task_authorization.as_ref(),
                            &session_id,
                            &task_grant_id,
                            &window_capability,
                            host.target_process_id,
                            host.target_window_handle,
                            &expected_origin,
                            command.authorization_action(),
                        )
                        .await?;
                    }
                    let remaining = host
                        .task_authorization
                        .as_ref()
                        .map_or(timeout_ms, |lease| {
                            lease
                                .expires_at_unix_ms
                                .saturating_sub(crate::session_events::observed_at_millis())
                        });
                    let result = browser_extension_registry()
                        .execute_task_open_tab_command(
                            &provider_id,
                            host.target_process_id,
                            host.target_window_handle,
                            &expected_origin,
                            &host.capability,
                            &method,
                            &command,
                            timeout_ms.min(remaining),
                        )
                        .await;
                    if command.requires_browser_input() {
                        host.invalidate_observations();
                    }
                    result
                }
                .await;
                return RoutedBrowserExtensionRequest::Handled(outcome.map(|value| (value, None)));
            }
            if is_cdp_enhanced_command(&method) {
                let outcome = async {
                    let command = CdpEnhancedCommand::parse(&method, &params)?;
                    if command.requires_browser_input() && !host.allow_browser_input {
                        return Err(HostError::coded_protocol(
                            HostProtocolErrorCode::BrowserInputNotGranted,
                            "browser input is not granted for the logical task session",
                        ));
                    }
                    if command.requires_file_upload_authorization() {
                        let resident_preauthorized = host.task_authorization.is_none()
                            && services.task_authorization_host.is_none()
                            && services.confirmation_host.is_none()
                            && host.allow_browser_extension;
                        if !resident_preauthorized {
                            cdp_enhanced::authorize_cdp_file_upload_scope(
                                services.task_authorization_host.as_deref(),
                                services.confirmation_host.as_deref(),
                                host.allow_trusted_confirmation,
                                host.task_authorization.as_ref(),
                                &session_id,
                                &task_grant_id,
                                &window_capability,
                                host.target_process_id,
                                host.target_window_handle,
                                &expected_origin,
                            )
                            .await?;
                        }
                    }
                    let remaining = host
                        .task_authorization
                        .as_ref()
                        .map_or(timeout_ms, |lease| {
                            lease
                                .expires_at_unix_ms
                                .saturating_sub(crate::session_events::observed_at_millis())
                        });
                    if command.requires_browser_input() {
                        host.invalidate_observations();
                    }
                    browser_extension_registry()
                        .execute_cdp_enhanced_command(
                            &provider_id,
                            host.target_process_id,
                            host.target_window_handle,
                            &expected_origin,
                            &host.capability,
                            &method,
                            &command,
                            timeout_ms.min(remaining),
                        )
                        .await
                }
                .await;
                return RoutedBrowserExtensionRequest::Handled(outcome.map(|value| (value, None)));
            }
            if !matches!(
                method.as_str(),
                "snapshot" | "click" | "type" | "navigate" | "set_input_files" | "reload_extension"
            ) {
                return RoutedBrowserExtensionRequest::Handled(Err(HostError::Protocol(
                    "unsupported task extension method".into(),
                )));
            }
            if matches!(
                method.as_str(),
                "click" | "type" | "navigate" | "set_input_files" | "unpair" | "reload_extension"
            ) && !host.allow_browser_input
            {
                return RoutedBrowserExtensionRequest::Handled(Err(HostError::coded_protocol(
                    HostProtocolErrorCode::BrowserInputNotGranted,
                    "browser input is not granted for the logical task session",
                )));
            }
            let registry = browser_extension_registry();
            if let Err(error) = registry
                .claim(
                    &provider_id,
                    host.target_process_id,
                    host.target_window_handle,
                    &expected_origin,
                    &host.capability,
                )
                .await
            {
                return RoutedBrowserExtensionRequest::Handled(Err(error));
            }
            if method == "navigate"
                && let Err(error) = registry.require_navigation_capability(&provider_id).await
            {
                return RoutedBrowserExtensionRequest::Handled(Err(error));
            }
            if method == "set_input_files"
                && let Err(error) = registry
                    .require_set_input_files_capability(&provider_id)
                    .await
            {
                return RoutedBrowserExtensionRequest::Handled(Err(error));
            }
            if method == "reload_extension" {
                if let Err(error) = registry.require_reload_capability(&provider_id).await {
                    return RoutedBrowserExtensionRequest::Handled(Err(error));
                }
                let resident_preauthorized = host.task_authorization.is_none()
                    && services.task_authorization_host.is_none()
                    && services.confirmation_host.is_none()
                    && host.allow_browser_extension;
                if !resident_preauthorized
                    && let Err(error) = crate::extension_input::authorize(
                        host,
                        services,
                        &session_id,
                        json!({
                            "action": "browser_extension_pair",
                            "browser_origin": expected_origin,
                        }),
                        "browser-extension-reload",
                    )
                    .await
                {
                    host.invalidate_observations();
                    return RoutedBrowserExtensionRequest::Handled(Err(error));
                }
                host.invalidate_observations();
                let remaining = host
                    .task_authorization
                    .as_ref()
                    .map(|lease| {
                        lease
                            .expires_at_unix_ms
                            .saturating_sub(crate::session_events::observed_at_millis())
                    })
                    .unwrap_or(timeout_ms);
                let response = registry
                    .call_with_upload_files(
                        &provider_id,
                        &expected_origin,
                        host.target_process_id,
                        &method,
                        &json!({}),
                        None,
                        timeout_ms.min(remaining),
                    )
                    .await;
                registry.providers.lock().await.remove(&provider_id);
                return RoutedBrowserExtensionRequest::Handled(response.map(|value| (value, None)));
            }
            let mut validated_upload_files = None;
            if method != "snapshot" {
                let authorized = async {
                    let state = host.session.window_state().await?;
                    host.observe_target_state(&state);
                    host.refresh_input_readiness();
                    let available =
                        dcc_cua_core::ComputerUseTargetAvailability::from_window_state(&state);
                    if !available.foreground
                        || available.status != dcc_cua_core::ComputerUseTargetStatus::Available
                        || host.input_events.current().status
                            != dcc_cua_core::ComputerUseInputStatus::Ready
                    {
                        return Err(HostError::Protocol(
                            "extension input requires a foreground ready exact window".into(),
                        ));
                    }
                    host.require_current_browser_evidence_epoch()?;
                    let observation = host.extension_observation.as_ref().ok_or_else(|| {
                        HostError::Protocol("take a fresh task-owned extension snapshot".into())
                    })?;
                    let (action, upload_files) = if method == "set_input_files" {
                        let (action, files) = observation
                            .prepare_set_input_files(&provider_id, &expected_origin, &params)
                            .await?;
                        (action, Some(files))
                    } else {
                        let action =
                            observation.action(&provider_id, &expected_origin, &method, &params)?;
                        (action, None)
                    };
                    let resident_preauthorized = host.task_authorization.is_none()
                        && services.task_authorization_host.is_none()
                        && services.confirmation_host.is_none()
                        && host.allow_browser_extension;
                    if !resident_preauthorized {
                        crate::extension_input::authorize(
                            host,
                            services,
                            &session_id,
                            action,
                            params["snapshot_id"].as_str().unwrap_or(""),
                        )
                        .await?;
                    }
                    Ok(upload_files)
                }
                .await;
                match authorized {
                    Ok(files) => validated_upload_files = files,
                    Err(error) => {
                        host.invalidate_observations();
                        return RoutedBrowserExtensionRequest::Handled(Err(error));
                    }
                }
            }
            // Consume evidence even on timeout: a dispatched action may already have happened.
            host.invalidate_observations();
            let remaining = host
                .task_authorization
                .as_ref()
                .map(|lease| {
                    lease
                        .expires_at_unix_ms
                        .saturating_sub(crate::session_events::observed_at_millis())
                })
                .unwrap_or(timeout_ms);
            let timeout_ms = timeout_ms.min(remaining);
            // Extension calls have their own method, target and origin checks
            // above. Recover the actor only after those checks have succeeded.
            use crate::request_handler::buddy;
            if let Some(name) = reconnect_name
                && buddy_client.is_connected()
                && host
                    .agent_buddy
                    .as_ref()
                    .is_some_and(|actor| !actor.lease_alive())
            {
                buddy::reattach_actor(host, buddy_client, name).await;
            }
            let begin = || {
                let observe = if method == "snapshot" {
                    buddy::ObserveGuard::begin_semantic(
                        buddy_client,
                        &session_id,
                        Some(buddy::host_target_ref(host)),
                    )
                } else {
                    None
                };
                let interaction = if method != "snapshot" {
                    buddy::InteractionGuard::begin_browser_extension_call(
                        buddy_client,
                        &session_id,
                        buddy::host_target_ref(host),
                        &method,
                        &params,
                    )
                } else {
                    None
                };
                (observe, interaction)
            };
            let (observe, interaction) = match &host.agent_buddy {
                Some(actor) => buddy::DISPATCHED_FEEDBACK.sync_scope(actor.activity(), begin),
                None => begin(),
            };
            let response = registry
                .call_with_upload_files(
                    &provider_id,
                    &expected_origin,
                    host.target_process_id,
                    &method,
                    &params,
                    validated_upload_files.as_deref(),
                    timeout_ms,
                )
                .await;
            // The interaction settles on the transport result. The snapshot
            // observe guard settles only after the observation is validated and
            // published — otherwise a rejected observation would show Done in
            // Buddy while the Host never publishes evidence.
            if let Some(guard) = interaction {
                guard.finish(response.is_ok());
            }
            if method == "navigate" && navigation_provider_must_revoke(&response) {
                // The target document/pairing is no longer reusable, including
                // when delivery or completion became unknown. Never remove a
                // replacement provider created by a later explicit pairing.
                registry.providers.lock().await.remove(&provider_id);
            }
            if let Ok(value) = &response {
                if method == "snapshot" {
                    let observation = match crate::extension_input::ExtensionObservation::new(
                        &provider_id,
                        &expected_origin,
                        value["result"].clone(),
                    ) {
                        Ok(observation) => observation,
                        Err(error) => {
                            if let Some(guard) = observe {
                                guard.finish(false);
                            }
                            return RoutedBrowserExtensionRequest::Handled(Err(error));
                        }
                    };
                    host.synchronize_action_evidence_epoch_with(
                        HostEvidencePublication::BrowserSnapshot,
                    );
                    host.extension_observation = Some(observation);
                    if let Some(guard) = observe {
                        guard.finish(true);
                    }
                } else {
                    host.invalidate_observations();
                }
            } else if let Some(guard) = observe {
                guard.finish(false);
            }
            response
        }
        Request::BrowserExtensionPair {
            session_id,
            task_grant_id,
            window_capability,
            expected_origin,
            expected_tab_id,
            extension_name,
            activate_if_needed,
            timeout_ms,
        } => {
            let host =
                match authorized_session(sessions, &session_id, &task_grant_id, &window_capability)
                    .await
                {
                    Ok(host) => host,
                    Err(error) => return RoutedBrowserExtensionRequest::Handled(Err(error)),
                };
            if host.task_authorization.is_none()
                && host.allow_browser_extension
                && !host
                    .allowed_browser_origins
                    .iter()
                    .any(|allowed| allowed == &expected_origin)
            {
                return RoutedBrowserExtensionRequest::Handled(Err(HostError::coded_protocol(
                    HostProtocolErrorCode::TaskAuthorizationDenied,
                    "the browser origin is outside the resident session's allowed_browser_origins",
                )));
            }
            let name = extension_name
                .as_deref()
                .map(str::trim)
                .filter(|value| !value.is_empty() && value.len() <= 128)
                .unwrap_or(crate::browser_extension_pair::DEFAULT_EXTENSION_NAME);
            crate::browser_extension_pair::execute_browser_extension_pair(
                host,
                services,
                &session_id,
                &expected_origin,
                expected_tab_id,
                name,
                activate_if_needed,
                timeout_ms,
            )
            .await
        }
        request => return RoutedBrowserExtensionRequest::Unhandled(Box::new(request)),
    };
    RoutedBrowserExtensionRequest::Handled(result.map(|response| (response, None)))
}

async fn exchange_provider_command(
    provider: &Provider,
    method: &str,
    mut command: serde_json::Map<String, Value>,
    timeout_ms: u64,
) -> Result<Value, HostError> {
    let request_id = Uuid::new_v4().to_string();
    command.insert("schema".into(), Value::String(EXTENSION_SCHEMA.into()));
    command.insert("request_id".into(), Value::String(request_id.clone()));
    command.insert("method".into(), Value::String(method.into()));
    command.insert(
        "session_nonce".into(),
        Value::String(provider.pairing.session_nonce.clone()),
    );
    command.insert("tab_id".into(), Value::from(provider.pairing.tab_id));
    command.insert(
        "_dcc_deadline_unix_ms".into(),
        Value::from(crate::session_events::observed_at_millis().saturating_add(timeout_ms)),
    );
    if method == "navigate" {
        command.insert(
            "deadline_unix_ms".into(),
            command["_dcc_deadline_unix_ms"].clone(),
        );
    }
    if let Some(owner) = provider.owner.lock().await.as_ref() {
        command.insert(
            "_dcc_task_owner".into(),
            Value::String(format!("{:x}", Sha256::digest(owner.as_bytes()))),
        );
    }
    let (sender, receiver) = oneshot::channel();
    provider
        .pending
        .lock()
        .await
        .insert(request_id.clone(), sender);
    if !matches!(
        tokio::time::timeout(
            Duration::from_millis(timeout_ms),
            provider.commands_tx.send(Value::Object(command))
        )
        .await,
        Ok(Ok(()))
    ) {
        provider.pending.lock().await.remove(&request_id);
        return Err(HostError::Protocol(
            "browser extension provider disconnected".into(),
        ));
    }
    let response = match tokio::time::timeout(Duration::from_millis(timeout_ms), receiver).await {
        Ok(Ok(response)) => response,
        Ok(Err(_)) => {
            provider.pending.lock().await.remove(&request_id);
            return Err(HostError::Protocol(
                "browser extension provider dropped the pending call".into(),
            ));
        }
        Err(_) => {
            provider.pending.lock().await.remove(&request_id);
            return Err(HostError::Protocol(
                if method == "navigate" { "navigation_outcome_unknown: navigation may have been dispatched; re-pair before further work" } else { "browser extension call timed out" }.into(),
            ));
        }
    };
    if response["schema"] != EXTENSION_SCHEMA || response["type"] != "response" {
        return Err(HostError::Protocol(
            "browser extension returned an invalid response envelope".into(),
        ));
    }
    if response["ok"] == false {
        let code = response["error"]["code"]
            .as_str()
            .unwrap_or("browser_extension_error");
        let message = response["error"]["message"]
            .as_str()
            .unwrap_or("browser extension call failed");
        return Err(HostError::Protocol(format!("{code}: {message}")));
    }
    Ok(response)
}

pub(super) fn navigation_provider_must_revoke(result: &Result<Value, HostError>) -> bool {
    if let Err(HostError::Protocol(message)) = result {
        let code = message.split(':').next().unwrap_or("");
        if matches!(
            code,
            "navigation_unsupported"
                | "target_not_foreground"
                | "stale_observation"
                | "command_expired"
                | "navigation_target_refused"
                | "navigation_cancelled"
        ) {
            return false;
        }
    }
    true
}

impl BrowserExtensionRegistry {
    async fn require_navigation_capability(&self, provider_id: &str) -> Result<(), HostError> {
        if !self
            .provider(provider_id)
            .await?
            .capabilities
            .iter()
            .any(|capability| capability == "tab_navigation_v1")
        {
            return Err(HostError::Protocol(
                "navigation_unsupported: paired extension lacks tab_navigation_v1".into(),
            ));
        }
        Ok(())
    }

    async fn require_set_input_files_capability(&self, provider_id: &str) -> Result<(), HostError> {
        if !self
            .provider(provider_id)
            .await?
            .capabilities
            .iter()
            .any(|capability| capability == "dom_set_input_files_v1")
        {
            return Err(HostError::Protocol(
                "set_input_files_unsupported: paired extension lacks dom_set_input_files_v1".into(),
            ));
        }
        Ok(())
    }

    async fn require_reload_capability(&self, provider_id: &str) -> Result<(), HostError> {
        if !self
            .provider(provider_id)
            .await?
            .capabilities
            .iter()
            .any(|capability| capability == "extension_reload_v1")
        {
            return Err(HostError::Protocol(
                "extension_reload_unsupported: paired extension lacks extension_reload_v1".into(),
            ));
        }
        Ok(())
    }
    pub(super) async fn claim(
        &self,
        provider_id: &str,
        pid: u32,
        hwnd: u64,
        origin: &str,
        task_capability: &str,
    ) -> Result<(), HostError> {
        let provider = self.provider(provider_id).await?;
        if provider.browser_process_id != pid
            || provider.native_window != Some(hwnd)
            || provider.pairing.origin != origin
        {
            return Err(HostError::Protocol(
                "extension pairing target mismatch".into(),
            ));
        }
        let mut owner = provider.owner.lock().await;
        if owner.as_ref().is_some_and(|owner| owner != task_capability) {
            return Err(HostError::Protocol(
                "pairing is owned by another task; pair the tab again".into(),
            ));
        }
        owner.get_or_insert_with(|| task_capability.to_owned());
        Ok(())
    }

    /// Unpair a mismatched provider ONLY when it belongs to this exact browser process +
    /// window handle and is either unclaimed or already owned by this task. Never unpairs
    /// another task's or another window's tab.
    pub(super) async fn unpair_if_owned_mismatch(
        &self,
        provider_id: &str,
        observed_origin: &str,
        pid: u32,
        hwnd: u64,
        task_capability: &str,
    ) -> bool {
        let Ok(provider) = self.provider(provider_id).await else {
            return false;
        };
        if provider.browser_process_id != pid || provider.native_window != Some(hwnd) {
            return false;
        }
        {
            let owner = provider.owner.lock().await;
            if owner.as_ref().is_some_and(|o| o != task_capability) {
                return false;
            }
        }
        let _ = self
            .call_with_upload_files(
                provider_id,
                observed_origin,
                pid,
                "unpair",
                &json!({}),
                None,
                2_000,
            )
            .await;
        true
    }

    pub(super) fn new() -> Self {
        Self {
            providers: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    pub(super) async fn register_with_window(
        &self,
        hello: &Value,
        invocation_origin: &str,
        browser_process_id: u32,
        native_window: Option<u64>,
        task_owner: Option<&str>,
    ) -> Result<Value, HostError> {
        if browser_process_id == 0 {
            return Err(HostError::Protocol(
                "browser extension registration requires the browser process id".into(),
            ));
        }
        let (extension_id, extension_version, capabilities, pairing) =
            parse_extension_hello(hello, invocation_origin)?;
        self.prune_stale().await;
        let provider_id = format!("browser-extension-{}", Uuid::new_v4());
        let provider_secret = Uuid::new_v4().to_string();
        let (commands_tx, commands_rx) = mpsc::channel(PROVIDER_QUEUE_CAPACITY);
        let provider = Arc::new(Provider {
            owner: Mutex::new(task_owner.map(str::to_owned)),
            secret: provider_secret.clone(),
            extension_id,
            extension_version,
            invocation_origin: invocation_origin.to_owned(),
            browser_process_id,
            native_window,
            pairing,
            capabilities,
            commands_tx,
            commands_rx: Mutex::new(commands_rx),
            pending: Mutex::new(HashMap::new()),
            last_seen: Mutex::new(Instant::now()),
        });
        self.providers
            .lock()
            .await
            .insert(provider_id.clone(), provider);
        Ok(json!({
            "type": "browser_extension_registered",
            "provider_id": provider_id,
            "provider_secret": provider_secret,
            "poll_timeout_ms": 5_000,
        }))
    }

    pub(super) async fn unregister(
        &self,
        provider_id: &str,
        provider_secret: &str,
    ) -> Result<Value, HostError> {
        let provider = self
            .authorized_provider(provider_id, provider_secret)
            .await?;
        self.providers.lock().await.remove(provider_id);
        provider.pending.lock().await.clear();
        Ok(json!({
            "type": "browser_extension_unregistered",
            "provider_id": provider_id,
        }))
    }

    pub(super) async fn next_command(
        &self,
        provider_id: &str,
        provider_secret: &str,
        timeout_ms: u64,
    ) -> Result<Value, HostError> {
        if timeout_ms > MAX_EXTENSION_CALL_TIMEOUT_MS {
            return Err(HostError::Protocol(format!(
                "browser extension poll timeout must be at most {MAX_EXTENSION_CALL_TIMEOUT_MS} ms"
            )));
        }
        let provider = self
            .authorized_provider(provider_id, provider_secret)
            .await?;
        *provider.last_seen.lock().await = Instant::now();
        let command = tokio::time::timeout(
            Duration::from_millis(timeout_ms),
            provider.commands_rx.lock().await.recv(),
        )
        .await
        .ok()
        .flatten();
        Ok(json!({
            "type": "browser_extension_command",
            "provider_id": provider_id,
            "command": command,
        }))
    }

    pub(super) async fn complete(
        &self,
        provider_id: &str,
        provider_secret: &str,
        response: Value,
    ) -> Result<Value, HostError> {
        let provider = self
            .authorized_provider(provider_id, provider_secret)
            .await?;
        *provider.last_seen.lock().await = Instant::now();
        validate_extension_response(&response)?;
        let request_id = bounded_string(&response, "request_id", MAX_REQUEST_ID_CHARS)?.to_owned();
        let sender = provider
            .pending
            .lock()
            .await
            .remove(&request_id)
            .ok_or_else(|| {
                HostError::Protocol(
                    "browser extension response does not match a pending request".into(),
                )
            })?;
        sender.send(response).map_err(|_| {
            HostError::Protocol("browser extension caller disconnected before completion".into())
        })?;
        Ok(json!({
            "type": "browser_extension_completion_accepted",
            "provider_id": provider_id,
            "request_id": request_id,
        }))
    }

    pub(super) async fn status_for_process(&self, browser_process_id: u32) -> Value {
        self.prune_stale().await;
        let providers = self.providers.lock().await;
        let rows = providers
            .iter()
            .filter(|(_, provider)| provider.browser_process_id == browser_process_id)
            .map(|(provider_id, provider)| provider.summary(provider_id))
            .collect::<Vec<_>>();
        json!({
            "type": "browser_extension_status",
            "available": !rows.is_empty(),
            "providers": rows,
            "fallback_provider": "cdp",
            "install_state": if rows.is_empty() { "not_connected_or_not_paired" } else { "ready" },
        })
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub(super) async fn call(
        &self,
        provider_id: &str,
        expected_origin: &str,
        expected_process_id: u32,
        method: &str,
        params: &Value,
        timeout_ms: u64,
    ) -> Result<Value, HostError> {
        self.call_with_upload_files(
            provider_id,
            expected_origin,
            expected_process_id,
            method,
            params,
            None,
            timeout_ms,
        )
        .await
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) async fn call_with_upload_files(
        &self,
        provider_id: &str,
        expected_origin: &str,
        expected_process_id: u32,
        method: &str,
        params: &Value,
        validated_upload_files: Option<&[crate::extension_input::ValidatedExtensionUploadFile]>,
        timeout_ms: u64,
    ) -> Result<Value, HostError> {
        if timeout_ms == 0 || timeout_ms > MAX_EXTENSION_CALL_TIMEOUT_MS {
            return Err(HostError::Protocol(format!(
                "browser extension call timeout must be between 1 and {MAX_EXTENSION_CALL_TIMEOUT_MS} ms"
            )));
        }
        self.prune_stale().await;
        let provider = self.provider(provider_id).await?;
        if provider.browser_process_id != expected_process_id {
            return Err(HostError::Protocol(
                "browser extension provider process does not match the exact window session".into(),
            ));
        }
        if provider.pairing.origin != expected_origin {
            return Err(HostError::Protocol(
                "browser extension provider origin does not match the requested origin".into(),
            ));
        }
        if !matches!(
            method,
            "snapshot"
                | "click"
                | "type"
                | "navigate"
                | "set_input_files"
                | "reload_extension"
                | "unpair"
        ) {
            return Err(HostError::Protocol(format!(
                "unsupported browser extension method: {method}"
            )));
        }
        if method == "navigate" {
            self.require_navigation_capability(provider_id).await?;
        }
        if method == "set_input_files" {
            self.require_set_input_files_capability(provider_id).await?;
        }
        let mut command = params.as_object().cloned().ok_or_else(|| {
            HostError::Protocol("browser extension call params must be a JSON object".into())
        })?;
        for forbidden in [
            "schema",
            "request_id",
            "method",
            "session_nonce",
            "tab_id",
            "upload_id",
            "_dcc_task_owner",
            "task_scope",
            "_dcc_deadline_unix_ms",
            "_dcc_upload_files",
            "deadline_unix_ms",
        ] {
            if command.contains_key(forbidden) {
                return Err(HostError::Protocol(format!(
                    "browser extension call params cannot override {forbidden}"
                )));
            }
        }
        let mut expected_upload_file_count = 0usize;
        if method == "set_input_files" {
            let owned_files;
            let files = if let Some(validated) = validated_upload_files {
                validated
            } else {
                let raw_paths = command
                    .get("files")
                    .and_then(Value::as_array)
                    .ok_or_else(|| {
                        HostError::Protocol(
                            "browser extension set_input_files requires a files array".into(),
                        )
                    })?
                    .iter()
                    .map(|value| {
                        value.as_str().map(str::to_owned).ok_or_else(|| {
                            HostError::Protocol("each upload file path must be a string".into())
                        })
                    })
                    .collect::<Result<Vec<_>, _>>()?;
                owned_files = tokio::task::spawn_blocking(move || {
                    crate::extension_input::validate_extension_upload_files(&raw_paths)
                })
                .await
                .map_err(|_| {
                    HostError::Protocol("upload file validation worker failed".into())
                })??;
                &owned_files
            };
            expected_upload_file_count = files.len();
            command.insert(
                "upload_id".into(),
                Value::String(Uuid::new_v4().to_string()),
            );
            command.insert(
                "files".into(),
                Value::Array(
                    files
                        .iter()
                        .map(crate::extension_input::ValidatedExtensionUploadFile::descriptor_json)
                        .collect(),
                ),
            );
            command.insert(
                "_dcc_upload_files".into(),
                Value::Array(
                    files
                        .iter()
                        .map(crate::extension_input::ValidatedExtensionUploadFile::relay_json)
                        .collect(),
                ),
            );
        }
        let response = exchange_provider_command(&provider, method, command, timeout_ms).await?;
        if method == "snapshot"
            && provider.owner.lock().await.is_some()
            && response["result"]["document"]["id"].as_str()
                != Some(provider.pairing.document_id.as_str())
        {
            return Err(HostError::Protocol(
                "extension document changed; pair the tab again".into(),
            ));
        }
        if method == "navigate"
            && (response["result"]["phase"] != "dispatched"
                || response["result"]["navigation_requested"] != true
                || response["result"]["completion_known"] != false
                || response["result"]["effect"] != "unverified"
                || response["result"]["pairing_required"] != true
                || response["result"]["fresh_observation_required"] != true)
        {
            return Err(HostError::Protocol(
                "navigation_outcome_unknown: invalid navigation receipt".into(),
            ));
        }
        if method == "set_input_files"
            && (response["result"]["action_attempted"] != true
                || response["result"]["dom_event_dispatched"] != true
                || response["result"]["physical_input_sent"] != false
                || response["result"]["file_count"].as_u64()
                    != Some(expected_upload_file_count as u64)
                || response["result"]["fresh_observation_required"] != true)
        {
            return Err(HostError::Protocol(
                "set_input_files_outcome_unknown: invalid file upload receipt".into(),
            ));
        }
        Ok(json!({
            "type": "browser_extension_result",
            "provider_id": provider_id,
            "origin": provider.pairing.origin,
            "method": method,
            "result": response["result"],
        }))
    }

    async fn provider(&self, provider_id: &str) -> Result<Arc<Provider>, HostError> {
        self.providers
            .lock()
            .await
            .get(provider_id)
            .cloned()
            .ok_or_else(|| HostError::Protocol("browser extension provider not found".into()))
    }

    async fn authorized_provider(
        &self,
        provider_id: &str,
        secret: &str,
    ) -> Result<Arc<Provider>, HostError> {
        let provider = self.provider(provider_id).await?;
        if provider.secret != secret {
            return Err(HostError::Protocol(
                "browser extension provider secret mismatch".into(),
            ));
        }
        Ok(provider)
    }

    async fn prune_stale(&self) {
        let providers = self.providers.lock().await;
        let snapshots = providers
            .iter()
            .map(|(id, provider)| (id.clone(), Arc::clone(provider)))
            .collect::<Vec<_>>();
        drop(providers);
        let mut stale = Vec::new();
        for (id, provider) in snapshots {
            if provider.last_seen.lock().await.elapsed() >= PROVIDER_STALE_AFTER {
                stale.push(id);
            }
        }
        let mut providers = self.providers.lock().await;
        for id in stale {
            providers.remove(&id);
        }
    }
}

impl Provider {
    fn summary(&self, provider_id: &str) -> Value {
        json!({
            "provider_id": provider_id,
            "provider": "extension",
            "extension": {
                "id": self.extension_id,
                "version": self.extension_version,
                "invocation_origin": self.invocation_origin,
                "browser_process_id": self.browser_process_id,
            },
            "pairing": {
                "tab_id": self.pairing.tab_id,
                "window_id": self.pairing.window_id,
                "origin": self.pairing.origin,
                "document_id": self.pairing.document_id,
            },
            "capabilities": self.capabilities,
        })
    }
}

fn parse_extension_hello(
    hello: &Value,
    invocation_origin: &str,
) -> Result<(String, String, Vec<String>, ExtensionPairing), HostError> {
    ensure_exact_fields(
        hello,
        &[
            "schema",
            "type",
            "protocol",
            "extension",
            "capabilities",
            "pairing",
        ],
        "hello",
    )?;
    if hello["schema"] != EXTENSION_SCHEMA || hello["type"] != "hello" {
        return Err(HostError::Protocol(
            "browser extension hello schema is unsupported".into(),
        ));
    }
    ensure_exact_fields(&hello["protocol"], &["min", "max"], "protocol")?;
    let minimum = hello["protocol"]["min"].as_u64().unwrap_or(0);
    let maximum = hello["protocol"]["max"].as_u64().unwrap_or(0);
    if minimum > EXTENSION_PROTOCOL_VERSION || maximum < EXTENSION_PROTOCOL_VERSION {
        return Err(HostError::Protocol(
            "browser extension protocol ranges do not overlap".into(),
        ));
    }
    ensure_exact_fields(&hello["extension"], &["id", "version"], "extension")?;
    let extension_id = bounded_string(&hello["extension"], "id", 128)?.to_owned();
    let extension_version = bounded_string(&hello["extension"], "version", 64)?.to_owned();
    if !invocation_matches_extension(invocation_origin, &extension_id) {
        return Err(HostError::Protocol(
            "native messaging invocation origin does not match the extension id".into(),
        ));
    }
    let pairing = &hello["pairing"];
    ensure_exact_fields(
        pairing,
        &[
            "session_nonce",
            "tab_id",
            "window_id",
            "origin",
            "document_id",
        ],
        "pairing",
    )?;
    let capability_values = hello["capabilities"]
        .as_array()
        .filter(|values| !values.is_empty() && values.len() <= 32)
        .ok_or_else(|| {
            HostError::Protocol(
                "browser extension capabilities must contain between 1 and 32 entries".into(),
            )
        })?;
    let capabilities = capability_values
        .iter()
        .map(|value| {
            value
                .as_str()
                .filter(|value| !value.is_empty() && value.len() <= 128)
                .map(str::to_owned)
                .ok_or_else(|| {
                    HostError::Protocol("browser extension capability is invalid".into())
                })
        })
        .collect::<Result<Vec<_>, _>>()?;
    if capabilities
        .iter()
        .collect::<std::collections::HashSet<_>>()
        .len()
        != capabilities.len()
    {
        return Err(HostError::Protocol(
            "browser extension capabilities must not contain duplicates".into(),
        ));
    }
    Ok((
        extension_id,
        extension_version,
        capabilities,
        ExtensionPairing {
            session_nonce: bounded_string(pairing, "session_nonce", 64)?.to_owned(),
            tab_id: positive_id(pairing, "tab_id")?,
            window_id: positive_id(pairing, "window_id")?,
            origin: bounded_string(pairing, "origin", 2048)?.to_owned(),
            document_id: bounded_string(pairing, "document_id", 128)?.to_owned(),
        },
    ))
}

pub(super) fn validate_extension_response(response: &Value) -> Result<(), HostError> {
    if response["schema"] != EXTENSION_SCHEMA || response["type"] != "response" {
        return Err(HostError::Protocol(
            "browser extension returned an invalid response envelope".into(),
        ));
    }
    bounded_string(response, "request_id", MAX_REQUEST_ID_CHARS)?;
    match response["ok"].as_bool() {
        Some(true) => {
            ensure_exact_fields(
                response,
                &["schema", "type", "request_id", "ok", "result"],
                "success response",
            )?;
        }
        Some(false) => {
            ensure_exact_fields(
                response,
                &["schema", "type", "request_id", "ok", "error"],
                "error response",
            )?;
            ensure_exact_fields(&response["error"], &["code", "message"], "response error")?;
            bounded_string(&response["error"], "code", 64)?;
            bounded_string(&response["error"], "message", 256)?;
        }
        None => {
            return Err(HostError::Protocol(
                "browser extension response ok field must be boolean".into(),
            ));
        }
    }
    Ok(())
}

fn ensure_exact_fields(
    value: &Value,
    expected: &[&str],
    object_name: &str,
) -> Result<(), HostError> {
    let object = value.as_object().ok_or_else(|| {
        HostError::Protocol(format!("browser extension {object_name} must be an object"))
    })?;
    if object.len() != expected.len() || !expected.iter().all(|field| object.contains_key(*field)) {
        return Err(HostError::Protocol(format!(
            "browser extension {object_name} fields do not match protocol v1"
        )));
    }
    Ok(())
}

fn bounded_string<'a>(value: &'a Value, field: &str, maximum: usize) -> Result<&'a str, HostError> {
    value[field]
        .as_str()
        .filter(|value| !value.is_empty() && value.len() <= maximum)
        .ok_or_else(|| {
            HostError::Protocol(format!(
                "browser extension {field} must contain 1..{maximum} characters"
            ))
        })
}

fn positive_id(value: &Value, field: &str) -> Result<u64, HostError> {
    value[field]
        .as_u64()
        .filter(|value| *value > 0)
        .ok_or_else(|| HostError::Protocol(format!("browser extension {field} must be positive")))
}

fn invocation_matches_extension(invocation_origin: &str, extension_id: &str) -> bool {
    invocation_origin == extension_id
        || invocation_origin == format!("chrome-extension://{extension_id}/")
        || invocation_origin == format!("moz-extension://{extension_id}/")
}
