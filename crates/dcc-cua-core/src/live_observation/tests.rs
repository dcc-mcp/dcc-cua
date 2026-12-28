use rstest::rstest;

use super::*;

#[cfg(target_os = "linux")]
#[rstest]
#[tokio::test]
async fn x11_producer_advances_without_requests_and_drains_on_stop() {
    let count = Arc::new(AtomicU64::new(0));
    let writes = count.clone();
    let mut live = LiveObservation::start_x11(
        &ComputerUseLiveObservationStartRequest {
            fps: 30,
            max_dimension: 1440,
        },
        None,
        move |seq, at, _| {
            let writes = writes.clone();
            async move {
                writes.fetch_add(1, Ordering::SeqCst);
                Ok(LiveObservationFrame::new(seq, vec![1, 2, 3, 255], 1, 1, at))
            }
        },
    )
    .await
    .unwrap();
    tokio::time::timeout(Duration::from_secs(2), async {
        while count.load(Ordering::SeqCst) < 3 {
            live.receiver.changed().await.unwrap();
        }
    })
    .await
    .unwrap();
    let first = live.latest_after(None).await.unwrap();
    let fence = live.mark_decision_boundary().unwrap();
    let after = live
        .latest_after_input(fence.sequence_for(live.stream_id()))
        .await
        .unwrap();
    assert!(after.sequence() > first.sequence());
    let stopped = live.stop().await;
    assert_eq!(stopped["active"], false);
    assert_eq!(stopped["cleanup_complete"], true);
}

#[cfg(target_os = "linux")]
#[rstest]
#[tokio::test]
async fn x11_terminal_failure_never_serves_the_previous_frame() {
    let mut live = LiveObservation::start_x11(
        &ComputerUseLiveObservationStartRequest::default(),
        None,
        |seq, at, _| async move {
            if seq == 1 {
                Ok(LiveObservationFrame::new(seq, vec![1, 2, 3, 255], 1, 1, at))
            } else {
                Err(ComputerUseError::new(
                    ComputerUseErrorCode::InvalidTarget,
                    "target changed",
                ))
            }
        },
    )
    .await
    .unwrap();
    assert!(live.latest_after(Some(1)).await.is_err());
    assert!(live.latest_after(None).await.is_err());
    assert!(live.receiver.borrow().latest.is_none());
    assert_eq!(live.stop().await["cleanup_complete"], true);
}

#[cfg(target_os = "linux")]
#[rstest]
#[tokio::test]
async fn x11_first_frame_timeout_drains_the_native_capture_before_returning() {
    use std::sync::atomic::{AtomicBool, Ordering as AtomicOrdering};

    let entered = Arc::new(AtomicBool::new(false));
    let released = Arc::new(AtomicBool::new(false));
    let work_entered = Arc::clone(&entered);
    let work_released = Arc::clone(&released);
    let error = LiveObservation::start_x11(
        &ComputerUseLiveObservationStartRequest {
            fps: 1,
            max_dimension: 1440,
        },
        None,
        move |_, _, _| {
            let entered = Arc::clone(&work_entered);
            let released = Arc::clone(&work_released);
            async move {
                entered.store(true, AtomicOrdering::SeqCst);
                tokio::time::sleep(FIRST_FRAME_TIMEOUT + Duration::from_secs(5)).await;
                released.store(true, AtomicOrdering::SeqCst);
                Ok(LiveObservationFrame::new(
                    1,
                    vec![1, 2, 3, 255],
                    1,
                    1,
                    Instant::now(),
                ))
            }
        },
    )
    .await
    .err()
    .unwrap();
    assert!(entered.load(AtomicOrdering::SeqCst));
    assert_eq!(error.code, ComputerUseErrorCode::CaptureFailed);
    assert!(!error.message.contains("cleanup is pending"));
    assert!(released.load(AtomicOrdering::SeqCst));
}

#[cfg(target_os = "linux")]
#[rstest]
#[tokio::test]
async fn x11_first_frame_authorization_revocation_waits_for_inflight_read() {
    use std::sync::atomic::{AtomicBool, Ordering as AtomicOrdering};

    let authorization = Arc::new(
        dcc_cua_showcase::RecordingAuthorization::with_monotonic_deadline(
            u64::MAX,
            Instant::now() + Duration::from_secs(30),
        ),
    );
    let revoker = Arc::clone(&authorization);
    let entered = Arc::new(AtomicBool::new(false));
    let work_entered = Arc::clone(&entered);
    let (release, wait_release) = tokio::sync::oneshot::channel::<()>();
    let wait_release = Arc::new(tokio::sync::Mutex::new(Some(wait_release)));
    let request = ComputerUseLiveObservationStartRequest {
        fps: 1,
        max_dimension: 1440,
    };
    let live = tokio::spawn(async move {
        LiveObservation::start_x11(
            &request,
            Some(authorization),
            move |seq, at, authorization| {
                let entered = Arc::clone(&work_entered);
                let wait_release = Arc::clone(&wait_release);
                async move {
                    let admission = match authorization {
                        Some(authorization) => Some(
                            tokio::task::spawn_blocking(move || authorization.admit_owned())
                                .await
                                .unwrap()
                                .unwrap(),
                        ),
                        None => None,
                    };
                    if let Some(release) = wait_release.lock().await.take() {
                        entered.store(true, AtomicOrdering::SeqCst);
                        let _ = release.await;
                    }
                    let invalidation = admission
                        .as_ref()
                        .and_then(|admission| admission.validate_current().err());
                    drop(admission);
                    if let Some(reason) = invalidation {
                        return Err(ComputerUseError::new(
                            ComputerUseErrorCode::InvalidAction,
                            reason,
                        ));
                    }
                    Ok(LiveObservationFrame::new(seq, vec![1, 2, 3, 255], 1, 1, at))
                }
            },
        )
        .await
    });
    tokio::time::timeout(Duration::from_secs(2), async {
        loop {
            if entered.load(AtomicOrdering::SeqCst) {
                break;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    // Start the first native read while the authorization is still admitted.
    // Revocation must not return until the in-flight X11 read is released.
    let revoke_task = tokio::task::spawn_blocking(move || revoker.revoke());
    tokio::time::timeout(Duration::from_millis(100), async {
        while !revoke_task.is_finished() {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap_err();
    let _ = release.send(());
    tokio::time::timeout(Duration::from_secs(2), revoke_task)
        .await
        .unwrap()
        .unwrap();
    assert!(
        tokio::time::timeout(Duration::from_secs(2), live)
            .await
            .unwrap()
            .unwrap()
            .is_err()
    );
}

#[cfg(target_os = "linux")]
#[rstest]
#[tokio::test]
async fn x11_canceled_start_keeps_admission_until_inflight_read_finishes() {
    use std::sync::atomic::{AtomicBool, Ordering as AtomicOrdering};

    let authorization = Arc::new(
        dcc_cua_showcase::RecordingAuthorization::with_monotonic_deadline(
            u64::MAX,
            Instant::now() + Duration::from_secs(30),
        ),
    );
    let revoker = Arc::clone(&authorization);
    let entered = Arc::new(AtomicBool::new(false));
    let work_entered = Arc::clone(&entered);
    let (release, wait_release) = tokio::sync::oneshot::channel::<()>();
    let wait_release = Arc::new(tokio::sync::Mutex::new(Some(wait_release)));
    let request = ComputerUseLiveObservationStartRequest {
        fps: 1,
        max_dimension: 1440,
    };
    let start = tokio::spawn(async move {
        LiveObservation::start_x11(
            &request,
            Some(authorization),
            move |seq, at, authorization| {
                let entered = Arc::clone(&work_entered);
                let wait_release = Arc::clone(&wait_release);
                async move {
                    let admission = match authorization {
                        Some(authorization) => Some(
                            tokio::task::spawn_blocking(move || authorization.admit_owned())
                                .await
                                .unwrap()
                                .unwrap(),
                        ),
                        None => None,
                    };
                    if let Some(release) = wait_release.lock().await.take() {
                        entered.store(true, AtomicOrdering::SeqCst);
                        let _ = release.await;
                    }
                    drop(admission);
                    Ok(LiveObservationFrame::new(seq, vec![1, 2, 3, 255], 1, 1, at))
                }
            },
        )
        .await
    });
    tokio::time::timeout(Duration::from_secs(2), async {
        while !entered.load(AtomicOrdering::SeqCst) {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();

    start.abort();
    let revoke_task = tokio::task::spawn_blocking(move || revoker.revoke());
    tokio::time::timeout(Duration::from_millis(100), async {
        while !revoke_task.is_finished() {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap_err();
    let _ = release.send(());
    tokio::time::timeout(Duration::from_secs(2), revoke_task)
        .await
        .unwrap()
        .unwrap();
}

#[cfg(target_os = "linux")]
#[rstest]
#[tokio::test]
async fn x11_current_thread_revocation_does_not_deadlock_during_inflight_read() {
    use std::sync::atomic::{AtomicBool, Ordering as AtomicOrdering};

    let authorization = Arc::new(
        dcc_cua_showcase::RecordingAuthorization::with_monotonic_deadline(
            u64::MAX,
            Instant::now() + Duration::from_secs(30),
        ),
    );
    let releaser_authorization = Arc::clone(&authorization);
    let entered = Arc::new(AtomicBool::new(false));
    let work_entered = Arc::clone(&entered);
    let release_entered = Arc::clone(&entered);
    let (release, wait_release) = std::sync::mpsc::channel::<()>();
    let wait_release = Arc::new(std::sync::Mutex::new(Some(wait_release)));
    let request = ComputerUseLiveObservationStartRequest {
        fps: 1,
        max_dimension: 1440,
    };
    // A dedicated current_thread runtime mirrors mcp-server / task-jsonl.
    let runtime_thread = std::thread::spawn(move || {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        runtime.block_on(async move {
            let stream = LiveObservation::start_x11_unchecked(
                &request,
                Some(Arc::clone(&authorization)),
                move |seq, at, authorization| {
                    let entered = Arc::clone(&work_entered);
                    let wait_release = Arc::clone(&wait_release);
                    async move {
                        tokio::task::spawn_blocking(move || {
                            let admission = authorization
                                .as_ref()
                                .map(|authorization| authorization.admit_owned().unwrap());
                            let wait_release = wait_release
                                .lock()
                                .unwrap()
                                .take()
                                .expect("single current-thread capture");
                            entered.store(true, AtomicOrdering::SeqCst);
                            let _ = wait_release.recv();
                            drop(admission);
                            Ok(LiveObservationFrame::new(seq, vec![1, 2, 3, 255], 1, 1, at))
                        })
                        .await
                        .unwrap()
                    }
                },
            )
            .unwrap();
            tokio::time::timeout(Duration::from_secs(2), async {
                while !entered.load(AtomicOrdering::SeqCst) {
                    tokio::task::yield_now().await;
                }
            })
            .await
            .unwrap();
            // Synchronous revoke on the only runtime thread, matching stop_task
            // and manual pause. No async poll can drain an admission held by the
            // async owner while this thread waits on the Condvar.
            authorization.revoke();
            drop(stream);
        });
    });
    // Release the native worker only after revocation has closed the gate, so
    // the admission must be released by the blocking OS worker itself.
    let releaser_thread = std::thread::spawn(move || {
        while !release_entered.load(AtomicOrdering::SeqCst) {
            std::thread::yield_now();
        }
        while releaser_authorization.admit().is_ok() {}
        let _ = release.send(());
    });
    tokio::time::timeout(Duration::from_secs(3), async move {
        tokio::task::spawn_blocking(move || {
            runtime_thread.join().unwrap();
            releaser_thread.join().unwrap();
        })
        .await
        .unwrap()
    })
    .await
    .unwrap();
}

#[rstest]
fn source_age_survives_frame_construction_and_showcase_projection() {
    let source = Instant::now() - Duration::from_millis(750);
    let before = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_millis();
    let frame = LiveObservationFrame::new(1, vec![0; 4], 1, 1, source);
    assert!(
        frame.captured_at_ms() <= before - 700,
        "publication must not refresh the source pixel timestamp"
    );
    let mut status = LiveObservationStatus::default();
    status.publish_frame(frame, Duration::ZERO, "test");
    let projected = project_showcase_status(&status).latest().unwrap();
    assert_eq!(projected.captured_at(), source);
    assert!(projected.captured_at_ms() <= before - 700);
}

#[rstest]
#[case(99, false)]
#[case(100, false)]
#[case(101, true)]
fn wgc_publication_requires_advancing_source_time_and_exposes_phase_costs(
    #[case] next_qpc: i64,
    #[case] accepted: bool,
) {
    use dcc_cua_showcase::{
        NativeCapturePipelineTiming, NativeFrameInstance, NativeFrameProvenance, NativeFrameSource,
        NativeWgcFrameTiming,
    };
    let frame = |sequence, qpc| {
        LiveObservationFrame::new(sequence, vec![0; 4], 1, 1, Instant::now()).with_provenance(
            FrameCaptureProvenance::NativeExactWindow(Box::new(NativeFrameProvenance {
                source: NativeFrameSource::Wgc,
                process_id: 42,
                window_handle: 500,
                native_instance: NativeFrameInstance {
                    process_creation_time_100ns: 1,
                    window_thread_id: 2,
                    window_class_hash: 3,
                    owner_window_handle: 0,
                },
                native_window_bounds: [0, 0, 1, 1],
                native_visible_bounds: [0, 0, 1, 1],
                source_rect: [0, 0, 1, 1],
                window_dpi: 96,
                capture_generation: sequence,
                stream_id: 7,
                wgc_geometry: None,
                capture_preparation: None,
                wgc_timing: Some(NativeWgcFrameTiming {
                    compositor_time_100ns: qpc,
                    published_qpc_100ns: qpc + 750,
                    published_at_unix_ms: 100_000,
                    calibration_bracket_ns: 50_000,
                    source_timing: None,
                    pool_stats: None,
                    pipeline: NativeCapturePipelineTiming {
                        recording_admission_us: 41,
                        publication_validation_us: 17,
                        ..Default::default()
                    },
                }),
            })),
        )
    };
    let mut status = LiveObservationStatus::default();
    let first = frame(1, 100);
    // Half the 50 us bracket, plus one 100 ns compositor tick.
    let earliest = first.captured_at() - Duration::from_nanos(25_100);
    assert!(!first.captured_after(earliest));
    assert!(first.captured_after(earliest - Duration::from_nanos(100)));
    status.publish_frame(first, Duration::ZERO, "persistent_wgc");
    status.publish_frame(frame(2, next_qpc), Duration::ZERO, "persistent_wgc");
    assert_eq!(
        status.latest().unwrap().sequence(),
        if accepted { 2 } else { 1 }
    );
    assert_eq!(status.pause_reason().is_none(), accepted);
    assert_eq!(
        status.as_json(true, 30)["last_capture_pipeline"]["recording_admission_us"],
        41
    );
    if !accepted {
        assert_eq!(status.pause_sequence_fence, Some(1));
    }
}

#[rstest]
#[case::expired(true)]
#[case::revoked(false)]
fn portable_capture_ended_authority_refuses_work_and_clears_previous_pixels(#[case] expired: bool) {
    let expires = if expired { 0 } else { u64::MAX };
    let authorization = dcc_cua_showcase::RecordingAuthorization::new(expires);
    if !expired {
        authorization.revoke();
    }
    let mut status = LiveObservationStatus::default();
    status.publish_frame(
        LiveObservationFrame::new(1, vec![9; 4], 1, 1, Instant::now()),
        Duration::ZERO,
        "previously_admitted_frame",
    );
    let (sender, receiver) = watch::channel(status);
    let admitted = with_portable_capture_authorization(Some(&authorization), &sender, || {
        panic!("expired or revoked authority must never admit capture/publication")
    });
    assert!(admitted.is_none());
    let status = receiver.borrow();
    assert!(status.latest().is_none());
    assert_eq!(
        status.terminal_error().unwrap().code,
        ComputerUseErrorCode::InvalidAction
    );
    assert_eq!(
        status.terminal_error().unwrap().message,
        "live capture task authorization expired or was revoked"
    );
}

#[rstest]
#[tokio::test]
async fn portable_capture_inflight_revocation_drops_frame_before_publication() {
    let authorization = Arc::new(dcc_cua_showcase::RecordingAuthorization::new(u64::MAX));
    let (sender, receiver) = watch::channel(LiveObservationStatus::default());
    let (capturing, started) = tokio::sync::oneshot::channel();
    let (release, captured) = tokio::sync::oneshot::channel();
    let worker_authorization = Arc::clone(&authorization);
    let worker = tokio::spawn(async move {
        assert!(
            with_portable_capture_authorization(Some(&worker_authorization), &sender, || ())
                .is_some()
        );
        capturing.send(()).unwrap();
        captured.await.unwrap();
        let mut published = false;
        let admission =
            with_portable_capture_authorization(Some(&worker_authorization), &sender, || {
                published = true;
                sender.send_modify(|status| {
                    status.publish_frame(
                        LiveObservationFrame::new(1, vec![9; 4], 1, 1, Instant::now()),
                        Duration::ZERO,
                        "inflight_capture",
                    )
                });
            });
        (admission.is_some(), published)
    });
    started.await.unwrap();
    authorization.revoke();
    release.send(()).unwrap();
    assert_eq!(worker.await.unwrap(), (false, false));
    assert!(receiver.borrow().latest().is_none());
    assert_eq!(
        receiver.borrow().terminal_error().unwrap().code,
        ComputerUseErrorCode::InvalidAction
    );
}

#[rstest]
fn portable_capture_without_task_authority_retains_ordinary_admission() {
    let (sender, _) = watch::channel(LiveObservationStatus::default());
    assert_eq!(
        with_portable_capture_authorization(None, &sender, || 42),
        Some(42)
    );
}

pub(crate) struct LiveObservationTestPublisher {
    sender: watch::Sender<LiveObservationStatus>,
}

impl LiveObservationTestPublisher {
    pub(crate) fn publish_frame(&self, sequence: u64, capture_mode: &'static str) {
        self.publish_captured_frame(sequence, capture_mode, Instant::now());
    }

    pub(crate) fn publish_captured_frame(
        &self,
        sequence: u64,
        capture_mode: &'static str,
        captured_at: Instant,
    ) {
        self.sender.send_modify(|status| {
            status.publish_frame(
                LiveObservationFrame::new(sequence, vec![0; 4], 1, 1, captured_at),
                Duration::ZERO,
                capture_mode,
            );
        });
    }

    pub(crate) fn publish_measured_frame(
        &self,
        sequence: u64,
        capture_mode: &'static str,
        capture_duration: Duration,
        measurement: FrameCaptureMeasurement,
    ) {
        self.sender.send_modify(|status| {
            status.publish_measured_frame(
                LiveObservationFrame::new(sequence, vec![0; 4], 1, 1, std::time::Instant::now()),
                capture_duration,
                capture_mode,
                measurement,
            );
        });
    }

    pub(crate) fn pause(&self, error: ComputerUseError) {
        self.sender
            .send_modify(|status| status.record_paused_error(&error));
    }

    pub(crate) fn record_retry_failure(&self, message: impl Into<String>) {
        let message = message.into();
        self.sender
            .send_modify(|status| status.record_error(message.clone()));
    }
}

impl LiveObservation {
    pub(crate) fn from_test_panicking_worker() -> Self {
        let mut source = Self::from_test_frame(99, 1);
        source.task.abort();
        source.task = tokio::spawn(async { panic!("injected owned source worker failure") });
        source
    }

    pub(crate) fn from_test_shutdown_gate() -> (
        Self,
        tokio::sync::oneshot::Receiver<()>,
        tokio::sync::oneshot::Sender<()>,
    ) {
        let mut source = Self::from_test_frame(99, 1);
        source.task.abort();
        let shutdown = source.shutdown.clone();
        let (entered, acknowledgement) = tokio::sync::oneshot::channel();
        let (release, released) = tokio::sync::oneshot::channel();
        source.task = tokio::spawn(async move {
            shutdown.cancelled().await;
            let _ = entered.send(());
            let _ = released.await;
        });
        (source, acknowledgement, release)
    }

    pub(crate) fn from_test_frame(stream_id: u64, sequence: u64) -> Self {
        Self::from_test_stream(stream_id, sequence).0
    }

    pub(crate) fn from_test_stream(
        stream_id: u64,
        sequence: u64,
    ) -> (Self, LiveObservationTestPublisher) {
        let mut status = LiveObservationStatus::default();
        status.publish_frame(
            LiveObservationFrame::new(sequence, vec![0; 4], 1, 1, std::time::Instant::now()),
            Duration::ZERO,
            "test_capture",
        );
        let (sender, receiver) = watch::channel(status);
        let shutdown = LiveObservationShutdown::default();
        let worker_shutdown = shutdown.clone();
        let task = tokio::spawn(async move { worker_shutdown.cancelled().await });
        (
            Self {
                stream_id,
                fps: 1,
                max_dimension: 1,
                decision_boundary: None,
                receiver,
                shutdown,
                task,
                encoded_cache: Arc::new(Mutex::new(None)),
                #[cfg(windows)]
                pixel_snapshot_limit: None,
                #[cfg(windows)]
                refresh: FrameRefresh::default(),
                #[cfg(windows)]
                publication: native_publication::channel(Arc::new(|| {})).0,
                #[cfg(windows)]
                preparation_id: None,
            },
            LiveObservationTestPublisher { sender },
        )
    }
}

#[rstest]
#[tokio::test]
async fn stop_requests_shutdown_and_waits_for_worker_acknowledgement() {
    let (sender, receiver) = watch::channel(LiveObservationStatus::default());
    let shutdown = LiveObservationShutdown::default();
    let worker_shutdown = shutdown.clone();
    let acknowledged = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let worker_acknowledged = Arc::clone(&acknowledged);
    let task = tokio::spawn(async move {
        worker_shutdown.cancelled().await;
        tokio::time::sleep(Duration::from_millis(10)).await;
        worker_acknowledged.store(true, std::sync::atomic::Ordering::Release);
        drop(sender);
    });
    let observation = LiveObservation {
        stream_id: 1,
        fps: 1,
        max_dimension: 1,
        decision_boundary: None,
        receiver,
        shutdown,
        task,
        encoded_cache: Arc::new(Mutex::new(None)),
        #[cfg(windows)]
        pixel_snapshot_limit: None,
        #[cfg(windows)]
        refresh: FrameRefresh::default(),
        #[cfg(windows)]
        publication: native_publication::channel(Arc::new(|| {})).0,
        #[cfg(windows)]
        preparation_id: None,
    };

    let state = observation.stop().await;

    assert!(acknowledged.load(std::sync::atomic::Ordering::Acquire));
    assert_eq!(state["active"], false);
    assert_eq!(state["cleanup_complete"], true);
    assert_eq!(state["cleanup_pending"], false);
}

#[rstest]
#[tokio::test]
async fn native_recording_source_worker_failure_is_not_a_cleanup_acknowledgement() {
    let state = LiveObservation::from_test_panicking_worker().stop().await;
    assert_eq!(state["active"], false);
    assert_eq!(state["cleanup_complete"], false);
    assert_eq!(state["cleanup_pending"], true);
    assert!(
        state["cleanup_error"]
            .as_str()
            .unwrap()
            .contains("injected owned source worker failure")
    );
}

#[cfg(windows)]
#[rstest]
fn shutdown_wakes_a_blocking_capture_waiter() {
    let shutdown = LiveObservationShutdown::default();
    let worker_shutdown = shutdown.clone();
    let (acknowledged, acknowledgement) = std::sync::mpsc::sync_channel(1);
    let worker = std::thread::spawn(move || {
        acknowledged
            .send(worker_shutdown.wait_timeout_or_work(Duration::from_secs(5), || false))
            .expect("acknowledge shutdown");
    });

    std::thread::sleep(Duration::from_millis(10));
    shutdown.request();

    assert!(
        acknowledgement
            .recv_timeout(Duration::from_millis(250))
            .expect("blocking capture waiter should wake promptly")
    );
    worker.join().expect("join blocking capture waiter");
}

#[cfg(windows)]
#[rstest]
fn publication_request_wakes_capture_pacing_without_requesting_shutdown() {
    let shutdown = LiveObservationShutdown::default();
    let waiter = shutdown.clone();
    let pending = Arc::new(AtomicBool::new(false));
    let worker_pending = Arc::clone(&pending);
    let (reply, result) = std::sync::mpsc::sync_channel(1);
    let worker = std::thread::spawn(move || {
        reply
            .send(waiter.wait_timeout_or_work(Duration::from_secs(5), || {
                worker_pending.load(Ordering::Acquire)
            }))
            .expect("reply from blocking capture pacing");
    });
    pending.store(true, Ordering::Release);
    shutdown.wake_blocking();
    assert!(
        !result
            .recv_timeout(Duration::from_secs(2))
            .expect("pending publication wakes pacing")
    );
    assert!(!shutdown.is_requested());
    worker.join().expect("join capture pacing waiter");
}

#[cfg(windows)]
#[rstest]
fn queued_publication_before_capture_wait_cannot_lose_its_wakeup() {
    let shutdown = LiveObservationShutdown::default();
    let started = Instant::now();
    assert!(!shutdown.wait_timeout_or_work(Duration::from_secs(5), || true));
    assert!(started.elapsed() < Duration::from_secs(2));
    assert!(!shutdown.is_requested());
}

#[rstest]
#[tokio::test]
async fn test_stream_publisher_advances_the_latest_sequence() {
    let (observation, publisher) = LiveObservation::from_test_stream(3, 7);

    publisher.publish_frame(8, "test_resume");

    assert_eq!(
        observation.latest_fence(),
        Some(LiveObservationFence::new(3, 8))
    );
}

#[rstest]
#[tokio::test]
async fn frame_wake_coalesces_identical_frames_without_comparison() {
    let (observation, publisher) = LiveObservation::from_test_stream(3, 7);
    publisher.publish_frame(8, "test_capture");
    publisher.publish_frame(9, "test_capture");
    publisher.publish_captured_frame(
        10,
        "test_capture",
        Instant::now() - Duration::from_millis(50),
    );
    let wait = crate::LiveChangeWait {
        stream_id: 3,
        after_sequence: 7,
        timeout_ms: 250,
        wake_on: crate::LiveObservationWakeMode::Frame,
        region: None,
    };
    let hint = observation.wait_for_change(wait).await.unwrap();
    assert_eq!(hint["wait_outcome"], "frame");
    assert_eq!(hint["latest_sequence"], 10);
    assert_eq!(hint["frames_compared"], 0);
    assert_eq!(hint["frame_hint"]["skipped_source_sequences"], 2);
    assert!(hint["frame_hint"]["age_ms"].as_u64().unwrap() >= 50);
    assert_eq!(
        hint["frame_hint"]["captured_at_ms"],
        json!(
            observation
                .receiver
                .borrow()
                .latest()
                .unwrap()
                .captured_at_ms()
        )
    );
    assert!(hint.get("observation_id").is_none());
    assert!(hint.get("image").is_none());
}

#[rstest]
#[tokio::test]
async fn frame_wake_rejects_replaced_paused_and_stopped_sources() {
    let (observation, publisher) = LiveObservation::from_test_stream(3, 7);
    let wait = crate::LiveChangeWait {
        stream_id: 3,
        after_sequence: 7,
        timeout_ms: 1,
        wake_on: crate::LiveObservationWakeMode::Frame,
        region: None,
    };
    let timeout = observation.wait_for_change(wait).await.unwrap();
    assert_eq!(timeout["wait_outcome"], "timeout");
    assert!(timeout.get("frame_hint").is_none());
    assert!(
        observation
            .wait_for_change(crate::LiveChangeWait {
                stream_id: 2,
                ..wait
            })
            .await
            .is_err()
    );
    publisher.pause(ComputerUseError::new(
        ComputerUseErrorCode::InteractiveDesktopUnavailable,
        "test pause",
    ));
    assert!(observation.wait_for_change(wait).await.is_err());
    publisher.publish_frame(8, "test_resume");
    assert!(observation.wait_for_change(wait).await.is_err());
    publisher.publish_frame(9, "test_capture");
    assert_eq!(
        observation
            .wait_for_change(crate::LiveChangeWait {
                after_sequence: 8,
                ..wait
            })
            .await
            .unwrap()["latest_sequence"],
        9
    );
    publisher.record_retry_failure("test source retry");
    assert!(
        observation
            .wait_for_change(crate::LiveChangeWait {
                after_sequence: 8,
                ..wait
            })
            .await
            .is_err()
    );
    observation.shutdown.request();
    assert!(
        observation
            .wait_for_change(crate::LiveChangeWait {
                after_sequence: 8,
                ..wait
            })
            .await
            .is_err()
    );
}

#[rstest]
fn frame_wake_preserves_legacy_wire_request() {
    let legacy = json!({"stream_id":3,"after_sequence":7,"timeout_ms":100});
    let wait: crate::LiveChangeWait = serde_json::from_value(legacy.clone()).unwrap();
    assert_eq!(wait.wake_on, crate::LiveObservationWakeMode::Change);
    assert_eq!(serde_json::to_value(wait).unwrap(), legacy);
    let invalid = crate::LiveChangeWait {
        wake_on: crate::LiveObservationWakeMode::Frame,
        region: Some(crate::LiveChangeRegion {
            source_width: 1,
            source_height: 1,
            x: 0,
            y: 0,
            width: 1,
            height: 1,
        }),
        ..wait
    };
    assert!(invalid.validate().is_err());
}

#[rstest]
#[tokio::test]
async fn frame_wake_delivers_arrival_while_legacy_change_wait_ignores_same_pixels() {
    let (observation, publisher) = LiveObservation::from_test_stream(3, 7);
    let wait = crate::LiveChangeWait {
        stream_id: 3,
        after_sequence: 7,
        timeout_ms: 100,
        wake_on: crate::LiveObservationWakeMode::Frame,
        region: None,
    };
    let publish = async {
        tokio::task::yield_now().await;
        publisher.publish_frame(8, "test_capture");
    };
    let (media, change, ()) = tokio::join!(
        observation.wait_for_change(wait),
        observation.wait_for_change(crate::LiveChangeWait {
            wake_on: crate::LiveObservationWakeMode::Change,
            ..wait
        }),
        publish,
    );
    let media = media.unwrap();
    let change = change.unwrap();
    assert_eq!(media["wait_outcome"], "frame");
    assert_eq!(media["latest_sequence"], 8);
    assert_eq!(media["frames_compared"], 0);
    assert_eq!(change["wait_outcome"], "timeout");
    assert_eq!(change["frames_compared"], 1);
    assert!(change.get("frame_hint").is_none());
}

#[rstest]
#[tokio::test]
async fn static_source_wait_is_not_reported_as_frame_processing_cost() {
    let (observation, publisher) = LiveObservation::from_test_stream(3, 7);

    publisher.publish_measured_frame(
        8,
        "persistent_wgc",
        Duration::from_millis(908),
        FrameCaptureMeasurement::measured(
            Duration::from_millis(900),
            Duration::from_millis(8),
            Duration::from_millis(5),
            Duration::from_millis(2),
            CompositorTiming::unavailable("frame_timestamp_unavailable"),
        ),
    );

    let state = observation.state();
    assert_eq!(state["last_capture_duration_ms"], 908);
    assert_eq!(
        state["capture_duration_semantics"],
        "capture_cycle_wall_time_including_source_wait_readback_and_target_validation"
    );
    assert_eq!(state["last_source_wait_ms"], 900);
    assert_eq!(state["max_source_wait_ms"], 900);
    assert_eq!(state["last_readback_total_ms"], 8);
    assert_eq!(state["max_readback_total_ms"], 8);
    assert_eq!(
        state["max_compositor_to_publish_ms"],
        serde_json::Value::Null
    );
    assert_eq!(state["last_gpu_copy_map_ms"], 5);
    assert_eq!(state["last_cpu_copy_ms"], 2);
    assert_eq!(
        state["readback_total_semantics"],
        "frame_processing_after_source_arrival"
    );
}

#[rstest]
#[tokio::test]
async fn missing_compositor_timestamp_is_explicitly_unavailable() {
    let (observation, publisher) = LiveObservation::from_test_stream(3, 7);
    publisher.publish_measured_frame(
        8,
        "persistent_wgc",
        Duration::from_millis(8),
        FrameCaptureMeasurement::measured(
            Duration::ZERO,
            Duration::from_millis(8),
            Duration::from_millis(5),
            Duration::from_millis(2),
            CompositorTiming::unavailable("frame_timestamp_unavailable"),
        ),
    );

    assert_eq!(
        observation.state()["last_compositor_timing"],
        serde_json::json!({
            "status": "unavailable",
            "reason": "frame_timestamp_unavailable",
        })
    );
}

#[rstest]
#[tokio::test]
async fn failed_capture_does_not_fabricate_or_replace_frame_measurements() {
    let (observation, publisher) = LiveObservation::from_test_stream(3, 7);
    publisher.publish_measured_frame(
        8,
        "persistent_wgc",
        Duration::from_millis(12),
        FrameCaptureMeasurement::measured(
            Duration::from_millis(3),
            Duration::from_millis(8),
            Duration::from_millis(5),
            Duration::from_millis(2),
            CompositorTiming::Available {
                system_relative_time_100ns: 100,
                compositor_to_publish: Duration::from_millis(4),
            },
        ),
    );
    publisher.record_retry_failure("synthetic capture failure");

    let state = observation.state();
    assert_eq!(state["capture_failures"], 1);
    assert_eq!(state["last_error"], "synthetic capture failure");
    assert_eq!(state["last_source_wait_ms"], 3);
    assert_eq!(state["last_readback_total_ms"], 8);
    assert_eq!(state["max_compositor_to_publish_ms"], 4);
    assert_eq!(
        state["last_compositor_timing"],
        serde_json::json!({
            "status": "available",
            "system_relative_time_100ns": 100,
            "compositor_to_publish_ms": 4,
        })
    );
}

#[rstest]
fn compositor_timing_is_typed_before_the_first_frame() {
    assert_eq!(
        LiveObservationStatus::default().as_json(true, 8)["last_compositor_timing"],
        serde_json::json!({
            "status": "unavailable",
            "reason": "no_frame_observed",
        })
    );
}

#[rstest]
#[tokio::test]
async fn source_effective_fps_is_a_compatible_published_frame_cadence_alias() {
    let (observation, publisher) = LiveObservation::from_test_stream(3, 7);
    publisher.publish_frame(8, "test_source_frame");

    let state = observation.state();
    assert_eq!(state["source_effective_fps"], state["recent_effective_fps"]);
    assert_eq!(
        state["source_effective_fps_semantics"],
        "published_source_frame_cadence_not_requested_fps"
    );
}

#[rstest]
fn showcase_projection_shares_the_live_frame_buffer() {
    let mut status = LiveObservationStatus::default();
    let capture: Arc<[u8]> = Arc::from([7; 16]);
    status.publish_frame(
        LiveObservationFrame::new(9, Arc::clone(&capture), 2, 2, std::time::Instant::now()),
        Duration::ZERO,
        "test_capture",
    );
    let source = status.latest().expect("source frame").shared_bgra();

    let projected = project_showcase_status(&status);
    let projected = projected.latest().expect("projected frame").shared_bgra();

    assert!(Arc::ptr_eq(&capture, &source));
    assert!(Arc::ptr_eq(&source, &projected));
}

#[rstest]
#[tokio::test]
async fn paused_stream_rejects_old_frame_until_fresh_sequence_and_retains_metrics() {
    let (observation, publisher) = LiveObservation::from_test_stream(7, 10);
    publisher.pause(ComputerUseError::new(
        ComputerUseErrorCode::TargetMinimized,
        "target minimized",
    ));
    assert!(observation.validate_frame_eligibility(10).is_err());
    let paused = observation.state();
    publisher.publish_frame(10, "stale_after_pause");
    assert!(observation.validate_frame_eligibility(10).is_err());
    assert_eq!(
        observation.state()["frames_captured"],
        paused["frames_captured"]
    );
    assert_eq!(
        observation.state()["last_capture_duration_ms"],
        paused["last_capture_duration_ms"]
    );
    publisher.publish_frame(11, "fresh_after_pause");
    assert!(observation.validate_frame_eligibility(11).is_ok());
    assert!(observation.validate_frame_eligibility(10).is_err());
    assert_eq!(observation.state()["paused"], false);
    observation.stop().await;
}

#[rstest]
fn showcase_projection_preserves_immutable_native_provenance_and_shared_pixels() {
    use dcc_cua_showcase::{NativeFrameInstance, NativeFrameProvenance, NativeFrameSource};
    let provenance = FrameCaptureProvenance::NativeExactWindow(Box::new(NativeFrameProvenance {
        source: NativeFrameSource::VerifiedVisible,
        process_id: 42,
        window_handle: 500,
        native_instance: NativeFrameInstance {
            process_creation_time_100ns: 1000,
            window_thread_id: 8,
            window_class_hash: 90,
            owner_window_handle: 0,
        },
        native_window_bounds: [-100, 20, 100, 90],
        native_visible_bounds: [-98, 21, 96, 86],
        source_rect: [-98, 21, 96, 86],
        window_dpi: 144,
        capture_generation: 5,
        stream_id: 7,
        wgc_geometry: None,
        wgc_timing: None,
        capture_preparation: None,
    }));
    let frame = LiveObservationFrame::new(9, vec![17; 4], 1, 1, Instant::now())
        .with_provenance(provenance.clone());
    let shared = frame.shared_bgra();
    let mut status = LiveObservationStatus::default();
    status.publish_frame(frame, Duration::ZERO, "verified_visible");
    let projected = project_showcase_status(&status).latest().unwrap();
    assert_eq!(projected.provenance(), &provenance);
    assert!(Arc::ptr_eq(&shared, &projected.shared_bgra()));
    assert_eq!(projected.sequence(), 9);
    let state_json = status.as_json(true, 30);
    let scoped = &state_json["scoped_frame"];
    assert_eq!(scoped["source"], "live_frame");
    assert_eq!(scoped["sequence"], 9);
    assert_eq!(scoped["target_process_id"], 42);
    assert_eq!(scoped["target_window_handle"], 500);
    let expected_generation = crate::stable_target_generation(42, 500, [-98, 21, 96, 86], 144);
    assert!(expected_generation > 0);
    assert_eq!(scoped["target_generation"], expected_generation);
    assert_eq!(scoped["coordinate_mapping"]["dpi"], 144);
    assert_eq!(scoped["coordinate_mapping"]["dpi_scale"], 1.5);
    assert_eq!(
        scoped["coordinate_mapping"]["source_rect"],
        json!([-98, 21, 96, 86])
    );
    assert_eq!(scoped["layers"]["status"], "excluded_default");
    assert_eq!(
        scoped["capabilities"]["layer_composition_mode"],
        "clean_target_only"
    );
    assert!(scoped["timestamp_unix_ms"].as_u64().is_some());
    assert_eq!(state_json["scoped_frame_status"], "available");
    assert_eq!(
        state_json["scoped_frame_capabilities"]["layer_composition_mode"],
        "clean_target_only"
    );
    assert_eq!(state_json["layers"]["status"], "excluded_default");
    assert_eq!(state_json["scoped_frame_sequence"], 9);
    assert!(
        state_json["scoped_frame_timestamp_unix_ms"]
            .as_u64()
            .is_some()
    );
}

#[rstest]
fn portable_and_empty_live_status_report_explicit_scoped_frame_status() {
    let empty_json = LiveObservationStatus::default().as_json(true, 30);
    assert!(empty_json["scoped_frame"].is_null());
    assert_eq!(empty_json["scoped_frame_status"], "unavailable_no_frame");
    assert_eq!(
        empty_json["scoped_frame_capabilities"]["layer_composition_mode"],
        "clean_target_only"
    );
    assert_eq!(empty_json["layers"]["status"], "excluded_default");
    assert!(empty_json["scoped_frame_sequence"].is_null());

    let mut portable_status = LiveObservationStatus::default();
    portable_status.publish_frame(
        LiveObservationFrame::new(12, vec![7; 4], 1, 1, Instant::now()),
        Duration::ZERO,
        "portable",
    );
    let portable_json = portable_status.as_json(true, 30);
    assert!(portable_json["scoped_frame"].is_null());
    assert_eq!(
        portable_json["scoped_frame_status"],
        "unavailable_missing_native_provenance"
    );
    assert_eq!(
        portable_json["scoped_frame_capabilities"]["layer_composition_mode"],
        "clean_target_only"
    );
    assert_eq!(portable_json["layers"]["status"], "excluded_default");
    assert_eq!(portable_json["scoped_frame_sequence"], 12);
    assert!(
        portable_json["scoped_frame_timestamp_unix_ms"]
            .as_u64()
            .is_some()
    );
}

#[rstest]
fn showcase_projection_retains_pause_fence_after_source_has_resumed() {
    let mut status = LiveObservationStatus::default();
    status.publish_frame(
        LiveObservationFrame::new(9, vec![1; 4], 1, 1, Instant::now()),
        Duration::ZERO,
        "verified_visible",
    );
    status.record_paused_error(&ComputerUseError::new(
        ComputerUseErrorCode::TargetMinimized,
        "controlled target minimization",
    ));
    status.publish_frame(
        LiveObservationFrame::new(10, vec![2; 4], 1, 1, Instant::now()),
        Duration::ZERO,
        "verified_visible",
    );
    let projected = project_showcase_status(&status);
    assert!(projected.pause_reason().is_none());
    assert_eq!(projected.pause_sequence_fence(), Some(9));
    assert_eq!(projected.latest().unwrap().sequence(), 10);
}

#[rstest]
#[case(dcc_cua_protocol::capture_preparation::PreparationFailure::Stopped)]
#[case(dcc_cua_protocol::capture_preparation::PreparationFailure::IdentityChanged)]
#[case(dcc_cua_protocol::capture_preparation::PreparationFailure::Expired)]
fn revoked_preparation_is_terminal_without_retry_or_input_authority(
    #[case] reason: dcc_cua_protocol::capture_preparation::PreparationFailure,
) {
    let error = crate::runtime::map_capture_preparation_error(
        dcc_cua_protocol::capture_preparation::PreparationError::new(reason),
    );
    assert!(terminal_capture_error(&error));
    let details = error.details.as_ref().unwrap();
    assert_eq!(
        details.input_sent,
        Some(crate::ComputerUseInputState::NotSent)
    );
    assert_eq!(details.automatic_input, Some(false));
    assert_eq!(details.blind_retry, Some(false));
    assert_eq!(details.capture_preparation.as_ref().unwrap().reason, reason);
}

#[cfg(windows)]
#[rstest]
fn quiet_wgc_does_not_pay_a_second_frame_grace_period() {
    let ms = Duration::from_millis;
    for input in [true, false] {
        assert_eq!(
            FrameRefresh::grace(30, input, Some(ms(140))),
            Duration::ZERO
        );
        assert_eq!(
            FrameRefresh::grace(24, input, Some(ms(140))),
            Duration::ZERO
        );
        for age in [None, Some(ms(30)), Some(ms(90))] {
            assert_eq!(
                FrameRefresh::grace(30, input, age),
                ms(if input { 12 } else { 75 })
            );
        }
    }
    assert_eq!(FrameRefresh::grace(5, false, Some(ms(300))), ms(400));
}

#[cfg(windows)]
#[rstest]
#[tokio::test]
async fn ready_frame_wins_over_an_idle_refresh_and_cancellation_withdraws_demand() {
    let request = FrameRefresh::default();
    let frame = request.while_waiting(Duration::ZERO, async { 7 }).await;
    assert_eq!(frame, 7);
    assert!(!request.is_requested());
    let never = std::future::pending::<()>();
    let pending = request.while_waiting(Duration::ZERO, never);
    {
        let mut pending = Box::pin(pending);
        tokio::select! {
            () = &mut pending => panic!("pending decision resolved"),
            () = async { while !request.is_requested() { tokio::task::yield_now().await; } } => {}
        }
    }
    assert!(!request.is_requested());
}
