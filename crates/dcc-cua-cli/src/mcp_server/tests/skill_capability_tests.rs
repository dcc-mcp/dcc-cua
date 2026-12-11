//! Integration coverage: stateful skill requests on a standalone instance must
//! return a typed degradation reason, never an "already loaded" lifecycle code.

use super::*;
use rstest::rstest;

#[rstest]
#[tokio::test]
async fn load_skill_returns_typed_degradation_not_already_loaded() {
    let mut server = test_server();
    let result = server
        .call_tool(json!({
            "name": "load_skill",
            "arguments": {"skill_name": "ui-control"}
        }))
        .await
        .expect("load_skill call succeeds at the MCP transport layer");

    assert_eq!(result["isError"], true, "the call reports a typed failure");
    let text = result["content"][0]["text"].as_str().unwrap();
    let payload: Value = serde_json::from_str(text).expect("structured payload text");
    let error = &payload["error"];

    assert_eq!(error["kind"], "in_process_executor_unavailable");
    assert_ne!(error["kind"], "skill-already-loaded");
    assert_eq!(error["reason_code"], error["kind"]);
    assert_eq!(payload["loaded"], false);
    assert_eq!(payload["registered_tools"], json!([]));
    assert!(
        error["next_hop"]
            .as_str()
            .unwrap()
            .contains("--pixels-only")
    );
}

#[rstest]
#[tokio::test]
async fn stateful_ui_control_tool_return_same_degradation_reason() {
    let mut server = test_server();
    let result = server
        .call_tool(json!({"name": "ui_control__snapshot", "arguments": {}}))
        .await
        .expect("ui_control tool call succeeds at the MCP transport layer");
    assert_eq!(result["isError"], true);
    let text = result["content"][0]["text"].as_str().unwrap();
    let payload: Value = serde_json::from_str(text).expect("structured payload text");
    assert_eq!(payload["error"]["kind"], "in_process_executor_unavailable");
}

#[rstest]
#[tokio::test]
async fn ordinary_tools_are_not_intercepted_by_the_degradation_contract() {
    let mut server = test_server();
    let result = server
        .call_tool(json!({"name": "dcc_cua_metrics", "arguments": {}}))
        .await
        .expect("metrics tool still works");
    assert_ne!(result["isError"], true);
    let text = result["content"][0]["text"].as_str().unwrap();
    assert!(!text.contains("in_process_executor_unavailable"));
}
