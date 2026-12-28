use super::*;
mod hover_only;
use rstest::rstest;
use std::{cell::RefCell, rc::Rc};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    VK_CONTROL, VK_LCONTROL, VK_MENU, VK_RSHIFT,
};

fn fence() -> WindowsPhysicalInputFence {
    WindowsPhysicalInputFence {
        target: UiaTarget {
            process_id: 42,
            window_handle: 99,
        },
        native_instance: ExactWindowPixelInstanceEvidence {
            process_creation_time_100ns: 7,
            window_thread_id: 8,
            window_class_hash: 9,
            owner_window_handle: 0,
        },
        native_window_bounds: [80, 80, 1500, 1400],
        native_visible_bounds: [80, 80, 1500, 1400],
        window_dpi: 240,
    }
}

type RecordedMutation = (bool, Vec<Event>, Option<(i32, i32)>);

fn check_physical_fence(
    fence: WindowsPhysicalInputFence,
    point: Option<(i32, i32)>,
    gate: impl FnMut() -> Result<(), UiaError>,
    interrupted: impl FnMut() -> bool,
    read_proof: impl FnOnce() -> Result<(ExactWindowPixelEvidence, bool, bool), Reason>,
    read_desktop: impl FnOnce() -> [i32; 4],
    read_final_state: impl FnOnce() -> Result<ExactWindowNativeState, Reason>,
) -> Result<(), Reason> {
    check_physical_fence_with_pre_gate(
        fence,
        point,
        true,
        gate,
        interrupted,
        read_proof,
        read_desktop,
        read_final_state,
    )
}

#[rstest]
#[case("uncovered", true)]
#[case("covered", false)]
#[case("unknown_proof", false)]
#[case("incomplete_enumeration", false)]
#[case("changed_instance", false)]
#[case("changed_bounds", false)]
fn partial_occlusion_click_requires_an_observed_and_current_native_target(
    #[case] scenario: &str,
    #[case] allowed: bool,
) {
    let mut backend = FakeBackend::new();
    backend.evidence.unobscured = false;
    backend.evidence.visibility_failure = Some(crate::VisibleWindowCaptureDiagnostic {
        reason: crate::VisibleWindowCaptureReason::RootOverlap,
        target_bounds: Some(fence().native_window_bounds),
        blocker_process_id: Some(123),
        blocker_window_handle: Some(456),
        blocker_bounds: Some([900, 900, 20, 20]),
        cloaked: Some(0),
        os_error: None,
        root_bounds_failure: None,
        desktop_target_failure: None,
    });
    match scenario {
        "covered" => backend.point_visible = false,
        "unknown_proof" => backend.evidence.visibility_failure = None,
        "incomplete_enumeration" => {
            backend.evidence.visibility_failure.as_mut().unwrap().reason =
                crate::VisibleWindowCaptureReason::RootEnumerationIncomplete;
        }
        "changed_instance" => backend.evidence.instance.process_creation_time_100ns += 1,
        "changed_bounds" => backend.state.bounds.as_mut().unwrap()[0] += 1,
        _ => {}
    }
    let result = run_click(
        &mut backend,
        fence(),
        (100, 100),
        1,
        WindowsPointerButton::Left,
        &[],
    );
    assert_eq!(result.is_ok(), allowed);
    if !allowed {
        assert!(backend.mutations.is_empty());
    }
    assert!(
        validate_physical_metadata(
            fence(),
            backend.evidence,
            backend.state,
            backend.desktop,
            None,
            true
        )
        .is_err()
    );
}

#[rstest]
#[case::pass_through(true, true)]
#[case::intercepts_immediately(false, false)]
#[case::intercepts_on_hover(true, false)]
fn overlapping_root_requires_fresh_point_proof_for_the_click_batch(
    #[case] before_move: bool,
    #[case] after_move: bool,
) {
    let mut backend = FakeBackend::new();
    let bounds = fence().native_visible_bounds;
    let roots = [
        (456, bounds, true),
        (fence().target.window_handle, bounds, true),
    ];
    let overlap =
        crate::visible_capture::root_z_order_proof(fence().target.window_handle, bounds, &roots)
            .unwrap_err();
    backend.evidence.unobscured = false;
    backend.evidence.visibility_failure = Some(*overlap.diagnostic);
    backend.point_visible = before_move;
    backend.point_visible_after_cursor = Some(after_move);

    let point = (100, 100);
    let result = run_click(
        &mut backend,
        fence(),
        point,
        1,
        WindowsPointerButton::Left,
        &[],
    );
    if before_move && after_move {
        let outcome = result.unwrap();
        assert!(outcome.delivery_completed && outcome.post_dispatch_validated);
        assert_eq!(outcome.inserted_events, 3);
    } else {
        let error = result.unwrap_err();
        assert_eq!(error.reason, Reason::TargetOccluded);
        assert_eq!(error.is_pre_dispatch(), !before_move);
        assert_eq!(error.outcome.inserted_events, 0);
        if before_move {
            assert_eq!(backend.mutations, [(false, vec![], Some(point))]);
        } else {
            assert!(backend.mutations.is_empty());
        }
    }
}

struct FakeBackend {
    rejection: Option<RejectedFenceDiagnostic>,
    evidence: ExactWindowPixelEvidence,
    state: ExactWindowNativeState,
    desktop: [i32; 4],
    locked: bool,
    point_visible: bool,
    point_visible_after_cursor: Option<bool>,
    check_count: usize,
    fail_check: Option<usize>,
    lose_identity_after_release: bool,
    dwm_change_at_check: Option<usize>,
    foreground_loss_at_check: Option<usize>,
    partial_mutation: Option<(usize, u32)>,
    /// Simulate one partial release-only cleanup batch without altering the
    /// recorded mutation count expected by existing cleanup tests.
    partial_cleanup: Option<u32>,
    interrupt_after_mutation: bool,
    interrupt_after_mutations: Option<usize>,
    pause_calls: usize,
    interrupt_after_pause_calls: Option<usize>,
    mutations: Vec<RecordedMutation>,
    trace: Rc<RefCell<Vec<&'static str>>>,
    clock: u64,
    held_modifiers: Vec<u16>,
}

impl FakeBackend {
    fn new() -> Self {
        let fence = fence();
        Self {
            rejection: None,
            evidence: ExactWindowPixelEvidence {
                process_id: 42,
                window_handle: 99,
                bounds: fence.native_window_bounds,
                visible_bounds: fence.native_visible_bounds,
                dpi: 240,
                visible: true,
                minimized: false,
                unobscured: true,
                visibility_failure: None,
                instance: fence.native_instance,
            },
            state: ExactWindowNativeState {
                process_id: 42,
                window_handle: 99,
                bounds: Some(fence.native_window_bounds),
                visible_bounds: Some(fence.native_visible_bounds),
                dpi: 240,
                visible: true,
                minimized: false,
                maximized: false,
                foreground: true,
                instance: fence.native_instance,
            },
            desktop: [0, 0, 3840, 2400],
            locked: false,
            point_visible: true,
            point_visible_after_cursor: None,
            check_count: 0,
            fail_check: None,
            lose_identity_after_release: false,
            dwm_change_at_check: None,
            foreground_loss_at_check: None,
            partial_mutation: None,
            partial_cleanup: None,
            interrupt_after_mutation: false,
            interrupt_after_mutations: None,
            pause_calls: 0,
            interrupt_after_pause_calls: None,
            mutations: Vec::new(),
            trace: Rc::new(RefCell::new(Vec::new())),
            clock: 0,
            held_modifiers: Vec::new(),
        }
    }
}

impl InputBackend for FakeBackend {
    fn rejection_diagnostic(&self) -> Option<RejectedFenceDiagnostic> {
        self.rejection.clone()
    }

    fn check(
        &mut self,
        fence: WindowsPhysicalInputFence,
        point: Option<(i32, i32)>,
    ) -> Result<(), Reason> {
        self.trace.borrow_mut().push("check");
        self.check_count += 1;
        if self.interrupted() {
            return Err(Reason::Interrupted);
        }
        if self.dwm_change_at_check == Some(self.check_count) {
            self.evidence.visible_bounds[0] += 1;
        }
        if self.foreground_loss_at_check == Some(self.check_count) {
            self.state.foreground = false;
        }
        if self.locked {
            return Err(Reason::DesktopUnavailable);
        }
        if self.lose_identity_after_release
            && self
                .mutations
                .last()
                .is_some_and(|(_, events, _)| matches!(events.as_slice(), [Event::Mouse(_, true)]))
        {
            return Err(Reason::InstanceChanged);
        }
        if self.fail_check == Some(self.check_count) {
            return Err(Reason::InstanceChanged);
        }
        validate_physical_metadata(
            fence,
            self.evidence,
            self.state,
            self.desktop,
            point,
            self.point_visible,
        )
    }
    fn mutate(
        &mut self,
        fence: WindowsPhysicalInputFence,
        point: Option<(i32, i32)>,
        events: &[Event],
        cursor: Option<(i32, i32)>,
        cleanup_only: bool,
    ) -> Result<MutationReceipt, Reason> {
        let trace = Rc::clone(&self.trace);
        let requested = events.len() as u32;
        let is_partial_cleanup = cleanup_only && self.partial_cleanup.is_some();
        let inserted = if is_partial_cleanup {
            self.partial_cleanup.unwrap()
        } else {
            self.partial_mutation
                .filter(|(index, _)| *index == self.mutations.len())
                .map_or(requested, |(_, inserted)| inserted)
        };
        let result = final_physical_boundary(
            cleanup_only,
            cursor.is_none() && !events.is_empty() && events.iter().all(|event| event.is_release()),
            || self.check(fence, point),
            || {
                if !cleanup_only {
                    assert_eq!(
                        trace.borrow().last(),
                        Some(&"check"),
                        "the same final boundary must directly precede every mutation"
                    );
                }
                trace.borrow_mut().push(if cleanup_only {
                    "release_cleanup"
                } else if cursor.is_some() {
                    "SetCursorPos"
                } else {
                    "SendInput"
                });
                MutationReceipt {
                    requested,
                    inserted,
                    cursor_attempted: cursor.is_some(),
                    cursor_succeeded: cursor.is_some(),
                }
            },
        );
        if result.is_ok() {
            self.mutations.push((cleanup_only, events.to_vec(), cursor));
            if cursor.is_some()
                && let Some(visible) = self.point_visible_after_cursor
            {
                self.point_visible = visible;
            }
        }
        result
    }
    fn interrupted(&mut self) -> bool {
        (self.interrupt_after_mutation && !self.mutations.is_empty())
            || self
                .interrupt_after_mutations
                .is_some_and(|count| self.mutations.len() >= count)
            || self
                .interrupt_after_pause_calls
                .is_some_and(|count| self.pause_calls >= count)
    }
    fn elapsed_ms(&self) -> u64 {
        self.clock
    }
    fn pause(&mut self, milliseconds: u64) {
        self.trace.borrow_mut().push("pause");
        self.pause_calls += 1;
        self.clock += milliseconds;
    }
    fn modifier_already_down(&mut self, key: u16) -> bool {
        self.held_modifiers.contains(&key)
    }
}

#[rstest]
fn scroll_is_bounded_signed_and_fenced_per_detent() {
    let mut backend = FakeBackend::new();
    let outcome = run_scroll(&mut backend, fence(), (100, 100), (0, -3), &[]).unwrap();
    assert!(outcome.delivery_completed && outcome.post_dispatch_validated);
    assert_eq!(outcome.native_batches.len(), 3);
    assert_eq!(backend.mutations.len(), 4);
    assert!(
        backend.mutations[1..]
            .iter()
            .all(|m| m.1 == [Event::Wheel(120, false)])
    );
    for axis in [(0, 0), (1, 1), (0, 13), (i32::MIN, 0)] {
        let mut rejected = FakeBackend::new();
        assert!(run_scroll(&mut rejected, fence(), (100, 100), axis, &[]).is_err());
        assert!(rejected.mutations.is_empty());
    }
}

#[rstest]
fn physical_drag_preflights_the_whole_path_before_button_down_and_fences_each_move() {
    let mut backend = FakeBackend::new();
    let points = [(100, 100), (120, 110), (140, 120)];
    let outcome = run_drag(
        &mut backend,
        fence(),
        &points,
        40,
        WindowsPointerButton::Left,
        &[],
    )
    .unwrap();
    assert_eq!(outcome.operation, WindowsGuardedInputOperation::Drag);
    assert!(outcome.delivery_completed && outcome.post_dispatch_validated);
    assert_eq!(outcome.requested_events, 4);
    assert_eq!(outcome.inserted_events, 4);
    assert_eq!(outcome.cleanup_requested_events, 0);
    assert_eq!(backend.mutations[0], (false, vec![], Some(points[0])));
    assert_eq!(
        backend.mutations[1].1,
        vec![Event::Mouse(WindowsPointerButton::Left, false)]
    );
    assert_eq!(backend.mutations[2].1, vec![Event::Move(120, 110)]);
    assert_eq!(backend.mutations[3].1, vec![Event::Move(140, 120)]);
    assert_eq!(
        backend.mutations[4].1,
        vec![Event::Mouse(WindowsPointerButton::Left, true)]
    );
    assert!(
        backend
            .trace
            .borrow()
            .iter()
            .take(points.len())
            .all(|event| *event == "check")
    );
    assert_eq!(backend.clock, 40);
}

#[rstest]
fn physical_shift_left_drag_holds_shift_until_after_button_up() {
    let mut backend = FakeBackend::new();
    let shift = checked_keys(&["shift".into()], true).unwrap()[0];
    let outcome = run_drag(
        &mut backend,
        fence(),
        &[(100, 100), (120, 110)],
        40,
        WindowsPointerButton::Left,
        &["shift".into()],
    )
    .unwrap();
    assert!(outcome.delivery_completed && outcome.post_dispatch_validated);
    assert_eq!(outcome.requested_events, 5);
    assert_eq!(outcome.inserted_events, 5);
    assert_eq!(outcome.cleanup_requested_events, 0);
    assert_eq!(backend.mutations[0], (false, vec![], Some((100, 100))));
    assert_eq!(
        backend.mutations[1].1,
        vec![
            Event::Key(shift, false),
            Event::Mouse(WindowsPointerButton::Left, false)
        ]
    );
    assert_eq!(backend.mutations[2].1, vec![Event::Move(120, 110)]);
    assert_eq!(
        backend.mutations[3].1,
        vec![
            Event::Mouse(WindowsPointerButton::Left, true),
            Event::Key(shift, true)
        ]
    );
    assert_eq!(backend.mutations.len(), 4);
}

#[rstest]
#[case("repeated_shift", WindowsPointerButton::Left, vec!["shift".into(), "SHIFT".into()])]
#[case("unknown", WindowsPointerButton::Left, vec!["unknown".into()])]
fn physical_drag_rejects_unsupported_modifiers_before_any_input(
    #[case] _name: &str,
    #[case] button: WindowsPointerButton,
    #[case] modifiers: Vec<String>,
) {
    let mut backend = FakeBackend::new();
    let error = run_drag(
        &mut backend,
        fence(),
        &[(100, 100), (140, 120)],
        40,
        button,
        &modifiers,
    )
    .unwrap_err();
    assert_eq!(error.reason, Reason::InvalidRequest);
    assert!(error.is_pre_dispatch());
    assert!(backend.mutations.is_empty());
}

#[rstest]
#[case("instance", 0, 0)]
#[case("interrupt", 2, 2)]
#[case("partial_shift_down", 1, 1)]
fn physical_shift_drag_release_covers_only_owned_inputs(
    #[case] variant: &str,
    #[case] cleanup_requested: u32,
    #[case] cleanup_inserted: u32,
) {
    let mut backend = FakeBackend::new();
    match variant {
        // Preflight x2, cursor move, Shift-down + button-down, then move fence.
        "instance" => backend.fail_check = Some(4),
        "interrupt" => backend.interrupt_after_mutations = Some(2),
        "partial_shift_down" => backend.partial_mutation = Some((1, 1)),
        _ => unreachable!(),
    }
    let shift = checked_keys(&["shift".into()], true).unwrap()[0];
    let error = run_drag(
        &mut backend,
        fence(),
        &[(100, 100), (140, 120)],
        1,
        WindowsPointerButton::Left,
        &["shift".into()],
    )
    .unwrap_err();
    assert!(!error.outcome.delivery_completed);
    assert_eq!(error.outcome.cleanup_requested_events, cleanup_requested);
    assert_eq!(error.outcome.cleanup_inserted_events, cleanup_inserted);
    let cleanup_batches: Vec<_> = backend
        .mutations
        .iter()
        .filter(|(cleanup, _, _)| *cleanup)
        .map(|(_, events, cursor)| (events, cursor))
        .collect();
    let owned_release = vec![
        Event::Mouse(WindowsPointerButton::Left, true),
        Event::Key(shift, true),
    ];
    match variant {
        "interrupt" => assert_eq!(cleanup_batches, [(&owned_release, &None)]),
        "partial_shift_down" => {
            assert_eq!(cleanup_batches, [(&vec![Event::Key(shift, true)], &None)])
        }
        _ => assert!(cleanup_batches.is_empty()),
    }
}

#[rstest]
#[case("move_fence")]
#[case("move_partial")]
fn physical_shift_drag_mid_hold_failure_releases_shift_and_button(#[case] variant: &str) {
    let mut backend = FakeBackend::new();
    match variant {
        "move_fence" => backend.fail_check = Some(5),
        "move_partial" => backend.partial_mutation = Some((2, 0)),
        _ => unreachable!(),
    }
    let shift = checked_keys(&["shift".into()], true).unwrap()[0];
    let error = run_drag(
        &mut backend,
        fence(),
        &[(100, 100), (140, 120)],
        1,
        WindowsPointerButton::Left,
        &["shift".into()],
    )
    .unwrap_err();
    assert!(!error.outcome.delivery_completed);
    assert_eq!(error.outcome.cleanup_requested_events, 2);
    assert_eq!(error.outcome.cleanup_inserted_events, 2);
    assert_eq!(
        backend.mutations.last().unwrap(),
        &(
            true,
            vec![
                Event::Mouse(WindowsPointerButton::Left, true),
                Event::Key(shift, true)
            ],
            None
        )
    );
    assert_eq!(
        backend
            .mutations
            .iter()
            .filter(|(cleanup, _, _)| *cleanup)
            .count(),
        1
    );
}

#[rstest]
#[case("later_point")]
#[case("outside")]
#[case("too_many")]
#[case("same_point")]
#[case("duration")]
fn physical_drag_invalid_or_unproven_path_never_moves_or_presses(#[case] variant: &str) {
    let mut backend = FakeBackend::new();
    let mut points = vec![(100, 100), (140, 120)];
    let mut duration = 40;
    match variant {
        "later_point" => backend.fail_check = Some(2),
        "outside" => points[1] = (3000, 120),
        "too_many" => points = vec![(100, 100); 202],
        "same_point" => points[1] = points[0],
        "duration" => duration = 10_001,
        _ => unreachable!(),
    }
    let error = run_drag(
        &mut backend,
        fence(),
        &points,
        duration,
        WindowsPointerButton::Left,
        &[],
    )
    .unwrap_err();
    assert!(error.is_pre_dispatch());
    assert!(backend.mutations.is_empty());
}

#[rstest]
#[case("instance")]
#[case("interrupt")]
#[case("partial_move")]
#[case("partial_up")]
#[case("dwm_motion")]
#[case("foreground_loss")]
fn physical_drag_mid_hold_failure_sends_only_one_owned_button_release(#[case] variant: &str) {
    let mut backend = FakeBackend::new();
    match variant {
        // Two path preflights, cursor move, button-down, then first motion fence.
        "instance" => backend.fail_check = Some(5),
        "interrupt" => backend.interrupt_after_mutations = Some(2),
        "partial_move" => backend.partial_mutation = Some((2, 0)),
        "partial_up" => backend.partial_mutation = Some((3, 0)),
        "dwm_motion" => backend.dwm_change_at_check = Some(5),
        "foreground_loss" => backend.foreground_loss_at_check = Some(5),
        _ => unreachable!(),
    }
    let error = run_drag(
        &mut backend,
        fence(),
        &[(100, 100), (140, 120)],
        1,
        WindowsPointerButton::Left,
        &[],
    )
    .unwrap_err();
    assert!(!error.outcome.delivery_completed);
    assert_eq!(error.outcome.cleanup_requested_events, 1);
    assert_eq!(error.outcome.cleanup_inserted_events, 1);
    assert_eq!(
        backend.mutations.last().unwrap(),
        &(
            true,
            vec![Event::Mouse(WindowsPointerButton::Left, true)],
            None
        )
    );
    assert_eq!(
        backend
            .mutations
            .iter()
            .filter(|(cleanup, _, _)| *cleanup)
            .count(),
        1
    );
}

#[rstest]
fn physical_drag_failed_button_down_does_not_release_an_unowned_button() {
    let mut backend = FakeBackend::new();
    backend.partial_mutation = Some((1, 0));
    let error = run_drag(
        &mut backend,
        fence(),
        &[(100, 100), (140, 120)],
        1,
        WindowsPointerButton::Left,
        &[],
    )
    .unwrap_err();
    assert_eq!(error.outcome.cleanup_requested_events, 0);
    assert_eq!(backend.mutations.len(), 2);
}

#[rstest]
fn physical_drag_final_identity_drift_is_not_reported_as_completed() {
    let mut backend = FakeBackend::new();
    // Inject on release, regardless of how many wait slices were required.
    backend.lose_identity_after_release = true;
    let error = run_drag(
        &mut backend,
        fence(),
        &[(100, 100), (140, 120)],
        1,
        WindowsPointerButton::Left,
        &[],
    )
    .unwrap_err();
    assert_eq!(error.reason, Reason::InstanceChanged);
    assert_eq!(error.outcome.inserted_events, 3);
    assert!(!error.outcome.delivery_completed);
    assert_eq!(error.outcome.cleanup_requested_events, 0);
}

#[rstest]
#[case("creation")]
#[case("thread")]
#[case("class")]
#[case("owner")]
#[case("pid")]
#[case("hwnd")]
#[case("bounds")]
#[case("dwm_bounds")]
#[case("dpi")]
#[case("hidden")]
#[case("minimized")]
#[case("foreground")]
#[case("occluded")]
#[case("locked")]
#[case("outside_desktop")]
#[case("point")]
#[case("late_instance")]
#[case("late_bounds")]
#[case("late_dpi")]
#[case("late_dwm_bounds")]
#[case("unavailable_dwm_bounds")]
fn physical_input_fence_refuses_wrong_metadata_before_any_dispatch(#[case] scenario: &str) {
    let mut backend = FakeBackend::new();
    let mut point = (100, 100);
    match scenario {
        "creation" => backend.evidence.instance.process_creation_time_100ns += 1,
        "thread" => backend.evidence.instance.window_thread_id += 1,
        "class" => backend.evidence.instance.window_class_hash += 1,
        "owner" => backend.evidence.instance.owner_window_handle += 1,
        "pid" => backend.evidence.process_id += 1,
        "hwnd" => backend.evidence.window_handle += 1,
        "bounds" => backend.evidence.bounds[0] += 1,
        "dwm_bounds" => backend.evidence.visible_bounds[0] += 1,
        "dpi" => backend.evidence.dpi += 1,
        "hidden" => backend.evidence.visible = false,
        "minimized" => backend.state.minimized = true,
        "foreground" => backend.state.foreground = false,
        "occluded" => backend.evidence.unobscured = false,
        "locked" => backend.locked = true,
        "outside_desktop" => backend.desktop[2] = 100,
        "point" => point = (1, 1),
        "late_instance" => backend.state.instance.process_creation_time_100ns += 1,
        "late_bounds" => backend.state.bounds = Some([81, 80, 1500, 1400]),
        "late_dpi" => backend.state.dpi += 1,
        "late_dwm_bounds" => backend.state.visible_bounds.as_mut().unwrap()[0] += 1,
        "unavailable_dwm_bounds" => backend.state.visible_bounds = None,
        _ => unreachable!(),
    }
    let error = run_click(
        &mut backend,
        fence(),
        point,
        1,
        WindowsPointerButton::Left,
        &[],
    )
    .unwrap_err();
    assert!(error.is_pre_dispatch());
    assert_eq!(error.outcome.inserted_events, 0);
    assert!(backend.mutations.is_empty());
}

#[rstest]
fn physical_input_fence_click_checks_each_actual_mutation_and_reports_delivery_only() {
    let mut backend = FakeBackend::new();
    let outcome = run_click(
        &mut backend,
        fence(),
        (100, 100),
        2,
        WindowsPointerButton::Left,
        &["Control".into()],
    )
    .unwrap();
    assert_eq!(
        *backend.trace.borrow(),
        vec![
            "check",
            "SetCursorPos",
            "check",
            "SendInput",
            "check",
            "SendInput",
            "pause",
            "check",
            "SendInput",
            "release_cleanup",
            "check"
        ]
    );
    assert!(outcome.delivery_completed && outcome.post_dispatch_validated);
    assert!(outcome.fresh_observation_required);
    assert_eq!(outcome.requested_events, 7);
    assert_eq!(outcome.cleanup_requested_events, 1);
}

#[rstest]
#[case("click")]
#[case("double_click")]
#[case("right_click")]
#[case("toggle")]
#[case("keypress")]
#[case("keyboard_shortcut")]
#[case("type")]
#[case("type_chars")]
fn physical_input_fence_dwm_motion_refuses_every_supported_dispatch_family(#[case] action: &str) {
    let mut backend = FakeBackend::new();
    backend.evidence.visible_bounds[0] += 1;
    let error = match action {
        "click" | "double_click" | "right_click" | "toggle" => run_click(
            &mut backend,
            fence(),
            (100, 100),
            if action == "double_click" { 2 } else { 1 },
            if action == "right_click" {
                WindowsPointerButton::Right
            } else {
                WindowsPointerButton::Left
            },
            &[],
        ),
        "keypress" => run_keypress(&mut backend, fence(), &["A".into()], None),
        "keyboard_shortcut" => run_keypress(
            &mut backend,
            fence(),
            &["Control".into(), "F6".into()],
            None,
        ),
        "type" | "type_chars" => run_text_with_delay(&mut backend, fence(), "aurora", 0),
        _ => unreachable!(),
    }
    .unwrap_err();
    assert_eq!(error.reason, Reason::BoundsChanged);
    assert!(error.is_pre_dispatch());
    assert!(backend.mutations.is_empty());
}

#[rstest]
fn physical_input_fence_dwm_motion_after_keyhold_sends_only_owned_release() {
    let mut backend = FakeBackend::new();
    backend.dwm_change_at_check = Some(2);
    let error = run_keypress(&mut backend, fence(), &["A".into()], Some(20)).unwrap_err();
    assert_eq!(error.reason, Reason::BoundsChanged);
    assert_eq!(backend.mutations.len(), 2);
    assert_eq!(backend.mutations[0].1, vec![Event::Key(0x41, false)]);
    assert_eq!(
        backend.mutations[1],
        (true, vec![Event::Key(0x41, true)], None)
    );
    assert_eq!(error.outcome.cleanup_inserted_events, 1);
}

#[rstest]
#[case(false)]
#[case(true)]
fn physical_input_fence_final_dwm_read_after_slow_proof_refuses_motion_or_missing_metadata(
    #[case] unavailable: bool,
) {
    let backend = FakeBackend::new();
    let trace = RefCell::new(Vec::new());
    let dispatched = std::cell::Cell::new(false);
    let result = final_physical_boundary(
        false,
        false,
        || {
            check_physical_fence(
                fence(),
                None,
                || Ok(()),
                || false,
                || {
                    trace.borrow_mut().push("slow occlusion proof");
                    Ok((backend.evidence, true, false))
                },
                || backend.desktop,
                || {
                    trace.borrow_mut().push("final actual DWM read");
                    let mut final_state = backend.state;
                    if unavailable {
                        final_state.visible_bounds = None;
                    } else {
                        final_state.visible_bounds.as_mut().unwrap()[0] += 1;
                    }
                    Ok(final_state)
                },
            )
        },
        || {
            dispatched.set(true);
        },
    );
    assert_eq!(result, Err(Reason::BoundsChanged));
    assert!(!dispatched.get());
    assert_eq!(
        *trace.borrow(),
        ["slow occlusion proof", "final actual DWM read"]
    );
}

#[rstest]
fn physical_input_fence_changed_after_wait_sends_only_owned_modifier_cleanup() {
    let mut backend = FakeBackend::new();
    backend.fail_check = Some(4);
    let error = run_click(
        &mut backend,
        fence(),
        (100, 100),
        2,
        WindowsPointerButton::Left,
        &["Control".into()],
    )
    .unwrap_err();
    assert!(!error.is_pre_dispatch());
    assert_eq!(error.reason, Reason::InstanceChanged);
    assert_eq!(backend.mutations.len(), 4);
    assert_eq!(
        backend.mutations.last().unwrap().1,
        vec![Event::Key(0x11, true)]
    );
    assert!(backend.mutations.last().unwrap().0);
    assert_eq!(error.outcome.cleanup_inserted_events, 1);
}

#[rstest]
#[case(false)]
#[case(true)]
fn physical_input_fence_partial_key_or_unicode_batch_releases_only_inserted_down(
    #[case] text: bool,
) {
    let mut backend = FakeBackend::new();
    backend.partial_mutation = Some((0, 1));
    let error = if text {
        run_text_with_delay(&mut backend, fence(), "Hi", 0)
    } else {
        run_keypress(&mut backend, fence(), &["Control".into(), "A".into()], None)
    }
    .unwrap_err();
    assert_eq!(error.reason, Reason::InjectionIncomplete);
    assert_eq!(error.outcome.inserted_events, 1);
    assert_eq!(error.outcome.cleanup_requested_events, 1);
    assert_eq!(backend.mutations.len(), 2);
    assert!(backend.mutations[1].0);
    assert!(
        backend.mutations[1]
            .1
            .iter()
            .all(|event| event.is_release())
    );
    assert_eq!(
        backend.mutations[1].1,
        vec![if text {
            Event::Unicode('H' as u16, true)
        } else {
            Event::Key(0x11, true)
        }]
    );
}

#[rstest]
#[case(false)]
#[case(true)]
fn physical_input_fence_keyhold_failure_cleans_up_without_new_input(#[case] interrupt: bool) {
    let mut backend = FakeBackend::new();
    if interrupt {
        backend.interrupt_after_mutation = true;
    } else {
        backend.fail_check = Some(2);
    }
    let error = run_keypress(
        &mut backend,
        fence(),
        &["Control".into(), "A".into()],
        Some(20),
    )
    .unwrap_err();
    assert_eq!(
        error.reason,
        if interrupt {
            Reason::Interrupted
        } else {
            Reason::InstanceChanged
        }
    );
    assert_eq!(backend.mutations.len(), 2);
    assert_eq!(
        backend.mutations[1].1,
        vec![Event::Key(0x41, true), Event::Key(0x11, true)]
    );
    assert!(backend.mutations[1].0);
}

fn text_events(text: &str) -> Result<Vec<Event>, Reason> {
    if text.is_empty() || text.encode_utf16().count() > 4096 {
        return Err(Reason::InvalidRequest);
    }
    let mut result = Vec::new();
    let mut previous_cr = false;
    for character in text.chars() {
        if character == '\n' && previous_cr {
            previous_cr = false;
            continue;
        }
        previous_cr = character == '\r';
        push_text_char_events(character, &mut result);
    }
    Ok(result)
}

#[rstest]
fn physical_input_fence_keyhold_and_unicode_text_use_local_balanced_events() {
    let mut backend = FakeBackend::new();
    let outcome = run_keypress(&mut backend, fence(), &["W".into()], Some(35)).unwrap();
    assert_eq!(backend.clock, 35);
    assert_eq!(outcome.inserted_events, 1);
    assert_eq!(outcome.cleanup_inserted_events, 1);
    assert!(outcome.delivery_completed);
    assert_eq!(
        text_events("a\r\n😀").unwrap(),
        vec![
            Event::Unicode(97, false),
            Event::Unicode(97, true),
            Event::Key(VK_RETURN, false),
            Event::Key(VK_RETURN, true),
            Event::Unicode(0xd83d, false),
            Event::Unicode(0xd83d, true),
            Event::Unicode(0xde00, false),
            Event::Unicode(0xde00, true)
        ]
    );
}

#[rstest]
#[case("complete")]
#[case("interrupt")]
#[case("instance")]
#[case("foreground")]
#[case("occluded")]
fn physical_input_fence_shift_movement_releases_every_owned_key(#[case] scenario: &str) {
    let mut backend = FakeBackend::new();
    match scenario {
        "interrupt" => backend.interrupt_after_mutation = true,
        "instance" => backend.fail_check = Some(2),
        "foreground" => backend.foreground_loss_at_check = Some(2),
        "occluded" => backend.evidence.unobscured = false,
        _ => {}
    }
    let result = run_keypress(
        &mut backend,
        fence(),
        &["Shift".into(), "W".into(), "A".into()],
        Some(35),
    );
    assert_eq!(result.is_ok(), scenario == "complete");
    if scenario == "occluded" {
        assert!(backend.mutations.is_empty());
        return;
    }
    assert_eq!(
        backend.mutations[0].1,
        vec![
            Event::Key(0x10, false),
            Event::Key(0x57, false),
            Event::Key(0x41, false),
        ]
    );
    let cleanup = backend.mutations.last().unwrap();
    assert!(cleanup.0);
    assert_eq!(
        cleanup.1,
        vec![
            Event::Key(0x41, true),
            Event::Key(0x57, true),
            Event::Key(0x10, true),
        ]
    );
    if scenario == "complete" {
        assert_eq!(backend.clock, 35);
    }
}

#[rstest]
#[case(1600)]
#[case(2400)]
fn physical_input_fence_long_shift_hold_keeps_twenty_ms_checks_and_key_release(
    #[case] duration: u64,
) {
    let mut backend = FakeBackend::new();
    let outcome = run_keypress(
        &mut backend,
        fence(),
        &["Shift".into(), "W".into()],
        Some(duration),
    )
    .unwrap();
    assert!(outcome.delivery_completed);
    assert_eq!(backend.clock, duration);
    assert!(backend.check_count >= duration as usize / 20);
    assert_eq!(
        backend.mutations[0].1,
        vec![Event::Key(0x10, false), Event::Key(0x57, false)]
    );
    assert_eq!(
        backend.mutations.last().unwrap().1,
        vec![Event::Key(0x57, true), Event::Key(0x10, true)]
    );
}

#[rstest]
fn physical_input_fence_post_dispatch_drift_is_not_reported_as_completed() {
    let mut backend = FakeBackend::new();
    backend.fail_check = Some(2);
    let error = run_text_with_delay(&mut backend, fence(), "a", 0).unwrap_err();
    assert!(error.outcome.mutation_attempted);
    assert_eq!(error.outcome.inserted_events, 2);
    assert!(!error.outcome.delivery_completed || error.outcome.post_dispatch_validated);
    assert!(!error.outcome.post_dispatch_validated);
    assert_eq!(backend.mutations.len(), 1);
}

#[rstest]
fn physical_input_fence_cleanup_cannot_be_used_to_send_down_move_or_text() {
    let mut backend = FakeBackend::new();
    for event in [
        Event::Key(65, false),
        Event::Unicode(65, false),
        Event::Mouse(WindowsPointerButton::Left, false),
        Event::Move(100, 100),
    ] {
        assert!(matches!(
            backend.mutate(fence(), None, &[event], None, true),
            Err(Reason::InvalidRequest)
        ));
    }
    assert!(matches!(
        backend.mutate(fence(), None, &[], Some((100, 100)), true),
        Err(Reason::InvalidRequest)
    ));
    assert!(backend.mutations.is_empty());
}

#[rstest]
fn physical_input_fence_invalid_requests_cannot_enter_native_boundaries() {
    let mut backend = FakeBackend::new();
    assert!(
        run_click(
            &mut backend,
            fence(),
            (100, 100),
            3,
            WindowsPointerButton::Left,
            &[]
        )
        .is_err()
    );
    assert!(
        run_click(
            &mut backend,
            fence(),
            (100, 100),
            1,
            WindowsPointerButton::Left,
            &["unsupported".into()]
        )
        .is_err()
    );
    assert!(run_keypress(&mut backend, fence(), &["W".into()], Some(60_001)).is_err());
    assert!(
        run_keypress(
            &mut backend,
            fence(),
            &["Control".into(), "ctrl".into()],
            None
        )
        .is_err()
    );
    assert!(run_text_with_delay(&mut backend, fence(), &"a".repeat(4097), 0).is_err());
    assert!(run_text_with_delay(&mut backend, fence(), "hi", 201).is_err());
    assert!(backend.mutations.is_empty());
    assert_eq!(backend.check_count, 0);
}

#[rstest]
fn streaming_text_emits_line_by_line_chunks_and_newline_pauses() {
    let mut backend = FakeBackend::new();
    let outcome = run_text_with_delay(&mut backend, fence(), "Hello world!\nLine two", 20)
        .expect("streaming multiline text succeeds");
    assert!(outcome.delivery_completed);
    // "Hello wo", "rld!", "\n", "Line two" => 4 distinct chunk mutations.
    assert_eq!(backend.mutations.len(), 4);
    assert!(
        backend.mutations[2]
            .1
            .contains(&Event::Key(VK_RETURN, false))
    );
    assert!(
        backend.mutations[2]
            .1
            .contains(&Event::Key(VK_RETURN, true))
    );
}

#[rstest]
fn streaming_text_rejects_pacing_that_exceeds_the_total_budget_before_any_mutation() {
    let mut backend = FakeBackend::new();
    // 4096 newlines at delay_ms=200 would pause for 819.2s under the old code.
    let dense = "\n".repeat(4096);
    let err = run_text_with_delay(&mut backend, fence(), &dense, 200)
        .expect_err("newline-dense pacing must be rejected up front");
    assert_eq!(err.reason, Reason::InvalidRequest);
    assert!(backend.mutations.is_empty(), "no input may be delivered");

    // Alternating single-char/newline lines flush a partial chunk per line,
    // producing two pauses per line. A char-count-only estimate would treat
    // this as one chunk per eight chars and let ~40s of pacing through.
    let mut backend = FakeBackend::new();
    let alternating = "a\n".repeat(100);
    let err = run_text_with_delay(&mut backend, fence(), &alternating, 200)
        .expect_err("alternating text must also respect the total budget");
    assert_eq!(err.reason, Reason::InvalidRequest);
    assert!(backend.mutations.is_empty(), "no input may be delivered");
}

#[rstest]
fn streaming_text_accepts_pacing_within_the_total_budget() {
    let mut backend = FakeBackend::new();
    let outcome = run_text_with_delay(&mut backend, fence(), "Hello\nWorld", 50)
        .expect("bounded streaming text succeeds");
    assert!(outcome.delivery_completed);
    assert_eq!(backend.mutations.len(), 3);
}

#[rstest]
fn streaming_pause_stops_when_interrupted_mid_pause() {
    // 24 chars => three 8-char chunks, each followed by a 200ms pause. The
    // old code slept 200ms in one uninterruptible call; pacing now slices the
    // pause into 20ms steps and rechecks the flag between slices. A mid-pause
    // cancel must abort before the remaining chunks are delivered.
    let mut backend = FakeBackend::new();
    backend.interrupt_after_pause_calls = Some(2);
    let err = run_text_with_delay(&mut backend, fence(), "abcdefghijklmnopqrstuvwx", 200)
        .expect_err("interrupt during a pacing pause must abort delivery");
    assert_eq!(err.reason, Reason::Interrupted);
    assert_eq!(
        backend.mutations.len(),
        1,
        "only the first chunk may be delivered before the mid-pause cancel"
    );
    assert!(
        backend.pause_calls < 10,
        "the pause must stop early, not sleep through all 200ms slices"
    );
}

#[rstest]
#[case(false)]
#[case(true)]
fn physical_input_fence_actual_query_sequence_rechecks_lock_after_proof_before_dispatch(
    #[case] lock_after_proof: bool,
) {
    let backend = FakeBackend::new();
    let trace = RefCell::new(Vec::new());
    let gates = std::cell::Cell::new(0);
    let result = final_physical_boundary(
        false,
        false,
        || {
            check_physical_fence(
                fence(),
                Some((100, 100)),
                || {
                    trace.borrow_mut().push("gate");
                    gates.set(gates.get() + 1);
                    if lock_after_proof && gates.get() == 2 {
                        Err(UiaError::OperationFailed("locked".into()))
                    } else {
                        Ok(())
                    }
                },
                || {
                    trace.borrow_mut().push("interrupt");
                    false
                },
                || {
                    trace.borrow_mut().push("proof");
                    Ok((backend.evidence, true, false))
                },
                || {
                    trace.borrow_mut().push("desktop");
                    backend.desktop
                },
                || {
                    trace.borrow_mut().push("final_native_state");
                    Ok(backend.state)
                },
            )
        },
        || trace.borrow_mut().push("SendInput"),
    );
    if lock_after_proof {
        assert_eq!(result, Err(Reason::DesktopUnavailable));
        assert_eq!(*trace.borrow(), vec!["interrupt", "gate", "proof", "gate"]);
    } else {
        assert_eq!(result, Ok(()));
        assert_eq!(
            *trace.borrow(),
            vec![
                "interrupt",
                "gate",
                "proof",
                "gate",
                "desktop",
                "final_native_state",
                "interrupt",
                "SendInput"
            ]
        );
    }
}

#[rstest]
#[case(false)]
#[case(true)]
fn fence_diagnostic_is_reported_only_on_the_rejected_attempt(#[case] accepted: bool) {
    let mut backend = FakeBackend::new();
    backend.point_visible = accepted;
    backend.rejection = Some(RejectedFenceDiagnostic::new(
        fence(),
        Some((100, 100)),
        backend.evidence,
    ));
    let result = run_click(
        &mut backend,
        fence(),
        (100, 100),
        1,
        WindowsPointerButton::Left,
        &[],
    );
    if accepted {
        assert!(
            serde_json::to_value(result.unwrap())
                .unwrap()
                .get("native_input_fence")
                .is_none()
        );
    } else {
        let error = result.unwrap_err();
        assert_eq!(error.reason, Reason::TargetOccluded);
        assert!(!error.outcome.mutation_attempted);
        assert!(backend.mutations.is_empty());
        let diagnostic = error.native_input_fence.unwrap();
        assert!(!diagnostic.authorizes_input);
        assert_eq!(diagnostic.point, Some([100, 100]));
    }
}

#[rstest]
#[case(Some(123), Some(456), Some(789), false)]
#[case(None, None, None, false)]
#[case(Some(99), Some(42), Some(99), true)]
fn unobscured_window_with_rejected_point_refuses_click_before_dispatch(
    #[case] hit_hwnd: Option<u64>,
    #[case] hit_pid: Option<u32>,
    #[case] hit_root: Option<u64>,
    #[case] hit_is_target_or_child: bool,
) {
    let mut backend = FakeBackend::new();
    backend.evidence.unobscured = true;
    backend.evidence.visibility_failure = None;
    backend.point_visible = false;
    let mut diagnostic = RejectedFenceDiagnostic::new(fence(), Some((100, 100)), backend.evidence);
    diagnostic.attach_point(crate::visible_capture::ExactWindowPointEvidence {
        visible: false,
        hit_window_handle: hit_hwnd,
        hit_process_id: hit_pid,
        hit_root_window_handle: hit_root,
        hit_is_target_or_child,
        overlap_refusal: None,
        redacted_regions: Vec::new(),
    });
    backend.rejection = Some(diagnostic);

    let error = run_click(
        &mut backend,
        fence(),
        (100, 100),
        1,
        WindowsPointerButton::Left,
        &[],
    )
    .unwrap_err();
    assert_eq!(error.reason, Reason::TargetOccluded);
    assert!(error.is_pre_dispatch());
    assert!(!error.outcome.mutation_attempted);
    assert_eq!(error.outcome.inserted_events, 0);
    assert!(backend.mutations.is_empty());
    assert_eq!(error.overlap_refusal, None);
    let sample = error.native_input_fence.unwrap();
    assert!(!sample.authorizes_input);
    assert!(sample.unobscured);
    assert!(sample.point_proof_complete);
    assert_eq!(sample.point_visible, Some(false));
    assert_eq!(sample.hit_window_handle, hit_hwnd);
    assert_eq!(sample.hit_process_id, hit_pid);
    assert_eq!(sample.hit_root_window_handle, hit_root);
    assert_eq!(sample.hit_is_target_or_child, Some(hit_is_target_or_child));
}

#[rstest]
fn key_sequence_releases_each_tap_and_orders_modifier_chords() {
    let mut backend = FakeBackend::new();
    let steps = ["A", "A", "CTRL+A"].map(String::from);
    let result = run_key_sequence(&mut backend, fence(), &steps, 40, || true).unwrap();
    assert!(result.delivery_completed && result.post_dispatch_validated);
    assert_eq!(backend.clock, 80);
    assert_eq!(
        result.key_sequence_timing,
        Some(KeySequenceTiming {
            steps: 3,
            dispatch_ms: 80,
            inter_step_wait_ms: 80,
        })
    );
    let a = virtual_key("A").unwrap();
    let ctrl = modifier_virtual_key("CTRL").unwrap();
    let tap = vec![Event::Key(a, false), Event::Key(a, true)];
    assert_eq!(backend.mutations[0].1, tap);
    assert_eq!(backend.mutations[1].1, tap);
    assert_eq!(
        backend.mutations[2].1,
        vec![
            Event::Key(ctrl, false),
            Event::Key(a, false),
            Event::Key(a, true),
            Event::Key(ctrl, true)
        ]
    );
}

#[rstest]
fn invalid_late_chord_sends_no_input() {
    let mut backend = FakeBackend::new();
    let result = run_key_sequence(
        &mut backend,
        fence(),
        &["TAB".into(), "A+B".into()],
        0,
        || true,
    );
    assert_eq!(result.unwrap_err().reason, Reason::InvalidRequest);
    assert!(backend.mutations.is_empty());
}

#[rstest]
fn losing_the_execution_frame_stops_before_the_next_chord() {
    let mut backend = FakeBackend::new();
    let mut visibility = [true, false].into_iter();
    let result = run_key_sequence(&mut backend, fence(), &["A".into(), "B".into()], 0, || {
        visibility.next().unwrap()
    });
    let error = result.unwrap_err();
    assert_eq!(error.reason, Reason::ExecutionFrameUnavailable);
    assert_eq!(error.outcome.inserted_events, 2);
    assert_eq!(backend.mutations.len(), 1);
}

#[rstest]
fn interruption_stops_a_key_sequence_before_the_next_tap() {
    let mut backend = FakeBackend::new();
    backend.interrupt_after_mutations = Some(1);
    let result = run_key_sequence(&mut backend, fence(), &["A".into(), "B".into()], 0, || true);
    let error = result.unwrap_err();
    assert_eq!(error.reason, Reason::Interrupted);
    assert_eq!(error.outcome.inserted_events, 2);
    assert_eq!(backend.mutations.len(), 1);
}

#[rstest]
fn partial_key_sequence_chord_releases_only_inserted_modifiers() {
    let mut backend = FakeBackend::new();
    backend.partial_mutation = Some((0, 1));
    let result = run_key_sequence(
        &mut backend,
        fence(),
        &["SHIFT+A".into(), "B".into()],
        0,
        || true,
    );
    let error = result.unwrap_err();
    assert_eq!(error.outcome.cleanup_inserted_events, 1);
    assert_eq!(backend.mutations.len(), 2);
    assert_eq!(
        backend.mutations[1],
        (
            true,
            vec![Event::Key(modifier_virtual_key("SHIFT").unwrap(), true)],
            None
        )
    );
}

#[rstest]
fn paced_text_rejects_total_pause_exceeding_input_timeout_budget() {
    let mut backend = FakeBackend::new();
    // 61 newlines at delay_ms=200 -> 61 * 200ms = 12_200ms > 12_000ms budget
    let dense_newlines = "\n".repeat(61);
    let err = run_text_with_delay(&mut backend, fence(), &dense_newlines, 200).unwrap_err();
    assert_eq!(err.reason, Reason::InvalidRequest);
    assert!(backend.mutations.is_empty());

    // 60 newlines at delay_ms=200 -> 12_000ms fits within the budget
    let within_budget = "\n".repeat(60);
    let outcome = run_text_with_delay(&mut backend, fence(), &within_budget, 200).unwrap();
    assert!(outcome.delivery_completed);
    assert_eq!(backend.clock, 12_000);
}

#[rstest]
fn physical_input_fence_text_events_map_tab_and_newline_to_virtual_keys() {
    let mut backend = FakeBackend::new();
    let outcome = run_text_with_delay(&mut backend, fence(), "a\tb\r\nc", 0).unwrap();
    assert!(outcome.delivery_completed);
    assert_eq!(
        backend.mutations[0].1,
        vec![
            Event::Unicode('a' as u16, false),
            Event::Unicode('a' as u16, true),
            Event::Key(VK_TAB, false),
            Event::Key(VK_TAB, true),
            Event::Unicode('b' as u16, false),
            Event::Unicode('b' as u16, true),
            Event::Key(VK_RETURN, false),
            Event::Key(VK_RETURN, true),
            Event::Unicode('c' as u16, false),
            Event::Unicode('c' as u16, true),
        ]
    );
}

#[rstest]
fn physical_input_fence_unpaced_text_aborts_remaining_chunks_on_foreground_loss() {
    let mut backend = FakeBackend::new();
    // 40 characters -> 32-char chunk #1 + 8-char chunk #2.
    // Foreground drops at check #2 (before chunk #2).
    backend.foreground_loss_at_check = Some(2);
    let text = "abcdefghijklmnopqrstuvwxyz0123456789ABCD";
    let err = run_text_with_delay(&mut backend, fence(), text, 0).unwrap_err();
    assert_eq!(err.reason, Reason::TargetNotForeground);
    assert_eq!(backend.mutations.len(), 1);
    assert_eq!(err.outcome.inserted_events, 64);
}

#[rstest]
fn drag_pacing_keeps_the_requested_end_and_damps_burst_recovery() {
    let mut pace = DragPacer::new(100, 6300, 200);
    assert_eq!(pace.deadline(1), 131);
    pace.delivered(131, 147);
    assert_eq!(pace.deadline(2), 159);
    pace.delivered(159, 260);
    assert_eq!(pace.deadline(3), 267);
    assert!(pace.deadline(6) >= 279);
    assert_eq!(pace.deadline(200), 6400);
    pace.delivered(6350, 6510);
    assert_eq!(pace.deadline(199), 6400);
}

#[rstest]
fn drag_pacing_stays_bounded_under_repeated_slow_proofs() {
    let mut pace = DragPacer::new(0, 6300, 200);
    for i in 1..200 {
        let nominal = 6300 * i as u64 / 200;
        let due = pace.deadline(i);
        assert!(due >= nominal - 10 && due <= 6300);
        pace.delivered(due, due + 14);
    }
    assert_eq!(pace.deadline(200), 6300);
    let mut short = DragPacer::new(5, 9, 5);
    short.delivered(6, 9);
    assert_eq!(short.deadline(2), 8);
}

#[rstest]
fn brush_clock_uses_delayed_frames_without_a_replay_burst() {
    let mut controller = Backpressure::default();
    let mut clock = DragPacer::new(0, 6300, 200);
    let mut prev = 0;
    // Two 281ms periods without a new frame, interleaved with normal delivery.
    let mut during = Vec::new();
    for i in 1..=200 {
        let stall = if (900..1181).contains(&prev) {
            Some(900)
        } else if (3000..3281).contains(&prev) {
            Some(3000)
        } else {
            None
        };
        let frame = stall.unwrap_or(prev);
        let age = prev - frame;
        let extra = controller.adjust(Some((frame + 1, age)), 31, 200 - i as u64, prev);
        assert!(extra <= 93);
        let due = clock.deadline_with_offset(i, extra);
        assert!(due >= prev + 26, "no catch-up burst");
        if (900..1181).contains(&due) {
            during.push(due);
        }
        clock.delivered(due, due);
        prev = due;
    }
    assert!(during.len() <= 7);
    assert!(controller.stats.delayed_moves > 0 && controller.stats.recovery_moves > 0);
    assert_eq!(prev, 6300);
}

#[rstest]
fn brush_pressure_preserves_all_waypoints_and_original_release() {
    let mut backend = FakeBackend::new();
    let points: Vec<_> = (100..=140).map(|x| (x, 110)).collect();
    let mut n = 0;
    let result = run_drag_with_feedback(
        &mut backend,
        fence(),
        &points,
        1260,
        WindowsPointerButton::Left,
        &[],
        || {
            n += 1;
            if n <= 9 {
                Some((1, n * 32))
            } else {
                Some((n, 4))
            }
        },
    )
    .unwrap();
    let summary = result.drag_feedback.unwrap();
    assert!(summary.delayed_moves > 0 && summary.max_offset_ms <= 93);
    assert_eq!(backend.clock, 1260);
    assert_eq!(result.inserted_events, 42);
    for (i, &(x, y)) in points.iter().enumerate().skip(1) {
        assert_eq!(backend.mutations[i + 1].1, vec![Event::Move(x, y)]);
    }
    assert_eq!(
        backend.mutations.last().unwrap().1,
        vec![Event::Mouse(WindowsPointerButton::Left, true)]
    );
}

#[rstest]
fn brush_pressure_does_not_change_middle_button_or_missing_feedback() {
    let mut backend = FakeBackend::new();
    let points: Vec<_> = (100..=140).map(|x| (x, 110)).collect();
    let result = run_drag_with_feedback(
        &mut backend,
        fence(),
        &points,
        1260,
        WindowsPointerButton::Middle,
        &[],
        || panic!("not a brush"),
    )
    .unwrap();
    assert!(result.drag_feedback.is_none());
    assert_eq!(backend.clock, 1260);
    let mut feedback = Backpressure::default();
    assert_eq!(feedback.adjust(None, 31, 4, 100), 0);
    assert_eq!(feedback.adjust(Some((0, 90)), 31, 4, 100), 0);
    assert_eq!(feedback.adjust(Some((3, 4000)), 31, 23, 2), 0);
    assert_eq!(feedback.adjust(Some((2, 4000)), 31, 23, 200), 0);
}

#[rstest]
fn steady_slow_source_gets_bounded_grace_without_masking_a_stall() {
    let mut filter = Backpressure::default();
    for seq in 1..=12 {
        assert_eq!(filter.adjust(Some((seq, 7)), 31, 100, seq * 50 + 7), 0);
    }
    assert_eq!(filter.adjust(Some((12, 68)), 31, 100, 668), 0);
    assert!(filter.adjust(Some((12, 82)), 31, 100, 682) > 0);
    assert!(filter.adjust(Some((12, 312)), 31, 99, 912) <= 93);
    let before = filter.stats.delayed_moves;
    assert_eq!(filter.adjust(Some((12, 350)), 31, 0, 950), 0);
    assert_eq!(filter.stats.delayed_moves, before);
}

#[rstest]
fn skipped_clock_sequences_do_not_inflate_the_brush_period() {
    let mut filter = Backpressure::default();
    for i in 1..=8 {
        filter.adjust(Some((i * 2, 5)), 31, 50, i * 62 + 5);
    }
    assert!(filter.adjust(Some((16, 66)), 31, 49, 562) > 0);
}

#[rstest]
fn first_move_compensates_for_press_guard_but_keeps_the_timeline() {
    for (begin, end, expected) in [(99, 100, 130), (87, 100, 121), (0, 100, 121)] {
        let pacer = DragPacer::after_press(begin, end, 6300, 200);
        assert_eq!(pacer.deadline(1), expected);
        assert_eq!(pacer.deadline(200), 6400);
    }
    assert_eq!(DragPacer::after_press(1, 100, 200, 2).deadline(1), 200);
}

#[rstest]
fn live_kernel_checks_fail_closed_after_keyboard_proof() {
    let base_fence = fence();
    let backend = FakeBackend::new();
    // Live kernel state loss (foreground loss or bounds shift) fails closed.
    let mut lost_focus = backend.state;
    lost_focus.foreground = false;
    let err = check_physical_fence(
        base_fence,
        None,
        || Ok(()),
        || false,
        || Ok((backend.evidence, false, false)),
        || backend.desktop,
        || Ok(lost_focus),
    )
    .unwrap_err();
    assert_eq!(err, Reason::TargetNotForeground);

    let mut moved_state = backend.state;
    moved_state.bounds.as_mut().unwrap()[0] += 4;
    let err = check_physical_fence(
        base_fence,
        None,
        || Ok(()),
        || false,
        || Ok((backend.evidence, false, false)),
        || backend.desktop,
        || Ok(moved_state),
    )
    .unwrap_err();
    assert_eq!(err, Reason::BoundsChanged);
}

#[rstest]
fn numpad_viewport_keys_are_accepted_in_guarded_key_sequences() {
    let mut backend = FakeBackend::new();
    let steps = [
        "NUMPAD1",
        "NUMPAD5",
        "NUMPAD6",
        "NUMPAD8",
        "CTRL+NUMPAD1",
        "NUMPAD.",
    ]
    .map(String::from);
    let outcome = run_key_sequence(&mut backend, fence(), &steps, 0, || true).unwrap();
    assert!(outcome.delivery_completed);
    assert_eq!(backend.mutations.len(), 6);
}

#[rstest]
fn run_key_sequence_batch_coalesces_contiguous_steps_and_validates_every_step() {
    let mut backend = FakeBackend::new();
    let seq_a = ["A", "B"].map(String::from);
    let seq_b = ["C", "D", "E"].map(String::from);
    let batch: &[(&[String], u64)] = &[(&seq_a, 4), (&seq_b, 4)];
    let outcomes = run_key_sequence_batch(&mut backend, fence(), batch, || true).unwrap();
    assert_eq!(outcomes.len(), 2);
    assert!(outcomes.iter().all(|o| o.delivery_completed));
    assert!(outcomes.iter().all(|o| o.post_dispatch_validated));
    assert_eq!(outcomes[0].key_sequence_timing.as_ref().unwrap().steps, 2);
    assert_eq!(outcomes[1].key_sequence_timing.as_ref().unwrap().steps, 3);
    assert_eq!(backend.mutations.len(), 5);
    // 2 keys + check_final for seq_a, plus 3 keys + check_final for seq_b.
    assert_eq!(backend.check_count, 7);
}

#[rstest]
fn run_key_sequence_batch_preserves_completed_steps_on_mid_batch_frame_loss() {
    let mut backend = FakeBackend::new();
    let seq_a = ["A", "B"].map(String::from);
    let seq_b = ["C", "D"].map(String::from);
    let batch: &[(&[String], u64)] = &[(&seq_a, 0), (&seq_b, 0)];
    let mut checks = 0usize;
    let err = run_key_sequence_batch(&mut backend, fence(), batch, || {
        checks += 1;
        checks <= 3
    })
    .unwrap_err();
    assert_eq!(err.0.len(), 1);
    assert!(err.0[0].delivery_completed);
    assert!(err.0[0].post_dispatch_validated);
    assert_eq!(err.1.reason, Reason::ExecutionFrameUnavailable);
    assert_eq!(backend.mutations.len(), 3);
    // 2 keys + check_final for seq_a, plus 1 key for seq_b before frame loss.
    assert_eq!(backend.check_count, 4);
}

#[rstest]
fn every_windows_keyboard_chord_round_trips_with_reverse_release_order() {
    // Exhaust the modifier families without injecting input into the real desktop.
    let catalog = serde_json::to_value(crate::windows_keyboard_catalog()).unwrap();
    let keys = catalog["keys"].as_array().unwrap();
    let mut count = 0;
    for ctrl in ["", "Ctrl", "LCtrl", "RCtrl"] {
        for alt in ["", "Alt", "LAlt", "RAlt"] {
            for shift in ["", "Shift", "LShift", "RShift"] {
                for win in ["", "Win", "RWin"] {
                    let mut tokens: Vec<_> = [ctrl, alt, shift, win]
                        .into_iter()
                        .filter(|s| !s.is_empty())
                        .map(str::to_string)
                        .collect();
                    for key in keys {
                        tokens.push(key["name"].as_str().unwrap().to_owned());
                        let parsed = checked_keys(&tokens, false).unwrap();
                        let chord = sequence_chord(&tokens.join("+")).unwrap();
                        let expected: Vec<_> = parsed
                            .iter()
                            .map(|k| Event::Key(*k, false))
                            .chain(parsed.iter().rev().map(|k| Event::Key(*k, true)))
                            .collect();
                        assert_eq!(chord, expected, "{tokens:?}");
                        tokens.pop();
                        count += 1;
                    }
                }
            }
        }
    }
    assert!(keys.len() >= 125);
    assert_eq!(count, keys.len() * 192);
    eprintln!("Checked {count} chords, {} base keys", keys.len());
}

#[rstest]
fn ambiguous_chords_fail_before_sending_any_input() {
    for bad in [
        "Ctrl+Control+Z",
        "Win+Meta+F5",
        "RShift+Shift+A",
        "AltGr+RAlt+A",
        "LWin+RWin+B",
        "A+B",
        "Ctrl+",
        "Ctrl+F25",
        "Shift++A",
    ] {
        let mut backend = FakeBackend::new();
        let result = run_key_sequence(&mut backend, fence(), &["A".into(), bad.into()], 0, || true);
        assert_eq!(result.unwrap_err().reason, Reason::InvalidRequest, "{bad}");
        assert!(backend.mutations.is_empty());
    }
}

#[rstest]
#[case(false)]
#[case(true)]
fn modified_pointer_operations_release_the_chord_in_reverse_order(#[case] drag: bool) {
    let keys = ["Ctrl".to_string(), "Shift".to_string()];
    let mut backend = FakeBackend::new();
    let outcome = if drag {
        run_drag_with_feedback(
            &mut backend,
            fence(),
            &[(100, 100), (120, 110)],
            90,
            WindowsPointerButton::Middle,
            &keys,
            || None,
        )
    } else {
        run_scroll(&mut backend, fence(), (100, 100), (0, 2), &keys)
    }
    .unwrap();
    assert!(outcome.post_dispatch_validated);
    assert_eq!(outcome.cleanup_inserted_events, if drag { 0 } else { 2 });
    let mut press = vec![Event::Key(0x11, false), Event::Key(0x10, false)];
    let mut release = vec![Event::Key(0x10, true), Event::Key(0x11, true)];
    if drag {
        press.push(Event::Mouse(WindowsPointerButton::Middle, false));
        release.insert(0, Event::Mouse(WindowsPointerButton::Middle, true));
    }
    assert_eq!(backend.mutations[1].1, press);
    assert_eq!(backend.mutations.last().unwrap().1, release);
}

#[rstest]
fn modified_drag_partial_press_releases_only_owned_keys() {
    let mut b = FakeBackend::new();
    b.partial_mutation = Some((1, 1));
    let err = run_drag_with_feedback(
        &mut b,
        fence(),
        &[(100, 100), (120, 110)],
        80,
        WindowsPointerButton::Left,
        &["Shift".into(), "Alt".into()],
        || None,
    )
    .unwrap_err();
    assert_eq!(err.reason, Reason::InjectionIncomplete);
    assert_eq!(b.mutations.last().unwrap().1, [Event::Key(0x10, true)]);
    assert_eq!(err.outcome.inserted_events, 1);
    assert_eq!(err.outcome.cleanup_inserted_events, 1);
}

#[rstest]
fn modified_pointer_partial_cleanup_reports_every_held_modifier() {
    let keys = ["Ctrl".to_string(), "Shift".to_string()];
    let mut backend = FakeBackend::new();
    // Cursor move, modifier down, 2 wheel detents, then a partial release cleanup.
    backend.partial_cleanup = Some(1);
    let error = run_scroll(&mut backend, fence(), (100, 100), (0, 2), &keys).unwrap_err();
    assert_eq!(error.reason, Reason::ModifierReleaseIncomplete);
    assert_eq!(error.outcome.cleanup_requested_events, 2);
    assert_eq!(error.outcome.cleanup_inserted_events, 1);
    assert_eq!(error.held_modifiers, ["Ctrl"]);
}

#[rstest]
fn unknown_pointer_modifier_never_falls_back_to_an_unmodified_scroll() {
    let mut b = FakeBackend::new();
    let err = run_scroll(&mut b, fence(), (100, 100), (0, -1), &["unknown".into()]).unwrap_err();
    assert_eq!(err.reason, Reason::InvalidRequest);
    assert!(b.mutations.is_empty());
}

#[rstest]
fn modified_scroll_preserves_a_modifier_the_user_already_holds() {
    let mut backend = FakeBackend::new();
    backend.held_modifiers.push(VK_RSHIFT);
    let outcome = run_scroll(
        &mut backend,
        fence(),
        (100, 100),
        (0, 1),
        &["RShift".into(), "Ctrl".into()],
    )
    .unwrap();
    assert_eq!(outcome.inserted_events, 2);
    assert_eq!(outcome.cleanup_inserted_events, 1);
    assert_eq!(backend.mutations[1].1, [Event::Key(VK_CONTROL, false)]);
    assert_eq!(
        backend.mutations.last().unwrap().1,
        [Event::Key(VK_CONTROL, true)]
    );
}

#[rstest]
fn modified_drag_preserves_a_modifier_the_user_already_holds() {
    let mut backend = FakeBackend::new();
    backend.held_modifiers.push(VK_LCONTROL);
    let outcome = run_drag_with_feedback(
        &mut backend,
        fence(),
        &[(100, 100), (120, 110)],
        80,
        WindowsPointerButton::Left,
        &["LCtrl".into(), "Alt".into()],
        || None,
    )
    .unwrap();
    assert_eq!(
        backend.mutations[1].1,
        [
            Event::Key(VK_MENU, false),
            Event::Mouse(WindowsPointerButton::Left, false)
        ]
    );
    assert_eq!(
        backend.mutations.last().unwrap().1,
        [
            Event::Mouse(WindowsPointerButton::Left, true),
            Event::Key(VK_MENU, true)
        ]
    );
    assert_eq!(outcome.inserted_events, 5);
    assert_eq!(outcome.cleanup_inserted_events, 0);
}

#[rstest]
fn modified_pointer_partial_cleanup_reports_side_specific_modifier() {
    let mut backend = FakeBackend::new();
    backend.partial_cleanup = Some(1);
    let error = run_scroll(
        &mut backend,
        fence(),
        (100, 100),
        (0, 1),
        &["RWin".into(), "LShift".into()],
    )
    .unwrap_err();
    assert_eq!(error.reason, Reason::ModifierReleaseIncomplete);
    assert_eq!(error.held_modifiers, ["RWin"]);
}

#[rstest]
fn held_user_modifier_never_rewrites_an_unrelated_failure_reason() {
    let mut backend = FakeBackend::new();
    backend.held_modifiers.push(VK_RSHIFT);
    backend.fail_check = Some(2);
    let error = run_scroll(
        &mut backend,
        fence(),
        (100, 100),
        (0, 1),
        &["RShift".into()],
    )
    .unwrap_err();
    assert_eq!(error.reason, Reason::InstanceChanged);
    assert!(error.held_modifiers.is_empty());
}

#[rstest]
fn held_user_modifier_preserves_interrupted_on_scroll() {
    let mut backend = FakeBackend::new();
    backend.held_modifiers.push(VK_LCONTROL);
    backend.interrupt_after_mutations = Some(1);
    let error =
        run_scroll(&mut backend, fence(), (100, 100), (0, 1), &["LCtrl".into()]).unwrap_err();
    assert_eq!(error.reason, Reason::Interrupted);
    assert!(error.held_modifiers.is_empty());
}

#[rstest]
fn held_user_modifier_preserves_interrupted_on_drag() {
    let mut backend = FakeBackend::new();
    backend.held_modifiers.push(VK_LCONTROL);
    backend.interrupt_after_mutations = Some(1);
    let error = run_drag_with_feedback(
        &mut backend,
        fence(),
        &[(100, 100), (120, 110)],
        80,
        WindowsPointerButton::Left,
        &["LCtrl".into()],
        || None,
    )
    .unwrap_err();
    assert_eq!(error.reason, Reason::Interrupted);
    assert!(error.held_modifiers.is_empty());
}
