use rstest::rstest;

use super::KeepAwakeGuard;

#[rstest]
fn keep_awake_disabled_is_inactive() {
    let guard = KeepAwakeGuard::acquire(false).expect("disabled keep-awake succeeds");
    assert!(!guard.active);
}

#[rstest]
fn keep_awake_enabled_acquires_and_drops_cleanly() {
    let guard = KeepAwakeGuard::acquire(true).expect("keep-awake acquires cleanly");
    #[cfg(windows)]
    assert!(guard.active);
    #[cfg(not(windows))]
    assert!(!guard.active);
    drop(guard);
}
