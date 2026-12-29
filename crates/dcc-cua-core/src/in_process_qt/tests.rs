use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use dcc_cua_protocol::frame_quality::{CaptureMode, FrameAssessment};
use dcc_cua_protocol::in_process_qt::{
    InProcessQtCommandStatus, InProcessQtFailure, InProcessQtQueuePolicy, InProcessQtReadiness,
    QtWidgetIdentity,
};
use rstest::rstest;

use super::{
    InProcessQtAdapterResult, InProcessQtRegistration, InProcessQtRegistry,
    InProcessQtWidgetSelector, QtWidgetDescriptor,
};
use crate::contracts::ComputerUseErrorCode;

fn sample_widget(path: &str, name: Option<&str>, generation: u64) -> QtWidgetDescriptor {
    QtWidgetDescriptor {
        identity: QtWidgetIdentity {
            widget_path: path.into(),
            class_name: "QWidget".into(),
            object_name: name.map(str::to_owned),
            widget_generation: generation,
        },
        geometry: [0, 0, 4, 4],
        visible: true,
        enabled: true,
    }
}

fn sample_registration(
    readiness: InProcessQtReadiness,
    max_depth: u32,
    widgets: Vec<QtWidgetDescriptor>,
) -> InProcessQtRegistration {
    InProcessQtRegistration {
        connection_id: "conn-1".into(),
        task_id: "task-1".into(),
        process_id: 4242,
        window_handle: 9001,
        document_generation: 1,
        readiness,
        queue: InProcessQtQueuePolicy {
            max_depth,
            max_command_lifetime_ms: 5_000,
        },
        widgets,
    }
}

fn informative_bgra(width: u32, height: u32) -> Vec<u8> {
    let mut bgra = vec![20_u8; width as usize * height as usize * 4];
    bgra[0] = 240;
    bgra[1] = 180;
    bgra[2] = 60;
    bgra[3] = 255;
    bgra
}

#[rstest]
fn discovery_reflects_live_hook_absence_and_presence_without_files() {
    let registry = InProcessQtRegistry::new();
    let missing = registry.discovery_for_target(4242, 9001);
    assert!(!missing.supported);
    assert!(!missing.ready);
    assert_eq!(missing.readiness, InProcessQtReadiness::Unavailable);

    let handle = registry
        .register_capture_hook(sample_registration(
            InProcessQtReadiness::Ready,
            4,
            vec![
                sample_widget("MainWindow/Viewport", Some("viewport"), 1),
                sample_widget("MainWindow/DuplicateA", Some("dup"), 2),
                sample_widget("MainWindow/DuplicateB", Some("dup"), 3),
            ],
        ))
        .unwrap();

    let live = registry.discovery_for_target(4242, 9001);
    assert!(live.supported);
    assert!(live.ready);
    assert_eq!(live.readiness, InProcessQtReadiness::Ready);
    assert_eq!(live.widgets.len(), 3);
    assert_eq!(live.ambiguous_object_names, vec!["dup".to_owned()]);

    drop(handle);
    let after_drop = registry.discovery_for_target(4242, 9001);
    assert!(!after_drop.supported);
    assert!(!after_drop.ready);
}

#[rstest]
#[case("removed")]
#[case("recreated")]
#[case("resized")]
#[case("ambiguous")]
fn same_document_refresh_invalidates_only_changed_widget_commands(#[case] change: &str) {
    let registry = InProcessQtRegistry::new();
    let viewport = sample_widget("Main/Viewport", Some("viewport"), 1);
    let panel = sample_widget("Main/Panel", Some("panel"), 1);
    let handle = registry
        .register_capture_hook(sample_registration(
            InProcessQtReadiness::Ready,
            4,
            vec![viewport.clone(), panel.clone()],
        ))
        .unwrap();
    let enqueue = |name: &str| {
        registry
            .enqueue_capture(
                4242,
                9001,
                &InProcessQtWidgetSelector {
                    widget_path: None,
                    object_name: Some(name.to_owned()),
                    expected_widget_generation: Some(1),
                },
                Some(2_000),
            )
            .unwrap()
    };
    let (_, _, _, mut stale) = enqueue("viewport");
    let (panel_id, _, _, _panel_rx) = enqueue("panel");
    let dequeue = || {
        registry
            .try_dequeue_command(handle.hook_id(), handle.hook_secret())
            .unwrap()
            .unwrap()
    };
    let dispatched = dequeue();
    let mut updated = vec![panel];
    match change {
        "removed" => {}
        "recreated" => updated.push(sample_widget("Main/Viewport", Some("viewport"), 2)),
        "resized" => updated.push(QtWidgetDescriptor {
            geometry: [0, 0, 8, 8],
            ..viewport
        }),
        "ambiguous" => updated.extend([viewport.clone(), viewport]),
        _ => unreachable!(),
    }
    registry
        .notify_document_load(
            handle.hook_id(),
            handle.hook_secret(),
            1,
            InProcessQtReadiness::Ready,
            updated,
        )
        .unwrap();
    assert_eq!(
        stale.try_recv().unwrap().unwrap_err().code,
        ComputerUseErrorCode::StaleObservation
    );
    assert_eq!(dequeue().command_id, panel_id);
    let late = registry
        .complete_command(
            handle.hook_id(),
            handle.hook_secret(),
            InProcessQtAdapterResult {
                command_id: dispatched.command_id,
                target: dispatched.request.target,
                widget: dispatched.request.widget,
                bgra: Some(informative_bgra(4, 4)),
                width: 4,
                height: 4,
                failure: None,
                failure_message: None,
            },
        )
        .unwrap_err();
    assert_eq!(late.code, ComputerUseErrorCode::StaleObservation);
}

#[rstest]
fn document_load_callbacks_and_generation_change_invalidate_stale_commands() {
    let registry = InProcessQtRegistry::new();
    let handle = registry
        .register_capture_hook(sample_registration(
            InProcessQtReadiness::Ready,
            4,
            vec![sample_widget("MainWindow/Viewport", Some("viewport"), 1)],
        ))
        .unwrap();
    let seen_generation = Arc::new(AtomicU64::new(0));
    let seen_clone = Arc::clone(&seen_generation);
    registry
        .run_on_document_load(handle.hook_id(), handle.hook_secret(), move |event| {
            seen_clone.store(event.document_generation, Ordering::SeqCst);
        })
        .unwrap();

    let (_cmd_id, _desc, _deadline, mut rx) = registry
        .enqueue_capture(
            4242,
            9001,
            &InProcessQtWidgetSelector {
                widget_path: None,
                object_name: Some("viewport".into()),
                expected_widget_generation: None,
            },
            Some(2_000),
        )
        .unwrap();

    let invoked = registry
        .notify_document_load(
            handle.hook_id(),
            handle.hook_secret(),
            2,
            InProcessQtReadiness::Ready,
            vec![sample_widget("MainWindow/Viewport", Some("viewport"), 2)],
        )
        .unwrap();
    assert_eq!(invoked, 1);
    assert_eq!(seen_generation.load(Ordering::SeqCst), 2);
    let stale = registry
        .notify_document_load(
            handle.hook_id(),
            handle.hook_secret(),
            1,
            InProcessQtReadiness::Ready,
            vec![],
        )
        .unwrap_err();
    assert_eq!(stale.code, ComputerUseErrorCode::StaleObservation);
    assert_eq!(seen_generation.load(Ordering::SeqCst), 2);

    let err = rx
        .try_recv()
        .expect("stale pending command must fail on document generation bump")
        .unwrap_err();
    assert_eq!(err.code, ComputerUseErrorCode::StaleObservation);
    let receipt = err
        .details
        .as_ref()
        .and_then(|details| details.in_process_qt.as_ref())
        .expect("receipt attached");
    assert_eq!(receipt.failure, Some(InProcessQtFailure::InvalidBinding));
}

#[rstest]
fn widget_absent_destroyed_and_ambiguous_selectors_fail_closed() {
    let registry = InProcessQtRegistry::new();
    let _handle = registry
        .register_capture_hook(sample_registration(
            InProcessQtReadiness::Ready,
            4,
            vec![
                sample_widget("MainWindow/NodeA", Some("dup_name"), 10),
                sample_widget("MainWindow/NodeB", Some("dup_name"), 11),
                sample_widget("MainWindow/Unique", Some("unique"), 5),
            ],
        ))
        .unwrap();

    let absent = registry
        .enqueue_capture(
            4242,
            9001,
            &InProcessQtWidgetSelector {
                widget_path: Some("MainWindow/Missing".into()),
                object_name: None,
                expected_widget_generation: None,
            },
            None,
        )
        .unwrap_err();
    assert_eq!(absent.code, ComputerUseErrorCode::InvalidTarget);

    let ambiguous = registry
        .enqueue_capture(
            4242,
            9001,
            &InProcessQtWidgetSelector {
                widget_path: None,
                object_name: Some("dup_name".into()),
                expected_widget_generation: None,
            },
            None,
        )
        .unwrap_err();
    assert_eq!(ambiguous.code, ComputerUseErrorCode::InvalidTarget);
    assert!(ambiguous.message.contains("matched 2 Qt widgets"));

    let destroyed = registry
        .enqueue_capture(
            4242,
            9001,
            &InProcessQtWidgetSelector {
                widget_path: Some("MainWindow/Unique".into()),
                object_name: None,
                expected_widget_generation: Some(4),
            },
            None,
        )
        .unwrap_err();
    assert_eq!(destroyed.code, ComputerUseErrorCode::InvalidTarget);
}

#[rstest]
fn queue_depth_is_bounded_and_disconnect_cancels_pending() {
    let registry = InProcessQtRegistry::new();
    let handle = registry
        .register_capture_hook(sample_registration(
            InProcessQtReadiness::Ready,
            1,
            vec![sample_widget("MainWindow/Canvas", Some("canvas"), 1)],
        ))
        .unwrap();
    let selector = InProcessQtWidgetSelector {
        widget_path: Some("MainWindow/Canvas".into()),
        object_name: None,
        expected_widget_generation: None,
    };

    let (_id1, _d1, _deadline1, mut rx1) = registry
        .enqueue_capture(4242, 9001, &selector, None)
        .unwrap();
    let overflow = registry
        .enqueue_capture(4242, 9001, &selector, None)
        .unwrap_err();
    assert_eq!(overflow.code, ComputerUseErrorCode::CaptureFailed);
    assert_eq!(
        overflow
            .details
            .as_ref()
            .and_then(|d| d.in_process_qt.as_ref())
            .and_then(|r| r.failure),
        Some(InProcessQtFailure::QueueFull)
    );

    let cancelled = handle.unregister().unwrap();
    assert_eq!(cancelled, 1);
    let disconnected = rx1.try_recv().unwrap().unwrap_err();
    assert_eq!(disconnected.code, ComputerUseErrorCode::CaptureFailed);
    assert_eq!(
        disconnected
            .details
            .as_ref()
            .and_then(|d| d.in_process_qt.as_ref())
            .map(|r| r.status),
        Some(InProcessQtCommandStatus::Disconnected)
    );
}

#[rstest]
#[tokio::test]
async fn complete_command_rejects_blank_frames_and_accepts_informative_frames() {
    let registry = InProcessQtRegistry::new();
    let handle = registry
        .register_capture_hook(sample_registration(
            InProcessQtReadiness::Ready,
            4,
            vec![sample_widget("MainWindow/Canvas", Some("canvas"), 1)],
        ))
        .unwrap();
    let selector = InProcessQtWidgetSelector {
        widget_path: Some("MainWindow/Canvas".into()),
        object_name: None,
        expected_widget_generation: None,
    };

    // 1. Uniform blank frame must fail closed with BlankCapture and no PNG/tokens.
    let reg_blank = registry.clone();
    let hook_id = handle.hook_id().to_owned();
    let hook_secret = handle.hook_secret().to_owned();
    let adapter_blank = tokio::spawn(async move {
        let cmd = reg_blank
            .poll_next_command(&hook_id, &hook_secret, std::time::Duration::from_secs(2))
            .await
            .unwrap()
            .expect("queued command");
        reg_blank
            .complete_command(
                &hook_id,
                &hook_secret,
                InProcessQtAdapterResult {
                    command_id: cmd.command_id,
                    target: cmd.request.target,
                    widget: cmd.request.widget,
                    bgra: Some(vec![0_u8; 4 * 4 * 4]),
                    width: 4,
                    height: 4,
                    failure: None,
                    failure_message: None,
                },
            )
            .unwrap()
    });

    let blank_err = registry
        .capture_widget(4242, 9001, &selector, Some(2_000))
        .await
        .unwrap_err();
    let blank_receipt = adapter_blank.await.unwrap();
    assert_eq!(blank_err.code, ComputerUseErrorCode::BlankCapture);
    assert_eq!(blank_receipt.status, InProcessQtCommandStatus::BlankCapture);
    assert_eq!(
        blank_receipt.failure,
        Some(InProcessQtFailure::BlankCapture)
    );
    let details = blank_err.details.expect("blank details attached");
    assert!(matches!(
        details.frame_quality,
        Some(FrameAssessment::BlankCapture {
            attempted_mode: CaptureMode::InProcessQt,
            ..
        })
    ));

    // 2. Non-uniform informative frame must encode PNG and validate receipt.
    let reg_ok = registry.clone();
    let hook_id = handle.hook_id().to_owned();
    let hook_secret = handle.hook_secret().to_owned();
    let adapter_ok = tokio::spawn(async move {
        let cmd = reg_ok
            .poll_next_command(&hook_id, &hook_secret, std::time::Duration::from_secs(2))
            .await
            .unwrap()
            .expect("queued command");
        reg_ok
            .complete_command(
                &hook_id,
                &hook_secret,
                InProcessQtAdapterResult {
                    command_id: cmd.command_id,
                    target: cmd.request.target,
                    widget: cmd.request.widget,
                    bgra: Some(informative_bgra(8, 6)),
                    width: 8,
                    height: 6,
                    failure: None,
                    failure_message: None,
                },
            )
            .unwrap()
    });

    let output = registry
        .capture_widget(4242, 9001, &selector, Some(2_000))
        .await
        .expect("informative frame must succeed");
    let ok_receipt = adapter_ok.await.unwrap();
    assert_eq!(ok_receipt.status, InProcessQtCommandStatus::Captured);
    assert_eq!(output.width, 8);
    assert_eq!(output.height, 6);
    assert!(!output.png_data.is_empty());
    assert!(matches!(
        output.assessment,
        FrameAssessment::Informative {
            attempted_mode: CaptureMode::InProcessQt,
            ..
        }
    ));
}

#[rstest]
#[tokio::test]
async fn readiness_timeout_when_waiting_for_document_returns_timed_out_error() {
    let registry = InProcessQtRegistry::new();
    let _handle = registry
        .register_capture_hook(sample_registration(
            InProcessQtReadiness::WaitingForDocument,
            4,
            vec![sample_widget("MainWindow/Canvas", Some("canvas"), 1)],
        ))
        .unwrap();
    let selector = InProcessQtWidgetSelector {
        widget_path: Some("MainWindow/Canvas".into()),
        object_name: None,
        expected_widget_generation: None,
    };
    let err = registry
        .capture_widget(4242, 9001, &selector, Some(40))
        .await
        .unwrap_err();
    assert_eq!(err.code, ComputerUseErrorCode::BackendUnavailable);
    assert_eq!(err.details.and_then(|d| d.timed_out), Some(true));
}

#[rstest]
fn unregister_drops_document_load_callback_after_releasing_lock() {
    let registry = InProcessQtRegistry::new();
    let handle_a = registry
        .register_capture_hook(sample_registration(
            InProcessQtReadiness::Ready,
            4,
            vec![sample_widget("MainWindow/A", Some("a"), 1)],
        ))
        .unwrap();
    let handle_b = registry
        .register_capture_hook(InProcessQtRegistration {
            connection_id: "conn-b".into(),
            task_id: "task-b".into(),
            process_id: 4243,
            window_handle: 9002,
            document_generation: 1,
            readiness: InProcessQtReadiness::Ready,
            queue: InProcessQtQueuePolicy {
                max_depth: 4,
                max_command_lifetime_ms: 5_000,
            },
            widgets: vec![sample_widget("MainWindow/B", Some("b"), 1)],
        })
        .unwrap();

    // Callback owned by hook A holds the sole handle to hook B; dropping callbacks
    // while holding the registry lock would deadlock inside InProcessQtHookHandle::drop.
    registry
        .run_on_document_load(handle_a.hook_id(), handle_a.hook_secret(), move |_| {
            let _keep_alive = &handle_b;
        })
        .unwrap();

    assert_eq!(handle_a.unregister().unwrap(), 0);
    assert!(!registry.discovery_for_target(4243, 9002).supported);
}

#[rstest]
#[tokio::test]
async fn adapter_blank_claim_without_pixels_is_rejected_for_both_callers() {
    let registry = InProcessQtRegistry::new();
    let handle = registry
        .register_capture_hook(sample_registration(
            InProcessQtReadiness::Ready,
            4,
            vec![sample_widget("MainWindow/Canvas", Some("canvas"), 1)],
        ))
        .unwrap();
    let selector = InProcessQtWidgetSelector {
        widget_path: Some("MainWindow/Canvas".into()),
        object_name: None,
        expected_widget_generation: None,
    };

    let reg_clone = registry.clone();
    let hook_id = handle.hook_id().to_owned();
    let hook_secret = handle.hook_secret().to_owned();
    let adapter_task = tokio::spawn(async move {
        let cmd = reg_clone
            .poll_next_command(&hook_id, &hook_secret, std::time::Duration::from_secs(2))
            .await
            .unwrap()
            .unwrap();
        reg_clone
            .complete_command(
                &hook_id,
                &hook_secret,
                InProcessQtAdapterResult {
                    command_id: cmd.command_id,
                    target: cmd.request.target,
                    widget: cmd.request.widget,
                    bgra: None,
                    width: 4,
                    height: 4,
                    failure: Some(InProcessQtFailure::BlankCapture),
                    failure_message: Some("claimed blank".into()),
                },
            )
            .unwrap_err()
    });

    let snap_err = registry
        .capture_widget(4242, 9001, &selector, Some(2_000))
        .await
        .unwrap_err();
    let adapter_err = adapter_task.await.unwrap();
    assert_eq!(snap_err.code, ComputerUseErrorCode::CaptureFailed);
    assert_eq!(adapter_err.code, ComputerUseErrorCode::InvalidAction);
}

#[rstest]
#[tokio::test]
async fn capture_widget_honors_shorter_hook_queue_deadline() {
    let registry = InProcessQtRegistry::new();
    let _handle = registry
        .register_capture_hook(InProcessQtRegistration {
            connection_id: "conn-short".into(),
            task_id: "task-short".into(),
            process_id: 4242,
            window_handle: 9001,
            document_generation: 1,
            readiness: InProcessQtReadiness::Ready,
            queue: InProcessQtQueuePolicy {
                max_depth: 4,
                max_command_lifetime_ms: 40,
            },
            widgets: vec![sample_widget("MainWindow/Canvas", Some("canvas"), 1)],
        })
        .unwrap();
    let selector = InProcessQtWidgetSelector {
        widget_path: Some("MainWindow/Canvas".into()),
        object_name: None,
        expected_widget_generation: None,
    };

    let started = std::time::Instant::now();
    let err = registry
        .capture_widget(4242, 9001, &selector, Some(5_000))
        .await
        .unwrap_err();
    assert!(started.elapsed() < std::time::Duration::from_millis(500));
    assert_eq!(err.code, ComputerUseErrorCode::StaleObservation);
    assert_eq!(err.details.and_then(|d| d.timed_out), Some(true));
}
