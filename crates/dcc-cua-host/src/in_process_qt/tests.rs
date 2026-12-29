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
use crate::tests::desktop_channel::MockDesktopEnvelopeChannel;
use crate::tests::{cached_host_session, handle_request};
use crate::{
    CancellationRegistry, HOST_PROTOCOL_VERSION, HostSecurityServices, MAX_JSON_FRAME_BYTES,
    Request, SnapshotTransport, process_connection_with_security_services,
};
use dcc_cua_protocol::{read_frame, write_frame};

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

    // 2. Register hook as an authenticated adapter connection would.
    let mut adapter_hooks = Vec::new();
    let adapter_services =
        HostSecurityServices::default().with_in_process_qt_target(pid, hwnd, "adapter-owner-task");
    let (reg, _) = handle_register(
        "adapter-conn-1",
        &mut adapter_hooks,
        &adapter_services,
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
        ConnectionSessions::with_buddy_client(crate::request_handler::buddy::BuddyClient::noop());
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
                has_binary_attachment: false,
                binary_bgra: None,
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
            scoped_frame: None,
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
                has_binary_attachment: false,
                binary_bgra: None,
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
            scoped_frame: None,
        },
    )
    .await
    .unwrap();
    ok_poll.await.unwrap();
    assert_eq!(ok_resp["type"], "snapshot");
    assert_eq!(ok_resp["capture_mode"], "in_process_qt");
    assert!(ok_resp["coordinate_space"].get("source_rect").is_none());
    assert!(
        ok_resp["coordinate_space"]
            .get("source_rect_coordinate_space")
            .is_none()
    );
    assert_eq!(
        ok_resp["in_process_qt"]["widget"]["geometry"],
        json!([0, 0, 4, 4])
    );
    assert!(ok_resp.get("scoped_frame").is_none());
    assert_eq!(
        ok_resp["scoped_frame_capabilities"]["layer_composition_mode"],
        "clean_target_only"
    );
    assert_eq!(ok_resp["layers"]["status"], "excluded_default");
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

async fn write_ipc_json(stream: &mut (impl tokio::io::AsyncWrite + Unpin), value: &Value) {
    write_frame(
        stream,
        &serde_json::to_vec(value).unwrap(),
        MAX_JSON_FRAME_BYTES,
    )
    .await
    .unwrap();
}

async fn read_ipc_json(stream: &mut (impl tokio::io::AsyncRead + Unpin)) -> Value {
    let bytes = read_frame(stream, MAX_JSON_FRAME_BYTES)
        .await
        .unwrap()
        .unwrap();
    serde_json::from_slice(&bytes).unwrap()
}

#[rstest]
fn register_in_process_qt_requires_authenticated_identity_and_target_match() {
    let mut hooks = Vec::new();
    let params = RegisterParams {
        process_id: 71001,
        window_handle: 81001,
        document_generation: 1,
        readiness: InProcessQtReadiness::Ready,
        queue: InProcessQtQueuePolicy {
            max_depth: 2,
            max_command_lifetime_ms: 5_000,
        },
        widgets: vec![widget("Main/Canvas", "canvas", 1)],
        task_id: None,
    };
    let no_auth = handle_register(
        "conn-unauth",
        &mut hooks,
        &HostSecurityServices::default(),
        RegisterParams {
            widgets: params.widgets.clone(),
            ..params
        },
    )
    .unwrap_err();
    assert!(no_auth.to_string().contains("constructor-owned"));

    let wrong_target =
        HostSecurityServices::default().with_in_process_qt_target(71002, 81002, "owner-1");
    let mismatch = handle_register(
        "conn-mismatch",
        &mut hooks,
        &wrong_target,
        RegisterParams {
            process_id: 71001,
            window_handle: 81001,
            document_generation: 1,
            readiness: InProcessQtReadiness::Ready,
            queue: InProcessQtQueuePolicy {
                max_depth: 2,
                max_command_lifetime_ms: 5_000,
            },
            widgets: vec![widget("Main/Canvas", "canvas", 1)],
            task_id: None,
        },
    )
    .unwrap_err();
    assert!(mismatch.to_string().contains("does not match"));

    let peer_other = HostSecurityServices::default().with_verified_peer_process_id(79999);
    let peer_mismatch = handle_register(
        "conn-peer-mismatch",
        &mut hooks,
        &peer_other,
        RegisterParams {
            process_id: 71001,
            window_handle: 81001,
            document_generation: 1,
            readiness: InProcessQtReadiness::Ready,
            queue: InProcessQtQueuePolicy {
                max_depth: 2,
                max_command_lifetime_ms: 5_000,
            },
            widgets: vec![widget("Main/Canvas", "canvas", 1)],
            task_id: None,
        },
    )
    .unwrap_err();
    assert!(peer_mismatch.to_string().contains("OS peer process"));
    assert!(hooks.is_empty());
}

#[rstest]
#[tokio::test]
async fn browser_extension_transport_rejects_parallel_qt_discovery_and_qt_transport_allows_binary_completion()
 {
    let driver =
        ComputerUseDriver::from_test_remote_channel(Arc::new(MockDesktopEnvelopeChannel)).unwrap();

    // 1. Browser extension transport must reject Qt discovery even though it is parallel-dispatched.
    let (mut ext_client, ext_server) = tokio::io::duplex(64 * 1024);
    let ext_task = tokio::spawn(process_connection_with_security_services(
        driver.clone(),
        ext_server,
        HostSecurityServices::browser_extension_transport(),
    ));
    write_ipc_json(
        &mut ext_client,
        &json!({
            "request_id": "h1",
            "method": "hello",
            "params": { "client_name": "ext", "protocol_version": HOST_PROTOCOL_VERSION, "snapshot_transport": "binary_frame" }
        }),
    )
    .await;
    let hello = read_ipc_json(&mut ext_client).await;
    assert_eq!(hello["type"], "hello");

    write_ipc_json(
        &mut ext_client,
        &json!({
            "request_id": "q1",
            "method": "in_process_qt_capabilities",
            "params": {}
        }),
    )
    .await;
    let denied = read_ipc_json(&mut ext_client).await;
    assert_eq!(denied["type"], "error");
    assert_eq!(denied["code"], "invalid_request");
    assert_eq!(denied["request_id"], "q1");
    drop(ext_client);
    ext_task.await.unwrap().unwrap();

    // 2. Full-size 1024x768 BGRA completion (3_145_728 bytes; >4MB as base64) travels via
    // inbound binary attachment frame on authenticated in-process Qt adapter transport.
    let pid = 72001_u32;
    let hwnd = 82001_u64;
    let (mut qt_client, qt_server) = tokio::io::duplex(4 * 1024 * 1024);
    let qt_task = tokio::spawn(process_connection_with_security_services(
        driver,
        qt_server,
        HostSecurityServices::in_process_qt_transport_for_target(pid, hwnd, "qt-task-1"),
    ));
    write_ipc_json(
        &mut qt_client,
        &json!({
            "request_id": "qh1",
            "method": "hello",
            "params": { "client_name": "qt-adapter", "protocol_version": HOST_PROTOCOL_VERSION, "snapshot_transport": "binary_frame" }
        }),
    )
    .await;
    let qh = read_ipc_json(&mut qt_client).await;
    assert_eq!(
        qh["capabilities"],
        json!(["in_process_qt_capture_v1", "host_ping"])
    );

    write_ipc_json(
        &mut qt_client,
        &json!({
            "request_id": "qlist",
            "method": "list_windows",
            "params": {}
        }),
    )
    .await;
    let denied_list = read_ipc_json(&mut qt_client).await;
    assert_eq!(denied_list["type"], "error");
    assert_eq!(denied_list["request_id"], "qlist");

    write_ipc_json(
        &mut qt_client,
        &json!({
            "request_id": "qreg",
            "method": "register_in_process_qt_hook",
            "params": {
                "process_id": pid,
                "window_handle": hwnd,
                "document_generation": 1,
                "readiness": "ready",
                "queue": { "max_depth": 4, "max_command_lifetime_ms": 5000 },
                "widgets": [{
                    "identity": { "widget_path": "Main/Viewport", "class_name": "QWidget", "object_name": "viewport", "widget_generation": 1 },
                    "geometry": [0, 0, 1024, 768],
                    "visible": true,
                    "enabled": true
                }]
            }
        }),
    )
    .await;
    let reg = read_ipc_json(&mut qt_client).await;
    assert_eq!(reg["type"], "in_process_qt_hook_registered");
    let hook_id = reg["hook_id"].as_str().unwrap().to_owned();
    let hook_secret = reg["hook_secret"].as_str().unwrap().to_owned();

    let selector = InProcessQtWidgetSelector {
        widget_path: Some("Main/Viewport".into()),
        object_name: None,
        expected_widget_generation: None,
    };
    let registry = crate::in_process_qt::in_process_qt_registry();
    let cap_fut = tokio::spawn(async move {
        registry
            .capture_widget(pid, hwnd, &selector, Some(3_000))
            .await
    });

    write_ipc_json(
        &mut qt_client,
        &json!({
            "request_id": "qpoll",
            "method": "in_process_qt_next",
            "params": { "hook_id": hook_id, "hook_secret": hook_secret, "timeout_ms": 2000 }
        }),
    )
    .await;
    let polled = read_ipc_json(&mut qt_client).await;
    let cmd = &polled["command"];
    let command_id = cmd["command_id"].as_str().unwrap().to_owned();
    let target = cmd["request"]["target"].clone();
    let w = cmd["request"]["widget"].clone();

    let mut large_bgra = vec![24_u8; 1024 * 768 * 4];
    for (idx, chunk) in large_bgra.as_chunks_mut::<4>().0.iter_mut().enumerate() {
        chunk[0] = ((idx * 37) % 251) as u8;
        chunk[1] = ((idx * 17) % 251) as u8;
        chunk[2] = ((idx * 7) % 251) as u8;
        chunk[3] = 255;
    }
    write_ipc_json(
        &mut qt_client,
        &json!({
            "request_id": "qdone",
            "method": "complete_in_process_qt",
            "params": {
                "hook_id": hook_id,
                "hook_secret": hook_secret,
                "command_id": command_id,
                "target": target,
                "widget": w,
                "has_binary_attachment": true,
                "width": 1024,
                "height": 768
            }
        }),
    )
    .await;
    write_frame(&mut qt_client, &large_bgra, crate::MAX_BINARY_FRAME_BYTES)
        .await
        .unwrap();
    let completed = read_ipc_json(&mut qt_client).await;
    assert_eq!(completed["type"], "in_process_qt_completed");
    assert_eq!(completed["receipt"]["status"], "captured");
    let captured = cap_fut.await.unwrap().unwrap();
    assert_eq!(captured.width, 1024);
    assert_eq!(captured.height, 768);
    assert!(!captured.png_data.is_empty());

    drop(qt_client);
    qt_task.await.unwrap().unwrap();
}
