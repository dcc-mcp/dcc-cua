use super::*;
use rstest::rstest;
use std::sync::mpsc::{self, RecvTimeoutError};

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
