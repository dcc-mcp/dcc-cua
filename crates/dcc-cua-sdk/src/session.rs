use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use dcc_cua_client::{
    DEFAULT_SESSION_IDLE_TIMEOUT_MS, HOST_PROTOCOL_VERSION, HostClient, HostClientError,
    LogicalTaskSession,
};
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::sync::{Mutex as AsyncMutex, Notify};

use crate::abi::DccCuaStatus;

const DEFAULT_CLIENT_NAME: &str = "dcc-cua-sdk";
const FEATURE_MANIFEST_SCHEMA: &str = "dcc-cua-sdk.manifest.v1";

#[derive(Debug, Clone)]
pub struct SdkCallError {
    pub status: DccCuaStatus,
    pub code: &'static str,
    pub message: String,
}

impl SdkCallError {
    pub fn invalid_argument(message: impl Into<String>) -> Self {
        Self {
            status: DccCuaStatus::InvalidArgument,
            code: "invalid_argument",
            message: message.into(),
        }
    }

    pub fn unauthorized(message: impl Into<String>) -> Self {
        Self {
            status: DccCuaStatus::Unauthorized,
            code: "unauthorized",
            message: message.into(),
        }
    }

    pub fn capability_unavailable(message: impl Into<String>) -> Self {
        Self {
            status: DccCuaStatus::CapabilityUnavailable,
            code: "capability_unavailable",
            message: message.into(),
        }
    }

    pub fn protocol(message: impl Into<String>) -> Self {
        Self {
            status: DccCuaStatus::ProtocolError,
            code: "protocol_error",
            message: message.into(),
        }
    }

    pub fn cancelled(message: impl Into<String>) -> Self {
        Self {
            status: DccCuaStatus::Cancelled,
            code: "cancelled",
            message: message.into(),
        }
    }

    pub fn from_host_error(error: HostClientError) -> Self {
        match error {
            HostClientError::Remote { code, message, .. } => {
                let lower = code.to_ascii_lowercase();
                if lower.contains("unauthorized")
                    || lower.contains("forbidden")
                    || lower.contains("grant")
                    || lower.contains("permission")
                    || lower.contains("capability")
                {
                    if lower.contains("unsupported") || lower.contains("unavailable") {
                        Self::capability_unavailable(format!("{code}: {message}"))
                    } else {
                        Self::unauthorized(format!("{code}: {message}"))
                    }
                } else if lower.contains("cancel") || lower.contains("interrupt") {
                    Self::cancelled(format!("{code}: {message}"))
                } else if lower.contains("protocol_version") || lower.contains("unsupported") {
                    Self::capability_unavailable(format!("{code}: {message}"))
                } else {
                    Self::protocol(format!("{code}: {message}"))
                }
            }
            HostClientError::Connect(err) => {
                Self::protocol(format!("host endpoint connection failed: {err}"))
            }
            HostClientError::Io(err) => Self::protocol(format!("host transport failed: {err}")),
            HostClientError::Protocol(msg) => Self::protocol(msg),
            HostClientError::Timeout { timeout_ms } => {
                Self::protocol(format!("host request timed out after {timeout_ms} ms"))
            }
        }
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SessionOpenRequest {
    pub session_id: String,
    pub grant: Value,
    #[serde(default = "default_idle_timeout_ms")]
    pub idle_timeout_ms: u64,
    #[serde(default)]
    pub endpoint: Option<String>,
    #[serde(default)]
    pub client_name: Option<String>,
    #[serde(default)]
    pub expected_process_id: Option<u32>,
    #[serde(default)]
    pub required_capabilities: Vec<String>,
}

fn default_idle_timeout_ms() -> u64 {
    DEFAULT_SESSION_IDLE_TIMEOUT_MS
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SessionRequestParams {
    pub session_id: String,
    pub method: String,
    #[serde(default = "empty_object_value")]
    pub params: Value,
    #[serde(default)]
    pub timeout_ms: Option<u64>,
}

fn empty_object_value() -> Value {
    json!({})
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SessionIdParams {
    pub session_id: String,
}

#[derive(Debug)]
struct ActiveRequest {
    interrupt: Arc<Notify>,
    interrupted: Arc<AtomicBool>,
}

#[derive(Debug)]
struct ManagedSession {
    session_id: String,
    task_grant_id: String,
    connection_id: Option<String>,
    target: Value,
    capabilities: Vec<String>,
    idle_timeout_ms: u64,
    endpoint_source: &'static str,
    inner: AsyncMutex<Option<LogicalTaskSession>>,
    active_request: Mutex<Option<ActiveRequest>>,
    closed: AtomicBool,
    interrupted_count: AtomicBool,
}

impl ManagedSession {
    fn info_json(&self) -> Value {
        let has_active_request = self
            .active_request
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .is_some();
        json!({
            "session_id": self.session_id,
            "task_grant_id": self.task_grant_id,
            "connection_id": self.connection_id,
            "host_protocol_version": HOST_PROTOCOL_VERSION,
            "target": self.target,
            "capabilities": self.capabilities,
            "idle_timeout_ms": self.idle_timeout_ms,
            "endpoint_source": self.endpoint_source,
            "active_request": has_active_request,
            "interrupted": self.interrupted_count.load(Ordering::Acquire),
            "closed": self.closed.load(Ordering::Acquire),
            "isolation": isolation_boundaries_json(),
        })
    }

    fn trigger_interrupt(&self) -> bool {
        let active = self
            .active_request
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .as_ref()
            .map(|item| (Arc::clone(&item.interrupt), Arc::clone(&item.interrupted)));
        if let Some((notify, flag)) = active {
            flag.store(true, Ordering::SeqCst);
            self.interrupted_count.store(true, Ordering::Release);
            notify.notify_waiters();
            true
        } else {
            false
        }
    }
}

#[derive(Debug, Default)]
pub struct SessionRegistry {
    sessions: AsyncMutex<HashMap<String, Arc<ManagedSession>>>,
}

impl SessionRegistry {
    pub async fn open(&self, request: SessionOpenRequest) -> Result<Value, SdkCallError> {
        let session_id = request.session_id.trim();
        if session_id.is_empty() {
            return Err(SdkCallError::invalid_argument(
                "session_id must not be empty",
            ));
        }
        if !request.grant.is_object() {
            return Err(SdkCallError::unauthorized(
                "grant must be a JSON object with task_grant_id",
            ));
        }
        let task_grant_id = request
            .grant
            .get("task_grant_id")
            .and_then(Value::as_str)
            .filter(|value| !value.trim().is_empty())
            .ok_or_else(|| SdkCallError::unauthorized("grant requires a non-empty task_grant_id"))?
            .to_owned();

        // Reject duplicate live session IDs before opening another Host connection.
        {
            let guard = self.sessions.lock().await;
            if guard.contains_key(session_id) {
                return Err(SdkCallError::invalid_argument(format!(
                    "session `{session_id}` is already open"
                )));
            }
        }

        let client_name = request
            .client_name
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .unwrap_or(DEFAULT_CLIENT_NAME);
        let (endpoint, endpoint_source) = match request.endpoint.as_deref().map(str::trim) {
            Some(value) if !value.is_empty() => (value.to_owned(), "explicit"),
            _ => (HostClient::default_endpoint(), "default"),
        };

        let started = Instant::now();
        let client = match request.expected_process_id {
            Some(0) => {
                return Err(SdkCallError::invalid_argument(
                    "expected_process_id must be greater than zero",
                ));
            }
            Some(pid) => HostClient::connect_to_process(endpoint, client_name, pid)
                .await
                .map_err(SdkCallError::from_host_error)?,
            None => HostClient::connect(endpoint, client_name)
                .await
                .map_err(SdkCallError::from_host_error)?,
        };

        let negotiated_capabilities = client.capabilities().to_vec();
        for required in &request.required_capabilities {
            if !client.supports_capability(required) {
                return Err(SdkCallError::capability_unavailable(format!(
                    "Host does not advertise required capability `{required}`"
                )));
            }
        }

        let session = client
            .open_logical_task_session(session_id, request.grant, request.idle_timeout_ms)
            .await
            .map_err(SdkCallError::from_host_error)?;

        let managed = Arc::new(ManagedSession {
            session_id: session.session_id().to_owned(),
            task_grant_id,
            connection_id: session.connection_id().map(str::to_owned),
            target: session.target().clone(),
            capabilities: negotiated_capabilities,
            idle_timeout_ms: session.idle_timeout_ms(),
            endpoint_source,
            inner: AsyncMutex::new(Some(session)),
            active_request: Mutex::new(None),
            closed: AtomicBool::new(false),
            interrupted_count: AtomicBool::new(false),
        });

        let mut receipt = managed.info_json();
        receipt["startup_latency_ms"] = json!(started.elapsed().as_millis() as u64);

        let mut guard = self.sessions.lock().await;
        if guard.contains_key(&managed.session_id) {
            return Err(SdkCallError::invalid_argument(format!(
                "session `{}` is already open",
                managed.session_id
            )));
        }
        guard.insert(managed.session_id.clone(), managed);
        Ok(receipt)
    }

    pub async fn info(&self, session_id: &str) -> Result<Value, SdkCallError> {
        let managed = self.get(session_id).await?;
        Ok(managed.info_json())
    }

    pub async fn request(
        &self,
        params: SessionRequestParams,
        op_cancelled: Arc<AtomicBool>,
    ) -> Result<Value, SdkCallError> {
        let method = params.method.trim();
        if method.is_empty() {
            return Err(SdkCallError::invalid_argument("method must not be empty"));
        }
        if !params.params.is_object() {
            return Err(SdkCallError::invalid_argument(
                "params must be a JSON object",
            ));
        }

        let managed = self.get(&params.session_id).await?;
        if managed.closed.load(Ordering::Acquire) {
            return Err(SdkCallError::protocol(format!(
                "session `{}` is closed",
                managed.session_id
            )));
        }

        let mut inner_guard = managed.inner.lock().await;
        let Some(session) = inner_guard.as_mut() else {
            return Err(SdkCallError::protocol(format!(
                "session `{}` is no longer connected",
                managed.session_id
            )));
        };

        let interrupt_notify = Arc::new(Notify::new());
        let interrupted_flag = Arc::new(AtomicBool::new(false));
        {
            let mut active = managed
                .active_request
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            *active = Some(ActiveRequest {
                interrupt: Arc::clone(&interrupt_notify),
                interrupted: Arc::clone(&interrupted_flag),
            });
        }

        let started = Instant::now();
        let method_owned = method.to_owned();
        let timeout_ms = params.timeout_ms;
        let request_future = async {
            if let Some(ms) = timeout_ms {
                session
                    .request_with_timeout(method_owned, params.params, Duration::from_millis(ms))
                    .await
            } else {
                session.request(method_owned, params.params).await
            }
        };

        let outcome = tokio::select! {
            result = request_future => Some(result),
            _ = interrupt_notify.notified() => None,
            _ = wait_until_cancelled(&op_cancelled) => None,
        };

        {
            let mut active = managed
                .active_request
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            *active = None;
        }

        let response = match outcome {
            Some(Ok(resp)) => resp,
            Some(Err(err)) => {
                if matches!(err, HostClientError::Timeout { .. }) {
                    // Fail closed: drop the timed-out connection so it cannot be reused.
                    let _ = inner_guard.take();
                    managed.closed.store(true, Ordering::Release);
                    drop(inner_guard);
                    self.sessions.lock().await.remove(&managed.session_id);
                }
                return Err(SdkCallError::from_host_error(err));
            }
            None => {
                // Fail closed: dropping the interrupted session ensures the Host cannot
                // deliver a stale response to a later request on the same connection.
                let _ = inner_guard.take();
                managed.closed.store(true, Ordering::Release);
                drop(inner_guard);
                self.sessions.lock().await.remove(&managed.session_id);
                return Err(SdkCallError::cancelled(
                    if interrupted_flag.load(Ordering::Acquire) {
                        "session request interrupted"
                    } else {
                        "session request cancelled"
                    },
                ));
            }
        };

        let latency_ms = started.elapsed().as_millis() as u64;
        let attachment_bytes = response.binary_attachment.as_ref().map_or(0, Vec::len);
        Ok(json!({
            "session_id": managed.session_id,
            "task_grant_id": managed.task_grant_id,
            "connection_id": managed.connection_id,
            "method": method,
            "target": managed.target,
            "response": response.value,
            "has_binary_attachment": attachment_bytes > 0,
            "binary_attachment_bytes": attachment_bytes,
            "latency_ms": latency_ms,
        }))
    }

    pub async fn interrupt(&self, session_id: &str) -> Result<Value, SdkCallError> {
        let managed = self.get(session_id).await?;
        let cancelled_active = managed.trigger_interrupt();
        Ok(json!({
            "session_id": managed.session_id,
            "task_grant_id": managed.task_grant_id,
            "interrupted_active_request": cancelled_active,
        }))
    }

    pub async fn close(&self, session_id: &str) -> Result<Value, SdkCallError> {
        let managed = {
            let mut guard = self.sessions.lock().await;
            guard.remove(session_id).ok_or_else(|| {
                SdkCallError::invalid_argument(format!("unknown session `{session_id}`"))
            })?
        };
        managed.trigger_interrupt();
        managed.closed.store(true, Ordering::Release);
        let session = managed.inner.lock().await.take();
        if let Some(session) = session {
            let _ = session
                .close()
                .await
                .map_err(SdkCallError::from_host_error)?;
        }
        Ok(json!({
            "session_id": managed.session_id,
            "task_grant_id": managed.task_grant_id,
            "closed": true,
        }))
    }

    pub async fn close_all(&self) {
        let drained: Vec<Arc<ManagedSession>> = {
            let mut guard = self.sessions.lock().await;
            guard.drain().map(|(_, value)| value).collect()
        };
        for managed in drained {
            managed.trigger_interrupt();
            managed.closed.store(true, Ordering::Release);
            if let Some(session) = managed.inner.lock().await.take() {
                let _ = session.close().await;
            }
        }
    }

    async fn get(&self, session_id: &str) -> Result<Arc<ManagedSession>, SdkCallError> {
        let session_id = session_id.trim();
        if session_id.is_empty() {
            return Err(SdkCallError::invalid_argument(
                "session_id must not be empty",
            ));
        }
        let guard = self.sessions.lock().await;
        guard.get(session_id).cloned().ok_or_else(|| {
            SdkCallError::invalid_argument(format!("unknown session `{session_id}`"))
        })
    }
}

async fn wait_until_cancelled(cancelled: &AtomicBool) {
    loop {
        if cancelled.load(Ordering::SeqCst) {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

pub fn isolation_boundaries_json() -> Value {
    json!({
        "host_process_isolation": true,
        "privileged_execution_in_dll": false,
        "uiaccess_worker_separate_exe": true,
        "local_ipc_only": true,
    })
}

pub fn feature_manifest_json(
    abi_major: u16,
    abi_minor: u16,
    abi_patch: u16,
    profile_count: usize,
) -> Value {
    json!({
        "schema": FEATURE_MANIFEST_SCHEMA,
        "name": "dcc-cua-sdk",
        "version": env!("CARGO_PKG_VERSION"),
        "abi_version": {
            "major": abi_major,
            "minor": abi_minor,
            "patch": abi_patch,
        },
        "host_protocol_version": HOST_PROTOCOL_VERSION,
        "target": {
            "os": std::env::consts::OS,
            "arch": std::env::consts::ARCH,
        },
        "profile_count": profile_count,
        "features": {
            "metadata": true,
            "profile_catalog": true,
            "profile_match": true,
            "uia_readiness": true,
            "uipi_routing": true,
            "authorized_session_client": true,
            "session_interrupt": true,
            "feature_manifest": true,
        },
        "methods": [
            "metadata",
            "feature_manifest",
            "list_profiles",
            "match_profile",
            "uia_readiness",
            "uipi_routing",
            "session_open",
            "session_info",
            "session_request",
            "session_interrupt",
            "session_close",
        ],
        "isolation": isolation_boundaries_json(),
    })
}
