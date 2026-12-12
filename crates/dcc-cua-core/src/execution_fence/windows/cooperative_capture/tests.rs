use super::*;
use rstest::rstest;
use std::thread;
use std::time::Duration;

#[rstest]
fn expired_publication_never_opens_the_cross_process_gate() {
    let result = begin_capture_with(
        &Pool::default(),
        &AtomicBool::new(true),
        true,
        Some(Instant::now()),
        || panic!("expired publication attempted gate acquisition"),
    );
    assert!(matches!(result, Err(FenceError::CaptureExclusion(_))));
}

#[rstest]
fn contention_cannot_retry_after_the_callers_deadline() {
    let deadline = Instant::now() + Duration::from_millis(50);
    let mut attempts = 0;
    let result = begin_capture_with(
        &Pool::default(),
        &AtomicBool::new(true),
        true,
        Some(deadline),
        || {
            attempts += 1;
            assert_eq!(attempts, 1, "retried under the general startup timeout");
            thread::sleep(deadline.saturating_duration_since(Instant::now()));
            Err(std::io::Error::from_raw_os_error(32))
        },
    );
    assert!(matches!(result, Err(FenceError::CaptureExclusion(_))));
    assert_eq!(attempts, 1);
}

#[rstest]
fn transient_contention_still_retries_but_access_denied_stops_immediately() {
    let mut attempts = 0;
    let result = begin_capture_with(
        &Pool::default(),
        &AtomicBool::new(true),
        true,
        Some(Instant::now() + Duration::from_secs(1)),
        || {
            attempts += 1;
            match attempts {
                1 => Err(std::io::Error::from_raw_os_error(33)),
                2 => Err(std::io::Error::from_raw_os_error(5)),
                _ => panic!("retried a permanent gate error"),
            }
        },
    );
    assert!(matches!(result, Err(FenceError::CaptureExclusion(_))));
    assert_eq!(attempts, 2);
}
