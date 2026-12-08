use super::*;
use rstest::rstest;

fn ext_request() -> Value {
    json!({"method":"type","provider_id":"paired","expected_origin":"https://example.org",
        "params":{"ref":"r1","snapshot_id":"snap","text":"PRIVATE text","replace":true}})
}

fn ext_response() -> Value {
    json!({"type":"browser_extension_result","provider_id":"paired","origin":"https://example.org","method":"type",
        "result":{"action_attempted":true,"dom_event_dispatched":true,"physical_input_sent":false,
        "effect":"unverified","fresh_observation_required":true}})
}

#[rstest]
#[case(None, "unavailable")]
#[case(Some("matched"), "matched")]
#[case(Some("mismatched"), "mismatched")]
#[case(Some("unavailable"), "unavailable")]
#[case(Some("PRIVATE text"), "unavailable")]
fn paired_edit_reports_only_field_level_evidence(#[case] given: Option<&str>, #[case] want: &str) {
    let mut host = ext_response();
    if let Some(text) = given {
        host["result"]["field_readback"] = json!(text);
    }
    form_edit::annotate(&mut host, "browser_extension_call", &ext_request());
    let evidence = &host["form_edit"];
    assert_eq!(evidence["field_readback"], want);
    assert_eq!(evidence["persistence"], "unverified");
    assert_eq!(evidence["automatic_retry"], false);
    assert!(!evidence.to_string().contains("PRIVATE"));
}

#[rstest]
#[case("set_text")]
#[case("set_value")]
fn native_edit_success_and_post_snapshot_do_not_prove_save(#[case] action: &str) {
    let mut host = json!({"type":"action_completed","success":true,"status":"succeeded",
        "post_snapshot":{"observation_id":"fresh"}});
    let params = json!({"action":{"action":action,"input_kind":"semantic","text":"PRIVATE text"}});
    form_edit::annotate(&mut host, "execute_action", &params);
    assert_eq!(host["form_edit"]["field_readback"], "unavailable");
    assert_eq!(host["form_edit"]["persistence"], "unverified");
    assert_eq!(host["post_snapshot"]["observation_id"], "fresh");
    assert!(!host["form_edit"].to_string().contains("PRIVATE"));
}

#[rstest]
fn refusals_non_edits_and_misbound_responses_are_unchanged() {
    for (method, params, host) in [
        (
            "execute_action",
            json!({"action":{"action":"set_value","input_kind":"semantic"}}),
            json!({"type":"action_completed","success":false,"status":"rejected"}),
        ),
        (
            "execute_action",
            json!({"action":{"action":"click","input_kind":"semantic"}}),
            json!({"type":"action_completed","success":true,"status":"succeeded"}),
        ),
        (
            "browser_extension_call",
            ext_request(),
            json!({"type":"error","code":"stale_observation"}),
        ),
        ("browser_extension_status", json!({}), ext_response()),
    ] {
        let mut out = host.clone();
        form_edit::annotate(&mut out, method, &params);
        assert_eq!(out, host);
    }
    for (field, bad) in [
        ("origin", "https://other.example"),
        ("provider_id", "replacement"),
        ("method", "click"),
    ] {
        let mut host = ext_response();
        host[field] = json!(bad);
        form_edit::annotate(&mut host, "browser_extension_call", &ext_request());
        assert!(host.get("form_edit").is_none());
    }
    let mut host = ext_response();
    host["result"]["dom_event_dispatched"] = json!(false);
    form_edit::annotate(&mut host, "browser_extension_call", &ext_request());
    assert!(host.get("form_edit").is_none());
}

#[rstest]
#[case(false)]
#[case(true)]
#[tokio::test]
async fn task_call_projects_the_same_receipt_on_resident_and_direct_hosts(#[case] relay: bool) {
    let (client_stream, mut wire) = tokio::io::duplex(8192);
    let host = tokio::spawn(async move {
        for (method, mut reply) in [
            ("hello", json!({"type":"hello","capabilities":[]})),
            (
                "open_session",
                json!({"type":"session_opened","session_id":"edit-session","window_capability":"test-window","target":{"process_id":42,"window_handle":7}}),
            ),
            ("browser_extension_call", ext_response()),
        ] {
            let request: Value = serde_json::from_slice(
                &dcc_cua_protocol::read_frame(&mut wire, dcc_cua_protocol::MAX_JSON_FRAME_BYTES)
                    .await
                    .unwrap()
                    .unwrap(),
            )
            .unwrap();
            assert_eq!(request["method"], method);
            if method == "browser_extension_call" {
                assert_eq!(request["params"]["task_grant_id"], "edit-grant");
                reply["result"]["field_readback"] = json!("matched");
            }
            reply["request_id"] = request["request_id"].clone();
            dcc_cua_protocol::write_frame(
                &mut wire,
                reply.to_string().as_bytes(),
                dcc_cua_protocol::MAX_JSON_FRAME_BYTES,
            )
            .await
            .unwrap();
        }
    });
    let mut client = HostClient::from_stream(client_stream);
    client.hello("edit-test").await.unwrap();
    let session = client
        .open_logical_task_session(
            "edit-session",
            json!({"task_grant_id":"edit-grant"}),
            DEFAULT_IDLE_TIMEOUT_MS,
        )
        .await
        .unwrap();
    let mut server = test_server();
    let mut task = browser_task();
    task["allowed_browser_origins"] = json!(["https://example.org"]);
    task["allowed_actions"] = json!([{"action":"type","input_kind":"semantic","secret_input":false,"authorization_category":"content_change"}]);
    task["allowed_methods"] = json!(["browser_extension_call"]);
    let prepared = server.prepare_task(task).unwrap();
    let id = prepared["task_id"].as_str().unwrap();
    let proposal = server.proposals.get_mut(id).unwrap();
    proposal.session = Some(session);
    proposal.uses_resident_host = relay;
    proposal.resident_supports_extension_relay = relay;
    if relay {
        let receipt = proposal.receipt.as_ref().unwrap();
        let mut state = dcc_cua_host::ResidentBrowserExtensionState::new(
            server.authority.authorization_host.as_ref(),
            "form-edit-test",
            &receipt.authorization_id,
            task_session_id(id),
            proposal.registration.task_grant_id.clone(),
            &proposal.registration.application_label,
            receipt.window_capability.clone(),
            42,
            7,
            true,
            vec!["https://example.org".into()],
        )
        .await
        .unwrap();
        state
            .record_remote_snapshot(
                "paired",
                "https://example.org",
                &json!({"result":{
            "snapshot_id":"snap", "document":{"id":"doc","origin":"https://example.org"},
            "refs":[{"ref":"r1","role":"textbox","visibility":"in_viewport","actions":["type"],
                "states":{"disabled":false,"sensitive":false}}]}}),
            )
            .unwrap();
        proposal.resident_extension = Some(state);
    }
    let result = server
        .task_call(json!({"task_id":id,"method":"browser_extension_call","params":ext_request()}))
        .await
        .unwrap();
    assert_eq!(result["isError"], false);
    let payload = &result["structuredContent"];
    assert_eq!(payload["form_edit"]["field_readback"], "matched");
    assert_eq!(payload["form_edit"]["persistence"], "unverified");
    host.await.unwrap();
}
