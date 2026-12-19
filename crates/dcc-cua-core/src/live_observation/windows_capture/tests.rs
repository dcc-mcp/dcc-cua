use std::sync::mpsc;`r`nuse rstest::rstest;

use super::*;

#[rstest]
#[case(None, 1000)]
#[case(Some(3000), 1000)]
#[case(Some(12), 12)]
#[case(Some(0), 0)]
fn publication_without_a_held_guard_uses_the_earlier_absolute_deadline(
    #[case] frame_ms: Option<u64>,
    #[case] expected_ms: u64,
) {
    let start = Instant::now();
    let exclusion = PublicationExclusion {
        held: None,
        frame_deadline: frame_ms.map(|ms| start + Duration::from_millis(ms)),
    };
    assert_eq!(
        exclusion.deadline(start + NATIVE_PUBLICATION_TIMEOUT),
        start + Duration::from_millis(expected_ms),
    );
}

#[rstest]
fn wgc_source_clock_binding_retains_raw_time_and_phase_evidence() {
    let evidence = evidence();
    let target = WindowsLiveTarget {
        process_id: evidence.process_id,
        window_handle: evidence.window_handle,
        stream_id: 7,
        instance: evidence.instance,
        route: ExactWindowCaptureRoute::Wgc,
    };
    let mut proof = target.provenance(
        evidence,
        WindowsFrameGeometry::Wgc(
            resolve_live_wgc_geometry(
                evidence,
                evidence,
                measured_wgc_frame(),
                96 * 86 * 4,
                96,
                86,
            )
            .unwrap(),
        ),
        9,
    );
    let now = Instant::now();
    let pipeline = dcc_cua_showcase::NativeCapturePipelineTiming {
        recording_precheck_us: 13,
        exclusion_acquire_us: 17,
        source_capture_us: 23,
        source_validation_us: 41,
        recording_admission_us: 97,
        publication_validation_us: 31,
    };
    let measurement = dcc_cua_platform_windows::WgcPublishedFrameMeasurement {
        source_wait: Duration::from_micros(13),
        readback_total: Duration::from_micros(9),
        gpu_copy_map: Duration::from_micros(5),
        gpu_event_wait: Duration::from_micros(2),
        pool_stats: dcc_cua_showcase::NativeFramePoolStats {
            timeout_probes: 4,
            dequeued: 2,
            recovered_on_timeout: true,
            delivery: None,
        },
        cpu_copy: Duration::from_micros(3),
        compositor_system_relative_time_100ns: Some(10_000),
        published_qpc_100ns: Some(7_510_000),
        compositor: dcc_cua_platform_windows::WgcCompositorTiming::Available {
            system_relative_time_100ns: 10_000,
            compositor_to_publish: Duration::from_millis(750),
        },
        capture_clock: Ok(dcc_cua_platform_windows::WgcCaptureClock {
            captured_at: now - Duration::from_millis(750),
            published_at: now,
            published_qpc_100ns: 7_510_000,
            calibration_bracket: Duration::from_micros(50),
        }),
    };
    assert_eq!(
        bind_wgc_source_clock(&mut proof, measurement, pipeline, 100_000).unwrap(),
        now - Duration::from_millis(750)
    );
    let FrameCaptureProvenance::NativeExactWindow(ref native) = proof else {
        panic!("native proof")
    };
    let timing = native.wgc_timing.unwrap();
    assert_eq!(timing.compositor_time_100ns, 10_000);
    assert_eq!(timing.published_qpc_100ns, 7_510_000);
    assert_eq!(timing.published_at_unix_ms, 100_000);
    assert_eq!(timing.calibration_bracket_ns, 50_000);
    assert_eq!(timing.pipeline, pipeline);
    assert_eq!(timing.pool_stats, Some(measurement.pool_stats));
    let source = timing.source_timing.unwrap();
    assert_eq!((source.frame_wait_us, source.readback_us), (13, 9));
    assert_eq!((source.gpu_copy_map_us, source.cpu_copy_us), (5, 3));
    assert_eq!(source.gpu_event_wait_us, 2);
    let mut legacy = serde_json::to_value(timing).unwrap();
    legacy.as_object_mut().unwrap().remove("source_timing");
    legacy.as_object_mut().unwrap().remove("pool_stats");
    assert!(
        serde_json::from_value::<dcc_cua_showcase::NativeWgcFrameTiming>(legacy)
            .unwrap()
            .source_timing
            .is_none()
    );
    let mut unavailable = measurement;
    unavailable.capture_clock = Err(
        dcc_cua_platform_windows::WgcCompositorTimingUnavailable::PerformanceCounterUnavailable,
    );
    unavailable.published_qpc_100ns = None;
    let mut fresh_proof = proof.clone();
    let error =
        bind_wgc_source_clock(&mut fresh_proof, unavailable, pipeline, 200_000).unwrap_err();
    assert_eq!(error.code, ComputerUseErrorCode::StaleObservation);
    assert_eq!(
        error.message,
        "WGC source clock unavailable: performance_counter_unavailable; compositor_time_100ns=Some(10000); published_qpc_100ns=None; publication time is not capture time",
    );
    assert_eq!(
        fresh_proof, proof,
        "failure cannot replace source evidence with publication time"
    );

    unavailable.published_qpc_100ns = Some(9_999);
    unavailable.compositor = dcc_cua_platform_windows::WgcCompositorTiming::Unavailable {
        reason: dcc_cua_platform_windows::WgcCompositorTimingUnavailable::TimestampAfterPublish,
    };
    unavailable.capture_clock =
        Err(dcc_cua_platform_windows::WgcCompositorTimingUnavailable::TimestampAfterPublish);
    let error =
        bind_wgc_source_clock(&mut fresh_proof, unavailable, pipeline, 200_000).unwrap_err();
    assert_eq!(error.code, ComputerUseErrorCode::StaleObservation);
    assert_eq!(
        error.message,
        "WGC source clock unavailable: timestamp_after_publish; compositor_time_100ns=Some(10000); published_qpc_100ns=Some(9999); publication time is not capture time",
    );
    assert_eq!(fresh_proof, proof);
}

#[rstest]
fn source_publication_revalidates_after_recording_admission_wait() {
    let lease_active = std::cell::Cell::new(true);
    let validation_called = std::cell::Cell::new(false);
    let result = admit_frame_publication(
        || {
            // The recording mutex waited behind an admitted encoder sample.
            lease_active.set(false);
            Ok(())
        },
        || {
            validation_called.set(true);
            assert!(!lease_active.get());
            Err(ComputerUseError::new(
                ComputerUseErrorCode::InvalidTarget,
                "prepared source expired while waiting for recording admission",
            ))
        },
    );
    assert!(validation_called.get());
    assert!(result.is_err());
}

#[rstest]
fn refused_recording_admission_does_not_enter_source_validation() {
    let result = admit_frame_publication(
        || {
            Err::<(), _>(ComputerUseError::new(
                ComputerUseErrorCode::InvalidAction,
                "expired",
            ))
        },
        || panic!("expired recording admission validated the native source"),
    );
    assert!(result.is_err());
}

#[rstest]
fn recording_admission_stays_held_through_source_validation_and_publication() {
    let fence = std::sync::Mutex::new(());
    let admission = admit_frame_publication(
        || Ok(fence.lock().unwrap()),
        || {
            assert!(fence.try_lock().is_err());
            Ok(())
        },
    )
    .unwrap();
    assert!(fence.try_lock().is_err());
    drop(admission);
    assert!(fence.try_lock().is_ok());
}

#[rstest]
fn failed_source_validation_releases_recording_admission() {
    let fence = std::sync::Mutex::new(());
    let result = admit_frame_publication(
        || Ok(fence.lock().unwrap()),
        || {
            Err(ComputerUseError::new(
                ComputerUseErrorCode::InvalidTarget,
                "prepared source expired",
            ))
        },
    );
    assert!(result.is_err());
    assert!(fence.try_lock().is_ok());
}

#[rstest]
#[case(None, None, true)]
#[case(Some([7; 16]), Some([7; 16]), true)]
#[case(Some([7; 16]), None, false)]
#[case(None, Some([7; 16]), false)]
#[case(Some([7; 16]), Some([8; 16]), false)]
fn prepared_frame_publication_requires_matching_current_binding(
    #[case] captured: Option<[u8; 16]>,
    #[case] current: Option<[u8; 16]>,
    #[case] accepted: bool,
) {
    let calls = std::cell::Cell::new(0);
    let result = validate_prepared_frame_publication(captured, || {
        calls.set(calls.get() + 1);
        Ok(current)
    });
    assert_eq!(calls.get(), 1);
    assert_eq!(result.is_ok(), accepted);
    if let Err(error) = result {
        assert!(terminal_capture_error(&error));
        assert_eq!(
            error.details.unwrap().capture_preparation.unwrap().reason,
            dcc_cua_protocol::capture_preparation::PreparationFailure::InvalidBinding,
        );
    }
}

#[rstest]
#[case(dcc_cua_protocol::capture_preparation::PreparationFailure::Expired)]
#[case(dcc_cua_protocol::capture_preparation::PreparationFailure::Stopped)]
#[case(dcc_cua_protocol::capture_preparation::PreparationFailure::IdentityChanged)]
fn prepared_frame_publication_revalidates_after_indicator_fence(
    #[case] failure: dcc_cua_protocol::capture_preparation::PreparationFailure,
) {
    // Capture validated successfully, then the slow indicator fence consumed
    // the remaining lease or observed a revocation before publication.
    let lease_active = std::cell::Cell::new(true);
    let captured_preparation_id = Some([7; 16]);
    let validation_called = std::cell::Cell::new(false);
    lease_active.set(false);
    let error = validate_prepared_frame_publication(captured_preparation_id, || {
        validation_called.set(true);
        assert!(!lease_active.get());
        Err(prepared_capture_error(
            dcc_cua_protocol::capture_preparation::PreparationError::new(failure),
        ))
    })
    .unwrap_err();
    assert!(validation_called.get());
    assert!(terminal_capture_error(&error));
    let details = error.details.unwrap();
    assert_eq!(details.capture_preparation.unwrap().reason, failure);
    assert_eq!(
        details.input_sent,
        Some(crate::ComputerUseInputState::NotSent)
    );
    assert_eq!(details.blind_retry, Some(false));
}

pub(super) fn evidence() -> ExactWindowPixelEvidence {
    ExactWindowPixelEvidence {
        process_id: 42,
        window_handle: 500,
        bounds: [-100, 20, 100, 90],
        visible_bounds: [-98, 21, 96, 86],
        dpi: 144,
        visible: true,
        minimized: false,
        unobscured: true,
        visibility_failure: None,
        instance: ExactWindowPixelInstanceEvidence {
            process_creation_time_100ns: 1000,
            window_thread_id: 8,
            window_class_hash: 90,
            owner_window_handle: 0,
        },
    }
}

#[rstest]
fn verified_frame_admission_requires_every_native_fence_component() {
    let before = evidence();
    for mutation in 0..12 {
        let mut after = before;
        match mutation {
            0 => after.process_id += 1,
            1 => after.window_handle += 1,
            2 => after.instance.process_creation_time_100ns += 1,
            3 => after.instance.window_thread_id += 1,
            4 => after.instance.window_class_hash += 1,
            5 => after.instance.owner_window_handle += 1,
            6 => after.bounds[0] += 1,
            7 => after.visible_bounds[2] -= 1,
            8 => after.dpi += 1,
            9 => after.visible = false,
            10 => after.minimized = true,
            11 => after.unobscured = false,
            _ => unreachable!(),
        }
        assert!(
            validate_live_native_evidence(&before, &after, true).is_err(),
            "mutation {mutation}"
        );
    }
    assert!(validate_live_native_evidence(&before, &before, true).is_ok());
    let mut occluded_before = before;
    occluded_before.unobscured = false;
    assert!(validate_live_native_evidence(&occluded_before, &before, true).is_err());
}

#[rstest]
fn native_instance_reuse_is_terminal_but_exact_wgc_can_cross_route_classifier() {
    let pinned = evidence().instance;
    for mutation in 0..4 {
        let mut replacement = pinned;
        match mutation {
            0 => replacement.process_creation_time_100ns += 1,
            1 => replacement.window_thread_id += 1,
            2 => replacement.window_class_hash += 1,
            3 => replacement.owner_window_handle += 1,
            _ => unreachable!(),
        }
        assert_eq!(
            validate_instance(pinned, replacement).unwrap_err().code,
            ComputerUseErrorCode::InvalidTarget
        );
    }
    assert!(native_source_matches_target(
        NativeFrameSource::Wgc,
        ExactWindowCaptureRoute::Wgc
    ));
    assert!(native_source_matches_target(
        NativeFrameSource::Wgc,
        ExactWindowCaptureRoute::VerifiedVisible
    ));
    assert!(native_source_matches_target(
        NativeFrameSource::VerifiedVisible,
        ExactWindowCaptureRoute::VerifiedVisible
    ));
    assert!(!native_source_matches_target(
        NativeFrameSource::VerifiedVisible,
        ExactWindowCaptureRoute::Wgc
    ));
}

fn measured_wgc_frame() -> WgcFrameGeometry {
    WgcFrameGeometry {
        item_size_before: [96, 86],
        item_size_after: [96, 86],
        pool_size: [96, 86],
        content_size: [96, 86],
        texture_size: [96, 86],
        row_pitch_bytes: 400,
    }
}

#[rstest]
fn live_wgc_uses_shared_actual_dwm_geometry_and_carries_measurements() {
    let native = evidence();
    let resolved =
        resolve_live_wgc_geometry(native, native, measured_wgc_frame(), 96 * 86 * 4, 96, 86)
            .unwrap();
    assert_eq!(resolved.source_rect, native.visible_bounds);
    assert_ne!(resolved.source_rect, native.bounds);
    let target = WindowsLiveTarget {
        process_id: native.process_id,
        window_handle: native.window_handle,
        stream_id: 7,
        instance: native.instance,
        route: ExactWindowCaptureRoute::Wgc,
    };
    let FrameCaptureProvenance::NativeExactWindow(proof) =
        target.provenance(native, WindowsFrameGeometry::Wgc(resolved), 9)
    else {
        panic!("native WGC provenance")
    };
    assert_eq!(proof.source_rect, native.visible_bounds);
    assert_eq!(proof.native_window_bounds, native.bounds);
    let measured = proof.wgc_geometry.unwrap();
    assert_eq!(measured.content_size, [96, 86]);
    assert_eq!(measured.row_pitch_bytes, 400);
    assert_eq!(measured.bgra_byte_len, 96 * 86 * 4);
}

#[rstest]
fn live_wgc_shared_geometry_rejects_drift_ambiguity_and_unproved_raw_shape() {
    let before = evidence();
    for mutation in 0..8 {
        let mut after = before;
        let mut frame = measured_wgc_frame();
        let mut length = 96 * 86 * 4;
        let mut width = 96;
        match mutation {
            0 => after.bounds[0] += 1,
            1 => after.visible_bounds[0] += 1,
            2 => after.dpi += 1,
            3 => frame.item_size_after[0] += 1,
            4 => frame.texture_size[1] += 1,
            5 => frame.row_pitch_bytes = 380,
            6 => length -= 1,
            7 => width += 1,
            _ => unreachable!(),
        }
        assert!(
            resolve_live_wgc_geometry(before, after, frame, length, width, 86).is_err(),
            "mutation {mutation}"
        );
    }
    let mut ambiguous = before;
    ambiguous.bounds[2] = 96;
    ambiguous.bounds[3] = 86;
    assert!(
        resolve_live_wgc_geometry(
            ambiguous,
            ambiguous,
            measured_wgc_frame(),
            96 * 86 * 4,
            96,
            86
        )
        .is_err()
    );
}

#[rstest]
fn raw_frame_admission_rejects_length_crop_and_dimension_mismatch() {
    assert!(validate_exact_bgra_dimensions(96 * 86 * 4, 96, 86, [-98, 21, 96, 86]).is_ok());
    for (length, width, height, rect) in [
        (3, 1, 1, [0, 0, 1, 1]),
        (5, 1, 1, [0, 0, 1, 1]),
        (4, 1, 1, [0, 0, 2, 1]),
        (0, 0, 0, [0, 0, 0, 0]),
        (4, u32::MAX, u32::MAX, [0, 0, 1, 1]),
    ] {
        assert!(validate_exact_bgra_dimensions(length, width, height, rect).is_err());
    }
}

#[rstest]
fn visible_provenance_retains_crop_and_no_wgc_timestamps() {
    let evidence = evidence();
    let target = WindowsLiveTarget {
        process_id: evidence.process_id,
        window_handle: evidence.window_handle,
        stream_id: 7,
        instance: evidence.instance,
        route: ExactWindowCaptureRoute::VerifiedVisible,
    };
    let FrameCaptureProvenance::NativeExactWindow(proof) =
        target.provenance(evidence, WindowsFrameGeometry::VerifiedVisible, 9)
    else {
        panic!("native proof");
    };
    assert_eq!(proof.source_rect, evidence.visible_bounds);
    assert!(proof.wgc_geometry.is_none());
    assert_ne!(proof.source_rect, proof.native_window_bounds);
    assert_eq!(proof.stream_id, 7);
    assert_eq!(
        proof.native_instance.window_thread_id,
        evidence.instance.window_thread_id
    );
    let timing =
        FrameCaptureMeasurement::unavailable("verified_visible_has_no_compositor_or_split_timing");
    assert!(timing.source_wait.is_none() && timing.gpu_copy_map.is_none());
    assert_eq!(timing.compositor.as_json()["status"], "unavailable");
}

#[rstest]
fn frame_pacer_absorbs_minor_jitter_without_cumulative_drift() {
    let start = Instant::now();
    let interval = Duration::from_millis(33);
    let mut pacer = FramePacer::new(interval, start);

    pacer.published(start, None);
    assert_eq!(
        pacer.remaining(start + Duration::from_millis(10)),
        Duration::from_millis(23)
    );
    // Frame 2 wakes 2ms late (35ms) and takes 10ms (finishes at 45ms).
    // Fixed deadline at 66ms absorbs the 2ms wake jitter (waits 21ms instead of 23ms).
    pacer.published(start + Duration::from_millis(35), None);
    assert_eq!(
        pacer.remaining(start + Duration::from_millis(45)),
        Duration::from_millis(21)
    );
    // Frame 3 finishes 5ms past its 99ms deadline.
    pacer.published(start + Duration::from_millis(66), None);
    assert_eq!(
        pacer.remaining(start + Duration::from_millis(104)),
        Duration::ZERO
    );
    // Frame 4 finishes quickly at 112ms -> waits 20ms until 132ms.
    pacer.published(start + Duration::from_millis(104), None);
    assert_eq!(
        pacer.remaining(start + Duration::from_millis(112)),
        Duration::from_millis(20)
    );
}

#[rstest]
fn frame_pacer_resets_deadline_when_fallen_behind_by_more_than_one_interval() {
    let start = Instant::now();
    let interval = Duration::from_millis(33);
    let mut pacer = FramePacer::new(interval, start);

    pacer.published(start, None);
    // A slow capture or a late wake can both miss several slots.
    let stalled_at = start + Duration::from_millis(120);
    assert_eq!(pacer.remaining(stalled_at), Duration::ZERO);
    pacer.published(stalled_at, None);
    // Next frame 10ms later should wait 23ms (deadline reset to 120 + 33 = 153ms),
    // not zero (which would happen if it tried to burst-catch-up missed ticks).
    assert_eq!(
        pacer.remaining(stalled_at + Duration::from_millis(10)),
        Duration::from_millis(23)
    );
}

#[rstest]
fn control_wakes_and_cooperative_yields_do_not_consume_capture_slots() {
    let start = Instant::now();
    let interval = frame_interval(30);
    let mut pacer = FramePacer::new(interval, start);
    assert_eq!(pacer.remaining(start), Duration::ZERO);
    pacer.published(start, None);
    for elapsed in [5, 12, 29, 34, 38].map(Duration::from_millis) {
        assert_eq!(
            pacer.remaining(start + elapsed),
            interval.saturating_sub(elapsed)
        );
    }
    let late_start = start + Duration::from_millis(38);
    pacer.published(late_start, None);
    assert_eq!(
        late_start + pacer.remaining(late_start),
        start + interval * 2
    );
}

#[rstest]
fn sustained_overload_never_adds_sleep_and_recovery_starts_immediately() {
    let interval = frame_interval(30);
    let mut now = Instant::now();
    let mut pacer = FramePacer::new(interval, now);
    for cost in [85, 64, 120, 38, 42].map(Duration::from_millis) {
        pacer.published(now, None);
        now += cost;
        assert_eq!(pacer.remaining(now), Duration::ZERO);
    }
    pacer.reset(now);
    assert_eq!(pacer.remaining(now), Duration::ZERO);
    pacer.published(now, None);
    assert_eq!(pacer.remaining(now), interval);
}

#[rstest]
fn wgc_slow_frame_recovery_skips_one_slot_and_keeps_the_fraction() {
    let start = Instant::now();
    let interval = frame_interval(30);
    let mut pacer = FramePacer::new(interval, start);
    // Replay perfGZ samples 128..=131 with fixed pipeline costs (us)
    // and compositor-to-publication ages (100 ns). Omit scheduler jitter.
    let mut now = start;
    for (cost_us, age_ticks) in [
        (82_063, 3_921),
        (31_046, 3_756),
        (28_252, 1_118),
        (13_574, 1_877),
    ] {
        assert_eq!(pacer.remaining(now), Duration::ZERO);
        let published = now + Duration::from_micros(cost_us);
        let source = published - Duration::from_nanos(age_ticks * 100);
        pacer.published(now, Some(source));
        now = published;
    }
    // One skipped slot, with the original post-source delay preserved.
    let due = start + interval * 5 + Duration::from_nanos(392_100);
    assert_eq!(now + pacer.remaining(now), due);
    pacer.published(due, Some(due));
    assert_eq!(pacer.remaining(due), interval);
}

#[rstest]
#[case(89, 89, 15)] // At most half an interval, even near the next slot.
#[case(70, 80, 20)] // The extra 10 ms after the source earn no credit.
#[case(59, 80, 30)] // A late wake alone cannot accelerate capture.
#[case(89, 90, 30)] // Two missed slots rebase immediately.
#[case(2_000, 2_000, 30)]
fn wgc_recovery_is_bounded_by_source_time_and_expires_after_silence(
    #[case] source_ms: u64,
    #[case] resumed_ms: u64,
    #[case] expected_ms: u64,
) {
    let start = Instant::now();
    let mut pacer = FramePacer::new(Duration::from_millis(30), start);
    let resumed = start + Duration::from_millis(resumed_ms);
    pacer.published(start, Some(start + Duration::from_millis(source_ms)));
    pacer.published(resumed, Some(resumed));
    assert_eq!(pacer.remaining(resumed), Duration::from_millis(expected_ms));
}

#[rstest]
fn visible_capture_never_inherits_a_wgc_overrun() {
    let start = Instant::now();
    let interval = Duration::from_millis(30);
    let mut pacer = FramePacer::new(interval, start);
    let resumed = start + Duration::from_millis(80);
    pacer.published(start, Some(resumed));
    pacer.published(resumed, None);
    assert_eq!(pacer.remaining(resumed), interval);
}

#[cfg(windows)]
mod window_probe_tests {
    use super::*;
    use super::window_probe::WindowProbe;

    #[rstest]
    fn failed_desktop_probe_drains_the_same_reply() {
        let mut generation = 0;
        let mut probe = WindowProbe::spawn(move || {
            generation += 1;
            let mut proof = super::super::tests::evidence();
            proof.instance.process_creation_time_100ns = generation;
            Ok(proof)
        })
        .unwrap();
        let rejected = probe.read(|| {
            Err(ComputerUseError::new(
                ComputerUseErrorCode::InteractiveDesktopUnavailable,
                "desktop changed",
            ))
        });
        assert_eq!(
            rejected.unwrap_err().code,
            ComputerUseErrorCode::InteractiveDesktopUnavailable
        );
        for generation in 2..=5 {
            assert_eq!(
                probe
                    .read(|| Ok(()))
                    .unwrap()
                    .instance
                    .process_creation_time_100ns,
                generation
            );
        }
    }

    #[rstest]
    fn expired_native_query_cannot_authorize_another_frame() {
        let mut probe = WindowProbe::spawn(|| Ok(super::super::tests::evidence())).unwrap();
        let error = probe.read_until(|| Ok(()), Instant::now()).unwrap_err();
        assert_eq!(error.code, ComputerUseErrorCode::CaptureFailed);
        assert!(probe.stopped());
        assert!(
            probe
                .read(|| panic!("a retired probe cannot start another check"))
                .is_err()
        );
    }

    #[rstest]
    fn stalled_native_query_releases_the_owner_without_waiting_for_a_late_result() {
        let (release, pending) = mpsc::channel();
        let mut probe = WindowProbe::spawn(move || {
            let _ = pending.recv_timeout(Duration::from_secs(2));
            Ok(super::super::tests::evidence())
        })
        .unwrap();
        let result = probe.read_until(|| Ok(()), Instant::now() + Duration::from_millis(10));
        let _ = release.send(());
        assert_eq!(
            result.unwrap_err().code,
            ComputerUseErrorCode::CaptureFailed
        );
        assert!(probe.stopped());
    }

    #[rstest]
    fn failed_native_query_never_reuses_previous_success() {
        let mut first = true;
        let mut probe = WindowProbe::spawn(move || {
            if std::mem::take(&mut first) {
                Ok(super::super::tests::evidence())
            } else {
                Err(ComputerUseError::new(
                    ComputerUseErrorCode::InvalidTarget,
                    "reused HWND",
                ))
            }
        })
        .unwrap();
        assert!(probe.read(|| Ok(())).is_ok());
        assert_eq!(
            probe.read(|| Ok(())).unwrap_err().code,
            ComputerUseErrorCode::InvalidTarget
        );
    }
}
}

