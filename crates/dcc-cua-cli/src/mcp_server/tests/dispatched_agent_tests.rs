use super::*;
use rstest::rstest;

impl TaskAuthorizationServer {
    pub(in crate::mcp_server) fn prepare_task(
        &mut self,
        arguments: Value,
    ) -> Result<Value, String> {
        let input: PrepareTaskInput = serde_json::from_value(arguments)
            .map_err(|error| format!("invalid task request: {error}"))?;
        self.register_scoped_task(input, None, None, Default::default())
    }
}

async fn record_open(
    mut stream: impl tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin,
) -> Value {
    use dcc_cua_protocol::{MAX_JSON_FRAME_BYTES, read_frame, write_frame};
    let mut grant = Value::Null;
    for method in ["hello", "open_session"] {
        let frame = read_frame(&mut stream, MAX_JSON_FRAME_BYTES)
            .await
            .unwrap()
            .unwrap();
        let request: Value = serde_json::from_slice(&frame).unwrap();
        assert_eq!(request["method"], method);
        let mut reply = if method == "hello" {
            json!({"type":"hello","capabilities":[]})
        } else {
            grant = request["params"]["grant"].clone();
            json!({"type":"session_opened","session_id":request["params"]["session_id"],
                "window_capability":"fixture-cap","target":{"process_id":grant["process_id"],"window_handle":grant["window_handle"]}})
        };
        reply["request_id"] = request["request_id"].clone();
        write_frame(
            &mut stream,
            &serde_json::to_vec(&reply).unwrap(),
            MAX_JSON_FRAME_BYTES,
        )
        .await
        .unwrap();
    }
    grant
}

#[rstest]
fn start_task_projects_dispatch_metadata_and_environment_to_both_host_routes() {
    // Run this test in a child with its own environment, even under parallel cargo test.
    const CHILD: &str = "DCC_CUA_TEST_DISPATCH_CONTEXT";
    if std::env::var_os(CHILD).is_none() {
        let name = "mcp_server::tests::dispatched_agent_tests::start_task_projects_dispatch_metadata_and_environment_to_both_host_routes";
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", name, "--nocapture"])
            .env(CHILD, "1")
            .env("DCC_MCP_AGENT_SESSION_ID", "worker")
            .env("DCC_MCP_AGENT_PARENT_SESSION_ID", "lead")
            .env("DCC_MCP_AGENT_ROLE", "model")
            .env_remove("DCC_MCP_AGENT_LABEL")
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(String::from_utf8_lossy(&output.stdout).contains("1 passed"));
        return;
    }
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(async {
            for (meta, expected_role) in [
                (None, "model"),
                (
                    Some(
                        json!({"session_id":" worker ", "role":"rig", "target_window_handle":999}),
                    ),
                    "rig",
                ),
            ] {
                let mut server = test_server();
                server.host_route.via = crate::cli_args::HostRouteMode::Host;
                #[cfg(windows)]
                let (endpoint, observed) = {
                    let endpoint = format!(r"\\.\pipe\dcc-cua-dispatch-{}", Uuid::new_v4());
                    let pipe = tokio::net::windows::named_pipe::ServerOptions::new()
                        .first_pipe_instance(true)
                        .create(&endpoint)
                        .unwrap();
                    (
                        endpoint,
                        tokio::spawn(async move {
                            pipe.connect().await.unwrap();
                            record_open(pipe).await
                        }),
                    )
                };
                #[cfg(unix)]
                let directory = tempfile::tempdir().unwrap();
                #[cfg(unix)]
                let (endpoint, observed) = {
                    let path = directory.path().join("host.sock");
                    let listener = tokio::net::UnixListener::bind(&path).unwrap();
                    (
                        path.to_str().unwrap().to_owned(),
                        tokio::spawn(async move {
                            record_open(listener.accept().await.unwrap().0).await
                        }),
                    )
                };
                server.host_route.endpoint = Some(endpoint);
                let mut params = json!({"name":"start_task", "arguments": pixels_task()});
                // Exercise real OS synchronization against this fixture's live
                // process. The fake Host never accesses a native window.
                let fixture_hwnd = if meta.is_some() { 8 } else { 7 };
                params["arguments"]["target_process_id"] = json!(std::process::id());
                params["arguments"]["target_window_handle"] = json!(fixture_hwnd);
                if let Some(context) = meta {
                    params["_meta"] = json!({"agent_context": context});
                }
                let response = server
                    .handle_rpc(
                        json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":params}),
                    )
                    .await
                    .unwrap();
                assert_ne!(response["result"]["isError"], true, "{response}");
                assert!(response.get("error").is_none(), "{response}");
                let observed = observed.await.unwrap();
                let proposal = server.proposals.values().next().unwrap();
                assert_eq!(observed, task_session_grant_with_receipt(proposal, None));
                for grant in [
                    observed,
                    task_session_grant_with_receipt(proposal, proposal.receipt.as_ref()),
                ] {
                    assert_eq!(grant["agent_context"]["session_id"], "worker");
                    assert_eq!(grant["agent_context"]["parent_session_id"], "lead");
                    assert_eq!(grant["agent_context"]["role"], expected_role);
                    assert_eq!(grant["process_id"], std::process::id());
                    assert_eq!(grant["window_handle"], fixture_hwnd);
                    assert_ne!(grant["task_grant_id"], "worker");
                    assert!(grant["agent_context"].get("target_window_handle").is_none());
                }
            }
        });
}
