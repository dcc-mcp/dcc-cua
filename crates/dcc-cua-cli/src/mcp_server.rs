mod action_profile;
mod action_validation;
mod schema;
use schema::tool_definitions;
mod recording_audio;
use recording_audio::bind_recording_request;
mod task_payload;
use task_payload::proposal_payload;
mod browser_extension_bridge;
mod capture_popup;
mod connection_runner;
mod control_names;
mod coordination;
mod error_projection;
mod form_edit;
mod frame_recovery;
mod framing;
pub(crate) mod http_server;
mod interaction_recovery;
mod journal;
mod owned_host;
mod performance;
mod start_contract;
mod stdin_reader;
mod stdout_writer;
mod transport;
mod validation_hints;
pub(crate) use connection_runner::{ScriptServerSession, run};
#[allow(unused_imports)]
use connection_runner::{run_connection, runtime_build};
#[allow(unused_imports)]
use error_projection::{
    TaskRemoteErrorProjection, native_frame_failure_projection, project_task_remote_error,
    remote_error_field,
};
pub(crate) use framing::Framing;
mod welcome;
mod workflows;

use std::collections::BTreeMap;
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
use uuid::Uuid;

use owned_host::{
    OwnedHostTask, finish_owned_host_task, stop_owned_task_session, stopped_task_status,
    task_cleanup_payload,
};

use super::connection_diagnostics::{
    AssociatedHost, CloseReason, ConnectionDiagnostics, RESOURCE_URI as CONNECTION_RESOURCE,
    TaskCounts,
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
    #[serde(default)]
    guide_targets: Option<Vec<dcc_cua_protocol::guide::GuideTarget>>,
    #[serde(default)]
    navigation_profile: Option<dcc_cua_protocol::guide::NavigationProfile>,
    #[serde(default)]
    decision_mode: Option<journal::Hint>,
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
    navigation_profile: Option<dcc_cua_protocol::guide::NavigationProfile>,
    admission: coordination::Admission,
    trace: journal::Trace,
    runtime_lease: Option<std::fs::File>,
    #[cfg(windows)]
    welcome_pending: Option<welcome::Screen>,
    agent_context: Option<dcc_cua_host::AgentContext>,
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
    source: coordination::Source,
    #[cfg(windows)]
    owner_exit: Option<sidecarkit::ShutdownSignal>,
    journal: journal::Book,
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
    action_profile: Option<std::sync::Arc<action_profile::ActionProfile>>,
}

impl TaskAuthorizationServer {
    fn automatic() -> Self {
        let (issuer, authorization_host) = dcc_cua_host::trusted_task_authorization_broker();
        Self {
            source: Default::default(),
            #[cfg(windows)]
            owner_exit: None,
            journal: Default::default(),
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
            action_profile: (std::env::var("DCC_CUA_ACTION_PROFILE").as_deref() == Ok("1"))
                .then(std::sync::Arc::default),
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
                "instructions": mcp_instructions()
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
        let task_method = (name == "dcc_cua_task_call").then(|| {
            let method = arguments
                .get("method")
                .and_then(Value::as_str)
                .unwrap_or("");
            if method_allowed(TaskSurface::Browser, method)
                || method_allowed(TaskSurface::Window, method)
            {
                if method == "browser_snapshot"
                    && arguments
                        .pointer("/params/request")
                        .is_some_and(Value::is_object)
                    && arguments
                        .pointer("/params/request/target_id")
                        .is_none_or(Value::is_null)
                {
                    "browser_bind".to_owned()
                } else {
                    method.to_owned()
                }
            } else {
                "other".to_owned()
            }
        });
        // A standalone instance has no persistent in-process executor, so it
        // cannot host stateful skills. Return a typed, machine-readable
        // degradation instead of an unknown-tool error that downstream
        // classifiers may mislabel as an idempotent "already loaded" outcome.
        let skill_degradation =
            crate::skill_capability::degraded_payload_for_tool(name, &arguments);
        let audit_observation = journal::browser_observation(&arguments);
        let audit_target = arguments
            .get("task_id")
            .and_then(Value::as_str)
            .map(str::to_owned);
        let mut result = if let Some(degradation) = skill_degradation {
            metric_name = "skill_capability_degraded";
            tool_result(degradation)
        } else if name == "dcc_cua_task_call" {
            match self.task_call(arguments.clone()).await {
                Ok(result) => result,
                Err(message) => tool_error_with_hint(name, &arguments, message),
            }
        } else {
            let call_arguments = arguments.clone();
            let result = match name {
                "start_task" => {
                    let context =
                        dcc_cua_host::AgentContext::resolve(params.pointer("/_meta/agent_context"));
                    match context {
                        Ok(context) => self
                            .start_automatic_task(arguments, context)
                            .await
                            .map(tool_result),
                        Err(error) => Err(error),
                    }
                }
                "prepare_workspace" => Box::pin(self.prepare_workspace(arguments))
                    .await
                    .map(tool_result),
                "dismiss_welcome" => Box::pin(self.dismiss_welcome(arguments))
                    .await
                    .map(tool_result),
                "stop_task" => self.revoke_task(arguments).await.map(tool_result),
                "task_status" => self.task_status(arguments).map(tool_result),
                "dcc_cua_metrics" => {
                    let mut report = self.performance.report();
                    if let Some(profile) = &self.action_profile {
                        report["action_profile"] = profile.report();
                    }
                    Ok(tool_result(report))
                }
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
                Err(message) => tool_error_with_hint(name, &call_arguments, message),
            }
        };
        let elapsed = started.elapsed();
        self.performance.record_tool_call(metric_name, elapsed);
        if let Some(method) = task_method {
            self.performance.record_task_method(&method, elapsed);
            if let Some(id) = audit_target {
                self.mark_outcome(
                    &id,
                    if audit_observation {
                        "browser_snapshot"
                    } else {
                        &method
                    },
                    &result,
                );
            }
        }
        if matches!(
            name,
            "stop_task" | "dcc_cua_record_task_outcome" | "dcc_cua_record_model_usage"
        ) {
            self.flush_history();
        }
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

    fn register_scoped_task(
        &mut self,
        input: PrepareTaskInput,
        owned_workflow: Option<&str>,
        agent_context: Option<dcc_cua_host::AgentContext>,
        admission: coordination::Admission,
    ) -> Result<Value, String> {
        let trace = journal::Trace::new(self.source, &input, agent_context.as_ref(), &admission);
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
        if input
            .navigation_profile
            .is_some_and(|profile| profile.is_region() || profile.is_auto())
            && !matches!(self.source, coordination::Source::Jsonl)
        {
            return Err("workbench region requires interactive task-jsonl".into());
        }
        if (input.guide_targets.is_some() || input.navigation_profile.is_some())
            && (self.host_route.via != crate::cli_args::HostRouteMode::Local
                || owned_workflow.is_some())
        {
            return Err(
                "guide_target requires explicit --via local and a directly bound task".into(),
            );
        }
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
        let runtime_lease = crate::update::automatic::activity()?;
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
                if let Some(profile) = input.navigation_profile {
                    let presenter = if profile.is_auto() && !registration.allowed_actions.is_empty()
                    {
                        crate::connection_diagnostics::live_presenter()
                    } else {
                        None
                    };
                    return self
                        .authority
                        .issuer
                        .register_navigation_with_presenter(
                            registration.clone(),
                            profile,
                            presenter,
                        )
                        .map_err(|error| error.to_string());
                }
                if let Some(targets) = input.guide_targets {
                    return self
                        .authority
                        .issuer
                        .register_guide(registration.clone(), targets)
                        .map_err(|error| error.to_string());
                }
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
            navigation_profile: input.navigation_profile,
            admission,
            trace,
            runtime_lease,
            #[cfg(windows)]
            welcome_pending: None,
            agent_context,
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

    async fn start_automatic_task(
        &mut self,
        arguments: Value,
        context: Option<dcc_cua_host::AgentContext>,
    ) -> Result<Value, String> {
        if arguments.get("workflow_recipe_id").is_some() {
            return self.start_workflow_task(arguments, context).await;
        }
        let prepared = self.prepare_queued_task(arguments, None, context).await?;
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
        let clean = stopped_task_status(proposal.cleanup.as_ref()) == "stopped";
        let allow_next =
            clean && proposal.user_action_required.is_none() && proposal.trace.can_handoff();
        proposal.admission.release(allow_next).await;
        self.journal.finish(&proposal.trace, clean);
        if clean {
            drop(proposal.runtime_lease.take());
            crate::update_notice::after_task();
        }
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
            if let Some(proposal) = self.proposals.get_mut(&id).filter(|p| !p.revoked)
                && matches!(
                    self.source,
                    coordination::Source::Mcp | coordination::Source::Jsonl
                )
            {
                proposal.trace.disconnected();
            }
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
        self.flush_history();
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
                    SessionServices {
                        authorization_host: authority.authorization_host.clone(),
                        action_profile: self.action_profile.clone(),
                    },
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
        proposal.trace.started();
        Ok(json!({
            "ok": true,
            "provider": "dcc-cua",
            "runtime_version": env!("CARGO_PKG_VERSION"),
            "task_id": proposal_id,
            "status": "started",
            "window_queue":proposal.admission.report(),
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
        let controls = control_names::ControlNames::parse(&arguments)?;
        let probes = crate::mcp_output::pixel_probes::PixelProbes::parse(&arguments)?;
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
        if let Some(profile) = proposal.navigation_profile
            && matches!(method.as_str(), "navigation_observe" | "navigation_click")
            && (!params["index"]
                .as_u64()
                .and_then(|i| u8::try_from(i).ok())
                .is_some_and(|i| profile.permits_index(i))
                || (params["host_diagnostics"] == true
                    && !proposal.registration.allowed_actions.is_empty()))
        {
            return Ok(tool_result(
                json!({"ok":false,"status":"authorization_denied","automatic_retry":false}),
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
            let mut host = browser_extension_bridge::dispatch_resident_extension_method(
                proposal
                    .session
                    .as_mut()
                    .expect("task session was initialized"),
                proposal.resident_supports_extension_relay,
                &mut proposal.resident_extension,
                self.authority.authorization_host.as_ref(),
                &method,
                params,
            )
            .await?;
            form_edit::annotate(&mut host, &method, &performance_params);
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
            Err(HostClientError::Remote { code, .. })
                if method.starts_with("navigation_")
                    || method.starts_with("workbench_region_")
                    || method.starts_with("workbench_auto_") =>
            {
                let status = match code.as_str() {
                    "user_interrupted" => "user_interrupted",
                    "task_authorization_denied"
                    | "task_authorization_revoked"
                    | "task_authorization_required"
                    | "task_authorization_expired" => "authorization_denied",
                    "completion_unknown" => "completion_unknown",
                    _ => "unavailable",
                };
                let mut result = json!({"ok":false,"status":status,"automatic_retry":false});
                if method.starts_with("workbench_auto_") {
                    result["reason"] = json!(start_contract::automatic_failure_reason(&code));
                    result["click_allowed"] = json!(false);
                }
                return Ok(tool_result(result));
            }
            Err(HostClientError::Remote { code, .. }) if method == "guide_target" => {
                let status = match code.as_str() {
                    "user_interrupted" => "user_interrupted",
                    _ => "unavailable",
                };
                return Ok(tool_result(json!({"ok":false,"status":status})));
            }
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
        if method == "guide_target"
            || method.starts_with("navigation_")
            || method.starts_with("workbench_region_")
            || method.starts_with("workbench_auto_")
        {
            host.as_object_mut()
                .ok_or("invalid guide result")?
                .remove("request_id");
            return Ok(tool_result(host));
        }
        form_edit::annotate(&mut host, &method, &performance_params);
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
        if let Some(controls) = controls {
            controls.project(&mut host)?;
        }
        if let Some(probes) = probes {
            let start = self
                .action_profile
                .as_ref()
                .map(|_| std::time::Instant::now());
            probes.project(&mut host, response.binary_attachment.as_deref())?;
            if let (Some(profile), Some(start)) = (&self.action_profile, start) {
                profile.record_projection(start.elapsed());
            }
        }
        super::mcp_output::project_tool_result(
            host,
            response.binary_attachment.as_deref(),
            summary,
            projection,
        )
    }
}

struct SessionServices {
    authorization_host: std::sync::Arc<dyn TrustedTaskAuthorizationHost>,
    action_profile: Option<std::sync::Arc<action_profile::ActionProfile>>,
}

async fn open_task_session(
    proposal_id: &str,
    proposal: &mut TaskProposal,
    host_route: &crate::cli_args::HostRouteConfig,
    services: SessionServices,
    connection_id: Option<&str>,
    extension_transport: &mut Option<crate::extension_transport::ProviderListener>,
    agent_name: &str,
) -> Result<LogicalTaskSession, String> {
    let SessionServices {
        authorization_host,
        action_profile,
    } = services;
    let receipt = proposal
        .receipt
        .as_ref()
        .ok_or_else(|| "task runtime lease was not issued".to_owned())?;
    let remote_endpoint = crate::resolve_host_endpoint(host_route).await;
    if let Some(endpoint) = remote_endpoint {
        if proposal.allowed_methods.iter().any(|m| {
            m == "guide_target"
                || m.starts_with("navigation_")
                || m.starts_with("workbench_region_")
                || m.starts_with("workbench_auto_")
        }) {
            return Err("guide_target requires the local task Host".into());
        }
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
        .with_secret_vault(super::secret_vault::native_secret_vault())
        .with_confirmation_host(std::sync::Arc::new(
            dcc_cua_host::PolicyBackedConfirmationHost::from_default_location(None),
        ));
    let security_services = if let Some(observer) = action_profile {
        security_services.with_timing_observer(observer)
    } else {
        security_services
    };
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
    if proposal
        .navigation_profile
        .is_some_and(|profile| profile.is_region())
        && !client
            .capabilities()
            .iter()
            .any(|cap| cap == "workbench_region_v1")
    {
        return Err("local Host lacks workbench_region_v1".into());
    }
    if proposal.navigation_profile.is_some_and(|p| p.is_panel())
        && !client
            .capabilities()
            .iter()
            .any(|cap| cap == "workbench_panel_v1")
    {
        return Err("local Host lacks workbench_panel_v1".into());
    }
    if proposal.navigation_profile.is_some_and(|p| p.is_rail())
        && !client
            .capabilities()
            .iter()
            .any(|cap| cap == "workbench_rail_v1")
    {
        return Err("local Host lacks workbench_rail_v1".into());
    }
    if proposal.navigation_profile.is_some_and(|p| p.is_auto())
        && !client
            .capabilities()
            .iter()
            .any(|cap| cap == "workbench_auto_v1")
    {
        return Err("local Host lacks workbench_auto_v1".into());
    }
    for (method, capability) in [
        ("workbench_auto_confirm", "workbench_auto_consent_v1"),
        ("workbench_auto_probe", "workbench_auto_probe_v1"),
    ] {
        if proposal.allowed_methods.iter().any(|m| m == method)
            && !client.capabilities().iter().any(|cap| cap == capability)
        {
            return Err("local Host lacks workbench_auto_v1".into());
        }
    }
    if proposal.navigation_profile
        == Some(dcc_cua_protocol::guide::NavigationProfile::WecomWorkbenchRobotOnly)
        && !client
            .capabilities()
            .iter()
            .any(|cap| cap == "scoped_navigation_bot_v1")
    {
        return Err("local Host lacks scoped_navigation_bot_v1".into());
    }
    if proposal.allowed_methods == ["navigation_observe"]
        && !client
            .capabilities()
            .iter()
            .any(|cap| cap == "scoped_navigation_hints_v1")
    {
        return Err("local Host lacks scoped_navigation_hints_v1".into());
    }
    if dcc_cua_protocol::guide::navigation_methods(&proposal.allowed_methods)
        && !client
            .capabilities()
            .iter()
            .any(|cap| cap == "scoped_navigation_v1")
    {
        return Err("local Host lacks scoped_navigation_v1".into());
    }
    if proposal.allowed_methods.iter().any(|m| m == "guide_target")
        && !client
            .capabilities()
            .iter()
            .any(|cap| cap == "guide_target_v1")
    {
        return Err("local Host lacks guide_target_v1".into());
    }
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
        if proposal.allowed_methods.iter().any(|m| {
            m == "navigation_observe"
                || m == "workbench_region_prepare"
                || m.starts_with("workbench_auto_")
        }) {
            return start_contract::navigation_open_failure(&error).into();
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

#[cfg_attr(not(test), allow(dead_code))]
fn task_session_grant(proposal: &TaskProposal, receipt: &TrustedTaskAuthorizationReceipt) -> Value {
    task_session_grant_with_receipt(proposal, Some(receipt))
}

fn task_session_grant_with_receipt(
    proposal: &TaskProposal,
    receipt: Option<&TrustedTaskAuthorizationReceipt>,
) -> Value {
    let browser = matches!(proposal.surface, TaskSurface::Browser);
    let guide = proposal.allowed_methods == ["guide_target"]
        || proposal.navigation_profile.is_some_and(|p| p.is_auto())
        || dcc_cua_protocol::guide::region_methods(&proposal.allowed_methods)
        || proposal.allowed_methods == ["navigation_observe"]
        || dcc_cua_protocol::guide::navigation_methods(&proposal.allowed_methods);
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
        "allow_live_observation": !guide,
        "allow_recording": proposal.registration.recording_output_dir.is_some(),
        "allow_capture_preparation": proposal.registration.capture_preparation.is_some(),
        "recording_output_dir": proposal.registration.recording_output_dir,
        "recording_audio_grant": proposal.registration.recording_audio_grant,
        "allow_browser_input": browser,
        "allow_browser_prepare": proposal.authorizes_existing_profile_prepare(),
        "allow_browser_download": allow_browser_download,
        "allow_trusted_confirmation": !guide,
    });
    if let Some(context) = &proposal.agent_context {
        grant["agent_context"] = json!(context);
    }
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
            | "execute_batch"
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
        || (cfg!(windows)
            && surface == TaskSurface::Window
            && matches!(
                method,
                "guide_target"
                    | "navigation_observe"
                    | "navigation_click"
                    | "workbench_region_prepare"
                    | "workbench_region_locate"
                    | "workbench_auto_probe"
                    | "workbench_auto_observe"
                    | "workbench_auto_presented"
                    | "workbench_auto_open"
                    | "workbench_auto_confirm"
            ))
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
                    | "browser_activate_tab"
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
    if matches!(method, "workbench_auto_probe" | "workbench_auto_observe") {
        return (params == &json!({}))
            .then_some(())
            .ok_or_else(|| "automatic observation requires empty params".into());
    }
    if method == "workbench_auto_confirm" {
        let p: dcc_cua_protocol::guide::Confirm = serde_json::from_value(params.clone())
            .map_err(|_| "expected a live proposal binding")?;
        if p.cue_hwnd == 0 || uuid::Uuid::parse_str(&p.proposal_ref).is_err() {
            return Err("invalid proposal binding".into());
        }
        return Ok(());
    }
    if method == "workbench_auto_presented" {
        let p: dcc_cua_protocol::guide::Presented = serde_json::from_value(params.clone())
            .map_err(|_| "expected a presentation receipt")?;
        if p.cue_hwnd == 0 || uuid::Uuid::parse_str(&p.target_ref).is_err() {
            return Err("invalid presentation binding".into());
        }
        return Ok(());
    }
    if method == "workbench_auto_open" {
        let p: dcc_cua_protocol::guide::Open = serde_json::from_value(params.clone())
            .map_err(|_| "expected both workbench references")?;
        if [&p.target_ref, &p.presentation_ref]
            .into_iter()
            .any(|id| uuid::Uuid::parse_str(id).is_err())
        {
            return Err("invalid workbench references".into());
        }
        return Ok(());
    }
    if method == "workbench_region_prepare" {
        return (params == &json!({}))
            .then_some(())
            .ok_or_else(|| "workbench_region_prepare requires empty params".into());
    }
    if method == "workbench_region_locate" {
        let _: dcc_cua_protocol::guide::RegionSelection = serde_json::from_value(params.clone())
            .map_err(|_| "expected a bound workbench region selection")?;
        return Ok(());
    }
    if method == "navigation_observe" {
        let q: dcc_cua_protocol::guide::NavigationObserve = serde_json::from_value(params.clone())
            .map_err(|_| "navigation accepts an index and optional read-only host_diagnostics")?;
        if q.index > 1 {
            return Err("invalid navigation step".into());
        }
        return Ok(());
    }
    if method == "navigation_click" {
        let q: dcc_cua_protocol::guide::NavigationClick = serde_json::from_value(params.clone())
            .map_err(|_| "navigation requires index and target_ref")?;
        if q.index > 1 || Uuid::parse_str(&q.target_ref).is_err() {
            return Err("invalid navigation step or reference".into());
        }
        return Ok(());
    }
    if method == "guide_target" {
        let query: dcc_cua_protocol::guide::GuideQuery = serde_json::from_value(params.clone())
            .map_err(|_| "guide_target accepts only an integer index")?;
        if query.index >= 4 {
            return Err("guide_target index outside the bounded selector list".into());
        }
        return Ok(());
    }
    capture_popup::validate_params(method, params)?;
    if method == "accessibility_snapshot" {
        let object = params
            .as_object()
            .ok_or_else(|| "accessibility_snapshot params must be an object".to_owned())?;
        let allowed = ["max_nodes", "max_depth", "scope", "diff", "disable_diff"];
        if !object.keys().all(|key| allowed.contains(&key.as_str())) {
            return Err("accessibility_snapshot contains unsupported fields".into());
        }
        if let Some(scope) = object.get("scope")
            && !scope
                .as_str()
                .is_some_and(|value| matches!(value, "all" | "document" | "chrome"))
        {
            return Err("accessibility_snapshot scope must be all, document, or chrome".into());
        }
        for key in ["diff", "disable_diff"] {
            if object.get(key).is_some_and(|value| !value.is_boolean()) {
                return Err(format!("accessibility_snapshot {key} must be boolean"));
            }
        }
    }
    if method == "find" {
        validate_find_params(params)?;
    }
    if method == "execute_action" {
        action_validation::validate_execute_action_params(params)?;
    }
    if method == "execute_batch" {
        action_validation::validate_execute_batch_params(params)?;
    }
    if method == "browser_extension_call"
        && let Some(lookup) = params["method"]
            .as_str()
            .filter(|method| dcc_cua_host::is_browser_task_group_lookup(method))
    {
        return dcc_cua_host::validate_browser_task_group_lookup(
            lookup,
            &params.get("params").cloned().unwrap_or_else(|| json!({})),
        )
        .map_err(|error| error.to_string());
    }
    if method == "browser_extension_call"
        && let Some(open_tab_method) = params["method"]
            .as_str()
            .filter(|method| dcc_cua_host::is_browser_open_tab_command(method))
    {
        return dcc_cua_host::validate_browser_open_tab_command(
            open_tab_method,
            &params.get("params").cloned().unwrap_or_else(|| json!({})),
        )
        .map_err(|error| error.to_string());
    }
    if method == "browser_extension_call"
        && !matches!(
            params.get("method").and_then(Value::as_str),
            Some(
                "snapshot" | "click" | "type" | "navigate" | "set_input_files" | "reload_extension"
            )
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
                && object
                    .get("files")
                    .and_then(Value::as_array)
                    .is_some_and(|files| {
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
            "expected_tab_id",
            "extension_name",
            "activate_if_needed",
            "timeout_ms",
        ];
        if !object
            .keys()
            .all(|key| allowed_keys.contains(&key.as_str()))
        {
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
        let timeout_ok = object.get("timeout_ms").is_none_or(|value| {
            value
                .as_u64()
                .is_some_and(|ms| (1_000..=30_000).contains(&ms))
        });
        if let Some(tab_id) = object.get("expected_tab_id")
            && !tab_id
                .as_u64()
                .is_some_and(dcc_cua_host::valid_extension_tab_id)
        {
            return Err("expected_tab_id must be a positive safe browser tab ID".into());
        }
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
    if method == "live_observation_state" {
        let object = params
            .as_object()
            .ok_or("live_observation_state requires an object")?;
        if !object.is_empty() {
            if object.len() != 1 || !object.contains_key("wait_for_change") {
                return Err("live_observation_state accepts only wait_for_change".into());
            }
            let wait: dcc_cua_core::LiveChangeWait = serde_json::from_value(
                params["wait_for_change"].clone(),
            )
            .map_err(|_| "wait_for_change requires stream_id, after_sequence and timeout_ms")?;
            wait.validate().map_err(|e| e.message)?;
        }
    }
    if matches!(
        method,
        "recording_state" | "recording_stop" | "live_observation_stop"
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
    if method == "snapshot"
        && let Some(capture_mode) = params.get("capture_mode")
        && !capture_mode
            .as_str()
            .is_some_and(|mode| matches!(mode, "default" | "pixels_only" | "in_process_qt"))
    {
        return Err("snapshot capture_mode must be default, pixels_only, or in_process_qt".into());
    }
    if (params.get("widget").is_some() || params.get("capture_timeout_ms").is_some())
        && (method != "snapshot"
            || params.get("capture_mode").and_then(Value::as_str) != Some("in_process_qt"))
    {
        return Err(
            "params.widget and params.capture_timeout_ms require snapshot with capture_mode=\"in_process_qt\""
                .into(),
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

fn validate_find_params(params: &Value) -> Result<(), String> {
    let object = params
        .as_object()
        .ok_or_else(|| "find params must be an object".to_owned())?;
    let query = object
        .get("query")
        .and_then(Value::as_object)
        .ok_or_else(|| {
            "find requires params.query object with text, role, or element_index".to_owned()
        })?;
    let has_text = query
        .get("text")
        .and_then(Value::as_str)
        .is_some_and(|text| !text.is_empty());
    let has_role = query
        .get("role")
        .and_then(Value::as_str)
        .is_some_and(|role| !role.is_empty());
    let has_index = query.get("element_index").and_then(Value::as_u64).is_some();
    if !(has_text || has_role || has_index) {
        return Err("find.query requires non-empty text, role, or element_index".into());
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

fn tool_error_with_hint(tool_name: &str, arguments: &Value, message: String) -> Value {
    if arguments.get("navigation_profile").is_some()
        || arguments["allowed_methods"].as_array().is_some_and(|m| {
            m.iter().any(|v| {
                v.as_str().is_some_and(|s| {
                    s.starts_with("navigation_")
                        || s.starts_with("workbench_region_")
                        || s.starts_with("workbench_auto_")
                })
            })
        })
    {
        return tool_result(json!({
            "ok":false,"status":"navigation_refused","automatic_retry":false,
            "refusal_stage":start_contract::navigation_refusal_stage(&message)
        }));
    }
    if arguments.get("guide_targets").is_some()
        || arguments["allowed_methods"]
            .as_array()
            .is_some_and(|methods| methods.iter().any(|m| m == "guide_target"))
    {
        return tool_result(json!({"ok":false,"status":"guide_refused"}));
    }
    if tool_name == "start_task"
        && let Some(refusal) = coordination::refusal(&message)
    {
        return tool_result(refusal);
    }
    let mut payload = crate::lifetime_diagnostics::task_failure(&message)
        .unwrap_or_else(|| json!({"ok": false, "error": message}));
    validation_hints::attach_validation_hint(&mut payload, tool_name, arguments);
    json!({
        "content": [{"type": "text", "text": payload.to_string()}],
        "structuredContent": payload,
        "isError": true,
    })
}

fn rpc_result(id: Value, result: Value) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "result": result})
}

fn rpc_error(id: Value, code: i64, message: &str) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": message}})
}

fn mcp_instructions() -> String {
    let mut instructions = "Call start_task once with the exact target and bounded task scope. The connected Agent Host owns user authorization; DCC-CUA does not show a second confirmation card. Reuse the user's existing task authorization when it covers the target, origins and actions; a bounded runtime lease is not a request for another user approval. Browser preparation and a fresh task lease may be obtained automatically within that authorization. Ask for missing factual information rather than repeating permission questions. Honor Escape and revoked grants, and never blindly replay an action with unknown completion. Report provider/runtime/PID/HWND before the first observation or input, then use dcc_cua_task_call and verify every mutation.".to_owned();
    instructions.push_str(" For repeated read-decide-act work, prefer one bounded local program and set start_task.decision_mode=program. If unsuitable, declare the actual fallback reason. This hint never grants access. On Windows an exact-window writer may wait for another connection. Do not poll or resubmit. After admission use fresh evidence. Release with stop_task promptly. Use history for local aggregates.");
    instructions.push_str(" After publicly reporting a new interactive DCC task binding on launch or reconnect, call prepare_workspace on that task before the first edit. Inspection-only tasks proceed directly to their authorized readback.");
    if let Some(notice) = crate::update_notice::mcp_notice() {
        instructions.push_str("\n\n");
        instructions.push_str(&notice);
    }
    instructions
}

#[cfg(test)]
mod tests;
