use rstest::rstest;

use super::*;

#[rstest]
#[case::pointer(Proof::Pointer, 0x94000000, 0x082800a8, Some((LWA_ALPHA,255)), Some(WDA_NONE), true)]
#[case::capture(Proof::WindowPixels, 0x94000000, 0x082800a8, Some((LWA_ALPHA,255)), Some(WDA_NONE), false)]
#[case::keyboard(Proof::InputRoute, 0x94000000, 0x082800a8, Some((LWA_ALPHA,255)), Some(WDA_NONE), false)]
#[case::interactive_strip(Proof::Pointer, 0x14480000, 0x08000108, None, Some(WDA_NONE), false)]
#[case::ordinary_opaque(Proof::Pointer, 0x94000000, 0x080800a8, Some((LWA_ALPHA,255)), Some(WDA_NONE), false)]
#[case::tinted(Proof::Pointer, 0x94000000, 0x082800a8, Some((LWA_ALPHA,210)), Some(WDA_NONE), false)]
#[case::color_key(Proof::Pointer, 0x94000000, 0x082800a8, Some((1,255)), Some(WDA_NONE), false)]
#[case::protected(Proof::Pointer, 0x94000000, 0x082800a8, Some((LWA_ALPHA,255)), Some(0x11), false)]
#[case::unknown_affinity(Proof::Pointer, 0x94000000, 0x082800a8, Some((LWA_ALPHA,255)), None, false)]
#[case::unknown_opacity(Proof::Pointer, 0x94000000, 0x082800a8, None, Some(WDA_NONE), false)]
fn nonredirected_overlay_can_only_request_additional_proof(
    #[case] proof: Proof,
    #[case] style: u32,
    #[case] extended: u32,
    #[case] layer: Option<(u32, u8)>,
    #[case] affinity: Option<u32>,
    #[case] candidate: bool,
) {
    let decision = classify_layer(proof, style, extended, layer, affinity);
    assert_ne!(decision, Ok(Layer::Passive));
    assert_eq!(decision == Ok(Layer::NeedsPixelComparison), candidate);
}

#[rstest]
fn every_pass_through_attribute_is_required_before_comparing() {
    for flag in [
        WS_EX_LAYERED,
        WS_EX_TRANSPARENT,
        WS_EX_NOACTIVATE,
        WS_EX_TOPMOST,
        WS_EX_NOREDIRECTIONBITMAP,
    ] {
        assert!(
            classify_layer(
                Proof::Pointer,
                0x94000000,
                0x082800a8 & !flag,
                Some((LWA_ALPHA, 255)),
                Some(WDA_NONE)
            )
            .is_err()
        );
    }
}

#[rstest]
#[case::input_only(Proof::InputRoute, WS_DISABLED, TOPMOST_PASS_THROUGH, Some((0, 0)), Some(WDA_NONE), true)]
#[case::never_unmask(Proof::WindowPixels, WS_DISABLED, TOPMOST_PASS_THROUGH, Some((0, 0)), Some(WDA_NONE), false)]
#[case::enabled(Proof::InputRoute, 0, PASS_THROUGH, Some((0, 0)), Some(WDA_NONE), false)]
#[case::interactive(Proof::InputRoute, WS_DISABLED, TOPMOST_PASS_THROUGH & !WS_EX_TRANSPARENT, Some((0, 0)), Some(WDA_NONE), false)]
#[case::not_layered(Proof::InputRoute, WS_DISABLED, TOPMOST_PASS_THROUGH & !WS_EX_LAYERED, Some((0, 0)), Some(WDA_NONE), false)]
#[case::not_topmost(Proof::InputRoute, WS_DISABLED, TOPMOST_PASS_THROUGH & !WS_EX_TOPMOST, Some((0, 0)), Some(WDA_NONE), false)]
#[case::tinted(Proof::InputRoute, WS_DISABLED, TOPMOST_PASS_THROUGH, Some((LWA_ALPHA, 1)), Some(WDA_NONE), false)]
#[case::opaque(Proof::InputRoute, WS_DISABLED, TOPMOST_PASS_THROUGH, Some((LWA_ALPHA, 255)), Some(WDA_NONE), false)]
#[case::unknown_affinity(Proof::InputRoute, WS_DISABLED, TOPMOST_PASS_THROUGH, Some((0, 0)), None, false)]
#[case::excluded(Proof::InputRoute, WS_DISABLED, TOPMOST_PASS_THROUGH, Some((0, 0)), Some(0x11), false)]
#[case::failed_read(
    Proof::InputRoute,
    WS_DISABLED,
    TOPMOST_PASS_THROUGH,
    None,
    Some(WDA_NONE),
    false
)]
#[case::nonzero(Proof::InputRoute, WS_DISABLED, TOPMOST_PASS_THROUGH, Some((0, 1)), Some(WDA_NONE), false)]
#[case::color_key(Proof::InputRoute, WS_DISABLED, TOPMOST_PASS_THROUGH, Some((1, 0)), Some(WDA_NONE), false)]
fn disabled_overlay_proof_is_scoped_to_physical_input(
    #[case] proof: Proof,
    #[case] style: u32,
    #[case] extended: u32,
    #[case] attributes: Option<(u32, u8)>,
    #[case] affinity: Option<u32>,
    #[case] allowed: bool,
) {
    assert_eq!(
        require_layer(proof, style | 0x10000000, extended, attributes, affinity).is_ok(),
        allowed
    );
}

#[rstest]
#[case::transparent(Some((LWA_ALPHA, 0)), Some(WDA_NONE), true)]
#[case::barely_visible(Some((LWA_ALPHA, 1)), Some(WDA_NONE), false)]
#[case::tinted(Some((LWA_ALPHA, 56)), Some(WDA_NONE), false)]
#[case::opaque(Some((LWA_ALPHA, 255)), Some(WDA_NONE), false)]
#[case::color_key_only(Some((1, 0)), Some(WDA_NONE), false)]
#[case::unknown_flags(Some((0, 0)), Some(WDA_NONE), false)]
#[case::unknown_alpha(None, Some(WDA_NONE), false)]
#[case::unknown_affinity(Some((LWA_ALPHA, 0)), None, false)]
#[case::protected(Some((LWA_ALPHA, 0)), Some(0x11), false)]
fn pass_through_style_requires_separate_visual_and_privacy_proof(
    #[case] attributes: Option<(u32, u8)>,
    #[case] affinity: Option<u32>,
    #[case] accepted: bool,
) {
    assert_eq!(
        require_transparent_layer(attributes, affinity).is_ok(),
        accepted
    );
}

#[rstest]
#[case::over_panel((-1, 20), false)]
#[case::past_right_edge((0, 20), true)]
#[case::past_bottom_edge((-1, 21), true)]
fn passive_overlay_cannot_hide_a_one_pixel_interactive_root(
    #[case] point: (i32, i32),
    #[case] pass_through: bool,
) {
    let bounds = [-100, 0, 200, 100];
    let roots = vec![
        (11, bounds, true),
        (12, [-1, 20, 1, 1], true),
        (33, bounds, true),
    ];
    let passive = all_pass_through(33, point, &roots, |id| id == 11);
    assert_eq!(passive, pass_through);

    // Pointer transparency never makes the underlying pixels publishable.
    let regions = crate::visible_capture::root_occlusion_regions(33, bounds, &roots).unwrap();
    assert!(!crate::occlusion::point_visible(point, bounds, &regions));
}

#[rstest]
fn rejects_incomplete_or_interactive_covering_stacks() {
    let r = [-100, 20, 300, 200];
    let roots = vec![(11, r, true), (12, r, true), (33, r, true)];
    assert!(all_pass_through(33, (3, 88), &roots, |_| true));
    assert!(!all_pass_through(33, (3, 88), &roots, |id| id == 11));
    assert!(!all_pass_through(44, (3, 88), &roots, |_| true));
    assert!(!all_pass_through(33, (201, 88), &roots, |_| true));
    assert!(!all_pass_through(33, (3, 88), &vec![(33, r, true)], |_| {
        true
    }));
    assert!(all_overlapping_pass_through(33, r, &roots, |_| true));
    assert!(!all_overlapping_pass_through(33, r, &roots, |id| id == 11));
    let disjoint = [500, 20, 100, 100];
    let mixed = vec![(11, disjoint, true), (12, r, true), (33, r, true)];
    assert!(all_overlapping_pass_through(33, r, &mixed, |id| id == 12));
}

#[rstest]
fn style_and_actual_recipient_are_independent_requirements() {
    let visible = 0x10000000;
    assert!(passive_style(visible, PASS_THROUGH));
    for flag in [WS_EX_LAYERED, WS_EX_TRANSPARENT, WS_EX_NOACTIVATE] {
        assert!(!passive_style(visible, PASS_THROUGH & !flag));
    }
    assert!(!passive_style(visible | WS_DISABLED, PASS_THROUGH));
    assert!(passive_style(visible | WS_DISABLED, TOPMOST_PASS_THROUGH));
    assert!(!passive_style(visible, TOPMOST_PASS_THROUGH));
    for flag in [WS_EX_LAYERED, WS_EX_TRANSPARENT, WS_EX_TOPMOST] {
        assert!(!passive_style(
            visible | WS_DISABLED,
            TOPMOST_PASS_THROUGH & !flag
        ));
    }
    assert!(!passive_style(0, PASS_THROUGH));
    // Disabled topmost click-through overlay (NVIDIA Overlay) is allowed,
    // while enabled topmost overlays lacking WS_EX_NOACTIVATE stay rejected.
    assert!(passive_style(0x9C00_0000, 0x0008_00A8));
    assert!(!passive_style(0x0400_0000, 0x0028_00A8));
    assert!(!passive_style(0x14CB_0000, 0x000C_0138));
    // Interactive topmost overlay lacking WS_EX_TRANSPARENT MUST be rejected:
    assert!(!passive_style(
        visible,
        WS_EX_TOPMOST | WS_EX_LAYERED | WS_EX_NOACTIVATE
    ));
    assert!(!passive_style(visible, 0x0004_0118));
    assert!(recipient_is_bound_window(
        5,
        7,
        Some(9),
        Some(5),
        Some(7),
        true
    ));
    for (hit, pid, root, child) in [
        (None, Some(5), Some(7), true),
        (Some(9), Some(6), Some(7), true),
        (Some(9), Some(5), Some(11), true),
        (Some(9), Some(5), Some(7), false),
    ] {
        assert!(!recipient_is_bound_window(5, 7, hit, pid, root, child));
    }
}

// An opt-in desktop integration test. It owns only the small target, never the
// other application's overlay. No cursor movement, click or key is sent.
#[rstest]
#[ignore = "requires an interactive desktop with a passive nonredirected layer over the fixture"]
fn live_composited_overlay_point_and_drag_preflight() {
    use crate::visible_capture::{ThreadDpiAwarenessGuard, exact_evidence_for_input};
    use std::ptr::null_mut;
    use windows_sys::Win32::{
        Graphics::Gdi::UpdateWindow,
        UI::WindowsAndMessaging::{
            CreateWindowExW, DestroyWindow, DispatchMessageW, MSG, PM_REMOVE, PeekMessageW,
            SW_SHOWNORMAL, ShowWindow, WS_CHILD, WS_POPUP, WS_VISIBLE,
        },
    };
    let _dpi = ThreadDpiAwarenessGuard::per_monitor_v2().unwrap();
    let class = windows_sys::w!("BUTTON");
    let caption = windows_sys::w!("DCC-CUA local overlay proof");
    struct Fixture(HWND);
    impl Drop for Fixture {
        fn drop(&mut self) {
            // SAFETY: only our own window on the creating thread.
            unsafe {
                DestroyWindow(self.0);
            }
        }
    }
    // A checkbox and a row of text provide nonuniform content
    // throughout a short drag. Use physical coordinates on the primary screen.
    let (x, y) = (460, 490);
    // SAFETY: system BUTTON controls own no application callbacks. Both are
    // destroyed when the scoped top-level HWND goes away.
    let root = unsafe {
        let root = Fixture(CreateWindowExW(
            0,
            class,
            caption,
            WS_POPUP,
            x,
            y,
            320,
            160,
            null_mut(),
            null_mut(),
            null_mut(),
            null_mut(),
        ));
        assert!(!root.0.is_null());
        let stripe = CreateWindowExW(
            0,
            class,
            windows_sys::w!("Verify overlay pointer route"),
            WS_CHILD | WS_VISIBLE | 2,
            50,
            56,
            240,
            48,
            root.0,
            null_mut(),
            null_mut(),
            null_mut(),
        );
        assert!(!stripe.is_null());
        ShowWindow(root.0, SW_SHOWNORMAL);
        UpdateWindow(root.0);
        UpdateWindow(stripe);
        root
    };
    let end = std::time::Instant::now() + std::time::Duration::from_millis(550);
    while std::time::Instant::now() < end {
        let mut msg = MSG::default();
        // SAFETY: only messages for this fixture and its own children.
        unsafe {
            while PeekMessageW(&mut msg, root.0, 0, 0, PM_REMOVE) != 0 {
                DispatchMessageW(&msg);
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    let id = std::process::id();
    let hwnd = root.0 as usize as u64;
    let path: Vec<_> = (0..=12).map(|i| (x + 80 + i * 10, y + 80)).collect();
    let dense: Vec<_> = (0_i32..=200)
        .map(|i| (x + 80 + 120 - (120 - i).abs(), y + 80))
        .collect();
    let mut context = PointerContext::default();
    for points in [&path[..1], path.as_slice(), dense.as_slice(), &path[12..]] {
        let (target, hit, _) = exact_evidence_for_input(id, hwnd, points, &mut context).unwrap();
        assert_eq!(
            target.visibility_failure.map(|f| f.reason),
            Some(VisibleWindowCaptureReason::RootOverlap)
        );
        let (point, proof) = hit.unwrap();
        assert!(
            proof.visible,
            "point {point:?}: {:?}, target_hit={}, root_matches={}, owner_matches={}, foreground={}",
            proof.overlap_refusal,
            proof.hit_is_target_or_child,
            proof.hit_root_window_handle == Some(hwnd),
            proof.hit_process_id == Some(id),
            unsafe { GetForegroundWindow() == root.0 }
        );
        assert!(!proof.redacted_regions.is_empty());
        assert_eq!(point, *points.last().unwrap());
    }
    assert!(
        context.device.is_some(),
        "no nonredirected layer covered the test points"
    );

    // A new interactive root in the middle of the path must make this same
    // transaction inadmissible, even with a warm graphics device.
    let cover = unsafe {
        let cover = Fixture(CreateWindowExW(
            WS_EX_NOACTIVATE | WS_EX_TOPMOST,
            class,
            caption,
            WS_POPUP,
            x + 129,
            y + 65,
            28,
            30,
            null_mut(),
            null_mut(),
            null_mut(),
            null_mut(),
        ));
        assert!(!cover.0.is_null());
        ShowWindow(
            cover.0,
            windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNOACTIVATE,
        );
        UpdateWindow(cover.0);
        cover
    };
    let (_, hit, _) = exact_evidence_for_input(id, hwnd, &path, &mut context).unwrap();
    assert!(!hit.unwrap().1.visible);
    drop(cover);
}

#[rstest]
fn capture_matches_target_tree_accepts_null_child_and_root() {
    let null = std::ptr::null_mut();
    let root = 0x1000usize as HWND;
    let child = 0x2000usize as HWND;
    let foreign = 0x3000usize as HWND;
    assert!(capture_matches_target_tree(null, child, root));
    assert!(capture_matches_target_tree(child, child, root));
    assert!(capture_matches_target_tree(root, child, root));
    assert!(!capture_matches_target_tree(foreign, child, root));
}

#[rstest]
fn verified_composition_cache_hits_unchanged_and_misses_on_stack_or_point_change() {
    let now = std::time::Instant::now();
    let target = ExactWindowPixelEvidence {
        process_id: 100,
        window_handle: 200,
        bounds: [0, 0, 800, 600],
        visible_bounds: [0, 0, 800, 600],
        dpi: 96,
        visible: true,
        minimized: false,
        unobscured: false,
        visibility_failure: None,
        instance: crate::visible_capture::ExactWindowPixelInstanceEvidence {
            process_creation_time_100ns: 12345,
            window_thread_id: 7,
            window_class_hash: 99,
            owner_window_handle: 0,
        },
    };
    let covering = vec![(9001, [0, 0, 1920, 1080])];
    let proof = VerifiedComposition {
        target_hwnd: 200,
        target_instance: target.instance,
        target_visible_bounds: target.visible_bounds,
        covering_roots: covering.clone(),
        verified_points: vec![(100, 100), (200, 150)],
        verified_at: now,
    };

    assert!(proof.matches(&target, (100, 100), &covering, now));
    assert!(proof.matches(&target, (200, 150), &covering, now));
    // Unverified point must miss
    assert!(!proof.matches(&target, (300, 150), &covering, now));
    // New or moved covering root must miss immediately
    let changed_stack = vec![(9001, [0, 0, 1920, 1080]), (9002, [50, 50, 200, 200])];
    assert!(!proof.matches(&target, (100, 100), &changed_stack, now));
    // Expired TTL must miss
    assert!(!proof.matches(
        &target,
        (100, 100),
        &covering,
        now + COMPOSITION_CACHE_TTL + std::time::Duration::from_millis(1)
    ));
}
