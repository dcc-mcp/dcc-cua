use super::*;
use rstest::rstest;

#[rstest]
fn task_request_rejects_surface_mismatches_and_duplicate_methods() {
    let mut server = test_server();
    let mut mismatch = browser_task();
    mismatch["surface"] = json!("window");
    assert!(
        server
            .prepare_task(mismatch)
            .unwrap_err()
            .contains("closed window")
    );

    let mut duplicate = browser_task();
    duplicate["allowed_methods"] = json!(["browser_snapshot", "browser_snapshot"]);
    assert!(
        server
            .prepare_task(duplicate)
            .unwrap_err()
            .contains("duplicates")
    );
}

#[rstest]
fn semantic_execute_action_allows_omitted_or_null_accessibility_state_id() {
    let valid = json!({
        "observation_id": "obs-1",
        "action": {
            "action": "click",
            "input_kind": "semantic",
            "intent": "ordinary_edit",
            "element_token": "tok-1"
        }
    });
    assert_eq!(
        validate_task_method_params("execute_action", &valid),
        Ok(())
    );

    let mut with_null = valid.clone();
    with_null["accessibility_state_id"] = Value::Null;
    assert_eq!(
        validate_task_method_params("execute_action", &with_null),
        Ok(())
    );

    let mut with_empty = valid.clone();
    with_empty["accessibility_state_id"] = json!("");
    assert!(validate_task_method_params("execute_action", &with_empty).is_err());

    let raw_with_empty = json!({
        "observation_id": "obs-1",
        "accessibility_state_id": "",
        "action": {
            "action": "click",
            "input_kind": "raw_input",
            "intent": "ordinary_edit",
            "x": 10,
            "y": 20
        }
    });
    assert_eq!(
        validate_task_method_params("execute_action", &raw_with_empty),
        Ok(())
    );
}

#[rstest]
fn execute_batch_validation_enforces_bounds_and_post_snapshot_options() {
    let valid = json!({
        "observation_id": "obs-1",
        "actions": [
            {
                "action": "set_text",
                "input_kind": "semantic",
                "intent": "ordinary_edit",
                "element_token": "tok-1",
                "text": "hello"
            },
            {
                "action": "click",
                "input_kind": "semantic",
                "intent": "ordinary_edit",
                "element_token": "tok-2"
            }
        ],
        "settle_ms": 150,
        "post_snapshot": {
            "mode": "semantic",
            "scope": "document",
            "diff": true
        }
    });
    assert_eq!(validate_task_method_params("execute_batch", &valid), Ok(()));

    let mut too_long_settle = valid.clone();
    too_long_settle["settle_ms"] = json!(2500);
    assert!(validate_task_method_params("execute_batch", &too_long_settle).is_err());

    let mut empty_actions = valid.clone();
    empty_actions["actions"] = json!([]);
    assert!(validate_task_method_params("execute_batch", &empty_actions).is_err());

    let mut bad_scope = valid.clone();
    bad_scope["post_snapshot"]["scope"] = json!("invalid");
    assert!(validate_task_method_params("execute_batch", &bad_scope).is_err());

    for invalid_full in [
        json!({"mode": "full", "scope": "document"}),
        json!({"mode": "full", "diff": true}),
        json!({"mode": "full", "disable_diff": true}),
    ] {
        let mut full_batch = valid.clone();
        full_batch["post_snapshot"] = invalid_full;
        assert!(validate_task_method_params("execute_batch", &full_batch).is_err());
    }
}

#[rstest]
#[tokio::test]
async fn validation_errors_include_expected_example_for_start_find_action_and_batch() {
    let mut server = test_server();

    let start_err = server
        .call_tool(json!({"name": "start_task", "arguments": {"application_label": ""}}))
        .await
        .unwrap();
    assert_eq!(start_err["isError"], true);
    assert!(start_err["structuredContent"]["expected_example"]["allowed_methods"].is_array());

    for (method, params, expected_msg) in [
        ("find", json!({}), "find requires params.query object"),
        (
            "execute_action",
            json!({"observation_id": "obs-1"}),
            "execute_action requires params.action",
        ),
        (
            "execute_batch",
            json!({"observation_id": "obs-1", "actions": []}),
            "execute_batch requires 1..=",
        ),
    ] {
        let err = server
            .call_tool(json!({
                "name": "dcc_cua_task_call",
                "arguments": {
                    "task_id": "missing-task",
                    "method": method,
                    "params": params
                }
            }))
            .await
            .unwrap();
        assert_eq!(err["isError"], true);
        let msg = err["content"][0]["text"].as_str().unwrap_or_default();
        assert!(
            msg.contains(expected_msg),
            "expected '{expected_msg}' in error text for {method}, got: {msg}"
        );
        assert!(
            !msg.contains("missing-task"),
            "validation should fail before missing-task lookup for {method}: {msg}"
        );
        assert_eq!(
            err["structuredContent"]["expected_example"]["method"],
            method
        );
    }
}

#[rstest]
#[tokio::test]
async fn browser_validation_errors_run_after_task_authorization() {
    let (session, host) = cleanup_mock_session(None).await;
    let mut server = test_server();
    let mut task = browser_task();
    task["allowed_methods"] = json!([
        "browser_snapshot",
        "browser_navigate",
        "browser_type"
    ]);
    let prepared = server.prepare_task(task).unwrap();
    let task_id = prepared["task_id"].as_str().unwrap().to_owned();
    server.proposals.get_mut(&task_id).unwrap().session = Some(session);

    for (method, params, expected_msg) in [
        (
            "browser_snapshot",
            json!({}),
            "browser_snapshot requires params.request object",
        ),
        (
            "browser_navigate",
            json!({}),
            "browser_navigate requires params.request object",
        ),
        (
            "browser_navigate",
            json!({"request":{"url":"https://example.com"}}),
            "missing field `target_id`",
        ),
    ] {
        let err = server
            .call_tool(json!({
                "name": "dcc_cua_task_call",
                "arguments": {
                    "task_id": task_id.clone(),
                    "method": method,
                    "params": params
                }
            }))
            .await
            .unwrap();
        assert_eq!(err["isError"], true);
        let msg = err["content"][0]["text"].as_str().unwrap_or_default();
        assert!(msg.contains(expected_msg), "{msg}");
        assert_eq!(
            err["structuredContent"]["expected_example"]["method"],
            method
        );
    }

    host.abort();
}
