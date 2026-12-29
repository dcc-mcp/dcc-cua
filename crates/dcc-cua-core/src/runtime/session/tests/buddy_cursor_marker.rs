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
    assert_eq!(session.banner_status()["managed_by"], "dcc-buddy");

    session.set_suppress_upstream_cursor_marker(false).unwrap();
    assert_eq!(session.marker.backend, "cua-driver-sdk");
    assert_eq!(session.banner_status()["managed_by"], "dcc-cua");

    session.active = true;
    let error = session
        .set_suppress_upstream_cursor_marker(true)
        .unwrap_err();
    assert_eq!(error.code, ComputerUseErrorCode::InvalidAction);
}

#[rstest]
#[tokio::test]
async fn a_confirmed_companion_can_take_over_and_fall_back_in_the_same_session() {
    let (mut session, _, names) = counting_session_with_names();
    session.driver.upstream_cursor_renderer_enabled = true;
    session.active = true;
    session.upstream_session_state = UpstreamSessionState::Active;
    session.delegate_upstream_cursor_marker().await.unwrap();
    assert_eq!(session.banner_status()["managed_by"], "dcc-buddy");
    assert!(!session.marker.visible);
    session.restore_upstream_cursor_marker().await.unwrap();
    assert_eq!(session.banner_status()["managed_by"], "dcc-cua");
    assert!(session.marker.visible);
    assert!(
        names
            .lock()
            .unwrap()
            .iter()
            .any(|name| name == "set_agent_cursor")
    );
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
        vec!["set_agent_cursor".to_string(), "end_session".to_string()]
    );
}

#[rstest]
#[tokio::test]
async fn live_delegate_failure_keeps_session_active_and_retryable() {
    // A window session that is already active fails the cursor disable call.
    // Live delegation must not send `end_session` (which would kill the
    // upstream session while the Host still considers it active) and must
    // leave the suppression flag untouched so a later request can retry.
    let (mut session, _, names) = counting_session_with_response(true, true);
    session.driver.upstream_cursor_renderer_enabled = true;
    session.active = true;
    session.upstream_session_state = UpstreamSessionState::Active;

    let error = session.delegate_upstream_cursor_marker().await.unwrap_err();
    assert!(error.message.contains("delegate CUA cursor marker"));
    assert!(
        !session.suppress_upstream_cursor_marker,
        "failed delegation must stay retryable"
    );
    assert_eq!(session.banner_status()["managed_by"], "dcc-cua");
    let recorded = names.lock().expect("read remote tool names").clone();
    assert!(
        !recorded.iter().any(|name| name == "end_session"),
        "live handoff must never end the active upstream session: {recorded:?}"
    );
    assert_eq!(recorded, vec!["set_agent_cursor".to_string()]);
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
    assert_eq!(session.banner_status()["managed_by"], "dcc-cua");
    let recorded = names.lock().expect("read remote tool names").clone();
    assert_eq!(recorded, vec!["set_agent_cursor".to_string()]);
}

#[cfg(any(not(windows), feature = "test-support"))]
#[derive(Clone)]
struct RecordingCursorMoveChannel {
    calls: Arc<Mutex<Vec<(String, Value)>>>,
}

#[cfg(any(not(windows), feature = "test-support"))]
impl DriverEnvelopeChannel for RecordingCursorMoveChannel {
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
            let name = request.name.clone().unwrap_or_default();
            let args = request.arguments.clone().unwrap_or_else(|| json!({}));
            self.calls
                .lock()
                .expect("record cursor tool call")
                .push((name.clone(), args));
            let structured = if name == "list_windows" {
                json!({
                    "windows": [{
                        "pid": 42,
                        "window_id": 77,
                        "title": "Test DCC",
                        "app_name": "test.exe",
                        "bounds": {"x": 100, "y": 200, "width": 800, "height": 600},
                        "is_on_screen": true,
                        "minimized": false,
                        "is_foreground": true,
                    }]
                })
            } else {
                json!({"effect":"unverifiable", "route":"accessibility"})
            };
            Ok(DriverResponseEnvelope {
                envelope_version: DRIVER_ENVELOPE_VERSION,
                request_id: request.request_id,
                ok: true,
                result: Some(json!({
                    "content": [{"type": "text", "text": "ok"}],
                    "structuredContent": structured,
                    "isError": false,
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
        "cursor-hover-test"
    }

    fn connection_generation(&self) -> &str {
        "generation-1"
    }
}

#[cfg(any(not(windows), feature = "test-support"))]
#[rstest]
#[tokio::test]
async fn cursor_move_dispatches_windowless_overlay_hover_with_screen_coordinates() {
    let calls = Arc::new(Mutex::new(Vec::new()));
    let driver = CuaDriver::connect_remote(Arc::new(RecordingCursorMoveChannel {
        calls: Arc::clone(&calls),
    }))
    .expect("recording remote driver");
    let driver = ComputerUseDriver::from_driver((driver, false));
    let mut session = driver
        .session(
            ComputerUseTargetScope {
                process_id: Some(42),
                window_handle: Some(77),
                window_title: None,
            },
            "Test DCC",
            "cursor-hover-session",
        )
        .expect("test session");
    #[cfg(all(windows, feature = "test-support"))]
    {
        session.synthetic_test_session = true;
    }
    session.active = true;
    session.upstream_session_state = UpstreamSessionState::Active;
    session.target = Some(WindowTarget {
        pid: 42,
        window_id: 77,
        title: "Test DCC".into(),
        app_name: "test.exe".into(),
        bounds: [100, 200, 800, 600],
        is_foreground: true,
        is_minimized: false,
        is_on_screen: true,
        z_index: None,
    });
    session.observation = Some(ComputerUseObservation {
        observation_id: "obs-1".into(),
        window_handle: 77,
        process_id: 42,
        window_title: "Test DCC".into(),
        width: 400,
        height: 300,
        source_rect: [100, 200, 800, 600],
        capture_backend: "test".into(),
        capture_provenance: json!({"pixels_captured": true}),
        session_id: "cursor-hover-session".into(),
    });
    session.live_observation = Some(LiveObservation::from_test_frame(7, 12));
    session.last_upstream_session_refresh = Some(Instant::now());

    session
        .cursor_tool("move_cursor", json!({"x": 64.0, "y": 48.0}))
        .await
        .expect("windowless overlay hover should succeed");

    let recorded = calls.lock().expect("read cursor tool calls").clone();
    let hover = recorded
        .iter()
        .find(|(name, _)| name == "hover")
        .expect("expected hover dispatch");
    assert_eq!(hover.1["x"], 164.0);
    assert_eq!(hover.1["y"], 248.0);
    assert_eq!(hover.1["scope"], "window");
    assert!(hover.1.get("button").is_none());
    assert!(!recorded.iter().any(|(name, _)| name == "click"));
    assert!(hover.1.get("pid").is_none());
    assert!(hover.1.get("window_id").is_none());
    assert!(hover.1.get("delivery_mode").is_none());
}
