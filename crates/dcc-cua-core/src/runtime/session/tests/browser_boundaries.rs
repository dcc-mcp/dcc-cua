use super::super::browser::{BROWSER_TOOL_CALL_TIMEOUT, browser_tool_timeout};
use super::super::ensure_target_available_for_bootstrap_activation;
use crate::ComputerUseErrorCode;
use rstest::rstest;
use serde_json::{Value, json};
use std::time::Duration;

use crate::runtime::INPUT_CALL_TIMEOUT;
use crate::window_target::WindowTarget;

#[cfg(feature = "test-support")]
#[rstest]
#[tokio::test]
async fn browser_snapshot_refresh_allows_an_explicit_navigation_retry() {
    use crate::{ComputerUseErrorPhase, ComputerUseInputState};
    use std::sync::atomic::Ordering;

    let (mut session, calls, names) = super::counting_session_with_names();
    session.synthetic_test_session = true;
    let navigation = json!({
        "target_id": "target-1", "tab_id": "tab-1", "url": "https://example.com"
    });
    let error = session
        .call_browser_tool("browser_navigate", navigation.clone())
        .await
        .unwrap_err();
    assert_eq!(error.code, ComputerUseErrorCode::SessionRefreshRequired);
    let details = super::structured_error_details(&error);
    assert_eq!(details.phase, Some(ComputerUseErrorPhase::PreDispatch));
    assert_eq!(details.input_sent, Some(ComputerUseInputState::NotSent));
    assert_eq!(details.blind_retry, Some(false));
    assert_eq!(details.fresh_observation_required, Some(true));
    assert_eq!(calls.load(Ordering::SeqCst), 0);

    // BrowserSession::snapshot routes the public browser_snapshot to this read.
    session
        .call_browser_tool("get_browser_state", json!({}))
        .await
        .expect("fresh browser snapshot");
    let snapshot_calls = names.lock().unwrap().clone();
    assert_eq!(snapshot_calls[0], "start_session");
    assert!(
        snapshot_calls
            .iter()
            .any(|name| name == "get_browser_state")
    );
    assert!(!snapshot_calls.iter().any(|name| name == "browser_navigate"));
    assert!(session.last_upstream_session_refresh.is_some());

    session
        .call_browser_tool("browser_navigate", navigation)
        .await
        .expect("explicit navigation retry after successful snapshot");
    let names = names.lock().unwrap();
    assert_eq!(
        names.iter().filter(|name| *name == "start_session").count(),
        1
    );
    assert_eq!(
        names
            .iter()
            .filter(|name| *name == "browser_navigate")
            .count(),
        1
    );
}

#[rstest]
#[case("browser_navigate", json!({}))]
#[case("browser_click", json!({}))]
#[case("browser_type", json!({}))]
#[tokio::test]
async fn browser_refresh_guidance_names_the_refused_method(
    #[case] method: &str,
    #[case] arguments: Value,
) {
    let (mut session, _) = super::counting_session();
    let error = session
        .call_browser_tool(method, arguments)
        .await
        .unwrap_err();
    assert_eq!(error.code, ComputerUseErrorCode::SessionRefreshRequired);
    assert!(
        error
            .message
            .contains("browser_snapshot with params.request")
    );
    assert!(
        error
            .message
            .contains(&format!("retry {method} only after"))
    );
}

#[rstest]
#[case(true, false, true)]
#[case(false, true, true)]
#[case(false, false, false)]
fn bootstrap_activation_allows_only_the_explicit_minimized_recovery_path(
    #[case] is_minimized: bool,
    #[case] is_on_screen: bool,
    #[case] accepted: bool,
) {
    let target = WindowTarget {
        pid: 42,
        window_id: 77,
        title: "Test DCC".into(),
        app_name: "test.exe".into(),
        bounds: [0, 0, 800, 600],
        is_foreground: false,
        is_minimized,
        is_on_screen,
        z_index: None,
    };

    let result = ensure_target_available_for_bootstrap_activation(&target);
    assert_eq!(result.is_ok(), accepted);
    if let Err(error) = result {
        assert_eq!(error.code, ComputerUseErrorCode::TargetUnavailable);
    }
}

#[rstest]
#[case("browser_prepare", json!({}), BROWSER_TOOL_CALL_TIMEOUT)]
#[case("get_browser_state", json!({}), BROWSER_TOOL_CALL_TIMEOUT)]
#[case(
    "get_browser_state",
    json!({"target_id": "target-1"}),
    BROWSER_TOOL_CALL_TIMEOUT
)]
#[case("browser_click", json!({}), BROWSER_TOOL_CALL_TIMEOUT)]
#[case("browser_type", json!({}), BROWSER_TOOL_CALL_TIMEOUT)]
#[case("browser_snapshot", json!({}), BROWSER_TOOL_CALL_TIMEOUT)]
#[case("list_windows", json!({}), INPUT_CALL_TIMEOUT)]
fn browser_binding_timeout_covers_the_bounded_existing_profile_reconnect(
    #[case] name: &str,
    #[case] arguments: Value,
    #[case] expected: Duration,
) {
    let object = arguments.as_object().expect("browser tool arguments");
    assert_eq!(browser_tool_timeout(name, object), expected);
    assert!(BROWSER_TOOL_CALL_TIMEOUT > Duration::from_secs(32));
}
