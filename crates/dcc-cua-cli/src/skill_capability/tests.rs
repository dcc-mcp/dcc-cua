use super::*;
use dcc_cua_core::{SKILL_CAPABILITY_DEGRADATIONS, SKILL_EXECUTOR_DEGRADATION};
use rstest::rstest;
use serde_json::json;

#[rstest]
fn degradation_reason_is_distinct_from_skill_already_loaded() {
    let payload = degraded_payload("ui-control");
    let kind = payload["error"]["kind"].as_str().unwrap();
    assert_eq!(kind, "in_process_executor_unavailable");
    assert_ne!(kind, "skill-already-loaded");
    assert_eq!(payload["loaded"], false);
    assert_eq!(payload["success"], false);
    assert_eq!(payload["tool_count"], 0);
    assert_eq!(payload["registered_tools"], json!([]));
}

#[rstest]
fn degradation_payload_carries_deterministic_reason_and_next_hop() {
    let payload = degraded_payload("ui-control");
    let error = &payload["error"];
    assert_eq!(error["reason_code"], error["kind"]);
    assert_eq!(error["code"], error["kind"]);
    assert_eq!(error["permanent_for_instance"], true);
    assert_eq!(error["retryable"], false);
    assert_eq!(error["meaning"], SKILL_EXECUTOR_DEGRADATION.meaning);
    let next_hop = error["next_hop"].as_str().unwrap();
    assert!(next_hop.contains("snapshot"));
    assert!(next_hop.contains("--pixels-only"));
    assert_eq!(error["recommended_next_action"], error["next_hop"]);
}

#[rstest]
fn only_stateful_skill_tools_are_intercepted() {
    assert!(degraded_payload_for_tool("load_skill", &json!({})).is_some());
    assert!(degraded_payload_for_tool("unload_skill", &json!({})).is_some());
    assert!(degraded_payload_for_tool("activate_tool_group", &json!({})).is_some());
    assert!(degraded_payload_for_tool("ui_control__snapshot", &json!({})).is_some());
    assert!(degraded_payload_for_tool("start_task", &json!({})).is_none());
    assert!(degraded_payload_for_tool("dcc_cua_task_call", &json!({})).is_none());
    assert!(degraded_payload_for_tool("ping", &json!({})).is_none());
}

#[rstest]
fn requested_skill_name_is_echoed_with_safe_default() {
    let explicit =
        degraded_payload_for_tool("load_skill", &json!({"skill_name": "ui-control"})).unwrap();
    assert_eq!(explicit["skill_name"], "ui-control");
    let default = degraded_payload_for_tool("load_skill", &json!({})).unwrap();
    assert_eq!(default["skill_name"], "ui-control");
    let blank = degraded_payload_for_tool("load_skill", &json!({"skill_name": "  "})).unwrap();
    assert_eq!(blank["skill_name"], "ui-control");
}

#[rstest]
fn taxonomy_exposes_only_closed_deterministic_reasons() {
    let values: Vec<&str> = SKILL_CAPABILITY_DEGRADATIONS
        .iter()
        .map(|reason| reason.value)
        .collect();
    assert!(values.contains(&"in_process_executor_unavailable"));
    assert!(values.contains(&"skill_not_available"));
    for reason in SKILL_CAPABILITY_DEGRADATIONS {
        assert!(!reason.next_hop.is_empty());
    }
}
