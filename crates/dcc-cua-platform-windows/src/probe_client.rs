//! Unified Windows Named Pipe client for in-process DCC semantic probes:
//! - Qt probe (`\\.\pipe\dcc-cua-qt-<pid>`, schema `dcc-cua.qt-probe.v1`)
//! - Unreal Engine Slate/Editor probe (`\\.\pipe\dcc-cua-ue-<pid>`, schema `dcc-cua.ue-probe.v1`)
//!
//! Discovers live UE probe receipts in `%LOCALAPPDATA%\dcc-cua\ue-probes\ue-<pid>.json`
//! and performs bounded JSONL RPC calls without touching OS UIA or stealing focus.

use std::fs::{File, OpenOptions};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

pub const QT_PROBE_SCHEMA: &str = "dcc-cua.qt-probe.v1";
pub const UE_PROBE_SCHEMA: &str = "dcc-cua.ue-probe.v1";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProbeReceipt {
    pub schema: String,
    pub pid: u32,
    pub pipe_name: String,
    pub token: String,
    #[serde(default)]
    pub engine_version: Option<String>,
}

/// Discover a live Unreal Engine CUA probe receipt for the given PID from
/// `%LOCALAPPDATA%\dcc-cua\ue-probes\ue-<pid>.json`.
pub fn discover_ue_probe_receipt(pid: u32) -> Option<ProbeReceipt> {
    let local_app_data = std::env::var_os("LOCALAPPDATA")?;
    let path = PathBuf::from(local_app_data)
        .join("dcc-cua")
        .join("ue-probes")
        .join(format!("ue-{pid}.json"));
    read_probe_receipt(&path)
}

pub fn read_probe_receipt(path: &Path) -> Option<ProbeReceipt> {
    let raw = std::fs::read_to_string(path).ok()?;
    let receipt: ProbeReceipt = serde_json::from_str(&raw).ok()?;
    if receipt.pipe_name.starts_with(r"\\.\pipe\") && !receipt.token.is_empty() {
        Some(receipt)
    } else {
        None
    }
}

/// Synchronous Named Pipe JSONL client shared by Qt and Unreal in-process probes.
#[derive(Clone, Debug)]
pub struct InProcessProbeClient {
    schema: String,
    pipe_name: String,
    token: String,
}

impl InProcessProbeClient {
    pub fn from_receipt(receipt: &ProbeReceipt) -> Result<Self, String> {
        Self::new(
            receipt.schema.clone(),
            receipt.pipe_name.clone(),
            receipt.token.clone(),
        )
    }

    pub fn new(schema: String, pipe_name: String, token: String) -> Result<Self, String> {
        if !pipe_name.starts_with(r"\\.\pipe\") {
            return Err(format!("refusing non-local pipe path: {pipe_name}"));
        }
        if token.is_empty() {
            return Err("probe session token must not be empty".to_string());
        }
        Ok(Self {
            schema,
            pipe_name,
            token,
        })
    }

    pub fn pipe_name(&self) -> &str {
        &self.pipe_name
    }

    pub fn call(&self, method: &str, mut params: Value) -> Result<Value, String> {
        let obj = params
            .as_object_mut()
            .ok_or_else(|| "probe params must be a JSON object".to_string())?;
        obj.insert("schema".to_string(), json!(self.schema));
        obj.insert("token".to_string(), json!(self.token));
        obj.insert("method".to_string(), json!(method));

        let mut line = serde_json::to_string(&params).map_err(|e| e.to_string())?;
        line.push('\n');

        let mut pipe: File = OpenOptions::new()
            .read(true)
            .write(true)
            .open(&self.pipe_name)
            .map_err(|e| format!("failed to open probe pipe '{}': {e}", self.pipe_name))?;

        pipe.write_all(line.as_bytes())
            .map_err(|e| format!("failed writing probe request: {e}"))?;
        pipe.flush()
            .map_err(|e| format!("failed flushing probe request: {e}"))?;

        let mut reader = BufReader::new(pipe);
        let mut response_line = String::new();
        let bytes = reader
            .read_line(&mut response_line)
            .map_err(|e| format!("failed reading probe response: {e}"))?;
        if bytes == 0 {
            return Err("probe closed pipe without sending a response".to_string());
        }

        let resp: Value = serde_json::from_str(response_line.trim_end())
            .map_err(|e| format!("invalid JSON from probe: {e}"))?;
        if resp.get("ok").and_then(Value::as_bool) == Some(true) {
            Ok(resp.get("result").cloned().unwrap_or(Value::Null))
        } else {
            let code = resp
                .pointer("/error/code")
                .and_then(Value::as_str)
                .unwrap_or("probe_error");
            let msg = resp
                .pointer("/error/message")
                .and_then(Value::as_str)
                .unwrap_or("unknown probe failure");
            Err(format!("{code}: {msg}"))
        }
    }

    pub fn ping(&self) -> Result<Value, String> {
        self.call("ping", json!({}))
    }

    pub fn snapshot(&self, max_nodes: usize) -> Result<Value, String> {
        self.call("snapshot", json!({ "max_nodes": max_nodes }))
    }

    pub fn click(&self, snapshot_id: &str, ref_id: &str) -> Result<Value, String> {
        self.call(
            "click",
            json!({ "snapshot_id": snapshot_id, "ref": ref_id }),
        )
    }

    pub fn type_text(&self, snapshot_id: &str, ref_id: &str, text: &str) -> Result<Value, String> {
        self.call(
            "type",
            json!({
                "snapshot_id": snapshot_id,
                "ref": ref_id,
                "text": text,
                "replace": true
            }),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_non_local_pipe_paths() {
        let err = InProcessProbeClient::new(
            UE_PROBE_SCHEMA.to_string(),
            r"\\192.168.1.5\pipe\dcc-cua-ue-1".to_string(),
            "tok".to_string(),
        )
        .unwrap_err();
        assert!(err.contains("non-local pipe"));
    }

    #[test]
    fn parses_valid_receipt_file() {
        let dir = std::env::temp_dir().join("dcc_cua_probe_receipt_test");
        let _ = std::fs::create_dir_all(&dir);
        let file = dir.join("ue-42.json");
        std::fs::write(
            &file,
            r#"{"schema":"dcc-cua.ue-probe.v1","pid":42,"pipe_name":"\\\\.\\pipe\\dcc-cua-ue-42","token":"abc123","engine_version":"4.18.3"}"#,
        )
        .unwrap();
        let parsed = read_probe_receipt(&file).expect("valid receipt");
        assert_eq!(parsed.pid, 42);
        assert_eq!(parsed.engine_version.as_deref(), Some("4.18.3"));
        let _ = std::fs::remove_file(&file);
    }
}
