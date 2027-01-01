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
    metrics.record_tool_call("start_task", Duration::from_millis(900), None, None);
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
