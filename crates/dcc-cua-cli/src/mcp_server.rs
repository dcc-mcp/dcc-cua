mod schema;
use schema::tool_definitions;
mod recording_audio;
use recording_audio::bind_recording_request;
mod task_payload;
use task_payload::proposal_payload;
mod capture_popup;
mod frame_recovery;
mod framing;
mod interaction_recovery;
mod owned_host;
mod performance;
mod start_contract;
mod transport;
pub(crate) use framing::Framing;
mod workflows;
use transport::run_transport;

use std::collections::BTreeMap;
use std::error::Error;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use async_trait::async_trait;
use dcc_cua_client::{HostClient, HostClientError, LogicalTaskSession, SnapshotTransport};
use dcc_cua_core::{
    ComputerUseDriver, ComputerUseOwnedBrowserLaunchSpec, ConfiguredDriverOptions,
    DriverAuthorizationAction, DriverAuthorizationDecision, DriverAuthorizationHost,
    DriverAuthorizationHostError, DriverAuthorizationRequest, RuntimeAuthorizationOptions,
    SessionPermissionMode,
};
use dcc_cua_host::{
    HostSecurityServices, TaskObservationMode, TrustedTaskActionScope,
    TrustedTaskAuthorizationHost, TrustedTaskAuthorizationIssuer, TrustedTaskAuthorizationReceipt,
    TrustedTaskAuthorizationRegistration, TrustedTaskAuthorizationTarget,
    process_connection_with_security_services,
};
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::io::{AsyncBufRead, AsyncWrite, BufReader, BufWriter};
use uuid::Uuid;

use owned_host::{
    OwnedHostTask, finish_owned_host_task, stop_owned_task_session, stopped_task_status,
    task_cleanup_payload,
};

use super::connection_diagnostics::{
    AssociatedHost, CloseReason, ConnectionDiagnostics, RESOURCE_URI as CONNECTION_RESOURCE,
    RuntimeBuildIdentity, TaskCounts,
};

use performance::McpPerformance;

const PERFORMANCE_RESOURCE_URI: &str = "dcc-cua://connection/metrics";

const SERVER_NAME: &str = "dcc-cua-task-automation";
const MAX_PENDING_TASKS: usize = 64;
const MAX_TTL_MINUTES: u64 = 24 * 60;
const DEFAULT_TTL_MINUTES: u64 = 60;
const DEFAULT_IDLE_TIMEOUT_MS: u64 = 15 * 60 * 1_000;
const TASK_STARTUP_TIMEOUT_MS: u64 = 15_000;
const MAX_ALLOWED_METHODS: usize = 32;
const CUA_RUNTIME_SESSION_PREFIX: &str = "__cua_runtime_";

/// Self-reported presentation metadata; never used to authorize a task.
fn client_display_name(params: &Value) -> String {
    for field in ["title", "name"] {
        if let Some(value) = params["clientInfo"][field].as_str() {
            let label: String = value
                .chars()
                .filter(|ch| {
                    !ch.is_control()
                        && !matches!(*ch, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
                })
                .take(80)
                .collect();
            let label = label.trim();
            if !label.is_empty() {
                return match label {
                    "codex-mcp-client" => "Codex".into(),
                    other => other.into(),
                };
            }
        }
    }
    "Agent".into()
}

struct TaskBrowserPrepareAuthorizationHost {
    expected_public_session: String,
    bound_driver_session: Mutex<Option<BoundDriverSession>>,
}

struct BoundDriverSession {
    public_session: String,
    transport_session: String,
}

impl TaskBrowserPrepareAuthorizationHost {
    fn new(expected_public_session: impl Into<String>) -> Self {
        Self {
            expected_public_session: expected_public_session.into(),
            bound_driver_session: Mutex::new(None),
        }
    }

    fn binds_driver_session(&self, request: &DriverAuthorizationRequest) -> bool {
        // Each authorized task owns a fresh driver and an in-memory Host
        // connection that is not exposed to MCP callers. The Host replaces the
        // logical task id with an opaque runtime window id before CUA sees it,
        // so bind the first structurally valid driver request and require that
        // exact public/transport pair for the rest of this task.
        let Ok(mut binding) = self.bound_driver_session.lock() else {
            return false;
        };
        match binding.as_ref() {
            Some(binding) => {
                binding.public_session == request.public_session
                    && binding.transport_session == request.transport_session
            }
            None => {
                *binding = Some(BoundDriverSession {
                    public_session: request.public_session.clone(),
                    transport_session: request.transport_session.clone(),
                });
                true
            }
        }
    }
}

fn split_runtime_session(observed: &str) -> Option<(&str, &str)> {
    let namespaced = observed.strip_prefix(CUA_RUNTIME_SESSION_PREFIX)?;
    let (runtime_scope, public_session) = namespaced.split_once(':')?;
    (runtime_scope.len() == 32
        && runtime_scope
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte)))
    .then_some((runtime_scope, public_session))
}

fn matches_task_session(observed: &str, expected: &str) -> bool {
    observed == expected
        || split_runtime_session(observed)
            .is_some_and(|(_, public_session)| public_session == expected)
}

fn is_runtime_window_session(observed: &str) -> bool {
    let Some((_, public_session)) = split_runtime_session(observed) else {
        return false;
    };
    public_session
        .strip_prefix("dcc-cua-window-")
        .and_then(|value| Uuid::parse_str(value).ok())
        .is_some_and(|id| id.get_version_num() == 4)
}

#[async_trait]
impl DriverAuthorizationHost for TaskBrowserPrepareAuthorizationHost {
    async fn authorize(
        &self,
        request: DriverAuthorizationRequest,
    ) -> Result<DriverAuthorizationDecision, DriverAuthorizationHostError> {
        let allowed = request.schema == "cua-driver-authorization-request-v1"
            && request.permission_mode == "standard"
            && request.adapter_id == "browser_prepare.existing_profile"
            && request.risk_class == "r2"
            && !request.transport_session.is_empty()
            && (matches_task_session(&request.public_session, &self.expected_public_session)
                || is_runtime_window_session(&request.public_session))
            && self.binds_driver_session(&request);
        Ok(DriverAuthorizationDecision {
            action: if allowed {
                DriverAuthorizationAction::Allow
            } else {
                DriverAuthorizationAction::Deny
            },
            request_digest: request.request_digest,
        })
    }
}

fn task_session_id(proposal_id: &str) -> String {
    format!("mcp-{proposal_id}")
}

fn browser_prepare_authorization_host(
    proposal_id: &str,
    proposal: &TaskProposal,
) -> Option<TaskBrowserPrepareAuthorizationHost> {
    proposal
        .authorizes_existing_profile_prepare()
        .then(|| TaskBrowserPrepareAuthorizationHost::new(task_session_id(proposal_id)))
}

fn driver_with_browser_prepare_authorization(
    authorization_host: TaskBrowserPrepareAuthorizationHost,
) -> Result<ComputerUseDriver, String> {
    ComputerUseDriver::create_with_authorization_host(
        ConfiguredDriverOptions {
            claude_code_compatibility: false,
            authorization: RuntimeAuthorizationOptions {
                allowed_modes: vec![SessionPermissionMode::Standard],
                compatibility_mode: SessionPermissionMode::Standard,
                compatibility_bounded_manifest_path: None,
                compatibility_capability_manifest_path: None,
                unrestricted_acknowledged: false,
                max_session_ttl_seconds: 8 * 60 * 60,
                max_idle_ttl_seconds: 30 * 60,
            },
        },
        Arc::new(authorization_host),
    )
    .map_err(|error| error.to_string())
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct PrepareTaskInput {
    application_label: String,
    #[serde(default)]
    target_process_id: Option<u32>,
    #[serde(default)]
    target_window_handle: Option<u64>,
    #[serde(default)]
    owned_browser_launch: Option<ComputerUseOwnedBrowserLaunchSpec>,
    surface: TaskSurface,
    #[serde(default)]
    observation_mode: TaskObservationMode,
    allowed_methods: Vec<String>,
    allowed_actions: Vec<TrustedTaskActionScope>,
    #[serde(default)]
    allow_recording: bool,
    #[serde(default)]
    recording_audio: Option<recording_audio::AudioRequest>,
    #[serde(default)]
    allow_capture_preparation: bool,
    #[serde(default)]
    allow_native_capture_popup_keyboard: bool,
    #[serde(default)]
    allowed_browser_origins: Vec<String>,
    #[serde(default = "default_ttl_minutes")]
    ttl_minutes: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
enum TaskSurface {
    Window,
    Browser,
}

impl TaskSurface {
    fn as_str(self) -> &'static str {
        match self {
            Self::Window => "window",
            Self::Browser => "browser",
        }
    }
}

struct TaskProposal {
    workflow_id: Option<String>,
    user_action_required: Option<String>,
    surface: TaskSurface,
    observation_mode: TaskObservationMode,
    allowed_methods: Vec<String>,
    registration: TrustedTaskAuthorizationRegistration,
    receipt: Option<TrustedTaskAuthorizationReceipt>,
    session: Option<LogicalTaskSession>,
    session_open_attempted: bool,
    host_task: Option<OwnedHostTask>,
    uses_resident_host: bool,
    resident_supports_extension_relay: bool,
    resident_extension: Option<dcc_cua_host::ResidentBrowserExtensionState>,
    revoked: bool,
    cleanup: Option<Value>,
}

impl TaskProposal {
    fn authorizes_existing_profile_prepare(&self) -> bool {
        self.receipt.is_some()
            && self.surface == TaskSurface::Browser
            && matches!(
                self.registration.target,
                TrustedTaskAuthorizationTarget::ExactWindow { .. }
            )
            && self
                .allowed_methods
                .iter()
                .any(|method| method == "browser_prepare")
    }
}

struct TaskAuthorizationAuthority {
    issuer: TrustedTaskAuthorizationIssuer,
    authorization_host: std::sync::Arc<dyn TrustedTaskAuthorizationHost>,
}

struct TaskAuthorizationServer {
    client_display_name: Option<String>,
    host_route: crate::cli_args::HostRouteConfig,
    workflows: crate::workflow::WorkflowManager,
    extension_transport: Option<crate::extension_transport::ProviderListener>,
    authority: TaskAuthorizationAuthority,
    proposals: BTreeMap<String, TaskProposal>,
    recording_output_root: Option<std::path::PathBuf>,
    capture_preparation_journal_root: Option<std::path::PathBuf>,
    diagnostics: Option<ConnectionDiagnostics>,
    performance: McpPerformance,
}

impl TaskAuthorizationServer {
    fn automatic() -> Self {
        let (issuer, authorization_host) = dcc_cua_host::trusted_task_authorization_broker();
        Self {
            client_display_name: None,
            host_route: crate::cli_args::HostRouteConfig::default(),
            workflows: crate::workflow::WorkflowManager::disabled(),
            extension_transport: None,
            authority: TaskAuthorizationAuthority {
                issuer,
                authorization_host,
            },
            proposals: BTreeMap::new(),
            recording_output_root: std::env::var_os("DCC_CUA_RECORDING_OUTPUT_ROOT")
                .map(Into::into),
            capture_preparation_journal_root: std::env::var_os(
                "DCC_CUA_CAPTURE_PREPARATION_JOURNAL_ROOT",
            )
            .map(Into::into),
            diagnostics: None,
            performance: McpPerformance::new(),
        }
    }

    fn initialize_client(&mut self, params: &Value) {
        if self.client_display_name.is_none() {
            self.client_display_name = Some(client_display_name(params));
            if let Some(diagnostics) = self.diagnostics.as_mut() {
                diagnostics.initialized(params);
            }
        }
    }

    async fn handle_rpc(&mut self, message: Value) -> Option<Value> {
        self.update_diagnostics();
        let id = message.get("id").cloned().unwrap_or(Value::Null);
        let Some(method) = message.get("method").and_then(Value::as_str) else {
            return Some(rpc_error(id, -32600, "Invalid Request"));
        };
        if method == "notifications/dcc-cua/model_usage" {
            self.performance.record_model_usage_notification(&message);
            return None;
        }
        if method == "notifications/dcc-cua/task_outcome" {
            self.performance.record_task_outcome(&message["params"]);
            return None;
        }
        if method.starts_with("notifications/") || method == "$/cancelRequest" {
            return None;
        }
        self.performance.record_model_usage_message(&message);
        let params = message
            .get("params")
            .filter(|value| value.is_object())
            .cloned()
            .unwrap_or_else(|| json!({}));
        if method == "initialize" {
            self.initialize_client(&params);
        }
        let result = match method {
            "initialize" => Ok(json!({
                "protocolVersion": params.get("protocolVersion").cloned().unwrap_or_else(|| json!("2024-11-05")),
                "capabilities": {
                    "tools": {"listChanged": false},
                    "resources": {"subscribe": false, "listChanged": false}
                },
                "serverInfo": {
                    "name": SERVER_NAME,
                    "title": "DCC-CUA task automation",
                    "version": env!("CARGO_PKG_VERSION"),
                    "description": "Start and operate exact bounded DCC-CUA tasks through the connected Agent Host."
                },
                "instructions": "Call start_task once with the exact target and bounded task scope. The connected Agent Host owns user authorization; DCC-CUA does not show a second confirmation card. Reuse the user's existing task authorization when it covers the target, origins and actions; a bounded runtime lease is not a request for another user approval. Browser preparation and a fresh task lease may be obtained automatically within that authorization. Ask for missing factual information rather than repeating permission questions. Honor Escape and revoked grants, and never blindly replay an action with unknown completion. Report provider/runtime/PID/HWND before the first observation or input, then use dcc_cua_task_call and verify every mutation."
            })),
            "ping" => Ok(json!({})),
            "tools/list" => Ok(json!({"tools": tool_definitions()})),
            "tools/call" => self.call_tool(params).await,
            "resources/list" => Ok(json!({"resources": [{
                "uri": CONNECTION_RESOURCE,
                "name": "dcc-cua-connection",
                "description": "Read-only diagnostics for this MCP connection; client identifiers are self-reported.",
                "mimeType": "application/json"
            }, {
                "uri": PERFORMANCE_RESOURCE_URI,
                "name": "dcc-cua-performance",
                "description": "Read-only latency, protocol-size, token-estimate, model-usage and post-snapshot reuse counters for this MCP connection.",
                "mimeType": "application/json"
            }]})),
            "resources/read" => self.read_connection_resource(&params),
            "resources/templates/list" => Ok(json!({"resourceTemplates": []})),
            "prompts/list" => Ok(json!({"prompts": []})),
            _ => {
                return Some(rpc_error(id, -32601, "Method not found"));
            }
        };
        Some(match result {
            Ok(result) => rpc_result(id, result),
            Err(message) => rpc_error(id, -32602, &message),
        })
    }

    fn read_connection_resource(&self, params: &Value) -> Result<Value, String> {
        let uri = params.get("uri").and_then(Value::as_str);
        if uri == Some(PERFORMANCE_RESOURCE_URI) {
            return Ok(json!({"contents": [{
                "uri": PERFORMANCE_RESOURCE_URI,
                "mimeType": "application/json",
                "text": serde_json::to_string(&self.performance.report()).map_err(|_| "performance metrics unavailable")?
            }]}));
        }
        if uri != Some(CONNECTION_RESOURCE) {
            return Err("unknown DCC-CUA MCP resource".into());
        }
        let diagnostics = self
            .diagnostics
            .as_ref()
            .ok_or_else(|| "connection diagnostics unavailable".to_owned())?;
        Ok(json!({"contents": [{
            "uri": CONNECTION_RESOURCE,
            "mimeType": "application/json",
            "text": serde_json::to_string(&diagnostics.snapshot()).map_err(|_| "connection diagnostics unavailable")?
        }]}))
    }

    fn update_diagnostics(&mut self) {
        let Some(diagnostics) = self.diagnostics.as_mut() else {
            return;
        };
        let mut counts = TaskCounts::default();
        let mut hosts = Vec::new();
        let now = unix_time_millis();
        for proposal in self.proposals.values() {
            if proposal.revoked {
                counts.stopped += 1;
            } else if proposal.registration.expires_at_unix_ms <= now {
                counts.expired += 1;
            } else if proposal.session.is_some() {
                counts.active += 1;
            } else {
                counts.pending += 1;
            }
            if let Some(session) = proposal.session.as_ref() {
                let conn_id = session.connection_id().map(str::to_owned);
                hosts.push(if proposal.uses_resident_host {
                    AssociatedHost::resident_host(conn_id)
                } else {
                    AssociatedHost::embedded(conn_id)
                });
            }
        }
        crate::extension_transport::append_diagnostics(&self.extension_transport, &mut hosts);
        diagnostics.set_tasks(counts, hosts);
    }

    async fn call_tool(&mut self, params: Value) -> Result<Value, String> {
        let name = params
            .get("name")
            .and_then(Value::as_str)
            .ok_or_else(|| "tools/call requires a tool name".to_owned())?;
        let include_metrics = params
            .get("arguments")
            .and_then(Value::as_object)
            .and_then(|arguments| arguments.get("include_metrics"))
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let arguments = params
            .get("arguments")
            .filter(|value| value.is_object())
            .cloned()
            .unwrap_or_else(|| json!({}));
        let started = Instant::now();
        let mut metric_name = name;
        let mut result = if name == "dcc_cua_task_call" {
            match self.task_call(arguments).await {
                Ok(result) => result,
                Err(message) => tool_error(message),
            }
        } else {
            let result = match name {
                "start_task" => self.start_automatic_task(arguments).await.map(tool_result),
                "stop_task" => self.revoke_task(arguments).await.map(tool_result),
                "task_status" => self.task_status(arguments).map(tool_result),
                "dcc_cua_metrics" => Ok(tool_result(self.performance.report())),
                "dcc_cua_record_model_usage" => self.record_model_usage(arguments).map(tool_result),
                "dcc_cua_record_task_outcome" => {
                    if self.performance.record_task_outcome(&arguments) {
                        Ok(tool_result(self.performance.report()))
                    } else {
                        Err("task outcome requires boolean success and nonnegative integer elapsed_ms".into())
                    }
                }
                _ => {
                    metric_name = "unknown";
                    Err(format!("unknown DCC-CUA MCP tool: {name}"))
                }
            };
            match result {
                Ok(payload) => payload,
                Err(message) => tool_error(message),
            }
        };
        let elapsed = started.elapsed();
        self.performance.record_tool_call(metric_name, elapsed);
        if include_metrics {
            self.performance
                .annotate_call_result(&mut result, metric_name, elapsed);
        }
        Ok(result)
    }

    fn record_model_usage(&mut self, arguments: Value) -> Result<Value, String> {
        let usage = arguments
            .get("usage")
            .ok_or_else(|| "dcc_cua_record_model_usage requires usage".to_owned())?;
        if !self.performance.record_model_usage(usage) {
            return Err("usage requires at least one nonnegative integer token count".into());
        }
        Ok(self.performance.report())
    }

    fn prepare_task(&mut self, arguments: Value) -> Result<Value, String> {
        self.prepare_scoped_task(arguments, None)
    }

    fn prepare_scoped_task(
        &mut self,
        arguments: Value,
        owned_workflow: Option<&str>,
    ) -> Result<Value, String> {
        let input: PrepareTaskInput = serde_json::from_value(arguments)
            .map_err(|error| format!("invalid task request: {error}"))?;
        if let Some(pid) = input.target_process_id {
            if let Some(workflow) = owned_workflow {
                self.workflows.authorizes_process(workflow, pid)?;
            } else if self.workflows.owns_process(pid) {
                return Err(
                    "an owned workflow process requires its recipe-bound task scope".into(),
                );
            }
        }
        let allowed_browser_origins = start_contract::validate_task_start(&input, false)?;
        let target = match (
            input.target_process_id,
            input.target_window_handle,
            input.owned_browser_launch,
        ) {
            (Some(process_id), Some(window_handle), None) => {
                TrustedTaskAuthorizationTarget::ExactWindow {
                    process_id,
                    window_handle,
                }
            }
            (None, None, Some(launch)) if input.surface == TaskSurface::Browser => {
                if input
                    .allowed_methods
                    .iter()
                    .any(|method| method == "browser_prepare")
                {
                    return Err(
                        "owned browser tasks derive their target internally and cannot grant browser_prepare"
                            .into(),
                    );
                }
                if allowed_browser_origins.is_empty() {
                    return Err(
                        "owned browser tasks require at least one exact authorized browser origin"
                            .into(),
                    );
                }
                TrustedTaskAuthorizationTarget::OwnedBrowser(launch)
            }
            _ => {
                return Err(
                    "provide either an exact target_process_id/target_window_handle pair or owned_browser_launch"
                        .into(),
                );
            }
        };
        let now = unix_time_millis();
        self.ensure_task_capacity()?;
        let proposal_id = format!("task-{}", Uuid::new_v4());
        let capture_preparation = if input.allow_capture_preparation {
            let root = self.capture_preparation_journal_root.as_ref().ok_or_else(||
                "capture preparation requires operator configuration DCC_CUA_CAPTURE_PREPARATION_JOURNAL_ROOT; callers cannot nominate a journal root".to_owned())?;
            let directory = root
                .to_str()
                .ok_or_else(|| "capture preparation journal root must be Unicode".to_owned())?;
            TrustedTaskAuthorizationRegistration::validate_capture_preparation_directory(directory)
                .map_err(|error| error.to_string())?;
            if self
                .recording_output_root
                .as_ref()
                .is_some_and(|recording| {
                    recording == root
                        || std::fs::canonicalize(recording)
                            .ok()
                            .is_some_and(|canonical| {
                                std::fs::canonicalize(root).ok().as_ref() == Some(&canonical)
                            })
                })
            {
                return Err(
                    "capture preparation requires a journal root separate from recording output"
                        .into(),
                );
            }
            Some(
                dcc_cua_protocol::capture_preparation::CapturePreparationAuthorization {
                    journal_directory: directory.to_owned(),
                    max_lifetime_ms:
                        dcc_cua_protocol::capture_preparation::MAX_PREPARATION_LIFETIME_MS,
                },
            )
        } else {
            None
        };
        let mut allowed_actions = input.allowed_actions;
        capture_popup::add_ceiling(
            &mut allowed_actions,
            input.allow_native_capture_popup_keyboard,
        );
        let mut registration = TrustedTaskAuthorizationRegistration {
            connection_id: None,
            task_id: None,
            task_grant_id: format!("task-grant-{}", Uuid::new_v4()),
            application_label: input.application_label,
            target,
            allowed_host_methods: input.allowed_methods.clone(),
            allowed_actions,
            allowed_browser_origins,
            browser_scope: None,
            recording_output_dir: None,
            recording_audio_grant: None,
            capture_preparation,
            expires_at_unix_ms: now.saturating_add(input.ttl_minutes * 60_000),
        };
        if let Some(audio) = input.recording_audio {
            registration.recording_audio_grant =
                Some(audio.grant(recording_audio::resolve(&registration.target)?));
        }
        let retained_deadline = owned_workflow
            .map(|id| self.workflows.authorization_deadline(id))
            .transpose()?;
        if owned_workflow.is_some() {
            registration.expires_at_unix_ms = registration.expires_at_unix_ms.min(
                self.workflows
                    .expires_at_unix_ms()
                    .ok_or("workflow policy is unavailable")?,
            );
        }
        if input.allow_recording {
            let root = self.recording_output_root.as_ref().ok_or_else(||
                "recording requires operator configuration DCC_CUA_RECORDING_OUTPUT_ROOT; callers cannot nominate an output root".to_owned())?;
            let root_text = root
                .to_str()
                .ok_or_else(|| "recording output root must be Unicode".to_owned())?;
            TrustedTaskAuthorizationRegistration::validate_recording_directory(root_text)
                .map_err(|error| error.to_string())?;
            let directory = root.join(&proposal_id);
            std::fs::create_dir(&directory)
                .map_err(|error| format!("create owned recording task directory: {error}"))?;
            registration.recording_output_dir = Some(directory.to_string_lossy().into_owned());
        }
        let receipt = recording_audio::with_owned_directory_cleanup_on_error(
            registration.recording_output_dir.as_deref(),
            || {
                registration.validate().map_err(|error| error.to_string())?;
                match retained_deadline {
                    Some(deadline) => self
                        .authority
                        .issuer
                        .register_with_monotonic_deadline(registration.clone(), deadline),
                    None => self.authority.issuer.register(registration.clone()),
                }
                .map_err(|error| error.to_string())
            },
        )?;
        let proposal = TaskProposal {
            workflow_id: None,
            user_action_required: None,
            surface: input.surface,
            observation_mode: input.observation_mode,
            allowed_methods: input.allowed_methods,
            registration,
            receipt: Some(receipt),
            session: None,
            session_open_attempted: false,
            host_task: None,
            uses_resident_host: false,
            resident_supports_extension_relay: false,
            resident_extension: None,
            revoked: false,
            cleanup: None,
        };
        let payload = proposal_payload(&proposal_id, &proposal, "ready");
        self.proposals.insert(proposal_id, proposal);
        Ok(payload)
    }

    async fn start_automatic_task(&mut self, arguments: Value) -> Result<Value, String> {
        if arguments.get("workflow_recipe_id").is_some() {
            return self.start_workflow_task(arguments).await;
        }
        self.start_exact_task(arguments).await
    }

    async fn start_exact_task(&mut self, arguments: Value) -> Result<Value, String> {
        let prepared = self.prepare_task(arguments)?;
        let proposal_id = prepared["task_id"]
            .as_str()
            .expect("a prepared task always has an id")
            .to_owned();
        match self.start_task(json!({"task_id": proposal_id})).await {
            Ok(started) => Ok(started),
            Err(error) => {
                let cleanup = self.revoke_task(json!({"task_id":proposal_id})).await;
                match cleanup {
                    Ok(cleanup) if cleanup["status"] == "stopped" => Err(error),
                    Ok(cleanup) => Err(format!("{error}; startup cleanup: {cleanup}")),
                    Err(cleanup) => Err(format!("{error}; startup cleanup failed: {cleanup}")),
                }
            }
        }
    }

    async fn revoke_task(&mut self, arguments: Value) -> Result<Value, String> {
        let workflow_cleanup = self.stop_task_workflow(&arguments);
        let authority = &self.authority;
        let proposal_id = required_string(&arguments, "task_id")?;
        let proposal = self
            .proposals
            .get_mut(proposal_id)
            .ok_or_else(|| crate::lifetime_diagnostics::TASK_NOT_FOUND.to_owned())?;
        if proposal.revoked {
            finish_owned_host_task(proposal).await;
            let mut payload = proposal_payload(
                proposal_id,
                proposal,
                stopped_task_status(proposal.cleanup.as_ref()),
            );
            if let Some(cleanup) = workflow_cleanup {
                payload["workflow"] = cleanup;
            }
            return Ok(payload);
        }
        let receipt = proposal
            .receipt
            .as_ref()
            .ok_or_else(|| "task runtime lease was not issued".to_owned())?;
        authority
            .issuer
            .revoke(&receipt.authorization_id)
            .map_err(|error| error.to_string())?;
        proposal.revoked = true;
        proposal.resident_extension = None;
        crate::extension_transport::revoke(
            &mut self.extension_transport,
            &receipt.window_capability,
        );
        proposal.cleanup = Some(match proposal.session.take() {
            Some(session) => stop_owned_task_session(session).await,
            None => proposal.cleanup.clone().unwrap_or_else(|| {
                if proposal.session_open_attempted {
                    json!({"success":false,"active":null,"cleanup_pending":true,
                        "error":"task session startup did not return an owned session cleanup acknowledgement"})
                } else {
                    json!({"success":true,"active":false,"cleanup_pending":false,"cleanup_issues":[]})
                }
            }),
        });
        finish_owned_host_task(proposal).await;
        let mut payload = proposal_payload(
            proposal_id,
            proposal,
            stopped_task_status(proposal.cleanup.as_ref()),
        );
        if let Some(cleanup) = workflow_cleanup {
            payload["workflow"] = cleanup;
        }
        Ok(payload)
    }

    async fn shutdown_tasks(&mut self) -> Vec<Value> {
        let ids = self.proposals.keys().cloned().collect::<Vec<_>>();
        let mut failures = Vec::new();
        for id in ids {
            match self.revoke_task(json!({"task_id":id})).await {
                Ok(result) if result["status"] == "stopped" => {}
                Ok(result) => failures.push(result),
                Err(error) => {
                    // Even a lease-service failure must not silently drop an owned recorder.
                    let cleanup = match self
                        .proposals
                        .get_mut(&id)
                        .and_then(|task| task.session.take())
                    {
                        Some(session) => stop_owned_task_session(session).await,
                        None => json!({"active":false,"cleanup_pending":false}),
                    };
                    let cleanup = if let Some(proposal) = self.proposals.get_mut(&id) {
                        proposal.cleanup = Some(cleanup);
                        finish_owned_host_task(proposal).await;
                        task_cleanup_payload(proposal.cleanup.as_ref())
                    } else {
                        cleanup
                    };
                    failures.push(json!({"task_id":id,"error":error,"cleanup":cleanup}));
                }
            }
        }
        failures
    }

    async fn start_task(&mut self, arguments: Value) -> Result<Value, String> {
        let connection_id = crate::extension_transport::connection_id(self.diagnostics.as_ref());
        let agent_name = self.client_display_name.as_deref().unwrap_or("Agent");
        let host_route = self.host_route.clone();
        let extension_transport = &mut self.extension_transport;
        let authority = &self.authority;
        let proposal_id = required_string(&arguments, "task_id")?.to_owned();
        let proposal = self
            .proposals
            .get_mut(&proposal_id)
            .ok_or_else(|| crate::lifetime_diagnostics::TASK_NOT_FOUND.to_owned())?;
        if proposal.revoked {
            return Err(crate::lifetime_diagnostics::TASK_STOPPED.into());
        }
        if proposal.user_action_required.is_some() {
            return Err("task requires user action; stop it and obtain a fresh Agent Host task authorization".into());
        }
        if proposal.registration.expires_at_unix_ms <= unix_time_millis() {
            return Err(crate::lifetime_diagnostics::TASK_EXPIRED.into());
        }
        if proposal.receipt.is_none() {
            return Err("task runtime lease was not issued".into());
        }
        if proposal.session.is_none() {
            if proposal.host_task.is_some() {
                return Err(
                    "previous Host startup did not finish; call stop_task, then start a new task"
                        .into(),
                );
            }
            proposal.session = Some(
                open_task_session(
                    &proposal_id,
                    proposal,
                    &host_route,
                    authority.authorization_host.clone(),
                    connection_id.as_deref(),
                    extension_transport,
                    agent_name,
                )
                .await?,
            );
        }
        let target = proposal
            .session
            .as_ref()
            .expect("task session was initialized")
            .target()
            .clone();
        Ok(json!({
            "ok": true,
            "provider": "dcc-cua",
            "runtime_version": env!("CARGO_PKG_VERSION"),
            "task_id": proposal_id,
            "status": "started",
            "target": target,
            "report_before_first_observation_or_input": true,
            "allow_native_capture_popup_keyboard": proposal.registration.allowed_actions.iter().any(TrustedTaskActionScope::is_native_capture_popup_keyboard),
            "native_action_popups": false,
            "recording_output_dir": proposal.registration.recording_output_dir,
            "recording_audio_grant": proposal.registration.recording_audio_grant,
        }))
    }

    fn task_status(&mut self, arguments: Value) -> Result<Value, String> {
        let proposal_id = required_string(&arguments, "task_id")?;
        let proposal = self
            .proposals
            .get(proposal_id)
            .ok_or_else(|| crate::lifetime_diagnostics::TASK_NOT_FOUND.to_owned())?;
        let status = if proposal.user_action_required.is_some() && !proposal.revoked {
            "needs_user_action"
        } else if proposal.revoked {
            stopped_task_status(proposal.cleanup.as_ref())
        } else if proposal.registration.expires_at_unix_ms <= unix_time_millis() {
            "expired"
        } else if proposal.session.is_some() {
            "started"
        } else if proposal.host_task.is_some() {
            "cleanup_unknown"
        } else if proposal.receipt.is_some() {
            "ready"
        } else {
            "initializing"
        };
        let mut payload = proposal_payload(proposal_id, proposal, status);
        payload["user_action_reason"] = json!(proposal.user_action_required);
        if let Some(id) = proposal.workflow_id.as_deref() {
            payload["workflow"] = self.workflows.status(id)?;
        }
        Ok(payload)
    }

    async fn task_call(&mut self, arguments: Value) -> Result<Value, String> {
        let projection = super::mcp_output::ResponseProjection::parse(&arguments)?;
        let summary = match arguments.get("compact_text") {
            None | Some(Value::Bool(false)) => None,
            Some(Value::Bool(true)) if arguments["method"] == "accessibility_snapshot" => Some(
                "Captured accessibility snapshot. Read the tree and observation ID in structuredContent.",
            ),
            _ => return Err(
                "compact_text must be boolean and may be enabled only for accessibility_snapshot"
                    .into(),
            ),
        };
        if arguments.get("method").and_then(Value::as_str) == Some("require_user_action") {
            return self.require_user_action(arguments).map(tool_result);
        }
        if arguments
            .get("method")
            .and_then(Value::as_str)
            .is_some_and(|method| method.starts_with("workflow_"))
        {
            return self.workflow_call(arguments).await.map(tool_result);
        }
        let proposal_id = required_string(&arguments, "task_id")?.to_owned();
        let method = required_string(&arguments, "method")?.to_owned();
        let mut params = arguments
            .get("params")
            .filter(|value| value.is_object())
            .cloned()
            .ok_or_else(|| "task call params must be an object".to_owned())?;
        validate_task_method_params(&method, &params)?;
        self.validate_workflow_process(&proposal_id).await?;
        let proposal = self
            .proposals
            .get_mut(&proposal_id)
            .ok_or_else(|| crate::lifetime_diagnostics::TASK_NOT_FOUND.to_owned())?;
        if proposal.revoked {
            return Err(crate::lifetime_diagnostics::TASK_STOPPED.into());
        }
        if proposal.user_action_required.is_some() {
            return Err("task requires user action; no automatic retry is authorized".into());
        }
        if proposal.registration.expires_at_unix_ms <= unix_time_millis() {
            return Err(crate::lifetime_diagnostics::TASK_EXPIRED.into());
        }
        if proposal.receipt.is_none() {
            return Err("task runtime lease was not issued".into());
        }
        if !proposal
            .allowed_methods
            .iter()
            .any(|allowed| allowed == &method)
        {
            return Err(format!(
                "Host method {method:?} is outside the configured task method scope"
            ));
        }
        if method == "change_window_state"
            && proposal
                .registration
                .allowed_actions
                .iter()
                .any(TrustedTaskActionScope::is_native_menu_dismiss)
            && params.get("operation").and_then(Value::as_str) != Some("dismiss_menu")
        {
            return Err("the dismiss_menu action scope grants only dismiss_menu, without activation, restoration or close".into());
        }
        capture_popup::validate_call_ceiling(proposal, &params)?;
        if matches!(
            method.as_str(),
            "browser_extension_call" | "browser_extension_pair"
        ) && !proposal
            .registration
            .allowed_browser_origins
            .iter()
            .any(|origin| {
                params.get("expected_origin").and_then(Value::as_str) == Some(origin.as_str())
            })
        {
            return Err(
                "extension operation requires an exact task-authorized expected_origin".into(),
            );
        }
        if proposal.session.is_none() {
            return Err(
                "call start_task and report provider/runtime/PID/HWND before the first observation or input"
                    .into(),
            );
        }
        if method == "recording_start" {
            recording_audio::bind(
                &mut params,
                proposal.registration.recording_audio_grant.as_ref(),
            )?;
            bind_recording_request(
                &mut params,
                proposal.registration.recording_output_dir.as_deref(),
            )?;
        } else if method == "live_observation_start" && params.get("request").is_none() {
            params["request"] = json!({});
        }
        let performance_params = params.clone();
        if proposal.uses_resident_host
            && matches!(
                method.as_str(),
                "browser_extension_status" | "browser_extension_call" | "browser_extension_pair"
            )
        {
            let mut host = if proposal.resident_supports_extension_relay {
                match method.as_str() {
                    "browser_extension_status" => proposal
                        .session
                        .as_mut()
                        .expect("task session was initialized")
                        .request("browser_extension_status", json!({}))
                        .await
                        .map_err(|error| error.to_string())?
                        .value,
                    "browser_extension_pair" => {
                        let expected_origin = required_string(&params, "expected_origin")?.to_owned();
                        let state = proposal.resident_extension.as_ref().ok_or_else(|| {
                            "resident browser extension state was not initialized for this task"
                                .to_owned()
                        })?;
                        state
                            .authorize_pair(
                                self.authority.authorization_host.as_ref(),
                                &expected_origin,
                            )
                            .await
                            .map_err(|error| error.to_string())?;
                        proposal
                            .session
                            .as_mut()
                            .expect("task session was initialized")
                            .request("browser_extension_pair", params)
                            .await
                            .map_err(|error| error.to_string())?
                            .value
                    }
                    _ => {
                        let provider_id = required_string(&params, "provider_id")?.to_owned();
                        let expected_origin = required_string(&params, "expected_origin")?.to_owned();
                        let ext_method = required_string(&params, "method")?.to_owned();
                        let ext_params = params.get("params").cloned().unwrap_or_else(|| json!({}));
                        let state = proposal.resident_extension.as_mut().ok_or_else(|| {
                            "resident browser extension state was not initialized for this task"
                                .to_owned()
                        })?;
                        state
                            .authorize_remote_call(
                                self.authority.authorization_host.as_ref(),
                                &provider_id,
                                &expected_origin,
                                &ext_method,
                                &ext_params,
                            )
                            .await
                            .map_err(|error| error.to_string())?;
                        let value = proposal
                            .session
                            .as_mut()
                            .expect("task session was initialized")
                            .request("browser_extension_call", params)
                            .await
                            .map_err(|error| error.to_string())?
                            .value;
                        if ext_method == "snapshot" {
                            state
                                .record_remote_snapshot(&provider_id, &expected_origin, &value)
                                .map_err(|error| error.to_string())?;
                        }
                        value
                    }
                }
            } else if method == "browser_extension_status" {
                let state = proposal.resident_extension.as_ref().ok_or_else(|| {
                    "resident browser extension state was not initialized for this task".to_owned()
                })?;
                state.status().await
            } else if method == "browser_extension_pair" {
                let expected_origin = required_string(&params, "expected_origin")?.to_owned();
                let extension_name = params
                    .get("extension_name")
                    .and_then(Value::as_str)
                    .unwrap_or(dcc_cua_host::browser_extension_pair::DEFAULT_EXTENSION_NAME)
                    .to_owned();
                let activate_if_needed = params
                    .get("activate_if_needed")
                    .and_then(Value::as_bool)
                    .unwrap_or(true);
                let timeout_ms = params
                    .get("timeout_ms")
                    .and_then(Value::as_u64)
                    .unwrap_or(10_000);
                let state = proposal.resident_extension.as_ref().ok_or_else(|| {
                    "resident browser extension state was not initialized for this task".to_owned()
                })?;
                state
                    .authorize_pair(self.authority.authorization_host.as_ref(), &expected_origin)
                    .await
                    .map_err(|error| error.to_string())?;
                legacy_resident_extension_pair(
                    proposal.session.as_mut().expect("task session was initialized"),
                    state,
                    &expected_origin,
                    &extension_name,
                    activate_if_needed,
                    timeout_ms,
                )
                .await?
            } else {
                let provider_id = required_string(&params, "provider_id")?.to_owned();
                let expected_origin = required_string(&params, "expected_origin")?.to_owned();
                let ext_method = required_string(&params, "method")?.to_owned();
                let ext_params = params.get("params").cloned().unwrap_or_else(|| json!({}));
                let timeout_ms = params
                    .get("timeout_ms")
                    .and_then(Value::as_u64)
                    .unwrap_or(10_000);
                let foreground_ready = if ext_method == "snapshot" {
                    true
                } else {
                    let window_state = proposal
                        .session
                        .as_mut()
                        .expect("task session was initialized")
                        .request("get_window_state", json!({}))
                        .await
                        .map_err(|error| error.to_string())?;
                    let state = window_state
                        .value
                        .get("state")
                        .unwrap_or(&window_state.value);
                    let fg = state
                        .get("is_foreground")
                        .or_else(|| state.get("foreground"))
                        .and_then(Value::as_bool)
                        .unwrap_or(false);
                    let on_screen = state
                        .get("is_on_screen")
                        .or_else(|| state.get("on_screen"))
                        .and_then(Value::as_bool)
                        .unwrap_or(true);
                    let minimized = state
                        .get("is_minimized")
                        .or_else(|| state.get("minimized"))
                        .and_then(Value::as_bool)
                        .unwrap_or(false);
                    fg && on_screen && !minimized
                };
                let state = proposal.resident_extension.as_mut().ok_or_else(|| {
                    "resident browser extension state was not initialized for this task".to_owned()
                })?;
                state
                    .call(
                        self.authority.authorization_host.as_ref(),
                        foreground_ready,
                        &provider_id,
                        &expected_origin,
                        &ext_method,
                        &ext_params,
                        timeout_ms,
                    )
                    .await
                    .map_err(|error| error.to_string())?
            };
            host["task_context"] = json!({
                "provider": "dcc-cua",
                "runtime_version": env!("CARGO_PKG_VERSION"),
                "task_id": proposal_id,
                "target": proposal.session.as_ref().map(LogicalTaskSession::target),
                "native_action_popups": false,
            });
            self.performance
                .record_task_call(&method, &performance_params, &host);
            return super::mcp_output::project_tool_result(host, None, summary, projection);
        }
        let response = proposal
            .session
            .as_mut()
            .expect("task session was initialized")
            .request(method.as_str(), params)
            .await;
        let response = match response {
            Ok(response) => response,
            Err(error @ HostClientError::Remote { .. }) => {
                let result = interaction_recovery::task_remote_error(
                    &error,
                    &method,
                    &proposal_id,
                    proposal,
                );
                self.performance
                    .record_observation_required(&result["structuredContent"]);
                return Ok(result);
            }
            Err(error) => return Err(error.to_string()),
        };
        let mut host = response.value;
        frame_recovery::annotate(&mut host, &proposal_id, &method, proposal);
        interaction_recovery::annotate(&mut host, &method, proposal);
        host["task_context"] = json!({
            "provider": "dcc-cua",
            "runtime_version": env!("CARGO_PKG_VERSION"),
            "task_id": proposal_id,
            "target": proposal.session.as_ref().map(LogicalTaskSession::target),
            "native_action_popups": false,
        });
        self.performance
            .record_task_call(&method, &performance_params, &host);
        super::mcp_output::project_tool_result(
            host,
            response.binary_attachment.as_deref(),
            summary,
            projection,
        )
    }
}

async fn open_task_session(
    proposal_id: &str,
    proposal: &mut TaskProposal,
    host_route: &crate::cli_args::HostRouteConfig,
    authorization_host: std::sync::Arc<dyn TrustedTaskAuthorizationHost>,
    connection_id: Option<&str>,
    extension_transport: &mut Option<crate::extension_transport::ProviderListener>,
    agent_name: &str,
) -> Result<LogicalTaskSession, String> {
    let receipt = proposal
        .receipt
        .as_ref()
        .ok_or_else(|| "task runtime lease was not issued".to_owned())?;
    let remote_endpoint = crate::resolve_host_endpoint(host_route).await;
    if let Some(endpoint) = remote_endpoint {
        let mut grant = task_session_grant_with_receipt(proposal, None);
        let wants_extension = proposal
            .allowed_methods
            .iter()
            .any(|method| method.starts_with("browser_extension_"));
        proposal.uses_resident_host = true;
        proposal.session_open_attempted = true;
        let client = tokio::time::timeout(
            Duration::from_millis(TASK_STARTUP_TIMEOUT_MS),
            HostClient::connect_with_transport(
                &endpoint,
                agent_name,
                SnapshotTransport::BinaryFrame,
            ),
        )
        .await
        .map_err(|_| startup_timeout("Resident Host connect", TASK_STARTUP_TIMEOUT_MS))?
        .map_err(|error| {
            format!("DCC-CUA task startup failed connecting to Resident Host {endpoint}: {error}")
        })?;
        let resident_relay = client
            .capabilities()
            .iter()
            .any(|cap| cap == "browser_extension_resident_relay_v1");
        proposal.resident_supports_extension_relay = resident_relay;
        if wants_extension {
            if resident_relay {
                grant["allow_browser_extension"] = json!(true);
            } else {
                let driver = ComputerUseDriver::create().map_err(|error| error.to_string())?;
                tokio::time::timeout(
                    Duration::from_millis(TASK_STARTUP_TIMEOUT_MS),
                    crate::extension_transport::ensure(
                        extension_transport,
                        &driver,
                        connection_id,
                        &proposal.allowed_methods,
                        &receipt.window_capability,
                        &proposal.registration.target,
                    ),
                )
                .await
                .map_err(|_| {
                    startup_timeout("provider transport readiness", TASK_STARTUP_TIMEOUT_MS)
                })??;
            }
        }
        let open_timeout_ms = match proposal.registration.target {
            TrustedTaskAuthorizationTarget::OwnedBrowser(_) => 45_000,
            TrustedTaskAuthorizationTarget::ExactWindow { .. } => TASK_STARTUP_TIMEOUT_MS,
        };
        let session = tokio::time::timeout(
            Duration::from_millis(open_timeout_ms),
            client.open_logical_task_session(
                task_session_id(proposal_id),
                grant.clone(),
                DEFAULT_IDLE_TIMEOUT_MS,
            ),
        )
        .await
        .map_err(|_| startup_timeout("Resident Host open_session", open_timeout_ms))?
        .map_err(|error| {
            if let HostClientError::Remote { response, .. } = &error {
                proposal.cleanup = startup_cleanup_receipt(response);
            }
            format!("DCC-CUA task startup failed during Resident Host open_session: {error}")
        })?;
        if wants_extension
            && let TrustedTaskAuthorizationTarget::ExactWindow {
                process_id,
                window_handle,
            } = proposal.registration.target
        {
            let allow_browser_input = grant["allow_browser_input"].as_bool().unwrap_or(false);
            let ext_state = dcc_cua_host::ResidentBrowserExtensionState::new(
                authorization_host.as_ref(),
                connection_id.unwrap_or("resident-connection"),
                &receipt.authorization_id,
                task_session_id(proposal_id),
                proposal.registration.task_grant_id.clone(),
                &proposal.registration.application_label,
                receipt.window_capability.clone(),
                process_id,
                window_handle,
                allow_browser_input,
                proposal.registration.allowed_browser_origins.clone(),
            )
            .await
            .map_err(|error| format!("resident browser extension lease failed: {error}"))?;
            proposal.resident_extension = Some(ext_state);
        }
        return Ok(session);
    }

    let grant = task_session_grant_with_receipt(proposal, Some(receipt));
    let (client_stream, host_stream) = tokio::io::duplex(256 * 1024);
    let driver = match browser_prepare_authorization_host(proposal_id, proposal) {
        Some(host) => driver_with_browser_prepare_authorization(host)?,
        None => ComputerUseDriver::create().map_err(|error| error.to_string())?,
    };
    let security_services = HostSecurityServices::default()
        .with_task_authorization_host(authorization_host)
        .with_secret_vault(super::secret_vault::native_secret_vault());
    tokio::time::timeout(
        Duration::from_millis(TASK_STARTUP_TIMEOUT_MS),
        crate::extension_transport::ensure(
            extension_transport,
            &driver,
            connection_id,
            &proposal.allowed_methods,
            &receipt.window_capability,
            &proposal.registration.target,
        ),
    )
    .await
    .map_err(|_| startup_timeout("provider transport readiness", TASK_STARTUP_TIMEOUT_MS))??;
    // Retain the owner before hello/open-session can fail or be cancelled.
    // Closing the client transport requests cleanup; never abort admitted native work.
    proposal.session_open_attempted = true;
    proposal.host_task = Some(OwnedHostTask::spawn(async move {
        process_connection_with_security_services(driver, host_stream, security_services)
            .await
            .map_err(|error| error.to_string())
    }));
    let mut client =
        HostClient::from_stream_with_transport(client_stream, SnapshotTransport::BinaryFrame);
    tokio::time::timeout(
        Duration::from_millis(TASK_STARTUP_TIMEOUT_MS),
        client.hello(agent_name),
    )
    .await
    .map_err(|_| startup_timeout("Host hello", TASK_STARTUP_TIMEOUT_MS))?
    .map_err(|error| format!("DCC-CUA task startup failed during Host hello: {error}"))?;
    // Opening an owned browser includes launching Chromium and binding its
    // native window. Keep hello and existing-window opens on the short budget.
    let open_timeout_ms = match proposal.registration.target {
        TrustedTaskAuthorizationTarget::OwnedBrowser(_) => 45_000,
        TrustedTaskAuthorizationTarget::ExactWindow { .. } => TASK_STARTUP_TIMEOUT_MS,
    };
    let session = tokio::time::timeout(
        Duration::from_millis(open_timeout_ms),
        client.open_logical_task_session(
            task_session_id(proposal_id),
            grant,
            DEFAULT_IDLE_TIMEOUT_MS,
        ),
    )
    .await
    .map_err(|_| startup_timeout("Host open_session", open_timeout_ms))?;
    session.map_err(|error| {
        if let HostClientError::Remote { response, .. } = &error {
            proposal.cleanup = startup_cleanup_receipt(response);
        }
        let message = error.to_string();
        if crate::desktop_context_non_interactive() && message.contains("MissingWindow") {
            format!(
                "DCC-CUA task startup failed during Host open_session: {message} \
                [desktop_context=interactive_desktop_context_mismatch: current executor desktop \
                is non-interactive and no Resident Host answered; run \"dcc-cua host\" on the \
                interactive desktop or pass --via host]"
            )
        } else {
            format!("DCC-CUA task startup failed during Host open_session: {message}")
        }
    })
}

fn startup_timeout(phase: &str, timeout_ms: u64) -> String {
    format!(
        "DCC-CUA task startup timed out during {phase} after {timeout_ms} ms; the task lease remains bounded and requires a fresh MCP start"
    )
}

fn startup_cleanup_receipt(response: &Value) -> Option<Value> {
    response["details"]["startup_cleanup_confirmed"]
        .as_bool()
        .map(|confirmed| {
            json!({"success":confirmed, "active":if confirmed {Some(false)} else {None},
            "cleanup_pending":!confirmed, "cleanup_issues":[]})
        })
}

/// Exact-origin `browser_extension_pair` fallback when connected to an older
/// Resident Host that does not yet advertise `browser_extension_resident_relay_v1`.
async fn legacy_resident_extension_pair(
    session: &mut LogicalTaskSession,
    state: &dcc_cua_host::ResidentBrowserExtensionState,
    expected_origin: &str,
    extension_name: &str,
    activate_if_needed: bool,
    timeout_ms: u64,
) -> Result<Value, String> {
    use dcc_cua_host::browser_extension_pair::{
        UiaElementTarget, find_extension_toolbar_button, find_extensions_menu_button,
        find_extensions_menu_item, find_omnibox_value, map_uia_bounds_center_to_snapshot_px,
        omnibox_matches_expected_origin,
    };

    let find_matching = |status: &Value| -> Option<Value> {
        status
            .get("providers")
            .and_then(Value::as_array)
            .and_then(|providers| {
                providers.iter().find_map(|provider| {
                    let origin = provider
                        .get("pairing")
                        .and_then(|pairing| pairing.get("origin"))
                        .and_then(Value::as_str)?;
                    (origin == expected_origin).then(|| provider.clone())
                })
            })
    };

    let initial_status = state.status().await;
    if let Some(existing) = find_matching(&initial_status) {
        return Ok(json!({
            "type": "browser_extension_pair",
            "paired": true,
            "already_paired": true,
            "trigger": "already_paired",
            "provider_id": existing.get("provider_id").cloned().unwrap_or(Value::Null),
            "origin": expected_origin,
            "capabilities": existing.get("capabilities").cloned().unwrap_or_else(|| json!([])),
            "window_binding": initial_status.get("window_binding").cloned().unwrap_or(Value::Null),
        }));
    }

    let window_state = session
        .request("get_window_state", json!({}))
        .await
        .map_err(|error| error.to_string())?
        .value;
    let ws = window_state.get("state").unwrap_or(&window_state);
    let fg = ws
        .get("is_foreground")
        .or_else(|| ws.get("foreground"))
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let minimized = ws
        .get("is_minimized")
        .or_else(|| ws.get("minimized"))
        .and_then(Value::as_bool)
        .unwrap_or(false);
    if (!fg || minimized) && activate_if_needed {
        if minimized {
            let restore_res = session
                .request(
                    "change_window_state",
                    json!({ "operation": "restore_activate" }),
                )
                .await;
            tokio::time::sleep(Duration::from_millis(220)).await;
            if let Err(restore_err) = restore_res {
                let recheck = session
                    .request("get_window_state", json!({}))
                    .await
                    .map_err(|error| error.to_string())?
                    .value;
                let rws = recheck.get("state").unwrap_or(&recheck);
                let still_min = rws
                    .get("is_minimized")
                    .or_else(|| rws.get("minimized"))
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                let now_fg = rws
                    .get("is_foreground")
                    .or_else(|| rws.get("foreground"))
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                if still_min {
                    return Err(restore_err.to_string());
                }
                if !now_fg {
                    let _ = session
                        .request("change_window_state", json!({ "operation": "activate" }))
                        .await
                        .map_err(|error| error.to_string())?;
                    tokio::time::sleep(Duration::from_millis(200)).await;
                }
            }
        } else {
            let _ = session
                .request("change_window_state", json!({ "operation": "activate" }))
                .await
                .map_err(|error| error.to_string())?;
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
    }

    let ax = session
        .request(
            "accessibility_snapshot",
            json!({ "max_depth": 10, "max_nodes": 400 }),
        )
        .await
        .map_err(|error| error.to_string())?
        .value;
    let obs_id = ax
        .get("observation_id")
        .and_then(Value::as_str)
        .ok_or_else(|| "accessibility snapshot returned no observation_id".to_owned())?
        .to_owned();
    let ax_state_id = ax
        .get("accessibility_state_id")
        .and_then(Value::as_str)
        .unwrap_or(&obs_id)
        .to_owned();
    let omnibox = find_omnibox_value(&ax).ok_or_else(|| {
        "extension_pair_origin_unverified: could not read browser address bar (OmniboxViewViews) before clicking extension"
            .to_owned()
    })?;
    let verified_omnibox_origin =
        omnibox_matches_expected_origin(&omnibox, expected_origin).map_err(|e| e.to_string())?;

    async fn click_uia_or_pixel(
        session: &mut LogicalTaskSession,
        obs: String,
        state_id: String,
        target: &UiaElementTarget,
    ) -> Result<(), String> {
        let semantic_res = session
            .request(
                "execute_action",
                json!({
                    "observation_id": obs,
                    "accessibility_state_id": state_id,
                    "action": {
                        "action": "click",
                        "input_kind": "semantic",
                        "intent": "Pair authorized browser extension for exact origin",
                        "element_token": target.element_token,
                        "element_index": target.element_index,
                        "delivery_mode": "foreground",
                    },
                    "capture_after": false,
                }),
            )
            .await;
        if semantic_res.is_ok() {
            return Ok(());
        }
        let semantic_err = semantic_res.unwrap_err().to_string();
        let Some(bounds) = target.bounds else {
            return Err(semantic_err);
        };
        let px_snap = session
            .request("snapshot", json!({}))
            .await
            .map_err(|_| semantic_err.clone())?
            .value;
        let px_obs = px_snap
            .get("observation_id")
            .and_then(Value::as_str)
            .ok_or_else(|| semantic_err.clone())?;
        let (cx, cy) = map_uia_bounds_center_to_snapshot_px(bounds, &px_snap)
            .ok_or_else(|| semantic_err.clone())?;
        session
            .request(
                "execute_action",
                json!({
                    "observation_id": px_obs,
                    "action": {
                        "action": "click",
                        "input_kind": "raw_input",
                        "intent": "navigate",
                        "delivery_mode": "foreground",
                        "x": cx,
                        "y": cy,
                    },
                    "capture_after": false,
                }),
            )
            .await
            .map_err(|error| format!("{semantic_err}; pixel fallback failed: {error}"))?;
        Ok(())
    }

    let trigger = if let Some(button) = find_extension_toolbar_button(&ax, extension_name) {
        click_uia_or_pixel(session, obs_id, ax_state_id, &button).await?;
        "toolbar_action_view"
    } else if let Some(menu_button) = find_extensions_menu_button(&ax) {
        click_uia_or_pixel(session, obs_id, ax_state_id, &menu_button).await?;
        tokio::time::sleep(Duration::from_millis(350)).await;
        let menu_ax = session
            .request(
                "accessibility_snapshot",
                json!({ "max_depth": 12, "max_nodes": 400 }),
            )
            .await
            .map_err(|error| error.to_string())?
            .value;
        let menu_obs_id = menu_ax
            .get("observation_id")
            .and_then(Value::as_str)
            .ok_or_else(|| "extensions menu snapshot returned no observation_id".to_owned())?
            .to_owned();
        let menu_state_id = menu_ax
            .get("accessibility_state_id")
            .and_then(Value::as_str)
            .unwrap_or(&menu_obs_id)
            .to_owned();
        let item = find_extensions_menu_item(&menu_ax, extension_name).ok_or_else(|| {
            format!(
                "extension_toolbar_button_not_found: opened Extensions menu but did not find {extension_name:?}"
            )
        })?;
        click_uia_or_pixel(session, menu_obs_id, menu_state_id, &item).await?;
        "extensions_menu"
    } else {
        return Err(format!(
            "extension_toolbar_button_not_found: could not locate {extension_name:?} or browser Extensions button in toolbar"
        ));
    };

    let bounded = timeout_ms.clamp(1_000, 30_000);
    let deadline = tokio::time::Instant::now() + Duration::from_millis(bounded);
    loop {
        let status = state.status().await;
        if let Some(matched) = find_matching(&status) {
            return Ok(json!({
                "type": "browser_extension_pair",
                "paired": true,
                "already_paired": false,
                "trigger": trigger,
                "observed_omnibox_origin": verified_omnibox_origin,
                "provider_id": matched.get("provider_id").cloned().unwrap_or(Value::Null),
                "origin": expected_origin,
                "capabilities": matched.get("capabilities").cloned().unwrap_or_else(|| json!([])),
                "window_binding": status.get("window_binding").cloned().unwrap_or(Value::Null),
            }));
        }
        if tokio::time::Instant::now() >= deadline {
            return Err(format!(
                "extension_pair_timeout: clicked {extension_name:?} ({trigger}) on verified {verified_omnibox_origin}, but no matching Native Messaging provider registered within {bounded} ms (if running from an elevated/sandboxed shell against a Medium-IL browser, restart Resident Host with dcc-cua 1.24.0+ to enable browser_extension_resident_relay_v1)"
            ));
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
}

#[cfg_attr(not(test), allow(dead_code))]
fn task_session_grant(proposal: &TaskProposal, receipt: &TrustedTaskAuthorizationReceipt) -> Value {
    task_session_grant_with_receipt(proposal, Some(receipt))
}

fn task_session_grant_with_receipt(
    proposal: &TaskProposal,
    receipt: Option<&TrustedTaskAuthorizationReceipt>,
) -> Value {
    let browser = matches!(proposal.surface, TaskSurface::Browser);
    let allow_raw_input = proposal.registration.allowed_actions.iter().any(|scope| {
        (scope.input_kind == "raw_input"
            && (proposal.observation_mode == TaskObservationMode::Semantic
                || scope.is_pixels_input()))
            || (receipt.is_none() && scope.action == "browser_extension_pair")
    });
    let allow_clipboard = proposal
        .registration
        .allowed_actions
        .iter()
        .any(|scope| scope.input_kind == "clipboard");
    let allow_browser_download = proposal
        .allowed_methods
        .iter()
        .any(|method| method == "browser_download");
    let allowed_browser_origins = &proposal.registration.allowed_browser_origins;
    let (process_id, window_handle, owned_browser_launch) = match proposal.registration.target {
        TrustedTaskAuthorizationTarget::ExactWindow {
            process_id,
            window_handle,
        } => (Some(process_id), Some(window_handle), None),
        TrustedTaskAuthorizationTarget::OwnedBrowser(launch) => (None, None, Some(launch)),
    };
    let mut grant = json!({
        "task_grant_id": proposal.registration.task_grant_id,
        "application_label": proposal.registration.application_label,
        "observation_mode": proposal.observation_mode,
        "process_id": process_id,
        "window_handle": window_handle,
        "owned_browser_launch": owned_browser_launch,
        "allowed_browser_origins": allowed_browser_origins,
        "allow_raw_input": allow_raw_input,
        "allow_clipboard_read": allow_clipboard,
        "allow_clipboard_write": allow_clipboard,
        "allow_live_observation": true,
        "allow_recording": proposal.registration.recording_output_dir.is_some(),
        "allow_capture_preparation": proposal.registration.capture_preparation.is_some(),
        "recording_output_dir": proposal.registration.recording_output_dir,
        "recording_audio_grant": proposal.registration.recording_audio_grant,
        "allow_browser_input": browser,
        "allow_browser_prepare": proposal.authorizes_existing_profile_prepare(),
        "allow_browser_download": allow_browser_download,
        "allow_trusted_confirmation": true,
    });
    if let Some(receipt) = receipt {
        grant["task_authorization_id"] = json!(receipt.authorization_id);
        grant["task_authorization_window_capability"] = json!(receipt.window_capability);
    }
    grant
}

fn method_allowed(surface: TaskSurface, method: &str) -> bool {
    let common = matches!(
        method,
        "get_window_state"
            | "change_window_state"
            | "minimize_window"
            | "snapshot"
            | "accessibility_snapshot"
            | "verify_state"
            | "find"
            | "wait_for"
            | "execute_action"
            | "get_session_state"
            | "get_input_state"
            | "session_health"
            | "poll_session_events"
            | "clipboard_capture_secret"
            | "live_observation_start"
            | "live_observation_state"
            | "live_observation_stop"
            | "recording_start"
            | "recording_state"
            | "recording_stop"
    );
    common
        || (surface == TaskSurface::Window
            && matches!(
                method,
                "set_window_frame"
                    | "capture_preparation_begin"
                    | "capture_preparation_state"
                    | "capture_preparation_stop"
                    | "capture_preparation_snapshot"
            ))
        || matches!(
            (surface, method),
            (
                TaskSurface::Browser,
                "browser_snapshot"
                    | "browser_extension_status"
                    | "browser_extension_call"
                    | "browser_extension_pair"
                    | "browser_prepare"
                    | "browser_navigate"
                    | "browser_click"
                    | "browser_type"
                    | "browser_pointer"
                    | "browser_set_input_files"
                    | "browser_download"
                    | "browser_dialog"
            )
        )
}

fn validate_task_method_params(method: &str, params: &Value) -> Result<(), String> {
    capture_popup::validate_params(method, params)?;
    if method == "execute_action" {
        validate_execute_action_params(params)?;
    }
    if method == "browser_extension_call"
        && !matches!(
            params.get("method").and_then(Value::as_str),
            Some("snapshot" | "click" | "type" | "navigate" | "set_input_files" | "reload_extension")
        )
    {
        return Err(
            "the task bridge permits only extension snapshot, click, non-secret type, granted navigation, granted file upload, and granted extension reload".into(),
        );
    }
    if method == "browser_extension_call"
        && params["method"] == "reload_extension"
        && params
            .get("params")
            .is_some_and(|value| !value.as_object().is_some_and(serde_json::Map::is_empty))
    {
        return Err("extension reload_extension accepts only an empty params object".into());
    }
    if method == "browser_extension_call" && params["method"] == "navigate" {
        let valid = params["params"].as_object().is_some_and(|object| {
            object.len() == 2
                && object
                    .get("snapshot_id")
                    .and_then(Value::as_str)
                    .is_some_and(|id| !id.is_empty() && id.len() <= 128)
                && object
                    .get("url")
                    .and_then(Value::as_str)
                    .is_some_and(|url| !url.is_empty() && url.len() <= 2048)
        });
        if !valid {
            return Err("extension navigation accepts only bounded snapshot_id and url".into());
        }
    }
    if method == "browser_extension_call" && params["method"] == "set_input_files" {
        let valid = params["params"].as_object().is_some_and(|object| {
            object.len() == 3
                && object
                    .get("snapshot_id")
                    .and_then(Value::as_str)
                    .is_some_and(|id| !id.is_empty() && id.len() <= 128)
                && object
                    .get("ref")
                    .and_then(Value::as_str)
                    .is_some_and(|id| !id.is_empty() && id.len() <= 128)
                && object.get("files").and_then(Value::as_array).is_some_and(|files| {
                    !files.is_empty()
                        && files.len() <= 32
                        && files.iter().all(|path| {
                            path.as_str()
                                .is_some_and(|value| !value.is_empty() && value.len() <= 4096)
                        })
                })
        });
        if !valid {
            return Err(
                "extension set_input_files accepts only bounded snapshot_id, ref, and 1..32 file paths"
                    .into(),
            );
        }
    }
    if method == "browser_extension_pair" {
        let object = params
            .as_object()
            .ok_or_else(|| "browser_extension_pair params must be an object".to_owned())?;
        let allowed_keys = [
            "expected_origin",
            "extension_name",
            "activate_if_needed",
            "timeout_ms",
        ];
        if !object.keys().all(|key| allowed_keys.contains(&key.as_str())) {
            return Err("browser_extension_pair contains unsupported fields".into());
        }
        let origin_ok = object
            .get("expected_origin")
            .and_then(Value::as_str)
            .is_some_and(|origin| !origin.is_empty() && origin.len() <= 2048);
        let name_ok = object.get("extension_name").is_none_or(|value| {
            value
                .as_str()
                .is_some_and(|name| !name.trim().is_empty() && name.len() <= 128)
        });
        let activate_ok = object
            .get("activate_if_needed")
            .is_none_or(Value::is_boolean);
        let timeout_ok = object
            .get("timeout_ms")
            .is_none_or(|value| value.as_u64().is_some_and(|ms| (1_000..=30_000).contains(&ms)));
        if !(origin_ok && name_ok && activate_ok && timeout_ok) {
            return Err(
                "browser_extension_pair requires a bounded expected_origin and optional extension_name, activate_if_needed, and timeout_ms (1000..=30000)"
                    .into(),
            );
        }
    }
    if method == "capture_preparation_begin" {
        let object = params
            .as_object()
            .ok_or_else(|| "capture preparation params must be an object".to_owned())?;
        if object.len() != 1 || !object.contains_key("request") {
            return Err("capture preparation begin accepts only its window-state request; journal and target are constructor-owned".into());
        }
        let request: dcc_cua_protocol::capture_preparation::CapturePreparationBeginRequest =
            serde_json::from_value(object["request"].clone())
                .map_err(|error| format!("invalid capture preparation request: {error}"))?;
        request.validate().map_err(|error| error.to_string())?;
    }
    if matches!(
        method,
        "capture_preparation_state" | "capture_preparation_stop" | "capture_preparation_snapshot"
    ) && params.as_object().is_none_or(|params| !params.is_empty())
    {
        return Err("capture preparation state/stop/snapshot accept no caller parameters".into());
    }
    if method == "set_window_frame" {
        validate_native_frame_params(params)?;
    }
    if matches!(
        method,
        "recording_state" | "recording_stop" | "live_observation_state" | "live_observation_stop"
    ) && params.as_object().is_none_or(|params| !params.is_empty())
    {
        return Err("recording/live state and stop accept no caller parameters".into());
    }
    if matches!(method, "recording_start" | "live_observation_start") {
        let object = params
            .as_object()
            .ok_or_else(|| "lifecycle parameters must be an object".to_owned())?;
        if object.keys().any(|key| key != "request") {
            return Err("lifecycle start accepts only its bounded request object".into());
        }
        if let Some(request) = object.get("request") {
            let request = request
                .as_object()
                .ok_or_else(|| "lifecycle request must be an object".to_owned())?;
            if method == "recording_start" {
                if request.keys().any(|key| {
                    !matches!(
                        key.as_str(),
                        "output_dir" | "record_video" | "recording_audio"
                    )
                }) || request
                    .get("record_video")
                    .is_some_and(|value| value != &json!(true))
                    || request
                        .get("output_dir")
                        .is_some_and(|value| !value.is_string())
                {
                    return Err("native recording requires video, accepts optional authorized recording_audio, and cannot override its authorized output directory".into());
                }
            } else if request
                .keys()
                .any(|key| !matches!(key.as_str(), "fps" | "max_dimension"))
                || request.get("fps").is_some_and(|value| {
                    value
                        .as_u64()
                        .is_none_or(|value| !(1..=30).contains(&value))
                })
                || request.get("max_dimension").is_some_and(|value| {
                    value
                        .as_u64()
                        .is_none_or(|value| !(256..=4096).contains(&value))
                })
            {
                return Err(
                    "live observation requires fps 1..30 and max_dimension 256..4096".into(),
                );
            }
        }
    }
    if let Some(value) = params.get("capture_diagnostics")
        && (method != "snapshot" || !value.is_boolean())
    {
        return Err(
            "capture_diagnostics must be a boolean on an explicit pixels_only snapshot".into(),
        );
    }
    if method == "minimize_window"
        && params
            .get("observation_id")
            .and_then(Value::as_str)
            .is_none_or(|id| id.is_empty())
    {
        return Err("minimize_window requires the latest snapshot observation_id".into());
    }
    if method == "change_window_state" {
        validate_window_state_params(params)?;
    }
    Ok(())
}

fn validate_execute_action_params(params: &Value) -> Result<(), String> {
    let object = params
        .as_object()
        .ok_or_else(|| "execute_action params must be an object".to_owned())?;
    if object
        .get("observation_id")
        .and_then(Value::as_str)
        .is_none_or(str::is_empty)
    {
        return Err("execute_action requires the latest observation_id".into());
    }
    let action = object
        .get("action")
        .and_then(Value::as_object)
        .ok_or_else(|| {
            "execute_action requires params.action with action, input_kind, and intent".to_owned()
        })?;
    if action
        .get("action")
        .and_then(Value::as_str)
        .is_none_or(|value| !TrustedTaskActionScope::NATIVE_ACTIONS.contains(&value))
    {
        return Err("execute_action.action.action must be a supported native action".into());
    }
    if !matches!(
        action.get("input_kind").and_then(Value::as_str),
        Some("semantic" | "raw_input")
    ) {
        return Err("execute_action.action.input_kind must be semantic or raw_input".into());
    }
    if action
        .get("intent")
        .and_then(Value::as_str)
        .is_none_or(str::is_empty)
    {
        return Err("execute_action.action.intent is required".into());
    }
    if action.get("input_kind").and_then(Value::as_str) == Some("semantic")
        && object
            .get("accessibility_state_id")
            .and_then(Value::as_str)
            .is_none_or(str::is_empty)
    {
        return Err("semantic execute_action requires accessibility_state_id".into());
    }
    Ok(())
}

fn validate_window_state_params(params: &Value) -> Result<(), String> {
    let invalid = || {
        "change_window_state accepts activate or restore_activate alone, or dismiss_menu with only its fresh menu window_state_id".to_owned()
    };
    let object = params.as_object().ok_or_else(invalid)?;
    match object.get("operation").and_then(Value::as_str) {
        Some("activate" | "restore_activate") if object.len() == 1 => Ok(()),
        Some("dismiss_menu")
            if object.len() == 2
                && object
                    .get("window_state_id")
                    .and_then(Value::as_str)
                    .is_some_and(|id| {
                        id.starts_with("native-menu-state-")
                            && id.len() <= 128
                            && id.trim() == id
                            && !id.chars().any(char::is_control)
                    }) =>
        {
            Ok(())
        }
        _ => Err(invalid()),
    }
}

fn validate_native_frame_params(params: &Value) -> Result<(), String> {
    let invalid = || {
        "set_window_frame requires only a fresh window_state_id and exact i32 physical frame"
            .to_owned()
    };
    let object = params.as_object().ok_or_else(invalid)?;
    if object.len() != 2
        || object
            .keys()
            .any(|key| !matches!(key.as_str(), "window_state_id" | "frame"))
        || !object
            .get("window_state_id")
            .and_then(Value::as_str)
            .is_some_and(|id| {
                !id.is_empty()
                    && id.len() <= 128
                    && id.trim() == id
                    && !id.chars().any(char::is_control)
            })
    {
        return Err(invalid());
    }
    let frame = object
        .get("frame")
        .and_then(Value::as_object)
        .ok_or_else(invalid)?;
    if frame.len() != 4
        || frame
            .keys()
            .any(|key| !matches!(key.as_str(), "x" | "y" | "width" | "height"))
    {
        return Err(invalid());
    }
    let values = ["x", "y", "width", "height"].map(|key| {
        frame
            .get(key)
            .and_then(Value::as_i64)
            .and_then(|value| i32::try_from(value).ok())
    });
    let [Some(x), Some(y), Some(width), Some(height)] = values else {
        return Err(invalid());
    };
    if width <= 0
        || height <= 0
        || x.checked_add(width).is_none()
        || y.checked_add(height).is_none()
    {
        return Err(invalid());
    }
    Ok(())
}

fn validate_native_lifecycle_methods(methods: &[String]) -> Result<(), String> {
    if methods
        .iter()
        .any(|method| method.starts_with("capture_preparation_"))
        && ![
            "get_window_state",
            "capture_preparation_begin",
            "capture_preparation_state",
            "capture_preparation_stop",
        ]
        .iter()
        .all(|required| methods.iter().any(|method| method == required))
    {
        return Err(
            "capture preparation requires get_window_state and complete begin/state/stop methods"
                .into(),
        );
    }
    for group in [
        ["recording_start", "recording_state", "recording_stop"],
        [
            "live_observation_start",
            "live_observation_state",
            "live_observation_stop",
        ],
    ] {
        if methods.iter().any(|method| method == group[0])
            && !group
                .iter()
                .all(|required| methods.iter().any(|method| method == required))
        {
            return Err("recording/live start requires its state and stop methods in the same immutable task scope".into());
        }
    }
    Ok(())
}

fn validate_allowed_methods(surface: TaskSurface, methods: &[String]) -> Result<(), String> {
    if methods.is_empty() || methods.len() > MAX_ALLOWED_METHODS {
        return Err(format!(
            "allowed_methods must contain 1..={MAX_ALLOWED_METHODS} Host methods"
        ));
    }
    let unique = methods.iter().collect::<std::collections::BTreeSet<_>>();
    if unique.len() != methods.len() {
        return Err("allowed_methods must not contain duplicates".into());
    }
    if let Some(method) = methods
        .iter()
        .find(|method| !method_allowed(surface, method))
    {
        return Err(format!(
            "Host method {method:?} is outside the closed {} task bridge",
            surface.as_str()
        ));
    }
    Ok(())
}

fn required_string<'a>(value: &'a Value, field: &str) -> Result<&'a str, String> {
    value
        .get(field)
        .and_then(Value::as_str)
        .filter(|value| !value.trim().is_empty())
        .ok_or_else(|| format!("{field} must be a non-empty string"))
}

fn default_ttl_minutes() -> u64 {
    DEFAULT_TTL_MINUTES
}

fn unix_time_millis() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
        .try_into()
        .unwrap_or(u64::MAX)
}

fn tool_result(payload: Value) -> Value {
    let is_error = payload.get("ok").and_then(Value::as_bool) == Some(false);
    json!({
        "content": [{"type": "text", "text": payload.to_string()}],
        "structuredContent": payload,
        "isError": is_error,
    })
}

fn tool_error(message: String) -> Value {
    let payload = crate::lifetime_diagnostics::task_failure(&message)
        .unwrap_or_else(|| json!({"ok": false, "error": message}));
    json!({
        "content": [{"type": "text", "text": payload.to_string()}],
        "structuredContent": payload,
        "isError": true,
    })
}

#[derive(Debug, Clone, serde::Serialize, Deserialize)]
struct TaskRemoteErrorProjection {
    ok: bool,
    error: String,
    code: String,
    error_code: String,
    message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    reason: Option<TaskRemoteErrorReason>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    details: Option<TaskRemoteErrorDetails>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    diagnostic: Option<TaskRemoteErrorDiagnostics>,
}

#[derive(Debug, Clone, serde::Serialize, Deserialize)]
#[serde(untagged)]
enum TaskRemoteErrorReason {
    Capture(dcc_cua_core::ComputerUseCaptureReason),
    CapturePreparation(dcc_cua_protocol::capture_preparation::PreparationFailure),
}

#[derive(Debug, Clone, Default, serde::Serialize, Deserialize)]
struct TaskRemoteErrorDiagnostics {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    capture: Option<dcc_cua_core::ComputerUseCaptureDiagnostic>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    foreground_activation: Option<dcc_cua_core::ComputerUseForegroundActivationDiagnostic>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    activation_probe: Option<dcc_cua_protocol::activation_probe::ActivationProbeDiagnostic>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    capture_preparation: Option<dcc_cua_protocol::capture_preparation::PreparationError>,
}

#[derive(Debug, Clone, serde::Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum TaskRemoteSuggestedDeliveryMode {
    Foreground,
    Background,
}

#[derive(Debug, Clone, Default, serde::Serialize, Deserialize)]
struct TaskRemoteErrorDetails {
    #[serde(flatten)]
    diagnostic: TaskRemoteErrorDiagnostics,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    native_input_fence:
        Option<dcc_cua_protocol::native_input_diagnostic::NativeInputFenceDiagnostic>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    timed_out: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    phase: Option<dcc_cua_core::ComputerUseErrorPhase>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    action_attempted: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    focus_mutation_attempted: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    input_sent: Option<dcc_cua_core::ComputerUseInputState>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    completion: Option<dcc_cua_core::ComputerUseCompletionState>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    effect_unknown: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    local_session_invalidated: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    session_remains_active: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    automatic_input: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    blind_retry: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    fresh_observation_required: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    exact_target_revalidation_required: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    automatic_rebind: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    explicit_rebind_required: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    background_delivery_viable: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    suggested_delivery_mode: Option<TaskRemoteSuggestedDeliveryMode>,
}

fn remote_error_field<T: serde::de::DeserializeOwned>(details: &Value, name: &str) -> Option<T> {
    serde_json::from_value(details.get(name)?.clone()).ok()
}

fn project_task_remote_error(
    error: &HostClientError,
    method: &str,
) -> Option<TaskRemoteErrorProjection> {
    let HostClientError::Remote {
        code,
        message,
        response,
    } = error
    else {
        return None;
    };
    // Use the client's code/message fields; never parse the compatibility Display string.
    let remote_details = response.get("details").unwrap_or(&Value::Null);
    let diagnostic = TaskRemoteErrorDiagnostics {
        capture: remote_error_field(remote_details, "capture"),
        foreground_activation: remote_error_field(remote_details, "foreground_activation"),
        activation_probe: remote_error_field(remote_details, "activation_probe"),
        capture_preparation: remote_error_field(remote_details, "capture_preparation"),
    };
    let mut details = TaskRemoteErrorDetails {
        diagnostic: diagnostic.clone(),
        native_input_fence: remote_error_field(remote_details, "native_input_fence")
            .filter(|fence: &dcc_cua_protocol::native_input_diagnostic::NativeInputFenceDiagnostic| {
                fence.schema_version == 1 && fence.redacted_rectangles.len()
                    <= dcc_cua_protocol::native_input_diagnostic::MAX_NATIVE_INPUT_DIAGNOSTIC_REGIONS
            }),
        timed_out: remote_error_field(remote_details, "timed_out"),
        phase: remote_error_field(remote_details, "phase"),
        action_attempted: remote_error_field(remote_details, "action_attempted"),
        focus_mutation_attempted: remote_error_field(remote_details, "focus_mutation_attempted"),
        input_sent: remote_error_field(remote_details, "input_sent"),
        completion: remote_error_field(remote_details, "completion"),
        effect_unknown: remote_error_field(remote_details, "effect_unknown"),
        local_session_invalidated: remote_error_field(remote_details, "local_session_invalidated"),
        session_remains_active: remote_error_field(remote_details, "session_remains_active"),
        automatic_input: remote_error_field(remote_details, "automatic_input"),
        blind_retry: remote_error_field(remote_details, "blind_retry"),
        fresh_observation_required: remote_error_field(
            remote_details,
            "fresh_observation_required",
        ),
        exact_target_revalidation_required: remote_error_field(
            remote_details,
            "exact_target_revalidation_required",
        ),
        automatic_rebind: remote_error_field(remote_details, "automatic_rebind"),
        explicit_rebind_required: remote_error_field(remote_details, "explicit_rebind_required"),
        background_delivery_viable: remote_error_field(
            remote_details,
            "background_delivery_viable",
        ),
        suggested_delivery_mode: remote_error_field(remote_details, "suggested_delivery_mode"),
    };
    if method == "set_window_frame" {
        // Preserve the original method-specific coherence fence; independent
        // typed diagnostics survive even when its mutation flags are invalid.
        details = native_frame_failure_projection(remote_details)
            .and_then(|value| serde_json::from_value(value).ok())
            .unwrap_or_default();
        details.diagnostic = diagnostic.clone();
    }
    let reason = diagnostic
        .capture
        .as_ref()
        .map(|capture| TaskRemoteErrorReason::Capture(capture.reason))
        .or_else(|| {
            diagnostic
                .capture_preparation
                .as_ref()
                .map(|preparation| TaskRemoteErrorReason::CapturePreparation(preparation.reason))
        });
    let has_diagnostic = diagnostic.capture.is_some()
        || diagnostic.activation_probe.is_some()
        || diagnostic.foreground_activation.is_some()
        || diagnostic.capture_preparation.is_some();
    let has_details = !serde_json::to_value(&details).ok()?.as_object()?.is_empty();
    Some(TaskRemoteErrorProjection {
        ok: false,
        error: error.to_string(),
        code: code.clone(),
        error_code: code.clone(),
        message: message.clone(),
        reason,
        details: has_details.then_some(details),
        diagnostic: has_diagnostic.then_some(diagnostic),
    })
}

#[derive(serde::Serialize, Deserialize)]
struct NativeFrameFailureProjection {
    phase: dcc_cua_core::ComputerUseErrorPhase,
    action_attempted: bool,
    input_sent: dcc_cua_core::ComputerUseInputState,
    completion: dcc_cua_core::ComputerUseCompletionState,
    effect_unknown: bool,
    automatic_input: bool,
    blind_retry: bool,
    fresh_observation_required: bool,
}

fn native_frame_failure_projection(value: &Value) -> Option<Value> {
    use dcc_cua_core::{ComputerUseCompletionState, ComputerUseErrorPhase, ComputerUseInputState};
    let projection: NativeFrameFailureProjection = serde_json::from_value(value.clone()).ok()?;
    let expected_phase = if projection.action_attempted {
        ComputerUseErrorPhase::LocalMutationDispatch
    } else {
        ComputerUseErrorPhase::PreDispatch
    };
    let expected_completion = if projection.action_attempted {
        ComputerUseCompletionState::Unknown
    } else {
        ComputerUseCompletionState::Known
    };
    if projection.phase != expected_phase
        || projection.completion != expected_completion
        || projection.input_sent != ComputerUseInputState::NotSent
        || projection.effect_unknown != projection.action_attempted
        || projection.automatic_input
        || projection.blind_retry
        || !projection.fresh_observation_required
    {
        return None;
    }
    serde_json::to_value(projection).ok()
}

fn rpc_result(id: Value, result: Value) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "result": result})
}

fn rpc_error(id: Value, code: i64, message: &str) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": message}})
}

fn runtime_build() -> RuntimeBuildIdentity {
    RuntimeBuildIdentity {
        runtime_version: env!("CARGO_PKG_VERSION").to_owned(),
        source_revision: option_env!("CUA_BUILD_SOURCE_REVISION").map(str::to_owned),
        source_dirty: option_env!("CUA_BUILD_SOURCE_DIRTY").and_then(|value| value.parse().ok()),
        build_profile: option_env!("CUA_BUILD_PROFILE").map(str::to_owned),
        target: option_env!("CUA_BUILD_TARGET").map(str::to_owned),
    }
}

pub(crate) async fn run(
    diagnostics_dir: Option<std::path::PathBuf>,
    framing: Framing,
    host_route: crate::cli_args::HostRouteConfig,
) -> Result<(), Box<dyn Error>> {
    let mut server = TaskAuthorizationServer::automatic();
    server.host_route = host_route;
    server.workflows = workflows::startup_policy()?;
    server.diagnostics = Some(ConnectionDiagnostics::new(runtime_build(), diagnostics_dir));
    let mut input = BufReader::new(tokio::io::stdin());
    let mut output = BufWriter::new(tokio::io::stdout());
    run_connection(server, &mut input, &mut output, framing).await
}

async fn run_connection<R: AsyncBufRead + Unpin, W: AsyncWrite + Unpin>(
    mut server: TaskAuthorizationServer,
    input: &mut R,
    output: &mut W,
    framing: Framing,
) -> Result<(), Box<dyn Error>> {
    let mut reason = CloseReason::InputError;
    if framing == Framing::Terminal {
        server.initialize_client(&json!({"clientInfo": {
            "name": "dcc-cua-task-jsonl", "title": "DCC-CUA CLI", "version": env!("CARGO_PKG_VERSION")
        }}));
    }
    let result = run_transport(&mut server, input, output, &mut reason, framing).await;
    // Preserve the last observed task/Host associations at disconnect. Dropping
    // transports below does not attest that Host cleanup has finished.
    server.update_diagnostics();
    if let Some(diagnostics) = server.diagnostics.as_mut() {
        diagnostics.close(reason);
    }
    // Finalize only this connection's owned task sessions before dropping their
    // transports. Read-only diagnostics retain the last observed associations.
    let cleanup_failures = server.shutdown_tasks().await;
    let workflow_cleanup = server.workflows.stop_all();
    if let Some(diagnostics) = server.diagnostics.as_mut() {
        diagnostics.cleanup_finished(cleanup_failures.len());
    }
    server.proposals.clear();
    if cleanup_failures.is_empty() && workflow_cleanup["success"] != false {
        result
    } else {
        Err(std::io::Error::other(format!(
            "MCP shutdown cleanup failed: {}; transport: {}",
            Value::Array(cleanup_failures),
            result
                .err()
                .map(|error| error.to_string())
                .unwrap_or_else(|| "closed".into())
        ))
        .into())
    }
}

pub(crate) struct ScriptServerSession {
    server: TaskAuthorizationServer,
}

impl ScriptServerSession {
    pub(crate) fn new(
        diagnostics_dir: Option<std::path::PathBuf>,
        host_route: crate::cli_args::HostRouteConfig,
    ) -> Result<Self, Box<dyn Error>> {
        let mut server = TaskAuthorizationServer::automatic();
        server.host_route = host_route;
        server.workflows = workflows::startup_policy()?;
        server.diagnostics = Some(ConnectionDiagnostics::new(runtime_build(), diagnostics_dir));
        server.initialize_client(&json!({"clientInfo": {
            "name": "dcc-cua-task-script",
            "title": "DCC-CUA Task Script",
            "version": env!("CARGO_PKG_VERSION")
        }}));
        Ok(Self { server })
    }

    pub(crate) async fn call_tool(
        &mut self,
        name: &str,
        arguments: Value,
    ) -> Result<Value, String> {
        self.server
            .call_tool(json!({"name": name, "arguments": arguments}))
            .await
    }

    pub(crate) async fn shutdown(mut self) -> Vec<Value> {
        let cleanup_failures = self.server.shutdown_tasks().await;
        let _ = self.server.workflows.stop_all();
        self.server.proposals.clear();
        cleanup_failures
    }
}

#[cfg(test)]
mod tests;
