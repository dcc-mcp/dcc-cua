use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use async_trait::async_trait;
use thiserror::Error;
use uuid::Uuid;

use dcc_cua_core::ComputerUseOwnedBrowserLaunchSpec;

use crate::task_authorization::{
    MAX_TASK_AUTHORIZATION_ACTIONS, MAX_TASK_AUTHORIZATION_TTL_MS,
    TRUSTED_TASK_AUTHORIZATION_LEASE_VALIDATION_SCHEMA, TRUSTED_TASK_AUTHORIZATION_SCHEMA,
    TRUSTED_TASK_AUTHORIZATION_VALIDATION_SCHEMA, TrustedTaskActionScope,
    TrustedTaskAuthorizationBrowserScope, TrustedTaskAuthorizationHost,
    TrustedTaskAuthorizationHostError, TrustedTaskAuthorizationLease,
    TrustedTaskAuthorizationLeaseValidationRequest, TrustedTaskAuthorizationRequest,
    TrustedTaskAuthorizationStatus, TrustedTaskAuthorizationValidationDecision,
    TrustedTaskAuthorizationValidationRequest,
};
use crate::{MAX_APPLICATION_LABEL_CHARS, MAX_TASK_GRANT_ID_CHARS};

const MAX_BROKER_AUTHORIZATIONS: usize = 256;

/// Exact scope registered only by an authenticated embedding after explicit
/// user input. This value never crosses Host IPC.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrustedTaskAuthorizationRegistration {
    pub connection_id: Option<String>,
    pub task_id: Option<String>,
    pub task_grant_id: String,
    pub application_label: String,
    pub target: TrustedTaskAuthorizationTarget,
    pub allowed_host_methods: Vec<String>,
    pub allowed_actions: Vec<TrustedTaskActionScope>,
    pub allowed_browser_origins: Vec<String>,
    pub browser_scope: Option<TrustedTaskAuthorizationBrowserScope>,
    /// An exact pre-created directory owned by the authenticated embedding.
    /// It is immutable for this registration and never nominated through Host IPC.
    pub recording_output_dir: Option<String>,
    pub recording_audio_grant: Option<dcc_cua_protocol::recording_audio::ProcessAudioGrant>,
    /// Stable constructor-owned journal root; native code owns target indices
    /// and UUID epochs so unresolved preparation cannot be bypassed by a task.
    pub capture_preparation:
        Option<dcc_cua_protocol::capture_preparation::CapturePreparationAuthorization>,
    pub expires_at_unix_ms: u64,
}

/// User-visible target scope registered before a task starts.
///
/// Exact windows preserve the existing attach contract. Owned browsers expose
/// only a closed launch specification; their PID and HWND are accepted from
/// the trusted Host exactly once after DCC-CUA launches and observes them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrustedTaskAuthorizationTarget {
    ExactWindow { process_id: u32, window_handle: u64 },
    OwnedBrowser(ComputerUseOwnedBrowserLaunchSpec),
}

/// Opaque reference that an embedding may place in a task grant. It carries no
/// authority without the constructor-owned broker state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrustedTaskAuthorizationReceipt {
    pub authorization_id: String,
    pub window_capability: String,
    pub expires_at_unix_ms: u64,
}

impl TrustedTaskAuthorizationRegistration {
    /// Validate the operator-owned recording root before allocating a task
    /// directory. This read-only check grants no task or filesystem authority.
    pub fn validate_recording_directory(
        directory: &str,
    ) -> Result<(), TrustedTaskAuthorizationBrokerError> {
        crate::task_grant::validate_recording_output_location(directory)
            .map_err(|_| TrustedTaskAuthorizationBrokerError::InvalidRegistration {
                reason: "recording output must be an existing ordinary absolute directory without reparse ancestors".into(),
            })
    }

    pub fn validate_capture_preparation_directory(
        directory: &str,
    ) -> Result<(), TrustedTaskAuthorizationBrokerError> {
        crate::task_grant::validate_recording_output_location(directory)
            .map_err(|_| TrustedTaskAuthorizationBrokerError::InvalidRegistration {
                reason: "capture preparation journal must be an existing ordinary absolute directory without reparse ancestors".into(),
            })
    }

    /// Validate a proposed exact task scope before presenting it to a user.
    pub fn validate(&self) -> Result<(), TrustedTaskAuthorizationBrokerError> {
        validate_registration(self)
    }
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum TrustedTaskAuthorizationBrokerError {
    #[error("task authorization registration is invalid: {reason}")]
    InvalidRegistration { reason: String },
    #[error("task authorization was not found")]
    NotFound,
    #[error("task authorization broker is unavailable")]
    Unavailable,
}

/// Move-only issuer capability held by the embedding's authenticated user-input
/// surface. It is intentionally neither serializable nor reachable from Host
/// IPC.
pub struct TrustedTaskAuthorizationIssuer {
    state: Arc<Mutex<BrokerState>>,
}

impl TrustedTaskAuthorizationIssuer {
    pub fn register(
        &self,
        registration: TrustedTaskAuthorizationRegistration,
    ) -> Result<TrustedTaskAuthorizationReceipt, TrustedTaskAuthorizationBrokerError> {
        self.register_inner(registration, None, None)
    }

    /// Bind a local read-only task to immutable selectors and one process lifetime.
    pub fn register_guide(
        &self,
        registration: TrustedTaskAuthorizationRegistration,
        targets: Vec<dcc_cua_protocol::guide::GuideTarget>,
    ) -> Result<TrustedTaskAuthorizationReceipt, TrustedTaskAuthorizationBrokerError> {
        registration.validate()?;
        let TrustedTaskAuthorizationTarget::ExactWindow {
            process_id,
            window_handle,
        } = registration.target
        else {
            return invalid("guide requires an exact window");
        };
        if registration.allowed_host_methods != ["guide_target"]
            || !registration.allowed_actions.is_empty()
            || !registration.allowed_browser_origins.is_empty()
        {
            return invalid("guide requires an isolated read-only grant");
        }
        let scope = dcc_cua_core::GuideScope::bind(process_id, window_handle, targets).map_err(
            |reason| TrustedTaskAuthorizationBrokerError::InvalidRegistration {
                reason: reason.into(),
            },
        )?;
        self.register_inner(registration, None, Some(scope))
    }

    pub fn register_navigation(
        &self,
        registration: TrustedTaskAuthorizationRegistration,
        profile: dcc_cua_protocol::guide::NavigationProfile,
    ) -> Result<TrustedTaskAuthorizationReceipt, TrustedTaskAuthorizationBrokerError> {
        self.register_navigation_with_presenter(registration, profile, None)
    }

    /// Only the embedding can supply the local transport owner's PID and
    /// creation timestamp. Neither value comes from tool arguments.
    pub fn register_navigation_with_presenter(
        &self,
        registration: TrustedTaskAuthorizationRegistration,
        profile: dcc_cua_protocol::guide::NavigationProfile,
        presenter: Option<(u32, u64)>,
    ) -> Result<TrustedTaskAuthorizationReceipt, TrustedTaskAuthorizationBrokerError> {
        registration.validate()?;
        let TrustedTaskAuthorizationTarget::ExactWindow {
            process_id,
            window_handle,
        } = registration.target
        else {
            return invalid("navigation requires an exact window");
        };
        if !crate::task_authorization::valid_profile_scope(
            profile,
            &registration.allowed_host_methods,
            &registration.allowed_actions,
        ) || !registration.allowed_browser_origins.is_empty()
        {
            return invalid(
                "navigation requires exclusive methods and its own explicit permission",
            );
        }
        if (profile.is_auto() && !registration.allowed_actions.is_empty()) != presenter.is_some() {
            return invalid("automatic navigation requires a live presenter");
        }
        let scope = dcc_cua_core::GuideScope::bind_navigation(process_id, window_handle, profile)
            .and_then(|scope| match presenter {
                Some(owner) => scope.with_presenter(owner),
                None => Ok(scope),
            })
            .map_err(
                |reason| TrustedTaskAuthorizationBrokerError::InvalidRegistration {
                    reason: reason.into(),
                },
            )?;
        self.register_inner(registration, None, Some(scope))
    }

    /// A trusted embedding may tighten lifetime with an already-retained deadline.
    pub fn register_with_monotonic_deadline(
        &self,
        registration: TrustedTaskAuthorizationRegistration,
        deadline: Instant,
    ) -> Result<TrustedTaskAuthorizationReceipt, TrustedTaskAuthorizationBrokerError> {
        self.register_inner(registration, Some(deadline), None)
    }

    fn register_inner(
        &self,
        registration: TrustedTaskAuthorizationRegistration,
        deadline: Option<Instant>,
        guide_scope: Option<dcc_cua_core::GuideScope>,
    ) -> Result<TrustedTaskAuthorizationReceipt, TrustedTaskAuthorizationBrokerError> {
        registration.validate()?;
        if !crate::task_authorization::valid_scoped_methods(
            &registration.allowed_host_methods,
            &registration.allowed_actions,
            guide_scope.as_ref(),
        ) {
            return invalid("guide requires an immutable local authorization");
        }
        let now = crate::task_authorization::unix_time_millis();
        let mut state = self
            .state
            .lock()
            .map_err(|_| TrustedTaskAuthorizationBrokerError::Unavailable)?;
        state
            .authorizations
            .retain(|_, record| record.registration.expires_at_unix_ms > now);
        if state.authorizations.len() >= MAX_BROKER_AUTHORIZATIONS {
            return Err(TrustedTaskAuthorizationBrokerError::Unavailable);
        }
        let authorization_id = loop {
            let candidate = format!("task-auth-{}", Uuid::new_v4());
            if !state.authorizations.contains_key(&candidate) {
                break candidate;
            }
        };
        let expires_at_unix_ms = registration.expires_at_unix_ms;
        let recording_authorization = Arc::new(match deadline {
            Some(deadline) => dcc_cua_core::RecordingAuthorization::with_monotonic_deadline(
                expires_at_unix_ms,
                deadline,
            ),
            None => dcc_cua_core::RecordingAuthorization::new(expires_at_unix_ms),
        });
        recording_authorization.with_active(|| ()).map_err(|_| {
            TrustedTaskAuthorizationBrokerError::InvalidRegistration {
                reason: "the retained task deadline has expired".into(),
            }
        })?;
        let window_capability = format!("cua-window-{}", Uuid::new_v4());
        state.authorizations.insert(
            authorization_id.clone(),
            BrokerRecord {
                registration,
                guide_scope,
                window_capability: window_capability.clone(),
                binding: None,
                revoked: false,
                native_target_authorization: None,
                recording_authorization,
            },
        );
        Ok(TrustedTaskAuthorizationReceipt {
            authorization_id,
            window_capability,
            expires_at_unix_ms,
        })
    }

    pub fn revoke(
        &self,
        authorization_id: &str,
    ) -> Result<(), TrustedTaskAuthorizationBrokerError> {
        let mut state = self
            .state
            .lock()
            .map_err(|_| TrustedTaskAuthorizationBrokerError::Unavailable)?;
        let record = state
            .authorizations
            .get_mut(authorization_id)
            .ok_or(TrustedTaskAuthorizationBrokerError::NotFound)?;
        record.revoked = true;
        record.recording_authorization.revoke();
        if let Some(authorization) = &record.native_target_authorization {
            authorization.revoke();
        }
        Ok(())
    }
}

/// Create a split-capability task-authorization broker.
///
/// The issuer must remain inside the authenticated embedding. Only the returned
/// Host trait object is installed in `HostSecurityServices`.
pub fn trusted_task_authorization_broker() -> (
    TrustedTaskAuthorizationIssuer,
    Arc<dyn TrustedTaskAuthorizationHost>,
) {
    let state = Arc::new(Mutex::new(BrokerState::default()));
    (
        TrustedTaskAuthorizationIssuer {
            state: Arc::clone(&state),
        },
        Arc::new(BrokerHost { state }),
    )
}

impl BrokerRecord {
    fn is_active(&self) -> bool {
        !self.revoked && self.recording_authorization.with_active(|| ()).is_ok()
    }
}

#[derive(Default)]
struct BrokerState {
    authorizations: BTreeMap<String, BrokerRecord>,
}

struct BrokerRecord {
    registration: TrustedTaskAuthorizationRegistration,
    guide_scope: Option<dcc_cua_core::GuideScope>,
    window_capability: String,
    binding: Option<BrokerBinding>,
    revoked: bool,
    recording_authorization: Arc<dcc_cua_core::RecordingAuthorization>,
    native_target_authorization: Option<Arc<dcc_cua_core::NativeTaskAuthorization>>,
}

struct BrokerBinding {
    connection_id: String,
    session_id: String,
    lease_request_digest: String,
    target_process_id: u32,
    target_window_handle: u64,
}

struct BrokerHost {
    state: Arc<Mutex<BrokerState>>,
}

#[async_trait]
impl TrustedTaskAuthorizationHost for BrokerHost {
    fn native_target_authorization(
        &self,
        lease: &TrustedTaskAuthorizationLease,
    ) -> Option<Arc<dcc_cua_core::NativeTaskAuthorization>> {
        let state = self.state.lock().ok()?;
        let record = state.authorizations.get(&lease.authorization_id)?;
        let binding = record.binding.as_ref()?;
        if !record.is_active()
            || record.registration.expires_at_unix_ms != lease.expires_at_unix_ms
            || record.registration.expires_at_unix_ms
                <= crate::task_authorization::unix_time_millis()
            || binding.connection_id != lease.connection_id
            || binding.session_id != lease.session_id
            || binding.lease_request_digest != lease.request_digest
            || binding.target_process_id != lease.target_process_id
            || binding.target_window_handle != lease.target_window_handle
            || record.window_capability != lease.window_capability
            || record.registration.task_grant_id != lease.task_grant_id
            || record.registration.application_label != lease.application_label
            || record.registration.allowed_actions != lease.allowed_actions
            || record.registration.allowed_host_methods != lease.allowed_host_methods
            || record.registration.allowed_browser_origins != lease.allowed_browser_origins
            || record.registration.browser_scope != lease.browser_scope
            || record.registration.recording_output_dir != lease.recording_output_dir
            || record.registration.capture_preparation != lease.capture_preparation
        {
            return None;
        }
        record.native_target_authorization.as_ref().map(Arc::clone)
    }

    fn recording_authorization(
        &self,
        lease: &TrustedTaskAuthorizationLease,
    ) -> Option<Arc<dcc_cua_core::RecordingAuthorization>> {
        let state = self.state.lock().ok()?;
        let record = state.authorizations.get(&lease.authorization_id)?;
        let binding = record.binding.as_ref()?;
        if !record.is_active()
            || record.guide_scope != lease.guide_scope
            || record.registration.expires_at_unix_ms != lease.expires_at_unix_ms
            || binding.connection_id != lease.connection_id
            || binding.session_id != lease.session_id
            || binding.lease_request_digest != lease.request_digest
            || binding.target_process_id != lease.target_process_id
            || binding.target_window_handle != lease.target_window_handle
            || record.window_capability != lease.window_capability
            || record.registration.task_grant_id != lease.task_grant_id
            || record.registration.application_label != lease.application_label
        {
            return None;
        }
        record.recording_authorization.with_active(|| ()).ok()?;
        Some(Arc::clone(&record.recording_authorization))
    }

    async fn authorize(
        &self,
        request: TrustedTaskAuthorizationRequest,
    ) -> Result<TrustedTaskAuthorizationLease, TrustedTaskAuthorizationHostError> {
        if request.schema != TRUSTED_TASK_AUTHORIZATION_SCHEMA {
            return Err(TrustedTaskAuthorizationHostError::Denied);
        }
        let now = crate::task_authorization::unix_time_millis();
        let mut state = self.state.lock().map_err(|_| unavailable())?;
        let record = state
            .authorizations
            .get_mut(&request.authorization_id)
            .ok_or(TrustedTaskAuthorizationHostError::Denied)?;
        let registration = &record.registration;
        let target_matches = match registration.target {
            TrustedTaskAuthorizationTarget::ExactWindow {
                process_id,
                window_handle,
            } => {
                request.target_process_id == process_id
                    && request.target_window_handle == window_handle
            }
            TrustedTaskAuthorizationTarget::OwnedBrowser(_) => {
                request.target_process_id != 0 && request.target_window_handle != 0
            }
        };
        let exact_match = request.task_grant_id == registration.task_grant_id
            && request.application_label == registration.application_label
            && request.window_capability == record.window_capability
            && registration
                .task_id
                .as_deref()
                .is_none_or(|expected| request.session_id == expected)
            && registration
                .connection_id
                .as_deref()
                .is_none_or(|expected| request.connection_id == expected)
            && target_matches;
        if !record.is_active()
            || record.binding.is_some()
            || registration.expires_at_unix_ms <= now
            || !exact_match
        {
            return Err(TrustedTaskAuthorizationHostError::Denied);
        }
        record.binding = Some(BrokerBinding {
            connection_id: request.connection_id.clone(),
            session_id: request.session_id.clone(),
            lease_request_digest: request.request_digest.clone(),
            target_process_id: request.target_process_id,
            target_window_handle: request.target_window_handle,
        });
        if registration.allowed_actions.iter().any(|action| {
            matches!(
                action.authorization_category.as_str(),
                "credential" | "account_access"
            ) && match action.input_kind.as_str() {
                "semantic" | "raw_input" => registration
                    .allowed_host_methods
                    .iter()
                    .any(|method| method == "execute_action"),
                "browser" => {
                    action.action == "browser_type"
                        && action.secret_input
                        && registration
                            .allowed_host_methods
                            .iter()
                            .any(|method| method == "browser_type")
                }
                _ => false,
            }
        }) {
            record.native_target_authorization = Some(Arc::new(
                dcc_cua_core::NativeTaskAuthorization::with_shared_lifetime(
                    request.target_process_id,
                    request.target_window_handle,
                    Arc::clone(&record.recording_authorization),
                ),
            ));
        }
        Ok(TrustedTaskAuthorizationLease {
            guide_scope: record.guide_scope.clone(),
            connection_id: request.connection_id,
            authorization_id: request.authorization_id,
            session_id: request.session_id,
            task_grant_id: request.task_grant_id,
            application_label: request.application_label,
            window_capability: request.window_capability,
            target_process_id: request.target_process_id,
            target_window_handle: request.target_window_handle,
            allowed_actions: registration.allowed_actions.clone(),
            allowed_host_methods: registration.allowed_host_methods.clone(),
            allowed_browser_origins: registration.allowed_browser_origins.clone(),
            browser_scope: registration.browser_scope.clone(),
            recording_output_dir: registration.recording_output_dir.clone(),
            recording_audio_grant: registration.recording_audio_grant.clone(),
            capture_preparation: registration.capture_preparation.clone(),
            issued_at_unix_ms: now,
            expires_at_unix_ms: registration.expires_at_unix_ms,
            request_digest: request.request_digest,
        })
    }

    async fn validate(
        &self,
        request: TrustedTaskAuthorizationValidationRequest,
    ) -> Result<TrustedTaskAuthorizationValidationDecision, TrustedTaskAuthorizationHostError> {
        if request.schema != TRUSTED_TASK_AUTHORIZATION_VALIDATION_SCHEMA {
            return Err(unavailable());
        }
        let state = self.state.lock().map_err(|_| unavailable())?;
        let record = state
            .authorizations
            .get(&request.authorization_id)
            .ok_or_else(unavailable)?;
        let binding = record.binding.as_ref().ok_or_else(unavailable)?;
        let registration = &record.registration;
        let exact_match = request.session_id == binding.session_id
            && request.connection_id == binding.connection_id
            && request.lease_request_digest == binding.lease_request_digest
            && request.task_grant_id == registration.task_grant_id
            && request.application_label == registration.application_label
            && request.window_capability == record.window_capability
            && request.target_process_id == binding.target_process_id
            && request.target_window_handle == binding.target_window_handle
            && registration.allowed_actions.contains(&request.action_scope);
        if !exact_match {
            return Err(unavailable());
        }
        Ok(TrustedTaskAuthorizationValidationDecision {
            status: if !record.is_active() {
                TrustedTaskAuthorizationStatus::Revoked
            } else {
                TrustedTaskAuthorizationStatus::Active
            },
            request_digest: request.request_digest,
        })
    }

    async fn validate_lease(
        &self,
        request: TrustedTaskAuthorizationLeaseValidationRequest,
    ) -> Result<TrustedTaskAuthorizationValidationDecision, TrustedTaskAuthorizationHostError> {
        if request.schema != TRUSTED_TASK_AUTHORIZATION_LEASE_VALIDATION_SCHEMA {
            return Err(unavailable());
        }
        let state = self.state.lock().map_err(|_| unavailable())?;
        let record = state
            .authorizations
            .get(&request.authorization_id)
            .ok_or_else(unavailable)?;
        let binding = record.binding.as_ref().ok_or_else(unavailable)?;
        let registration = &record.registration;
        let exact_match = request.session_id == binding.session_id
            && request.connection_id == binding.connection_id
            && request.lease_request_digest == binding.lease_request_digest
            && request.task_grant_id == registration.task_grant_id
            && request.application_label == registration.application_label
            && request.window_capability == record.window_capability
            && request.target_process_id == binding.target_process_id
            && request.target_window_handle == binding.target_window_handle;
        if !exact_match {
            return Err(unavailable());
        }
        Ok(TrustedTaskAuthorizationValidationDecision {
            status: if !record.is_active() {
                TrustedTaskAuthorizationStatus::Revoked
            } else {
                TrustedTaskAuthorizationStatus::Active
            },
            request_digest: request.request_digest,
        })
    }
}

fn validate_registration(
    registration: &TrustedTaskAuthorizationRegistration,
) -> Result<(), TrustedTaskAuthorizationBrokerError> {
    if let Some(connection_id) = registration.connection_id.as_deref() {
        validate_identity(connection_id, 256, "connection_id")?;
    }
    if let Some(task_id) = registration.task_id.as_deref() {
        validate_identity(task_id, 256, "task_id")?;
    }
    validate_identity(
        &registration.task_grant_id,
        MAX_TASK_GRANT_ID_CHARS,
        "task_grant_id",
    )?;
    validate_identity(
        &registration.application_label,
        MAX_APPLICATION_LABEL_CHARS,
        "application_label",
    )?;
    if matches!(
        registration.target,
        TrustedTaskAuthorizationTarget::ExactWindow { process_id: 0, .. }
            | TrustedTaskAuthorizationTarget::ExactWindow {
                window_handle: 0,
                ..
            }
    ) {
        return invalid("the exact target PID and window handle must be non-zero");
    }
    let audio_target = match registration.target {
        TrustedTaskAuthorizationTarget::ExactWindow {
            process_id,
            window_handle,
        } => (process_id, window_handle),
        _ => (0, 0),
    };
    if !crate::recording_audio::valid_scope(
        registration.recording_audio_grant.as_ref(),
        audio_target.0,
        audio_target.1,
        registration.recording_output_dir.as_deref(),
        &registration.allowed_actions,
        &registration.allowed_host_methods,
    ) {
        return invalid(
            "recording audio requires its independent exact-window grant, action and recording lifecycle",
        );
    }
    let now = crate::task_authorization::unix_time_millis();
    if registration.expires_at_unix_ms <= now
        || registration.expires_at_unix_ms.saturating_sub(now) > MAX_TASK_AUTHORIZATION_TTL_MS
    {
        return invalid("expiry must be in the future and no more than 24 hours away");
    }
    let actions = registration
        .allowed_actions
        .iter()
        .cloned()
        .collect::<BTreeSet<_>>();
    // An empty set grants no actions; every action still requires explicit membership.
    if actions.len() != registration.allowed_actions.len()
        || actions.len() > MAX_TASK_AUTHORIZATION_ACTIONS
        || !actions.iter().all(TrustedTaskActionScope::validate)
    {
        return invalid("allowed actions must be unique, closed, and bounded");
    }
    let methods = registration
        .allowed_host_methods
        .iter()
        .collect::<BTreeSet<_>>();
    if methods.is_empty()
        || methods.len() != registration.allowed_host_methods.len()
        || methods.len() > 64
        || methods.iter().any(|method| {
            !crate::task_authorization_scope::is_task_authorizable_host_method(method)
        })
    {
        return invalid("allowed Host methods must be unique, closed, and non-empty");
    }
    let origins = registration
        .allowed_browser_origins
        .iter()
        .collect::<BTreeSet<_>>();
    let preparation_requested = registration
        .allowed_host_methods
        .iter()
        .any(|method| method.starts_with("capture_preparation_"));
    let preparation_action = registration
        .allowed_actions
        .iter()
        .any(TrustedTaskActionScope::is_capture_preparation);
    if preparation_requested != registration.capture_preparation.is_some()
        || preparation_action != registration.capture_preparation.is_some()
    {
        return invalid(
            "capture preparation requires its trusted journal permission and closed action scope",
        );
    }
    if let Some(authorization) = registration.capture_preparation.as_ref()
        && (!matches!(
            registration.target,
            TrustedTaskAuthorizationTarget::ExactWindow { .. }
        ) || authorization.max_lifetime_ms == 0
            || authorization.max_lifetime_ms
                > dcc_cua_protocol::capture_preparation::MAX_PREPARATION_LIFETIME_MS
            || TrustedTaskAuthorizationRegistration::validate_capture_preparation_directory(
                &authorization.journal_directory,
            )
            .is_err()
            || registration.recording_output_dir.as_deref()
                == Some(authorization.journal_directory.as_str())
            || registration.browser_scope.is_some()
            || !registration.allowed_browser_origins.is_empty()
            || ![
                "get_window_state",
                "capture_preparation_begin",
                "capture_preparation_state",
                "capture_preparation_stop",
            ]
            .iter()
            .all(|required| {
                registration
                    .allowed_host_methods
                    .iter()
                    .any(|method| method == required)
            }))
    {
        return invalid(
            "capture preparation requires an exact window, separate ordinary stable journal root, bounded lifetime, native state read and complete begin/state/stop methods",
        );
    }
    if let Some(directory) = registration.recording_output_dir.as_deref()
        && (!matches!(
            registration.target,
            TrustedTaskAuthorizationTarget::ExactWindow { .. }
        ) || crate::task_grant::validate_recording_output_location(directory).is_err()
            || !["recording_start", "recording_state", "recording_stop"]
                .iter()
                .all(|required| {
                    registration
                        .allowed_host_methods
                        .iter()
                        .any(|method| method == required)
                }))
    {
        return invalid(
            "manual recording requires an exact window, a pre-created ordinary directory, and start/state/stop methods",
        );
    }
    if origins.len() != registration.allowed_browser_origins.len()
        || origins.len() > MAX_TASK_AUTHORIZATION_ACTIONS
        || origins
            .iter()
            .any(|origin| !crate::task_authorization::valid_browser_origin(origin))
    {
        return invalid("allowed browser origins must be unique exact HTTP(S) origins");
    }
    if let Some(scope) = registration.browser_scope.as_ref()
        && (!scope.validate()
            || matches!(
                registration.target,
                TrustedTaskAuthorizationTarget::OwnedBrowser(_)
            )
            || registration.allowed_browser_origins.as_slice() != [scope.origin.as_str()]
            || !registration
                .allowed_host_methods
                .iter()
                .any(|method| method == "browser_snapshot"))
    {
        return invalid(
            "an exact browser scope requires an exact window, its sole origin, and browser_snapshot",
        );
    }
    Ok(())
}

fn validate_identity(
    value: &str,
    max_chars: usize,
    field: &str,
) -> Result<(), TrustedTaskAuthorizationBrokerError> {
    if value.is_empty()
        || value != value.trim()
        || value.chars().count() > max_chars
        || value.chars().any(char::is_control)
    {
        return invalid(format!(
            "{field} must contain 1..{max_chars} printable characters without surrounding whitespace"
        ));
    }
    Ok(())
}

fn invalid<T>(reason: impl Into<String>) -> Result<T, TrustedTaskAuthorizationBrokerError> {
    Err(TrustedTaskAuthorizationBrokerError::InvalidRegistration {
        reason: reason.into(),
    })
}

fn unavailable() -> TrustedTaskAuthorizationHostError {
    TrustedTaskAuthorizationHostError::Unavailable {
        reason: "the constructor-owned task authorization broker rejected the request".into(),
    }
}
