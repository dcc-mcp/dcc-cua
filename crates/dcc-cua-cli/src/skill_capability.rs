//! Typed capability-degradation responses for stateful DCC-MCP skills.
//!
//! A standalone dcc-cua instance is an exact-window control plane. It does not
//! host a persistent Python in-process executor, so it cannot satisfy a
//! `load_skill` request for a stateful skill such as `ui-control`. Historically
//! such failures surfaced as a bare text error that downstream classifiers
//! could only match by substring, which mislabelled the outcome as an
//! idempotent "already loaded" skill lifecycle result.
//!
//! This module emits one machine-readable reason code and an actionable next
//! hop instead. The payload deliberately uses the `error.kind` field that
//! gateway skill-lifecycle handlers read first, and it reports `loaded: false`
//! with an empty tool list so no caller can mistake it for a successful load.

use dcc_cua_core::SKILL_EXECUTOR_DEGRADATION;
use serde_json::{Value, json};

/// Skill-lifecycle tool names that a standalone instance cannot honour because
/// they require the persistent in-process executor of a stateful DCC skill.
const STATEFUL_SKILL_TOOLS: &[&str] = &[
    "load_skill",
    "unload_skill",
    "activate_tool_group",
    "deactivate_tool_group",
];

/// Return the typed degradation payload when `name` targets a stateful skill
/// capability that this standalone instance cannot host.
///
/// Only a closed, known set of tool names is recognised. Every other name is
/// left to the ordinary MCP tool dispatcher so unrelated tools keep their
/// existing behaviour.
pub(crate) fn degraded_payload_for_tool(name: &str, arguments: &Value) -> Option<Value> {
    let stateful = STATEFUL_SKILL_TOOLS.contains(&name) || name.starts_with("ui_control__");
    if !stateful {
        return None;
    }
    let requested = arguments
        .get("skill_name")
        .and_then(Value::as_str)
        .or_else(|| arguments.get("skill").and_then(Value::as_str))
        .filter(|value| !value.trim().is_empty())
        .unwrap_or("ui-control")
        .to_owned();
    Some(degraded_payload(&requested))
}

/// Build the deterministic degradation payload for one requested skill.
pub(crate) fn degraded_payload(skill_name: &str) -> Value {
    let reason = SKILL_EXECUTOR_DEGRADATION;
    json!({
        "ok": false,
        "success": false,
        "loaded": false,
        "skill_name": skill_name,
        "registered_tools": [],
        "tool_count": 0,
        "degraded": true,
        "error": {
            "kind": reason.value,
            "reason_code": reason.value,
            "code": reason.value,
            "message": "This standalone dcc-cua instance cannot host stateful UI skills because no persistent in-process executor is set. Do not treat the skill as loaded: loaded is false and no tools were registered.",
            "retryable": false,
            "permanent_for_instance": true,
            "meaning": reason.meaning,
            "next_hop": reason.next_hop,
            "recommended_next_action": reason.next_hop,
        }
    })
}

#[cfg(test)]
mod tests;
