use super::{FakeBackend, Reason, fence, hover};
use rstest::rstest;

#[rstest]
fn hover_has_one_fenced_cursor_change_and_no_button_or_key_events() {
    let mut backend = FakeBackend::new();
    let outcome = hover::run_move(&mut backend, fence(), (100, 100), || true).unwrap();
    assert_eq!(
        *backend.trace.borrow(),
        vec!["check", "SetCursorPos", "check"]
    );
    assert!(outcome.delivery_completed && outcome.post_dispatch_validated);
    assert!(outcome.cursor_move_succeeded && outcome.fresh_observation_required);
    assert_eq!(outcome.inserted_events, 0);
    assert_eq!(outcome.cleanup_requested_events, 0);
    assert_eq!(backend.mutations.len(), 1);
    assert!(backend.mutations[0].1.is_empty());
    assert_eq!(backend.mutations[0].2, Some((100, 100)));
}

#[rstest]
#[case("outside")]
#[case("occluded")]
#[case("foreground")]
#[case("stopped")]
fn hover_rejects_invalid_targets_before_mutating(#[case] failure: &str) {
    let mut backend = FakeBackend::new();
    let mut point = (100, 100);
    match failure {
        "outside" => point = (0, 0),
        "occluded" => backend.evidence.unobscured = false,
        "foreground" => backend.state.foreground = false,
        "stopped" => backend.interrupt_after_mutations = Some(0),
        _ => unreachable!(),
    }
    let err = hover::run_move(&mut backend, fence(), point, || true).unwrap_err();
    assert!(err.is_pre_dispatch());
    assert!(backend.mutations.is_empty());
}

#[rstest]
fn hover_reports_cursor_drift_without_retrying() {
    let mut backend = FakeBackend::new();
    let err = hover::run_move(&mut backend, fence(), (100, 100), || false).unwrap_err();
    assert_eq!(err.reason, Reason::InjectionIncomplete);
    assert_eq!(backend.mutations.len(), 1);
    assert_eq!(err.outcome.inserted_events, 0);
}
