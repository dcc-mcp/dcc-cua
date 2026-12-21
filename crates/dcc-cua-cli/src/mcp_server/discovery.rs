//! MCP protocol version negotiation and `server/discover` metadata.

use serde_json::{Value, json};

const SERVER_NAME: &str = "dcc-cua-task-automation";

/// Supported MCP protocol revisions ordered newest-first for negotiation.
pub(crate) const SUPPORTED_PROTOCOL_VERSIONS: &[&str] = &[
    "2026-07-28",
    "2025-11-25",
    "2025-06-18",
    "2025-03-26",
    "2024-11-05",
];
pub(crate) const LATEST_PROTOCOL_VERSION: &str = SUPPORTED_PROTOCOL_VERSIONS[0];

pub(crate) fn find_supported_protocol_version(version: &str) -> Option<&'static str> {
    SUPPORTED_PROTOCOL_VERSIONS
        .iter()
        .copied()
        .find(|supported| *supported == version)
}

pub(crate) fn negotiate_protocol_version(requested: Option<&str>) -> &'static str {
    requested
        .and_then(find_supported_protocol_version)
        .unwrap_or(LATEST_PROTOCOL_VERSION)
}

/// Whether a negotiated version requires the 2026-07-28 result contract
/// (including the mandatory `resultType` discriminator on every result).
fn is_modern_protocol_version(version: Option<&str>) -> bool {
    version == Some(LATEST_PROTOCOL_VERSION)
}

/// Add the mandatory `resultType` discriminator for modern (2026-07-28)
/// results. Legacy results keep their original shape for backward
/// compatibility. The caller supplies the negotiated version.
pub(crate) fn with_result_type(result: Value, negotiated_version: Option<&str>) -> Value {
    if !is_modern_protocol_version(negotiated_version) {
        return result;
    }
    match result {
        Value::Object(mut map) => {
            map.entry("resultType".to_owned())
                .or_insert_with(|| Value::String("complete".to_owned()));
            Value::Object(map)
        }
        other => other,
    }
}

pub(super) fn server_discover_result() -> Value {
    let info = server_info();
    json!({
        "resultType": "complete",
        "supportedVersions": SUPPORTED_PROTOCOL_VERSIONS,
        "supportedProtocolVersions": SUPPORTED_PROTOCOL_VERSIONS,
        "capabilities": server_capabilities(),
        "serverInfo": info.clone(),
        "instructions": mcp_instructions(),
        "ttlMs": 0,
        "cacheScope": "private",
        "_meta": {
            "io.modelcontextprotocol/serverInfo": info
        }
    })
}

pub(super) fn server_capabilities() -> Value {
    json!({
        "tools": {"listChanged": false},
        "resources": {"subscribe": false, "listChanged": false}
    })
}

pub(super) fn server_info() -> Value {
    json!({
        "name": SERVER_NAME,
        "title": "DCC-CUA task automation",
        "version": env!("CARGO_PKG_VERSION"),
        "description": "Start and operate exact bounded DCC-CUA tasks through the connected Agent Host."
    })
}

pub(super) fn mcp_instructions() -> String {
    let mut instructions = "Call start_task once with the exact target and bounded task scope. The connected Agent Host owns user authorization; DCC-CUA does not show a second confirmation card. Reuse the user's existing task authorization when it covers the target, origins and actions; a bounded runtime lease is not a request for another user approval. Browser preparation and a fresh task lease may be obtained automatically within that authorization. Ask for missing factual information rather than repeating permission questions. Honor Escape and revoked grants, and never blindly replay an action with unknown completion. Report provider/runtime/PID/HWND before the first observation or input, then use dcc_cua_task_call and verify every mutation.".to_owned();
    instructions.push_str(" For repeated read-decide-act work, prefer one bounded local program and set start_task.decision_mode=program. If unsuitable, declare the actual fallback reason. This hint never grants access. On Windows an exact-window writer may wait for another connection. Do not poll or resubmit. After admission use fresh evidence. Release with stop_task promptly. Use history for local aggregates.");
    instructions.push_str(" After publicly reporting a new interactive DCC task binding on launch or reconnect, call prepare_workspace on that task before the first edit. Inspection-only tasks proceed directly to their authorized readback.");
    if let Some(notice) = crate::update_notice::mcp_notice() {
        instructions.push_str("\n\n");
        instructions.push_str(&notice);
    }
    instructions
}
