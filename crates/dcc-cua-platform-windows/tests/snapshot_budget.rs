#[path = "../src/windows/snapshot_budget.rs"]
mod snapshot_budget;

use rstest::rstest;
use snapshot_budget::request_timeout;
use std::time::Duration;

const DEFAULT: Duration = Duration::from_secs(15);

#[rstest]
fn only_a_snapshot_can_request_more_time() {
    for mode in [
        None,
        Some("execute"),
        Some("action"),
        Some("snapshot "),
        Some("unknown"),
    ] {
        assert_eq!(request_timeout(mode, Some("45000"), DEFAULT), DEFAULT);
    }
    assert_eq!(
        request_timeout(Some("snapshot"), Some(" 45000 "), DEFAULT),
        Duration::from_secs(45)
    );
}

#[rstest]
fn default_is_stable_and_snapshot_waits_are_bounded() {
    for value in [
        None,
        Some("0"),
        Some("5"),
        Some("NaN"),
        Some("-1"),
        Some("1.5"),
    ] {
        assert_eq!(request_timeout(Some("snapshot"), value, DEFAULT), DEFAULT);
    }
    assert_eq!(
        request_timeout(Some("snapshot"), Some("60001"), DEFAULT),
        Duration::from_secs(60)
    );
}
