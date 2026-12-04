use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use dcc_buddy_client::{BuddyClient, BuddyTransport};
use dcc_buddy_protocol::{
    BuddyCommand, BuddyEvent, BuddyRole, BuddyStatus, InteractionKind, InteractionPhase, OravPhase,
    TargetRef,
};
use dcc_cua_core::ComputerUseAction;
use rstest::rstest;

use crate::TaskObservationMode;
use crate::request_handler::buddy::{
    InteractionGuard, ObserveGuard, OverlayYieldGuard, emit_desktop_session_start,
    emit_session_end, emit_window_session_start,
};
use crate::session_state::ConnectionSessions;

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
        if let BuddyCommand::YieldOverlay { request, .. } = &cmd {
            self.responses.push_back(format!(
                "{{\"token\":{},\"yielded\":true,\"elapsed_ms\":1}}\n",
                request.token
            ));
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
        "sess-noop",
        42,
        99,
        "maya.exe",
        &serde_json::json!({"title": "Maya", "bounds": [0, 0, 800, 600]}),
    );
    emit_desktop_session_start(&sessions.buddy, "desktop-noop");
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
    emit_session_end(&sessions.buddy, "sess-noop");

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

    emit_window_session_start(
        &sessions.buddy,
        "sess-1",
        101,
        0xDEAD,
        "maya.exe",
        &serde_json::json!({
            "app_name": "maya.exe",
            "title": "Autodesk Maya",
            "bounds": [10, 20, 800, 600]
        }),
    );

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

    emit_session_end(&sessions.buddy, "sess-1");

    let deadline = Instant::now() + Duration::from_secs(2);
    let (events, restores): (Vec<BuddyEvent>, Vec<u64>) = loop {
        let guard = emitted.lock().unwrap();
        if guard.len() >= 11 {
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
            "timed out waiting for 11 emitted buddy commands"
        );
        std::thread::sleep(Duration::from_millis(5));
    };
    assert_eq!(events.len(), 10);
    assert!(matches!(
        &events[0],
        BuddyEvent::SessionStart {
            session,
            role: BuddyRole::Lead,
            label,
            target: Some(t),
            ..
        } if session == "sess-1" && label == "CUA: Autodesk Maya" && t.hwnd == Some(0xDEAD)
    ));
    assert!(matches!(
        &events[1],
        BuddyEvent::Status {
            session,
            status: BuddyStatus::Capture,
            ..
        } if session == "sess-1"
    ));
    assert!(matches!(
        &events[2],
        BuddyEvent::Orav {
            session,
            phase: OravPhase::Observe,
            ok: None,
            ..
        } if session == "sess-1"
    ));
    assert!(matches!(
        &events[3],
        BuddyEvent::Orav {
            session,
            phase: OravPhase::Observe,
            ok: Some(true),
            ..
        } if session == "sess-1"
    ));
    assert!(matches!(
        &events[4],
        BuddyEvent::Status {
            session,
            status: BuddyStatus::Done,
            ..
        } if session == "sess-1"
    ));
    assert!(matches!(
        &events[5],
        BuddyEvent::Interaction {
            session,
            kind: InteractionKind::Type { text_len: 5 },
            phase: InteractionPhase::Begin,
            ..
        } if session == "sess-1"
    ));
    assert!(matches!(
        &events[6],
        BuddyEvent::Interaction {
            session,
            kind: InteractionKind::Type { text_len: 5 },
            phase: InteractionPhase::End,
            ..
        } if session == "sess-1"
    ));
    assert!(matches!(
        &events[7],
        BuddyEvent::Interaction {
            session,
            kind: InteractionKind::Click { .. },
            phase: InteractionPhase::Begin,
            ..
        } if session == "sess-1"
    ));
    assert!(matches!(
        &events[8],
        BuddyEvent::Interaction {
            session,
            kind: InteractionKind::Click { .. },
            phase: InteractionPhase::Cancel,
            ..
        } if session == "sess-1"
    ));
    assert!(matches!(
        &events[9],
        BuddyEvent::SessionEnd { session } if session == "sess-1"
    ));

    let sync_cmds = synced.lock().unwrap();
    assert_eq!(sync_cmds.len(), 1);
    assert!(matches!(
        &sync_cmds[0],
        BuddyCommand::YieldOverlay { request, .. } if request.hwnd == Some(0xDEAD)
    ));
    if let BuddyCommand::YieldOverlay { request, .. } = &sync_cmds[0] {
        assert_eq!(restores, vec![request.token]);
    }
}
