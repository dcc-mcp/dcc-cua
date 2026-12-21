//! Embedded Streamable HTTP `/mcp` + `/health` endpoint for `dcc-cua host`.
//!
//! Allows multiple AI agents and `dccmcp` CLI invocations to share a single
//! resident `dcc-cua host` process over loopback HTTP without spawning one
//! `dcc-cua mcp-server` stdio child per client, while keeping `dcc-cua`
//! completely decoupled from `dcc-mcp-core`.

use std::collections::HashMap;
use std::error::Error;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::Mutex;
use tokio::task::JoinHandle;
use uuid::Uuid;

use crate::cli_args::{HostRouteConfig, HostRouteMode};

#[cfg(windows)]
use super::coordination::writer_turn_targets;
use super::{
    LATEST_PROTOCOL_VERSION, SUPPORTED_PROTOCOL_VERSIONS, TaskAuthorizationServer,
    find_supported_protocol_version, rpc_error, rpc_result, server_discover_result, workflows,
};

const DEFAULT_BIND_ADDR: &str = "127.0.0.1:0";
const MAX_HTTP_SESSIONS: usize = 64;
const SESSION_IDLE_TTL: Duration = Duration::from_secs(30 * 60);
const MAX_HEADER_LINES: usize = 64;

/// Internal key for the shared session used only by modern (2026-07-28)
/// sessionless traffic. The 2026-07-28 revision removed `Mcp-Session-Id`, but
/// task state (proposals and negotiated version) still lives in a
/// `TaskAuthorizationServer`. Funnelling modern sessionless requests through
/// one shared session keeps `start_task` and the follow-up `task_status` /
/// `dcc_cua_task_call` on the same state. This key is internal: it is never
/// echoed as `Mcp-Session-Id` and clients cannot delete it. Legacy clients
/// that omit the id keep an isolated per-request UUID session.
const SESSIONLESS_TASK_SESSION_ID: &str = "__sessionless_tasks__";

/// JSON-RPC error codes from the MCP 2026-07-28 transport contract.
const ERR_HEADER_MISMATCH: i64 = -32020;
const ERR_UNSUPPORTED_PROTOCOL_VERSION: i64 = -32022;

/// Configuration for the embedded Streamable HTTP `/mcp` listener in `dcc-cua host`.
#[derive(Debug, Clone)]
pub(crate) struct McpHttpConfig {
    pub(crate) bind_addr: String,
    pub(crate) host_endpoint: String,
    pub(crate) discovery_path: Option<PathBuf>,
}

impl McpHttpConfig {
    pub(crate) fn for_host(host_endpoint: String, bind_override: Option<String>) -> Self {
        let bind_addr = bind_override
            .or_else(|| {
                std::env::var("DCC_CUA_MCP_HTTP_ADDR")
                    .ok()
                    .filter(|v| !v.trim().is_empty())
            })
            .unwrap_or_else(|| DEFAULT_BIND_ADDR.to_owned());
        Self {
            bind_addr,
            host_endpoint,
            discovery_path: default_discovery_path(),
        }
    }
}

/// Atomic discovery record written by `dcc-cua host` so `dccmcp` CLI and local
/// MCP clients can find the shared `/mcp` endpoint with zero user configuration.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub(crate) struct McpDiscoveryRecord {
    pub(crate) service: String,
    pub(crate) version: String,
    pub(crate) pid: u32,
    pub(crate) host: String,
    pub(crate) port: u16,
    pub(crate) url: String,
    pub(crate) health_url: String,
    pub(crate) endpoint: String,
}

pub(crate) fn default_discovery_path() -> Option<PathBuf> {
    if let Some(explicit) = std::env::var_os("DCC_CUA_MCP_DISCOVERY_PATH")
        && !explicit.is_empty()
    {
        return Some(PathBuf::from(explicit));
    }
    let home_env = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
    let home = std::env::var_os(home_env)
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)?;
    if !home.is_absolute() {
        return None;
    }
    Some(home.join(".dcc-mcp").join("cua-mcp.json"))
}

pub(crate) fn mcp_http_disabled_by_env() -> bool {
    std::env::var("DCC_CUA_NO_MCP_HTTP")
        .map(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "1" | "true" | "yes"))
        .unwrap_or(false)
}

struct SessionSlot {
    server: Arc<Mutex<TaskAuthorizationServer>>,
    last_used: Instant,
    /// True for the internal shared session used by modern sessionless
    /// traffic. Such slots are never echoed to clients and cannot be deleted.
    shared: bool,
}

/// Whether an idle session slot should be evicted. The shared session is kept
/// alive past the idle TTL while it still holds active task proposals, so a
/// long-running task cannot lose its state to housekeeping.
fn should_evict_idle_session(shared: bool, has_active_proposals: bool, idle: Duration) -> bool {
    idle >= SESSION_IDLE_TTL && !(shared && has_active_proposals)
}

struct HttpServerState {
    host_endpoint: String,
    local_addr: SocketAddr,
    sessions: Mutex<HashMap<String, SessionSlot>>,
}

impl HttpServerState {
    fn new(host_endpoint: String, local_addr: SocketAddr) -> Self {
        Self {
            host_endpoint,
            local_addr,
            sessions: Mutex::new(HashMap::new()),
        }
    }

    /// Resolve the server for a request. `shared` is true only for modern
    /// (2026-07-28) requests that omit `Mcp-Session-Id`; those funnel through
    /// one stable internal session so task state survives across requests.
    /// Legacy requests without an id keep an isolated per-request UUID.
    ///
    /// Returns `(session_id_to_echo, server)`. The internal shared key is
    /// never echoed to the client (`None`).
    async fn get_or_create_session(
        &self,
        requested_id: Option<&str>,
        shared: bool,
    ) -> Result<(Option<String>, Arc<Mutex<TaskAuthorizationServer>>), String> {
        let now = Instant::now();
        let mut sessions = self.sessions.lock().await;

        // Evict idle sessions, but never evict the shared session while it
        // still holds active task proposals (that would lose live task state).
        let mut evict = Vec::new();
        for (key, slot) in sessions.iter() {
            let idle = now.saturating_duration_since(slot.last_used);
            if idle < SESSION_IDLE_TTL {
                continue;
            }
            let has_active = if slot.shared {
                slot.server.lock().await.has_active_proposals()
            } else {
                false
            };
            if should_evict_idle_session(slot.shared, has_active, idle) {
                evict.push(key.clone());
            }
        }
        for key in evict {
            sessions.remove(&key);
        }

        let (session_key, echo_id) = match requested_id.filter(|id| !id.trim().is_empty()) {
            Some(id) => (id.to_owned(), Some(id.to_owned())),
            // Modern sessionless: internal key only, never echoed to the client.
            None if shared => (SESSIONLESS_TASK_SESSION_ID.to_owned(), None),
            // Legacy no-id request: allocate an isolated UUID and echo it so the
            // client can establish a session (original behavior).
            None => {
                let id = Uuid::new_v4().to_string();
                (id.clone(), Some(id))
            }
        };

        if let Some(slot) = sessions.get_mut(&session_key) {
            slot.last_used = now;
            return Ok((echo_id, Arc::clone(&slot.server)));
        }

        if sessions.len() >= MAX_HTTP_SESSIONS
            && let Some(oldest_key) = sessions
                .iter()
                .filter(|(_, slot)| !slot.shared)
                .min_by_key(|(_, slot)| slot.last_used)
                .map(|(k, _)| k.clone())
        {
            sessions.remove(&oldest_key);
        }

        let mut server = TaskAuthorizationServer::automatic();
        server.host_route = HostRouteConfig {
            via: HostRouteMode::Host,
            endpoint: Some(self.host_endpoint.clone()),
        };
        if let Ok(policy) = workflows::startup_policy() {
            server.workflows = policy;
        }
        let arc = Arc::new(Mutex::new(server));
        sessions.insert(
            session_key,
            SessionSlot {
                server: Arc::clone(&arc),
                last_used: now,
                shared,
            },
        );
        Ok((echo_id, arc))
    }

    /// Delete a client-owned session by id. The internal shared session key is
    /// never exposed to clients, so a `DELETE /mcp` carrying it is rejected.
    async fn delete_session(&self, session_id: &str) -> Option<&'static str> {
        if session_id == SESSIONLESS_TASK_SESSION_ID {
            return None;
        }
        let removed = {
            let mut sessions = self.sessions.lock().await;
            let is_shared = sessions.get(session_id).is_some_and(|slot| slot.shared);
            if is_shared {
                return None;
            }
            sessions.remove(session_id)
        };
        if let Some(slot) = removed {
            let mut server = slot.server.lock().await;
            let version = server.negotiated_protocol_version;
            let _ = server.shutdown_tasks().await;
            let _ = server.workflows.stop_all();
            server.proposals.clear();
            return version;
        }
        None
    }
}

/// Active background HTTP `/mcp` server guard; cleans up its discovery file on drop.
pub(crate) struct McpHttpServerGuard {
    local_addr: SocketAddr,
    discovery_path: Option<PathBuf>,
    pid: u32,
    task: JoinHandle<()>,
}

impl McpHttpServerGuard {
    pub(crate) async fn start(config: McpHttpConfig) -> Result<Self, Box<dyn Error>> {
        let listener = TcpListener::bind(&config.bind_addr).await?;
        let local_addr = listener.local_addr()?;
        if !local_addr.ip().is_loopback() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                format!(
                    "MCP HTTP bind address must be loopback, got {}",
                    local_addr.ip()
                ),
            )
            .into());
        }
        let pid = std::process::id();
        let record = McpDiscoveryRecord {
            service: "dcc-cua".to_owned(),
            version: env!("CARGO_PKG_VERSION").to_owned(),
            pid,
            host: local_addr.ip().to_string(),
            port: local_addr.port(),
            url: format!("http://{local_addr}/mcp"),
            health_url: format!("http://{local_addr}/health"),
            endpoint: config.host_endpoint.clone(),
        };

        if let Some(ref path) = config.discovery_path
            && let Err(err) = write_discovery_atomic(path, &record)
        {
            let _ = writeln!(
                std::io::stderr().lock(),
                "dcc-cua: failed to write MCP discovery file {}: {err}",
                path.display()
            );
        }

        let state = Arc::new(HttpServerState::new(config.host_endpoint, local_addr));
        let task = tokio::spawn(async move {
            loop {
                let Ok((stream, _peer)) = listener.accept().await else {
                    break;
                };
                let state = Arc::clone(&state);
                tokio::spawn(async move {
                    let _ = handle_http_connection(stream, state).await;
                });
            }
        });

        Ok(Self {
            local_addr,
            discovery_path: config.discovery_path,
            pid,
            task,
        })
    }

    #[allow(dead_code)]
    pub(crate) fn local_addr(&self) -> SocketAddr {
        self.local_addr
    }
}

impl Drop for McpHttpServerGuard {
    fn drop(&mut self) {
        self.task.abort();
        if let Some(ref path) = self.discovery_path {
            cleanup_discovery_if_owned(path, self.pid);
        }
    }
}

use std::io::Write as _;

fn write_discovery_atomic(path: &Path, record: &McpDiscoveryRecord) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let tmp = path.with_extension(format!("json.{}.tmp", std::process::id()));
    let payload = serde_json::to_vec_pretty(record).map_err(std::io::Error::other)?;
    std::fs::write(&tmp, payload)?;
    match std::fs::rename(&tmp, path) {
        Ok(()) => Ok(()),
        Err(_) => {
            let _ = std::fs::remove_file(path);
            let res = std::fs::rename(&tmp, path);
            if res.is_err() {
                let _ = std::fs::remove_file(&tmp);
            }
            res
        }
    }
}

fn cleanup_discovery_if_owned(path: &Path, owner_pid: u32) {
    let Ok(bytes) = std::fs::read(path) else {
        return;
    };
    let Ok(record) = serde_json::from_slice::<McpDiscoveryRecord>(&bytes) else {
        return;
    };
    if record.pid == owner_pid {
        let _ = std::fs::remove_file(path);
    }
}

struct ParsedHeaders {
    content_length: usize,
    session_id: Option<String>,
    protocol_version: Option<&'static str>,
    host: Option<String>,
    origin: Option<String>,
}

fn is_loopback_ipv4_or_localhost(host: &str) -> bool {
    host.eq_ignore_ascii_case("localhost")
        || host
            .parse::<std::net::Ipv4Addr>()
            .is_ok_and(|ip| ip.is_loopback())
}

fn parse_loopback_authority(authority: &str) -> Option<Option<&str>> {
    if authority.is_empty()
        || authority.bytes().any(|b| {
            b.is_ascii_control()
                || b.is_ascii_whitespace()
                || matches!(b, b'/' | b'?' | b'#' | b'@' | b'\\')
        })
    {
        return None;
    }
    if let Some(rest) = authority.strip_prefix('[') {
        let (addr, tail) = rest.split_once(']')?;
        let ip = addr.parse::<std::net::Ipv6Addr>().ok()?;
        if !ip.is_loopback() {
            return None;
        }
        if tail.is_empty() {
            Some(None)
        } else {
            let port = tail.strip_prefix(':')?;
            Some(Some(port))
        }
    } else if let Some((host, port)) = authority.split_once(':') {
        if port.contains(':') {
            return None;
        }
        if is_loopback_ipv4_or_localhost(host) {
            Some(Some(port))
        } else {
            None
        }
    } else if is_loopback_ipv4_or_localhost(authority) {
        Some(None)
    } else {
        None
    }
}

fn is_allowed_loopback_host(host: &str, bound_port: u16) -> bool {
    let Some(port_opt) = parse_loopback_authority(host) else {
        return false;
    };
    match port_opt {
        None => true,
        Some(port) => {
            !port.is_empty()
                && port.bytes().all(|b| b.is_ascii_digit())
                && port.parse::<u16>().ok() == Some(bound_port)
        }
    }
}

fn is_allowed_loopback_origin(origin: &str) -> bool {
    if origin.len() < 7 || !origin.is_char_boundary(7) {
        return false;
    }
    if !origin[..7].eq_ignore_ascii_case("http://") {
        return false;
    }
    let Some(port_opt) = parse_loopback_authority(&origin[7..]) else {
        return false;
    };
    match port_opt {
        None => true,
        Some(port) => {
            !port.is_empty()
                && port.bytes().all(|b| b.is_ascii_digit())
                && port.parse::<u16>().is_ok_and(|p| p > 0)
        }
    }
}

async fn read_request_headers(
    reader: &mut BufReader<tokio::net::tcp::OwnedReadHalf>,
) -> std::io::Result<Result<ParsedHeaders, (&'static str, Value)>> {
    let mut content_length: usize = 0;
    let mut seen_content_length = false;
    let mut session_id: Option<String> = None;
    let mut seen_session_id = false;
    let mut protocol_version: Option<&'static str> = None;
    let mut seen_protocol_version = false;
    let mut host: Option<String> = None;
    let mut origin: Option<String> = None;

    let mut terminated = false;
    for line_idx in 0..=MAX_HEADER_LINES {
        let mut line = String::new();
        let n = reader.read_line(&mut line).await?;
        if n == 0 || line == "\r\n" || line == "\n" {
            terminated = true;
            break;
        }
        if line_idx == MAX_HEADER_LINES {
            break;
        }
        if let Some((name, value)) = line.split_once(':') {
            let name_lower = name.trim().to_ascii_lowercase();
            let val = value.trim();
            match name_lower.as_str() {
                "content-length" => {
                    if seen_content_length {
                        return Ok(Err((
                            "400 Bad Request",
                            json!({"error": "duplicate Content-Length header"}),
                        )));
                    }
                    seen_content_length = true;
                    if val.is_empty() || !val.bytes().all(|b| b.is_ascii_digit()) {
                        return Ok(Err((
                            "400 Bad Request",
                            json!({"error": "invalid Content-Length header"}),
                        )));
                    }
                    content_length = match val.parse::<usize>() {
                        Ok(len) => len,
                        Err(_) => {
                            return Ok(Err((
                                "400 Bad Request",
                                json!({"error": "invalid Content-Length header"}),
                            )));
                        }
                    };
                }
                "mcp-session-id" => {
                    if seen_session_id {
                        return Ok(Err((
                            "400 Bad Request",
                            json!({"error": "duplicate Mcp-Session-Id header"}),
                        )));
                    }
                    seen_session_id = true;
                    if !val.is_empty() {
                        if !val.bytes().all(|b| (0x21..=0x7E).contains(&b)) {
                            return Ok(Err((
                                "400 Bad Request",
                                json!({"error": "invalid Mcp-Session-Id header"}),
                            )));
                        }
                        // The internal shared session key is reserved. A client
                        // must never claim it: doing so could create a non-shared
                        // slot or hijack other sessionless clients' task state.
                        if val == SESSIONLESS_TASK_SESSION_ID {
                            return Ok(Err((
                                "400 Bad Request",
                                json!({"error": "reserved Mcp-Session-Id header"}),
                            )));
                        }
                        session_id = Some(val.to_owned());
                    }
                }
                "mcp-protocol-version" => {
                    if seen_protocol_version {
                        return Ok(Err((
                            "400 Bad Request",
                            json!({"error": "duplicate MCP-Protocol-Version header"}),
                        )));
                    }
                    seen_protocol_version = true;
                    match find_supported_protocol_version(val) {
                        Some(supported) => protocol_version = Some(supported),
                        None => {
                            // MCP 2026-07-28: unsupported version -> JSON-RPC
                            // UnsupportedProtocolVersionError (-32022) carrying
                            // the supported versions so the client can retry.
                            return Ok(Err((
                                "400 Bad Request",
                                json!({
                                    "jsonrpc": "2.0",
                                    "id": Value::Null,
                                    "error": {
                                        "code": ERR_UNSUPPORTED_PROTOCOL_VERSION,
                                        "message": "Unsupported protocol version",
                                        "data": {
                                            "supported": SUPPORTED_PROTOCOL_VERSIONS,
                                            "requested": val,
                                        },
                                    },
                                }),
                            )));
                        }
                    }
                }
                "host" => {
                    if host.is_some() {
                        return Ok(Err((
                            "400 Bad Request",
                            json!({"error": "duplicate Host header"}),
                        )));
                    }
                    host = Some(val.to_owned());
                }
                "origin" => {
                    if origin.is_some() {
                        return Ok(Err((
                            "400 Bad Request",
                            json!({"error": "duplicate Origin header"}),
                        )));
                    }
                    origin = Some(val.to_owned());
                }
                _ => {}
            }
        }
    }

    if !terminated {
        return Ok(Err((
            "431 Request Header Fields Too Large",
            json!({"error": "too many request headers"}),
        )));
    }

    Ok(Ok(ParsedHeaders {
        content_length,
        session_id,
        protocol_version,
        host,
        origin,
    }))
}

fn is_stateless_discover(decoded: &Value) -> bool {
    match decoded {
        Value::Array(batch) => {
            !batch.is_empty()
                && batch
                    .iter()
                    .all(|m| m.get("method").and_then(Value::as_str) == Some("server/discover"))
        }
        msg => msg.get("method").and_then(Value::as_str) == Some("server/discover"),
    }
}

/// Return the raw `io.modelcontextprotocol/protocolVersion` metadata value of
/// a message, if the field is present. Modern (2026-07-28) requests may carry
/// this in the body; legacy requests omit it. Distinguishing present-but-
/// non-string from absent lets the caller reject malformed metadata while
/// keeping the optional-metadata path for legacy requests.
fn body_protocol_version_value(message: &Value) -> Option<&Value> {
    message
        .get("params")?
        .get("_meta")?
        .get("io.modelcontextprotocol/protocolVersion")
}

/// When a request declares a modern protocol version through the header,
/// MCP 2026-07-28 requires the body's `_meta` protocol version (when present)
/// to be a string that agrees with the header. A present non-string value or a
/// conflict is a `HeaderMismatch` (-32020) error. Legacy requests without a
/// modern header keep the optional-metadata behavior unchanged.
fn header_body_version_mismatch(decoded: &Value, header_version: Option<&str>) -> bool {
    let Some(header_version) = header_version else {
        return false;
    };
    // Only modern revisions define body `_meta` protocol version agreement.
    if header_version != "2026-07-28" {
        return false;
    }
    let messages: Vec<&Value> = match decoded {
        Value::Array(batch) => batch.iter().collect(),
        msg => vec![msg],
    };
    messages.iter().any(|message| {
        match body_protocol_version_value(message) {
            None => false, // genuinely absent
            Some(Value::String(body_version)) => body_version != header_version,
            Some(_) => true, // present but not a string (incl. null) -> malformed
        }
    })
}

async fn handle_http_connection(
    stream: TcpStream,
    state: Arc<HttpServerState>,
) -> std::io::Result<()> {
    let (reader_half, mut writer) = stream.into_split();
    let mut reader = BufReader::new(reader_half);

    let mut request_line = String::new();
    if reader.read_line(&mut request_line).await? == 0 {
        return Ok(());
    }
    let mut parts = request_line.split_whitespace();
    let method = parts.next().unwrap_or("");
    let raw_target = parts.next().unwrap_or("/");
    let path = raw_target.split('?').next().unwrap_or("/");

    let headers = match read_request_headers(&mut reader).await? {
        Ok(parsed) => parsed,
        Err((status, error_body)) => {
            return write_http_response(&mut writer, status, None, None, Some(&error_body)).await;
        }
    };

    if let Some(ref host) = headers.host
        && !is_allowed_loopback_host(host, state.local_addr.port())
    {
        return write_http_response(
            &mut writer,
            "403 Forbidden",
            None,
            None,
            Some(&json!({"error": "forbidden Host header"})),
        )
        .await;
    }

    if let Some(ref origin) = headers.origin
        && !is_allowed_loopback_origin(origin)
    {
        return write_http_response(
            &mut writer,
            "403 Forbidden",
            None,
            None,
            Some(&json!({"error": "forbidden Origin header"})),
        )
        .await;
    }

    let content_length = headers.content_length;
    let session_id = headers.session_id;
    let requested_protocol_version = headers.protocol_version;

    if content_length > dcc_cua_protocol::MAX_JSON_FRAME_BYTES {
        return write_http_response(
            &mut writer,
            "413 Payload Too Large",
            None,
            None,
            Some(&json!({"error": "request body exceeds frame limit"})),
        )
        .await;
    }

    let mut body = vec![0u8; content_length];
    if content_length > 0 {
        reader.read_exact(&mut body).await?;
    }

    match (method, path) {
        ("GET", "/health") => {
            let payload = json!({
                "status": "ok",
                "service": "dcc-cua",
                "version": env!("CARGO_PKG_VERSION"),
                "pid": std::process::id(),
                "mcp_url": format!("http://{}/mcp", state.local_addr),
            });
            write_http_response(&mut writer, "200 OK", None, None, Some(&payload)).await
        }
        ("OPTIONS", "/mcp") => {
            let version = requested_protocol_version.unwrap_or(LATEST_PROTOCOL_VERSION);
            write_http_response(&mut writer, "204 No Content", None, Some(version), None).await
        }
        ("DELETE", "/mcp") => {
            let deleted_version = match session_id.as_deref() {
                Some(sid) => state.delete_session(sid).await,
                None => None,
            };
            let version = requested_protocol_version
                .or(deleted_version)
                .unwrap_or(LATEST_PROTOCOL_VERSION);
            write_http_response(&mut writer, "204 No Content", None, Some(version), None).await
        }
        ("POST", "/mcp") => {
            let decoded: Value = match serde_json::from_slice(&body) {
                Ok(v) => v,
                Err(_) => {
                    let err = rpc_error(Value::Null, -32700, "Parse error");
                    return write_http_response(
                        &mut writer,
                        "400 Bad Request",
                        None,
                        None,
                        Some(&err),
                    )
                    .await;
                }
            };
            // MCP 2026-07-28: a modern MCP-Protocol-Version header must agree
            // with the body's `_meta` protocol version when that field is
            // present. Reject conflicts (-32020) before any dispatch path.
            if header_body_version_mismatch(&decoded, requested_protocol_version) {
                let err = rpc_error(
                    Value::Null,
                    ERR_HEADER_MISMATCH,
                    "HeaderMismatch: MCP-Protocol-Version header does not match body _meta protocolVersion",
                );
                return write_http_response(&mut writer, "400 Bad Request", None, None, Some(&err))
                    .await;
            }

            if session_id.is_none() && is_stateless_discover(&decoded) {
                let payload = match &decoded {
                    Value::Array(batch) => Value::Array(
                        batch
                            .iter()
                            .map(|m| {
                                let id = m.get("id").cloned().unwrap_or(Value::Null);
                                rpc_result(id, server_discover_result())
                            })
                            .collect(),
                    ),
                    msg => {
                        let id = msg.get("id").cloned().unwrap_or(Value::Null);
                        rpc_result(id, server_discover_result())
                    }
                };
                let response_protocol_version =
                    requested_protocol_version.unwrap_or(LATEST_PROTOCOL_VERSION);
                return write_http_response(
                    &mut writer,
                    "200 OK",
                    None,
                    Some(response_protocol_version),
                    Some(&payload),
                )
                .await;
            }
            // Only modern (2026-07-28) requests that omit Mcp-Session-Id use
            // the shared session. Legacy no-id requests keep isolated UUIDs.
            let shared = session_id.is_none() && requested_protocol_version == Some("2026-07-28");
            let (sid, server_arc) = match state
                .get_or_create_session(session_id.as_deref(), shared)
                .await
            {
                Ok(pair) => pair,
                Err(msg) => {
                    let err = rpc_error(Value::Null, -32603, &msg);
                    return write_http_response(
                        &mut writer,
                        "500 Internal Server Error",
                        None,
                        None,
                        Some(&err),
                    )
                    .await;
                }
            };

            let has_initialize = match &decoded {
                Value::Array(batch) => batch
                    .iter()
                    .any(|m| m.get("method").and_then(Value::as_str) == Some("initialize")),
                msg => msg.get("method").and_then(Value::as_str) == Some("initialize"),
            };

            // On the shared session a writer `start_task` can wait up to 30s
            // for a window turn held by another client. Acquire every writer's
            // turn BEFORE locking the server so the wait cannot stall other
            // sessionless requests (including stop_task) on this session.
            #[cfg(windows)]
            let pre_acquired = if shared {
                let targets = writer_turn_targets(&decoded);
                let mut turns = Vec::with_capacity(targets.len());
                let mut failure = None;
                for (pid, hwnd) in targets {
                    // Preserve the self-wait guard: a second writer for a
                    // window this session already holds must fail fast rather
                    // than wait 30s for its own turn.
                    let held = server_arc.lock().await.holds_window_target(pid, hwnd);
                    if held {
                        continue;
                    }
                    match TaskAuthorizationServer::pre_acquire_writer_turn(pid, hwnd).await {
                        Ok(turn) => turns.push(turn),
                        Err(reason) => {
                            // Keep the id of the message that requested this
                            // writer for the JSON-RPC error response.
                            let id = match &decoded {
                                Value::Array(batch) => batch
                                    .iter()
                                    .find(|m| {
                                        super::coordination::writer_turn_target(m)
                                            == Some((pid, hwnd))
                                    })
                                    .and_then(|m| m.get("id").cloned())
                                    .unwrap_or(Value::Null),
                                _ => decoded.get("id").cloned().unwrap_or(Value::Null),
                            };
                            failure = Some((id, reason));
                            break;
                        }
                    }
                }
                if let Some((id, reason)) = failure {
                    // Drop turns acquired before the failure so they are released.
                    drop(turns);
                    let err = rpc_error(id, -32603, &reason);
                    return write_http_response(
                        &mut writer,
                        "409 Conflict",
                        None,
                        None,
                        Some(&err),
                    )
                    .await;
                }
                turns
            } else {
                Vec::new()
            };

            let mut server = server_arc.lock().await;
            // Frame results for the revision the client declared, even on
            // sessionless requests that never sent `initialize`.
            server.request_protocol_version = requested_protocol_version;
            #[cfg(windows)]
            {
                server.pre_acquired_turns = pre_acquired;
            }
            let mut responses = Vec::new();
            if let Some(batch) = decoded.as_array() {
                for message in batch {
                    if let Some(resp) = server.handle_rpc(message.clone()).await {
                        responses.push(resp);
                    }
                }
            } else if let Some(resp) = server.handle_rpc(decoded).await {
                responses.push(resp);
            }
            let response_protocol_version = if has_initialize {
                server
                    .negotiated_protocol_version
                    .unwrap_or(LATEST_PROTOCOL_VERSION)
            } else {
                requested_protocol_version
                    .or(server.negotiated_protocol_version)
                    .unwrap_or(LATEST_PROTOCOL_VERSION)
            };
            // Clear per-request state so a stale version or an unconsumed
            // window turn cannot leak into the next request on this session.
            server.clear_request_state();
            drop(server);

            if responses.is_empty() {
                write_http_response(
                    &mut writer,
                    "202 Accepted",
                    sid.as_deref(),
                    Some(response_protocol_version),
                    None,
                )
                .await
            } else {
                let payload = if responses.len() == 1 {
                    responses.remove(0)
                } else {
                    Value::Array(responses)
                };
                write_http_response(
                    &mut writer,
                    "200 OK",
                    sid.as_deref(),
                    Some(response_protocol_version),
                    Some(&payload),
                )
                .await
            }
        }
        _ => {
            write_http_response(
                &mut writer,
                "404 Not Found",
                None,
                None,
                Some(&json!({"error": "not found"})),
            )
            .await
        }
    }
}

async fn write_http_response(
    writer: &mut tokio::net::tcp::OwnedWriteHalf,
    status: &str,
    session_id: Option<&str>,
    protocol_version: Option<&str>,
    body: Option<&Value>,
) -> std::io::Result<()> {
    let body_bytes = match body {
        Some(v) => serde_json::to_vec(v).map_err(std::io::Error::other)?,
        None => Vec::new(),
    };
    let mut header = format!(
        "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n",
        body_bytes.len()
    );
    if body.is_some() {
        header.push_str("Content-Type: application/json\r\n");
    }
    if let Some(sid) = session_id {
        header.push_str(&format!("Mcp-Session-Id: {sid}\r\n"));
    }
    if let Some(version) = protocol_version {
        header.push_str(&format!("MCP-Protocol-Version: {version}\r\n"));
    }
    header.push_str("\r\n");
    writer.write_all(header.as_bytes()).await?;
    if !body_bytes.is_empty() {
        writer.write_all(&body_bytes).await?;
    }
    writer.flush().await
}

#[cfg(test)]
mod tests;
