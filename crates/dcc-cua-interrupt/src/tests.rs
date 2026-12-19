use std::sync::atomic::AtomicUsize;

use rstest::rstest;

use super::*;

static LISTENER_CALLS: AtomicUsize = AtomicUsize::new(0);

fn record_listener_call() {
    LISTENER_CALLS.fetch_add(1, Ordering::AcqRel);
}

#[rstest]
fn generation_change_only_interrupts_existing_sessions() {
    assert!(!interrupt_generation_changed(7, 7));
    assert!(interrupt_generation_changed(7, 8));
}

#[rstest]
fn broadcast_advances_the_process_generation() {
    let started = interrupt_generation();
    let current = broadcast_interrupt();
    assert!(interrupt_generation_changed(started, current));
}

#[rstest]
fn listener_is_deduplicated_and_woken_on_broadcast() {
    let before = LISTENER_CALLS.load(Ordering::Acquire);
    register_interrupt_listener(record_listener_call);
    register_interrupt_listener(record_listener_call);
    let _ = broadcast_interrupt();
    let after = LISTENER_CALLS.load(Ordering::Acquire);
    assert!(after >= before + 1);
    assert!(after < before + 2, "duplicate listener must not fire twice");
}

#[rstest]
fn soft_pause_is_separate_from_hard_interrupt_generation() {
    let hard_before = interrupt_generation();
    let _ = set_soft_pause(false);
    let gen0 = soft_pause_generation();
    let gen1 = set_soft_pause(true);
    assert!(is_soft_paused());
    assert!(gen1 > gen0);
    assert_eq!(set_soft_pause(true), gen1);
    let gen2 = set_soft_pause(false);
    assert!(!is_soft_paused());
    assert!(gen2 > gen1);
    assert_eq!(interrupt_generation(), hard_before);
}

#[rstest]
fn quiet_period_channels_are_independent() {
    let cfg = QuietPeriodConfig::new(80, 220, 140);
    assert!(cfg.is_quiet(QuietChannel::Pointer, 80));
    assert!(!cfg.is_quiet(QuietChannel::Click, 80));
    assert!(cfg.is_quiet(QuietChannel::Click, 140));
    assert!(!cfg.is_quiet(QuietChannel::Keyboard, 140));
    assert!(cfg.is_quiet(QuietChannel::Keyboard, 220));
}
