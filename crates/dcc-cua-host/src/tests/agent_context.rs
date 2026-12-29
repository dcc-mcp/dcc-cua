use crate::AgentContext;
use rstest::rstest;

#[rstest]
fn feedback_follows_logical_thread_and_exact_window_only() {
    let key = |thread, pid, hwnd| {
        AgentContext::window_feedback(thread, pid, hwnd)
            .unwrap()
            .session_id
    };
    let owner = key("opaque-thread", 2, 3);
    assert_eq!(owner, key(" opaque-thread ", 2, 3));
    assert_ne!(owner, key("different", 2, 3));
    assert_ne!(owner, key("opaque-thread", 4, 3));
    assert_ne!(owner, key("opaque-thread", 2, 4));
    assert!(!owner.contains("opaque-thread"));
    assert!(AgentContext::window_feedback("", 2, 3).is_none());
    assert!(AgentContext::window_feedback("x", 0, 3).is_none());
}

#[rstest]
fn dispatch_roles_round_trip_with_or_without_a_companion() {
    for role in [
        "lead", "model", "rig", "skin", "anim", "param", "lookdev", "code",
    ] {
        let context: AgentContext = serde_json::from_value(serde_json::json!({
            "session_id":"test-session","role":role
        }))
        .unwrap();
        assert_eq!(serde_json::to_value(context).unwrap()["role"], role);
    }
    assert!(
        serde_json::from_value::<AgentContext>(serde_json::json!({
            "session_id":"test-session","role":"unknown"
        }))
        .is_err()
    );
}

#[cfg(not(feature = "companion"))]
#[rstest]
fn standalone_host_never_connects_or_claims_overlay_ownership() {
    use crate::request_handler::buddy;
    let mut sessions = crate::ConnectionSessions::default();
    assert!(!buddy::connection_feedback_enabled());
    assert!(!sessions.allow_buddy_reconnect);
    assert!(!sessions.ensure_buddy_connected());
    assert!(sessions.last_buddy_connect_attempt.is_none());
    let client = buddy::connect();
    assert!(!client.is_connected());
    assert!(!buddy::emit_desktop_session_start(
        &client,
        "connection",
        "session"
    ));
    assert!(!buddy::emit_window_session_start(
        &client,
        "connection",
        "session",
        12,
        34,
        "fixture",
        &serde_json::json!({})
    ));
    assert!(buddy::OverlayYieldGuard::yield_desktop(&client).is_none());
    assert!(buddy::ObserveGuard::begin(&client, "session", None).is_none());
}
