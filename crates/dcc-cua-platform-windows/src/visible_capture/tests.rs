use rstest::rstest;

use super::{
    is_trusted_buddy_overlay_pid, is_trusted_buddy_process_name,
    set_connection_trusted_buddy_overlay_pid, trusted_buddy_overlay_pid_for_connection,
    with_trusted_buddy_overlay_pid,
};

#[rstest]
fn masked_readback_requires_unchanged_occlusion_even_when_initially_clear() {
    let region = [-2, 5, 1, 1];
    let readback = |regions: Vec<[i32; 4]>| {
        let bounds = [-2, 5, 2, 1];
        let mut bgra = vec![7, 8, 9, 10, 11, 12, 13, 14];
        assert!(crate::occlusion::redact_bgra(&mut bgra, bounds, &regions).unwrap());
        super::VisibleWindowCapture {
            bgra,
            width: 2,
            height: 1,
            bounds,
            redacted_regions: regions,
        }
    };
    let masked = readback(vec![region]);
    let buffer = masked.bgra.as_ptr();
    let verified = super::verify_capture_redactions(masked, &[region]).unwrap();
    assert_eq!(verified.bgra.as_ptr(), buffer);
    assert_eq!(verified.bgra, [0, 0, 0, 255, 11, 12, 13, 14]);
    assert_eq!(verified.redacted_regions, [region]);
    for (before, after) in [
        (vec![], vec![region]),
        (vec![region], vec![]),
        (vec![region], vec![[-1, 5, 1, 1]]),
    ] {
        let error = super::verify_capture_redactions(readback(before), &after).unwrap_err();
        assert_eq!(
            error.diagnostic.reason,
            super::VisibleWindowCaptureReason::RootOverlap
        );
    }
}

#[rstest]
fn trusted_buddy_process_names_require_exact_executable_match() {
    let trusted =
        |path: &str| is_trusted_buddy_process_name(&path.encode_utf16().collect::<Vec<_>>());
    assert!(trusted(r"C:\Users\demo\.dcc-mcp\bin\dcc-buddy-daemon.exe"));
    assert!(trusted(r"C:\Program Files\DCC Buddy\DCC-BUDDY.EXE"));
    assert!(trusted("C:/工具/Agent-Buddy-Daemon.exe"));
    assert!(trusted("dcc-mcp-desktop.exe"));
    assert!(!trusted(r"C:\Windows\System32\notepad.exe"));
    assert!(!trusted("dcc-buddy-daemon-spoof.exe"));
    assert!(!trusted("dcc-buddy.exe\0"));
    // U+0164 has the same low byte as ASCII 'd'.
    assert!(!trusted("\u{0164}cc-buddy.exe"));
}

#[rstest]
fn trusted_buddy_overlay_pid_is_scoped_per_connection_and_request() {
    set_connection_trusted_buddy_overlay_pid("conn-a", Some(4242));
    set_connection_trusted_buddy_overlay_pid("conn-b", Some(4242));
    assert_eq!(
        trusted_buddy_overlay_pid_for_connection("conn-a"),
        Some(4242)
    );
    assert_eq!(
        trusted_buddy_overlay_pid_for_connection("conn-b"),
        Some(4242)
    );

    // Without an active request scope, no overlay PID is exempted.
    assert!(!is_trusted_buddy_overlay_pid(4242));

    // Disconnecting conn-b must not clear conn-a's verified binding.
    set_connection_trusted_buddy_overlay_pid("conn-b", None);
    assert_eq!(trusted_buddy_overlay_pid_for_connection("conn-b"), None);
    assert_eq!(
        trusted_buddy_overlay_pid_for_connection("conn-a"),
        Some(4242)
    );

    // Inside conn-a's request scope, PID 4242 is trusted; inside conn-b's
    // unverified/disconnected scope, the same PID 4242 is NOT trusted.
    with_trusted_buddy_overlay_pid(trusted_buddy_overlay_pid_for_connection("conn-a"), || {
        assert!(is_trusted_buddy_overlay_pid(4242));
    });
    with_trusted_buddy_overlay_pid(trusted_buddy_overlay_pid_for_connection("conn-b"), || {
        assert!(!is_trusted_buddy_overlay_pid(4242));
    });

    // Zero PID is rejected.
    set_connection_trusted_buddy_overlay_pid("conn-a", Some(0));
    assert_eq!(trusted_buddy_overlay_pid_for_connection("conn-a"), None);
}

#[rstest]
fn occlusion_regions_excluding_preserves_higher_included_popups() {
    use super::occlusion_regions_excluding;

    let target = 100_u64;
    let popup = 201_u64;
    let foreign = 301_u64;
    let target_bounds = [0, 0, 100, 100];

    // Z-order: popup P -> foreign F -> target T (P completely covers F).
    // F sits below P, so P must NOT be blackened by F.
    let covered_roots = [
        (popup, [10, 10, 50, 50], true),
        (foreign, [10, 10, 50, 50], true),
        (target, target_bounds, true),
    ];
    let regions = occlusion_regions_excluding(
        target,
        target_bounds,
        target_bounds,
        &covered_roots,
        &[popup],
    )
    .unwrap();
    assert!(regions.is_empty());

    // Z-order: popup P -> wider foreign F -> target T.
    // Only the non-popup right half of F is redacted.
    let partial_roots = [
        (popup, [10, 10, 30, 50], true),
        (foreign, [10, 10, 60, 50], true),
        (target, target_bounds, true),
    ];
    let regions = occlusion_regions_excluding(
        target,
        target_bounds,
        target_bounds,
        &partial_roots,
        &[popup],
    )
    .unwrap();
    assert_eq!(regions, vec![[40, 10, 30, 50]]);

    // Z-order: foreign F -> popup P -> target T.
    // Foreign sits ABOVE P, so F still redacts P.
    let above_roots = [
        (foreign, [10, 10, 50, 50], true),
        (popup, [10, 10, 50, 50], true),
        (target, target_bounds, true),
    ];
    let regions =
        occlusion_regions_excluding(target, target_bounds, target_bounds, &above_roots, &[popup])
            .unwrap();
    assert_eq!(regions, vec![[10, 10, 50, 50]]);
}

#[rstest]
fn uncut_redactions_keep_every_clipped_root_and_reject_invalid_overlaps() {
    let target = [-10, 0, 20, 20];
    let roots = [
        (1, [-20, 2, 11, 1], true),
        (2, target, false),
        (3, [9, 19, 8, 8], true),
        (4, target, true),
    ];
    assert_eq!(
        super::root_occlusion_regions(4, target, &roots).unwrap(),
        [[-10, 2, 1, 1], [9, 19, 1, 1]]
    );
    let invalid = [(1, [1, 0, i32::MAX, 1], true), (4, target, true)];
    let error = super::root_occlusion_regions(4, target, &invalid).unwrap_err();
    assert_eq!(
        error.diagnostic.reason,
        super::VisibleWindowCaptureReason::RootBoundsInvalid
    );
}

#[rstest]
fn drag_preflight_checks_every_hit_and_stops_on_the_first_blocker() {
    let points = [(3, 2), (8, 9), (10, 15)];
    let redactions = [[-8, 4, 1, 2], [11, 12, 30, 40]];
    for denied in [None, Some(0usize), Some(1), Some(2)] {
        let mut visits = 0;
        let regions = redactions.to_vec();
        let buffer = regions.as_ptr();
        let (at, proof) = super::inspect_route(&points, regions, |point, regions| {
            assert_eq!(point, points[visits]);
            assert_eq!(regions.as_ptr(), buffer);
            assert_eq!(regions, redactions);
            let visible = Some(visits) != denied;
            visits += 1;
            Ok::<_, ()>(super::ExactWindowPointEvidence {
                visible,
                hit_process_id: None,
                hit_root_window_handle: None,
                hit_window_handle: None,
                hit_is_target_or_child: visible,
                overlap_refusal: None,
                redacted_regions: regions,
            })
        })
        .unwrap()
        .unwrap();
        assert_eq!(visits, denied.map_or(points.len(), |i| i + 1));
        assert_eq!(at, points[visits - 1]);
        assert_eq!(proof.visible, denied.is_none());
        assert_eq!(proof.redacted_regions.as_ptr(), buffer);
        assert_eq!(proof.redacted_regions, redactions);
    }
}

fn any_target_hit(bounds: [i32; 4], mut owns: impl FnMut(i32, i32) -> bool) -> bool {
    super::probe_target_hits(bounds, |x, y| {
        if owns(x, y) {
            super::DesktopHitClass::TargetOrChild
        } else {
            super::DesktopHitClass::Null
        }
    })
    .is_ok()
}

#[rstest]
fn a_visible_style_cannot_authorize_an_absent_desktop_surface() {
    assert!(!super::root_is_composited(true, || Ok(2)).unwrap());
    assert!(super::root_is_composited(true, || Err(-1)).is_err());
    assert!(!any_target_hit([-1440, 20, 1200, 800], |_, _| false));
    assert!(any_target_hit([-1440, 20, 1200, 800], |x, y| (x, y) == (-1140, 620)));
    let mut calls = 0;
    assert!(any_target_hit([0, 0, 1600, 1024], |_, _| {
        calls += 1;
        true
    }));
    assert_eq!(calls, 1);
}

#[rstest]
fn bounded_visible_capture_times_out_caps_in_flight_and_recovers() {
    use std::sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    };
    use std::time::Duration;

    static TEST_IN_FLIGHT: AtomicUsize = AtomicUsize::new(0);
    let release = Arc::new(AtomicBool::new(false));
    let worker_release = Arc::clone(&release);

    let ok = super::run_bounded_visible_capture_with_slot(
        &TEST_IN_FLIGHT,
        1,
        Duration::from_secs(2),
        || Ok(42_u32),
    )
    .expect("fast capture succeeds");
    assert_eq!(ok, 42);
    assert_eq!(TEST_IN_FLIGHT.load(Ordering::Acquire), 0);

    let timed_out = super::run_bounded_visible_capture_with_slot(
        &TEST_IN_FLIGHT,
        1,
        Duration::from_millis(50),
        move || {
            while !worker_release.load(Ordering::Acquire) {
                std::thread::sleep(Duration::from_millis(10));
            }
            Ok(7_u32)
        },
    )
    .expect_err("stalled capture must time out");
    assert_eq!(
        timed_out.diagnostic.reason,
        super::VisibleWindowCaptureReason::NativeReadFailed
    );
    assert!(timed_out.to_string().contains("timed out"));

    let saturated = super::run_bounded_visible_capture_with_slot(
        &TEST_IN_FLIGHT,
        1,
        Duration::from_millis(50),
        || Ok(9_u32),
    )
    .expect_err("saturated slot must fail fast without spawning");
    assert!(saturated.to_string().contains("still blocked"));

    release.store(true, Ordering::Release);
    let deadline = std::time::Instant::now() + Duration::from_secs(2);
    while TEST_IN_FLIGHT.load(Ordering::Acquire) != 0 {
        assert!(
            std::time::Instant::now() < deadline,
            "released worker must free its capture slot"
        );
        std::thread::sleep(Duration::from_millis(10));
    }

    let recovered = super::run_bounded_visible_capture_with_slot(
        &TEST_IN_FLIGHT,
        1,
        Duration::from_secs(2),
        || Ok(99_u32),
    )
    .expect("slot recovers after worker exit");
    assert_eq!(recovered, 99);

    let panicked = super::run_bounded_visible_capture_with_slot(
        &TEST_IN_FLIGHT,
        1,
        Duration::from_secs(2),
        || -> Result<u32, super::VisibleWindowCaptureError> { panic!("boom") },
    )
    .expect_err("panicking worker must report disconnected");
    assert!(
        panicked
            .to_string()
            .contains("terminated before returning a frame"),
        "unexpected error: {panicked}"
    );
    assert_eq!(TEST_IN_FLIGHT.load(Ordering::Acquire), 0);
}

#[rstest]
fn probe_target_hits_classifies_all_miss_categories_without_leaking_identity() {
    let mut visited = 0_u8;
    let summary = super::probe_target_hits([-1000, 100, 800, 600], |x, y| {
        let index = visited;
        visited += 1;
        match index {
            0 => {
                // First probe is always the exact center.
                assert_eq!((x, y), (-600, 400));
                super::DesktopHitClass::ForeignProcessWindow
            }
            1 | 2 => super::DesktopHitClass::SameProcessOtherWindow,
            3 => super::DesktopHitClass::OwnerUnavailable,
            _ => super::DesktopHitClass::Null,
        }
    })
    .expect_err("all 9 misses must reject");
    assert_eq!(summary.probe_points_tested, 9);
    assert_eq!(summary.target_or_child_hits, 0);
    assert_eq!(summary.foreign_process_window_hits, 1);
    assert_eq!(summary.same_process_other_window_hits, 2);
    assert_eq!(summary.owner_unavailable_hits, 1);
    assert_eq!(summary.null_hits, 5);
    assert_eq!(summary.sample_point, [-600, 400]);
    assert_eq!(
        summary.sample_hit_class,
        super::DesktopHitClass::ForeignProcessWindow
    );

    let mut short_circuit_calls = 0_u8;
    super::probe_target_hits([0, 0, 1600, 1000], |_, _| {
        short_circuit_calls += 1;
        if short_circuit_calls == 2 {
            super::DesktopHitClass::TargetOrChild
        } else {
            super::DesktopHitClass::SameProcessOtherWindow
        }
    })
    .expect("hit on second probe must succeed");
    assert_eq!(short_circuit_calls, 2);
}

#[rstest]
fn desktop_target_failure_diagnostic_is_sanitized_and_never_authorizes_input() {
    let mut diagnostic = super::VisibleWindowCaptureDiagnostic::new(
        super::VisibleWindowCaptureReason::TargetNotVisible,
    );
    diagnostic.target_bounds = Some([0, 0, 1920, 1080]);
    diagnostic.desktop_target_failure = Some(super::DesktopTargetFailureDiagnostic {
        phase: super::DesktopTargetVerificationPhase::BeforeReadback,
        target_visible: true,
        target_minimized: false,
        target_cloaked: Some(0),
        target_is_foreground: true,
        foreground_same_process: Some(true),
        root_occlusion_check: super::DesktopRootOcclusionCheck::Unobscured,
        redacted_region_count: 0,
        thread_dpi_context: super::NativeDpiContext::PerMonitorAwareV2,
        target_dpi: 192,
        virtual_desktop: [0, 0, 3840, 2160],
        target_bounds: [0, 0, 1920, 1080],
        target_inside_virtual_desktop: true,
        probe_points_tested: 9,
        target_or_child_hits: 0,
        null_hits: 0,
        same_process_other_window_hits: 3,
        foreign_process_window_hits: 5,
        owner_unavailable_hits: 1,
        sample_point: [960, 540],
        sample_hit_class: super::DesktopHitClass::ForeignProcessWindow,
        authorizes_capture_or_input: false,
        readback_hit_test_required: true,
    });
    let value = serde_json::to_value(diagnostic).unwrap();
    let detail = &value["desktop_target_failure"];
    assert_eq!(detail["phase"], "before_readback");
    assert_eq!(detail["target_dpi"], 192);
    assert_eq!(detail["thread_dpi_context"], "per_monitor_aware_v2");
    assert_eq!(detail["root_occlusion_check"], "unobscured");
    assert_eq!(detail["sample_hit_class"], "foreign_process_window");
    assert_eq!(detail["authorizes_capture_or_input"], false);
    assert_eq!(detail["readback_hit_test_required"], true);
    for forbidden in [
        "title",
        "window_title",
        "hit_process_id",
        "hit_window_handle",
        "foreground_window_handle",
        "foreground_process_id",
        "executable",
        "class_name",
    ] {
        assert!(
            detail.get(forbidden).is_none(),
            "unexpected unsanitized key: {forbidden}"
        );
    }
}

#[rstest]
fn capture_excluded_non_companion_window_is_never_exempted() {
    use windows::{
        Win32::{
            Foundation::HWND,
            UI::WindowsAndMessaging::{
                CreateWindowExW, DestroyWindow, SetWindowDisplayAffinity, WDA_EXCLUDEFROMCAPTURE,
                WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TRANSPARENT, WS_POPUP,
            },
        },
        core::w,
    };

    struct OwnedWindow(HWND);
    impl Drop for OwnedWindow {
        fn drop(&mut self) {
            unsafe {
                let _ = DestroyWindow(self.0);
            }
        }
    }

    let hwnd = unsafe {
        CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE,
            w!("STATIC"),
            w!("dcc-cua-capture-exclusion-guard"),
            WS_POPUP,
            0,
            0,
            16,
            16,
            None,
            None,
            None,
            None,
        )
    }
    .expect("create isolated fixture window");
    let window = OwnedWindow(hwnd);
    unsafe {
        SetWindowDisplayAffinity(window.0, WDA_EXCLUDEFROMCAPTURE)
            .expect("apply WDA_EXCLUDEFROMCAPTURE to fixture window");
    }

    // Default scope: no external window is exempted.
    with_trusted_buddy_overlay_pid(None, || {
        assert!(!super::is_click_through_buddy_overlay(window.0));
    });
    // Even if the current PID is scoped, capture exclusion alone never exempts
    // a non-companion window class/process.
    with_trusted_buddy_overlay_pid(Some(std::process::id()), || {
        assert!(!super::is_click_through_buddy_overlay(window.0));
    });
}
