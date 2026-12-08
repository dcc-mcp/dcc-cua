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

use super::{TaskAuthorizationServer, rpc_error, workflows};

const DEFAULT_BIND_ADDR: &str = "127.0.0.1:0";
const MAX_HTTP_SESSIONS: usize = 64;
const SESSION_IDLE_TTL: Duration = Duration::from_secs(30 * 60);
const MAX_HEADER_LINES: usize = 64;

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

    async fn get_or_create_session(
        &self,
        requested_id: Option<&str>,
    ) -> Result<(String, Arc<Mutex<TaskAuthorizationServer>>), String> {
        let now = Instant::now();
        let mut sessions = self.sessions.lock().await;
        sessions.retain(|_, slot| now.saturating_duration_since(slot.last_used) < SESSION_IDLE_TTL);

        if let Some(id) = requested_id
            && let Some(slot) = sessions.get_mut(id)
        {
            slot.last_used = now;
            return Ok((id.to_owned(), Arc::clone(&slot.server)));
        }

        if sessions.len() >= MAX_HTTP_SESSIONS
            && let Some(oldest_key) = sessions
                .iter()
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
        let session_id = requested_id
            .filter(|id| !id.trim().is_empty())
            .map(str::to_owned)
            .unwrap_or_else(|| Uuid::new_v4().to_string());
        let arc = Arc::new(Mutex::new(server));
        sessions.insert(
            session_id.clone(),
            SessionSlot {
                server: Arc::clone(&arc),
                last_used: now,
            },
        );
        Ok((session_id, arc))
    }

    async fn delete_session(&self, session_id: &str) {
        let removed = {
            let mut sessions = self.sessions.lock().await;
            sessions.remove(session_id)
        };
        if let Some(slot) = removed {
            let mut server = slot.server.lock().await;
            let _ = server.shutdown_tasks().await;
            let _ = server.workflows.stop_all();
            server.proposals.clear();
        }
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

    let mut content_length: usize = 0;
    let mut session_id: Option<String> = None;
    for _ in 0..MAX_HEADER_LINES {
        let mut line = String::new();
        let n = reader.read_line(&mut line).await?;
        if n == 0 || line == "\r\n" || line == "\n" {
            break;
        }
        if let Some((name, value)) = line.split_once(':') {
            let name_lower = name.trim().to_ascii_lowercase();
            let val = value.trim();
            if name_lower == "content-length" {
                content_length = val.parse::<usize>().unwrap_or(0);
            } else if name_lower == "mcp-session-id" && !val.is_empty() {
                session_id = Some(val.to_owned());
            }
        }
    }

    if content_length > dcc_cua_protocol::MAX_JSON_FRAME_BYTES {
        return write_http_response(
            &mut writer,
            "413 Payload Too Large",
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
            write_http_response(&mut writer, "200 OK", None, Some(&payload)).await
        }
        ("OPTIONS", "/mcp") => write_http_response(&mut writer, "204 No Content", None, None).await,
        ("DELETE", "/mcp") => {
            if let Some(ref sid) = session_id {
                state.delete_session(sid).await;
            }
            write_http_response(&mut writer, "204 No Content", None, None).await
        }
        ("POST", "/mcp") => {
            let decoded: Value = match serde_json::from_slice(&body) {
                Ok(v) => v,
                Err(_) => {
                    let err = rpc_error(Value::Null, -32700, "Parse error");
                    return write_http_response(&mut writer, "400 Bad Request", None, Some(&err))
                        .await;
                }
            };
            let (sid, server_arc) = match state.get_or_create_session(session_id.as_deref()).await {
                Ok(pair) => pair,
                Err(msg) => {
                    let err = rpc_error(Value::Null, -32603, &msg);
                    return write_http_response(
                        &mut writer,
                        "500 Internal Server Error",
                        None,
                        Some(&err),
                    )
                    .await;
                }
            };

            let mut server = server_arc.lock().await;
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
            drop(server);

            if responses.is_empty() {
                write_http_response(&mut writer, "202 Accepted", Some(&sid), None).await
            } else {
                let payload = if responses.len() == 1 {
                    responses.remove(0)
                } else {
                    Value::Array(responses)
                };
                write_http_response(&mut writer, "200 OK", Some(&sid), Some(&payload)).await
            }
        }
        _ => {
            write_http_response(
                &mut writer,
                "404 Not Found",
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
    header.push_str("\r\n");
    writer.write_all(header.as_bytes()).await?;
    if !body_bytes.is_empty() {
        writer.write_all(&body_bytes).await?;
    }
    writer.flush().await
}

#[cfg(test)]
mod tests;
