use std::collections::BTreeSet;
use std::time::{SystemTime, UNIX_EPOCH};

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use thiserror::Error;
use uuid::Uuid;

use crate::action_confirmation::{ConfirmationWindowIdentity, TrustedActionConfirmationRequest};
use crate::{
    ActionConfirmationOutcome, HostError, HostProtocolErrorCode, HostSecurityServices, HostSession,
    authorize_action_confirmation,
};

pub const TRUSTED_TASK_AUTHORIZATION_SCHEMA: &str = "dcc-cua-trusted-task-authorization-v1";
pub(crate) const TRUSTED_TASK_AUTHORIZATION_VALIDATION_SCHEMA: &str =
    "dcc-cua-trusted-task-authorization-validation-v1";
pub(crate) const TRUSTED_TASK_AUTHORIZATION_LEASE_VALIDATION_SCHEMA: &str =
    "dcc-cua-trusted-task-authorization-lease-validation-v1";
const MAX_TASK_AUTHORIZATION_ID_CHARS: usize = 128;
pub(crate) const MAX_TASK_AUTHORIZATION_ACTIONS: usize = 32;
pub(crate) const MAX_TASK_AUTHORIZATION_TTL_MS: u64 = 24 * 60 * 60 * 1_000;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, PartialOrd, Ord)]
#[serde(deny_unknown_fields)]
pub struct TrustedTaskActionScope {
    pub action: String,
    pub input_kind: String,
    pub secret_input: bool,
    pub authorization_category: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub browser_origin: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TrustedTaskAuthorizationBrowserScope {
    pub host_target_id: String,
    pub tab_id: String,
    pub document_generation: String,
    pub origin: String,
}

impl TrustedTaskAuthorizationBrowserScope {
    pub(crate) fn validate(&self) -> bool {
        [
            &self.host_target_id,
            &self.tab_id,
            &self.document_generation,
        ]
        .iter()
        .all(|value| {
            !value.is_empty()
                && value.as_str() == value.trim()
                && value.chars().count() <= 256
                && !value.chars().any(char::is_control)
        }) && valid_browser_origin(&self.origin)
    }
}

impl TrustedTaskActionScope {
    pub fn is_navigation(&self) -> bool {
        matches!(
            self.action.as_str(),
            "navigation_click"
                | "navigation_click_bot"
                | "workbench_auto_open"
                | "workbench_rail_open"
                | "workbench_panel_open"
        ) && self.input_kind == "navigation"
            && self.authorization_category == "navigation"
            && !self.secret_input
            && self.browser_origin.is_none()
    }
    pub(crate) fn allows_browser_tab_activation(&self, origin: Option<&str>) -> bool {
        self.action == "browser_activate_tab"
            && self.input_kind == "browser"
            && !self.secret_input
            && self.authorization_category == "external_effect"
            && self.browser_origin.as_deref() == origin
            && origin.is_some_and(valid_browser_origin)
    }
    /// Independent secondary-observation ceiling; grants no keyboard action.
    pub fn is_native_capture_popup_keyboard(&self) -> bool {
        self.action == "native_capture_popup_keyboard"
            && self.input_kind == "window_state"
            && !self.secret_input
            && self.authorization_category == "window_state"
            && self.browser_origin.is_none()
    }

    /// Pixel actions whose native dispatch has the complete observation fence.
    pub const PIXELS_INPUT_ACTIONS: &'static [&'static str] = &[
        "click",
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        "move",
        "double_click",
        "right_click",
        "toggle",
        "drag",
        #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
        "key_sequence",
        "keypress",
        "keyboard_shortcut",
        "type",
        "type_chars",
    ];

    pub fn is_pixels_input(&self) -> bool {
        Self::PIXELS_INPUT_ACTIONS.contains(&self.action.as_str())
            && self.input_kind == "raw_input"
            && !self.secret_input
            && self.authorization_category == "raw_input"
            && self.browser_origin.is_none()
    }

    /// Closed authorization for the observation-bound native minimize method.
    pub fn is_window_minimize(&self) -> bool {
        self.action == "minimize_window"
            && self.input_kind == "window_state"
            && !self.secret_input
            && self.authorization_category == "window_state"
            && self.browser_origin.is_none()
    }

    /// Closed authorization for one metadata-bound native frame mutation.
    pub fn is_window_frame(&self) -> bool {
        self.action == "set_window_frame"
            && self.input_kind == "window_state"
            && !self.secret_input
            && self.authorization_category == "window_state"
            && self.browser_origin.is_none()
    }

    /// Independent permission to cancel one freshly proven standard popup menu.
    pub fn is_native_menu_dismiss(&self) -> bool {
        self.action == "dismiss_menu"
            && self.input_kind == "window_state"
            && !self.secret_input
            && self.authorization_category == "window_state"
            && self.browser_origin.is_none()
    }

    /// Closed permission for temporary exact-root passive capture preparation.
    pub fn is_capture_preparation(&self) -> bool {
        self.action == "capture_preparation_begin"
            && self.input_kind == "window_state"
            && !self.secret_input
            && self.authorization_category == "window_state"
            && self.browser_origin.is_none()
    }

    pub fn is_recording_audio(&self) -> bool {
        self.action == "recording_audio"
            && self.input_kind == "playback_audio"
            && !self.secret_input
            && self.authorization_category == "recording_audio"
            && self.browser_origin.is_none()
    }

    /// Final window-input action names accepted by trusted task authorization.
    ///
    /// These are action identities, not Host method names such as `browser_click`.
    pub const NATIVE_ACTIONS: &'static [&'static str] = &[
        "move",
        "scroll",
        "click",
        "double_click",
        "right_click",
        "toggle",
        "drag",
        "type",
        "type_chars",
        "set_text",
        "set_value",
        "set_checked",
        #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
        "key_sequence",
        "keypress",
        "press",
        "press_key",
        "keyboard_shortcut",
        "hotkey",
    ];
    /// Authorization categories accepted for raw exact-window input.
    pub const RAW_INPUT_CATEGORIES: &'static [&'static str] = &["raw_input", "credential"];
    /// Authorization categories accepted for semantic exact-window input.
    pub const SEMANTIC_CATEGORIES: &'static [&'static str] = &[
        "task_grant",
        "account_access",
        "account_security",
        "content_change",
        "credential",
        "destructive",
        "destructive_write",
        "external_effect",
        "payment",
        "publishing",
    ];

    pub(crate) fn validate(&self) -> bool {
        match self.input_kind.as_str() {
            "navigation" => self.is_navigation(),
            "playback_audio" => self.is_recording_audio(),
            "window_state" => {
                self.is_window_minimize()
                    || self.is_native_capture_popup_keyboard()
                    || self.is_window_frame()
                    || self.is_native_menu_dismiss()
                    || self.is_capture_preparation()
            }
            "browser" => {
                (self.action == "browser_type"
                    && self.secret_input
                    && self.authorization_category == "credential"
                    || matches!(
                        self.action.as_str(),
                        "browser_extension_navigate"
                            | "browser_extension_set_input_files"
                            | "browser_extension_pair"
                            | "browser_activate_tab"
                    ) && !self.secret_input
                        && self.authorization_category == "external_effect")
                    && self
                        .browser_origin
                        .as_deref()
                        .is_some_and(valid_browser_origin)
            }
            "clipboard" => {
                self.action == "clipboard_capture_secret"
                    && self.secret_input
                    && self.authorization_category == "credential"
                    && self.browser_origin.is_none()
            }
            "raw_input" => {
                Self::NATIVE_ACTIONS.contains(&self.action.as_str())
                    && Self::RAW_INPUT_CATEGORIES.contains(&self.authorization_category.as_str())
                    && self.browser_origin.is_none()
            }
            "semantic" => {
                self.action != "key_sequence"
                    && Self::NATIVE_ACTIONS.contains(&self.action.as_str())
                    && Self::SEMANTIC_CATEGORIES.contains(&self.authorization_category.as_str())
                    && (self.authorization_category != "task_grant" || !self.secret_input)
                    && self.browser_origin.is_none()
            }
            _ => false,
        }
    }

    fn from_confirmation(request: &TrustedActionConfirmationRequest) -> Option<Self> {
        if request
            .action
            .get("method")
            .and_then(|value| value.as_str())
            == Some("browser_type")
        {
            let browser_origin = request
                .action
                .get("browser_origin")
                .and_then(|value| value.as_str())?
                .to_owned();
            return Some(Self {
                action: "browser_type".into(),
                input_kind: "browser".into(),
                secret_input: true,
                authorization_category: "credential".into(),
                browser_origin: Some(browser_origin),
            });
        }
        let action = request.action.get("action")?.as_str()?;
        if matches!(
            action,
            "browser_extension_navigate"
                | "browser_extension_set_input_files"
                | "browser_extension_pair"
                | "browser_activate_tab"
        ) {
            return Some(Self {
                action: action.into(),
                input_kind: "browser".into(),
                secret_input: false,
                authorization_category: "external_effect".into(),
                browser_origin: Some(request.action.get("browser_origin")?.as_str()?.into()),
            });
        }
        if action == "clipboard_capture_secret" {
            return Some(Self {
                action: action.to_owned(),
                input_kind: "clipboard".into(),
                secret_input: true,
                authorization_category: "credential".into(),
                browser_origin: None,
            });
        }
        Some(Self {
            action: action.to_owned(),
            input_kind: request.action.get("input_kind")?.as_str()?.to_owned(),
            secret_input: request.action.get("secret_handle").is_some(),
            authorization_category: request
                .action
                .get("authorization_category")?
                .as_str()?
                .to_owned(),
            browser_origin: None,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TrustedTaskAuthorizationRequest {
    pub schema: String,
    pub request_id: String,
    pub connection_id: String,
    pub authorization_id: String,
    pub session_id: String,
    pub task_grant_id: String,
    pub application_label: String,
    pub window_capability: String,
    pub target_process_id: u32,
    pub target_window_handle: u64,
    pub request_digest: String,
}

#[derive(Serialize)]
struct UnsignedTaskAuthorizationRequest<'a> {
    schema: &'a str,
    request_id: &'a str,
    connection_id: &'a str,
    authorization_id: &'a str,
    session_id: &'a str,
    task_grant_id: &'a str,
    application_label: &'a str,
    window_capability: &'a str,
    target_process_id: u32,
    target_window_handle: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TrustedTaskAuthorizationLease {
    /// Constructor-owned local scope. Never exposed through Host IPC or diagnostics.
    #[serde(skip)]
    pub guide_scope: Option<dcc_cua_core::GuideScope>,
    pub connection_id: String,
    pub authorization_id: String,
    pub session_id: String,
    pub task_grant_id: String,
    pub application_label: String,
    pub window_capability: String,
    pub target_process_id: u32,
    pub target_window_handle: u64,
    pub allowed_host_methods: Vec<String>,
    pub allowed_actions: Vec<TrustedTaskActionScope>,
    pub allowed_browser_origins: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub browser_scope: Option<TrustedTaskAuthorizationBrowserScope>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recording_output_dir: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recording_audio_grant: Option<dcc_cua_protocol::recording_audio::ProcessAudioGrant>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub capture_preparation:
        Option<dcc_cua_protocol::capture_preparation::CapturePreparationAuthorization>,
    pub issued_at_unix_ms: u64,
    pub expires_at_unix_ms: u64,
    pub request_digest: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TrustedTaskAuthorizationValidationRequest {
    pub schema: String,
    pub request_id: String,
    pub connection_id: String,
    pub authorization_id: String,
    pub session_id: String,
    pub task_grant_id: String,
    pub application_label: String,
    pub window_capability: String,
    pub target_process_id: u32,
    pub target_window_handle: u64,
    pub action_scope: TrustedTaskActionScope,
    pub action_request_digest: String,
    pub lease_request_digest: String,
    pub request_digest: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TrustedTaskAuthorizationLeaseValidationRequest {
    pub schema: String,
    pub request_id: String,
    pub connection_id: String,
    pub authorization_id: String,
    pub session_id: String,
    pub task_grant_id: String,
    pub application_label: String,
    pub window_capability: String,
    pub target_process_id: u32,
    pub target_window_handle: u64,
    pub lease_request_digest: String,
    pub request_digest: String,
}

#[derive(Serialize)]
struct UnsignedTaskAuthorizationLeaseValidationRequest<'a> {
    schema: &'a str,
    request_id: &'a str,
    connection_id: &'a str,
    authorization_id: &'a str,
    session_id: &'a str,
    task_grant_id: &'a str,
    application_label: &'a str,
    window_capability: &'a str,
    target_process_id: u32,
    target_window_handle: u64,
    lease_request_digest: &'a str,
}

#[derive(Serialize)]
struct UnsignedTaskAuthorizationValidationRequest<'a> {
    schema: &'a str,
    request_id: &'a str,
    connection_id: &'a str,
    authorization_id: &'a str,
    session_id: &'a str,
    task_grant_id: &'a str,
    application_label: &'a str,
    window_capability: &'a str,
    target_process_id: u32,
    target_window_handle: u64,
    action_scope: &'a TrustedTaskActionScope,
    action_request_digest: &'a str,
    lease_request_digest: &'a str,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TrustedTaskAuthorizationStatus {
    Active,
    Revoked,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TrustedTaskAuthorizationValidationDecision {
    pub status: TrustedTaskAuthorizationStatus,
    pub request_digest: String,
}

#[derive(Debug, Error)]
pub enum TrustedTaskAuthorizationHostError {
    #[error("trusted task authorization was denied")]
    Denied,
    #[error("trusted task authorization host failed: {reason}")]
    Unavailable { reason: String },
}

#[async_trait]
pub trait TrustedTaskAuthorizationHost: Send + Sync {
    /// Optional constructor-owned permission for a normal login application.
    /// It never authorizes protected system processes or widens action scope.
    fn native_target_authorization(
        &self,
        _lease: &TrustedTaskAuthorizationLease,
    ) -> Option<std::sync::Arc<dcc_cua_core::NativeTaskAuthorization>> {
        None
    }

    /// Optional constructor-owned synchronous admission fence for native capture.
    /// Embeddings without a revocation-aware producer fence fail closed for
    /// recording and live observation while retaining ordinary snapshot contracts.
    fn recording_authorization(
        &self,
        _lease: &TrustedTaskAuthorizationLease,
    ) -> Option<std::sync::Arc<dcc_cua_core::RecordingAuthorization>> {
        None
    }

    async fn authorize(
        &self,
        request: TrustedTaskAuthorizationRequest,
    ) -> Result<TrustedTaskAuthorizationLease, TrustedTaskAuthorizationHostError>;

    async fn validate(
        &self,
        request: TrustedTaskAuthorizationValidationRequest,
    ) -> Result<TrustedTaskAuthorizationValidationDecision, TrustedTaskAuthorizationHostError>;

    async fn validate_lease(
        &self,
        request: TrustedTaskAuthorizationLeaseValidationRequest,
    ) -> Result<TrustedTaskAuthorizationValidationDecision, TrustedTaskAuthorizationHostError>;
}

#[derive(Clone, Copy)]
pub(crate) struct TaskAuthorizationBinding<'a> {
    connection_id: &'a str,
    authorization_id: &'a str,
    session_id: &'a str,
    task_grant_id: &'a str,
    application_label: &'a str,
    window_capability: &'a str,
    target: ConfirmationWindowIdentity,
}

impl<'a> TaskAuthorizationBinding<'a> {
    pub(crate) fn window(
        connection_id: &'a str,
        authorization_id: &'a str,
        session_id: &'a str,
        task_grant_id: &'a str,
        application_label: &'a str,
        window_capability: &'a str,
        target: ConfirmationWindowIdentity,
    ) -> Self {
        Self {
            connection_id,
            authorization_id,
            session_id,
            task_grant_id,
            application_label,
            window_capability,
            target,
        }
    }

    fn request(self) -> Result<TrustedTaskAuthorizationRequest, HostError> {
        validate_authorization_id(self.authorization_id)?;
        let request_id = Uuid::new_v4().to_string();
        let unsigned = UnsignedTaskAuthorizationRequest {
            schema: TRUSTED_TASK_AUTHORIZATION_SCHEMA,
            request_id: &request_id,
            connection_id: self.connection_id,
            authorization_id: self.authorization_id,
            session_id: self.session_id,
            task_grant_id: self.task_grant_id,
            application_label: self.application_label,
            window_capability: self.window_capability,
            target_process_id: self.target.process_id,
            target_window_handle: self.target.window_handle,
        };
        let request_digest = digest(&unsigned, "task authorization")?;
        Ok(TrustedTaskAuthorizationRequest {
            schema: TRUSTED_TASK_AUTHORIZATION_SCHEMA.to_owned(),
            request_id,
            connection_id: self.connection_id.to_owned(),
            authorization_id: self.authorization_id.to_owned(),
            session_id: self.session_id.to_owned(),
            task_grant_id: self.task_grant_id.to_owned(),
            application_label: self.application_label.to_owned(),
            window_capability: self.window_capability.to_owned(),
            target_process_id: self.target.process_id,
            target_window_handle: self.target.window_handle,
            request_digest,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TaskAuthorizationOutcome {
    Allowed,
    NotConfigured,
    OutOfScope,
    Expired,
    Revoked,
    Required,
}

pub(crate) async fn issue_task_authorization(
    host: Option<&dyn TrustedTaskAuthorizationHost>,
    binding: TaskAuthorizationBinding<'_>,
) -> Result<TrustedTaskAuthorizationLease, HostError> {
    let Some(host) = host else {
        return Err(task_authorization_required(
            "task authorization requires a constructor-owned host",
        ));
    };
    let request = binding.request()?;
    let expected = request.clone();
    let lease = host.authorize(request).await.map_err(|error| match error {
        TrustedTaskAuthorizationHostError::Denied => HostError::coded_protocol(
            HostProtocolErrorCode::TaskAuthorizationDenied,
            "the trusted task authorization was denied",
        ),
        TrustedTaskAuthorizationHostError::Unavailable { .. } => {
            task_authorization_required("the trusted task authorization was not available")
        }
    })?;
    validate_lease(&expected, &lease)?;
    Ok(lease)
}

pub(crate) async fn authorize_task_scoped_action(
    host: Option<&dyn TrustedTaskAuthorizationHost>,
    lease: Option<&TrustedTaskAuthorizationLease>,
    confirmation: &TrustedActionConfirmationRequest,
) -> TaskAuthorizationOutcome {
    let Some(lease) = lease else {
        return TaskAuthorizationOutcome::NotConfigured;
    };
    let now = unix_time_millis();
    if now > lease.expires_at_unix_ms {
        return TaskAuthorizationOutcome::Expired;
    }
    if confirmation.session_id != lease.session_id
        || confirmation.task_grant_id != lease.task_grant_id
        || confirmation.window_capability != lease.window_capability
        || confirmation.target_process_id != Some(lease.target_process_id)
        || confirmation.target_window_handle != Some(lease.target_window_handle)
    {
        return TaskAuthorizationOutcome::OutOfScope;
    }
    let Some(action_scope) = TrustedTaskActionScope::from_confirmation(confirmation) else {
        return TaskAuthorizationOutcome::OutOfScope;
    };
    if !lease.allowed_actions.contains(&action_scope) {
        return TaskAuthorizationOutcome::OutOfScope;
    }
    let Some(host) = host else {
        return TaskAuthorizationOutcome::Required;
    };
    let request = match validation_request(lease, confirmation, action_scope) {
        Ok(request) => request,
        Err(_) => return TaskAuthorizationOutcome::Required,
    };
    let expected_digest = request.request_digest.clone();
    let Ok(decision) = host.validate(request).await else {
        return TaskAuthorizationOutcome::Required;
    };
    if decision.request_digest != expected_digest {
        return TaskAuthorizationOutcome::Required;
    }
    match decision.status {
        TrustedTaskAuthorizationStatus::Active => TaskAuthorizationOutcome::Allowed,
        TrustedTaskAuthorizationStatus::Revoked => TaskAuthorizationOutcome::Revoked,
    }
}

pub(crate) async fn authorize_window_confirmation(
    security_services: &HostSecurityServices,
    host: &HostSession,
    confirmation: TrustedActionConfirmationRequest,
) -> ActionConfirmationOutcome {
    match authorize_task_scoped_action(
        security_services.task_authorization_host.as_deref(),
        host.task_authorization.as_ref(),
        &confirmation,
    )
    .await
    {
        TaskAuthorizationOutcome::Allowed => ActionConfirmationOutcome::Allowed,
        TaskAuthorizationOutcome::NotConfigured => {
            authorize_action_confirmation(
                security_services.confirmation_host.as_deref(),
                host.allow_trusted_confirmation,
                confirmation,
            )
            .await
        }
        TaskAuthorizationOutcome::OutOfScope => {
            ActionConfirmationOutcome::TaskAuthorizationOutOfScope
        }
        TaskAuthorizationOutcome::Expired => ActionConfirmationOutcome::TaskAuthorizationExpired,
        TaskAuthorizationOutcome::Revoked => ActionConfirmationOutcome::TaskAuthorizationRevoked,
        TaskAuthorizationOutcome::Required => ActionConfirmationOutcome::TaskAuthorizationRequired,
    }
}

pub(crate) async fn validate_active_task_authorization(
    host: Option<&dyn TrustedTaskAuthorizationHost>,
    lease: Option<&TrustedTaskAuthorizationLease>,
) -> Result<(), HostError> {
    if lease.is_none() {
        return Ok(());
    }
    let (Some(host), Some(lease)) = (host, lease) else {
        return Err(task_authorization_required(
            "the constructor-owned task authorization validator is unavailable",
        ));
    };
    let retained_request = TrustedTaskAuthorizationRequest {
        schema: TRUSTED_TASK_AUTHORIZATION_SCHEMA.into(),
        request_id: String::new(),
        connection_id: lease.connection_id.clone(),
        authorization_id: lease.authorization_id.clone(),
        session_id: lease.session_id.clone(),
        task_grant_id: lease.task_grant_id.clone(),
        application_label: lease.application_label.clone(),
        window_capability: lease.window_capability.clone(),
        target_process_id: lease.target_process_id,
        target_window_handle: lease.target_window_handle,
        request_digest: lease.request_digest.clone(),
    };
    if validate_lease(&retained_request, lease).is_err() {
        return Err(HostError::coded_protocol(
            HostProtocolErrorCode::TaskAuthorizationExpired,
            "the trusted task authorization lease expired or became invalid",
        ));
    }
    let request_id = Uuid::new_v4().to_string();
    let unsigned = UnsignedTaskAuthorizationLeaseValidationRequest {
        schema: TRUSTED_TASK_AUTHORIZATION_LEASE_VALIDATION_SCHEMA,
        request_id: &request_id,
        connection_id: &lease.connection_id,
        authorization_id: &lease.authorization_id,
        session_id: &lease.session_id,
        task_grant_id: &lease.task_grant_id,
        application_label: &lease.application_label,
        window_capability: &lease.window_capability,
        target_process_id: lease.target_process_id,
        target_window_handle: lease.target_window_handle,
        lease_request_digest: &lease.request_digest,
    };
    let request_digest = digest(&unsigned, "task authorization lease validation")?;
    let request = TrustedTaskAuthorizationLeaseValidationRequest {
        schema: TRUSTED_TASK_AUTHORIZATION_LEASE_VALIDATION_SCHEMA.into(),
        request_id,
        connection_id: lease.connection_id.clone(),
        authorization_id: lease.authorization_id.clone(),
        session_id: lease.session_id.clone(),
        task_grant_id: lease.task_grant_id.clone(),
        application_label: lease.application_label.clone(),
        window_capability: lease.window_capability.clone(),
        target_process_id: lease.target_process_id,
        target_window_handle: lease.target_window_handle,
        lease_request_digest: lease.request_digest.clone(),
        request_digest,
    };
    let expected_digest = request.request_digest.clone();
    match host.validate_lease(request).await {
        Ok(decision) if decision.request_digest != expected_digest => {
            Err(task_authorization_required(
                "the trusted task authorization validator returned a mismatched lease decision",
            ))
        }
        Ok(TrustedTaskAuthorizationValidationDecision {
            status: TrustedTaskAuthorizationStatus::Active,
            ..
        }) => Ok(()),
        Ok(TrustedTaskAuthorizationValidationDecision {
            status: TrustedTaskAuthorizationStatus::Revoked,
            ..
        }) => Err(HostError::coded_protocol(
            HostProtocolErrorCode::TaskAuthorizationRevoked,
            "the trusted task authorization was revoked",
        )),
        Err(_) => Err(task_authorization_required(
            "the trusted task authorization could not be revalidated",
        )),
    }
}

fn validation_request(
    lease: &TrustedTaskAuthorizationLease,
    confirmation: &TrustedActionConfirmationRequest,
    action_scope: TrustedTaskActionScope,
) -> Result<TrustedTaskAuthorizationValidationRequest, HostError> {
    let request_id = Uuid::new_v4().to_string();
    let unsigned = UnsignedTaskAuthorizationValidationRequest {
        schema: TRUSTED_TASK_AUTHORIZATION_VALIDATION_SCHEMA,
        request_id: &request_id,
        connection_id: &lease.connection_id,
        authorization_id: &lease.authorization_id,
        session_id: &lease.session_id,
        task_grant_id: &lease.task_grant_id,
        application_label: &lease.application_label,
        window_capability: &lease.window_capability,
        target_process_id: lease.target_process_id,
        target_window_handle: lease.target_window_handle,
        action_scope: &action_scope,
        action_request_digest: &confirmation.request_digest,
        lease_request_digest: &lease.request_digest,
    };
    let request_digest = digest(&unsigned, "task authorization validation")?;
    Ok(TrustedTaskAuthorizationValidationRequest {
        schema: TRUSTED_TASK_AUTHORIZATION_VALIDATION_SCHEMA.to_owned(),
        request_id,
        connection_id: lease.connection_id.clone(),
        authorization_id: lease.authorization_id.clone(),
        session_id: lease.session_id.clone(),
        task_grant_id: lease.task_grant_id.clone(),
        application_label: lease.application_label.clone(),
        window_capability: lease.window_capability.clone(),
        target_process_id: lease.target_process_id,
        target_window_handle: lease.target_window_handle,
        action_scope,
        action_request_digest: confirmation.request_digest.clone(),
        lease_request_digest: lease.request_digest.clone(),
        request_digest,
    })
}

pub fn valid_navigation_scope(methods: &[String], actions: &[TrustedTaskActionScope]) -> bool {
    valid_profile_scope(
        dcc_cua_protocol::guide::NavigationProfile::WecomWorkbenchRobot,
        methods,
        actions,
    )
}

pub fn valid_profile_scope(
    profile: dcc_cua_protocol::guide::NavigationProfile,
    methods: &[String],
    actions: &[TrustedTaskActionScope],
) -> bool {
    if profile.is_region() {
        return actions.is_empty() && dcc_cua_protocol::guide::region_methods(methods);
    }
    if profile.is_rail() || profile.is_panel() {
        // A bounded inspection has no presenter or input action. An opening
        // requires all three one-use methods, never the app-area gesture.
        return (methods == ["workbench_auto_observe"] && actions.is_empty())
            || (methods.len() == dcc_cua_protocol::guide::AUTO_METHODS.len()
                && dcc_cua_protocol::guide::auto_methods(methods)
                && matches!(actions, [a] if a.is_navigation() && Some(a.action.as_str()) == profile.action()));
    }
    if profile.is_auto() {
        return (methods == ["workbench_auto_probe"] && actions.is_empty())
            || (dcc_cua_protocol::guide::auto_methods(methods)
                && matches!(actions,[a] if a.is_navigation() && Some(a.action.as_str())==profile.action()));
    }
    (methods == ["navigation_observe"] && actions.is_empty())
        || (dcc_cua_protocol::guide::navigation_methods(methods)
            && matches!(actions,[a] if a.is_navigation() && Some(a.action.as_str()) == profile.action()))
}

pub(crate) fn valid_scoped_methods(
    methods: &[String],
    actions: &[TrustedTaskActionScope],
    scope: Option<&dcc_cua_core::GuideScope>,
) -> bool {
    match scope {
        Some(s) => match s.navigation_profile() {
            Some(profile) => valid_profile_scope(profile, methods, actions),
            None => methods == ["guide_target"] && actions.is_empty(),
        },
        None => {
            !methods.iter().any(|m| {
                matches!(
                    m.as_str(),
                    "guide_target"
                        | "navigation_observe"
                        | "navigation_click"
                        | "workbench_region_prepare"
                        | "workbench_region_locate"
                        | "workbench_auto_probe"
                        | "workbench_auto_confirm"
                        | "workbench_auto_observe"
                        | "workbench_auto_presented"
                        | "workbench_auto_open"
                )
            }) && !actions.iter().any(TrustedTaskActionScope::is_navigation)
        }
    }
}

fn validate_lease(
    request: &TrustedTaskAuthorizationRequest,
    lease: &TrustedTaskAuthorizationLease,
) -> Result<(), HostError> {
    let fields_match = lease.authorization_id == request.authorization_id
        && lease.connection_id == request.connection_id
        && lease.session_id == request.session_id
        && lease.task_grant_id == request.task_grant_id
        && lease.application_label == request.application_label
        && lease.window_capability == request.window_capability
        && lease.target_process_id == request.target_process_id
        && lease.target_window_handle == request.target_window_handle
        && lease.request_digest == request.request_digest;
    let now = unix_time_millis();
    let valid_time = lease.issued_at_unix_ms <= now
        && lease.expires_at_unix_ms > now
        && lease
            .expires_at_unix_ms
            .saturating_sub(lease.issued_at_unix_ms)
            <= MAX_TASK_AUTHORIZATION_TTL_MS;
    let actions = lease
        .allowed_actions
        .iter()
        .cloned()
        .collect::<BTreeSet<_>>();
    // Empty action scopes are valid for observation and grant no input authority.
    let valid_actions = actions.len() == lease.allowed_actions.len()
        && actions.len() <= MAX_TASK_AUTHORIZATION_ACTIONS
        && actions.iter().all(TrustedTaskActionScope::validate);
    let methods = lease.allowed_host_methods.iter().collect::<BTreeSet<_>>();
    let valid_methods = !methods.is_empty()
        && methods.len() == lease.allowed_host_methods.len()
        && methods.len() <= 64
        && methods.iter().all(|method| {
            crate::task_authorization_scope::is_task_authorizable_host_method(method)
        });
    let valid_guide = valid_scoped_methods(
        &lease.allowed_host_methods,
        &lease.allowed_actions,
        lease.guide_scope.as_ref(),
    ) && lease.guide_scope.as_ref().is_none_or(|scope| {
        scope.matches(lease.target_process_id, lease.target_window_handle)
            && lease.allowed_browser_origins.is_empty()
    });
    let origins = lease
        .allowed_browser_origins
        .iter()
        .collect::<BTreeSet<_>>();
    let valid_origins = origins.len() == lease.allowed_browser_origins.len()
        && origins.len() <= MAX_TASK_AUTHORIZATION_ACTIONS
        && origins.iter().all(|origin| valid_browser_origin(origin));
    let valid_browser_scope = lease.browser_scope.as_ref().is_none_or(|scope| {
        scope.validate() && lease.allowed_browser_origins.as_slice() == [scope.origin.as_str()]
    });
    let valid_recording_scope = lease
        .recording_output_dir
        .as_deref()
        .is_none_or(|directory| {
            crate::task_grant::validate_recording_output_dir(directory).is_ok()
                && ["recording_start", "recording_state", "recording_stop"]
                    .iter()
                    .all(|required| {
                        lease
                            .allowed_host_methods
                            .iter()
                            .any(|method| method == required)
                    })
        });
    let preparation_requested = lease
        .allowed_host_methods
        .iter()
        .any(|method| method.starts_with("capture_preparation_"));
    let preparation_action = lease
        .allowed_actions
        .iter()
        .any(TrustedTaskActionScope::is_capture_preparation);
    let valid_preparation_scope = preparation_requested == lease.capture_preparation.is_some()
        && preparation_action == lease.capture_preparation.is_some()
        && lease.capture_preparation.as_ref().is_none_or(|authorization| {
            authorization.max_lifetime_ms > 0
                && authorization.max_lifetime_ms <= dcc_cua_protocol::capture_preparation::MAX_PREPARATION_LIFETIME_MS
                && crate::TrustedTaskAuthorizationRegistration::validate_capture_preparation_directory(&authorization.journal_directory).is_ok()
                && lease.recording_output_dir.as_deref() != Some(authorization.journal_directory.as_str())
                && lease.browser_scope.is_none()
                && lease.allowed_browser_origins.is_empty()
                && ["get_window_state", "capture_preparation_begin", "capture_preparation_state", "capture_preparation_stop"]
                    .iter().all(|required| lease.allowed_host_methods.iter().any(|method| method == required))
        });
    if !fields_match
        || !valid_time
        || !valid_guide
        || !valid_methods
        || !valid_actions
        || !valid_origins
        || !valid_browser_scope
        || !valid_recording_scope
        || !crate::recording_audio::valid_scope(
            lease.recording_audio_grant.as_ref(),
            lease.target_process_id,
            lease.target_window_handle,
            lease.recording_output_dir.as_deref(),
            &lease.allowed_actions,
            &lease.allowed_host_methods,
        )
        || !valid_preparation_scope
    {
        return Err(task_authorization_required(
            "the trusted task authorization lease is invalid or out of scope",
        ));
    }
    Ok(())
}

pub(crate) fn validate_authorization_id(value: &str) -> Result<(), HostError> {
    if value.is_empty()
        || value != value.trim()
        || value.chars().count() > MAX_TASK_AUTHORIZATION_ID_CHARS
        || value.chars().any(char::is_control)
    {
        return Err(HostError::Protocol(format!(
            "task_authorization_id must contain 1..{MAX_TASK_AUTHORIZATION_ID_CHARS} printable characters without surrounding whitespace"
        )));
    }
    Ok(())
}

pub(crate) fn valid_browser_origin(value: &str) -> bool {
    if value.is_empty() || value.len() > 2_048 {
        return false;
    }
    let Ok(origin) = url::Url::parse(value) else {
        return false;
    };
    matches!(origin.scheme(), "http" | "https")
        && origin.host().is_some()
        && origin.username().is_empty()
        && origin.password().is_none()
        && origin.path() == "/"
        && origin.query().is_none()
        && origin.fragment().is_none()
        && origin.origin().ascii_serialization() == value
}

fn task_authorization_required(message: &str) -> HostError {
    HostError::coded_protocol(HostProtocolErrorCode::TaskAuthorizationRequired, message)
}

pub(crate) fn unix_time_millis() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
        .try_into()
        .unwrap_or(u64::MAX)
}

fn digest(value: &impl Serialize, context: &str) -> Result<String, HostError> {
    let encoded = serde_json::to_vec(value)
        .map_err(|error| HostError::Protocol(format!("could not digest {context}: {error}")))?;
    Ok(format!("sha256:{:x}", Sha256::digest(encoded)))
}
