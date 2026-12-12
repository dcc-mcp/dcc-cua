use super::*;
use rstest::rstest;

#[rstest]
#[case("find", json!({"method": "find", "params": {"session_id": "s1"}}))]
#[case("execute_action", json!({"method": "execute_action", "params": {"observation_id": "o1"}}))]
#[case("execute_batch", json!({"method": "execute_batch", "params": {"observation_id": "o1"}}))]
fn invalid_request_frame_includes_expected_example_hint(
    #[case] method: &str,
    #[case] payload: Value,
) {
    let bytes = serde_json::to_vec(&payload).expect("serialize payload");
    let err = match crate::wire::parse_request_frame_with_hint(&bytes) {
        Ok(_) => panic!("expected invalid request"),
        Err(err) => err,
    };
    let response =
        crate::wire::error_response_with_hint("invalid_request", err.message, err.expected_example);
    assert_eq!(response["code"], "invalid_request");
    assert_eq!(response["expected_example"]["method"], method);
}

#[rstest]
fn semantic_execute_action_allows_omitted_or_null_accessibility_state_id() {
    for state_field in [None, Some(Value::Null)] {
        let mut params = json!({
            "session_id": "session-1",
            "task_grant_id": "grant-1",
            "window_capability": "capability-1",
            "observation_id": "obs-1",
            "action": {
                "action": "click",
                "input_kind": "semantic",
                "intent": "ordinary_edit",
                "element_token": "tok-1"
            }
        });
        if let Some(value) = state_field {
            params["accessibility_state_id"] = value;
        }
        let parsed: Request = serde_json::from_value(json!({
            "method": "execute_action",
            "params": params
        }))
        .expect("parse semantic execute_action without accessibility_state_id");
        assert!(matches!(
            parsed,
            Request::ExecuteAction {
                accessibility_state_id,
                ..
            } if accessibility_state_id.is_empty()
        ));
    }
}

#[rstest]
#[tokio::test]
async fn semantic_execute_action_resolves_or_rejects_accessibility_state_id() {
    let driver = ComputerUseDriver::create().unwrap();
    let mut sessions = ConnectionSessions::default();
    let mut host = cached_host_session(&driver);
    host.latest_observation_id = Some("obs-1".into());
    host.latest_accessibility_state_id = Some("obs-1".into());
    sessions.windows.insert("session-1".into(), host);

    let mut snapshot_transport = Some(SnapshotTransport::BinaryFrame);
    let mut desktop_shared_image = None;
    let cancellation_registry = Arc::new(Mutex::new(HashMap::new()));

    // Mismatched explicit accessibility_state_id still fails closed.
    let mismatch_err = handle_request(
        &driver,
        &mut sessions,
        &mut snapshot_transport,
        &mut desktop_shared_image,
        &cancellation_registry,
        serde_json::from_value(json!({
            "method": "execute_action",
            "params": {
                "session_id": "session-1",
                "task_grant_id": "grant-1",
                "window_capability": "capability-1",
                "observation_id": "obs-1",
                "accessibility_state_id": "wrong-state",
                "action": {
                    "action": "click",
                    "input_kind": "semantic",
                    "intent": "ordinary_edit",
                    "element_token": "old-token"
                }
            }
        }))
        .unwrap(),
    )
    .await
    .unwrap_err();
    assert_stale_observation(mismatch_err, "latest accessibility_state_id");

    // Omitted accessibility_state_id when session has no accessibility state fails closed.
    sessions
        .windows
        .get_mut("session-1")
        .unwrap()
        .latest_accessibility_state_id = None;
    let missing_err = handle_request(
        &driver,
        &mut sessions,
        &mut snapshot_transport,
        &mut desktop_shared_image,
        &cancellation_registry,
        serde_json::from_value(json!({
            "method": "execute_action",
            "params": {
                "session_id": "session-1",
                "task_grant_id": "grant-1",
                "window_capability": "capability-1",
                "observation_id": "obs-1",
                "action": {
                    "action": "click",
                    "input_kind": "semantic",
                    "intent": "ordinary_edit",
                    "element_token": "old-token"
                }
            }
        }))
        .unwrap(),
    )
    .await
    .unwrap_err();
    assert_stale_observation(missing_err, "latest accessibility_state_id");
}

#[rstest]
#[tokio::test]
async fn execute_batch_validates_bounds_and_policy_fail_closed() {
    let driver = ComputerUseDriver::create().unwrap();
    let mut sessions = ConnectionSessions::default();
    let mut host = cached_host_session(&driver);
    host.latest_observation_id = Some("obs-1".into());
    host.latest_accessibility_state_id = Some("obs-1".into());
    host.latest_accessibility_root = Some(json!({
        "elements": [
            {"element_token": "tok-deny", "policy_tier": "hard_denied", "policy_category": "account_security"}
        ]
    }));
    sessions.windows.insert("session-1".into(), host);

    let mut snapshot_transport = Some(SnapshotTransport::BinaryFrame);
    let mut desktop_shared_image = None;
    let cancellation_registry = Arc::new(Mutex::new(HashMap::new()));

    // Empty actions rejected.
    let empty_err = handle_request(
        &driver,
        &mut sessions,
        &mut snapshot_transport,
        &mut desktop_shared_image,
        &cancellation_registry,
        serde_json::from_value(json!({
            "method": "execute_batch",
            "params": {
                "session_id": "session-1",
                "task_grant_id": "grant-1",
                "window_capability": "capability-1",
                "observation_id": "obs-1",
                "actions": []
            }
        }))
        .unwrap(),
    )
    .await
    .unwrap_err();
    assert!(empty_err.to_string().contains("1..=16"));

    // Oversize settle_ms rejected.
    let settle_err = handle_request(
        &driver,
        &mut sessions,
        &mut snapshot_transport,
        &mut desktop_shared_image,
        &cancellation_registry,
        serde_json::from_value(json!({
            "method": "execute_batch",
            "params": {
                "session_id": "session-1",
                "task_grant_id": "grant-1",
                "window_capability": "capability-1",
                "observation_id": "obs-1",
                "settle_ms": 9999,
                "actions": [{
                    "action": "click",
                    "input_kind": "semantic",
                    "intent": "ordinary_edit",
                    "element_token": "tok-deny"
                }]
            }
        }))
        .unwrap(),
    )
    .await
    .unwrap_err();
    assert!(settle_err.to_string().contains("settle_ms"));

    // Hard-denied step inside batch returns structured denial before running any action.
    let (denied_resp, _) = handle_request(
        &driver,
        &mut sessions,
        &mut snapshot_transport,
        &mut desktop_shared_image,
        &cancellation_registry,
        serde_json::from_value(json!({
            "method": "execute_batch",
            "params": {
                "session_id": "session-1",
                "task_grant_id": "grant-1",
                "window_capability": "capability-1",
                "observation_id": "obs-1",
                "actions": [{
                    "action": "click",
                    "input_kind": "semantic",
                    "intent": "ordinary_edit",
                    "element_token": "tok-deny"
                }]
            }
        }))
        .unwrap(),
    )
    .await
    .unwrap();
    assert_eq!(denied_resp["type"], "action_batch_completed");
    assert_eq!(denied_resp["success"], false);
    assert_eq!(denied_resp["completed_steps"], 0);
    assert_eq!(denied_resp["failed_index"], 0);

    // Invalid action shape on step 1 (x without y) fails in preflight before any step runs.
    let shape_err = handle_request(
        &driver,
        &mut sessions,
        &mut snapshot_transport,
        &mut desktop_shared_image,
        &cancellation_registry,
        serde_json::from_value(json!({
            "method": "execute_batch",
            "params": {
                "session_id": "session-1",
                "task_grant_id": "grant-1",
                "window_capability": "capability-1",
                "observation_id": "obs-1",
                "actions": [
                    {
                        "action": "move",
                        "input_kind": "raw_input",
                        "intent": "ordinary_edit",
                        "x": 10.0,
                        "y": 20.0
                    },
                    {
                        "action": "move",
                        "input_kind": "raw_input",
                        "intent": "ordinary_edit",
                        "x": 15.0
                    }
                ]
            }
        }))
        .unwrap(),
    )
    .await
    .unwrap_err();
    assert!(
        shape_err.to_string().contains("x and y"),
        "unexpected shape_err: {shape_err:?}"
    );

    // post_snapshot mode=full rejects document/chrome scope and diff options.
    let full_err = handle_request(
        &driver,
        &mut sessions,
        &mut snapshot_transport,
        &mut desktop_shared_image,
        &cancellation_registry,
        serde_json::from_value(json!({
            "method": "execute_batch",
            "params": {
                "session_id": "session-1",
                "task_grant_id": "grant-1",
                "window_capability": "capability-1",
                "observation_id": "obs-1",
                "post_snapshot": {"mode": "full", "scope": "document", "diff": true},
                "actions": [{
                    "action": "click",
                    "input_kind": "raw_input",
                    "intent": "ordinary_edit",
                    "x": 10.0,
                    "y": 20.0
                }]
            }
        }))
        .unwrap(),
    )
    .await
    .unwrap_err();
    assert!(full_err.to_string().contains("mode=full"));
}

#[rstest]
#[tokio::test]
async fn execute_batch_returns_structured_receipt_on_first_dispatched_error_and_distinguishes_outcomes()
 {
    let driver = ComputerUseDriver::create().unwrap();
    let mut sessions = ConnectionSessions::default();
    let mut host = cached_host_session(&driver);
    host.latest_observation_id = Some("obs-1".into());
    host.latest_accessibility_state_id = Some("obs-1".into());
    sessions.windows.insert("session-1".into(), host);

    let mut snapshot_transport = Some(SnapshotTransport::BinaryFrame);
    let mut desktop_shared_image = None;
    let cancellation_registry = Arc::new(Mutex::new(HashMap::new()));

    // First dispatched step returns Err (e.g. BackendUnavailable because cached_host_session's
    // underlying ComputerUseSession is inactive); execute_batch returns a structured receipt
    // preserving failed_index: 0, results: [], typed code/error, and refused outcome distinction.
    let (resp, _) = handle_request(
        &driver,
        &mut sessions,
        &mut snapshot_transport,
        &mut desktop_shared_image,
        &cancellation_registry,
        serde_json::from_value(json!({
            "method": "execute_batch",
            "params": {
                "session_id": "session-1",
                "task_grant_id": "grant-1",
                "window_capability": "capability-1",
                "observation_id": "obs-1",
                "actions": [{
                    "action": "move",
                    "input_kind": "raw_input",
                    "intent": "ordinary_edit",
                    "x": 10.0,
                    "y": 20.0
                }]
            }
        }))
        .unwrap(),
    )
    .await
    .unwrap();
    assert_eq!(resp["type"], "action_batch_completed");
    assert_eq!(resp["success"], false);
    assert_eq!(resp["completed_steps"], 0);
    assert_eq!(resp["failed_index"], 0);
    assert_eq!(resp["results"], json!([]));
    assert_eq!(resp["code"], "backend_unavailable");
    assert_eq!(resp["error"], "backend_unavailable");
    assert_eq!(resp["step_dispatched"], true);
    assert_eq!(resp["step_outcome"], "refused");
    assert_eq!(resp["action_attempted"], false);
    assert_eq!(resp["completion_unknown"], false);
    assert_eq!(resp["observation_required"], true);
}

#[rstest]
fn batch_error_classifier_preserves_post_dispatch_result_conversion_outcome() {
    let conversion_err = HostError::ComputerUse(ComputerUseError::new(
        ComputerUseErrorCode::CaptureFailed,
        "CUA native tool returned an empty image",
    ));
    let receipt = crate::request_handler::action_batch::classify_batch_step_error_response(
        0,
        0,
        &[],
        &conversion_err,
        true,
        150,
    );
    assert_eq!(receipt["type"], "action_batch_completed");
    assert_eq!(receipt["success"], false);
    assert_eq!(receipt["failed_index"], 0);
    assert_eq!(receipt["code"], "capture_failed");
    assert_eq!(receipt["step_dispatched"], true);
    assert_eq!(receipt["step_outcome"], "execution_failed");
    assert_eq!(receipt["action_attempted"], true);
    assert_eq!(receipt["completion_unknown"], false);

    let unknown_err = HostError::ComputerUse(ComputerUseError::new(
        ComputerUseErrorCode::CompletionUnknown,
        "action response lost",
    ));
    let unknown_receipt = crate::request_handler::action_batch::classify_batch_step_error_response(
        1,
        1,
        &[json!({"step_index": 0, "success": true})],
        &unknown_err,
        true,
        150,
    );
    assert_eq!(unknown_receipt["step_outcome"], "completion_unknown");
    assert_eq!(unknown_receipt["action_attempted"], true);
    assert_eq!(unknown_receipt["completion_unknown"], true);
}

#[rstest::rstest]
fn batch_unsuccessful_step_classifier_distinguishes_attempted_uncertain_and_rejected() {
    use crate::request_handler::action_batch::classify_unsuccessful_batch_step_result;
    use dcc_cua_core::{ComputerUseToolResult, ComputerUseToolStatus};
    use serde_json::{Value, json};

    let rejected_with = |label: &str, value: Value| ComputerUseToolResult {
        status: ComputerUseToolStatus::Rejected,
        value,
        text: label.into(),
        images: Vec::new(),
        degraded: false,
    };

    let rejected = rejected_with("rejected", json!({"success": false}));
    assert_eq!(
        classify_unsuccessful_batch_step_result(&rejected),
        ("rejected", json!(false), false)
    );

    let noop = rejected_with(
        "noop",
        json!({
            "backend": "windows_uia",
            "success": false,
            "error": "set_value_noop",
            "action_executed": true
        }),
    );
    assert_eq!(
        classify_unsuccessful_batch_step_result(&noop),
        ("execution_failed", json!(true), false)
    );

    let wrapped_noop = rejected_with(
        "wrapped noop",
        json!({"windows_uia": {"action_executed": true}}),
    );
    assert_eq!(
        classify_unsuccessful_batch_step_result(&wrapped_noop),
        ("execution_failed", json!(true), false)
    );

    let drag_cleanup_failed = rejected_with(
        "drag cleanup failed",
        json!({
            "delivery": {
                "mode": "foreground",
                "input_sent": true,
                "path_sent": true,
                "completion_known": false
            }
        }),
    );
    assert_eq!(
        classify_unsuccessful_batch_step_result(&drag_cleanup_failed),
        ("completion_unknown", json!(true), true)
    );

    let wrapped_drag_cleanup_failed = rejected_with(
        "wrapped drag cleanup failed",
        json!({
            "success": false,
            "cua": {
                "delivery": {
                    "mode": "foreground",
                    "input_sent": true,
                    "path_sent": true,
                    "completion_known": false
                }
            }
        }),
    );
    assert_eq!(
        classify_unsuccessful_batch_step_result(&wrapped_drag_cleanup_failed),
        ("completion_unknown", json!(true), true)
    );

    let uncertain_delivery =
        rejected_with("uncertain", json!({"delivery": {"mode": "foreground"}}));
    assert_eq!(
        classify_unsuccessful_batch_step_result(&uncertain_delivery),
        ("completion_unknown", Value::Null, true)
    );

    let pre_dispatch_delivery = rejected_with(
        "pre-dispatch rejected",
        json!({
            "delivery": {
                "input_sent": false,
                "path_sent": false,
                "completion_known": false
            }
        }),
    );
    assert_eq!(
        classify_unsuccessful_batch_step_result(&pre_dispatch_delivery),
        ("rejected", json!(false), false)
    );
}
