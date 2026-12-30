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

#[rstest]
#[tokio::test]
async fn server_discover_works_on_fresh_stdio_and_http_connections() {
    // 1. Fresh stdio connection (before any initialize call).
    let temporary = tempfile::tempdir().unwrap();
    let path = temporary.path().canonicalize().unwrap().join("connections");
    let server = isolated_server(&path);
    let bytes = b"{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"server/discover\",\"params\":{}}\n";
    let mut input = BufReader::new(&bytes[..]);
    let mut output = Vec::new();
    run_connection(server, &mut input, &mut output, Framing::Mcp)
        .await
        .unwrap();
    let stdio_resp: Value = serde_json::from_slice(&output).unwrap();
    let stdio_result = &stdio_resp["result"];
    assert_eq!(stdio_result["resultType"], "complete");
    assert_eq!(
        stdio_result["supportedVersions"],
        serde_json::json!(SUPPORTED_PROTOCOL_VERSIONS)
    );
    assert_eq!(
        stdio_result["supportedProtocolVersions"],
        serde_json::json!(SUPPORTED_PROTOCOL_VERSIONS)
    );
    assert_eq!(stdio_result["capabilities"], server_capabilities());
    assert_eq!(stdio_result["serverInfo"], server_info());
    assert_eq!(stdio_result["ttlMs"], 0);
    assert_eq!(stdio_result["cacheScope"], "private");
    assert_eq!(
        stdio_result["_meta"]["io.modelcontextprotocol/serverInfo"],
        server_info()
    );
    assert!(
        stdio_result["instructions"]
            .as_str()
            .is_some_and(|s| !s.is_empty())
    );
    let record = published(&path);
    assert_eq!(record["state"], "closed");
    assert!(record["initialized_at_unix_ms"].is_null());

    // 2. Fresh Streamable HTTP connection (before any initialize call).
    let guard = http_server::McpHttpServerGuard::start(http_server::McpHttpConfig {
        bind_addr: "127.0.0.1:0".to_owned(),
        host_endpoint: "test-host-endpoint".to_owned(),
        discovery_path: None,
    })
    .await
    .unwrap();
    let addr = guard.local_addr();
    let body = serde_json::to_string(&serde_json::json!({
        "jsonrpc": "2.0",
        "id": 10,
        "method": "server/discover",
        "params": {}
    }))
    .unwrap();
    let mut stream = tokio::net::TcpStream::connect(addr).await.unwrap();
    stream
        .write_all(
            format!(
                "POST /mcp HTTP/1.1\r\nHost: {addr}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            )
            .as_bytes(),
        )
        .await
        .unwrap();
    let mut raw = String::new();
    tokio::io::AsyncReadExt::read_to_string(&mut stream, &mut raw)
        .await
        .unwrap();
    let (head, http_body) = raw.split_once("\r\n\r\n").unwrap();
    assert!(head.starts_with("HTTP/1.1 200 OK"), "head={head}");
    assert!(
        head.lines().any(|line| {
            line.split_once(':').is_some_and(|(k, v)| {
                k.eq_ignore_ascii_case("mcp-protocol-version")
                    && v.trim() == LATEST_PROTOCOL_VERSION
            })
        }),
        "expected MCP-Protocol-Version: {LATEST_PROTOCOL_VERSION}, got head={head}"
    );
    assert!(
        !head.lines().any(|line| {
            line.split_once(':')
                .is_some_and(|(k, _)| k.eq_ignore_ascii_case("mcp-session-id"))
        }),
        "stateless server/discover must not emit Mcp-Session-Id, got head={head}"
    );
    let http_resp: Value = serde_json::from_str(http_body).unwrap();
    assert_eq!(http_resp["result"], *stdio_result);
}

#[rstest]
#[case("2026-07-28", "2026-07-28")]
#[case("2025-11-25", "2025-11-25")]
#[case("2025-06-18", "2025-06-18")]
#[case("2025-03-26", "2025-03-26")]
#[case("2024-11-05", "2024-11-05")]
#[case("2099-99-99", LATEST_PROTOCOL_VERSION)]
#[case("invalid-version", LATEST_PROTOCOL_VERSION)]
#[tokio::test]
async fn initialize_negotiates_only_supported_protocol_versions(
    #[case] requested: &str,
    #[case] expected: &str,
) {
    let mut server = super::test_server();
    let resp = server
        .handle_rpc(serde_json::json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": {"protocolVersion": requested}
        }))
        .await
        .unwrap();
    assert_eq!(resp["result"]["protocolVersion"], expected);
    assert_eq!(resp["result"]["capabilities"], server_capabilities());
    assert_eq!(resp["result"]["serverInfo"], server_info());
    assert_eq!(server.negotiated_protocol_version, Some(expected));
}

#[rstest]
#[case("2026-07-28", true)]
#[case("2025-11-25", false)]
#[case("2024-11-05", false)]
#[tokio::test]
async fn ordinary_results_carry_result_type_only_for_modern_versions(
    #[case] version: &str,
    #[case] expect_result_type: bool,
) {
    let mut server = super::test_server();
    server
        .handle_rpc(serde_json::json!({
            "jsonrpc": "2.0", "id": 1, "method": "initialize",
            "params": {"protocolVersion": version}
        }))
        .await
        .unwrap();

    for method in [
        "tools/list",
        "ping",
        "resources/list",
        "resources/templates/list",
    ] {
        let resp = server
            .handle_rpc(serde_json::json!({
                "jsonrpc": "2.0", "id": 2, "method": method, "params": {}
            }))
            .await
            .unwrap();
        if expect_result_type {
            assert_eq!(
                resp["result"]["resultType"], "complete",
                "modern result for {method} must carry resultType"
            );
        } else {
            assert!(
                resp["result"].get("resultType").is_none(),
                "legacy result for {method} must not carry resultType"
            );
        }
    }
}

#[rstest]
#[tokio::test]
async fn modern_sessionless_request_version_frames_result_type() {
    let mut server = super::test_server();
    // No initialize: the HTTP header version is installed per request.
    server.request_protocol_version = Some("2026-07-28");
    let resp = server
        .handle_rpc(serde_json::json!({
            "jsonrpc": "2.0", "id": 1, "method": "tools/list", "params": {}
        }))
        .await
        .unwrap();
    assert_eq!(resp["result"]["resultType"], "complete");
}

#[rstest]
#[tokio::test]
async fn per_request_version_overrides_stale_legacy_negotiation() {
    // A modern sessionless `initialize` can negotiate a legacy revision on a
    // shared session. The per-request header version must still frame later
    // results, otherwise resultType disappears on 2026-07-28 responses.
    let mut server = super::test_server();
    server.negotiated_protocol_version = Some("2025-11-25");
    server.request_protocol_version = Some("2026-07-28");
    let resp = server
        .handle_rpc(serde_json::json!({
            "jsonrpc": "2.0", "id": 1, "method": "tools/list", "params": {}
        }))
        .await
        .unwrap();
    assert_eq!(
        resp["result"]["resultType"], "complete",
        "the per-request 2026-07-28 version must win over the stale legacy cache"
    );

    // Clearing per-request state returns to the legacy cached version.
    server.clear_request_state();
    assert_eq!(server.request_protocol_version, None);
    let resp = server
        .handle_rpc(serde_json::json!({
            "jsonrpc": "2.0", "id": 2, "method": "tools/list", "params": {}
        }))
        .await
        .unwrap();
    assert!(resp["result"].get("resultType").is_none());
}

#[cfg(windows)]
#[rstest]
fn batch_collects_every_writer_turn_target() {
    // A batch with two writer start_task calls must yield both targets so the
    // HTTP transport pre-acquires a turn for each before taking the lock.
    let writer_call = |pid: u32, hwnd: u64| {
        serde_json::json!({
            "jsonrpc": "2.0", "id": pid, "method": "tools/call",
            "params": {
                "name": "start_task",
                "arguments": {
                    "application_label": "writer", "surface": "window",
                    "target_process_id": pid, "target_window_handle": hwnd,
                    "allowed_methods": ["snapshot", "execute_action"],
                    "allowed_actions": [
                        {"action": "keypress", "input_kind": "raw_input",
                         "secret_input": false, "authorization_category": "raw_input"}
                    ]
                }
            }
        })
    };
    let batch = serde_json::json!([
        writer_call(11, 101),
        serde_json::json!({"jsonrpc": "2.0", "id": 3, "method": "tools/list", "params": {}}),
        writer_call(22, 202)
    ]);
    let targets = super::super::coordination::writer_turn_targets(&batch);
    assert_eq!(targets, vec![(11, 101), (22, 202)]);
}

#[cfg(windows)]
#[rstest]
#[tokio::test]
async fn batch_pre_acquired_turns_are_consumed_by_target_and_released_after_request() {
    let pid = std::process::id();
    let first = (pid, 0x7000_0001_u64);
    let second = (pid, 0x7000_0002_u64);
    let mut server = super::test_server();
    // Two writer turns pre-acquired for a batch, before taking the lock.
    server.pre_acquired_turns = vec![
        TaskAuthorizationServer::pre_acquire_writer_turn(first.0, first.1)
            .await
            .expect("first turn"),
        TaskAuthorizationServer::pre_acquire_writer_turn(second.0, second.1)
            .await
            .expect("second turn"),
    ];

    // The writer for `first` consumes only its matching turn; `second` stays.
    let admission = server.admit_writer(first.0, first.1).await.unwrap();
    assert_eq!(admission.target, Some(first));
    assert_eq!(server.pre_acquired_turns.len(), 1);
    assert_eq!(server.pre_acquired_turns[0].pid, second.0);
    assert_eq!(server.pre_acquired_turns[0].hwnd, second.1);

    // A stale per-request version plus the unconsumed turn must not leak into
    // the next request on this shared session.
    server.request_protocol_version = Some("2026-07-28");
    server.clear_request_state();
    assert!(server.pre_acquired_turns.is_empty());
    assert_eq!(server.request_protocol_version, None);
}

#[cfg(windows)]
#[rstest]
fn writer_turn_targets_deduplicates_repeated_menu_writers() {
    let batch = json!([
        {
            "jsonrpc": "2.0",
            "id": 1,
            "method": "tools/call",
            "params": {
                "name": "start_task",
                "arguments": {
                    "application_label": "Demo",
                    "surface": "window",
                    "target_process_id": 42,
                    "target_window_handle": 99,
                    "allowed_methods": ["invoke_menu"],
                    "allowed_actions": []
                }
            }
        },
        {
            "jsonrpc": "2.0",
            "id": 2,
            "method": "tools/call",
            "params": {
                "name": "start_task",
                "arguments": {
                    "application_label": "Demo",
                    "surface": "window",
                    "target_process_id": 42,
                    "target_window_handle": 99,
                    "allowed_methods": ["invoke_menu"],
                    "allowed_actions": []
                }
            }
        }
    ]);
    assert_eq!(
        super::super::coordination::writer_turn_targets(&batch),
        vec![(42, 99)]
    );
}
