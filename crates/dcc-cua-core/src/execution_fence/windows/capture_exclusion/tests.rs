use super::*;
use rstest::rstest;
use std::sync::mpsc::{self, RecvTimeoutError};

fn begin_request(state: &CaptureExclusionState) -> Option<u64> {
    let mut counts = state.acknowledgements();
    counts.begin().unwrap();
    counts.current()
}

fn counts(state: &CaptureExclusionState) -> (usize, usize) {
    let counts = state.acknowledgements();
    (counts.acknowledged, counts.registered)
}

#[rstest]
fn peer_wakeup_before_local_request_cannot_supply_an_ack() {
    let state = CaptureExclusionState::new();
    let mut renderer = Registration::begin(&state);
    let peer_only = state.acknowledgements().current();
    let current = begin_request(&state);
    renderer.acknowledge(peer_only, true);
    assert_eq!(counts(&state), (0, 1));
    renderer.acknowledge(current, true);
    assert_eq!(counts(&state), (1, 1));
}

#[rstest]
fn early_ack_after_generation_publication_survives_the_reset() {
    let state = CaptureExclusionState::new();
    let mut renderer = Registration::begin(&state);
    renderer.acknowledge(begin_request(&state), true);
    thread::scope(|scope| {
        let mut request = state.acknowledgements();
        request.begin().unwrap();
        let worker = scope.spawn(|| {
            let current = state.acknowledgements().current();
            renderer.acknowledge(current, true);
        });
        assert_eq!(request.acknowledged, 0);
        drop(request);
        worker.join().unwrap();
    });
    assert_eq!(counts(&state), (1, 1));
}

#[rstest]
fn late_acknowledgement_cannot_count_for_the_next_capture() {
    let state = CaptureExclusionState::new();
    let mut renderer = Registration::begin(&state);
    let previous = begin_request(&state);
    let current = begin_request(&state);
    renderer.acknowledge(previous, true);
    assert_eq!(counts(&state), (0, 1));
    renderer.acknowledge(current, true);
    renderer.acknowledge(previous, true);
    assert_eq!(renderer.acknowledged_request, current);
    assert_eq!(counts(&state), (1, 1));
}

#[rstest]
fn repeated_ack_cannot_satisfy_a_different_registration() {
    let state = CaptureExclusionState::new();
    let mut first = Registration::begin(&state);
    let mut second = Registration::begin(&state);
    let request = begin_request(&state);
    first.acknowledge(request, true);
    first.acknowledge(request, true);
    assert_eq!(counts(&state), (1, 2));
    second.acknowledge(request, true);
    assert_eq!(counts(&state), (2, 2));
}

#[rstest]
fn failed_hide_is_retryable_but_never_acks_an_ended_request() {
    let state = CaptureExclusionState::new();
    let mut renderer = Registration::begin(&state);
    let request = begin_request(&state);
    renderer.acknowledge(request, false);
    assert_eq!(counts(&state), (0, 1));
    renderer.acknowledge(request, true);
    assert_eq!(counts(&state), (1, 1));
    let next = begin_request(&state);
    state.acknowledgements().active = false;
    renderer.acknowledge(next, true);
    assert_eq!(counts(&state), (0, 1));
}

#[rstest]
fn dropping_an_acked_renderer_does_not_release_the_other_renderer() {
    let state = CaptureExclusionState::new();
    let mut first = Registration::begin(&state);
    let mut second = Registration::begin(&state);
    let request = begin_request(&state);
    first.acknowledge(request, true);
    drop(first);
    assert_eq!(counts(&state), (0, 1));
    second.acknowledge(request, true);
    assert_eq!(counts(&state), (1, 1));
}

#[rstest]
fn retiring_a_previous_generation_cannot_remove_a_fresh_ack() {
    let state = CaptureExclusionState::new();
    let mut first = Registration::begin(&state);
    let mut second = Registration::begin(&state);
    first.acknowledge(begin_request(&state), true);
    second.acknowledge(begin_request(&state), true);
    drop(first);
    assert_eq!(counts(&state), (1, 1));
    drop(second);
    assert_eq!(counts(&state), (0, 0));
}

#[rstest]
fn capture_generation_cannot_wrap_back_to_an_earlier_request() {
    let mut counts = CaptureAcknowledgements {
        request: u64::MAX,
        ..Default::default()
    };
    assert!(counts.begin().is_err());
    assert_eq!(counts.current(), None);
}

#[rstest]
fn hidden_and_vanished_windows_do_not_mask_visible_lookup_failures() {
    assert_eq!(
        visible_overlay_kind(|| false, |_| panic!("hidden HWND")),
        Ok(None)
    );
    let mut visible = [true, false].into_iter();
    assert_eq!(
        visible_overlay_kind(|| visible.next().unwrap(), |_| 0),
        Ok(None)
    );
    assert!(visible_overlay_kind(|| true, |_| 0).is_err());
    assert_eq!(
        visible_overlay_kind(
            || true,
            |class| {
                let name: Vec<_> = CURSOR_CLASS_NAME.encode_utf16().collect();
                class[..name.len()].copy_from_slice(&name);
                name.len() as i32
            }
        ),
        Ok(Some(DccCuaOverlayKind::AgentCursor))
    );
}

#[rstest]
fn cursor_class_requires_an_exact_match_after_both_visibility_checks() {
    for (suffix, expected) in [
        ("", Some(DccCuaOverlayKind::AgentCursor)),
        ("X", None),
        (".LongerClass", None),
    ] {
        let mut checks = 0;
        let result = visible_overlay_kind(
            || {
                checks += 1;
                true
            },
            |class| {
                // Model GetClassNameW truncation, including the trailing NUL.
                let name: Vec<_> = format!("{CURSOR_CLASS_NAME}{suffix}")
                    .encode_utf16()
                    .collect();
                let copied = name.len().min(class.len() - 1);
                class[..copied].copy_from_slice(&name[..copied]);
                class[copied] = 0;
                copied as i32
            },
        );
        assert_eq!(result, Ok(expected));
        assert_eq!(checks, 2);
    }
    assert!(visible_overlay_kind(|| true, |class| class.len() as i32).is_err());
}

#[rstest]
fn publication_limit_is_not_restarted_after_cross_process_acquisition() {
    let limit = Instant::now();
    for timeout in [
        CROSS_PROCESS_GATE_ACQUIRE_TIMEOUT,
        CAPTURE_EXCLUSION_TIMEOUT,
    ] {
        assert_eq!(stage_deadline(timeout, Some(limit)), limit);
    }
    assert!(RegistrationGate::acquire_until(Some(limit)).is_err());
}

#[rstest]
fn gate_acquisition_budget_covers_fence_startup_hold() {
    // `PlatformFence::start` keeps the cross-process gate while it waits for
    // the fence thread. A competing session must wait at least as long, or a
    // healthy concurrent startup is misclassified as an exclusion timeout.
    assert!(CROSS_PROCESS_GATE_ACQUIRE_TIMEOUT > super::super::FENCE_START_TIMEOUT);
    assert!(CROSS_PROCESS_GATE_ACQUIRE_TIMEOUT > CAPTURE_EXCLUSION_TIMEOUT);
}

#[rstest]
#[case(std::io::Error::from_raw_os_error(32), true)] // ERROR_SHARING_VIOLATION
#[case(std::io::Error::from_raw_os_error(33), true)] // ERROR_LOCK_VIOLATION
#[case(std::io::Error::from(std::io::ErrorKind::WouldBlock), true)]
#[case(std::io::Error::from_raw_os_error(5), false)] // ERROR_ACCESS_DENIED
#[case(std::io::Error::from(std::io::ErrorKind::NotFound), false)]
fn only_transient_gate_open_errors_are_retried(
    #[case] error: std::io::Error,
    #[case] expected: bool,
) {
    assert_eq!(is_retryable_gate_open_error(&error), expected);
}

#[rstest]
fn cleanup_waits_for_the_watcher_handoff_even_when_restore_queues_are_empty() {
    let watcher = state().watcher_cursors.lock().unwrap();
    let (started, ready) = mpsc::channel();
    let (completed, result) = mpsc::channel();
    let worker = thread::spawn(move || {
        started.send(()).unwrap();
        completed
            .send(wait_for_cursor_restorations(Duration::from_secs(1)))
            .unwrap();
    });
    ready.recv_timeout(Duration::from_secs(1)).unwrap();
    assert!(matches!(
        result.recv_timeout(Duration::from_millis(50)),
        Err(RecvTimeoutError::Timeout)
    ));
    drop(watcher);
    result
        .recv_timeout(Duration::from_secs(2))
        .unwrap()
        .unwrap();
    worker.join().unwrap();
}

#[rstest]
fn renderer_leases_follow_session_lifetime_instead_of_process_lifetime() {
    let state = CaptureExclusionState::new();
    let intent =
        |peer: bool, input: bool| cursor_intent(state.acknowledgements().registered, peer, input);
    assert_eq!(intent(false, false), CursorIntent::Park);
    let a = Registration::begin(&state);
    let b = Registration::begin(&state);
    drop(a);
    assert_eq!(intent(false, false), CursorIntent::Present);
    assert_eq!(intent(true, false), CursorIntent::Suppress);
    assert_eq!(intent(false, true), CursorIntent::Suppress);
    drop(b);
    assert_eq!(intent(true, false), CursorIntent::Park);
    assert_eq!(intent(false, false), CursorIntent::Park);
    let _next = Registration::begin(&state);
    assert_eq!(intent(true, false), CursorIntent::Suppress);
    assert_eq!(intent(false, false), CursorIntent::Present);
}

#[rstest]
fn publication_rechecks_candidates_and_failures_but_not_unrelated_classes() {
    for (name, expected_reads) in [
        (Some("Other"), 1),
        (Some("Cua.AgentCursorOverlaY"), 1),
        (Some("Cua.AgentCursorOverlayX"), 1),
        (Some(CURSOR_CLASS_NAME), 2),
        (None, 2),
    ] {
        for still_visible in [false, true] {
            let read_class = |buf: &mut [u16]| {
                let Some(name) = name else { return 0 };
                let count = name.len().min(buf.len() - 1);
                for (slot, code) in buf.iter_mut().take(count).zip(name.encode_utf16()) {
                    *slot = code;
                }
                count as i32
            };
            let mut reads = 0;
            let fast = inspect_overlay(
                OverlayPass::Verify,
                || {
                    reads += 1;
                    reads == 1 || still_visible
                },
                read_class,
            );
            let mut states = [true, still_visible].into_iter();
            let strict = visible_overlay_kind(|| states.next().unwrap(), read_class);
            assert_eq!(fast, strict);
            assert_eq!(reads, expected_reads);
        }
    }
    assert!(inspect_overlay(OverlayPass::Verify, || true, |buf| buf.len() as i32).is_err());
    assert_eq!(
        inspect_overlay(OverlayPass::Verify, || false, |_| panic!()),
        Ok(None)
    );
}

