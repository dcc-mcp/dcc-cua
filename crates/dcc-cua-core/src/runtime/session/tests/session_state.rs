use super::*;
use crate::runtime::session_status::{native_window_session_state, window_session_state};
use rstest::rstest;

#[rstest]
fn native_session_state_reports_its_own_lifecycle_and_feedback() {
    let native = json!({"exists": true, "process_id": 42, "window_handle": 7});
    let state =
        native_window_session_state(native.clone(), "pixels", json!({"state":"visual_only"}))
            .unwrap();
    assert_eq!(state["structuredContent"]["active"], true);
    assert_eq!(state["structuredContent"]["native_window"], native);
    assert_eq!(state["structuredContent"]["effective_scope"], "window");
    assert_eq!(
        state["structuredContent"]["lifecycle_source"],
        "host_exact_window_binding"
    );
    assert_eq!(
        native_window_session_state(json!({"exists": false}), "pixels", Value::Null)
            .unwrap_err()
            .code,
        ComputerUseErrorCode::TargetUnavailable
    );
}

#[rstest]
fn lifecycle_state_retains_the_host_window_contract_and_its_source() {
    let receipt = json!({
        "content": [{"type": "text", "text": "Session is active."}],
        "structuredContent": {
            "session": "owned-state", "state": "active", "cursor_visible": false,
            "recording_active": false, "expires_in_seconds": 123
        }
    });
    let state = window_session_state(receipt.clone(), "owned-state").unwrap();
    let fields = &state["structuredContent"];
    assert_eq!(fields["effective_scope"], "window");
    assert_eq!(fields["desktop_capture_authorized"], false);
    assert_eq!(fields["desktop_unlocked"], false);
    assert_eq!(fields["capture_scope_source"], "host_exact_window_binding");
    assert_eq!(fields["cursor_visible"], false);
    assert_eq!(fields["expires_in_seconds"], 123);
    assert_eq!(state["content"], receipt["content"]);
}

#[rstest]
#[case(json!({}), ComputerUseErrorCode::TargetUnavailable)]
#[case(json!({"session": "foreign", "state": "active"}), ComputerUseErrorCode::TargetUnavailable)]
#[case(json!({"session": "owned-state", "state": "ending"}), ComputerUseErrorCode::TargetUnavailable)]
#[case(json!({"session": "owned-state", "state": "active", "active": false}), ComputerUseErrorCode::TargetUnavailable)]
#[case(json!({"session": "owned-state", "state": "active", "capture_scope": "auto"}), ComputerUseErrorCode::TargetUnavailable)]
#[case(json!({"session": "owned-state", "state": "active", "effective_scope": "desktop"}), ComputerUseErrorCode::TargetUnavailable)]
#[case(json!({"session": "owned-state", "state": "active", "desktop_capture_authorized": true}), ComputerUseErrorCode::TargetUnavailable)]
#[case(json!({"session": "owned-state", "state": "active", "desktop_unlocked": "false"}), ComputerUseErrorCode::TargetUnavailable)]
#[case(Value::Null, ComputerUseErrorCode::BackendUnavailable)]
fn malformed_foreign_or_broader_lifecycle_receipts_cannot_publish_window_state(
    #[case] receipt: Value,
    #[case] expected: ComputerUseErrorCode,
) {
    let error =
        window_session_state(json!({"structuredContent": receipt}), "owned-state").unwrap_err();
    assert_eq!(error.code, expected);
}

#[rstest]
fn ordinary_action_keeps_diff_baseline_but_clears_authorization_tree() {
    let driver = ComputerUseDriver::create().unwrap();
    let mut session = driver
        .session(
            ComputerUseTargetScope {
                process_id: Some(42),
                window_handle: Some(77),
                window_title: None,
            },
            "Test DCC",
            "session-diff-baseline",
        )
        .unwrap();
    let tree = json!({
        "snapshot_id": "snapshot-1",
        "elements": [{"element_index": 0, "element_token": "t:0", "role": "Edit", "name": "Email"}],
    });
    let tree = std::sync::Arc::new(tree);
    session.last_accessibility_snapshot = Some(tree.clone());
    session.diff_baseline = Some((42, 77, tree.clone()));

    // A normal mutating action invalidates action-scoped evidence and the
    // authorization tree, but must retain the incremental diff baseline so a
    // follow-up snapshot still reports a delta instead of the full tree.
    session.invalidate_action_observations();

    assert!(session.last_accessibility_snapshot.is_none());
    assert_eq!(session.diff_baseline, Some((42, 77, tree)));
}
