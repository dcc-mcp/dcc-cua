use super::*;
use rstest::rstest;
use std::sync::mpsc::{self, RecvTimeoutError};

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
