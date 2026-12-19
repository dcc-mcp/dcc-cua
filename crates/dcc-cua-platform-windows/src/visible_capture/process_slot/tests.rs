use rstest::rstest;

use super::*;

#[rstest]
fn a_pid_match_without_a_live_handle_is_never_reused() {
    assert!(!reusable(7, 7, || false));
    assert!(!reusable(7, 8, || panic!("unrelated process")));
    assert!(!reusable(0, 0, || true));
    assert!(reusable(7, 7, || true));
}

#[rstest]
fn reuses_only_the_live_object_on_this_worker() {
    let mut slot = ProcessSlot::default();
    let a = slot.live(std::process::id()).unwrap().as_raw_handle();
    assert_eq!(slot.live(std::process::id()).unwrap().as_raw_handle(), a);
    assert!(slot.live(0).is_none());
    assert!(slot.0.is_none());
}
