use super::*;
use rstest::rstest;

#[rstest]
#[tokio::test]
async fn task_outcome_tool_records_only_complete_measurements() {
    let definition = tool_definitions()
        .into_iter()
        .find(|tool| tool["name"] == "dcc_cua_record_task_outcome")
        .unwrap();
    assert_eq!(definition["annotations"]["idempotentHint"], false);
    let mut server = test_server();
    let call = |args| json!({"name":"dcc_cua_record_task_outcome","arguments":args});
    for invalid in [
        json!({"success":true}),
        json!({"success":false,"elapsed_ms":-1}),
        json!({"success":"true","elapsed_ms":0}),
    ] {
        assert_eq!(
            server.call_tool(call(invalid)).await.unwrap()["isError"],
            true
        );
    }
    server
        .call_tool(call(json!({"success":true,"elapsed_ms":0})))
        .await
        .unwrap();
    let result = server
        .call_tool(call(json!({"success":false,"elapsed_ms":38})))
        .await
        .unwrap();
    let tasks = &result["structuredContent"]["agent_tasks"];
    assert_eq!(tasks["reported_outcomes"], 2);
    assert_eq!(tasks["success_rate"], 0.5);
    assert_eq!(tasks["elapsed_ms_total"], 38);
}
