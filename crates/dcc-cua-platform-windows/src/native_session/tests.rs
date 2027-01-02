use super::*;
use rstest::rstest;

#[rstest]
fn resolve_point_handles_all_coordinate_spaces() {
    let bounds = [100, 200, 1000, 500];
    assert_eq!(
        resolve_point(50, 25, CoordinateSpace::Window, bounds).unwrap(),
        (150, 225)
    );
    assert_eq!(
        resolve_point(500, 500, CoordinateSpace::Normalized1000, bounds).unwrap(),
        (600, 450)
    );
    assert_eq!(
        resolve_point(142, 284, CoordinateSpace::Screen, bounds).unwrap(),
        (142, 284)
    );
    // Out-of-bounds and overflow inputs must fail closed.
    assert!(resolve_point(-1, 10, CoordinateSpace::Window, bounds).is_err());
    assert!(resolve_point(1000, 10, CoordinateSpace::Window, bounds).is_err());
    assert!(resolve_point(i32::MAX, 10, CoordinateSpace::Window, bounds).is_err());
    assert!(resolve_point(42, 84, CoordinateSpace::Screen, bounds).is_err());
    assert!(resolve_point(1000, 500, CoordinateSpace::Normalized1000, bounds).is_err());
}

#[rstest]
fn list_visible_windows_returns_fast_without_panicking() {
    let started = Instant::now();
    let wins = list_visible_windows(None, None);
    assert!(started.elapsed() < Duration::from_secs(2));
    // On a live desktop there are usually windows; at minimum bounds must be valid.
    for w in wins {
        assert_ne!(w.pid, 0);
        assert_ne!(w.window_id, 0);
    }
}

#[rstest]
fn crop_bgra_to_bounds_aligns_print_window_pixels_to_dwm_frame() {
    // Win32 rect [60, 80, 10, 6] vs DWM extended frame [62, 81, 6, 4]
    let src_w = 10u32;
    let src_h = 6u32;
    let mut src = vec![0u8; (src_w * src_h * 4) as usize];
    for y in 0..src_h {
        for x in 0..src_w {
            let idx = ((y * src_w + x) * 4) as usize;
            src[idx] = x as u8;
            src[idx + 1] = y as u8;
            src[idx + 2] = 0xAA;
            src[idx + 3] = 0xFF;
        }
    }
    let (cropped, w, h, bounds) =
        crop_bgra_to_bounds(&src, src_w, src_h, [60, 80, 10, 6], [62, 81, 6, 4]).unwrap();
    assert_eq!((w, h, bounds), (6, 4, [62, 81, 6, 4]));
    assert_eq!(cropped.len(), (6 * 4 * 4) as usize);
    // Top-left cropped pixel must come from (x=2, y=1) of the source bitmap.
    assert_eq!(&cropped[0..4], &[2, 1, 0xAA, 0xFF]);
    // Bottom-right cropped pixel must come from (x=7, y=4) of the source bitmap.
    let last = cropped.len() - 4;
    assert_eq!(&cropped[last..last + 4], &[7, 4, 0xAA, 0xFF]);
    // Disjoint bounds must return None.
    assert!(crop_bgra_to_bounds(&src, src_w, src_h, [60, 80, 10, 6], [500, 500, 4, 4]).is_none());
}

#[rstest]
fn streaming_native_actions_roundtrip_serde() {
    let actions = vec![
        NativeAction::PointerDown {
            x: 320,
            y: 240,
            space: CoordinateSpace::Window,
            button: Some(WindowsPointerButton::Left),
            pacing: Some(PointerPacing::Fast),
        },
        NativeAction::PointerMoveRaw {
            x: 410,
            y: 265,
            space: CoordinateSpace::Window,
        },
        NativeAction::PointerUp {
            button: Some(WindowsPointerButton::Left),
        },
        NativeAction::KeyDown {
            key: "Space".to_owned(),
        },
        NativeAction::KeyUp {
            key: "Space".to_owned(),
        },
        NativeAction::ReleaseAllHeld,
    ];
    for action in actions {
        let json = serde_json::to_string(&action).expect("serialize streaming NativeAction");
        let parsed: NativeAction =
            serde_json::from_str(&json).expect("deserialize streaming NativeAction");
        assert_eq!(serde_json::to_string(&parsed).unwrap(), json);
    }
}

#[rstest]
#[case(PointerPacing::Instant, 2, 6)]
#[case(PointerPacing::Fast, 0, 12)]
#[case(PointerPacing::Balanced, 0, 24)]
#[case(PointerPacing::Deliberate, 0, 40)]
fn click_pacing_timings_prevent_zero_ms_instant_click_drops(
    #[case] pacing: PointerPacing,
    #[case] expected_settle: u64,
    #[case] expected_hold: u64,
) {
    let settle = click_post_move_settle_ms(pacing);
    let hold = click_button_hold_ms(pacing);
    assert_eq!(settle, expected_settle);
    assert_eq!(hold, expected_hold);
    assert!(hold >= 6, "mouse button hold must never be 0 ms");
    if pacing == PointerPacing::Instant {
        assert!(
            settle + hold < 15,
            "instant click total dwell must remain < 15 ms"
        );
    }
}

#[rstest]
fn pm_v2_dpi_guard_upgrades_unaware_thread_and_restores_previous_context() {
    use windows::Win32::UI::HiDpi::{
        AreDpiAwarenessContextsEqual, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
        DPI_AWARENESS_CONTEXT_UNAWARE, GetThreadDpiAwarenessContext, SetThreadDpiAwarenessContext,
    };

    // Run on a dedicated thread so process/test-runner thread DPI state is never perturbed.
    std::thread::spawn(|| {
        let original = unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_UNAWARE) };
        assert!(!original.0.is_null());
        assert!(unsafe {
            AreDpiAwarenessContextsEqual(
                GetThreadDpiAwarenessContext(),
                DPI_AWARENESS_CONTEXT_UNAWARE,
            )
            .as_bool()
        });

        {
            let guard = PmV2DpiGuard::enter();
            assert!(guard.is_active());
            assert!(guard.is_pm_v2());
            assert!(unsafe {
                AreDpiAwarenessContextsEqual(
                    GetThreadDpiAwarenessContext(),
                    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
                )
                .as_bool()
            });
        }

        assert!(unsafe {
            AreDpiAwarenessContextsEqual(
                GetThreadDpiAwarenessContext(),
                DPI_AWARENESS_CONTEXT_UNAWARE,
            )
            .as_bool()
        });
        unsafe {
            let _ = SetThreadDpiAwarenessContext(original);
        }
    })
    .join()
    .expect("DPI guard thread");
}
