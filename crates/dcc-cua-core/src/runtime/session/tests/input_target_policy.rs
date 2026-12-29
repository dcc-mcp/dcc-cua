use super::super::input_target_policy::reject_ambiguous_embedded_browser_navigation;
use super::*;
use rstest::rstest;

fn target(app_name: &str) -> WindowTarget {
    WindowTarget {
        pid: 42,
        window_id: 84,
        title: "Test window".into(),
        app_name: app_name.into(),
        bounds: [0, 0, 800, 600],
        is_on_screen: true,
        is_minimized: false,
        z_index: Some(0),
        is_foreground: true,
    }
}

#[rstest]
fn codex_app_shell_rejects_unscoped_url_typing() {
    let action = ComputerUseAction {
        action: "type".into(),
        text: Some("https://example.test/document".into()),
        delivery_mode: Some("foreground".into()),
        ..ComputerUseAction::default()
    };
    let error = reject_ambiguous_embedded_browser_navigation(&action, &target("ChatGPT.exe"))
        .expect_err("unscoped URL input into the Codex shell must fail closed");
    assert_eq!(error.code, ComputerUseErrorCode::InvalidAction);
    assert!(error.message.contains("semantic browser address element"));
}

#[rstest]
fn explicit_or_non_codex_text_targets_remain_available() {
    let explicit = ComputerUseAction {
        action: "type".into(),
        element_index: Some(7),
        text: Some("https://example.test/document".into()),
        ..ComputerUseAction::default()
    };
    assert!(
        reject_ambiguous_embedded_browser_navigation(&explicit, &target("ChatGPT.exe")).is_ok()
    );

    let unscoped_browser = ComputerUseAction {
        action: "type".into(),
        text: Some("https://example.test/document".into()),
        ..ComputerUseAction::default()
    };
    assert!(
        reject_ambiguous_embedded_browser_navigation(&unscoped_browser, &target("chrome.exe"))
            .is_ok()
    );
}

#[derive(Clone)]
struct StartupPolicyChannel {
    app_name: &'static str,
    fail_start_session: bool,
    failed_cleanups: usize,
    calls: Arc<Mutex<Vec<String>>>,
}

impl DriverEnvelopeChannel for StartupPolicyChannel {
    fn negotiate<'life0, 'async_trait>(
        &'life0 self,
    ) -> Pin<
        Box<dyn Future<Output = Result<DriverChannelCapabilities, String>> + Send + 'async_trait>,
    >
    where
        'life0: 'async_trait,
        Self: 'async_trait,
    {
        Box::pin(async move {
            Ok(DriverChannelCapabilities {
                minimum_envelope_version: DRIVER_ENVELOPE_VERSION,
                maximum_envelope_version: DRIVER_ENVELOPE_VERSION,
                supports_cancellation: true,
            })
        })
    }

    fn exchange<'life0, 'async_trait>(
        &'life0 self,
        request: DriverRequestEnvelope,
    ) -> Pin<Box<dyn Future<Output = Result<DriverResponseEnvelope, String>> + Send + 'async_trait>>
    where
        'life0: 'async_trait,
        Self: 'async_trait,
    {
        Box::pin(async move {
            let name = request.name.unwrap_or_default();
            self.calls.lock().unwrap().push(name.clone());
            if name == "start_session" && self.fail_start_session {
                return Ok(DriverResponseEnvelope {
                    envelope_version: DRIVER_ENVELOPE_VERSION,
                    request_id: request.request_id,
                    ok: false,
                    result: None,
                    error: Some("simulated start_session failure".into()),
                    error_code: Some("backend_unavailable".into()),
                    completion_known: false,
                });
            }
            let structured = if name == "end_session" {
                let attempt = self
                    .calls
                    .lock()
                    .unwrap()
                    .iter()
                    .filter(|c| *c == "end_session")
                    .count();
                json!({"session":"startup-policy-session", "active":attempt <= self.failed_cleanups})
            } else if name == "list_windows" {
                json!({
                    "windows": [{
                        "pid": 42,
                        "window_id": 77,
                        "title": "Sample window",
                        "app_name": self.app_name,
                        "bounds": {"x": 0, "y": 0, "width": 800, "height": 600},
                        "is_foreground": true,
                        "minimized": false,
                        "is_on_screen": true
                    }]
                })
            } else {
                json!({"success": true})
            };
            Ok(DriverResponseEnvelope {
                envelope_version: DRIVER_ENVELOPE_VERSION,
                request_id: request.request_id,
                ok: true,
                result: Some(json!({
                    "content": [{"type": "text", "text": "ok"}],
                    "structuredContent": structured,
                    "isError": false
                })),
                error: None,
                error_code: None,
                completion_known: true,
            })
        })
    }

    fn bind_session<'life0, 'async_trait>(
        &'life0 self,
        _options: TrustedSessionOptions,
    ) -> Pin<
        Box<
            dyn Future<Output = Result<Arc<dyn DriverEnvelopeChannel>, String>>
                + Send
                + 'async_trait,
        >,
    >
    where
        'life0: 'async_trait,
        Self: 'async_trait,
    {
        Box::pin(async move { Ok(Arc::new(self.clone()) as Arc<dyn DriverEnvelopeChannel>) })
    }

    fn close<'life0, 'async_trait>(
        &'life0 self,
    ) -> Pin<Box<dyn Future<Output = Result<(), String>> + Send + 'async_trait>>
    where
        'life0: 'async_trait,
        Self: 'async_trait,
    {
        Box::pin(async move { Ok(()) })
    }

    fn cancel<'life0, 'life1, 'async_trait>(
        &'life0 self,
        _request_id: &'life1 str,
    ) -> Pin<Box<dyn Future<Output = Result<(), String>> + Send + 'async_trait>>
    where
        'life0: 'async_trait,
        'life1: 'async_trait,
        Self: 'async_trait,
    {
        Box::pin(async move { Ok(()) })
    }

    fn authenticated_principal(&self) -> &str {
        "startup-policy-test"
    }

    fn connection_generation(&self) -> &str {
        "generation-1"
    }
}

fn startup_policy_session(
    app_name: &'static str,
    fail_start_session: bool,
) -> (ComputerUseSession, Arc<Mutex<Vec<String>>>) {
    startup_policy_session_with_cleanup(app_name, fail_start_session, 0)
}

fn startup_policy_session_with_cleanup(
    app_name: &'static str,
    fail_start_session: bool,
    failed_cleanups: usize,
) -> (ComputerUseSession, Arc<Mutex<Vec<String>>>) {
    let calls = Arc::new(Mutex::new(Vec::new()));
    let driver = CuaDriver::connect_remote(Arc::new(StartupPolicyChannel {
        app_name,
        fail_start_session,
        failed_cleanups,
        calls: Arc::clone(&calls),
    }))
    .expect("startup policy remote driver");
    let driver = ComputerUseDriver::from_driver((driver, false));
    let session = driver
        .session(
            ComputerUseTargetScope {
                process_id: Some(42),
                window_handle: None,
                window_title: None,
            },
            "Sample window",
            "startup-policy-session",
        )
        .expect("startup policy session");
    (session, calls)
}

#[rstest]
#[case("python.exe")]
#[case("pythonw.exe")]
#[case("python3.12.exe")]
fn policy_rejection_preserves_interpreter_restriction_and_marks_no_session(
    #[case] app_name: &'static str,
) {
    let (session, calls) = startup_policy_session(app_name, false);
    let error = session
        .validate_target_policy(&target(app_name))
        .map_err(confirm_startup_cleanup_not_needed)
        .expect_err("interpreter targets must stay rejected");
    assert_eq!(error.code, ComputerUseErrorCode::InvalidTarget);
    assert_eq!(
        error
            .details
            .as_ref()
            .and_then(|details| details.startup_cleanup_confirmed),
        Some(true)
    );
    assert!(!session.active);
    assert!(calls.lock().unwrap().is_empty());
}

#[cfg(not(windows))]
#[rstest]
#[case("python.exe")]
#[case("pythonw.exe")]
#[case("python3.12.exe")]
#[tokio::test]
async fn start_with_request_policy_rejection_confirms_no_session_was_created(
    #[case] app_name: &'static str,
) {
    let (mut session, calls) = startup_policy_session(app_name, false);
    let error = session
        .start_with_request(&ComputerUseSessionStartRequest::default())
        .await
        .expect_err("interpreter targets must stay rejected");
    assert_eq!(error.code, ComputerUseErrorCode::InvalidTarget);
    assert_eq!(
        error
            .details
            .as_ref()
            .and_then(|details| details.startup_cleanup_confirmed),
        Some(true)
    );
    assert!(!session.active);
    assert_eq!(*calls.lock().unwrap(), vec!["list_windows"]);
}

#[cfg(windows)]
#[rstest]
#[tokio::test]
async fn start_with_request_pre_session_resolution_failure_confirms_no_session_was_created() {
    let (mut session, calls) = startup_policy_session("python.exe", false);
    session.scope.process_id = Some(u32::MAX);
    let error = session
        .start_with_request(&ComputerUseSessionStartRequest::default())
        .await
        .expect_err("unmatched target must fail before starting a session");
    assert!(matches!(
        error.code,
        ComputerUseErrorCode::TargetUnavailable | ComputerUseErrorCode::MissingWindow
    ));
    assert_eq!(
        error
            .details
            .as_ref()
            .and_then(|details| details.startup_cleanup_confirmed),
        Some(true)
    );
    assert!(!session.active);
    assert!(calls.lock().unwrap().is_empty());
}

#[rstest]
#[tokio::test]
async fn start_with_request_upstream_start_failure_keeps_cleanup_unconfirmed() {
    let (mut session, calls) = startup_policy_session("notepad.exe", true);
    let error = session
        .start_after_target_resolution(
            target("notepad.exe"),
            &ComputerUseSessionStartRequest::default(),
        )
        .await
        .expect_err("failed start_session must fail startup");
    assert_eq!(
        error
            .details
            .as_ref()
            .and_then(|details| details.startup_cleanup_confirmed),
        None
    );
    assert!(!session.active);
    assert_eq!(*calls.lock().unwrap(), vec!["start_session"]);
}

#[rstest]
#[tokio::test]
async fn retry_after_unconfirmed_start_failure_keeps_cleanup_unconfirmed() {
    let (mut session, calls) = startup_policy_session("notepad.exe", true);
    let _ = session
        .start_after_target_resolution(
            target("notepad.exe"),
            &ComputerUseSessionStartRequest::default(),
        )
        .await
        .expect_err("failed start_session must fail startup");
    let retry_error = session
        .start_with_request(&ComputerUseSessionStartRequest {
            activate_before: true,
            ..ComputerUseSessionStartRequest::default()
        })
        .await
        .expect_err("PID-only scope must reject activate_before");
    assert_eq!(retry_error.code, ComputerUseErrorCode::InvalidTarget);
    assert_eq!(
        retry_error
            .details
            .as_ref()
            .and_then(|details| details.startup_cleanup_confirmed),
        None
    );
    assert!(!session.active);
    assert_eq!(*calls.lock().unwrap(), vec!["start_session"]);
}

#[rstest]
#[case(0)]
#[case(1)]
#[case(2)]
#[tokio::test]
async fn inactive_stop_retries_only_unconfirmed_startup_cleanup(#[case] failures: usize) {
    let (mut session, calls) = startup_policy_session_with_cleanup("fixture.exe", false, failures);
    session.local_cleanup.startup_unconfirmed = true;
    let error = session
        .cleanup_failed_start(ComputerUseError::new(
            ComputerUseErrorCode::TargetUnavailable,
            "fixture lost the initial window",
        ))
        .await;
    assert_eq!(
        error.details.unwrap().startup_cleanup_confirmed,
        Some(failures == 0)
    );
    let first = session.stop().await.unwrap();
    assert_eq!(first.cleanup_pending, failures > 1);
    assert_eq!(first.success, failures <= 1);
    let final_stop = session.stop().await.unwrap();
    assert!(final_stop.success && !final_stop.cleanup_pending);
    assert!(!session.local_cleanup.startup_unconfirmed);
    assert!(session.stop().await.unwrap().success);
    assert_eq!(*calls.lock().unwrap(), vec!["end_session"; failures + 1]);
}

#[rstest]
#[tokio::test]
async fn failed_start_without_upstream_ownership_never_ends_another_session() {
    let (mut session, calls) = startup_policy_session("fixture.exe", false);
    let error = session
        .cleanup_failed_start(ComputerUseError::new(
            ComputerUseErrorCode::TargetUnavailable,
            "fixture",
        ))
        .await;
    assert!(
        error
            .details
            .and_then(|d| d.startup_cleanup_confirmed)
            .is_none()
    );
    assert!(session.stop().await.unwrap().success);
    assert!(calls.lock().unwrap().is_empty());
}
