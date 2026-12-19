//! In-memory transport regression: no OS child, Host, SDK or application is started.
use std::time::Duration;

use rstest::rstest;
use serde_json::Value;
use tokio::io::{AsyncWriteExt, BufReader};

use super::super::*;

#[rstest]
#[case(Framing::Terminal)]
#[case(Framing::Mcp)]
fn large_png_response_preserves_json_escaping_and_framing(#[case] framing: Framing) {
    let result = serde_json::json!({
        "content": [
            {"type": "text", "text": "line one\nline two \"quoted\""},
            {"type": "image", "mimeType": "image/png", "data": "aB+/".repeat(65536)},
            {"type": "image", "mimeType": "image/png", "data": "unexpected\n\"\\"}
        ],
        "structuredContent": {"observation_id": "fresh", "width": 1841, "height": 1361}
    });
    let response = framing.encode(rpc_result(Value::from(7), result));
    let batch = Value::Array(vec![response.clone(), Value::Null]);
    for value in [&response, &batch] {
        let line = transport::response_line(value);
        assert_eq!(line, format!("{value}\n"));
        assert_eq!(line.lines().count(), 1);
        assert_eq!(serde_json::from_str::<Value>(&line).unwrap(), *value);
    }
}

fn isolated_server(path: &std::path::Path) -> TaskAuthorizationServer {
    let mut server = super::test_server();
    server.diagnostics = Some(ConnectionDiagnostics::new(
        runtime_build(),
        Some(path.into()),
    ));
    server
}

fn published(path: &std::path::Path) -> Value {
    serde_json::to_value(crate::connection_diagnostics::list_connections(Some(
        path.into(),
    )))
    .unwrap()["connections"][0]
        .clone()
}

#[rstest]
#[tokio::test]
async fn consecutive_eof_and_failed_requests_finish_cleanup_without_new_processes() {
    let temporary = tempfile::tempdir().unwrap();
    for round in 0..12 {
        let path = temporary
            .path()
            .canonicalize()
            .unwrap()
            .join(round.to_string());
        let server = isolated_server(&path);
        let process = server.diagnostics.as_ref().unwrap().snapshot().bridge;
        assert_eq!(process.pid, std::process::id());
        // Minimal initialization, then recoverable method/JSON failures.
        let bytes = b"{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"initialize\",\"params\":{}}\n{invalid\n{\"jsonrpc\":\"2.0\",\"id\":2,\"method\":\"unknown\"}\n";
        let mut input = BufReader::new(&bytes[..]);
        let mut output = Vec::new();
        tokio::time::timeout(
            Duration::from_secs(1),
            run_connection(server, &mut input, &mut output, Framing::Mcp),
        )
        .await
        .unwrap()
        .unwrap();
        let record = published(&path);
        assert_eq!(record["bridge"]["pid"], process.pid);
        assert_eq!(record["close_reason"], "stdin_eof");
        assert_eq!(record["shutdown"]["cleanup_status"], "completed");
        assert_eq!(record["shutdown"]["failed_tasks"], 0);
        assert!(record["shutdown"]["cleanup_finished_at_unix_ms"].is_u64());
        assert!(record["associated_hosts"].as_array().unwrap().is_empty());
        assert_eq!(record["tasks"]["active"], 0);
        let responses = String::from_utf8(output).unwrap();
        assert!(responses.contains("-32700") && responses.contains("-32601"));
    }
}

#[rstest]
#[tokio::test]
async fn dropped_response_transport_reports_output_error_and_finishes_cleanup() {
    let temporary = tempfile::tempdir().unwrap();
    let path = temporary.path().canonicalize().unwrap().join("connections");
    let server = isolated_server(&path);
    let (writer, reader) = tokio::io::duplex(64);
    drop(reader);
    let mut writer = writer;
    let mut input = BufReader::new(&b"{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"ping\"}\n"[..]);
    assert!(
        run_connection(server, &mut input, &mut writer, Framing::Mcp)
            .await
            .is_err()
    );
    let record = published(&path);
    assert_eq!(record["close_reason"], "output_error");
    assert_eq!(record["shutdown"]["cleanup_status"], "completed");
}

#[rstest]
#[tokio::test]
async fn client_timeout_preserves_open_connection_until_explicit_disconnect() {
    let temporary = tempfile::tempdir().unwrap();
    let path = temporary.path().canonicalize().unwrap().join("connections");
    let server = isolated_server(&path);
    let (mut client, stream) = tokio::io::duplex(256);
    let mut input = BufReader::new(stream);
    let mut output = Vec::new();
    let future = run_connection(server, &mut input, &mut output, Framing::Mcp);
    tokio::pin!(future);
    assert!(
        tokio::time::timeout(Duration::from_millis(10), &mut future)
            .await
            .is_err()
    );
    assert_eq!(published(&path)["state"], "connected");
    client.shutdown().await.unwrap();
    tokio::time::timeout(Duration::from_secs(1), future)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(published(&path)["shutdown"]["cleanup_status"], "completed");
}

#[rstest]
#[tokio::test]
async fn cancelling_server_future_does_not_fabricate_cleanup_completion() {
    let temporary = tempfile::tempdir().unwrap();
    let path = temporary.path().canonicalize().unwrap().join("connections");
    let server = isolated_server(&path);
    let (_client, stream) = tokio::io::duplex(256);
    let mut input = BufReader::new(stream);
    let mut output = Vec::new();
    assert!(
        tokio::time::timeout(
            Duration::from_millis(10),
            run_connection(server, &mut input, &mut output, Framing::Mcp)
        )
        .await
        .is_err()
    );
    let record = published(&path);
    assert_eq!(record["close_reason"], "server_dropped");
    assert_eq!(record["shutdown"]["cleanup_status"], "unknown");
    assert!(record["shutdown"]["cleanup_finished_at_unix_ms"].is_null());
}

#[rstest]
#[tokio::test]
async fn eof_with_unknown_owned_host_cleanup_cannot_report_success() {
    let temporary = tempfile::tempdir().unwrap();
    let path = temporary.path().canonicalize().unwrap().join("connections");
    let mut server = isolated_server(&path);
    let task = server.prepare_task(super::pixels_task()).unwrap();
    let proposal = server
        .proposals
        .get_mut(task["task_id"].as_str().unwrap())
        .unwrap();
    // Model an interrupted startup without constructing or calling a native Host.
    proposal.session_open_attempted = true;
    proposal.host_task = Some(OwnedHostTask::spawn(async { Ok(()) }));
    let mut input = BufReader::new(&b""[..]);
    let mut output = Vec::new();
    assert!(
        run_connection(server, &mut input, &mut output, Framing::Mcp)
            .await
            .is_err()
    );
    let record = published(&path);
    assert_eq!(record["shutdown"]["cleanup_status"], "failed");
    assert_eq!(record["shutdown"]["failed_tasks"], 1);
}

#[rstest]
#[tokio::test]
async fn terminal_lines_share_tool_dispatch_metrics_and_cleanup() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().canonicalize().unwrap().join("connections");
    let server = isolated_server(&path);
    let input = concat!(
        "{bad json\n",
        "{\"id\":7,\"method\":\"tools/call\",\"params\":{}}\n",
        "{\"id\":\"metrics\",\"name\":\"dcc_cua_metrics\",\"arguments\":{}}\n",
        "{\"id\":9,\"name\":\"unknown_tool\",\"arguments\":{}}\n"
    );
    let mut output = Vec::new();
    run_connection(
        server,
        &mut BufReader::new(input.as_bytes()),
        &mut output,
        Framing::Terminal,
    )
    .await
    .unwrap();
    let replies: Vec<Value> = std::str::from_utf8(&output)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(replies.len(), 4);
    assert!(replies.iter().all(|reply| reply.get("jsonrpc").is_none()));
    assert_eq!(replies[0]["error"]["code"], -32700);
    assert_eq!(replies[1]["id"], 7);
    assert_eq!(replies[1]["error"]["code"], -32600);
    assert_eq!(replies[2]["id"], "metrics");
    assert!(replies[2]["result"]["structuredContent"]["transport"].is_object());
    assert_eq!(replies[3]["id"], 9);
    assert!(replies[3]["error"].is_object() || replies[3]["result"]["isError"] == true);
    assert_eq!(published(&path)["shutdown"]["cleanup_status"], "completed");
}

#[rstest]
#[tokio::test]
async fn terminal_initializes_connection_identity_before_the_first_tool_call() {
    let temporary = tempfile::tempdir().unwrap();
    let path = temporary.path().canonicalize().unwrap().join("connections");
    let server = isolated_server(&path);
    let (mut client, stream) = tokio::io::duplex(256);
    let mut input = BufReader::new(stream);
    let mut output = Vec::new();
    let future = run_connection(server, &mut input, &mut output, Framing::Terminal);
    tokio::pin!(future);
    assert!(
        tokio::time::timeout(Duration::from_millis(10), &mut future)
            .await
            .is_err()
    );
    let record = published(&path);
    assert_eq!(record["state"], "initialized");
    assert_eq!(record["client_info"]["name"], "dcc-cua-task-jsonl");
    let registry = crate::connection_diagnostics::list_connections(Some(path.clone()));
    assert!(
        crate::extension_transport::candidate_records(registry)
            .unwrap()
            .is_empty()
    );
    client.shutdown().await.unwrap();
    future.await.unwrap();
    assert_eq!(published(&path)["shutdown"]["cleanup_status"], "completed");
}
