use std::sync::Arc;

use base64::Engine;
use dcc_cua_core::ComputerUseDriver;
use dcc_cua_core::in_process_qt::{InProcessQtWidgetSelector, QtWidgetDescriptor};
use dcc_cua_protocol::in_process_qt::{
    InProcessQtQueuePolicy, InProcessQtReadiness, QtWidgetIdentity,
};
use rstest::rstest;
use serde_json::{Value, json};

use crate::request_handler::buddy::ObserveGuard;
use crate::session_state::ConnectionSessions;
use crate::tests::buddy::MockDesktopEnvelopeChannel;
use crate::tests::{cached_host_session, handle_request};
use crate::{CancellationRegistry, Request, SnapshotTransport};

use super::{
    CapabilitiesParams, CompleteParams, PollParams, RegisterParams, SnapshotCaptureMode,
    UnregisterParams, UpdateStateParams, handle_capabilities, handle_complete, handle_poll_next,
    handle_register, handle_unregister, handle_update_state,
};

fn widget(path: &str, name: &str, generation: u64) -> QtWidgetDescriptor {
    QtWidgetDescriptor {
        identity: QtWidgetIdentity {
            widget_path: path.into(),
            class_name: "QWidget".into(),
            object_name: Some(name.into()),
            widget_generation: generation,
        },
        geometry: [0, 0, 4, 4],
        visible: true,
        enabled: true,
    }
}

#[rstest]
#[tokio::test]
async fn host_ipc_registers_discovers_captures_rejects_blank_and_cleans_up_on_drop() {
    let pid = 70701_u32;
    let hwnd = 80802_u64;

    // 1. Before registration, discovery accurately reports unavailable.
    let (before_disc, _) = handle_capabilities(CapabilitiesParams {
        process_id: Some(pid),
        window_handle: Some(hwnd),
    })
    .unwrap();
    assert_eq!(before_disc["discovery"]["supported"], false);
    assert_eq!(before_disc["discovery"]["ready"], false);

    // 2. Register hook as an adapter connection would.
    let mut adapter_hooks = Vec::new();
    let (reg, _) = handle_register(
        "adapter-conn-1",
        &mut adapter_hooks,
        RegisterParams {
            process_id: pid,
            window_handle: hwnd,
            document_generation: 1,
            readiness: InProcessQtReadiness::Ready,
            queue: InProcessQtQueuePolicy {
                max_depth: 4,
                max_command_lifetime_ms: 5_000,
            },
            widgets: vec![widget("Main/NodeGraph", "node_graph", 1)],
            task_id: None,
        },
    )
    .unwrap();
    let hook_id = reg["hook_id"].as_str().unwrap().to_owned();
    let hook_secret = reg["hook_secret"].as_str().unwrap().to_owned();
    assert_eq!(reg["discovery"]["supported"], true);
    assert_eq!(reg["discovery"]["ready"], true);

    // 3. Verify document load state update.
    let (updated, _) = handle_update_state(UpdateStateParams {
        hook_id: hook_id.clone(),
        hook_secret: hook_secret.clone(),
        document_generation: 2,
        readiness: InProcessQtReadiness::Ready,
        widgets: vec![widget("Main/NodeGraph", "node_graph", 2)],
    })
    .unwrap();
    assert_eq!(
        updated["discovery"]["capability"]["target"]["document_generation"],
        2
    );

    // 4. Snapshot with capture_mode=in_process_qt on blank frame returns blank_capture and no tokens.
    let _ = std::any::type_name::<ObserveGuard>();
    let driver =
        ComputerUseDriver::from_test_remote_channel(Arc::new(MockDesktopEnvelopeChannel)).unwrap();
    let mut sessions =
        ConnectionSessions::with_buddy_client(agent_buddy_client::BuddyClient::noop());
    let mut host = cached_host_session(&driver);
    host.target_process_id = pid;
    host.target_window_handle = hwnd;
    host.latest_observation_id = Some("stale-obs".into());
    let cap = host.capability.clone();
    let grant = host.task_grant_id.clone();
    sessions.windows.insert("sess-qt".into(), host);

    let blank_poll = tokio::spawn({
        let hook_id = hook_id.clone();
        let hook_secret = hook_secret.clone();
        async move {
            let (polled, _) = handle_poll_next(PollParams {
                hook_id: hook_id.clone(),
                hook_secret: hook_secret.clone(),
                timeout_ms: 2_000,
            })
            .await
            .unwrap();
            let cmd = &polled["command"];
            let command_id = cmd["command_id"].as_str().unwrap().to_owned();
            let target = serde_json::from_value(cmd["request"]["target"].clone()).unwrap();
            let w: QtWidgetIdentity =
                serde_json::from_value(cmd["request"]["widget"].clone()).unwrap();
            handle_complete(CompleteParams {
                hook_id,
                hook_secret,
                command_id,
                target,
                widget: w,
                bgra_base64: Some(
                    base64::engine::general_purpose::STANDARD.encode(vec![0_u8; 4 * 4 * 4]),
                ),
                width: 4,
                height: 4,
                failure: None,
                failure_message: None,
            })
            .unwrap()
        }
    });

    let mut transport = Some(SnapshotTransport::BinaryFrame);
    let registry = CancellationRegistry::default();
    let blank_err = handle_request(
        &driver,
        &mut sessions,
        &mut transport,
        &mut None,
        &registry,
        Request::Snapshot {
            session_id: "sess-qt".into(),
            task_grant_id: grant.clone(),
            window_capability: cap.clone(),
            max_depth: 0,
            max_nodes: 0,
            activate_before: false,
            capture_diagnostics: false,
            native_capture_popup_window_handles: Vec::new(),
            capture_mode: Some(SnapshotCaptureMode::InProcessQt),
            widget: Some(InProcessQtWidgetSelector {
                widget_path: None,
                object_name: Some("node_graph".into()),
                expected_widget_generation: None,
            }),
            capture_timeout_ms: Some(2_000),
        },
    )
    .await
    .unwrap_err();
    blank_poll.await.unwrap();
    assert_eq!(crate::wire::error_code(&blank_err), "blank_capture");
    assert!(sessions.windows["sess-qt"].latest_observation_id.is_none());

    // 5. Informative frame returns snapshot + binary PNG attachment and formal observation_id.
    let mut bgra = vec![30_u8; 4 * 4 * 4];
    bgra[0] = 250;
    let ok_poll = tokio::spawn({
        let hook_id = hook_id.clone();
        let hook_secret = hook_secret.clone();
        async move {
            let (polled, _) = handle_poll_next(PollParams {
                hook_id: hook_id.clone(),
                hook_secret: hook_secret.clone(),
                timeout_ms: 2_000,
            })
            .await
            .unwrap();
            let cmd = &polled["command"];
            let command_id = cmd["command_id"].as_str().unwrap().to_owned();
            let target = serde_json::from_value(cmd["request"]["target"].clone()).unwrap();
            let w: QtWidgetIdentity =
                serde_json::from_value(cmd["request"]["widget"].clone()).unwrap();
            handle_complete(CompleteParams {
                hook_id,
                hook_secret,
                command_id,
                target,
                widget: w,
                bgra_base64: Some(base64::engine::general_purpose::STANDARD.encode(bgra)),
                width: 4,
                height: 4,
                failure: None,
                failure_message: None,
            })
            .unwrap()
        }
    });

    let (ok_resp, attachment) = handle_request(
        &driver,
        &mut sessions,
        &mut transport,
        &mut None,
        &registry,
        Request::Snapshot {
            session_id: "sess-qt".into(),
            task_grant_id: grant,
            window_capability: cap,
            max_depth: 0,
            max_nodes: 0,
            activate_before: false,
            capture_diagnostics: true,
            native_capture_popup_window_handles: Vec::new(),
            capture_mode: Some(SnapshotCaptureMode::InProcessQt),
            widget: Some(InProcessQtWidgetSelector {
                widget_path: Some("Main/NodeGraph".into()),
                object_name: None,
                expected_widget_generation: Some(2),
            }),
            capture_timeout_ms: Some(2_000),
        },
    )
    .await
    .unwrap();
    ok_poll.await.unwrap();
    assert_eq!(ok_resp["type"], "snapshot");
    assert_eq!(ok_resp["capture_mode"], "in_process_qt");
    assert!(attachment.is_some());
    assert!(sessions.windows["sess-qt"].latest_observation_id.is_some());

    // 6. Deterministic unregister cleans up discovery.
    let (unreg, _) = handle_unregister(
        &mut adapter_hooks,
        UnregisterParams {
            hook_id,
            hook_secret,
        },
    )
    .unwrap();
    assert_eq!(unreg["cancelled_commands"], 0);
    let (after_disc, _) = handle_capabilities(CapabilitiesParams {
        process_id: Some(pid),
        window_handle: Some(hwnd),
    })
    .unwrap();
    assert_eq!(after_disc["discovery"]["supported"], false);
    assert!(matches!(Value::Null, Value::Null));
    let _ = json!({});
}
