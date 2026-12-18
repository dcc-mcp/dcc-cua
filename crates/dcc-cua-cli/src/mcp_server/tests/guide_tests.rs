use super::*;

#[tokio::test]
async fn guide_client_sends_bound_index_and_projects_only_geometry() {
    use dcc_cua_protocol::{MAX_JSON_FRAME_BYTES, read_frame, write_frame};
    let (client_io, mut host_io) = tokio::io::duplex(16 * 1024);
    let expected = json!({"ok":true,"status":"unique","coordinate_space":"physical_desktop_pixels",
        "bounds":{"x":-42,"y":9,"width":40,"height":24}});
    let geometry = expected.clone();
    let worker = tokio::spawn(async move {
        for method in ["hello", "open_session", "guide_target"] {
            let bytes = read_frame(&mut host_io, MAX_JSON_FRAME_BYTES)
                .await
                .unwrap()
                .unwrap();
            let request: Value = serde_json::from_slice(&bytes).unwrap();
            assert_eq!(request["method"], method);
            let mut reply = match method {
                "hello" => json!({"type":"hello","capabilities":["guide_target_v1"]}),
                "open_session" => {
                    json!({"type":"session_opened","session_id":"fixture","window_capability":"cap",
                    "target":{"process_id":42,"window_handle":7,"window_title":"must not appear"}})
                }
                _ => {
                    assert_eq!(
                        request["params"],
                        json!({"session_id":"fixture","task_grant_id":"grant","window_capability":"cap","index":1})
                    );
                    geometry.clone()
                }
            };
            reply["request_id"] = request["request_id"].clone();
            write_frame(
                &mut host_io,
                reply.to_string().as_bytes(),
                MAX_JSON_FRAME_BYTES,
            )
            .await
            .unwrap();
        }
    });
    let mut client = HostClient::from_stream(client_io);
    client.hello("fixture").await.unwrap();
    assert!(
        client
            .capabilities()
            .iter()
            .any(|cap| cap == "guide_target_v1")
    );
    let session = client
        .open_logical_task_session(
            "fixture",
            json!({"task_grant_id":"grant"}),
            DEFAULT_IDLE_TIMEOUT_MS,
        )
        .await
        .unwrap();
    // Use a synthetic downstream session to avoid binding any native instance.
    let mut server = test_server();
    let prepared = server
        .prepare_task(
            json!({"application_label":"fixture","surface":"window","target_process_id":42,
        "target_window_handle":7,"allowed_methods":["snapshot"],"allowed_actions":[]}),
        )
        .unwrap();
    let id = prepared["task_id"].as_str().unwrap();
    let proposal = server.proposals.get_mut(id).unwrap();
    proposal.session = Some(session);
    proposal.allowed_methods = vec!["guide_target".into()];
    let grant = task_session_grant_with_receipt(proposal, proposal.receipt.as_ref());
    assert_eq!(grant["allow_live_observation"], false);
    assert_eq!(grant["allow_trusted_confirmation"], false);
    assert_eq!(grant["allow_raw_input"], false);
    let result = server
        .task_call(json!({"task_id":id,"method":"guide_target","params":{"index":1}}))
        .await
        .unwrap();
    assert_eq!(result, tool_result(expected));
    worker.await.unwrap();
}

fn guide() -> Value {
    json!({"application_label":"fixture","surface":"window","target_process_id":42,"target_window_handle":7,
        "observation_mode":"semantic","allowed_methods":["guide_target"],"allowed_actions":[],
        "guide_targets":[{"name":"工作台","roles":["button","tab_item","list_item"]},
                         {"name":"智能机器人","roles":["button","list_item","hyperlink"]}]})
}

fn valid(value: Value) -> bool {
    serde_json::from_value::<PrepareTaskInput>(value)
        .is_ok_and(|input| start_contract::validate_task_start(&input, false).is_ok())
}

#[test]
fn guide_capability_tracks_windows_only_and_is_never_an_action() {
    let manifest = crate::manifest::document_for_platform(cfg!(windows));
    assert_eq!(
        manifest["host"]["capabilities"]
            .as_array()
            .unwrap()
            .iter()
            .any(|c| c == "guide_target_v1"),
        cfg!(windows)
    );
    let start = tool_definitions()
        .into_iter()
        .find(|t| t["name"] == "start_task")
        .unwrap();
    let methods = &start["inputSchema"]["properties"]["allowed_methods"]["items"]["enum"];
    assert_eq!(
        methods
            .as_array()
            .unwrap()
            .iter()
            .any(|v| v == "guide_target"),
        cfg!(windows)
    );
    assert_eq!(valid(guide()), cfg!(windows));
    assert!(!method_allowed(TaskSurface::Browser, "guide_target"));
    let traits = dcc_cua_protocol::host_method_traits("guide_target");
    assert!(
        traits.semantic_observation
            && !traits.action
            && !traits.pipeline_safe
            && !traits.standalone_snapshot
    );
    let input: PrepareTaskInput = serde_json::from_value(guide()).unwrap();
    assert!(start_contract::validate_task_start(&input, true).is_err());
    assert!(!format!("{input:?}").contains("工作台"));
}

#[test]
fn guide_rejects_widening_or_missing_bindings() {
    for (field, value) in [
        ("target_process_id", json!(0)),
        ("target_window_handle", json!(0)),
        ("surface", json!("browser")),
        ("observation_mode", json!("pixels_only")),
        ("allowed_methods", json!(["snapshot"])),
        (
            "allowed_methods",
            json!(["guide_target", "accessibility_snapshot"]),
        ),
        ("allowed_methods", json!(["guide_target", "execute_action"])),
        (
            "allowed_actions",
            json!([{"action":"click","authorization_category":"raw_input","input_kind":"raw_input","secret_input":false}]),
        ),
        ("allow_recording", json!(true)),
        ("allow_capture_preparation", json!(true)),
        ("allowed_browser_origins", json!(["https://example.org"])),
        ("guide_targets", json!([])),
        ("guide_targets", Value::Null),
    ] {
        let mut bad = guide();
        bad[field] = value;
        assert!(!valid(bad), "{field}");
    }
    for target in [
        json!({"name":"x","roles":["text"]}),
        json!({"name":"x","roles":["edit"]}),
        json!({"name":"x","roles":[]}),
        json!({"name":"x","roles":["button","button"]}),
        json!({"name":"*","roles":["button"]}),
        json!({"name":"a\u{0}b","roles":["button"]}),
        json!({"name":"x","roles":["button"],"contains":true}),
        json!({"name":"智能机器人","roles":["button"]}),
    ] {
        let mut bad = guide();
        bad["guide_targets"][0] = target;
        assert!(!valid(bad));
    }
}

#[test]
fn guide_call_only_accepts_bounded_index() {
    validate_task_method_params("guide_target", &json!({"index":0})).unwrap();
    for params in [
        json!({}),
        json!({"index":-1}),
        json!({"index":4}),
        json!({"index":1.2}),
        json!({"index":0,"name":"x"}),
        json!({"index":0,"capture_after":true}),
        json!({"index":0,"task_grant_id":"forged"}),
    ] {
        assert!(validate_task_method_params("guide_target", &params).is_err());
    }
}

#[tokio::test]
async fn guide_auto_route_refuses_without_opening_any_window_or_suggesting_input() {
    let mut server = test_server();
    server.host_route = Default::default();
    let result = server
        .call_tool(json!({"name":"start_task","arguments":guide()}))
        .await
        .unwrap();
    assert_eq!(result["isError"], true);
    assert_eq!(
        result["structuredContent"],
        json!({"ok":false,"status":"guide_refused"})
    );
    assert!(server.proposals.is_empty());
}
