use std::collections::VecDeque;
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use cua_driver_sdk::TrustedSessionOptions;
use cua_driver_sdk::remote::{
    DRIVER_ENVELOPE_VERSION, DriverChannelCapabilities, DriverEnvelopeChannel,
    DriverRequestEnvelope, DriverResponseEnvelope,
};
use dcc_buddy_client::{BuddyClient, BuddyTransport};
use dcc_buddy_protocol::{
    BuddyCommand, BuddyEvent, BuddyRole, BuddyStatus, InteractionKind, InteractionPhase, OravPhase,
    ScreenRect, TargetRef,
};
use dcc_cua_core::{ComputerUseAction, ComputerUseDriver};
use dcc_cua_shm::SharedImage;
use rstest::rstest;
use serde_json::json;

use super::handle_request;
use crate::TaskObservationMode;
use crate::request_handler::buddy::{
    CliBuddySession, InteractionGuard, ObserveGuard, OverlayYieldGuard,
    clear_trusted_overlay_pid_if_disconnected, emit_desktop_session_start, emit_session_end,
    emit_window_session_start, typing_rect_from_gui_info,
};
use crate::session_state::ConnectionSessions;
use crate::{CancellationRegistry, HostAction, Request, SnapshotTransport, TaskGrant};

struct MockEmitTransport {
    commands: Arc<Mutex<Vec<BuddyCommand>>>,
}

impl BuddyTransport for MockEmitTransport {
    fn write_frame(&mut self, jsonl: &str) -> std::io::Result<()> {
        let cmd = BuddyCommand::from_jsonl(jsonl)
            .map_err(|err| std::io::Error::new(std::io::ErrorKind::InvalidData, err))?;
        self.commands.lock().unwrap().push(cmd);
        Ok(())
    }

    fn read_line_timeout(&mut self, _timeout: Duration) -> std::io::Result<Option<String>> {
        Ok(None)
    }
}

struct MockSyncTransport {
    commands: Arc<Mutex<Vec<BuddyCommand>>>,
    responses: VecDeque<String>,
}

impl BuddyTransport for MockSyncTransport {
    fn write_frame(&mut self, jsonl: &str) -> std::io::Result<()> {
        let cmd = BuddyCommand::from_jsonl(jsonl)
            .map_err(|err| std::io::Error::new(std::io::ErrorKind::InvalidData, err))?;
        match &cmd {
            BuddyCommand::YieldOverlay { request, .. } => {
                self.responses.push_back(format!(
                    "{{\"token\":{},\"yielded\":true,\"elapsed_ms\":1}}\n",
                    request.token
                ));
            }
            BuddyCommand::Ping { token } => {
                self.responses.push_back(format!(
                    "{{\"pong\":{},\"version\":\"0.2.2\",\"protocol_version\":2,\"pid\":4242}}\n",
                    token
                ));
            }
            _ => {}
        }
        self.commands.lock().unwrap().push(cmd);
        Ok(())
    }

    fn read_line_timeout(&mut self, _timeout: Duration) -> std::io::Result<Option<String>> {
        Ok(self.responses.pop_front())
    }
}

type RecordedCommands = Arc<Mutex<Vec<BuddyCommand>>>;

fn mock_buddy_pair() -> (BuddyClient, RecordedCommands, RecordedCommands) {
    let emitted = Arc::new(Mutex::new(Vec::new()));
    let synced = Arc::new(Mutex::new(Vec::new()));
    let client = BuddyClient::from_transports(
        "mock://buddy",
        Box::new(MockEmitTransport {
            commands: Arc::clone(&emitted),
        }),
        Box::new(MockSyncTransport {
            commands: Arc::clone(&synced),
            responses: VecDeque::new(),
        }),
    );
    (client, emitted, synced)
}

#[rstest]
fn noop_client_when_daemon_absent_is_fast_and_does_not_yield_or_fail() {
    let sessions = ConnectionSessions::with_buddy_client(BuddyClient::noop());
    assert!(!sessions.buddy.is_connected());

    emit_window_session_start(
        &sessions.buddy,
        &sessions.connection_id,
        "sess-noop",
        42,
        99,
        "maya.exe",
        &serde_json::json!({"title": "Maya", "bounds": [0, 0, 800, 600]}),
    );
    emit_desktop_session_start(&sessions.buddy, &sessions.connection_id, "desktop-noop");
    assert!(
        ObserveGuard::begin(&sessions.buddy, "sess-noop", None).is_none(),
        "disconnected buddy must short-circuit ObserveGuard before allocating"
    );
    assert!(
        OverlayYieldGuard::yield_if_pixels_only(
            &sessions.buddy,
            TaskObservationMode::PixelsOnly,
            99,
        )
        .is_none(),
        "disconnected buddy must short-circuit OverlayYieldGuard"
    );
    assert!(
        OverlayYieldGuard::yield_desktop(&sessions.buddy).is_none(),
        "disconnected buddy must short-circuit desktop OverlayYieldGuard"
    );
    assert!(
        InteractionGuard::begin_action(
            &sessions.buddy,
            "sess-noop",
            TargetRef::default(),
            &ComputerUseAction {
                action: "click".into(),
                ..Default::default()
            },
        )
        .is_none(),
        "disconnected buddy must short-circuit InteractionGuard"
    );
    emit_session_end(&sessions.buddy, &sessions.connection_id, "sess-noop");

    // Verify atomic disconnected guard remains sub-microsecond per call across a batch.
    let started = Instant::now();
    for _ in 0..10_000 {
        std::hint::black_box(sessions.buddy.is_connected());
    }
    assert!(
        started.elapsed() < Duration::from_millis(10),
        "disconnected atomic check took too long: {:?}",
        started.elapsed()
    );
}

#[rstest]
fn buddy_hooks_roundtrip_lifecycle_status_interaction_and_yield_restore() {
    let (client, emitted, synced) = mock_buddy_pair();
    let sessions = ConnectionSessions::with_buddy_client(client);
    assert!(sessions.buddy.is_connected());

    assert!(emit_window_session_start(
        &sessions.buddy,
        &sessions.connection_id,
        "sess-1",
        101,
        0xDEAD,
        "maya.exe",
        &serde_json::json!({
            "app_name": "maya.exe",
            "title": "Autodesk Maya",
            "bounds": [10, 20, 800, 600]
        }),
    ));

    // Semantic snapshots do not trigger YieldOverlay.
    assert!(
        OverlayYieldGuard::yield_if_pixels_only(
            &sessions.buddy,
            TaskObservationMode::Semantic,
            0xDEAD,
        )
        .is_none()
    );

    {
        let observe = ObserveGuard::begin(&sessions.buddy, "sess-1", None).expect("observe guard");
        let yield_guard = OverlayYieldGuard::yield_if_pixels_only(
            &sessions.buddy,
            TaskObservationMode::PixelsOnly,
            0xDEAD,
        )
        .expect("pixels_only capture must yield overlay");
        drop(yield_guard);
        observe.finish(true);
    }

    {
        let interaction = InteractionGuard::begin_action(
            &sessions.buddy,
            "sess-1",
            TargetRef {
                pid: Some(101),
                hwnd: Some(0xDEAD),
                ..Default::default()
            },
            &ComputerUseAction {
                action: "type".into(),
                text: Some("hello".into()),
                ..Default::default()
            },
        )
        .expect("interaction guard");
        interaction.finish(true);
    }

    // Dropping an unfinished InteractionGuard emits Cancel.
    {
        let _cancelled = InteractionGuard::begin_action(
            &sessions.buddy,
            "sess-1",
            TargetRef::default(),
            &ComputerUseAction {
                action: "click".into(),
                button: Some("left".into()),
                ..Default::default()
            },
        )
        .expect("unfinished interaction guard");
    }

    emit_session_end(&sessions.buddy, &sessions.connection_id, "sess-1");

    let deadline = Instant::now() + Duration::from_secs(2);
    let (events, restores): (Vec<BuddyEvent>, Vec<u64>) = loop {
        let guard = emitted.lock().unwrap();
        if guard.len() >= 10 {
            let events = guard
                .iter()
                .filter_map(|cmd| match cmd {
                    BuddyCommand::Emit { event, .. } => Some(event.clone()),
                    _ => None,
                })
                .collect();
            let restores = guard
                .iter()
                .filter_map(|cmd| match cmd {
                    BuddyCommand::RestoreOverlay { token, .. } => Some(*token),
                    _ => None,
                })
                .collect();
            break (events, restores);
        }
        drop(guard);
        assert!(
            Instant::now() < deadline,
            "timed out waiting for 10 emitted buddy commands"
        );
        std::thread::sleep(Duration::from_millis(5));
    };
    assert_eq!(events.len(), 9);
    assert!(synced.lock().unwrap().iter().any(|cmd| matches!(
        cmd,
        BuddyCommand::Emit {
            event: BuddyEvent::SessionStart {
                session,
                role: BuddyRole::Lead,
                label,
                target: Some(t),
                ..
            },
            ..
        } if session == "sess-1" && label == "Autodesk Maya" && t.hwnd == Some(0xDEAD)
    )));
    assert!(matches!(
        &events[0],
        BuddyEvent::Status {
            session,
            status: BuddyStatus::Capture,
            ..
        } if session == "sess-1"
    ));
    assert!(matches!(
        &events[1],
        BuddyEvent::Orav {
            session,
            phase: OravPhase::Observe,
            ok: None,
            ..
        } if session == "sess-1"
    ));
    assert!(matches!(
        &events[2],
        BuddyEvent::Orav {
            session,
            phase: OravPhase::Observe,
            ok: Some(true),
            ..
        } if session == "sess-1"
    ));
    assert!(matches!(
        &events[3],
        BuddyEvent::Status {
            session,
            status: BuddyStatus::Done,
            ..
        } if session == "sess-1"
    ));
    assert!(matches!(
        &events[4],
        BuddyEvent::Interaction {
            session,
            kind: InteractionKind::Type { text_len: 5 },
            phase: InteractionPhase::Begin,
            ..
        } if session == "sess-1"
    ));
    assert!(matches!(
        &events[5],
        BuddyEvent::Interaction {
            session,
            kind: InteractionKind::Type { text_len: 5 },
            phase: InteractionPhase::End,
            ..
        } if session == "sess-1"
    ));
    assert!(matches!(
        &events[6],
        BuddyEvent::Interaction {
            session,
            kind: InteractionKind::Click { .. },
            phase: InteractionPhase::Begin,
            ..
        } if session == "sess-1"
    ));
    assert!(matches!(
        &events[7],
        BuddyEvent::Interaction {
            session,
            kind: InteractionKind::Click { .. },
            phase: InteractionPhase::Cancel,
            ..
        } if session == "sess-1"
    ));
    assert!(matches!(
        &events[8],
        BuddyEvent::SessionEnd { session } if session == "sess-1"
    ));

    let sync_cmds = synced.lock().unwrap();
    let yield_req = sync_cmds
        .iter()
        .find_map(|cmd| match cmd {
            BuddyCommand::YieldOverlay { request, .. } => Some(request),
            _ => None,
        })
        .expect("YieldOverlay must be sent over sync transport");
    assert_eq!(yield_req.hwnd, Some(0xDEAD));
    assert_eq!(restores, vec![yield_req.token]);
}

struct FailingSyncTransport;

impl BuddyTransport for FailingSyncTransport {
    fn write_frame(&mut self, _jsonl: &str) -> std::io::Result<()> {
        Err(std::io::Error::new(
            std::io::ErrorKind::BrokenPipe,
            "simulated daemon disconnect",
        ))
    }

    fn read_line_timeout(&mut self, _timeout: Duration) -> std::io::Result<Option<String>> {
        Ok(None)
    }
}

#[rstest]
fn sync_session_start_failure_returns_false_and_disconnects() {
    let client = BuddyClient::from_transports(
        "mock://failing-buddy",
        Box::new(MockEmitTransport {
            commands: Arc::new(Mutex::new(Vec::new())),
        }),
        Box::new(FailingSyncTransport),
    );
    assert!(client.is_connected());
    assert!(!emit_window_session_start(
        &client,
        "conn-fail",
        "sess-fail",
        101,
        0xDEAD,
        "maya.exe",
        &serde_json::json!({"title": "Maya"}),
    ));
    assert!(!client.is_connected());
    assert!(!emit_desktop_session_start(
        &client,
        "conn-fail",
        "desktop-fail"
    ));
}

struct DisconnectOnSecondPingSyncTransport {
    pings_seen: usize,
    responses: VecDeque<String>,
}

impl BuddyTransport for DisconnectOnSecondPingSyncTransport {
    fn write_frame(&mut self, jsonl: &str) -> std::io::Result<()> {
        let cmd = BuddyCommand::from_jsonl(jsonl)
            .map_err(|err| std::io::Error::new(std::io::ErrorKind::InvalidData, err))?;
        if let BuddyCommand::Ping { token } = cmd {
            self.pings_seen += 1;
            if self.pings_seen == 1 {
                self.responses.push_back(format!(
                    "{{\"pong\":{},\"version\":\"0.2.2\",\"protocol_version\":2,\"pid\":4242}}\n",
                    token
                ));
                return Ok(());
            }
            return Err(std::io::Error::new(
                std::io::ErrorKind::BrokenPipe,
                "simulated disconnect before second ping",
            ));
        }
        Ok(())
    }

    fn read_line_timeout(&mut self, _timeout: Duration) -> std::io::Result<Option<String>> {
        Ok(self.responses.pop_front())
    }
}

#[rstest]
fn ping_failure_after_emit_sync_returns_false_and_clears_overlay_pid() {
    #[cfg(windows)]
    dcc_cua_core::set_connection_trusted_buddy_overlay_pid("conn-win", Some(4242));

    let window_client = BuddyClient::from_transports(
        "mock://disconnect-second-ping-win",
        Box::new(MockEmitTransport {
            commands: Arc::new(Mutex::new(Vec::new())),
        }),
        Box::new(DisconnectOnSecondPingSyncTransport {
            pings_seen: 0,
            responses: VecDeque::new(),
        }),
    );
    assert!(!emit_window_session_start(
        &window_client,
        "conn-win",
        "sess-disconnect",
        101,
        0xDEAD,
        "maya.exe",
        &serde_json::json!({"title": "Maya"}),
    ));
    assert!(!window_client.is_connected());
    #[cfg(windows)]
    assert_eq!(
        dcc_cua_core::trusted_buddy_overlay_pid_for_connection("conn-win"),
        None
    );

    #[cfg(windows)]
    dcc_cua_core::set_connection_trusted_buddy_overlay_pid("conn-desktop", Some(4242));

    let desktop_client = BuddyClient::from_transports(
        "mock://disconnect-second-ping-desktop",
        Box::new(MockEmitTransport {
            commands: Arc::new(Mutex::new(Vec::new())),
        }),
        Box::new(DisconnectOnSecondPingSyncTransport {
            pings_seen: 0,
            responses: VecDeque::new(),
        }),
    );
    assert!(!emit_desktop_session_start(
        &desktop_client,
        "conn-desktop",
        "desktop-disconnect"
    ));
    assert!(!desktop_client.is_connected());
    #[cfg(windows)]
    assert_eq!(
        dcc_cua_core::trusted_buddy_overlay_pid_for_connection("conn-desktop"),
        None
    );
}

#[rstest]
fn disconnected_session_clears_only_its_own_overlay_pid() {
    #[cfg(windows)]
    {
        dcc_cua_core::set_connection_trusted_buddy_overlay_pid("conn-healthy", Some(994_242));
        dcc_cua_core::set_connection_trusted_buddy_overlay_pid("conn-stale", Some(994_242));
    }

    clear_trusted_overlay_pid_if_disconnected(&BuddyClient::noop(), "conn-stale");

    #[cfg(windows)]
    {
        assert_eq!(
            dcc_cua_core::trusted_buddy_overlay_pid_for_connection("conn-stale"),
            None
        );
        assert_eq!(
            dcc_cua_core::trusted_buddy_overlay_pid_for_connection("conn-healthy"),
            Some(994_242)
        );
        dcc_cua_core::with_trusted_buddy_overlay_pid(
            dcc_cua_core::trusted_buddy_overlay_pid_for_connection("conn-healthy"),
            || assert!(dcc_cua_core::is_trusted_buddy_overlay_pid(994_242)),
        );
        dcc_cua_core::with_trusted_buddy_overlay_pid(
            dcc_cua_core::trusted_buddy_overlay_pid_for_connection("conn-stale"),
            || assert!(!dcc_cua_core::is_trusted_buddy_overlay_pid(994_242)),
        );

        clear_trusted_overlay_pid_if_disconnected(&BuddyClient::noop(), "conn-healthy");
        assert_eq!(
            dcc_cua_core::trusted_buddy_overlay_pid_for_connection("conn-healthy"),
            None
        );
    }
}

#[rstest]
#[tokio::test]
async fn two_connections_yield_distinct_overlay_decisions_for_same_window_pid() {
    #[cfg(windows)]
    {
        dcc_cua_core::set_connection_trusted_buddy_overlay_pid("conn-verified", Some(774_242));
        dcc_cua_core::set_connection_trusted_buddy_overlay_pid("conn-unverified", None);

        let verified_pid = dcc_cua_core::trusted_buddy_overlay_pid_for_connection("conn-verified");
        let unverified_pid =
            dcc_cua_core::trusted_buddy_overlay_pid_for_connection("conn-unverified");

        let verified_decision =
            dcc_cua_core::scope_trusted_buddy_overlay_pid(verified_pid, async {
                dcc_cua_core::with_trusted_buddy_overlay_pid(verified_pid, || {
                    dcc_cua_core::is_trusted_buddy_overlay_pid(774_242)
                })
            })
            .await;
        let unverified_decision =
            dcc_cua_core::scope_trusted_buddy_overlay_pid(unverified_pid, async {
                dcc_cua_core::with_trusted_buddy_overlay_pid(unverified_pid, || {
                    dcc_cua_core::is_trusted_buddy_overlay_pid(774_242)
                })
            })
            .await;

        assert!(verified_decision);
        assert!(!unverified_decision);

        dcc_cua_core::set_connection_trusted_buddy_overlay_pid("conn-verified", None);
    }
}

#[derive(Clone, Default)]
struct MockDesktopEnvelopeChannel;

impl DriverEnvelopeChannel for MockDesktopEnvelopeChannel {
    fn negotiate<'life0, 'async_trait>(
        &'life0 self,
    ) -> Pin<
        Box<dyn Future<Output = Result<DriverChannelCapabilities, String>> + Send + 'async_trait>,
    >
    where
        'life0: 'async_trait,
        Self: 'async_trait,
    {
        Box::pin(async {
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
            // 1x1 transparent PNG
            const TINY_PNG_B64: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=";
            let result = match request.name.as_deref() {
                Some("get_desktop_state" | "screenshot") => json!({
                    "content": [
                        {"type": "image", "data": TINY_PNG_B64, "mimeType": "image/png"}
                    ],
                    "structuredContent": {"screen_size": {"width": 1920, "height": 1080}},
                    "isError": false
                }),
                Some("click") => json!({
                    "content": [{"type": "text", "text": "clicked"}],
                    "structuredContent": {"effect": "unverifiable", "route": "global_input"},
                    "isError": false
                }),
                _ => json!({
                    "content": [{"type": "text", "text": "ok"}],
                    "structuredContent": {"success": true},
                    "isError": false
                }),
            };
            Ok(DriverResponseEnvelope {
                envelope_version: DRIVER_ENVELOPE_VERSION,
                request_id: request.request_id,
                ok: true,
                result: Some(result),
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
        Box::pin(async { Ok(()) })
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
        Box::pin(async { Ok(()) })
    }

    fn authenticated_principal(&self) -> &str {
        "buddy-desktop-test"
    }

    fn connection_generation(&self) -> &str {
        "generation-1"
    }
}

#[rstest]
#[tokio::test]
async fn desktop_capture_handlers_yield_and_restore_overlay_with_none_hwnd() {
    let (client, emitted, synced) = mock_buddy_pair();
    let mut sessions = ConnectionSessions::with_buddy_client(client);
    let driver =
        ComputerUseDriver::from_test_remote_channel(Arc::new(MockDesktopEnvelopeChannel)).unwrap();
    let mut transport = Some(SnapshotTransport::BinaryFrame);
    let mut desktop_shared_image: Option<SharedImage> = None;
    let cancellations = CancellationRegistry::default();

    // 0. Direct OverlayYieldGuard::yield_desktop exercises desktop (`hwnd = None`) yield + RAII restore.
    {
        let _observe = ObserveGuard::begin(&sessions.buddy, "desktop", None).expect("observe");
        let _yield_guard =
            OverlayYieldGuard::yield_desktop(&sessions.buddy).expect("desktop yield guard");
    }

    // 1. DesktopSnapshot yields before capture regardless of interactive desktop readiness.
    let _ = handle_request(
        &driver,
        &mut sessions,
        &mut transport,
        &mut desktop_shared_image,
        &cancellations,
        Request::DesktopSnapshot {},
    )
    .await;

    // 2. When interactive desktop is available, also exercise DesktopSessionSnapshot and
    //    ExecuteDesktopAction(capture_after = true).
    let mut expected_yields = 2usize;
    let mut opened_desktop_session = false;
    if let Ok((open_res, _)) = handle_request(
        &driver,
        &mut sessions,
        &mut transport,
        &mut desktop_shared_image,
        &cancellations,
        Request::OpenDesktopSession {
            session_id: "desk-1".into(),
            grant: serde_json::from_value::<TaskGrant>(json!({
                "task_grant_id": "grant-desk-1",
                "application_label": "desktop",
                "allow_raw_input": true,
            }))
            .expect("task grant"),
        },
    )
    .await
    {
        opened_desktop_session = true;
        let desktop_capability = open_res["desktop_capability"]
            .as_str()
            .expect("desktop capability")
            .to_owned();

        let (sess_snap_res, _) = handle_request(
            &driver,
            &mut sessions,
            &mut transport,
            &mut desktop_shared_image,
            &cancellations,
            Request::DesktopSessionSnapshot {
                session_id: "desk-1".into(),
                task_grant_id: "grant-desk-1".into(),
                desktop_capability: desktop_capability.clone(),
            },
        )
        .await
        .expect("desktop session snapshot succeeds");
        let observation_id = sess_snap_res["observation_id"]
            .as_str()
            .expect("observation_id")
            .to_owned();
        expected_yields += 1;

        let (exec_res, _) = handle_request(
            &driver,
            &mut sessions,
            &mut transport,
            &mut desktop_shared_image,
            &cancellations,
            Request::ExecuteDesktopAction {
                session_id: "desk-1".into(),
                task_grant_id: "grant-desk-1".into(),
                desktop_capability,
                observation_id,
                action: HostAction {
                    action: "click".into(),
                    element_index: None,
                    element_token: None,
                    delivery_mode: Some("foreground".into()),
                    input_backend_id: None,
                    input_kind: "raw_input".into(),
                    intent: "navigate".into(),
                    x: Some(12.0),
                    y: Some(24.0),
                    button: Some("left".into()),
                    scroll_x: None,
                    scroll_y: None,
                    scroll_by: None,
                    path: Vec::new(),
                    text: None,
                    secret_handle: None,
                    delay_ms: None,
                    type_chars_only: false,
                    checked: None,
                    keys: Vec::new(),
                    modifiers: Vec::new(),
                    duration_ms: None,
                    steps: None,
                },
                capture_after: true,
                post_snapshot_delay_ms: 0,
            },
        )
        .await
        .expect("desktop action with capture_after succeeds");
        assert_eq!(exec_res["type"], "action_completed");
        expected_yields += 1;

        let _ = handle_request(
            &driver,
            &mut sessions,
            &mut transport,
            &mut desktop_shared_image,
            &cancellations,
            Request::StopDesktopSession {
                session_id: "desk-1".into(),
            },
        )
        .await
        .expect("stop desktop session succeeds");
    }

    let deadline = Instant::now() + Duration::from_secs(2);
    let restores: Vec<u64> = loop {
        let guard = emitted.lock().unwrap();
        let restores: Vec<u64> = guard
            .iter()
            .filter_map(|cmd| match cmd {
                BuddyCommand::RestoreOverlay { token, .. } => Some(*token),
                _ => None,
            })
            .collect();
        if restores.len() >= expected_yields {
            break restores;
        }
        drop(guard);
        assert!(
            Instant::now() < deadline,
            "timed out waiting for {expected_yields} RestoreOverlay commands for desktop captures (got {})",
            restores.len()
        );
        std::thread::sleep(Duration::from_millis(5));
    };

    let sync_cmds = synced.lock().unwrap();
    if opened_desktop_session {
        assert!(sync_cmds.iter().any(|cmd| matches!(
            cmd,
            BuddyCommand::Emit {
                event: BuddyEvent::SessionStart { .. },
                ..
            }
        )));
    }
    let expected_tokens: Vec<u64> = sync_cmds
        .iter()
        .filter_map(|cmd| match cmd {
            BuddyCommand::YieldOverlay { request, .. } => {
                assert_eq!(request.hwnd, None);
                Some(request.token)
            }
            _ => None,
        })
        .collect();
    assert_eq!(expected_tokens.len(), expected_yields);
    assert_eq!(restores, expected_tokens);
}

#[rstest]
fn typing_rect_from_gui_info_snaps_multiline_caret_single_line_and_focus_fallback() {
    // Single-line input (height 32 <= 3 * caret_h): returns the full control bounds.
    let single = typing_rect_from_gui_info(
        Some([210, 106, 212, 126]),
        Some([200, 100, 520, 132]),
        Some([200, 100, 520, 132]),
        12,
    )
    .expect("single-line caret rect");
    assert_eq!(
        single,
        ScreenRect {
            x: 200.0,
            y: 100.0,
            width: 320.0,
            height: 32.0,
        }
    );

    // Multiline editor (Notepad-like 800x600): snaps a crisp active-line box onto the caret Y.
    let multiline = typing_rect_from_gui_info(
        Some([140, 260, 142, 282]),
        Some([100, 140, 900, 740]),
        Some([100, 140, 900, 740]),
        20,
    )
    .expect("multiline caret line rect");
    assert_eq!(multiline.x, 128.0);
    assert_eq!(multiline.y, 254.0);
    assert_eq!(multiline.width, 296.0);
    assert_eq!(multiline.height, 34.0);

    // Caret near the right edge of a multiline editor clamps box_x inside the control.
    let right_edge = typing_rect_from_gui_info(
        Some([880, 260, 882, 282]),
        Some([100, 140, 900, 740]),
        None,
        20,
    )
    .expect("right-edge clamped caret rect");
    assert!(right_edge.x >= 104.0);
    assert!(right_edge.x + right_edge.width <= 896.0);
    assert_eq!(right_edge.y, 254.0);

    // No native caret (e.g. VS Code / Chromium / custom Qt): falls back to focused control rect.
    let focus_only = typing_rect_from_gui_info(None, None, Some([300, 200, 1100, 700]), 16)
        .expect("focused control fallback rect");
    assert_eq!(
        focus_only,
        ScreenRect {
            x: 300.0,
            y: 200.0,
            width: 800.0,
            height: 500.0,
        }
    );

    // Zero-height caret also falls back cleanly to focused control rect.
    let empty_caret =
        typing_rect_from_gui_info(Some([140, 260, 140, 260]), None, Some([50, 60, 450, 92]), 8)
            .expect("empty caret falls back to focus rect");
    assert_eq!(
        empty_caret,
        ScreenRect {
            x: 50.0,
            y: 60.0,
            width: 400.0,
            height: 32.0,
        }
    );

    // Missing/empty caret and focus rects yield None cleanly.
    assert_eq!(
        typing_rect_from_gui_info(None, Some([0, 0, 0, 0]), Some([10, 10, 10, 10]), 5),
        None
    );
}

#[rstest]
fn interaction_guard_preserves_explicit_typing_rect() {
    let (client, emitted, _synced) = mock_buddy_pair();
    let explicit = ScreenRect {
        x: 420.0,
        y: 310.0,
        width: 260.0,
        height: 34.0,
    };
    let guard = InteractionGuard::begin_action(
        &client,
        "sess-rect",
        TargetRef {
            pid: Some(101),
            hwnd: Some(0xDEAD),
            rect: Some(explicit),
            ..Default::default()
        },
        &ComputerUseAction {
            action: "type".into(),
            text: Some("maya".into()),
            ..Default::default()
        },
    )
    .expect("interaction guard");
    guard.finish(true);

    let deadline = Instant::now() + Duration::from_secs(2);
    let events: Vec<BuddyEvent> = loop {
        let guard = emitted.lock().unwrap();
        if guard.len() >= 2 {
            break guard
                .iter()
                .filter_map(|cmd| match cmd {
                    BuddyCommand::Emit { event, .. } => Some(event.clone()),
                    _ => None,
                })
                .collect();
        }
        drop(guard);
        assert!(
            Instant::now() < deadline,
            "timed out waiting for type events"
        );
        std::thread::sleep(Duration::from_millis(5));
    };
    assert_eq!(events.len(), 2);
    for event in &events {
        assert!(matches!(
            event,
            BuddyEvent::Interaction {
                kind: InteractionKind::Type { text_len: 4 },
                target,
                ..
            } if target.rect == Some(explicit)
        ));
    }
}

#[rstest]
fn cli_buddy_session_window_lifecycle_emits_start_observe_action_and_sync_end() {
    let (client, emitted, synced) = mock_buddy_pair();
    let mut buddy = CliBuddySession::with_client(client, "cli-sess-1");
    assert!(buddy.is_connected());

    let target = json!({
        "process_id": 202,
        "window_handle": 0xBEEF,
        "app_name": "blender.exe",
        "title": "Blender",
        "bounds": [0, 0, 1280, 720]
    });
    assert!(buddy.start_window(Some(&target), "blender.exe"));

    {
        let observe = buddy.begin_observe(Some(&target)).expect("observe guard");
        let yield_guard = buddy
            .yield_if_pixels_only(true, 0xBEEF)
            .expect("pixels_only yield guard");
        drop(yield_guard);
        observe.finish(true);
    }

    {
        let interaction = buddy
            .begin_action(
                Some(&target),
                &ComputerUseAction {
                    action: "click".into(),
                    button: Some("left".into()),
                    ..Default::default()
                },
            )
            .expect("interaction guard");
        interaction.finish(true);
    }

    buddy.finish();

    let sync_cmds = synced.lock().unwrap();
    assert!(sync_cmds.iter().any(|cmd| matches!(
        cmd,
        BuddyCommand::Emit {
            event: BuddyEvent::SessionStart { session, label, target: Some(t), .. },
            ..
        } if session == "cli-sess-1" && label == "Blender" && t.hwnd == Some(0xBEEF)
    )));
    assert!(sync_cmds.iter().any(|cmd| matches!(
        cmd,
        BuddyCommand::Emit {
            event: BuddyEvent::SessionEnd { session },
            ..
        } if session == "cli-sess-1"
    )));
    assert!(sync_cmds.iter().any(|cmd| matches!(
        cmd,
        BuddyCommand::YieldOverlay { request, .. } if request.hwnd == Some(0xBEEF)
    )));

    let emitted_cmds = emitted.lock().unwrap();
    assert!(emitted_cmds.iter().any(|cmd| matches!(
        cmd,
        BuddyCommand::Emit {
            event: BuddyEvent::Interaction {
                session,
                kind: InteractionKind::Click { .. },
                phase: InteractionPhase::End,
                ..
            },
            ..
        } if session == "cli-sess-1"
    )));
}

#[rstest]
fn cli_buddy_session_noop_when_disconnected_does_not_emit() {
    let mut buddy = CliBuddySession::with_client(BuddyClient::noop(), "cli-noop");
    assert!(!buddy.is_connected());
    assert!(!buddy.start_window(None, "maya.exe"));
    assert!(!buddy.start_desktop());
    assert!(buddy.begin_observe(None).is_none());
    assert!(buddy.yield_if_pixels_only(true, 1).is_none());
    assert!(buddy.yield_desktop().is_none());
    assert!(
        buddy
            .begin_action(
                None,
                &ComputerUseAction {
                    action: "click".into(),
                    ..Default::default()
                },
            )
            .is_none()
    );
    buddy.finish();
}

#[rstest]
fn browser_extension_and_navigate_interaction_guards_emit_expected_events() {
    let (client, emitted, _synced) = mock_buddy_pair();
    let target = TargetRef {
        pid: Some(303),
        hwnd: Some(0xCAFE),
        ..Default::default()
    };

    let nav = InteractionGuard::begin_browser_navigate(
        &client,
        "sess-browser",
        target.clone(),
        "https://example.com/app",
    )
    .expect("navigate guard");
    nav.finish(true);

    let ext_type = InteractionGuard::begin_browser_extension_call(
        &client,
        "sess-browser",
        target,
        "type",
        &json!({"element_ref": "el-42", "text": "hello world"}),
    )
    .expect("extension type guard");
    ext_type.finish(true);

    let deadline = Instant::now() + Duration::from_secs(2);
    let events: Vec<BuddyEvent> = loop {
        let guard = emitted.lock().unwrap();
        if guard.len() >= 4 {
            break guard
                .iter()
                .filter_map(|cmd| match cmd {
                    BuddyCommand::Emit { event, .. } => Some(event.clone()),
                    _ => None,
                })
                .collect();
        }
        drop(guard);
        assert!(
            Instant::now() < deadline,
            "timed out waiting for browser buddy events"
        );
        std::thread::sleep(Duration::from_millis(5));
    };

    assert!(matches!(
        &events[0],
        BuddyEvent::Interaction {
            session,
            kind: InteractionKind::Click { .. },
            target,
            phase: InteractionPhase::Begin,
        } if session == "sess-browser" && target.label.as_deref() == Some("https://example.com/app")
    ));
    assert!(matches!(
        &events[2],
        BuddyEvent::Interaction {
            session,
            kind: InteractionKind::Type { text_len: 11 },
            target,
            phase: InteractionPhase::Begin,
        } if session == "sess-browser" && target.element_ref.as_deref() == Some("el-42")
    ));
}

#[rstest]
fn connection_sessions_reconnect_flag_tracks_default_vs_injected_client() {
    let mut injected = ConnectionSessions::with_buddy_client(BuddyClient::noop());
    assert!(!injected.allow_buddy_reconnect);
    injected.ensure_buddy_connected();
    assert!(!injected.buddy.is_connected());

    let default_sessions = ConnectionSessions::default();
    assert!(default_sessions.allow_buddy_reconnect);
}
