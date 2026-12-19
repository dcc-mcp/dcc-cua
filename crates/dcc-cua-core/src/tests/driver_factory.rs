#[cfg(windows)]
use crate::driver_factory::{driver_host_options, host_options_with_marker};
#[cfg(windows)]
use rstest::rstest;

#[rstest]
#[cfg(windows)]
fn buddy_cursor_does_not_claim_or_replace_the_default_marker() {
    let default = driver_host_options();
    assert!(default.cursor.enabled);
    assert!(!default.cursor.cursor_id.is_empty());

    let buddy = host_options_with_marker(false);
    assert!(!buddy.cursor.enabled);
    assert!(buddy.cursor.cursor_id.is_empty());
    assert_eq!(
        default.cursor.cursor_id,
        driver_host_options().cursor.cursor_id
    );
}
