use super::*;
use rstest::rstest;

#[rstest]
#[tokio::test]
async fn compact_text_keeps_the_structured_observation_and_preserves_error_text() {
    let observation = json!({"type":"accessibility_snapshot","observation_id":"new","root":{"elements":[{"element_token":"bound:1"}]}});
    let projected = crate::mcp_output::project_tool_result(
        observation.clone(),
        None,
        Some("summary"),
        crate::mcp_output::ResponseProjection::Full,
    )
    .unwrap();
    assert_eq!(projected["structuredContent"], observation);
    assert_eq!(projected["content"][0]["text"], "summary");
    for projection in [
        crate::mcp_output::ResponseProjection::Full,
        crate::mcp_output::ResponseProjection::StructuredOnly,
    ] {
        let error = crate::mcp_output::project_tool_result(
            json!({"type":"error","message":"stale target"}),
            None,
            Some("summary"),
            projection,
        )
        .unwrap();
        assert_eq!(error["content"][0]["text"], "stale target");
    }
    let mut server = test_server();
    assert!(
        server
            .task_call(json!({"method":"execute_action","compact_text":true}))
            .await
            .unwrap_err()
            .contains("compact_text")
    );
}

#[rstest]
fn projection_parses_only_supported_methods_and_values() {
    for method in ["snapshot", "execute_action"] {
        assert_eq!(
            crate::mcp_output::ResponseProjection::parse(&json!({
                "method": method, "response_projection": "structured_only"
            }))
            .unwrap(),
            crate::mcp_output::ResponseProjection::StructuredOnly
        );
    }
    for invalid in ["full", "compact", "structured"] {
        let arguments = json!({"method":"get_window_state","response_projection":invalid});
        assert!(crate::mcp_output::ResponseProjection::parse(&arguments).is_err());
    }
    for value in [json!(true), json!(1), Value::Null] {
        let arguments = json!({"method":"snapshot","response_projection":value});
        assert!(crate::mcp_output::ResponseProjection::parse(&arguments).is_err());
    }
    assert_eq!(
        crate::mcp_output::ResponseProjection::parse(&json!({"method":"snapshot"})).unwrap(),
        crate::mcp_output::ResponseProjection::Full
    );
    let nested = json!({"method":"snapshot","params":{"response_projection":"structured_only"}});
    assert!(
        crate::mcp_output::ResponseProjection::parse(&nested)
            .unwrap_err()
            .contains("outside native params")
    );
}

#[rstest]
fn structured_only_preserves_image_summary_observation_and_malformed_attachment_checks() {
    let value = json!({
        "type":"snapshot", "observation_id":"obs-exact", "status":"succeeded",
        "result":{"content":[{"type":"text","text":"bound 7412572"}]},
        "attachments":[{"offset":0,"length":3,"mime_type":"image/png"}]
    });
    let full = crate::mcp_output::project_tool_result(
        value.clone(),
        Some(b"png"),
        None,
        crate::mcp_output::ResponseProjection::Full,
    )
    .unwrap();
    assert_eq!(full["content"][0]["text"], "bound 7412572");
    assert_eq!(full["content"][1]["type"], "image");
    assert_eq!(full["content"][1]["data"], "cG5n");
    let image_ptr = full["content"][1]["data"].as_str().unwrap().as_ptr();
    let response = rpc_result(json!(42), full);
    assert_eq!(response["id"], 42);
    assert_eq!(response["result"]["structuredContent"], value);
    let image = &response["result"]["content"][1];
    assert_eq!(image["mimeType"], "image/png");
    assert_eq!(image["data"].as_str().unwrap().as_ptr(), image_ptr);

    let structured = crate::mcp_output::project_tool_result(
        value.clone(),
        Some(b"png"),
        None,
        crate::mcp_output::ResponseProjection::StructuredOnly,
    )
    .unwrap();
    assert_eq!(structured["content"].as_array().unwrap().len(), 1);
    assert_eq!(structured["content"][0]["text"], "bound 7412572");
    assert_eq!(structured["structuredContent"], value);
    assert_eq!(
        structured["structuredContent"]["observation_id"],
        "obs-exact"
    );
    assert!(!structured.to_string().contains("cG5n"));

    let missing_bytes = crate::mcp_output::project_tool_result(
        value.clone(),
        None,
        None,
        crate::mcp_output::ResponseProjection::StructuredOnly,
    )
    .unwrap_err();
    assert!(missing_bytes.contains("without readable attachment bytes"));

    let mut malformed = value.clone();
    malformed["attachments"][0]["length"] = json!(-1);
    let malformed_error = crate::mcp_output::project_tool_result(
        malformed.clone(),
        Some(b"png"),
        None,
        crate::mcp_output::ResponseProjection::StructuredOnly,
    )
    .unwrap_err();
    assert!(malformed_error.contains("image length"));

    let missing_descriptor = crate::mcp_output::project_tool_result(
        json!({"type":"snapshot"}),
        Some(b"png"),
        None,
        crate::mcp_output::ResponseProjection::StructuredOnly,
    )
    .unwrap_err();
    assert!(missing_descriptor.contains("without an image descriptor"));
    assert!(crate::mcp_output::validate_image_attachments(&value, Some(b"png")).is_ok());
    assert!(
        crate::mcp_output::validate_image_attachments(&malformed, Some(b"png"))
            .unwrap_err()
            .contains("image length")
    );
}

#[rstest]
#[tokio::test]
async fn task_call_rejects_projection_inside_native_params_and_unsupported_method() {
    let mut server = test_server();
    for arguments in [
        json!({"method":"snapshot","params":{"response_projection":"structured_only"}}),
        json!({"method":"get_window_state","params":{},"response_projection":"structured_only"}),
    ] {
        let error = server.task_call(arguments).await.unwrap_err();
        assert!(error.contains("response_projection"), "{error}");
    }
}

#[rstest]
fn discoverable_schema_admits_only_two_methods_for_projection() {
    let call = tool_definitions()
        .into_iter()
        .find(|tool| tool["name"] == "dcc_cua_task_call")
        .unwrap();
    assert_eq!(
        call["inputSchema"]["properties"]["response_projection"]["enum"],
        json!(["full", "structured_only"])
    );
    let condition = call["inputSchema"]["allOf"]
        .as_array()
        .unwrap()
        .iter()
        .find(|condition| condition["if"]["required"] == json!(["response_projection"]))
        .unwrap()
        .clone();
    assert_eq!(condition["if"]["required"], json!(["response_projection"]));
    assert_eq!(
        condition["then"]["properties"]["method"]["enum"],
        json!(["snapshot", "execute_action"])
    );
}

#[rstest]
fn structured_only_receipt_includes_native_capture_diagnostics_and_action_status() {
    let value = json!({
        "type":"action_completed", "status":"succeeded", "success":true,
        "observation_id":"obs-action", "post_snapshot":{"observation_id":"obs-post"},
        "observation":{"observation_id":"obs-action","capture_provenance":{
            "capture_diagnostics":{"pixels":"sha256:expected"},
            "indicator":{"visible":true}, "visibility":{"occluded":false}
        }},
        "image":{"offset":0,"length":4,"mime_type":"image/png"}
    });
    let output = crate::mcp_output::project_tool_result(
        value.clone(),
        Some(b"png!"),
        None,
        crate::mcp_output::ResponseProjection::StructuredOnly,
    )
    .unwrap();
    let receipt = &output["structuredContent"];
    assert_eq!(receipt["status"], "succeeded");
    assert_eq!(receipt["observation_id"], "obs-action");
    assert_eq!(receipt["post_snapshot"]["observation_id"], "obs-post");
    assert_eq!(
        receipt["observation"]["capture_provenance"]["capture_diagnostics"]["pixels"],
        "sha256:expected"
    );
    assert_eq!(
        receipt["observation"]["capture_provenance"]["indicator"]["visible"],
        true
    );
    assert_eq!(output["content"].as_array().unwrap().len(), 1);
    assert!(!output.to_string().contains("cG5nIQ=="));
}

#[rstest]
#[case(None, 2)]
#[case(Some("full"), 2)]
#[case(Some("structured_only"), 0)]
#[tokio::test]
async fn framed_host_keeps_native_params_and_capture_metrics(
    #[case] projection: Option<&str>,
    #[case] expected_images: u64,
) {
    // No OS calls. The real client consumes binary frames from a bounded Host fixture.
    let (client_stream, mut host_stream) = tokio::io::duplex(32 * 1024);
    let host = tokio::spawn(async move {
        for method in ["hello", "open_session", "snapshot", "execute_action"] {
            let bytes = dcc_cua_protocol::read_frame(
                &mut host_stream,
                dcc_cua_protocol::MAX_JSON_FRAME_BYTES,
            )
            .await
            .unwrap()
            .unwrap();
            let request: Value = serde_json::from_slice(&bytes).unwrap();
            assert_eq!(request["method"], method);
            assert!(request["params"].get("response_projection").is_none());
            let mut response = match method {
                "hello" => json!({"type":"hello","capabilities":["binary_snapshot_frames"]}),
                "open_session" => json!({"type":"session_opened","session_id":"fixture-session",
                    "window_capability":"fixture-capability","target":{"process_id":42,"window_handle":7}}),
                "snapshot" => json!({"type":"snapshot","observation_id":"obs-before"}),
                _ => {
                    assert_eq!(request["params"]["observation_id"], "obs-before");
                    assert_eq!(request["params"]["capture_after"], true);
                    json!({"type":"action_completed","status":"succeeded",
                        "post_snapshot":{"observation_id":"obs-after"}})
                }
            };
            response["request_id"] = request["request_id"].clone();
            if matches!(method, "snapshot" | "execute_action") {
                assert_eq!(request["params"]["session_id"], "fixture-session");
                assert_eq!(request["params"]["task_grant_id"], "fixture-grant");
                response["image"] =
                    json!({"encoding":"binary_frame","length":3,"mime_type":"image/png"});
            }
            dcc_cua_protocol::write_frame(
                &mut host_stream,
                response.to_string().as_bytes(),
                dcc_cua_protocol::MAX_JSON_FRAME_BYTES,
            )
            .await
            .unwrap();
            if matches!(method, "snapshot" | "execute_action") {
                dcc_cua_protocol::write_frame(
                    &mut host_stream,
                    b"png",
                    dcc_cua_protocol::MAX_BINARY_FRAME_BYTES,
                )
                .await
                .unwrap();
            }
        }
    });
    let mut client = HostClient::from_stream(client_stream);
    client.hello("projection-fixture").await.unwrap();
    let session = client
        .open_logical_task_session(
            "fixture-session",
            json!({"task_grant_id":"fixture-grant"}),
            DEFAULT_IDLE_TIMEOUT_MS,
        )
        .await
        .unwrap();
    let mut server = test_server();
    let mut task = pixels_task();
    task["allowed_methods"] = json!(["snapshot", "execute_action"]);
    task["allowed_actions"] = json!([{"action":"key_sequence","input_kind":"raw_input",
        "secret_input":false,"authorization_category":"raw_input"}]);
    let prepared = server.prepare_task(task).unwrap();
    let task_id = prepared["task_id"].as_str().unwrap();
    server.proposals.get_mut(task_id).unwrap().session = Some(session);
    for method in ["snapshot", "execute_action"] {
        let params = if method == "snapshot" {
            json!({})
        } else {
            json!({"observation_id":"obs-before","capture_after":true,
                "action":{"action":"key_sequence","input_kind":"raw_input","intent":"ordinary_edit","keys":["A"]}})
        };
        let mut arguments = json!({"task_id":task_id,"method":method,"params":params});
        if let Some(projection) = projection {
            arguments["response_projection"] = json!(projection);
        }
        let result = server
            .call_tool(json!({"name":"dcc_cua_task_call","arguments":arguments}))
            .await
            .unwrap();
        assert_eq!(result["isError"], false, "{result}");
        assert_eq!(
            result["structuredContent"]["task_context"]["target"]["process_id"],
            42
        );
        let field = if method == "snapshot" {
            "/observation_id"
        } else {
            "/post_snapshot/observation_id"
        };
        assert!(
            result["structuredContent"]
                .pointer(field)
                .unwrap()
                .is_string()
        );
        let rpc = json!({"result":result});
        server
            .performance
            .record_transport_output(rpc.to_string().len() + 1, &rpc);
    }
    host.await.unwrap();
    let metrics = server.performance.report();
    assert_eq!(metrics["observations"]["standalone_snapshots_total"], 1);
    assert_eq!(metrics["observations"]["post_action_snapshots_total"], 1);
    assert_eq!(
        metrics["transport"]["output_native_images_total"],
        expected_images
    );
    assert_eq!(
        metrics["transport"]["output_image_base64_bytes_total"],
        expected_images * 4
    );
}

#[rstest]
#[tokio::test]
async fn structured_only_requires_existing_attestation_and_valid_action() {
    let mut server = test_server();
    let prepared = server.prepare_task(pixels_task()).unwrap();
    let task_id = prepared["task_id"].as_str().unwrap();
    let error = server
        .task_call(json!({"task_id":task_id,"method":"snapshot","params":{},
        "response_projection":"structured_only"}))
        .await
        .unwrap_err();
    assert!(error.contains("provider/runtime/PID/HWND"));
    let error = server
        .task_call(
            json!({"task_id":task_id,"method":"execute_action","params":{},
        "response_projection":"structured_only"}),
        )
        .await
        .unwrap_err();
    assert!(error.contains("observation_id"));
}
