use std::collections::VecDeque;
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use agent_buddy_client::{BuddyClient, BuddyTransport};
use agent_buddy_protocol::{
    BuddyCommand, BuddyEvent, BuddyRole, BuddyStatus, InteractionKind, InteractionPhase, OravPhase,
    ScreenRect, TargetRef,
};
use cua_driver_sdk::TrustedSessionOptions;
use cua_driver_sdk::remote::{
    DRIVER_ENVELOPE_VERSION, DriverChannelCapabilities, DriverEnvelopeChannel,
    DriverRequestEnvelope, DriverResponseEnvelope,
};
use dcc_cua_core::{ComputerUseAction, ComputerUseDriver};
use dcc_cua_shm::SharedImage;
use rstest::rstest;
use serde_json::json;

use super::handle_request;
use crate::TaskObservationMode;
use crate::request_handler::buddy::{
    CliBuddySession, InteractionGuard, ObserveGuard, OverlayYieldGuard, SessionStartAck,
    clear_trusted_overlay_pid_if_disconnected, emit_desktop_session_start,
    emit_desktop_session_start_detail, emit_session_end, emit_window_session_start,
    emit_window_session_start_detail, invocation_session_id, typing_rect_from_gui_info,
};

pub(crate) fn action_observation() -> dcc_cua_core::ComputerUseObservation {
    dcc_cua_core::ComputerUseObservation {
        observation_id: "control-observation".into(),
        window_handle: 42,
        process_id: 77,
        window_title: "Native tool".into(),
        width: 400,
        height: 200,
        source_rect: [-1800, 120, 800, 400],
        capture_backend: "native".into(),
        capture_provenance: json!({}),
        session_id: "task".into(),
    }
}

#[rstest]
fn semantic_feedback_uses_the_observed_control_in_physical_screen_coordinates() {
    use crate::request_handler::buddy::action_target::observed_action_target;
    let action = ComputerUseAction {
        observation_id: Some("control-observation".into()),
        element_token: Some("current-control".into()),
        text: Some("private typed content".into()),
        ..Default::default()
    };
    let root = json!({"elements":[{
        "element_token":"current-control", "name":"Notes", "value":"private typed content",
        "bounds_observation":{"x":10.0,"y":20.0,"width":100.0,"height":25.0}
    }]});
    let target = observed_action_target(77, 42, &action, Some(&root), Some(&action_observation()));
    assert_eq!(
        target.rect,
        Some(ScreenRect {
            x: -1780.0,
            y: 160.0,
            width: 200.0,
            height: 50.0
        })
    );
    assert_eq!(
        target.coord_space,
        Some(agent_buddy_protocol::CoordSpace::ScreenPhysical)
    );
    assert_eq!(target.label.as_deref(), Some("Notes"));
    assert!(
        !serde_json::to_string(&target)
            .unwrap()
            .contains("private typed content")
    );
}

#[rstest]
#[case("stale-observation", 77, 42)]
#[case("control-observation", 78, 42)]
#[case("control-observation", 77, 43)]
fn feedback_does_not_reuse_another_observation_or_native_target(
    #[case] observation_id: &str,
    #[case] pid: u32,
    #[case] hwnd: u64,
) {
    let action = ComputerUseAction {
        observation_id: Some(observation_id.into()),
        x: Some(10.0),
        y: Some(20.0),
        ..Default::default()
    };
    let target = crate::request_handler::buddy::action_target::observed_action_target(
        pid,
        hwnd,
        &action,
        None,
        Some(&action_observation()),
    );
    assert!(target.rect.is_none());
}

#[rstest]
#[case(-1800, 120)]
#[case(1820, 275)]
fn drag_feedback_projects_both_endpoints_without_changing_input(
    #[case] left: i32,
    #[case] top: i32,
) {
    use crate::request_handler::buddy::action_target::observed_action_feedback;
    let mut observation = action_observation();
    observation.source_rect = [left, top, 800, 300];
    let action = ComputerUseAction {
        action: "drag".to_owned(),
        observation_id: Some(observation.observation_id.clone()),
        path: serde_json::from_value(json!([{"x":12,"y":20},{"x":375,"y":180}])).unwrap(),
        ..Default::default()
    };
    let project = |obs| observed_action_feedback(77, 42, &action, None, Some(obs));
    let (InteractionKind::Drag { from, to }, target) = project(&observation).unwrap() else {
        panic!("drag expected")
    };
    assert_eq!(
        (from.x, from.y),
        (f64::from(left) + 24.0, f64::from(top) + 30.0)
    );
    assert_eq!(
        (to.x, to.y),
        (f64::from(left) + 750.0, f64::from(top) + 270.0)
    );
    assert_eq!(
        target.coord_space,
        Some(agent_buddy_protocol::CoordSpace::ScreenPhysical)
    );
    assert_eq!(target.anchor.as_deref(), Some("drag.left"));
    assert_eq!(action.path[0].x, 12.0);
    let mut stale = observation.clone();
    stale.observation_id = "stale".into();
    assert!(project(&stale).is_none());
    assert!(observed_action_feedback(77, 43, &action, None, Some(&observation)).is_none());
}

#[rstest]
#[case("drag", "middle", &["Shift"], Some("drag.shift.middle"))]
#[case("drag", "right", &["alt"], Some("drag.alt.right"))]
#[case("drag", "middle", &["shift","alt"], None)]
#[case("drag", "left", &["private text"], None)]
#[case("double_click", "left", &[], Some("click.double"))]
#[case("scroll", "left", &[], Some("wheel"))]
fn feedback_carries_only_recognized_gestures(
    #[case] name: &str,
    #[case] button: &str,
    #[case] modifiers: &[&str],
    #[case] expected: Option<&str>,
) {
    let observation = action_observation();
    let action = ComputerUseAction {
        action: name.into(),
        button: Some(button.into()),
        observation_id: Some(observation.observation_id.clone()),
        modifiers: modifiers.iter().map(|key| (*key).to_owned()).collect(),
        ..Default::default()
    };
    let (_, target) = crate::request_handler::buddy::action_target::observed_action_feedback(
        77,
        42,
        &action,
        None,
        Some(&observation),
    )
    .unwrap();
    assert_eq!(target.anchor.as_deref(), expected);
}

#[rstest]
fn background_activation_is_not_a_physical_click() {
    let action = ComputerUseAction {
        action: "click".into(),
        delivery_mode: Some("background".into()),
        ..Default::default()
    };
    let (_, target) = crate::request_handler::buddy::action_target::observed_action_feedback(
        77, 42, &action, None, None,
    )
    .unwrap();
    assert_eq!(target.anchor.as_deref(), Some("activate.semantic"));
}

#[rstest]
fn feedback_retains_raw_pointer_geometry_without_inventing_a_control() {
    let action = ComputerUseAction {
        observation_id: Some("control-observation".into()),
        x: Some(15.0),
        y: Some(30.0),
        ..Default::default()
    };
    let target = crate::request_handler::buddy::action_target::observed_action_target(
        77,
        42,
        &action,
        None,
        Some(&action_observation()),
    );
    assert_eq!(
        target.rect,
        Some(ScreenRect {
            x: -1770.0,
            y: 180.0,
            width: 2.0,
            height: 2.0
        })
    );
    assert!(target.label.is_none());
}

#[rstest]
fn companion_endpoint_override_is_exclusive_and_prefers_canonical_name() {
    use crate::request_handler::buddy::companion_endpoints;
    assert_eq!(
        companion_endpoints(Some(" agent-test "), Some("old-test")),
        vec!["agent-test"]
    );
    assert_eq!(
        companion_endpoints(None, Some("old-test")),
        vec!["old-test"]
    );
    assert_eq!(
        companion_endpoints(Some(" "), Some("old-test")),
        vec!["old-test"]
    );
    #[cfg(windows)]
    assert_eq!(
        companion_endpoints(None, None),
        vec![r"\\.\pipe\agent-buddy-v1", r"\\.\pipe\dcc-buddy-v1"]
    );
}

#[rstest]
fn launch_feedback_exposes_stages_without_executable_arguments() {
    let (client, _, synced) = mock_buddy_pair();
    crate::request_handler::buddy::emit_launch_progress(
        &client,
        "launch-test",
        "Maya",
        None,
        BuddyStatus::Connecting,
        "Starting application",
    );
    crate::request_handler::buddy::emit_launch_progress(
        &client,
        "launch-test",
        "Maya",
        Some(42),
        BuddyStatus::Connecting,
        "Waiting for application window",
    );
    let commands = synced.lock().unwrap();
    let events: Vec<_> = commands
        .iter()
        .filter_map(|command| match command {
            BuddyCommand::Emit { event, .. } => Some(event),
            _ => None,
        })
        .collect();
    assert_eq!(events.len(), 4);
    assert!(matches!(
        events[0],
        BuddyEvent::SessionStart { target: None, .. }
    ));
    assert!(
        matches!(events[2], BuddyEvent::SessionStart { target: Some(target), .. }
        if target.pid == Some(42) && target.hwnd.is_none())
    );
    assert!(matches!(
        events[3],
        BuddyEvent::Status {
            status: BuddyStatus::Connecting,
            ..
        }
    ));
}

/// Desktop-session snapshots capture pixels through the same feedback path as
/// window snapshots, so a companion exit must restore the native cursor and
/// probe for a reconnect on them too.
#[rstest]
fn desktop_session_snapshots_use_feedback_recovery() {
    use crate::request_handler::request_timing::is_feedback_request;
    assert!(is_feedback_request(&Request::DesktopSessionSnapshot {
        session_id: "desk-1".into(),
        task_grant_id: "grant-desk-1".into(),
        desktop_capability: "cap-desk-1".into(),
    }));
    assert!(is_feedback_request(&Request::Snapshot {
        session_id: "window-1".into(),
        task_grant_id: "grant-1".into(),
        window_capability: "cap-1".into(),
        max_depth: 0,
        max_nodes: 0,
        activate_before: false,
        capture_diagnostics: false,
        native_capture_popup_window_handles: Vec::new(),
        capture_mode: None,
        widget: None,
        capture_timeout_ms: None,
        scoped_frame: None,
    }));
}

/// A launch that succeeded while the companion was absent keeps its PID-bearing
/// session in `sessions.launches`. Reconnect must replay it with the stored
/// label and PID and report its waiting status, without any executable path.
#[rstest]
fn reconnect_replays_tracked_launch_sessions() {
    use crate::session_state::HostLaunchSession;

    let (client, _emitted, synced) = mock_buddy_pair();
    let mut sessions = ConnectionSessions::with_buddy_client(client);
    sessions.launches.insert(
        "launch-waiting".into(),
        HostLaunchSession {
            runtime_session_id: "runtime-launch-waiting".into(),
            task_grant_id: "grant-waiting".into(),
            application_label: "Maya".into(),
            process_id: 4242,
        },
    );

    crate::request_handler::request_timing::replay_tracked_launches(&mut sessions);

    let commands = synced.lock().unwrap();
    let events: Vec<_> = commands
        .iter()
        .filter_map(|command| match command {
            BuddyCommand::Emit { event, .. } => Some(event),
            _ => None,
        })
        .collect();
    assert!(events.iter().any(|event| matches!(
        event,
        BuddyEvent::SessionStart { session, label, target: Some(target), .. }
            if session == "launch-waiting" && label == "Maya" && target.pid == Some(4242)
    )));
    assert!(events.iter().any(|event| matches!(
        event,
        BuddyEvent::Status { session, detail: Some(detail), .. }
            if session == "launch-waiting" && detail == "Waiting for application window"
    )));
}
use crate::session_state::ConnectionSessions;
use crate::{CancellationRegistry, HostAction, Request, SnapshotTransport, TaskGrant};

#[rstest]
#[case(true)]
#[case(false)]
#[tokio::test]
async fn dispatched_window_feedback_uses_the_actors_own_acknowledged_connection(
    #[case] shared_connected: bool,
) {
    let driver =
        ComputerUseDriver::from_test_remote_channel(Arc::new(MockDesktopEnvelopeChannel)).unwrap();
    let (shared, _, shared_frames) = mock_buddy_pair();
    let mut sessions = ConnectionSessions::with_buddy_client(if shared_connected {
        shared
    } else {
        BuddyClient::noop()
    });
    let mut recordings = Vec::new();
    // The first two CUA tasks are simultaneous attachments to the same agent.
    for (task, actor_id, role) in [
        ("task-a", "worker", "model"),
        ("task-b", "worker", "model"),
        ("task-c", "sibling", "rig"),
    ] {
        let (client, queued, synced) = mock_buddy_pair_with_ownership(true);
        let context = serde_json::from_value(json!({"session_id":actor_id,
            "parent_session_id":"lead","role":role}))
        .unwrap();
        let mut actor = CliBuddySession::with_context(client, context);
        let mut host = super::cached_host_session(&driver);
        let target = json!({"pid":host.target_process_id,"window_id":host.target_window_handle});
        assert!(actor.start_window(Some(&target), "DCC"));
        host.agent_buddy = Some(actor);
        sessions.windows.insert(task.into(), host);
        recordings.push((task, actor_id, role, queued, synced));
    }
    for (task, actor_id, role, queued, synced) in recordings {
        let request = |capability: &str| Request::Snapshot {
            session_id: task.into(),
            task_grant_id: "grant-1".into(),
            window_capability: capability.into(),
            max_depth: 0,
            max_nodes: 0,
            activate_before: false,
            capture_diagnostics: false,
            native_capture_popup_window_handles: vec![],
            capture_mode: None,
            widget: None,
            capture_timeout_ms: None,
            scoped_frame: None,
        };
        let mut transport = Some(SnapshotTransport::BinaryFrame);
        let registry = CancellationRegistry::default();
        sessions.allow_buddy_reconnect = shared_connected;
        let before_rejection = shared_frames.lock().unwrap().len();
        assert!(
            handle_request(
                &driver,
                &mut sessions,
                &mut transport,
                &mut None,
                &registry,
                request("wrong-capability")
            )
            .await
            .is_err()
        );
        assert_eq!(shared_frames.lock().unwrap().len(), before_rejection);
        sessions.allow_buddy_reconnect = false;
        assert_eq!(
            synced
                .lock()
                .unwrap()
                .iter()
                .filter(|c| matches!(c, BuddyCommand::Emit { .. }))
                .count(),
            1
        );
        // The fake driver cannot capture pixels; the real Host still emits the observe lifecycle.
        let _ = handle_request(
            &driver,
            &mut sessions,
            &mut transport,
            &mut None,
            &registry,
            request("capability-1"),
        )
        .await;
        let _ = handle_request(
            &driver,
            &mut sessions,
            &mut transport,
            &mut None,
            &registry,
            Request::StopSession {
                session_id: task.into(),
            },
        )
        .await;
        let events: Vec<_> = synced
            .lock()
            .unwrap()
            .iter()
            .filter_map(|c| match c {
                BuddyCommand::Emit { event, .. } => Some(event.clone()),
                _ => None,
            })
            .collect();
        assert!(
            matches!(&events[0], BuddyEvent::SessionStart {session,role: actual,parent,target:Some(target),..}
            if session == actor_id && json!(actual) == role && parent.as_deref() == Some("lead")
                && target.pid == Some(42) && target.hwnd == Some(77))
        );
        assert!(
            events.iter().any(
                |e| matches!(e, BuddyEvent::Status { session, target: Some(t),.. }
            if session == actor_id && t.hwnd == Some(77))
            ),
            "{events:?}"
        );
        assert!(
            matches!(events.last(), Some(BuddyEvent::SessionEnd {session}) if session == actor_id)
        );
        assert!(queued.lock().unwrap().is_empty());
    }
    assert!(
        !shared_frames
            .lock()
            .unwrap()
            .iter()
            .any(|c| matches!(c, BuddyCommand::Emit { .. }))
    );
}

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
    owned_start: bool,
    commands: Arc<Mutex<Vec<BuddyCommand>>>,
    responses: VecDeque<String>,
}

impl BuddyTransport for MockSyncTransport {
    fn write_frame(&mut self, jsonl: &str) -> std::io::Result<()> {
        let cmd = BuddyCommand::from_jsonl(jsonl)
            .map_err(|err| std::io::Error::new(std::io::ErrorKind::InvalidData, err))?;
        if matches!(
            &cmd,
            BuddyCommand::Emit {
                event: BuddyEvent::SessionStart { .. },
                ..
            }
        ) {
            let wire: serde_json::Value = serde_json::from_str(jsonl).unwrap();
            assert_eq!(
                wire["connection_owned"].as_bool().unwrap_or(false),
                self.owned_start
            );
        }
        match &cmd {
            BuddyCommand::YieldOverlay { request, .. } => {
                self.responses.push_back(format!(
                    "{{\"token\":{},\"yielded\":true,\"elapsed_ms\":1}}\n",
                    request.token
                ));
            }
            BuddyCommand::Ping { token } => {
                self.responses.push_back(format!(
                    "{{\"pong\":{},\"version\":\"0.2.2\",\"protocol_version\":2,\"pid\":4242,\"capabilities\":[\"connection_owned\"]}}\n",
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

pub(crate) fn mock_buddy_pair() -> (BuddyClient, RecordedCommands, RecordedCommands) {
    mock_buddy_pair_with_ownership(false)
}

fn mock_buddy_pair_with_ownership(
    owned_start: bool,
) -> (BuddyClient, RecordedCommands, RecordedCommands) {
    let emitted = Arc::new(Mutex::new(Vec::new()));
    let synced = Arc::new(Mutex::new(Vec::new()));
    let client = BuddyClient::from_transports(
        "mock://buddy",
        Box::new(MockEmitTransport {
            commands: Arc::clone(&emitted),
        }),
        Box::new(MockSyncTransport {
            owned_start,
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

#[rstest]
#[case(true)]
#[case(false)]
fn condition_wait_reports_pending_then_verified_or_interrupted(#[case] completed: bool) {
    let (client, emitted, _) = mock_buddy_pair();
    let target = TargetRef {
        pid: Some(42),
        hwnd: Some(100),
        ..Default::default()
    };
    let guard = ObserveGuard::begin_wait(&client, "condition", Some(target)).expect("wait guard");
    if completed {
        guard.finish(true);
    } else {
        drop(guard);
    }
    let deadline = Instant::now() + Duration::from_secs(2);
    while emitted.lock().unwrap().len() < 4 {
        assert!(Instant::now() < deadline, "missing wait feedback");
        std::thread::sleep(Duration::from_millis(5));
    }
    let events: Vec<BuddyEvent> = emitted
        .lock()
        .unwrap()
        .iter()
        .filter_map(|cmd| match cmd {
            BuddyCommand::Emit { event, .. } => Some(event.clone()),
            _ => None,
        })
        .collect();
    assert!(
        matches!(&events[0], BuddyEvent::Status { status: BuddyStatus::Busy, target: Some(t), .. } if t.hwnd == Some(100))
    );
    assert!(matches!(
        &events[1],
        BuddyEvent::Orav {
            phase: OravPhase::Verify,
            ok: None,
            ..
        }
    ));
    assert!(
        matches!(&events[2], BuddyEvent::Orav { phase: OravPhase::Verify, ok: Some(ok), .. } if *ok == completed)
    );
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
                    "{{\"pong\":{},\"version\":\"0.2.2\",\"protocol_version\":2,\"pid\":4242,\"capabilities\":[\"connection_owned\"]}}\n",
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
async fn interrupted_session_health_survives_a_disconnected_actor() {
    let driver =
        ComputerUseDriver::from_test_remote_channel(Arc::new(MockDesktopEnvelopeChannel)).unwrap();
    let (shared, _, _) = mock_buddy_pair();
    let mut sessions = ConnectionSessions::with_buddy_client(shared);
    sessions.allow_buddy_reconnect = true;
    let mut host = super::cached_host_session(&driver);
    host.interrupted = true;
    host.agent_buddy = Some(CliBuddySession::with_context(
        BuddyClient::noop(),
        serde_json::from_value(json!({"session_id":"worker"})).unwrap(),
    ));
    sessions.windows.insert("session-1".into(), host);
    let (result, _) = handle_request(
        &driver,
        &mut sessions,
        &mut Some(SnapshotTransport::BinaryFrame),
        &mut None,
        &CancellationRegistry::default(),
        Request::SessionHealth {
            session_id: "session-1".into(),
            task_grant_id: "grant-1".into(),
            window_capability: "capability-1".into(),
            policy: Default::default(),
        },
    )
    .await
    .unwrap();
    assert_eq!(result["type"], "session_health");
    assert!(
        result["health"]["blockers"]
            .as_array()
            .unwrap()
            .contains(&json!("session_interrupted"))
    );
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
pub(crate) struct MockDesktopEnvelopeChannel;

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

    // Canonical `ComputerUseSession::target()` serialization shape: the Buddy
    // boundary must read `pid`/`window_id`, not legacy aliases.
    let target = json!({
        "pid": 202,
        "window_id": 0xBEEF,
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
        } if session == "cli-sess-1" && label == "Blender"
            && t.pid == Some(202) && t.hwnd == Some(0xBEEF)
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

    // CLI observe/interaction frames now use the ordered sync transport, so
    // SessionEnd is the final Buddy event and is never overtaken by a queued
    // frame recreating the session at the daemon.
    let session_events: Vec<_> = sync_cmds
        .iter()
        .filter_map(|cmd| match cmd {
            BuddyCommand::Emit { event, .. } => Some(event),
            _ => None,
        })
        .collect();
    assert!(session_events.iter().any(|event| matches!(
        event,
        BuddyEvent::Interaction { session, kind: InteractionKind::Click { .. }, phase: InteractionPhase::End, .. }
            if session == "cli-sess-1"
    )));
    assert!(matches!(
        session_events.last(),
        Some(BuddyEvent::SessionEnd { session }) if session == "cli-sess-1"
    ));
    // Only the SDK's fire-and-forget overlay restore may remain on the async
    // queue; it carries no session identity and cannot recreate a session.
    assert!(
        emitted
            .lock()
            .unwrap()
            .iter()
            .all(|cmd| matches!(cmd, BuddyCommand::RestoreOverlay { .. }))
    );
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

    // Paths, queries and fragments must not leak into Buddy session snapshots.
    let nav = InteractionGuard::begin_browser_navigate(
        &client,
        "sess-browser",
        target.clone(),
        "https://example.com/private?token=SECRET#frag",
    )
    .expect("navigate guard");
    nav.finish(true);

    // An explicit `element_ref: null` must not shadow the dispatched `ref`.
    let ext_type = InteractionGuard::begin_browser_extension_call(
        &client,
        "sess-browser",
        target,
        "type",
        &json!({"element_ref": null, "ref": "el-42", "text": "hello world"}),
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

    // No serialized frame may retain the path/query/fragment of a navigation.
    let frames = format!("{:?}", emitted.lock().unwrap());
    assert!(
        !frames.contains("SECRET"),
        "navigation query must be redacted"
    );
    assert!(
        !frames.contains("#frag"),
        "navigation fragment must be redacted"
    );

    assert!(matches!(
        &events[0],
        BuddyEvent::Interaction {
            session,
            kind: InteractionKind::Click { .. },
            target,
            phase: InteractionPhase::Begin,
        } if session == "sess-browser" && target.label.as_deref() == Some("https://example.com")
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
    // Unit-test builds are suppressed deterministically (cfg!(test)), with the
    // sidecarkit guard as a runtime fallback, so the default client is a noop
    // that must never reconnect to a real daemon.
    assert!(!default_sessions.allow_buddy_reconnect);
    assert!(!default_sessions.buddy.is_connected());
}

/// Finding 6: concurrent CLI invocations must not share a Buddy session ID,
/// otherwise the first `SessionEnd` deletes the other process's session.
#[rstest]
fn concurrent_cli_invocations_use_independent_buddy_session_ids() {
    let first = invocation_session_id("dcc-cua-cli");
    let second = invocation_session_id("dcc-cua-cli");
    assert_ne!(first, second, "each invocation needs its own Buddy session");
    assert!(first.starts_with("dcc-cua-cli-"));
    assert!(second.starts_with("dcc-cua-cli-"));
    // Empty logical names still produce a usable, unique ID.
    assert_ne!(invocation_session_id(""), invocation_session_id(""));

    let (client_a, _, synced_a) = mock_buddy_pair();
    let (client_b, _, synced_b) = mock_buddy_pair();
    let target = json!({
        "pid": 10, "window_id": 20, "title": "App",
        "app_name": "app.exe", "bounds": [0, 0, 1, 1]
    });
    let mut a = CliBuddySession::with_client(client_a, first.clone());
    let mut b = CliBuddySession::with_client(client_b, second.clone());
    a.start_window(Some(&target), "app.exe");
    b.start_window(Some(&target), "app.exe");
    a.finish();
    b.finish();

    let session_of = |cmds: &RecordedCommands| -> Vec<String> {
        cmds.lock()
            .unwrap()
            .iter()
            .filter_map(|cmd| match cmd {
                BuddyCommand::Emit {
                    event: BuddyEvent::SessionStart { session, .. },
                    ..
                }
                | BuddyCommand::Emit {
                    event: BuddyEvent::SessionEnd { session },
                    ..
                } => Some(session.clone()),
                _ => None,
            })
            .collect()
    };
    let a_sessions = session_of(&synced_a);
    let b_sessions = session_of(&synced_b);
    assert_eq!(a_sessions, vec![first.clone(), first]);
    assert_eq!(b_sessions, vec![second.clone(), second]);
    assert_ne!(a_sessions[0], b_sessions[0]);
}

/// Finding 7: the Buddy boundary reads the canonical core keys (`pid` /
/// `window_id`) so identity and per-window overlay yield survive.
#[rstest]
fn buddy_target_uses_canonical_core_window_keys() {
    let canonical = json!({"pid": 202, "window_id": 0xBEEF, "title": "Blender"});
    assert_eq!(crate::target_hwnd(Some(&canonical)), 0xBEEF);
    // Legacy aliases remain tolerated for older callers.
    let legacy = json!({"process_id": 202, "window_handle": 0xBEEF});
    assert_eq!(crate::target_hwnd(Some(&legacy)), 0xBEEF);
}

/// Finding 8: a timed-out overlay-PID ping must not suppress `SessionEnd`
/// when the session itself was confirmed synchronously.
struct StalePidSyncTransport {
    commands: Arc<Mutex<Vec<BuddyCommand>>>,
    ping_count: Arc<Mutex<usize>>,
    responses: VecDeque<String>,
}

impl BuddyTransport for StalePidSyncTransport {
    fn write_frame(&mut self, jsonl: &str) -> std::io::Result<()> {
        let cmd = BuddyCommand::from_jsonl(jsonl)
            .map_err(|err| std::io::Error::new(std::io::ErrorKind::InvalidData, err))?;
        if let BuddyCommand::Ping { token } = cmd {
            let mut count = self.ping_count.lock().unwrap();
            *count += 1;
            let pid = if *count == 1 { 4242 } else { 0 };
            drop(count);
            self.responses.push_back(format!(
                "{{\"pong\":{},\"version\":\"0.2.2\",\"protocol_version\":2,\"pid\":{}}}\n",
                token, pid
            ));
            return Ok(());
        }
        self.commands.lock().unwrap().push(cmd);
        Ok(())
    }
    fn read_line_timeout(&mut self, _timeout: Duration) -> std::io::Result<Option<String>> {
        Ok(self.responses.pop_front())
    }
}

#[rstest]
fn dispatched_actor_on_legacy_daemon_sends_no_mutations() {
    let commands = Arc::new(Mutex::new(Vec::new()));
    let client = BuddyClient::from_transports(
        "mock://legacy",
        Box::new(MockEmitTransport {
            commands: Arc::clone(&commands),
        }),
        Box::new(StalePidSyncTransport {
            commands: Arc::clone(&commands),
            ping_count: Arc::new(Mutex::new(0)),
            responses: VecDeque::new(),
        }),
    );
    let mut actor = CliBuddySession::with_context(
        client,
        serde_json::from_value(json!({"session_id":"shared-worker","role":"model"})).unwrap(),
    );
    let target = json!({"pid":42,"window_id":7});
    assert!(!actor.start_window(Some(&target), "DCC"));
    if let Some(guard) = actor.begin_observe(Some(&target)) {
        guard.finish(false);
    }
    actor.finish();
    assert!(commands.lock().unwrap().is_empty());
}

#[rstest]
fn session_end_emitted_when_overlay_pid_probe_fails() {
    let commands = Arc::new(Mutex::new(Vec::new()));
    let ping_count = Arc::new(Mutex::new(0));
    let client = BuddyClient::from_transports(
        "mock://buddy",
        Box::new(MockEmitTransport {
            commands: Arc::clone(&commands),
        }),
        Box::new(StalePidSyncTransport {
            commands: Arc::clone(&commands),
            ping_count: Arc::clone(&ping_count),
            responses: VecDeque::new(),
        }),
    );
    let target = json!({"pid": 1, "window_id": 2, "title": "App"});
    // The session is confirmed by the emit_sync barrier, but the follow-up PID
    // ping reports pid=0: overlay attribution fails, session start succeeded.
    let ack: SessionStartAck = emit_window_session_start_detail(
        &client,
        "stale-pid-conn",
        "stale-pid",
        1,
        2,
        "app.exe",
        &target,
    );
    assert!(ack.session_confirmed);
    assert!(!ack.overlay_pid_confirmed);
    assert!(!emit_window_session_start(
        &client,
        "stale-pid-conn",
        "stale-pid",
        1,
        2,
        "app.exe",
        &target
    ));

    let mut buddy = CliBuddySession::with_client(client, "stale-pid");
    assert!(!buddy.start_window(Some(&target), "app.exe")); // PID probe rejected
    buddy.finish();
    assert!(commands.lock().unwrap().iter().any(|cmd| matches!(
        cmd,
        BuddyCommand::Emit { event: BuddyEvent::SessionEnd { session }, .. }
            if session == "stale-pid"
    )));
}

/// The desktop path splits session confirmation from overlay-PID confirmation
/// the same way as the window path.
#[rstest]
fn desktop_start_ack_separates_session_from_overlay_pid() {
    let (client, _, _synced) = mock_buddy_pair();
    let ack = emit_desktop_session_start_detail(&client, "desktop-conn", "desktop-sess");
    assert!(ack.session_confirmed && ack.overlay_pid_confirmed);
    assert!(emit_desktop_session_start(
        &client,
        "desktop-conn",
        "desktop-sess"
    ));
}

/// Finding 12: the cooldown must not suppress the first retry after an
/// initial failed daemon construction.
#[rstest]
fn failed_default_construction_does_not_seed_reconnect_cooldown() {
    let sessions = ConnectionSessions::default();
    // `try_connect` cannot reach a daemon in tests; the first retry window
    // must remain unarmed so the first eligible request can reconnect.
    if !sessions.buddy.is_connected() {
        assert!(sessions.last_buddy_connect_attempt.is_none());
    }
}

/// Finding 10: a cached `is_connected == true` that is stale after a daemon
/// restart must not keep a PID from the dead connection scoped to the request.
/// Failed reconnects are throttled as well; the first retry after a proven
/// dead link still runs immediately and clears its trusted PID scope.
#[rstest]
fn stale_buddy_link_is_probed_and_its_pid_scope_cleared() {
    #[cfg(windows)]
    dcc_cua_core::set_connection_trusted_buddy_overlay_pid("conn-stale-restart", Some(77_001));

    let client = BuddyClient::from_transports(
        "mock://stale-buddy",
        Box::new(MockEmitTransport {
            commands: Arc::new(Mutex::new(Vec::new())),
        }),
        Box::new(FailingSyncTransport), // ping write fails -> stale link detected
    );
    assert!(client.is_connected()); // cached flag is stale until probed

    let mut sessions = ConnectionSessions::with_buddy_client(client);
    sessions.allow_buddy_reconnect = true;
    sessions.last_buddy_connect_attempt = None;
    sessions.connection_id = "conn-stale-restart".to_owned();

    // The boundary probe writes a ping; the failing transport flips the cached
    // flag to false, which proves the stale link was detected. Whether the
    // replacement connects depends on a daemon being present, so assert the
    // invariant shared by both outcomes: every attempted replacement seeds
    // the cooldown, including a missing optional service.
    let reconnected = sessions.ensure_buddy_connected();
    assert!(
        !sessions.buddy.is_connected() || reconnected,
        "a stale link must either be replaced by a live client or marked dead"
    );
    assert!(
        sessions.last_buddy_connect_attempt.is_some(),
        "failed attempts must also be throttled"
    );
    #[cfg(windows)]
    assert_eq!(
        dcc_cua_core::trusted_buddy_overlay_pid_for_connection("conn-stale-restart"),
        None,
        "the dead link's trusted PID must not scope the next request"
    );
}

/// Barrier pong times out: `emit_sync` writes the frame, retires the
/// desynchronized connection (`!is_connected()`), and `finish_inner_with`
/// reconnects once on native endpoints to emit `SessionEnd`.
struct TimeoutBarrierSyncTransport {
    commands: RecordedCommands,
}

impl BuddyTransport for TimeoutBarrierSyncTransport {
    fn write_frame(&mut self, jsonl: &str) -> std::io::Result<()> {
        let cmd = BuddyCommand::from_jsonl(jsonl)
            .map_err(|err| std::io::Error::new(std::io::ErrorKind::InvalidData, err))?;
        self.commands.lock().unwrap().push(cmd);
        Ok(())
    }

    fn read_line_timeout(&mut self, _timeout: Duration) -> std::io::Result<Option<String>> {
        Ok(None) // barrier pong times out -> stream retired by write_and_confirm
    }
}

/// Finding 13: a SessionStart barrier timeout must not strand the possibly
/// created daemon session. After `agent-buddy-client` retires the
/// desynchronized stream, `finish_inner_with` reconnects on the native endpoint
/// to flush the best-effort `SessionEnd`.
#[rstest]
fn session_start_barrier_timeout_still_emits_session_end() {
    let commands = Arc::new(Mutex::new(Vec::new()));
    let client = BuddyClient::from_transports(
        "fixture-timeout-barrier",
        Box::new(MockEmitTransport {
            commands: Arc::clone(&commands),
        }),
        Box::new(TimeoutBarrierSyncTransport {
            commands: Arc::clone(&commands),
        }),
    );

    let mut buddy = CliBuddySession::with_client(client, "timeout-sess");
    // The barrier pong times out, retiring the stream before the PID probe.
    assert!(!buddy.start_desktop());
    assert!(!buddy.is_connected());

    let replacement = BuddyClient::from_transports(
        "fixture-timeout-barrier",
        Box::new(MockEmitTransport {
            commands: Arc::clone(&commands),
        }),
        Box::new(MockSyncTransport {
            owned_start: false,
            commands: Arc::clone(&commands),
            responses: VecDeque::new(),
        }),
    );
    buddy.finish_inner_with(|endpoint| {
        assert_eq!(endpoint, "fixture-timeout-barrier");
        replacement
    });

    let cmds = commands.lock().unwrap();
    let start_idx = cmds.iter().position(|cmd| {
        matches!(
            cmd,
            BuddyCommand::Emit { event: BuddyEvent::SessionStart { session, .. }, .. }
                if session == "timeout-sess"
        )
    });
    let end_idx = cmds.iter().position(|cmd| {
        matches!(
            cmd,
            BuddyCommand::Emit { event: BuddyEvent::SessionEnd { session }, .. }
                if session == "timeout-sess"
        )
    });
    assert!(start_idx.is_some(), "SessionStart frame must be written");
    assert!(
        end_idx.is_some(),
        "SessionEnd must be flushed even when the start barrier timed out"
    );
    assert!(
        start_idx.unwrap() < end_idx.unwrap(),
        "SessionEnd must follow SessionStart on the ordered channel"
    );
}

/// Finding 10: a daemon restart inside the reconnect cooldown must not skip
/// the replacement. Once a previously live link is proven dead by the liveness
/// probe, the current eligible request must replace it even if a successful
/// connect armed the cooldown moments earlier; otherwise the first session's
/// Buddy start is lost because the reused session never crosses this boundary.
#[rstest]
fn proven_dead_link_bypasses_recent_connect_cooldown() {
    #[cfg(windows)]
    dcc_cua_core::set_connection_trusted_buddy_overlay_pid("conn-restart-cool", Some(88_001));

    // The cached flag says connected, but the liveness probe's write fails
    // (daemon restarted right after a successful connect) -> link proven dead.
    let client = BuddyClient::from_transports(
        "mock://restart-in-cooldown",
        Box::new(MockEmitTransport {
            commands: Arc::new(Mutex::new(Vec::new())),
        }),
        Box::new(FailingSyncTransport),
    );
    assert!(client.is_connected());

    let mut sessions = ConnectionSessions::with_buddy_client(client);
    sessions.allow_buddy_reconnect = true;
    sessions.connection_id = "conn-restart-cool".to_owned();
    // Simulate a successful connect a moment ago so the cooldown is armed.
    sessions.last_buddy_connect_attempt = Some(Instant::now());

    // A recent successful connect armed the cooldown; the fix must still
    // replace the proven-dead link instead of returning early. The mock link
    // carries a distinctive endpoint, so a change of endpoint proves the
    // replacement path ran (whether or not a daemon happens to be present).
    let reconnected = sessions.ensure_buddy_connected();
    assert_ne!(
        sessions.buddy.endpoint(),
        Some("mock://restart-in-cooldown"),
        "a proven-dead link must be replaced even inside the recent-connect cooldown"
    );
    let _ = reconnected;
    #[cfg(windows)]
    assert_eq!(
        dcc_cua_core::trusted_buddy_overlay_pid_for_connection("conn-restart-cool"),
        None,
        "the dead link's trusted PID must not scope the next request"
    );
}
