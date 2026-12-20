use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::thread;
use std::time::Duration;

use rstest::rstest;

use super::*;

#[rstest]
fn frame_signal_coalesces_bursts_and_wakes_immediately() {
    let (handle, mut signal) = FrameSignal::new();
    handle.notify_frame(Some(1_000));
    handle.notify_frame(Some(2_000));
    handle.notify_frame(Some(3_000));

    assert_eq!(
        signal.wait_timeout(Duration::from_millis(50)),
        SignalWait::FrameArrived(Some(3_000))
    );
    assert_eq!(
        signal.wait_timeout(Duration::from_millis(5)),
        SignalWait::TimedOut
    );
}

#[rstest]
fn control_wake_interrupts_acquire_next_frame_without_forging_timestamp() {
    let (handle, mut signal) = FrameSignal::new();
    let yield_flag = Arc::new(AtomicBool::new(false));
    let yield_bg = Arc::clone(&yield_flag);
    let handle_bg = handle.clone();
    let thread = thread::spawn(move || {
        thread::sleep(Duration::from_millis(8));
        yield_bg.store(true, Ordering::Release);
        handle_bg.notify_wake();
    });

    let started = Instant::now();
    let result = acquire_next_frame::<u32>(
        &mut signal,
        Duration::from_secs(2),
        |_| None,
        || yield_flag.load(Ordering::Acquire),
    )
    .expect("yield returns Ok(None)");
    thread.join().unwrap();

    assert!(result.is_none());
    assert!(started.elapsed() < Duration::from_millis(250));
    assert_eq!(handle.latest_callback_qpc(), None);
}

#[rstest]
fn acquire_next_frame_returns_timeout_and_probes_missed_callbacks() {
    let (_handle, mut signal) = FrameSignal::new();
    let probes = AtomicUsize::new(0);
    let err = acquire_next_frame::<u32>(
        &mut signal,
        Duration::from_millis(40),
        |wake| {
            if wake == Wake::Probe {
                probes.fetch_add(1, Ordering::Relaxed);
            }
            None
        },
        || false,
    )
    .unwrap_err();
    assert!(err.is_timeout());
    assert!(probes.load(Ordering::Relaxed) >= 1);
}

#[rstest]
fn closed_signal_terminates_acquire_next_frame() {
    let (handle, mut signal) = FrameSignal::new();
    handle.close();
    let err = acquire_next_frame::<u32>(&mut signal, Duration::from_millis(50), |_| None, || false)
        .unwrap_err();
    assert!(!err.is_timeout());
}
