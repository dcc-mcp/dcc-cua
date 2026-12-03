//! Unified Chrome DevTools Protocol (CDP) semantic provider for Electron,
//! WebView2, CEF, AuroraView, and debuggable Chromium/Edge targets.
//!
//! Security boundary:
//! - Strictly loopback-only (`127.0.0.1`, `localhost`, `::1`).
//! - Password / sensitive controls are marked `sensitive: true` and never have
//!   their values read; typing into them is rejected with `trusted_human_required`.
//! - Snapshot refs are one-shot consumed on action, matching the browser
//!   extension semantic contract.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use base64::Engine;
use dcc_cua_core::{ComputerUseError, ComputerUseErrorCode, ComputerUseResult};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::time::timeout;
use url::Url;

const MAX_CDP_FRAME_BYTES: usize = 8 * 1024 * 1024;
const MAX_CDP_SNAPSHOT_NODES: usize = 500;
const MAX_NAME_CHARS: usize = 256;
const DEFAULT_CDP_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct CdpTarget {
    pub id: String,
    #[serde(rename = "type")]
    pub target_type: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub url: String,
    #[serde(rename = "webSocketDebuggerUrl", default)]
    pub ws_debugger_url: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct CdpSemanticRef {
    pub r#ref: String,
    pub role: String,
    pub name: String,
    pub backend_node_id: i64,
    pub actions: Vec<String>,
    pub sensitive: bool,
    pub disabled: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CdpSemanticSnapshot {
    pub snapshot_id: String,
    pub generation: u64,
    pub elapsed_ms: f64,
    pub complete: bool,
    pub webmcp_available: bool,
    pub refs: Vec<CdpSemanticRef>,
}

fn cdp_err(code: ComputerUseErrorCode, msg: impl Into<String>) -> ComputerUseError {
    ComputerUseError::new(code, msg.into())
}

fn ensure_loopback_host(host: &str) -> ComputerUseResult<()> {
    match host {
        "127.0.0.1" | "localhost" | "::1" | "[::1]" => Ok(()),
        _ => Err(cdp_err(
            ComputerUseErrorCode::BrowserRefused,
            format!("CDP endpoint host must be loopback, got '{host}'"),
        )),
    }
}

fn bounded_name(raw: &str) -> String {
    raw.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(MAX_NAME_CHARS)
        .collect()
}

/// Discover debuggable targets (`page`, `webview`, `iframe`) from a local
/// Electron, WebView2, CEF, or Chromium `--remote-debugging-port` endpoint.
pub async fn discover_targets(host: &str, port: u16) -> ComputerUseResult<Vec<CdpTarget>> {
    ensure_loopback_host(host)?;
    let connect_host = if host == "localhost" { "127.0.0.1" } else { host };
    let mut stream = timeout(
        DEFAULT_CDP_TIMEOUT,
        TcpStream::connect((connect_host, port)),
    )
    .await
    .map_err(|_| cdp_err(ComputerUseErrorCode::BackendUnavailable, "CDP discovery timed out"))?
    .map_err(|err| {
        cdp_err(
            ComputerUseErrorCode::BackendUnavailable,
            format!("failed to connect to CDP endpoint {connect_host}:{port}: {err}"),
        )
    })?;

    let req = format!(
        "GET /json/list HTTP/1.1\r\nHost: {host}:{port}\r\nConnection: close\r\n\r\n"
    );
    stream
        .write_all(req.as_bytes())
        .await
        .map_err(|err| cdp_err(ComputerUseErrorCode::BackendUnavailable, format!("CDP write failed: {err}")))?;

    // Read HTTP headers first, then read exact Content-Length bytes when present
    // so keep-alive CDP servers (Chrome/Electron/WebView2) return immediately.
    let mut raw = Vec::with_capacity(4096);
    let mut header_end = None;
    let mut chunk = [0u8; 2048];
    timeout(DEFAULT_CDP_TIMEOUT, async {
        while header_end.is_none() {
            let n = stream.read(&mut chunk).await?;
            if n == 0 {
                break;
            }
            raw.extend_from_slice(&chunk[..n]);
            if let Some(pos) = raw.windows(4).position(|w| w == b"\r\n\r\n") {
                header_end = Some(pos);
                break;
            }
            if raw.len() > 64 * 1024 {
                break;
            }
        }
        if let Some(end) = header_end {
            let headers_str = String::from_utf8_lossy(&raw[..end]);
            let content_len = headers_str.lines().find_map(|line| {
                let (k, v) = line.split_once(':')?;
                if k.trim().eq_ignore_ascii_case("content-length") {
                    v.trim().parse::<usize>().ok()
                } else {
                    None
                }
            });
            if let Some(expected) = content_len {
                let body_start = end + 4;
                while raw.len().saturating_sub(body_start) < expected {
                    let n = stream.read(&mut chunk).await?;
                    if n == 0 {
                        break;
                    }
                    raw.extend_from_slice(&chunk[..n]);
                }
            } else {
                stream.read_to_end(&mut raw).await?;
            }
        }
        Ok::<_, std::io::Error>(())
    })
    .await
    .map_err(|_| cdp_err(ComputerUseErrorCode::BackendUnavailable, "CDP discovery read timed out"))?
    .map_err(|err| cdp_err(ComputerUseErrorCode::BackendUnavailable, format!("CDP read failed: {err}")))?;

    let header_end = header_end
        .ok_or_else(|| cdp_err(ComputerUseErrorCode::BackendUnavailable, "malformed HTTP response from CDP"))?;
    let body = &raw[header_end + 4..];
    let targets: Vec<CdpTarget> = serde_json::from_slice(body).map_err(|err| {
        cdp_err(
            ComputerUseErrorCode::BackendUnavailable,
            format!("failed to parse CDP /json/list payload: {err}"),
        )
    })?;
    Ok(targets
        .into_iter()
        .filter(|t| {
            matches!(t.target_type.as_str(), "page" | "webview" | "iframe")
                && t.ws_debugger_url.is_some()
        })
        .collect())
}

/// Minimal async RFC 6455 loopback WebSocket client for CDP JSON-RPC.
pub struct CdpClient {
    stream: TcpStream,
    next_id: u64,
    mask_seed: u64,
}

impl CdpClient {
    pub async fn connect(ws_url: &str) -> ComputerUseResult<Self> {
        let parsed = Url::parse(ws_url).map_err(|err| {
            cdp_err(
                ComputerUseErrorCode::InvalidAction,
                format!("invalid CDP websocket URL: {err}"),
            )
        })?;
        if parsed.scheme() != "ws" {
            return Err(cdp_err(
                ComputerUseErrorCode::BrowserRefused,
                "only local ws:// CDP URLs are supported",
            ));
        }
        let host = parsed.host_str().ok_or_else(|| {
            cdp_err(ComputerUseErrorCode::InvalidAction, "CDP URL missing host")
        })?;
        ensure_loopback_host(host)?;
        let port = parsed.port().unwrap_or(80);
        let path = match parsed.query() {
            Some(q) => format!("{}?{q}", parsed.path()),
            None => parsed.path().to_string(),
        };

        let connect_host = if host == "localhost" { "127.0.0.1" } else { host };
        let mut stream = timeout(
            DEFAULT_CDP_TIMEOUT,
            TcpStream::connect((connect_host, port)),
        )
        .await
        .map_err(|_| cdp_err(ComputerUseErrorCode::BackendUnavailable, "CDP websocket connect timed out"))?
        .map_err(|err| {
            cdp_err(
                ComputerUseErrorCode::BackendUnavailable,
                format!("CDP websocket connect failed: {err}"),
            )
        })?;

        let key_bytes: [u8; 16] = [
            0x64, 0x63, 0x63, 0x2d, 0x63, 0x75, 0x61, 0x2d, 0x63, 0x64, 0x70, 0x2d, 0x76, 0x31,
            0x21, 0x2a,
        ];
        let ws_key = base64::engine::general_purpose::STANDARD.encode(key_bytes);
        let handshake = format!(
            "GET {path} HTTP/1.1\r\n\
             Host: {host}:{port}\r\n\
             Upgrade: websocket\r\n\
             Connection: Upgrade\r\n\
             Sec-WebSocket-Key: {ws_key}\r\n\
             Sec-WebSocket-Version: 13\r\n\r\n"
        );
        stream.write_all(handshake.as_bytes()).await.map_err(|err| {
            cdp_err(
                ComputerUseErrorCode::BackendUnavailable,
                format!("CDP handshake write failed: {err}"),
            )
        })?;

        let mut resp = Vec::with_capacity(512);
        let mut byte = [0u8; 1];
        timeout(DEFAULT_CDP_TIMEOUT, async {
            while resp.len() < 4096 {
                stream.read_exact(&mut byte).await?;
                resp.push(byte[0]);
                if resp.ends_with(b"\r\n\r\n") {
                    break;
                }
            }
            Ok::<_, std::io::Error>(())
        })
        .await
        .map_err(|_| cdp_err(ComputerUseErrorCode::BackendUnavailable, "CDP handshake timed out"))?
        .map_err(|err| {
            cdp_err(
                ComputerUseErrorCode::BackendUnavailable,
                format!("CDP handshake read failed: {err}"),
            )
        })?;

        let header = String::from_utf8_lossy(&resp);
        if !header.starts_with("HTTP/1.1 101") {
            return Err(cdp_err(
                ComputerUseErrorCode::BackendUnavailable,
                format!("CDP websocket upgrade rejected: {}", header.lines().next().unwrap_or("")),
            ));
        }

        Ok(Self {
            stream,
            next_id: 1,
            mask_seed: 0x9e37_79b9_7f4a_7c15,
        })
    }

    fn next_mask(&mut self) -> [u8; 4] {
        self.mask_seed = self
            .mask_seed
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        (self.mask_seed as u32).to_be_bytes()
    }

    async fn write_frame(&mut self, opcode: u8, payload: &[u8]) -> ComputerUseResult<()> {
        let mask = self.next_mask();
        let mut frame = Vec::with_capacity(payload.len() + 14);
        frame.push(0x80 | (opcode & 0x0f));
        let len = payload.len();
        if len < 126 {
            frame.push(0x80 | (len as u8));
        } else if len <= u16::MAX as usize {
            frame.push(0x80 | 126);
            frame.extend_from_slice(&(len as u16).to_be_bytes());
        } else {
            frame.push(0x80 | 127);
            frame.extend_from_slice(&(len as u64).to_be_bytes());
        }
        frame.extend_from_slice(&mask);
        for (idx, b) in payload.iter().enumerate() {
            frame.push(b ^ mask[idx & 3]);
        }
        self.stream.write_all(&frame).await.map_err(|err| {
            cdp_err(
                ComputerUseErrorCode::BackendUnavailable,
                format!("CDP frame write failed: {err}"),
            )
        })
    }

    async fn read_text_message(&mut self) -> ComputerUseResult<String> {
        let mut message = Vec::new();
        loop {
            let mut hdr = [0u8; 2];
            self.stream.read_exact(&mut hdr).await.map_err(|err| {
                cdp_err(
                    ComputerUseErrorCode::BackendUnavailable,
                    format!("CDP frame header read failed: {err}"),
                )
            })?;
            let fin = (hdr[0] & 0x80) != 0;
            let opcode = hdr[0] & 0x0f;
            let masked = (hdr[1] & 0x80) != 0;
            let mut len = (hdr[1] & 0x7f) as usize;
            if len == 126 {
                let mut ext = [0u8; 2];
                self.stream.read_exact(&mut ext).await.map_err(|err| {
                    cdp_err(ComputerUseErrorCode::BackendUnavailable, format!("CDP read error: {err}"))
                })?;
                len = u16::from_be_bytes(ext) as usize;
            } else if len == 127 {
                let mut ext = [0u8; 8];
                self.stream.read_exact(&mut ext).await.map_err(|err| {
                    cdp_err(ComputerUseErrorCode::BackendUnavailable, format!("CDP read error: {err}"))
                })?;
                len = u64::from_be_bytes(ext) as usize;
            }
            if len > MAX_CDP_FRAME_BYTES || message.len() + len > MAX_CDP_FRAME_BYTES {
                return Err(cdp_err(
                    ComputerUseErrorCode::BackendUnavailable,
                    "CDP frame exceeds maximum allowed size",
                ));
            }
            let mut mask = [0u8; 4];
            if masked {
                self.stream.read_exact(&mut mask).await.map_err(|err| {
                    cdp_err(ComputerUseErrorCode::BackendUnavailable, format!("CDP read error: {err}"))
                })?;
            }
            let mut payload = vec![0u8; len];
            if len > 0 {
                self.stream.read_exact(&mut payload).await.map_err(|err| {
                    cdp_err(ComputerUseErrorCode::BackendUnavailable, format!("CDP read error: {err}"))
                })?;
            }
            if masked {
                for (i, b) in payload.iter_mut().enumerate() {
                    *b ^= mask[i & 3];
                }
            }
            match opcode {
                0x8 => {
                    return Err(cdp_err(
                        ComputerUseErrorCode::BackendUnavailable,
                        "CDP websocket closed by target",
                    ));
                }
                0x9 => {
                    // Respond to Ping with Pong.
                    self.write_frame(0xA, &payload).await?;
                }
                0xA => {}
                0x1 | 0x0 => {
                    message.extend_from_slice(&payload);
                    if fin {
                        return String::from_utf8(message).map_err(|err| {
                            cdp_err(
                                ComputerUseErrorCode::BackendUnavailable,
                                format!("CDP text frame invalid UTF-8: {err}"),
                            )
                        });
                    }
                }
                _ => {}
            }
        }
    }

    pub async fn send_command(&mut self, method: &str, params: Value) -> ComputerUseResult<Value> {
        let id = self.next_id;
        self.next_id += 1;
        let payload = serde_json::to_vec(&json!({
            "id": id,
            "method": method,
            "params": params,
        }))
        .map_err(|err| cdp_err(ComputerUseErrorCode::InvalidAction, err.to_string()))?;

        self.write_frame(0x1, &payload).await?;

        timeout(DEFAULT_CDP_TIMEOUT, async {
            loop {
                let text = self.read_text_message().await?;
                let msg: Value = serde_json::from_str(&text).map_err(|err| {
                    cdp_err(
                        ComputerUseErrorCode::BackendUnavailable,
                        format!("invalid CDP JSON response: {err}"),
                    )
                })?;
                if msg.get("id").and_then(Value::as_u64) == Some(id) {
                    if let Some(err) = msg.get("error") {
                        let emsg = err
                            .get("message")
                            .and_then(Value::as_str)
                            .unwrap_or("CDP command failed");
                        return Err(cdp_err(
                            ComputerUseErrorCode::BackendUnavailable,
                            format!("CDP {method} failed: {emsg}"),
                        ));
                    }
                    return Ok(msg.get("result").cloned().unwrap_or(Value::Null));
                }
            }
        })
        .await
        .map_err(|_| {
            cdp_err(
                ComputerUseErrorCode::BackendUnavailable,
                format!("CDP command {method} timed out"),
            )
        })?
    }
}

/// High-level semantic provider over CDP for Electron, WebView2, CEF, and Chromium.
pub struct CdpSemanticProvider {
    client: CdpClient,
    generation: u64,
    snapshot_id: Option<String>,
    refs: HashMap<String, CdpSemanticRef>,
}

impl CdpSemanticProvider {
    pub async fn connect(ws_url: &str) -> ComputerUseResult<Self> {
        let mut client = CdpClient::connect(ws_url).await?;
        let _ = client.send_command("Accessibility.enable", json!({})).await;
        let _ = client.send_command("DOM.enable", json!({})).await;
        Ok(Self {
            client,
            generation: 0,
            snapshot_id: None,
            refs: HashMap::new(),
        })
    }

    pub async fn probe_webmcp(&mut self) -> bool {
        let res = self
            .client
            .send_command(
                "Runtime.evaluate",
                json!({
                    "expression": "Boolean((typeof document !== 'undefined' && document.modelContext) || (typeof navigator !== 'undefined' && navigator.modelContext))",
                    "returnByValue": true
                }),
            )
            .await;
        res.ok()
            .and_then(|v| v.pointer("/result/value").and_then(Value::as_bool))
            .unwrap_or(false)
    }

    pub async fn snapshot(&mut self, max_nodes: usize) -> ComputerUseResult<CdpSemanticSnapshot> {
        let started = Instant::now();
        let limit = max_nodes.clamp(1, MAX_CDP_SNAPSHOT_NODES);
        let webmcp_available = self.probe_webmcp().await;
        let ax_tree = self
            .client
            .send_command("Accessibility.getFullAXTree", json!({}))
            .await?;

        self.generation += 1;
        let snap_id = format!("cdp-{}-{}", self.generation, started.elapsed().as_nanos());
        self.refs.clear();

        let nodes = ax_tree
            .get("nodes")
            .and_then(Value::as_array)
            .map(Vec::as_slice)
            .unwrap_or(&[]);

        let (refs, complete) = extract_semantic_refs(nodes, self.generation, limit);
        for item in &refs {
            self.refs.insert(item.r#ref.clone(), item.clone());
        }
        self.snapshot_id = Some(snap_id.clone());

        Ok(CdpSemanticSnapshot {
            snapshot_id: snap_id,
            generation: self.generation,
            elapsed_ms: (started.elapsed().as_secs_f64() * 1000.0 * 100.0).round() / 100.0,
            complete,
            webmcp_available,
            refs,
        })
    }

    fn consume_ref(&mut self, snapshot_id: &str, ref_id: &str, action: &str) -> ComputerUseResult<CdpSemanticRef> {
        if self.snapshot_id.as_deref() != Some(snapshot_id) {
            return Err(cdp_err(
                ComputerUseErrorCode::StaleObservation,
                "CDP snapshot_id is no longer current",
            ));
        }
        let entry = self.refs.get(ref_id).cloned().ok_or_else(|| {
            cdp_err(
                ComputerUseErrorCode::StaleObservation,
                "CDP semantic ref is unknown or expired",
            )
        })?;
        if entry.disabled || !entry.actions.iter().any(|a| a == action) {
            return Err(cdp_err(
                ComputerUseErrorCode::StaleObservation,
                format!("CDP semantic ref does not allow action '{action}'"),
            ));
        }
        self.refs.clear();
        self.snapshot_id = None;
        Ok(entry)
    }

    pub async fn click(&mut self, snapshot_id: &str, ref_id: &str) -> ComputerUseResult<Value> {
        let entry = self.consume_ref(snapshot_id, ref_id, "click")?;
        let _ = self
            .client
            .send_command(
                "DOM.scrollIntoViewIfNeeded",
                json!({ "backendNodeId": entry.backend_node_id }),
            )
            .await;
        let box_model = self
            .client
            .send_command(
                "DOM.getBoxModel",
                json!({ "backendNodeId": entry.backend_node_id }),
            )
            .await?;
        let content = box_model
            .pointer("/model/content")
            .and_then(Value::as_array)
            .filter(|quad| quad.len() >= 8)
            .ok_or_else(|| {
                cdp_err(
                    ComputerUseErrorCode::StaleObservation,
                    "target node has no visible box model",
                )
            })?;
        let x = (content[0].as_f64().unwrap_or(0.0) + content[4].as_f64().unwrap_or(0.0)) / 2.0;
        let y = (content[1].as_f64().unwrap_or(0.0) + content[5].as_f64().unwrap_or(0.0)) / 2.0;

        for event_type in ["mouseMoved", "mousePressed", "mouseReleased"] {
            let mut params = json!({
                "type": event_type,
                "x": x,
                "y": y,
                "button": "left",
            });
            if event_type != "mouseMoved" {
                params["clickCount"] = json!(1);
            }
            self.client
                .send_command("Input.dispatchMouseEvent", params)
                .await?;
        }
        Ok(json!({
            "action_attempted": true,
            "is_trusted": true,
            "physical_input_sent": false,
            "x": x,
            "y": y,
        }))
    }

    pub async fn type_text(
        &mut self,
        snapshot_id: &str,
        ref_id: &str,
        text: &str,
    ) -> ComputerUseResult<Value> {
        let entry = self.consume_ref(snapshot_id, ref_id, "type")?;
        if entry.sensitive {
            return Err(cdp_err(
                ComputerUseErrorCode::BrowserRefused,
                "trusted_human_required: password fields remain a trusted human boundary",
            ));
        }
        self.client
            .send_command("DOM.focus", json!({ "backendNodeId": entry.backend_node_id }))
            .await?;
        self.client
            .send_command("Input.insertText", json!({ "text": text }))
            .await?;
        Ok(json!({
            "action_attempted": true,
            "is_trusted": true,
            "physical_input_sent": false,
        }))
    }

    pub async fn evaluate_string(&mut self, expression: &str) -> ComputerUseResult<String> {
        let res = self
            .client
            .send_command(
                "Runtime.evaluate",
                json!({ "expression": expression, "returnByValue": true }),
            )
            .await?;
        Ok(res
            .pointer("/result/value")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string())
    }
}

pub fn extract_semantic_refs(
    nodes: &[Value],
    generation: u64,
    max_nodes: usize,
) -> (Vec<CdpSemanticRef>, bool) {
    let mut refs = Vec::new();
    let mut complete = true;

    for node in nodes {
        if node.get("ignored").and_then(Value::as_bool).unwrap_or(false) {
            continue;
        }
        let Some(backend_node_id) = node.get("backendDOMNodeId").and_then(Value::as_i64) else {
            continue;
        };
        let raw_role = node
            .pointer("/role/value")
            .and_then(Value::as_str)
            .unwrap_or("");
        let (role, actions) = match raw_role {
            "button" | "link" | "menuitem" | "tab" | "option" | "checkbox" | "radio" | "switch"
            | "treeitem" => (raw_role, vec!["click".to_string()]),
            "textbox" | "searchbox" => (raw_role, vec!["type".to_string(), "click".to_string()]),
            "combobox" => ("combobox", vec!["click".to_string(), "type".to_string()]),
            _ => continue,
        };

        let mut disabled = false;
        let mut sensitive = false;
        if let Some(props) = node.get("properties").and_then(Value::as_array) {
            for prop in props {
                let pname = prop.get("name").and_then(Value::as_str).unwrap_or("");
                let pval = prop.pointer("/value/value");
                if pname == "disabled" && pval.and_then(Value::as_bool) == Some(true) {
                    disabled = true;
                }
                if pname == "hidden" && pval.and_then(Value::as_bool) == Some(true) {
                    disabled = true;
                }
                if pname == "protected" && pval.and_then(Value::as_bool) == Some(true) {
                    sensitive = true;
                }
            }
        }
        if disabled {
            continue;
        }

        if refs.len() >= max_nodes {
            complete = false;
            break;
        }

        // Security: never fall back to `node.value` (which holds user input).
        let name = bounded_name(
            node.pointer("/name/value")
                .and_then(Value::as_str)
                .unwrap_or(""),
        );
        if name.to_ascii_lowercase().contains("password") && role == "textbox" {
            sensitive = true;
        }

        let ref_id = format!("c{generation}:{}", refs.len() + 1);
        refs.push(CdpSemanticRef {
            r#ref: ref_id,
            role: role.to_string(),
            name,
            backend_node_id,
            actions,
            sensitive,
            disabled: false,
        });
    }

    (refs, complete)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extract_semantic_refs_prunes_ignored_and_protects_passwords() {
        let nodes = vec![
            json!({ "ignored": true, "backendDOMNodeId": 1, "role": { "value": "button" }, "name": { "value": "Hidden" } }),
            json!({
                "ignored": false,
                "backendDOMNodeId": 10,
                "role": { "value": "button" },
                "name": { "value": "  Run   Build  " }
            }),
            json!({
                "ignored": false,
                "backendDOMNodeId": 11,
                "role": { "value": "textbox" },
                "name": { "value": "Account Secret" },
                "value": { "value": "do-not-expose" },
                "properties": [{ "name": "protected", "value": { "value": true } }]
            }),
            json!({
                "ignored": false,
                "backendDOMNodeId": 12,
                "role": { "value": "button" },
                "name": { "value": "Disabled" },
                "properties": [{ "name": "disabled", "value": { "value": true } }]
            }),
        ];

        let (refs, complete) = extract_semantic_refs(&nodes, 1, 10);
        assert!(complete);
        assert_eq!(refs.len(), 2);
        assert_eq!(refs[0].name, "Run Build");
        assert_eq!(refs[0].r#ref, "c1:1");
        assert!(!refs[0].sensitive);
        assert_eq!(refs[1].name, "Account Secret");
        assert!(refs[1].sensitive);
    }

    #[tokio::test]
    async fn discover_targets_rejects_non_loopback_hosts() {
        let err = discover_targets("192.168.1.10", 9222).await.unwrap_err();
        assert_eq!(err.code, ComputerUseErrorCode::BrowserRefused);
    }

    #[tokio::test]
    async fn live_headless_chromium_cdp_snapshot_click_and_type() {
        let chrome_candidates = [
            r"C:\Program Files\Google\Chrome\Application\chrome.exe",
            r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe",
        ];
        let Some(browser_bin) = chrome_candidates
            .iter()
            .find(|p| std::path::Path::new(p).exists())
        else {
            return;
        };

        // Pick an ephemeral port by binding and releasing a loopback socket.
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind ephemeral port");
        let port = listener.local_addr().expect("local addr").port();
        drop(listener);

        let user_data = tempfile::tempdir().expect("temp profile dir");
        let html = r#"data:text/html,<title>CDP Live Test</title>
            <button id='go' onclick="document.getElementById('out').textContent='CLICKED'">Launch</button>
            <input id='scene' aria-label='Scene Path' />
            <input id='pwd' type='password' aria-label='API Password' />
            <div id='out'>IDLE</div>"#;

        let mut child = std::process::Command::new(browser_bin)
            .arg("--headless=new")
            .arg("--disable-gpu")
            .arg("--no-first-run")
            .arg("--no-default-browser-check")
            .arg("--remote-debugging-address=127.0.0.1")
            .arg(format!("--remote-debugging-port={port}"))
            .arg(format!("--user-data-dir={}", user_data.path().display()))
            .arg(html)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .expect("launch headless browser");

        let mut targets = Vec::new();
        for _ in 0..40 {
            if let Ok(found) = discover_targets("127.0.0.1", port).await {
                if !found.is_empty() {
                    targets = found;
                    break;
                }
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }

        let result = async {
            assert!(!targets.is_empty(), "expected at least one CDP page target");
            let ws_url = targets[0]
                .ws_debugger_url
                .as_deref()
                .expect("wsDebuggerUrl");
            let mut provider = CdpSemanticProvider::connect(ws_url).await?;

            // Wait briefly for data: URL DOM to finish loading
            let mut snap = provider.snapshot(100).await?;
            for _ in 0..10 {
                if snap.refs.len() >= 3 {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(100)).await;
                snap = provider.snapshot(100).await?;
            }

            let btn = snap
                .refs
                .iter()
                .find(|r| r.role == "button" && r.name == "Launch")
                .expect("Launch button ref");
            let click_res = provider.click(&snap.snapshot_id, &btn.r#ref).await?;
            assert_eq!(click_res["is_trusted"], json!(true));
            let out = provider
                .evaluate_string("document.getElementById('out').textContent")
                .await?;
            assert_eq!(out, "CLICKED");

            // Fresh snapshot for typing into normal input
            let snap2 = provider.snapshot(100).await?;
            let scene = snap2
                .refs
                .iter()
                .find(|r| r.name == "Scene Path")
                .expect("Scene Path textbox");
            provider
                .type_text(&snap2.snapshot_id, &scene.r#ref, "shot_020.usd")
                .await?;
            let val = provider
                .evaluate_string("document.getElementById('scene').value")
                .await?;
            assert_eq!(val, "shot_020.usd");

            // Fresh snapshot: password input must be blocked
            let snap3 = provider.snapshot(100).await?;
            let pwd = snap3
                .refs
                .iter()
                .find(|r| r.name == "API Password")
                .expect("API Password textbox");
            assert!(pwd.sensitive);
            let pwd_err = provider
                .type_text(&snap3.snapshot_id, &pwd.r#ref, "secret")
                .await
                .unwrap_err();
            assert_eq!(pwd_err.code, ComputerUseErrorCode::BrowserRefused);

            Ok::<(), ComputerUseError>(())
        }
        .await;

        let _ = child.kill();
        let _ = child.wait();
        result.expect("live CDP E2E test should pass");
    }
}
