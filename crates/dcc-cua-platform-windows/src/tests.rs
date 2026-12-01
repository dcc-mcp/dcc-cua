use rstest::rstest;

#[cfg(windows)]
mod coordinate_scope;
mod uia_cache_request;

#[cfg(windows)]
use crate::wgc::{
    WgcCompositorTiming, WgcCompositorTimingUnavailable, WgcFrameMeasurement,
    compositor_timing_from_100ns,
};
use serde_json::json;

#[cfg(windows)]
use super::{
    ExactWindowCaptureRoute, capture_identity::route_for_same_executable_root_count,
    capture_visible_window, exact_window_capture_route, exact_window_pixel_evidence,
};
use super::{
    UiaAction, UiaTarget, WindowsForegroundRelation, WindowsRawInputSnapshot,
    WindowsWindowIdentity,
    snapshot::{TOKEN_PREFIX, normalize, resolve_index},
};
#[cfg(windows)]
use crate::visible_capture::{
    ExactWindowPixelInstanceEvidence, RootBoundsClass, RootBoundsRole, RootGeometrySample,
    VisibleWindowCaptureReason, classify_root_bounds, composited_root_entry,
    finish_bitmap_readback, physical_capture_rect, physical_rectangle_within_desktop,
    physical_root_bounds, root_is_composited, root_z_order_entry, root_z_order_proof,
    stable_empty_root_geometry,
};

#[cfg(windows)]
#[rstest]
#[case(Ok(()), true, 1400, true, true)]
#[case(Ok(()), true, 1399, false, true)]
#[case(Ok(()), true, 0, false, true)]
#[case(Ok(()), true, -1, false, true)]
#[case(Ok(()), false, 1400, false, false)]
#[case(Err(-2147024891), true, 1400, false, false)]
#[case(Err(-2147024891), false, 1400, false, false)]
fn visible_crop_deselects_bitmap_before_complete_readback(
    #[case] copied: Result<(), i32>,
    #[case] restore_ok: bool,
    #[case] rows: i32,
    #[case] success: bool,
    #[case] should_read: bool,
) {
    use std::cell::RefCell;
    let events = RefCell::new(vec!["copy_attempted"]);
    let readback = finish_bitmap_readback(
        copied,
        1400,
        || {
            events.borrow_mut().push("deselect");
            restore_ok
        },
        || {
            events.borrow_mut().push("read");
            rows
        },
        || {
            events
                .borrow_mut()
                .extend(["delete_memory_dc", "delete_bitmap", "release_screen_dc"]);
        },
    );
    assert_eq!(readback.is_ok(), success);
    let mut expected = vec!["copy_attempted", "deselect"];
    if should_read {
        expected.push("read");
    }
    expected.extend(["delete_memory_dc", "delete_bitmap", "release_screen_dc"]);
    assert_eq!(*events.borrow(), expected);
    if let Err(code) = copied {
        assert_eq!(readback.unwrap_err().diagnostic.os_error, Some(code));
    }
}
#[cfg(windows)]
use crate::windows::{
    REQUEST_TIMEOUT, STARTUP_TIMEOUT, UIA_WORKER_PROTOCOL_VERSION, UiaWorker, ensure_ok,
    reject_app_shell_text_target, retry_read_only_after_backend_failure,
    validate_worker_protocol_message, validate_worker_readiness_message,
};
#[cfg(windows)]
use windows::Win32::{
    Foundation::{HWND as WindowsHwnd, RECT as WindowsRect},
    Graphics::Gdi::{BLACK_BRUSH, FillRect, GetDC, GetStockObject, HBRUSH, ReleaseDC, WHITE_BRUSH},
    UI::WindowsAndMessaging::GetClientRect,
};
#[cfg(windows)]
use windows_sys::Win32::{
    Foundation::{HINSTANCE, HWND},
    System::Threading::GetCurrentProcessId,
    UI::HiDpi::{
        DPI_AWARENESS_CONTEXT, DPI_AWARENESS_CONTEXT_SYSTEM_AWARE, DPI_AWARENESS_CONTEXT_UNAWARE,
        SetThreadDpiAwarenessContext,
    },
    UI::WindowsAndMessaging::{
        CreateWindowExW, DestroyWindow, GetWindowThreadProcessId, HWND_TOPMOST, SWP_SHOWWINDOW,
        SendMessageW, SetWindowPos, WM_PAINT, WS_OVERLAPPEDWINDOW, WS_VISIBLE,
    },
};

#[cfg(windows)]
use crate::input::{
    BoundedForegroundDispatchError, ForegroundDispatch, WindowsInputCount,
    combined_source_move_and_left_down_inputs, release_all_keys, run_bounded_foreground_dispatch,
    virtual_key, wait_until_interrupted,
};
#[cfg(windows)]
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    INPUT_MOUSE, MOUSEEVENTF_ABSOLUTE, MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_MOVE,
    MOUSEEVENTF_MOVE_NOCOALESCE, MOUSEEVENTF_VIRTUALDESK,
};

#[cfg(windows)]
fn test_element_fence(name: &str) -> crate::snapshot::ElementFence {
    crate::snapshot::ElementFence {
        control_id: "control".into(),
        identity: "identity".into(),
        is_password: false,
        name: name.into(),
        automation_id: String::new(),
        class_name: "Edit".into(),
        policy_tier: "task_grant".into(),
        policy_category: "content_change".into(),
        process_id: 42,
        native_window_handle: 77,
    }
}

#[cfg(windows)]
#[rstest]
fn chat_title_cannot_be_used_as_a_browser_address_target() {
    let action = UiaAction {
        action: "set_text".into(),
        text: Some("https://example.test/document".into()),
        ..UiaAction::default()
    };

    let error = reject_app_shell_text_target(&action, &test_element_fence("聊天标题"))
        .expect_err("URL input into a chat title must fail closed");
    assert!(matches!(error, crate::UiaError::InvalidAction(_)));
    assert!(
        reject_app_shell_text_target(&action, &test_element_fence("Address and search bar"))
            .is_ok()
    );
}

#[cfg(windows)]
#[rstest]
fn combined_batch_keeps_move_and_left_down_ordered() {
    let inputs = combined_source_move_and_left_down_inputs((960, 540), (0, 0, 1_920, 1_080));
    let source_move = unsafe { inputs[0].Anonymous.mi };
    let left_down = unsafe { inputs[1].Anonymous.mi };
    let expected =
        platform_windows::virtualdesk::to_virtualdesk_absolute(960, 540, 0, 0, 1_920, 1_080);
    assert_eq!(inputs[0].r#type, INPUT_MOUSE);
    assert_eq!((source_move.dx, source_move.dy), expected);
    assert_eq!(
        source_move.dwFlags,
        MOUSEEVENTF_MOVE
            | MOUSEEVENTF_MOVE_NOCOALESCE
            | MOUSEEVENTF_ABSOLUTE
            | MOUSEEVENTF_VIRTUALDESK
    );
    assert_eq!(inputs[1].r#type, INPUT_MOUSE);
    assert_eq!(left_down.dwFlags, MOUSEEVENTF_LEFTDOWN);
    assert_eq!((left_down.dx, left_down.dy), (0, 0));
}

#[cfg(windows)]
#[rstest]
fn held_key_mapping_rejects_unknown_names() {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::VK_OEM_COMMA;

    assert!(matches!(
        virtual_key("not-a-key"),
        Err(super::WindowsHeldKeyError::InvalidKey(_))
    ));
    assert_eq!(virtual_key("a").unwrap(), u16::from(b'A'));
    assert_eq!(virtual_key("comma").unwrap(), VK_OEM_COMMA);
    assert_eq!(virtual_key(",").unwrap(), VK_OEM_COMMA);
}

#[cfg(windows)]
#[rstest]
fn held_key_cleanup_attempts_every_release_after_a_failure() {
    let mut attempted = Vec::new();
    let failures = release_all_keys(&[1, 2, 3], |key| {
        attempted.push(key);
        if key == 2 {
            WindowsInputCount::incomplete(0, "injected release failure")
        } else {
            WindowsInputCount::accepted()
        }
    });

    assert_eq!(attempted, [3, 2, 1]);
    assert_eq!(failures.len(), 1);
    assert!(failures[0].contains("injected release failure"));
}

#[cfg(windows)]
#[rstest]
fn held_key_wait_honors_interrupts_and_zero_duration() {
    assert!(wait_until_interrupted(1_000, || true));
    assert!(!wait_until_interrupted(0, || false));
}

#[cfg(windows)]
#[rstest]
fn foreground_dispatch_retries_one_activation_refusal_before_input() {
    let mut activations = 0;
    let mut dispatches = 0;

    let result = run_bounded_foreground_dispatch(
        || {
            activations += 1;
            if activations == 1 {
                Err("foreground refused")
            } else {
                Ok(())
            }
        },
        || {
            dispatches += 1;
            ForegroundDispatch::<_, &str, &str>::Completed("accepted")
        },
        |_| true,
        |_| true,
    )
    .expect("the second pre-input activation may dispatch once");

    assert_eq!(result, "accepted");
    assert_eq!(activations, 2);
    assert_eq!(dispatches, 1);
}

#[cfg(windows)]
#[rstest]
fn foreground_dispatch_reacquires_after_a_typed_no_input_preflight() {
    let mut activations = 0;
    let mut dispatches = 0;

    let result = run_bounded_foreground_dispatch(
        || {
            activations += 1;
            Ok::<_, &str>(())
        },
        || {
            dispatches += 1;
            if dispatches == 1 {
                ForegroundDispatch::<&str, _, &str>::NotAttempted("target_not_foreground")
            } else {
                ForegroundDispatch::Completed("accepted")
            }
        },
        |_| false,
        |reason| *reason == "target_not_foreground",
    )
    .expect("a typed no-input refusal may be retried once");

    assert_eq!(result, "accepted");
    assert_eq!(activations, 2);
    assert_eq!(dispatches, 2);
}

#[cfg(windows)]
#[rstest]
fn foreground_dispatch_never_retries_after_input_was_attempted() {
    let mut activations = 0;
    let mut dispatches = 0;

    let error = run_bounded_foreground_dispatch(
        || {
            activations += 1;
            Ok::<_, &str>(())
        },
        || {
            dispatches += 1;
            ForegroundDispatch::<(), &str, _>::Attempted("partial_send_input")
        },
        |_| true,
        |_| true,
    )
    .unwrap_err();

    assert!(matches!(
        error,
        BoundedForegroundDispatchError::Attempted {
            attempts: 1,
            error: "partial_send_input"
        }
    ));
    assert_eq!(activations, 1);
    assert_eq!(dispatches, 1);
}

#[cfg(windows)]
#[rstest]
fn foreground_dispatch_stops_after_the_second_safe_preflight_refusal() {
    let mut activations = 0;
    let mut dispatches = 0;

    let error = run_bounded_foreground_dispatch(
        || {
            activations += 1;
            Ok::<_, &str>(())
        },
        || {
            dispatches += 1;
            ForegroundDispatch::<(), _, &str>::NotAttempted("target_not_foreground")
        },
        |_| true,
        |_| true,
    )
    .unwrap_err();

    assert!(matches!(
        error,
        BoundedForegroundDispatchError::NotAttempted {
            attempts: 2,
            error: "target_not_foreground"
        }
    ));
    assert_eq!(activations, 2);
    assert_eq!(dispatches, 2);
}

#[cfg(windows)]
fn policy_fixture_test_guard() -> std::sync::MutexGuard<'static, ()> {
    static GUARD: std::sync::OnceLock<std::sync::Mutex<()>> = std::sync::OnceLock::new();
    GUARD
        .get_or_init(|| std::sync::Mutex::new(()))
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

#[cfg(windows)]
fn evaluate_policy_fixture(
    worker: &mut UiaWorker,
    fixture: serde_json::Value,
) -> Result<serde_json::Value, super::UiaError> {
    let mut payload = fixture.as_object().cloned().ok_or_else(|| {
        super::UiaError::InvalidAction("policy fixture must be a JSON object".into())
    })?;
    payload.insert("mode".into(), json!("policy_fixture"));
    worker.request(&serde_json::Value::Object(payload))
}

#[cfg(windows)]
#[rstest]
#[case([1, 1, 8, 8], "unsampled corner overlap")]
#[case([49, 49, 3, 3], "single center-sample overlap")]
#[case([1, 1, 1, 1], "one-pixel overlap")]
#[case([99, 99, 4, 1], "thin edge overlap")]
fn visible_crop_rejects_every_foreign_root_intersection(
    #[case] covering_bounds: [i32; 4],
    #[case] _label: &str,
) {
    let target_bounds = [0, 0, 100, 100];
    let covering_rect = WindowsRect {
        left: covering_bounds[0],
        top: covering_bounds[1],
        right: covering_bounds[0] + covering_bounds[2],
        bottom: covering_bounds[1] + covering_bounds[3],
    };
    let covering_entry = root_z_order_entry(91, true, || physical_root_bounds(covering_rect))
        .expect("even a one-pixel root must remain an occluder");
    let roots = [covering_entry, (77_u64, target_bounds, true)];

    assert!(
        !root_z_order_proves_unobscured(77, target_bounds, &roots),
        "any visible root above the target that intersects its rectangle must fail closed"
    );
}

#[cfg(windows)]
#[rstest]
fn visible_crop_requires_complete_target_z_order_proof() {
    let target_bounds = [0, 0, 100, 100];
    assert!(root_z_order_proves_unobscured(
        77,
        target_bounds,
        &[
            (91, [10, 10, 20, 20], false),
            (77, target_bounds, true),
            (92, [10, 10, 20, 20], true),
        ],
    ));
    assert!(!root_z_order_proves_unobscured(
        77,
        target_bounds,
        &[(91, [200, 200, 20, 20], true)],
    ));
}

#[cfg(windows)]
#[rstest]
fn invisible_roots_do_not_require_compositor_bounds_for_z_order_proof() {
    let entry = root_z_order_entry(91, false, || {
        panic!("an invisible root cannot obscure pixels and must not query DWM bounds")
    });
    assert_eq!(entry, Some((91, [0; 4], false)));

    assert!(root_z_order_entry(92, true, || None).is_none());
}

#[cfg(windows)]
#[rstest]
#[case(1)]
#[case(2)]
#[case(4)]
#[case(7)]
fn exact_capture_proof_excludes_only_successfully_measured_cloaked_roots(#[case] cloaked: u32) {
    assert!(!root_is_composited(true, || Ok(cloaked)).unwrap());
    assert!(root_is_composited(true, || Ok(0)).unwrap());
    assert!(!root_is_composited(false, || panic!("hidden roots need no DWM query")).unwrap());
}

#[cfg(windows)]
#[rstest]
fn exact_capture_proof_cloaking_failure_keeps_numeric_failure_and_refuses() {
    let error = root_is_composited(true, || Err(-2_147_024_891)).unwrap_err();
    assert_eq!(
        error.diagnostic.reason,
        VisibleWindowCaptureReason::RootCloakingUnavailable
    );
    assert_eq!(error.diagnostic.os_error, Some(-2_147_024_891));
}

#[cfg(windows)]
#[rstest]
fn exact_capture_proof_reports_the_first_actual_overlap_without_titles() {
    let error = root_z_order_proof(
        77,
        [0, 0, 100, 100],
        &[
            (90, [0; 4], false), // successfully cloaked/hidden, no desktop contribution
            (91, [1, 1, 1, 1], true),
            (92, [1, 1, 20, 20], true),
            (77, [0, 0, 100, 100], true),
        ],
    )
    .unwrap_err();
    assert_eq!(
        error.diagnostic.reason,
        VisibleWindowCaptureReason::RootOverlap
    );
    assert_eq!(error.diagnostic.blocker_window_handle, Some(91));
    assert_eq!(error.diagnostic.blocker_bounds, Some([1, 1, 1, 1]));
    assert_eq!(error.diagnostic.cloaked, Some(0));
    // The proof has no PID/name shortcut: same-process and internal overlays
    // remain blockers unless a successful exclusion made them non-composited.
}

#[cfg(windows)]
#[rstest]
fn partial_root_proof_retains_visible_target_pixels_without_accepting_unknown_targets() {
    use crate::visible_capture::root_occlusion_regions;
    let target = [0, 0, 3840, 2400];
    let roots = [(91, [2005, -166, 333, 333], true), (77, target, true)];
    assert_eq!(
        root_occlusion_regions(77, target, &roots).unwrap(),
        vec![[2005, 0, 333, 167]]
    );
    assert!(root_z_order_proof(77, target, &roots).is_err());
    assert!(root_occlusion_regions(99, target, &roots).is_err());
    assert!(root_occlusion_regions(77, [0, 0, 3839, 2400], &roots).is_err());
}

#[cfg(windows)]
#[rstest]
fn exact_capture_proof_distinguishes_target_missing_hidden_and_geometry_drift() {
    for (roots, reason) in [
        (vec![], VisibleWindowCaptureReason::TargetNotReached),
        (
            vec![(77, [0; 4], false)],
            VisibleWindowCaptureReason::TargetNotVisible,
        ),
        (
            vec![(77, [0, 0, 99, 100], true)],
            VisibleWindowCaptureReason::TargetBoundsChanged,
        ),
    ] {
        assert_eq!(
            root_z_order_proof(77, [0, 0, 100, 100], &roots)
                .unwrap_err()
                .diagnostic
                .reason,
            reason
        );
    }
}

#[cfg(windows)]
#[rstest]
#[case([0, 0, 3840, 2400], [0, 0, 3840, 2400], true)]
#[case([0, 0, 3841, 2281], [0, 0, 3840, 2400], false)]
#[case([0, 0, 3840, 2281], [0, 0, 3840, 2280], false)]
#[case([0, 0, 3841, 2281], [0, 0, 3841, 2281], true)]
#[case([662, 382, 2515, 1515], [0, 0, 3840, 2400], true)]
#[case([0, 0, 3975, 2555], [0, 0, 3840, 2400], false)]
#[case([1661, 348, 2515, 1515], [0, 0, 3840, 2400], false)]
#[case([-100, 0, 100, 100], [0, 0, 3840, 2400], false)]
#[case([-1920, -1080, 1920, 1080], [-1920, -1080, 5760, 3480], true)]
#[case([0, 0, 100, 100], [0, 0, 0, 0], false)]
fn exact_capture_proof_requires_the_whole_crop_inside_the_physical_desktop(
    #[case] target: [i32; 4],
    #[case] desktop: [i32; 4],
    #[case] accepted: bool,
) {
    assert_eq!(physical_rectangle_within_desktop(target, desktop), accepted);
}

#[cfg(windows)]
#[rstest]
#[case([0, 0, 1, 1])]
#[case([1_599, 227, 1, 1])]
#[case([3_369, 227, 1, 1])]
#[case([1_600, 1_927, 4, 1])]
#[case([-10, -10, 1, 4])]
fn visible_crop_proves_disjoint_small_root_bounds(#[case] bounds: [i32; 4]) {
    let physical = WindowsRect {
        left: bounds[0],
        top: bounds[1],
        right: bounds[0] + bounds[2],
        bottom: bounds[1] + bounds[3],
    };
    let entry = root_z_order_entry(91, true, || physical_root_bounds(physical))
        .expect("a measured positive-area root must participate in the overlap proof");
    assert_eq!(entry, (91, bounds, true));
    assert!(
        physical_capture_rect(physical).is_err(),
        "capture targets still require more than four pixels on each axis"
    );

    let target_bounds = [1_600, 227, 1_769, 1_700];
    assert!(root_z_order_proves_unobscured(
        77,
        target_bounds,
        &[entry, (77, target_bounds, true)],
    ));
}

#[cfg(windows)]
#[rstest]
#[case([0, 0, 0, 1])]
#[case([0, 0, 1, 0])]
#[case([1, 0, 0, 1])]
#[case([0, 1, 1, 0])]
#[case([i32::MIN, 0, i32::MAX, 1])]
#[case([0, i32::MIN, 1, i32::MAX])]
fn visible_crop_rejects_empty_inverted_or_overflowing_root_bounds(#[case] edges: [i32; 4]) {
    let physical = WindowsRect {
        left: edges[0],
        top: edges[1],
        right: edges[2],
        bottom: edges[3],
    };
    assert!(root_z_order_entry(91, true, || physical_root_bounds(physical)).is_none());
    assert!(physical_capture_rect(physical).is_err());
}

#[cfg(windows)]
#[rstest]
#[case([-10, 20, -10, 35], RootBoundsClass::ZeroArea)]
#[case([10, 20, 15, 20], RootBoundsClass::ZeroArea)]
#[case([-10, -20, -10, -20], RootBoundsClass::ZeroArea)]
#[case([1, 0, 0, 1], RootBoundsClass::Inverted)]
#[case([0, 1, 1, 0], RootBoundsClass::Inverted)]
#[case([i32::MIN, 0, i32::MAX, 1], RootBoundsClass::Overflow)]
#[case([0, i32::MIN, 1, i32::MAX], RootBoundsClass::Overflow)]
#[case([i32::MIN, 0, i32::MAX, 0], RootBoundsClass::Overflow)]
#[case([1, 0, 0, 0], RootBoundsClass::Inverted)]
#[case([-10, -20, -9, -19], RootBoundsClass::Positive)]
fn root_bounds_diagnostic_classifies_original_edges_without_changing_refusal(
    #[case] edges: [i32; 4],
    #[case] expected: RootBoundsClass,
) {
    let rect = WindowsRect {
        left: edges[0],
        top: edges[1],
        right: edges[2],
        bottom: edges[3],
    };
    assert_eq!(classify_root_bounds(rect), expected);
    if expected != RootBoundsClass::Positive {
        let error =
            composited_root_entry(91, 77, rect, true, Some(0), || Err(-5), || false).unwrap_err();
        assert_eq!(
            error.diagnostic.reason,
            VisibleWindowCaptureReason::RootBoundsInvalid
        );
        assert_eq!(
            error.to_string(),
            "visible exact-window capture failed: a composited root has empty, inverted, or overflowing physical bounds"
        );
        let proof = error.diagnostic.root_bounds_failure.unwrap();
        assert_eq!(proof.dwm_raw_rect_edges, edges);
        assert_eq!(proof.dwm_classification, expected);
        assert!(physical_capture_rect(rect).is_err());
    }
}

#[cfg(windows)]
#[rstest]
#[case(77, RootBoundsRole::TargetRoot)]
#[case(91, RootBoundsRole::AboveTargetRoot)]
fn root_bounds_diagnostic_role_uses_proof_root_not_granted_child(
    #[case] failed_root: u64,
    #[case] expected: RootBoundsRole,
) {
    // An exact child HWND may differ from the proof root (77). No ancestor
    // query or automatic rebinding is needed to report this role.
    let rect = WindowsRect {
        left: 10,
        top: 20,
        right: 10,
        bottom: 30,
    };
    let error = composited_root_entry(failed_root, 77, rect, true, Some(0), || Ok(rect), || false)
        .unwrap_err();
    let proof = error.diagnostic.root_bounds_failure.unwrap();
    assert_eq!(proof.root_role, expected);
    assert_eq!(proof.proof_target_root_window_handle, 77);
    assert!(proof.visible);
    assert_eq!(proof.cloaked, Some(0));
    assert!(proof.win32_read_after_dwm_rejection);
    assert_eq!(proof.zero_area_status_mismatch, Some(false));
}

#[cfg(windows)]
#[rstest]
#[case(Ok([10, 20, 10, 30]), Some(RootBoundsClass::ZeroArea), Some(false))]
#[case(Ok([10, 20, 30, 40]), Some(RootBoundsClass::Positive), Some(true))]
#[case(Ok([30, 20, 10, 40]), Some(RootBoundsClass::Inverted), None)]
#[case(Ok([i32::MIN, 20, i32::MAX, 40]), Some(RootBoundsClass::Overflow), None)]
#[case(Err(-5), None, None)]
fn root_bounds_diagnostic_followup_is_once_and_cannot_replace_original_error(
    #[case] readback: Result<[i32; 4], i32>,
    #[case] win32_class: Option<RootBoundsClass>,
    #[case] mismatch: Option<bool>,
) {
    let reads = std::cell::Cell::new(0);
    let error = composited_root_entry(
        91,
        77,
        WindowsRect {
            left: 10,
            top: 20,
            right: 10,
            bottom: 30,
        },
        true,
        Some(0),
        || {
            reads.set(reads.get() + 1);
            readback.map(|edges| WindowsRect {
                left: edges[0],
                top: edges[1],
                right: edges[2],
                bottom: edges[3],
            })
        },
        || false,
    )
    .unwrap_err();
    assert_eq!(reads.get(), 1);
    assert_eq!(
        error.diagnostic.reason,
        VisibleWindowCaptureReason::RootBoundsInvalid
    );
    let proof = error.diagnostic.root_bounds_failure.unwrap();
    assert_eq!(proof.win32_raw_rect_edges, readback.ok());
    assert_eq!(proof.win32_classification, win32_class);
    assert_eq!(proof.win32_os_error, readback.err());
    assert_eq!(proof.zero_area_status_mismatch, mismatch);
}

#[cfg(windows)]
#[rstest]
fn root_bounds_diagnostic_adds_no_read_to_positive_roots_and_keeps_one_pixel_occlusion() {
    let entry = composited_root_entry(
        91,
        77,
        WindowsRect {
            left: 1,
            top: 1,
            right: 2,
            bottom: 2,
        },
        true,
        Some(0),
        || panic!("a valid root must not acquire diagnostic-only Win32 metadata"),
        || panic!("a positive root must not acquire empty-geometry confirmation"),
    )
    .unwrap();
    let error = root_z_order_proof(77, [0, 0, 100, 100], &[entry, (77, [0, 0, 100, 100], true)])
        .unwrap_err();
    assert_eq!(
        error.diagnostic.reason,
        VisibleWindowCaptureReason::RootOverlap
    );
    assert!(error.diagnostic.root_bounds_failure.is_none());
}

#[cfg(windows)]
#[rstest]
fn stable_zero_area_above_target_root_does_not_block_z_order_proof() {
    let confirmed = std::cell::Cell::new(0);
    let empty = composited_root_entry(
        91,
        77,
        WindowsRect {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        },
        true,
        Some(0),
        || Ok(WindowsRect::default()),
        || {
            confirmed.set(confirmed.get() + 1);
            true
        },
    )
    .expect("an independently confirmed empty foreign root contributes no pixels");
    assert_eq!(confirmed.get(), 1);
    assert_eq!(empty, (91, [0; 4], false));
    assert!(
        root_z_order_proof(77, [0, 0, 100, 100], &[empty, (77, [0, 0, 100, 100], true)]).is_ok()
    );
}

#[cfg(windows)]
fn empty_root_sample() -> RootGeometrySample {
    RootGeometrySample {
        process_id: 42,
        instance: ExactWindowPixelInstanceEvidence {
            process_creation_time_100ns: 100,
            window_thread_id: 43,
            window_class_hash: 44,
            owner_window_handle: 45,
        },
        visible: true,
        cloaked: 0,
        dwm_edges: [0; 4],
        win32_edges: [0; 4],
    }
}

#[cfg(windows)]
fn root_geometry_rect(edges: [i32; 4]) -> WindowsRect {
    WindowsRect {
        left: edges[0],
        top: edges[1],
        right: edges[2],
        bottom: edges[3],
    }
}

#[cfg(windows)]
#[rstest]
#[case([0, 0, 0, 0])]
#[case([-10, 20, -10, 35])]
#[case([10, -20, 35, -20])]
fn stable_zero_area_root_requires_two_matching_complete_samples(#[case] edges: [i32; 4]) {
    let reads = std::cell::Cell::new(0);
    let mut sample = empty_root_sample();
    sample.dwm_edges = edges;
    sample.win32_edges = edges;
    assert!(stable_empty_root_geometry(
        root_geometry_rect(edges),
        || {
            reads.set(reads.get() + 1);
            Some(sample)
        }
    ));
    assert_eq!(reads.get(), 2);
}

#[cfg(windows)]
#[rstest]
#[case("pid")]
#[case("birth")]
#[case("thread")]
#[case("class")]
#[case("owner")]
#[case("visible")]
#[case("cloaked")]
#[case("dwm_moved")]
#[case("win32_moved")]
#[case("dwm_one_pixel")]
#[case("win32_one_pixel")]
#[case("dwm_inverted")]
#[case("win32_inverted")]
#[case("dwm_overflow")]
#[case("win32_overflow")]
fn stable_zero_area_root_rejects_any_sample_drift(#[case] changed_field: &str) {
    let first = empty_root_sample();
    let mut second = first;
    match changed_field {
        "pid" => second.process_id += 1,
        "birth" => second.instance.process_creation_time_100ns += 1,
        "thread" => second.instance.window_thread_id += 1,
        "class" => second.instance.window_class_hash += 1,
        "owner" => second.instance.owner_window_handle += 1,
        "visible" => second.visible = false,
        "cloaked" => second.cloaked = 1,
        "dwm_moved" => second.dwm_edges = [1, 1, 1, 1],
        "win32_moved" => second.win32_edges = [1, 1, 1, 1],
        "dwm_one_pixel" => second.dwm_edges = [0, 0, 1, 1],
        "win32_one_pixel" => second.win32_edges = [0, 0, 1, 1],
        "dwm_inverted" => second.dwm_edges = [1, 0, 0, 1],
        "win32_inverted" => second.win32_edges = [1, 0, 0, 1],
        "dwm_overflow" => second.dwm_edges = [i32::MIN, 0, i32::MAX, 1],
        "win32_overflow" => second.win32_edges = [0, i32::MIN, 1, i32::MAX],
        _ => unreachable!(),
    }
    for samples in [[first, second], [second, first]] {
        let mut samples = samples.into_iter();
        assert!(!stable_empty_root_geometry(WindowsRect::default(), || {
            samples.next()
        }));
    }
}

#[cfg(windows)]
#[rstest]
#[case("hidden")]
#[case("cloaked")]
#[case("zero_pid")]
#[case("different_dwm")]
#[case("different_win32")]
#[case("positive")]
#[case("inverted")]
#[case("overflow")]
fn stable_zero_area_root_rejects_consistently_invalid_samples(#[case] invalid: &str) {
    let mut sample = empty_root_sample();
    match invalid {
        "hidden" => sample.visible = false,
        "cloaked" => sample.cloaked = 1,
        "zero_pid" => sample.process_id = 0,
        "different_dwm" => sample.dwm_edges = [10, 20, 10, 20],
        "different_win32" => sample.win32_edges = [10, 20, 10, 20],
        "positive" => {
            sample.dwm_edges = [0, 0, 1, 1];
            sample.win32_edges = [0, 0, 1, 1];
        }
        "inverted" => {
            sample.dwm_edges = [1, 0, 0, 1];
            sample.win32_edges = [1, 0, 0, 1];
        }
        "overflow" => {
            sample.dwm_edges = [i32::MIN, 0, i32::MAX, 1];
            sample.win32_edges = sample.dwm_edges;
        }
        _ => unreachable!(),
    }
    assert!(!stable_empty_root_geometry(
        WindowsRect::default(),
        || Some(sample)
    ));
}

#[cfg(windows)]
#[rstest]
#[case(0)]
#[case(1)]
fn stable_zero_area_root_rejects_either_native_sample_failure(#[case] failed_read: usize) {
    let mut reads = 0;
    assert!(!stable_empty_root_geometry(WindowsRect::default(), || {
        let result = (reads != failed_read).then(empty_root_sample);
        reads += 1;
        result
    }));
    assert_eq!(reads, failed_read + 1);
}

#[cfg(windows)]
#[rstest]
#[case([0, 0, 1, 1])]
#[case([1, 0, 0, 1])]
#[case([i32::MIN, 0, i32::MAX, 0])]
fn stable_zero_area_root_does_not_sample_nonempty_or_malformed_initial_bounds(
    #[case] edges: [i32; 4],
) {
    assert!(!stable_empty_root_geometry(
        root_geometry_rect(edges),
        || { panic!("only a valid zero-area DWM rectangle may request confirmation") }
    ));
}

#[cfg(windows)]
#[rstest]
#[case(77, true, Some(0))]
#[case(91, false, Some(0))]
#[case(91, true, None)]
#[case(91, true, Some(1))]
fn stable_zero_area_root_never_relaxes_target_visibility_or_cloaking(
    #[case] root: u64,
    #[case] visible: bool,
    #[case] cloaked: Option<u32>,
) {
    let error = composited_root_entry(
        root,
        77,
        WindowsRect::default(),
        visible,
        cloaked,
        || Ok(WindowsRect::default()),
        || panic!("target or unavailable compositing evidence cannot request confirmation"),
    )
    .unwrap_err();
    assert_eq!(
        error.diagnostic.reason,
        VisibleWindowCaptureReason::RootBoundsInvalid
    );
}

#[cfg(windows)]
#[rstest]
#[case(96, "dpi-unaware", [16, 16, 916, 666])]
#[case(120, "system-aware", [1_920, 16, 2_820, 666])]
#[case(144, "per-monitor-v1", [-1_600, 120, -700, 770])]
#[case(192, "dpi-unaware", [3_840, -1_080, 4_740, -430])]
fn dwm_capture_rect_is_already_physical_for_every_target_awareness_and_scale(
    #[case] _target_dpi: u32,
    #[case] _target_awareness: &str,
    #[case] bounds: [i32; 4],
) {
    let physical = physical_capture_rect(WindowsRect {
        left: bounds[0],
        top: bounds[1],
        right: bounds[2],
        bottom: bounds[3],
    })
    .expect("DWM physical capture rectangle");

    assert_eq!(
        [physical.left, physical.top, physical.right, physical.bottom],
        bounds,
        "100/125/150/200% and negative-origin monitor coordinates must never be scaled twice"
    );
}

#[cfg(windows)]
use super::PersistentWgcCapture;
#[cfg(windows)]
use super::windows::{
    ActivationRaiseMode, activation_raise_mode, exact_window_available_for_activation,
    exact_window_ownership_matches, foreground_restore_required, input_gated_window_mutation,
    window_frame_matches,
};

#[cfg(windows)]
fn completed_action_result(
    raw: &serde_json::Value,
    foreground_restore: Option<Result<(), super::UiaError>>,
) -> Result<serde_json::Value, super::UiaError> {
    let foreground =
        unsafe { windows_sys::Win32::UI::WindowsAndMessaging::GetForegroundWindow() } as usize;
    super::windows::completed_action_result_with_evidence(
        raw,
        "background",
        foreground,
        foreground_restore.map(|result| (foreground, false, result)),
    )
}

#[cfg(windows)]
#[rstest]
#[case(1, ExactWindowCaptureRoute::Wgc)]
#[case(2, ExactWindowCaptureRoute::VerifiedVisible)]
#[case(3, ExactWindowCaptureRoute::VerifiedVisible)]
fn same_executable_multi_window_capture_requires_independent_pixel_proof(
    #[case] root_count: usize,
    #[case] expected: ExactWindowCaptureRoute,
) {
    assert_eq!(route_for_same_executable_root_count(root_count), expected);
}

#[cfg(windows)]
#[rstest]
fn same_executable_windows_capture_pixels_from_their_exact_hwnds() {
    const SS_BLACKRECT: u32 = 0x0000_0004;
    const SS_WHITERECT: u32 = 0x0000_0006;
    let black = ExactCaptureTestWindow::new("dcc-cua-black", SS_BLACKRECT, 40, 40);
    let white = ExactCaptureTestWindow::new("dcc-cua-white", SS_WHITERECT, 360, 40);
    std::thread::sleep(std::time::Duration::from_millis(100));
    let process_id = unsafe { GetCurrentProcessId() };

    assert_eq!(
        exact_window_capture_route(process_id, black.raw()).unwrap(),
        ExactWindowCaptureRoute::VerifiedVisible
    );
    assert_eq!(
        exact_window_capture_route(process_id, white.raw()).unwrap(),
        ExactWindowCaptureRoute::VerifiedVisible
    );

    assert_exact_capture_luma_or_fail_closed(process_id, &black, 0..=31);
    assert_exact_capture_luma_or_fail_closed(process_id, &white, 224..=255);
}

#[cfg(windows)]
#[rstest]
#[case(DPI_AWARENESS_CONTEXT_UNAWARE, "dpi-unaware")]
#[case(DPI_AWARENESS_CONTEXT_SYSTEM_AWARE, "system-aware")]
fn pmv2_caller_captures_cross_awareness_target_without_coordinate_reconversion(
    #[case] target_context: DPI_AWARENESS_CONTEXT,
    #[case] label: &str,
) {
    const SS_WHITERECT: u32 = 0x0000_0006;
    let window = ExactCaptureTestWindow::new_with_dpi_context(
        &format!("dcc-cua-{label}"),
        SS_WHITERECT,
        40,
        40,
        target_context,
    );
    let process_id = unsafe { GetCurrentProcessId() };

    assert_exact_capture_luma_or_fail_closed(process_id, &window, 224..=255);
}

#[cfg(windows)]
#[rstest]
fn exact_capture_primitives_reject_a_pid_that_does_not_own_the_hwnd() {
    let window = ExactCaptureTestWindow::new("dcc-cua-owner-check", 0x0000_0006, 40, 40);
    let wrong_process_id = unsafe { GetCurrentProcessId() }.wrapping_add(1);

    let visible_error = capture_visible_window(wrong_process_id, window.raw())
        .expect_err("visible capture must reject an unrelated process grant");
    assert!(
        visible_error.to_string().contains("granted process"),
        "unexpected visible capture error: {visible_error}"
    );

    let wgc_error = match PersistentWgcCapture::new(wrong_process_id, window.raw()) {
        Ok(_) => panic!("WGC construction must reject an unrelated process grant"),
        Err(error) => error,
    };
    assert!(
        wgc_error.to_string().contains("granted process"),
        "unexpected WGC capture error: {wgc_error}"
    );
}

#[cfg(windows)]
#[rstest]
fn controlled_no_provider_window_exposes_exact_native_pixel_evidence() {
    let window = ExactCaptureTestWindow::new("dcc-cua-no-provider", 0x0000_0006, 40, 40);
    let process_id = unsafe { GetCurrentProcessId() };
    eprintln!(
        "provider=dcc-cua runtime={} pid={process_id} hwnd={}",
        env!("CARGO_PKG_VERSION"),
        window.raw()
    );

    let evidence = exact_window_pixel_evidence(process_id, window.raw())
        .expect("read exact native evidence without UIA");

    assert_eq!(evidence.process_id, process_id);
    assert_eq!(evidence.window_handle, window.raw());
    assert!(evidence.visible);
    assert!(!evidence.minimized);
    assert!(evidence.dpi > 0);
    assert!(evidence.bounds[2] > 4 && evidence.bounds[3] > 4);
    assert!(evidence.instance.process_creation_time_100ns > 0);
    assert!(evidence.instance.window_thread_id > 0);
    assert!(evidence.instance.window_class_hash > 0);
}

#[cfg(windows)]
#[rstest]
fn overlapped_window_separates_inventory_frame_from_physical_visible_crop() {
    let window = ExactCaptureTestWindow::new("dcc-cua-frame-spaces", 0x0000_0006, 40, 40);
    let process_id = unsafe { GetCurrentProcessId() };
    let evidence = exact_window_pixel_evidence(process_id, window.raw())
        .expect("read both exact native frame coordinate contracts");

    assert_ne!(
        evidence.bounds, evidence.visible_bounds,
        "PMv2 GetWindowRect includes resize borders that DWM excludes"
    );
    assert!(evidence.visible_bounds[2] > 4 && evidence.visible_bounds[3] > 4);
}

#[cfg(windows)]
#[rstest]
fn controlled_window_move_and_resize_changes_publication_evidence() {
    let window = ExactCaptureTestWindow::new("dcc-cua-moving-providerless", 0x0000_0006, 40, 40);
    let process_id = unsafe { GetCurrentProcessId() };
    eprintln!(
        "provider=dcc-cua runtime={} pid={process_id} hwnd={}",
        env!("CARGO_PKG_VERSION"),
        window.raw()
    );
    let before = exact_window_pixel_evidence(process_id, window.raw()).unwrap();
    unsafe {
        SetWindowPos(window.0, HWND_TOPMOST, 420, 180, 360, 260, SWP_SHOWWINDOW);
    }
    let after = exact_window_pixel_evidence(process_id, window.raw()).unwrap();

    assert_ne!(before.bounds, after.bounds);
    assert_eq!(before.process_id, after.process_id);
    assert_eq!(before.window_handle, after.window_handle);
    assert_eq!(before.instance, after.instance);
}

#[cfg(windows)]
struct ExactCaptureTestWindow(HWND, bool, Option<DPI_AWARENESS_CONTEXT>);

#[cfg(windows)]
impl ExactCaptureTestWindow {
    fn new(title: &str, static_style: u32, x: i32, y: i32) -> Self {
        Self::create(title, static_style, x, y, None)
    }

    fn new_with_dpi_context(
        title: &str,
        static_style: u32,
        x: i32,
        y: i32,
        target_context: DPI_AWARENESS_CONTEXT,
    ) -> Self {
        let previous = unsafe { SetThreadDpiAwarenessContext(target_context) };
        assert!(!previous.is_null(), "enter target DPI-awareness context");
        let window = Self::create(title, static_style, x, y, Some(target_context));
        let restored = unsafe { SetThreadDpiAwarenessContext(previous) };
        assert!(!restored.is_null(), "restore caller DPI-awareness context");
        window
    }

    fn create(
        title: &str,
        static_style: u32,
        x: i32,
        y: i32,
        dpi_context: Option<DPI_AWARENESS_CONTEXT>,
    ) -> Self {
        let class = wide("STATIC");
        let title = wide(title);
        let hwnd = unsafe {
            CreateWindowExW(
                0,
                class.as_ptr(),
                title.as_ptr(),
                WS_OVERLAPPEDWINDOW | WS_VISIBLE | static_style,
                x,
                y,
                280,
                220,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                HINSTANCE::default(),
                std::ptr::null(),
            )
        };
        assert!(!hwnd.is_null(), "create exact-window capture fixture");
        unsafe {
            SetWindowPos(hwnd, HWND_TOPMOST, x, y, 280, 220, SWP_SHOWWINDOW);
            SendMessageW(hwnd, WM_PAINT, 0, 0);
        }
        let window = Self(hwnd, static_style == 0x0000_0004, dpi_context);
        window.paint_fixture_color();
        window
    }

    fn raw(&self) -> u64 {
        self.0 as usize as u64
    }

    fn raise(&self) {
        unsafe {
            SetWindowPos(
                self.0,
                HWND_TOPMOST,
                0,
                0,
                0,
                0,
                windows_sys::Win32::UI::WindowsAndMessaging::SWP_NOMOVE
                    | windows_sys::Win32::UI::WindowsAndMessaging::SWP_NOSIZE
                    | SWP_SHOWWINDOW,
            );
            SendMessageW(self.0, WM_PAINT, 0, 0);
        }
        self.paint_fixture_color();
    }

    fn paint_fixture_color(&self) {
        let previous_context = self.2.map(|context| {
            let previous = unsafe { SetThreadDpiAwarenessContext(context) };
            assert!(!previous.is_null(), "enter fixture DPI-awareness context");
            previous
        });
        let hwnd = WindowsHwnd(self.0.cast());
        let mut rect = WindowsRect::default();
        unsafe { GetClientRect(hwnd, &mut rect) }.expect("read exact-window fixture client bounds");
        let dc = unsafe { GetDC(hwnd) };
        assert!(
            !dc.0.is_null(),
            "acquire exact-window fixture device context"
        );
        let stock = unsafe { GetStockObject(if self.1 { BLACK_BRUSH } else { WHITE_BRUSH }) };
        let painted = unsafe { FillRect(dc, &rect, HBRUSH(stock.0)) };
        unsafe { ReleaseDC(hwnd, dc) };
        assert_ne!(
            painted, 0,
            "paint deterministic exact-window fixture pixels"
        );
        if let Some(previous) = previous_context {
            let restored = unsafe { SetThreadDpiAwarenessContext(previous) };
            assert!(!restored.is_null(), "restore caller DPI-awareness context");
        }
    }
}

#[cfg(windows)]
impl Drop for ExactCaptureTestWindow {
    fn drop(&mut self) {
        unsafe { DestroyWindow(self.0) };
    }
}

#[cfg(windows)]
fn wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain(std::iter::once(0)).collect()
}

#[cfg(windows)]
fn center_luma(bgra: &[u8], width: u32, height: u32) -> u8 {
    let index = ((height as usize / 2) * width as usize + width as usize / 2) * 4;
    let blue = u16::from(bgra[index]);
    let green = u16::from(bgra[index + 1]);
    let red = u16::from(bgra[index + 2]);
    ((red + green + blue) / 3) as u8
}

#[cfg(windows)]
fn assert_exact_capture_luma_or_fail_closed(
    process_id: u32,
    window: &ExactCaptureTestWindow,
    expected: std::ops::RangeInclusive<u8>,
) {
    window.raise();
    let evidence = exact_window_pixel_evidence(process_id, window.raw())
        .expect("read exact native frame contracts before visible capture");
    match capture_visible_window(process_id, window.raw()) {
        Ok(capture) => {
            assert_eq!(
                capture.bounds, evidence.visible_bounds,
                "BitBlt must use the fresh physical DWM source rectangle"
            );
            let luma = center_luma(&capture.bgra, capture.width, capture.height);
            assert!(
                expected.contains(&luma),
                "exact HWND returned unexpected center luma {luma}"
            );
        }
        Err(error) => assert_exact_capture_fail_closed(error),
    }
}

#[cfg(windows)]
fn assert_exact_capture_fail_closed(error: crate::visible_capture::VisibleWindowCaptureError) {
    assert!(
        matches!(
            error.diagnostic.reason,
            VisibleWindowCaptureReason::RootOverlap
                | VisibleWindowCaptureReason::RootEnumerationIncomplete
        ),
        "ambiguous pixels must fail closed: {error}"
    );
}

#[cfg(windows)]
#[rstest]
#[case(VisibleWindowCaptureReason::NativeReadFailed, false)]
#[case(VisibleWindowCaptureReason::TargetUnavailable, false)]
#[case(VisibleWindowCaptureReason::TargetNotVisible, false)]
#[case(VisibleWindowCaptureReason::TargetMinimized, false)]
#[case(VisibleWindowCaptureReason::TargetBoundsInvalid, false)]
#[case(VisibleWindowCaptureReason::TargetOutsideDesktop, false)]
#[case(VisibleWindowCaptureReason::RootCloakingUnavailable, false)]
#[case(VisibleWindowCaptureReason::RootBoundsUnavailable, false)]
#[case(VisibleWindowCaptureReason::RootBoundsInvalid, false)]
#[case(VisibleWindowCaptureReason::RootEnumerationIncomplete, true)]
#[case(VisibleWindowCaptureReason::TargetNotReached, false)]
#[case(VisibleWindowCaptureReason::TargetBoundsChanged, false)]
#[case(VisibleWindowCaptureReason::RootOverlap, true)]
fn exact_capture_fail_closed_accepts_only_ambiguous_root_proof_errors(
    #[case] reason: VisibleWindowCaptureReason,
    #[case] accepted: bool,
) {
    let mut error = root_z_order_proof(
        77,
        [0, 0, 100, 100],
        &[(91, [1, 1, 1, 1], true), (77, [0, 0, 100, 100], true)],
    )
    .unwrap_err();
    error.diagnostic.reason = reason;
    let assertion = std::panic::catch_unwind(|| assert_exact_capture_fail_closed(error));
    assert_eq!(assertion.is_ok(), accepted);
}

#[rstest]
fn snapshot_normalization_emits_flat_agent_friendly_elements() {
    let raw = json!({
        "ok": true,
        "focus_runtime_id": "focus-1",
        "root": {
            "runtime_id": "root",
            "fallback_path": "0",
            "name": "Maya",
            "automation_id": "",
            "class_name": "QtWindow",
            "control_type": "ControlType.Window",
            "is_password": false,
            "enabled": true,
            "offscreen": false,
            "focused": false,
            "bounds": {"x": 0, "y": 0, "width": 100, "height": 100},
            "value": null,
            "checked": null,
            "policy_tier": "task_grant",
            "policy_category": "ordinary",
            "children": [{
                "runtime_id": "menu",
                "fallback_path": "0.0",
                "name": "DCC MCP",
                "automation_id": "",
                "class_name": "QAction",
                "control_type": "ControlType.MenuItem",
                "is_password": false,
                "enabled": true,
                "offscreen": false,
                "focused": false,
                "bounds": {"x": 10, "y": 10, "width": 20, "height": 10},
                "value": null,
                "checked": null,
                "policy_tier": "task_grant",
                "policy_category": "publishing",
                "children": []
            }]
        }
    });
    let (snapshot, state) = normalize(&raw).unwrap();
    assert_eq!(
        snapshot["element_bounds_coordinate_space"],
        "virtual_desktop"
    );
    let elements = snapshot["elements"].as_array().unwrap();
    assert_eq!(elements.len(), 2);
    assert_eq!(elements[1]["role"], "MenuItem");
    assert_eq!(elements[1]["name"], "DCC MCP");
    assert_eq!(elements[1]["policy_category"], "publishing");
    assert!(
        elements[1]["element_token"]
            .as_str()
            .unwrap()
            .starts_with(TOKEN_PREFIX)
    );
    let index_only = resolve_index(&state, Some(1), None).unwrap_err();
    assert!(matches!(index_only, super::UiaError::InvalidAction(_)));
    assert_eq!(
        resolve_index(&state, None, elements[1]["element_token"].as_str()).unwrap(),
        1
    );
    let fence = &state.fences[1];
    assert_eq!(fence.control_id, "uia:menu");
    assert_eq!(fence.identity, "menu");
    assert!(!fence.is_password);
    assert_eq!(fence.name, "DCC MCP");
    assert_eq!(fence.automation_id, "");
    assert_eq!(fence.class_name, "QAction");
    assert_eq!(fence.policy_tier, "task_grant");
    assert_eq!(fence.policy_category, "publishing");
    assert_eq!(fence.process_id, 0);
    assert_eq!(fence.native_window_handle, 0);
}

#[rstest]
fn stale_or_foreign_tokens_are_rejected() {
    let raw = json!({"root": {
        "runtime_id": "root", "fallback_path": "0", "name": "Maya",
        "automation_id": "", "class_name": "QtWindow",
        "control_type": "ControlType.Window", "is_password": false,
        "policy_tier": "task_grant", "children": []
    }});
    let (_, state) = normalize(&raw).unwrap();
    assert!(resolve_index(&state, None, Some("dcc-wuia:old:0")).is_err());
    assert!(resolve_index(&state, Some(99), None).is_err());
}

#[rstest]
fn portable_contract_construction_does_not_require_windows() {
    let target = UiaTarget {
        process_id: 42,
        window_handle: 7,
    };
    let action = UiaAction {
        action: "click".into(),
        element_index: Some(1),
        ..Default::default()
    };
    assert_eq!(target.process_id, 42);
    assert_eq!(action.element_index, Some(1));
}

#[rstest]
fn windows_uia_click_has_a_scoped_legacy_default_action_fallback() {
    let backend = include_str!("../assets/windows_uia_backend.ps1");

    assert!(backend.contains("LegacyIAccessiblePattern"));
    assert!(backend.contains("DoDefaultAction()"));
}

#[rstest]
fn windows_uia_click_supports_expandable_controls_without_raw_input() {
    let backend = include_str!("../assets/windows_uia_backend.ps1");

    assert!(backend.contains("ExpandCollapsePattern"));
    assert!(backend.contains("Expand-Collapse-Click-Operation-From-State"));
    assert!(backend.contains("$pattern.Expand()"));
    assert!(backend.contains("$pattern.Collapse()"));
}

#[rstest]
fn windows_uia_reuses_only_scoped_path_hints_and_invalidates_on_stale_state() {
    let backend = include_str!("../assets/windows_uia_backend.ps1");

    assert!(backend.contains("$script:controlPathCache"));
    assert!(backend.contains("Control-Cache-Key"));
    assert!(backend.contains("Find-By-Path"));
    assert!(backend.contains("$script:controlPathCache.Remove($cacheKey)"));
    assert!(backend.contains("Matches-Expected-Fence"));
    assert!(backend.contains("candidateProcessId"));
    assert!(backend.contains("Verify-Embedded-WebView-Child"));
}

#[cfg(windows)]
#[rstest]
fn worker_protocol_rejects_missing_or_mismatched_versions() {
    assert!(
        validate_worker_protocol_message(&json!({
            "protocol_version": UIA_WORKER_PROTOCOL_VERSION
        }))
        .is_ok()
    );
    for message in [json!({}), json!({"protocol_version": 999})] {
        assert!(matches!(
            validate_worker_protocol_message(&message),
            Err(super::UiaError::ProtocolMismatch { .. })
        ));
    }
}

#[cfg(windows)]
#[rstest]
fn worker_readiness_is_bound_to_the_spawned_process() {
    let expected_pid = 42;
    assert!(
        validate_worker_readiness_message(
            &json!({
                "type": "ready",
                "protocol_version": UIA_WORKER_PROTOCOL_VERSION,
                "process_id": expected_pid,
            }),
            expected_pid,
        )
        .is_ok()
    );
    for message in [
        json!({
            "type": "ready",
            "protocol_version": UIA_WORKER_PROTOCOL_VERSION,
        }),
        json!({
            "type": "ready",
            "protocol_version": UIA_WORKER_PROTOCOL_VERSION,
            "process_id": expected_pid + 1,
        }),
    ] {
        assert!(validate_worker_readiness_message(&message, expected_pid).is_err());
    }
}

#[cfg(windows)]
#[rstest]
fn uia_worker_cold_start_has_a_separate_bounded_budget() {
    assert_eq!(REQUEST_TIMEOUT, std::time::Duration::from_secs(15));
    assert_eq!(STARTUP_TIMEOUT, std::time::Duration::from_secs(30));
}

#[cfg(windows)]
#[rstest]
fn powershell_worker_readiness_is_behaviorally_fixture_tested() {
    let _guard = policy_fixture_test_guard();
    for attempt in 0..5 {
        let mut worker = UiaWorker::start()
            .unwrap_or_else(|error| panic!("start isolated UIA worker attempt {attempt}: {error}"));
        let response = evaluate_policy_fixture(
            &mut worker,
            json!({
                "operation": "expand_collapse_click_operation",
                "state": "Collapsed",
            }),
        )
        .unwrap_or_else(|error| panic!("request UIA worker attempt {attempt}: {error}"));
        assert_eq!(response["result"], "expand");
    }
}

#[cfg(windows)]
#[rstest]
fn missing_accessibility_provider_is_a_typed_terminal_worker_error() {
    let error = ensure_ok(&json!({
        "ok": false,
        "error": "no_accessibility_provider",
        "message": "the exact window exposes no semantic provider",
    }))
    .unwrap_err();

    assert!(matches!(error, super::UiaError::NoAccessibilityProvider(_)));
}

#[cfg(windows)]
#[rstest]
fn powershell_root_failure_classification_distinguishes_provider_absence_from_failure() {
    let _guard = policy_fixture_test_guard();
    let mut worker = UiaWorker::start().expect("start accessibility failure fixture worker");
    for (root_traversal_started, node_count, hresult, expected) in [
        (true, 1, -2_147_467_259_i64, "no_accessibility_provider"),
        (true, 2, -2_147_467_259_i64, "backend_error"),
        (true, 1, -2_147_024_809_i64, "backend_error"),
        (false, 0, -2_147_467_259_i64, "backend_error"),
    ] {
        let response = evaluate_policy_fixture(
            &mut worker,
            json!({
                "operation": "accessibility_failure_code",
                "facts": {
                    "root_traversal_started": root_traversal_started,
                    "node_count": node_count,
                    "hresult": hresult,
                },
            }),
        )
        .expect("accessibility failure fixture response");
        assert_eq!(response["result"], expected);
    }
}

#[cfg(windows)]
#[rstest]
fn powershell_policy_tiers_are_behaviorally_fixture_tested() {
    let _guard = policy_fixture_test_guard();
    let mut worker = UiaWorker::start().expect("start policy fixture worker");
    for (facts, expected_tier, expected_category) in [
        (
            json!({"is_password": true, "name": "", "automation_id": "", "class_name": "", "secret_marker": false}),
            "action_confirmation",
            "credential",
        ),
        (
            json!({"is_password": false, "name": "API credential", "automation_id": "", "class_name": "Button", "secret_marker": true}),
            "action_confirmation",
            "credential",
        ),
        (
            json!({"is_password": false, "name": "Authentication code", "automation_id": "", "class_name": "Edit", "secret_marker": false}),
            "action_confirmation",
            "credential",
        ),
        (
            json!({"is_password": false, "name": "PowerShell", "automation_id": "", "class_name": "Button", "secret_marker": false}),
            "hard_deny",
            "hard_deny",
        ),
        (
            json!({"is_password": false, "name": "Save", "automation_id": "", "class_name": "Button", "secret_marker": false}),
            "action_confirmation",
            "destructive_write",
        ),
        (
            json!({"is_password": false, "name": "Pay now", "automation_id": "", "class_name": "Button", "secret_marker": false}),
            "action_confirmation",
            "payment",
        ),
        (
            json!({"is_password": false, "name": "Publish item", "automation_id": "", "class_name": "Button", "secret_marker": false}),
            "action_confirmation",
            "publishing",
        ),
        (
            json!({"is_password": false, "name": "Delete", "automation_id": "", "class_name": "Button", "secret_marker": false}),
            "action_confirmation",
            "destructive",
        ),
        (
            json!({"is_password": false, "name": "Log in", "automation_id": "", "class_name": "Button", "secret_marker": false}),
            "pre_approval",
            "account_access",
        ),
        (
            json!({"is_password": false, "name": "Open", "automation_id": "", "class_name": "Button", "secret_marker": false}),
            "task_grant",
            "ordinary",
        ),
    ] {
        let response = evaluate_policy_fixture(
            &mut worker,
            json!({
                "operation": "control_policy_tier",
                "facts": facts.clone(),
            }),
        )
        .expect("policy fixture response");
        assert_eq!(response["result"], expected_tier);
        let category = evaluate_policy_fixture(
            &mut worker,
            json!({
                "operation": "control_policy_category",
                "facts": facts,
            }),
        )
        .expect("policy category fixture response");
        assert_eq!(category["result"], expected_category);
    }
}

#[cfg(windows)]
#[rstest]
fn powershell_expand_collapse_click_decisions_are_behaviorally_fixture_tested() {
    let _guard = policy_fixture_test_guard();
    let mut worker = UiaWorker::start().expect("start expand-collapse fixture worker");
    for (state, expected) in [
        ("Collapsed", "expand"),
        ("Expanded", "collapse"),
        ("PartiallyExpanded", "collapse"),
        ("LeafNode", "unsupported"),
        ("Unknown", "unsupported"),
    ] {
        let response = evaluate_policy_fixture(
            &mut worker,
            json!({
                "operation": "expand_collapse_click_operation",
                "state": state,
            }),
        )
        .expect("expand-collapse fixture response");
        assert_eq!(response["result"], expected);
    }
}

#[cfg(windows)]
#[rstest]
fn powershell_fence_and_sensitive_target_policies_are_behaviorally_fixture_tested() {
    let _guard = policy_fixture_test_guard();
    let mut worker = UiaWorker::start().expect("start policy fixture worker");
    let expected = json!({
        "identity": "42.7",
        "is_password": false,
        "name": "Save",
        "automation_id": "SaveButton",
        "class_name": "Button",
        "policy_tier": "action_confirmation",
        "policy_category": "destructive_write",
        "process_id": 42,
        "native_window_handle": 77,
    });
    let facts = json!({
        "identity": "42.7",
        "is_password": false,
        "name": "Save",
        "automation_id": "SaveButton",
        "class_name": "Button",
        "policy_tier": "action_confirmation",
        "policy_category": "destructive_write",
        "process_id": 42,
        "native_window_handle": 77,
    });
    let matching = evaluate_policy_fixture(
        &mut worker,
        json!({
            "operation": "matches_expected_fence",
            "facts": facts,
            "expected": expected,
        }),
    )
    .expect("matching fence fixture");
    assert_eq!(matching["result"], true);

    let changed_case = evaluate_policy_fixture(
        &mut worker,
        json!({
            "operation": "matches_expected_fence",
            "facts": facts.clone(),
            "expected": {
                "identity": "42.7",
                "is_password": false,
                "name": "save",
                "automation_id": "SaveButton",
                "class_name": "Button",
                "policy_tier": "action_confirmation",
                "policy_category": "destructive_write",
                "process_id": 42,
                "native_window_handle": 77,
            },
        }),
    )
    .expect("case-changed fence fixture");
    assert_eq!(changed_case["result"], false);

    let mut changed_process = expected.clone();
    changed_process["process_id"] = json!(999);
    let changed_process = evaluate_policy_fixture(
        &mut worker,
        json!({"operation":"matches_expected_fence","facts":facts.clone(),"expected":changed_process}),
    )
    .expect("process-changed fence fixture");
    assert_eq!(changed_process["result"], false);

    let mut reparented = expected.clone();
    reparented["native_window_handle"] = json!(78);
    let reparented = evaluate_policy_fixture(
        &mut worker,
        json!({"operation":"matches_expected_fence","facts":facts.clone(),"expected":reparented}),
    )
    .expect("reparented fence fixture");
    assert_eq!(reparented["result"], false);

    let stale = evaluate_policy_fixture(&mut worker, json!({
        "operation": "matches_expected_fence",
        "facts": {"identity": "changed", "is_password": false, "name": "Save", "automation_id": "SaveButton", "class_name": "Button", "policy_tier": "action_confirmation", "policy_category": "destructive_write", "process_id": 42, "native_window_handle": 77},
        "expected": expected,
    }))
    .expect("stale fence fixture");
    assert_eq!(stale["result"], false);

    for facts in [
        json!({"identity_verified": false, "process_name": "", "class_name": ""}),
        json!({"identity_verified": true, "process_name": "pwsh", "class_name": ""}),
        json!({"identity_verified": true, "process_name": "explorer", "class_name": "#32770"}),
    ] {
        let denied = evaluate_policy_fixture(
            &mut worker,
            json!({
                "operation": "denied_target_reason",
                "facts": facts,
            }),
        )
        .expect("sensitive target fixture");
        assert!(
            denied["result"]
                .as_str()
                .is_some_and(|value| !value.is_empty())
        );
    }
}

#[rstest]
fn raw_input_debug_snapshot_has_a_stable_typed_wire_shape() {
    let snapshot = WindowsRawInputSnapshot {
        async_button_down: true,
        target: WindowsWindowIdentity {
            window_handle: 0x1234,
            process_id: 42,
        },
        foreground: Some(WindowsWindowIdentity {
            window_handle: 0x1234,
            process_id: 42,
        }),
        foreground_relation: WindowsForegroundRelation::ExactTarget,
        target_thread_capture: Some(WindowsWindowIdentity {
            window_handle: 0x5678,
            process_id: 42,
        }),
        capture_query_succeeded: true,
        capture_owned_by_target_process: true,
    };

    assert!(snapshot.allows_drag_path());
    assert_eq!(
        serde_json::to_value(snapshot).unwrap(),
        json!({
            "async_button_down": true,
            "target": {"window_handle": 0x1234, "process_id": 42},
            "foreground": {"window_handle": 0x1234, "process_id": 42},
            "foreground_relation": "exact_target",
            "target_thread_capture": {"window_handle": 0x5678, "process_id": 42},
            "capture_query_succeeded": true,
            "capture_owned_by_target_process": true,
        })
    );
}

#[rstest]
#[case(false, WindowsForegroundRelation::ExactTarget)]
#[case(true, WindowsForegroundRelation::SameProcess)]
#[case(true, WindowsForegroundRelation::ForeignProcess)]
#[case(true, WindowsForegroundRelation::NoForeground)]
fn raw_input_debug_snapshot_refuses_an_unobserved_down_or_non_exact_foreground(
    #[case] async_button_down: bool,
    #[case] foreground_relation: WindowsForegroundRelation,
) {
    let snapshot = WindowsRawInputSnapshot {
        async_button_down,
        target: WindowsWindowIdentity {
            window_handle: 0x1234,
            process_id: 42,
        },
        foreground: None,
        foreground_relation,
        target_thread_capture: None,
        capture_query_succeeded: false,
        capture_owned_by_target_process: false,
    };

    assert!(!snapshot.allows_drag_path());
}

#[cfg(windows)]
#[rstest]
#[case(10, 10, 42, 42, false)]
#[case(10, 20, 42, 42, true)]
#[case(10, 20, 7, 42, false)]
#[case(10, 0, 0, 42, true)]
fn background_action_only_restores_focus_stolen_by_the_controlled_process(
    #[case] expected: usize,
    #[case] current: usize,
    #[case] current_process_id: u32,
    #[case] controlled_process_id: u32,
    #[case] required: bool,
) {
    assert_eq!(
        foreground_restore_required(expected, current, current_process_id, controlled_process_id),
        required
    );
}

#[cfg(windows)]
#[rstest]
fn restore_activation_requires_the_exact_live_pid_hwnd_ownership_fence() {
    assert!(exact_window_ownership_matches(true, 42, 42));
    assert!(!exact_window_ownership_matches(false, 42, 42));
    assert!(!exact_window_ownership_matches(true, 42, 43));
}

#[cfg(windows)]
#[rstest]
fn activation_fallback_never_enters_topmost_state() {
    assert_eq!(activation_raise_mode(), ActivationRaiseMode::NonTopMost);
}

#[cfg(windows)]
#[rstest]
fn exact_window_frame_verification_is_coordinate_and_size_strict() {
    assert!(window_frame_matches(
        [100, 100, 698, 209],
        [100, 100, 698, 209]
    ));
    assert!(!window_frame_matches(
        [100, 100, 698, 209],
        [101, 100, 698, 209]
    ));
}

#[cfg(windows)]
#[rstest]
fn missing_wgc_frame_timestamp_is_typed_unavailable() {
    assert_eq!(
        compositor_timing_from_100ns(None, Some(20_000)),
        WgcCompositorTiming::Unavailable {
            reason: WgcCompositorTimingUnavailable::FrameTimestampUnavailable,
        }
    );
}

#[cfg(windows)]
#[rstest]
#[case(None, WgcCompositorTimingUnavailable::PerformanceCounterUnavailable)]
#[case(Some(9_999), WgcCompositorTimingUnavailable::TimestampAfterPublish)]
fn unavailable_publish_clock_never_fabricates_compositor_latency(
    #[case] publish_time_100ns: Option<i64>,
    #[case] expected_reason: WgcCompositorTimingUnavailable,
) {
    assert_eq!(
        compositor_timing_from_100ns(Some(10_000), publish_time_100ns),
        WgcCompositorTiming::Unavailable {
            reason: expected_reason,
        }
    );
}

#[cfg(windows)]
#[rstest]
fn wgc_measurement_keeps_source_wait_separate_from_readback() {
    let measurement = WgcFrameMeasurement::new(
        std::time::Duration::from_millis(900),
        std::time::Duration::from_millis(8),
        std::time::Duration::from_millis(5),
        std::time::Duration::from_millis(2),
        Some(10_000),
    )
    .at_publish_time_100ns(Some(20_000));

    assert_eq!(
        measurement.source_wait,
        std::time::Duration::from_millis(900)
    );
    assert_eq!(
        measurement.readback_total,
        std::time::Duration::from_millis(8)
    );
    assert_eq!(
        measurement.gpu_copy_map,
        std::time::Duration::from_millis(5)
    );
    assert_eq!(measurement.cpu_copy, std::time::Duration::from_millis(2));
    assert_eq!(
        measurement.compositor,
        WgcCompositorTiming::Available {
            system_relative_time_100ns: 10_000,
            compositor_to_publish: std::time::Duration::from_millis(1),
        }
    );
}

#[cfg(windows)]
#[rstest]
fn ordinary_activation_rejects_minimized_or_hidden_exact_targets() {
    assert!(exact_window_available_for_activation(
        true, true, false, 42, 42
    ));
    assert!(!exact_window_available_for_activation(
        true, true, true, 42, 42
    ));
    assert!(!exact_window_available_for_activation(
        true, false, false, 42, 42
    ));
    assert!(!exact_window_available_for_activation(
        true, true, false, 42, 43
    ));
}

#[cfg(windows)]
#[rstest]
fn locked_desktop_gate_prevents_each_platform_window_mutation() {
    let mutations = std::cell::Cell::new(0);

    let result = input_gated_window_mutation(
        || Err::<(), _>("desktop locked"),
        || {
            mutations.set(mutations.get() + 1);
            Ok(())
        },
    );

    assert_eq!(result, Err("desktop locked"));
    assert_eq!(mutations.get(), 0);
}

#[cfg(windows)]
#[rstest]
fn completed_background_action_reports_restore_failure_without_becoming_retryable() {
    let result = completed_action_result(
        &json!({"ok": true, "message": "clicked", "control": {"name": "OK"}}),
        Some(Err(super::UiaError::OperationFailed(
            "foreground changed".into(),
        ))),
    )
    .unwrap();

    assert_eq!(result["success"], true);
    assert_eq!(result["action_executed"], true);
    assert_eq!(result["foreground_restore"]["requested"], true);
    assert_eq!(result["foreground_restore"]["success"], false);
    assert_eq!(
        result["foreground_restore"]["message"],
        "foreground changed"
    );
}

#[cfg(windows)]
#[rstest]
fn backend_action_failure_remains_an_error_even_when_restore_succeeds() {
    let result = completed_action_result(
        &json!({"ok": false, "error": "not_found", "message": "control disappeared"}),
        Some(Ok(())),
    );

    assert!(matches!(result, Err(super::UiaError::StaleSnapshot(_))));
}

#[cfg(windows)]
#[rstest]
fn read_only_uia_retry_is_single_and_backend_failure_only() {
    let retries = std::cell::Cell::new(0);
    let recovered = retry_read_only_after_backend_failure(
        Err::<u32, _>(super::UiaError::BackendUnavailable("timed out".into())),
        || {
            retries.set(retries.get() + 1);
            Ok(42)
        },
    );
    assert_eq!(recovered.expect("read-only retry should recover"), 42);
    assert_eq!(retries.get(), 1);

    let invalid = retry_read_only_after_backend_failure(
        Err::<u32, _>(super::UiaError::InvalidTarget("closed".into())),
        || {
            retries.set(retries.get() + 1);
            Ok(7)
        },
    );
    assert!(matches!(invalid, Err(super::UiaError::InvalidTarget(_))));
    assert_eq!(retries.get(), 1);

    let terminal = retry_read_only_after_backend_failure(
        Err::<u32, _>(super::UiaError::OperationFailed(
            "provider rejected request".into(),
        )),
        || {
            retries.set(retries.get() + 1);
            Ok(7)
        },
    );
    assert!(matches!(terminal, Err(super::UiaError::OperationFailed(_))));
    assert_eq!(retries.get(), 1);
}

#[cfg(windows)]
#[rstest]
#[ignore = "requires DCC_CUA_TEST_WINDOW_HANDLE for an existing rendered window"]
fn persistent_wgc_captures_consecutive_real_frames() {
    let window_handle = std::env::var("DCC_CUA_TEST_WINDOW_HANDLE")
        .expect("DCC_CUA_TEST_WINDOW_HANDLE")
        .parse::<u64>()
        .expect("numeric HWND");
    let mut process_id = 0_u32;
    unsafe { GetWindowThreadProcessId(window_handle as usize as HWND, &mut process_id) };
    assert_ne!(process_id, 0, "resolve DCC_CUA_TEST_WINDOW_HANDLE owner");
    let mut capture =
        PersistentWgcCapture::new(process_id, window_handle).expect("persistent WGC session");
    let started = std::time::Instant::now();
    let (_, first_width, first_height) = capture
        .next_frame(std::time::Duration::from_secs(3))
        .expect("first WGC frame");
    let first_elapsed = started.elapsed();
    let second_started = std::time::Instant::now();
    let (_, second_width, second_height) = capture
        .next_frame(std::time::Duration::from_secs(3))
        .expect("second WGC frame");
    let second_elapsed = second_started.elapsed();
    assert_eq!((first_width, first_height), (second_width, second_height));
    assert!(first_width > 0 && first_height > 0);
    println!(
        "persistent WGC {first_width}x{first_height}: first={}ms second={}ms",
        first_elapsed.as_millis(),
        second_elapsed.as_millis()
    );
}

#[rstest]
#[case(0)]
#[case(1)]
#[case(-1)]
fn foreground_activation_attempt_records_only_documented_failure_error(#[case] api_return: i32) {
    use crate::contracts::{
        WindowsForegroundActivationAttempt as Attempt, WindowsForegroundActivationPhase as Phase,
    };
    for (phase, documented) in [
        (Phase::RestoreWindow, false),
        (Phase::RestoreTargetFrame, true),
        (Phase::InitialForegroundRequest, false),
        (Phase::NonTopmostRaise, true),
        (Phase::RaisedForegroundRequest, false),
        (Phase::AttachForegroundInput, true),
        (Phase::AttachTargetInput, true),
        (Phase::BringTargetToTop, false),
        (Phase::AttachedForegroundRequest, false),
        (Phase::DetachTargetInput, true),
        (Phase::DetachForegroundInput, true),
    ] {
        let attempt = Attempt::new(phase, api_return, Some(17), Some(5));
        assert_eq!(attempt.api_return, api_return);
        assert_eq!(
            attempt.os_error,
            (api_return == 0 && documented).then_some(5)
        );
    }
}

fn foreground_activation_platform_fixture() -> crate::WindowsForegroundActivationDiagnostic {
    serde_json::from_value(json!({
        "caller_process_id":101,"caller_thread_id":102,
        "target":{"process_id":42,"window_handle":77},
        "target_thread_id":43,"target_root_window_handle":77,"target_owner_window_handle":0,
        "initial_foreground":{"process_id":99,"window_handle":100},
        "final_foreground":{"process_id":99,"window_handle":100},
        "attempts":[{"phase":"restore_window","api_return":1},
            {"phase":"initial_foreground_request","api_return":0},
            {"phase":"non_topmost_raise","api_return":0,"os_error":5},
            {"phase":"detach_foreground_input","api_return":0,"related_thread_id":103,"os_error":87},
            {"phase":"restore_target_frame","api_return":1}],
        "foreground_poll_count":20
    })).unwrap()
}

#[cfg(windows)]
#[rstest]
fn embedded_webview_child_proof_is_narrow_and_fails_closed() {
    let _guard = policy_fixture_test_guard();
    let mut worker = UiaWorker::start().expect("start webview ownership fixture worker");
    let baseline = json!({
        "root_process_id": 42,
        "root_window_handle": 100,
        "ancestor_process_id": 900,
        "ancestor_window_handle": 200,
        "process_id": 900,
        "window_handle": 200,
        "process_name": "msedgewebview2",
        "native_root_matches": true,
        "native_is_child": true,
        "native_window_visible": true,
        "offscreen": false,
        "bounds_x": 10,
        "bounds_y": 20,
        "bounds_width": 120,
        "bounds_height": 40,
    });
    let mut evaluate = |facts: serde_json::Value| {
        evaluate_policy_fixture(
            &mut worker,
            json!({"operation":"verify_embedded_webview_child","facts":facts}),
        )
        .expect("webview ownership fixture response")["result"]
            .as_bool()
            .expect("boolean ownership result")
    };

    assert!(evaluate(baseline.clone()), "verified WebView2 child must be allowed");

    let mut foreign_process = baseline.clone();
    foreign_process["process_name"] = json!("unknown_embedded_process");
    assert!(!evaluate(foreign_process), "unrelated renderer process must be rejected");

    let mut detached = baseline.clone();
    detached["native_root_matches"] = json!(false);
    assert!(!evaluate(detached), "detached or reparented HWND must be rejected");

    let mut offscreen = baseline.clone();
    offscreen["offscreen"] = json!(true);
    assert!(!evaluate(offscreen), "offscreen target must be rejected");

    let mut invalid_bounds = baseline.clone();
    invalid_bounds["bounds_width"] = json!(0);
    assert!(!evaluate(invalid_bounds), "unverifiable bounds must be rejected");
}

#[cfg(windows)]
#[rstest]
fn semantic_root_activation_backend_checks_root_identity_and_focusability() {
    let _guard = policy_fixture_test_guard();
    let mut worker = UiaWorker::start().expect("start existing policy fixture worker");
    for (field, value, expected) in [
        ("ready", json!(true), true),
        ("process_id", json!(43), false),
        ("window_handle", json!(78), false),
        ("control_type", json!("ControlType.Pane"), false),
        ("keyboard_focusable", json!(false), false),
        ("enabled", json!(false), false),
        ("visible", json!(false), false),
        ("offscreen", json!(true), false),
        ("minimized", json!(true), false),
        ("same_root", json!(false), false),
    ] {
        let mut facts = json!({
            "ready":true,"expected_process_id":42,"expected_window_handle":77,
            "process_id":42,"window_handle":77,"control_type":"ControlType.Window",
            "keyboard_focusable":true,"enabled":true,"visible":true,
            "offscreen":false,"minimized":false,"same_root":true
        });
        facts[field] = value;
        let response = evaluate_policy_fixture(
            &mut worker,
            json!({"operation":"exact_root_focus_allowed", "facts":facts}),
        )
        .expect("exact-root focus guard fixture response");
        assert_eq!(response["ok"], true);
        assert_eq!(response["result"], expected, "guard field {field}");
    }
}

#[cfg(windows)]
#[rstest]
fn semantic_root_activation_high_bit_uia_handle_matches_only_its_native_low_bits() {
    let _guard = policy_fixture_test_guard();
    let mut worker = UiaWorker::start().expect("start existing policy fixture worker");
    let native_handle = 0x8000_0001_i64;
    let signed_uia_handle = i64::from(i32::MIN + 1);
    for (uia_handle, expected) in [(signed_uia_handle, true), (signed_uia_handle + 1, false)] {
        let facts = json!({
            "ready":true,"expected_process_id":42,"expected_window_handle":native_handle,
            "process_id":42,"window_handle":uia_handle,"control_type":"ControlType.Window",
            "keyboard_focusable":true,"enabled":true,"visible":true,
            "offscreen":false,"minimized":false,"same_root":true
        });
        let response = evaluate_policy_fixture(
            &mut worker,
            json!({"operation":"exact_root_focus_allowed", "facts":facts}),
        )
        .expect("signed UIA HWND fixture response");
        assert_eq!(response["ok"], true);
        assert_eq!(response["result"], expected, "UIA HWND {uia_handle}");
    }
}

#[rstest]
fn foreground_activation_platform_contract_roundtrips_final_detach_evidence() {
    let fixture = foreground_activation_platform_fixture();
    let value = serde_json::to_value(&fixture).unwrap();
    let recovered: crate::WindowsForegroundActivationDiagnostic =
        serde_json::from_value(value.clone()).unwrap();
    assert_eq!(recovered, fixture);
    assert_eq!(value["attempts"][0].get("os_error"), None);
    assert_eq!(value["attempts"][0]["phase"], "restore_window");
    assert_eq!(value["attempts"][3]["phase"], "detach_foreground_input");
    assert_eq!(value["attempts"][3]["os_error"], 87);
    assert_eq!(value["attempts"][4]["phase"], "restore_target_frame");
    assert!(!value.to_string().contains("title"));
}

#[rstest]
#[case("too_many_attempts")]
#[case("too_many_polls")]
#[case("unknown_phase")]
#[case("foreign_content")]
fn foreground_activation_platform_contract_refuses_unbounded_or_open_metadata(
    #[case] variant: &str,
) {
    let mut value = serde_json::to_value(foreground_activation_platform_fixture()).unwrap();
    match variant {
        "too_many_attempts" => value["attempts"] = json!(vec![value["attempts"][0].clone(); 17]),
        "too_many_polls" => value["foreground_poll_count"] = json!(21),
        "unknown_phase" => value["attempts"][0]["phase"] = json!("PRIVATE_BACKEND_MESSAGE"),
        "foreign_content" => value["window_title"] = json!("PRIVATE_TITLE"),
        _ => unreachable!(),
    }
    assert!(serde_json::from_value::<crate::WindowsForegroundActivationDiagnostic>(value).is_err());
}

#[cfg(windows)]
fn root_z_order_proves_unobscured(
    target_window_handle: u64,
    target_bounds: [i32; 4],
    roots: &[(u64, [i32; 4], bool)],
) -> bool {
    root_z_order_proof(target_window_handle, target_bounds, roots).is_ok()
}
