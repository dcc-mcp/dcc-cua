use super::*;
use rstest::rstest;

#[rstest]
#[tokio::test]
async fn suppress_upstream_cursor_marker_toggles_and_rejects_active_session() {
    let (mut session, _) = counting_session();
    session.active = false;
    session.upstream_session_state = UpstreamSessionState::Inactive;

    session.set_suppress_upstream_cursor_marker(true).unwrap();
    assert_eq!(session.marker.backend, "dcc-buddy");
    assert!(!session.marker.visible);

    session.set_suppress_upstream_cursor_marker(false).unwrap();
    assert_eq!(session.marker.backend, "cua-driver-sdk");

    session.active = true;
    let error = session
        .set_suppress_upstream_cursor_marker(true)
        .unwrap_err();
    assert_eq!(error.code, ComputerUseErrorCode::InvalidAction);
}

#[rstest]
#[tokio::test]
async fn disable_session_marker_propagates_tool_failure_and_cleans_up_session() {
    let (mut session, _, names) = counting_session_with_completion(false);
    session.driver.upstream_cursor_renderer_enabled = true;
    let error = disable_session_marker(&session.driver, &session.session_id, "suppress CUA marker")
        .await
        .unwrap_err();

    assert!(error.message.contains("suppress CUA marker"));
    let recorded = names.lock().expect("read remote tool names").clone();
    assert_eq!(
        recorded,
        vec![
            "set_agent_cursor_enabled".to_string(),
            "end_session".to_string()
        ]
    );
}

#[rstest]
#[tokio::test]
async fn restore_upstream_cursor_marker_reenables_native_marker() {
    let (mut session, _, names) = counting_session_with_names();
    session.driver.upstream_cursor_renderer_enabled = true;
    session.active = false;
    session.upstream_session_state = UpstreamSessionState::Inactive;
    session.set_suppress_upstream_cursor_marker(true).unwrap();
    session.active = true;
    session.upstream_session_state = UpstreamSessionState::Active;

    session.restore_upstream_cursor_marker().await.unwrap();

    assert!(!session.suppress_upstream_cursor_marker);
    assert_eq!(session.marker.backend, "cua-driver-sdk");
    assert!(session.marker.visible);
    let recorded = names.lock().expect("read remote tool names").clone();
    assert_eq!(
        recorded,
        vec![
            "set_agent_cursor_enabled".to_string(),
            "set_agent_cursor_motion".to_string()
        ]
    );
}
