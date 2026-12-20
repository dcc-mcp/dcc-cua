use std::sync::mpsc::{Receiver, RecvTimeoutError, sync_channel};

use rstest::rstest;

use super::WgcCompositorTimingUnavailable::{
    CalibrationBracketTooWide, PerformanceCounterUnavailable, TimestampAfterPublish,
};

fn await_arrival<T>(
    arrivals: &Receiver<Option<i64>>,
    timeout: Duration,
    mut service: impl FnMut(Wake) -> Option<T>,
    mut yield_requested: impl FnMut() -> bool,
) -> Result<Option<T>, WgcCaptureError> {
    let started = Instant::now();
    let mut wake = Wake::Initial;
    let mut backoff = ArrivalBackoff::default();
    loop {
        if yield_requested() {
            return Ok(None);
        }
        if let Some(frame) = service(wake) {
            return Ok(Some(frame));
        }
        let remaining = timeout.saturating_sub(started.elapsed());
        if remaining.is_zero() {
            return Err(frame_timeout(timeout));
        }
        wake = match arrivals.recv_timeout(remaining.min(backoff.interval())) {
            Ok(qpc) => Wake::Notified(qpc),
            Err(RecvTimeoutError::Timeout) if backoff.on_timeout() => Wake::Probe,
            Err(RecvTimeoutError::Timeout) => Wake::Control,
            Err(RecvTimeoutError::Disconnected) => {
                return Err(invalid_target("WGC frame arrival subscription closed"));
            }
        };
    }
}

#[rstest]
#[case(Some(20_000), 1, 2, None)]
#[case(Some(20_000), 3, 3, Some(CalibrationBracketTooWide))]
#[case(None, 0, 1, Some(PerformanceCounterUnavailable))]
#[case(Some(9_999), 0, 3, Some(TimestampAfterPublish))]
fn calibration_retries_only_wide_brackets_and_uses_the_accepted_sample(
    #[case] qpc: Option<i64>,
    #[case] wide_samples: usize,
    #[case] expected_samples: usize,
    #[case] expected_error: Option<WgcCompositorTimingUnavailable>,
) {
    let now = Instant::now();
    let mut count = 0;
    let measurement = WgcFrameMeasurement::new(
        Duration::ZERO,
        Duration::ZERO,
        Duration::ZERO,
        Duration::ZERO,
        Some(10_000),
    );
    let result = measurement.at_publish_with_sample(|| {
        count += 1;
        let before = now + Duration::from_millis(count as u64 * 10);
        (
            before,
            qpc,
            before + Duration::from_millis(if count <= wide_samples { 3 } else { 1 }),
        )
    });
    assert_eq!(count, expected_samples);
    assert_eq!(result.capture_clock.err(), expected_error);
    assert_eq!(result.compositor_system_relative_time_100ns, Some(10_000));
    assert_eq!(result.published_qpc_100ns, qpc);
    if let Ok(clock) = result.capture_clock {
        assert_eq!(clock.published_at, now + Duration::from_millis(21));
        assert_eq!(clock.captured_at, now + Duration::from_micros(19_500));
        assert_eq!(clock.calibration_bracket, Duration::from_millis(1));
    }
}

use super::*;

#[rstest]
fn compositor_clock_retains_source_age_through_delayed_publication() {
    let before = Instant::now();
    let after = before + Duration::from_micros(100);
    let timing = compositor_timing_from_100ns(Some(10_000_000), Some(17_500_000));
    let clock = map_compositor_clock(timing, Some(17_500_000), before, after).unwrap();
    assert_eq!(
        clock.captured_at,
        before + Duration::from_micros(50) - Duration::from_millis(750)
    );
    assert_eq!(clock.published_at, after);
    assert_eq!(clock.calibration_bracket, Duration::from_micros(100));
    assert_eq!(clock.published_qpc_100ns, 17_500_000);
}

#[rstest]
#[case(
    None,
    Some(20_000),
    WgcCompositorTimingUnavailable::FrameTimestampUnavailable
)]
#[case(
    Some(10_000),
    None,
    WgcCompositorTimingUnavailable::PerformanceCounterUnavailable
)]
#[case(
    Some(-1),
    Some(20_000),
    WgcCompositorTimingUnavailable::FrameTimestampUnavailable
)]
#[case(
    Some(30_000),
    Some(20_000),
    WgcCompositorTimingUnavailable::TimestampAfterPublish
)]
fn invalid_compositor_clock_never_substitutes_publication_time(
    #[case] source: Option<i64>,
    #[case] published: Option<i64>,
    #[case] reason: WgcCompositorTimingUnavailable,
) {
    let now = Instant::now();
    assert_eq!(
        map_compositor_clock(
            compositor_timing_from_100ns(source, published),
            published,
            now,
            now
        ),
        Err(reason)
    );
}

#[rstest]
#[case(2, true)]
#[case(3, false)]
fn compositor_clock_calibration_has_a_bounded_uncertainty(
    #[case] bracket_ms: u64,
    #[case] admitted: bool,
) {
    let now = Instant::now();
    let timing = compositor_timing_from_100ns(Some(10_000), Some(20_000));
    let result = map_compositor_clock(
        timing,
        Some(20_000),
        now,
        now + Duration::from_millis(bracket_ms),
    );
    assert_eq!(result.is_ok(), admitted);
    if !admitted {
        assert_eq!(
            result.unwrap_err(),
            WgcCompositorTimingUnavailable::CalibrationBracketTooWide
        );
    }
}

#[rstest]
fn native_wgc_geometry_failure_is_distinct_from_backend_unavailability() {
    for reason in [
        WgcGeometryError::FrameMetadataUnavailable,
        WgcGeometryError::InvalidFrameSize,
        WgcGeometryError::FrameSizeChanged,
        WgcGeometryError::RawShapeMismatch,
    ] {
        assert_eq!(geometry_error(reason).geometry_failure(), Some(reason));
    }
    assert_eq!(
        capture_error("backend", "unavailable").geometry_failure(),
        None
    );
    assert_eq!(
        invalid_target("backend frame unavailable").geometry_failure(),
        None
    );
}

#[rstest]
fn actual_item_size_is_bounded_before_pool_allocation_or_recreation() {
    assert_eq!(
        actual_size(SizeInt32 {
            Width: 646,
            Height: 495
        })
        .unwrap(),
        [646, 495]
    );
    for (width, height) in [(0, 1), (-1, 1), (1, 0), (i32::MAX, i32::MAX), (8193, 8192)] {
        assert_eq!(
            actual_size(SizeInt32 {
                Width: width,
                Height: height
            })
            .unwrap_err()
            .geometry_failure(),
            Some(WgcGeometryError::InvalidFrameSize)
        );
    }
}

#[rstest]
fn quiet_source_services_control_before_the_next_frame() {
    use std::cell::Cell;

    let frame_waiting = Cell::new(false);
    let serviced = Cell::new(false);
    let deadline = Instant::now() + Duration::from_secs(3);
    let mut service = |limit| {
        assert_eq!(limit, deadline);
        assert!(frame_waiting.get());
        serviced.set(true);
    };
    let mut wait = FrameWait {
        deadline,
        service: Some(&mut service),
    };
    let frame = wait.poll(
        || {
            if !frame_waiting.replace(true) {
                return None;
            }
            assert!(serviced.get(), "control was starved behind the next frame");
            Some(42)
        },
        std::thread::sleep,
    );
    assert_eq!(frame, Some(42));
}

#[rstest]
fn frames_arriving_during_owner_validation_replace_the_buffered_frame() {
    use std::cell::Cell;

    let arrivals = Cell::new(Some(41));
    let serviced = Cell::new(0);
    let mut service = |_| {
        let count = serviced.get() + 1;
        serviced.set(count);
        if count <= 2 {
            assert_eq!(arrivals.replace(Some(41 + count)), None);
        }
    };
    let mut wait = FrameWait {
        deadline: Instant::now() + Duration::from_secs(3),
        service: Some(&mut service),
    };
    assert_eq!(wait.latest_frame(|| arrivals.take()), Some(43));
    assert_eq!(serviced.get(), 3);
}

#[rstest]
fn validation_consuming_the_remaining_budget_discards_the_buffered_frame() {
    let deadline = Instant::now() + Duration::from_millis(30);
    let mut service = |limit| {
        assert_eq!(limit, deadline);
        std::thread::sleep(deadline.saturating_duration_since(Instant::now()));
    };
    let mut wait = FrameWait {
        deadline,
        service: Some(&mut service),
    };
    let mut frames = [41, 42].into_iter();
    assert_eq!(wait.latest_frame(|| frames.next()), None);
    assert_eq!(frames.next(), Some(42));
    wait.map_staging(
        |_| panic!("expired source wait cannot start GPU work"),
        || panic!("no copy to submit"),
        None,
    )
    .unwrap_err();
}

#[rstest]
fn gpu_retry_probes_after_flush_then_backs_off_within_the_frame_budget() {
    let budget = Duration::from_secs(3);
    assert_eq!(gpu_retry_delay(0, budget), Duration::ZERO);
    assert_eq!(gpu_retry_delay(1, budget), Duration::from_millis(1));
    assert_eq!(gpu_retry_delay(2, budget), Duration::from_millis(2));
    assert_eq!(gpu_retry_delay(u32::MAX, budget), Duration::from_millis(2));
    let tail = Duration::from_micros(300);
    assert_eq!(gpu_retry_delay(3, tail), tail);
    assert_eq!(gpu_retry_delay(3, Duration::ZERO), Duration::ZERO);
}

#[rstest]
fn busy_gpu_services_control_without_mapping_or_flushing_twice() {
    use std::cell::Cell;
    use windows::Win32::Graphics::Direct3D11::D3D11_MAP_FLAG_DO_NOT_WAIT;
    use windows::Win32::Graphics::Dxgi::DXGI_ERROR_WAS_STILL_DRAWING;

    let owner = std::thread::current().id();
    let flushes = Cell::new(0);
    let serviced = Cell::new(0);
    let deadline = Instant::now() + Duration::from_secs(3);
    let mut service = |limit| {
        assert_eq!(limit, deadline);
        assert_eq!(std::thread::current().id(), owner);
        assert_eq!(flushes.get(), 1);
        serviced.set(serviced.get() + 1);
    };
    let mut wait = FrameWait {
        deadline,
        service: Some(&mut service),
    };
    let mut attempts = 0;
    wait.map_staging(
        |flags| {
            assert_eq!(flags, D3D11_MAP_FLAG_DO_NOT_WAIT.0 as u32);
            assert_eq!(serviced.get(), attempts);
            attempts += 1;
            if attempts <= 2 {
                Err(windows::core::Error::from_hresult(
                    DXGI_ERROR_WAS_STILL_DRAWING,
                ))
            } else {
                Ok(())
            }
        },
        || flushes.set(flushes.get() + 1),
        None,
    )
    .unwrap();
    assert_eq!((attempts, serviced.get(), flushes.get()), (3, 2, 1));
}

#[rstest]
fn expired_wait_never_renews_its_budget_or_admits_another_frame() {
    let mut service = |_| panic!("expired wait cannot start more work");
    let mut wait = FrameWait {
        deadline: Instant::now(),
        service: Some(&mut service),
    };
    assert_eq!(wait.poll(|| Some(42), std::thread::sleep), None);
}

#[rstest]
fn permanent_gpu_errors_are_not_retried_as_busy() {
    let mut service = |_| panic!("no control pump on device failure");
    let mut wait = FrameWait {
        deadline: Instant::now() + Duration::from_secs(3),
        service: Some(&mut service),
    };
    let error = wait.map_staging(
        |_| {
            Err(windows::core::Error::from_hresult(
                windows::Win32::Foundation::E_FAIL,
            ))
        },
        || panic!("no flush on device failure"),
        None,
    );
    assert!(error.is_err());
}

#[rstest]
fn one_shot_readback_retains_its_original_map_flags() {
    let mut wait = FrameWait {
        deadline: Instant::now() + Duration::from_secs(3),
        service: None,
    };
    wait.map_staging(
        |flags| {
            assert_eq!(flags, 0);
            Ok(())
        },
        || panic!("one-shot readback needs no explicit flush"),
        None,
    )
    .unwrap();
}

#[rstest]
fn d3d11_device_creation_prefers_hardware_and_falls_back_to_warp() {
    let mut attempts = Vec::new();
    let (device, software) = create_d3d11_device_with_fallback(|driver| {
        attempts.push(driver);
        Ok::<_, &str>("hw-device")
    })
    .unwrap();
    assert_eq!(device, "hw-device");
    assert!(!software);
    assert_eq!(attempts, vec![D3D_DRIVER_TYPE_HARDWARE]);

    attempts.clear();
    let (device, software) = create_d3d11_device_with_fallback(|driver| {
        attempts.push(driver);
        if driver == D3D_DRIVER_TYPE_HARDWARE {
            Err("no gpu")
        } else {
            Ok("warp-device")
        }
    })
    .unwrap();
    assert_eq!(device, "warp-device");
    assert!(software);
    assert_eq!(
        attempts,
        vec![D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_WARP]
    );

    attempts.clear();
    let err = create_d3d11_device_with_fallback::<&str, _>(|driver| {
        attempts.push(driver);
        if driver == D3D_DRIVER_TYPE_HARDWARE {
            Err("hw-fail")
        } else {
            Err("warp-fail")
        }
    })
    .unwrap_err();
    assert_eq!(err, ("hw-fail", "warp-fail"));
    assert_eq!(
        attempts,
        vec![D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_WARP]
    );
}

#[rstest]
fn high_resolution_timer_guard_acquires_and_releases_cleanly() {
    let guard = HighResolutionTimerGuard::acquire();
    assert!(guard.is_active());
    drop(guard);
}

#[rstest]
fn bounded_reprobe_handles_delayed_callbacks_and_backs_off_on_silence() {
    let mut waits = ArrivalBackoff::default();
    for (ms, probe) in [
        (4, true),
        (8, true),
        (16, true),
        (16, true),
        (16, true),
        (16, true),
        (16, true),
        (16, true),
        (25, false),
        (25, false),
        (25, false),
        (25, true),
    ] {
        assert_eq!(waits.interval(), Duration::from_millis(ms));
        assert_eq!(waits.on_timeout(), probe);
    }
    assert_eq!((0..400).filter(|_| waits.on_timeout()).count(), 100);

    // A real frame becomes available without its subscription callback.
    let (_tx, rx) = sync_channel(1);
    let mut probes = 0;
    let found = await_arrival(
        &rx,
        Duration::from_secs(2),
        |wake| {
            if wake == Wake::Probe {
                probes += 1;
            }
            (probes == 2).then_some(17)
        },
        || false,
    )
    .unwrap();
    assert_eq!(found, Some(17));
}

#[rstest]
fn arrival_reprobe_never_turns_a_wake_or_cancellation_into_a_frame() {
    let (tx, rx) = sync_channel(1);
    tx.send(Some(77)).unwrap();
    let cancel = std::cell::Cell::new(false);
    let frame = await_arrival(
        &rx,
        Duration::from_secs(1),
        |_| {
            cancel.set(true);
            None::<u32>
        },
        || cancel.get(),
    )
    .unwrap();
    assert_eq!(frame, None);
    drop(tx);
    assert!(await_arrival(&rx, Duration::from_millis(50), |_| None::<u32>, || false).is_err());
}

#[rstest]
fn live_readback_reuses_only_exclusive_slots_and_skips_padding() {
    let mut pool = SharedSlots::default();
    let mut capture = |value: u8| {
        let mut data = [
            value, value, value, value, 255, 255, 255, 255, value, value, value, value,
        ];
        let mapped = D3D11_MAPPED_SUBRESOURCE {
            pData: data.as_mut_ptr().cast(),
            RowPitch: 8,
            DepthPitch: 0,
        };
        // SAFETY: the two rows have four initialized pixel bytes each at stride 8.
        let rows = unsafe { MappedBgra::new(&mapped, 4, 2) }.unwrap();
        Arc::<[u8]>::copy_rows(&rows, &mut pool)
    };
    let first = capture(7);
    let other = capture(8);
    let staged = other.as_ptr();
    assert_ne!(first.as_ptr(), staged);
    drop(other);
    let next = capture(9);
    assert_eq!(next.as_ptr(), staged);
    let held = [capture(10), capture(11), capture(12), capture(13)];
    assert_eq!(first.as_ref(), &[7; 8]);
    assert_eq!(next.as_ref(), &[9; 8]);
    for (i, frame) in held.iter().enumerate() {
        assert_eq!(frame.as_ref(), &[10 + i as u8; 8]);
    }
}

#[rstest]
fn notification_timestamp_is_a_hint_and_cannot_supply_pixels() {
    let (tx, rx) = sync_channel(1);
    tx.send(Some(155)).unwrap();
    assert!(tx.try_send(Some(156)).is_err());
    let mut probes = 0;
    let result = await_arrival(
        &rx,
        Duration::from_secs(1),
        |wake| {
            probes += 1;
            match wake {
                Wake::Initial => None,
                Wake::Notified(Some(t)) => {
                    assert_eq!(t, 155);
                    None
                }
                Wake::Probe => Some(17),
                _ => panic!("unexpected wake"),
            }
        },
        || false,
    )
    .unwrap();
    assert_eq!(result, Some(17));
    assert_eq!(probes, 3);
}
