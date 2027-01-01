use super::*;
use rstest::rstest;

#[rstest]
#[tokio::test]
async fn metrics_report_bounded_per_task_method_latency_without_payloads() {
    let mut server = test_server();
    for method in ["browser_snapshot", "private-user-supplied-value"] {
        let _ = server.call_tool(json!({
            "name":"dcc_cua_task_call", "arguments":{"method":method,"task_id":"unknown","params":{}}
        })).await;
    }
    let _ = server.call_tool(json!({
        "name":"dcc_cua_task_call", "arguments":{"method":"browser_snapshot","task_id":"unknown","params":{"request":{}}}
    })).await;
    let report = server.performance.report();
    assert_eq!(report["task_methods"]["browser_snapshot"]["count"], 1);
    assert_eq!(report["task_methods"]["other"]["count"], 1);
    assert_eq!(report["task_methods"]["browser_bind"]["count"], 1);
    assert!(report["task_methods"]["browser_snapshot"]["elapsed_ms_total"].is_u64());
    assert!(report["task_methods"]["browser_snapshot"]["elapsed_ms_max"].is_u64());
    assert!(!report.to_string().contains("private-user-supplied-value"));
}

#[rstest]
fn metrics_bucket_task_method_latency_without_retaining_individual_samples() {
    let mut metrics = McpPerformance::new();
    metrics.record_tool_call("start_task", Duration::from_millis(900));
    for ms in [20, 25, 26, 5100] {
        metrics.record_task_method("browser_snapshot", Duration::from_millis(ms));
    }
    let report = metrics.report();
    assert_eq!(
        report["tool_calls"]["latency_by_method"]["start_task"]["elapsed_ms_total"],
        900
    );
    assert_eq!(report["task_methods"]["browser_snapshot"]["count"], 4);
    assert_eq!(
        report["task_methods"]["browser_snapshot"]["elapsed_ms_total"],
        5171
    );
    assert_eq!(
        report["task_methods"]["browser_snapshot"]["elapsed_ms_max"],
        5100
    );
    assert_eq!(
        report["task_methods"]["browser_snapshot"]["latency_bucket_counts"],
        json!([2, 1, 0, 0, 0, 0, 0, 1])
    );
}

#[rstest]
fn mcp_projection_records_only_successful_tool_result_projection() {
    let mut server = test_server();
    server.action_profile = Some(std::sync::Arc::new(action_profile::ActionProfile::default()));
    let profile = server.action_profile.as_ref().unwrap();

    let ok = action_profile::project_tool_result(
        Some(profile),
        json!({"type": "action_completed", "ok": true}),
        None,
        None,
        crate::mcp_output::ResponseProjection::StructuredOnly,
    );
    assert!(ok.is_ok());
    let report = profile.report();
    assert_eq!(report["response_projection"]["count"], 1);
    assert!(report["response_projection"]["total_ns"].as_u64().unwrap() > 0);
    // Only the projection itself is measured, never the whole call_tool duration.
    assert!(report["response_projection"]["total_ns"].as_u64().unwrap() < 500_000_000);

    let err = action_profile::project_tool_result(
        Some(profile),
        json!({"type": "action_completed", "image": {"offset": 0, "length": 4}}),
        None,
        None,
        crate::mcp_output::ResponseProjection::Full,
    );
    assert!(err.is_err());
    assert_eq!(profile.report()["response_projection"]["count"], 1);
}

#[rstest]
#[case("execute_action", 1_u64)]
#[case("snapshot", 0_u64)]
#[case("execute_batch", 0_u64)]
#[case("browser_extension_call", 0_u64)]
fn task_call_profile_filter_limits_response_projection_to_execute_action(
    #[case] method: &str,
    #[case] expected_count: u64,
) {
    let mut server = test_server();
    server.action_profile = Some(std::sync::Arc::new(action_profile::ActionProfile::default()));
    let profile = action_profile::project_tool_result(
        server
            .action_profile
            .as_deref()
            .and_then(|profile| profile.for_method(method)),
        json!({"type": "action_completed", "ok": true}),
        None,
        None,
        crate::mcp_output::ResponseProjection::StructuredOnly,
    );
    assert!(profile.is_ok());
    assert_eq!(
        server.action_profile.as_ref().unwrap().report()["response_projection"]["count"],
        expected_count
    );
}
