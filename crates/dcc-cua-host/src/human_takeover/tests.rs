use super::*;
use rstest::rstest;

#[rstest]
#[tokio::test]
async fn bind_lease_preserves_active_takeover_and_held_buttons() {
    let _fixture = crate::tests::INPUT_QUEUE_FIXTURE.lock().await;
    let (previous_guard, previous_lease) = {
        let mut state = runtime()
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let previous_guard = state.guard.clone();
        let previous_lease = state.lease.clone();
        let lease = SharedPointerLeaseIdentity {
            lease_id: "test-window-1".into(),
            process_id: 111,
            window_handle: 222,
            generation: 1,
        };
        state.lease = lease.clone();
        state.guard = HumanPointerTakeoverGuard::default();
        state.guard.activate(lease, 10);
        state
            .guard
            .on_pointer_activity(false, false, true, 0b0001, 20);
        (previous_guard, previous_lease)
    };

    let result = bind_lease(333, 444);

    let status = {
        let mut state = runtime()
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let status = state.guard.status();
        let lease = state.lease.clone();
        state.guard = previous_guard;
        state.lease = previous_lease;
        dcc_cua_interrupt::set_soft_pause(false);
        (status, lease)
    };

    let err = result.expect_err("window switch must not clear active human takeover");
    assert!(err.to_string().contains("human pointer takeover is active"));
    assert_eq!(
        status.0.state,
        dcc_cua_core::PointerTakeoverState::YieldedHumanActive
    );
    assert!(!status.0.admission_open);
    assert_eq!(status.0.held_button_bits, 0b0001);
    assert_eq!(status.1.process_id, 111);
    assert_eq!(status.1.window_handle, 222);
}

#[rstest]
fn human_takeover_disable_switch_requires_explicit_one() {
    assert!(!human_takeover_disabled(None));
    assert!(!human_takeover_disabled(Some("")));
    assert!(!human_takeover_disabled(Some("0")));
    assert!(!human_takeover_disabled(Some("true")));
    assert!(human_takeover_disabled(Some("1")));
}

#[rstest]
#[tokio::test]
async fn bind_lease_requires_explicit_resume_before_window_switch() {
    let _fixture = crate::tests::INPUT_QUEUE_FIXTURE.lock().await;
    let (previous_guard, previous_lease) = {
        let mut state = runtime()
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let previous_guard = state.guard.clone();
        let previous_lease = state.lease.clone();
        let lease = SharedPointerLeaseIdentity {
            lease_id: "test-window-1".into(),
            process_id: 111,
            window_handle: 222,
            generation: 1,
        };
        state.lease = lease.clone();
        // Use a zero-ms quiet window so `poll_idle(now_ms())` immediately
        // transitions from `YieldedHumanActive` to `IdleEligible` with no
        // held buttons.
        state.guard =
            HumanPointerTakeoverGuard::new(dcc_cua_interrupt::QuietPeriodConfig::new(0, 0, 0));
        let at_ms = now_ms();
        state.guard.activate(lease, at_ms);
        state
            .guard
            .on_pointer_activity(false, true, false, 0, at_ms);
        assert_eq!(
            state.guard.status().state,
            dcc_cua_core::PointerTakeoverState::YieldedHumanActive
        );
        dcc_cua_interrupt::set_soft_pause(true);
        (previous_guard, previous_lease)
    };

    let result = bind_lease(333, 444);

    let (status, lease, soft_paused) = {
        let mut state = runtime()
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let status = state.guard.status();
        let lease = state.lease.clone();
        let soft_paused = dcc_cua_interrupt::is_soft_paused();
        state.guard = previous_guard;
        state.lease = previous_lease;
        dcc_cua_interrupt::set_soft_pause(false);
        (status, lease, soft_paused)
    };

    let error = result.expect_err("quiet time alone must not switch the active lease");
    assert!(
        error
            .to_string()
            .contains("human pointer takeover is active")
    );
    assert_eq!(lease.process_id, 111);
    assert_eq!(lease.window_handle, 222);
    assert!(!status.stop_latched);
    assert!(soft_paused, "quiet time must preserve the soft pause");
}

#[rstest]
#[tokio::test]
async fn approve_human_resume_polls_idle_and_rejects_stale_observation_cycle() {
    let _fixture = crate::tests::INPUT_QUEUE_FIXTURE.lock().await;
    let (previous_guard, previous_lease) = {
        let mut state = runtime()
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let previous_guard = state.guard.clone();
        let previous_lease = state.lease.clone();
        let lease = SharedPointerLeaseIdentity {
            lease_id: "test-window-resume".into(),
            process_id: 501,
            window_handle: 601,
            generation: 1,
        };
        state.lease = lease.clone();
        state.guard =
            HumanPointerTakeoverGuard::new(dcc_cua_interrupt::QuietPeriodConfig::new(0, 0, 0));
        let at_ms = now_ms();
        state.guard.activate(lease, at_ms);
        state
            .guard
            .on_pointer_activity(false, true, false, 0, at_ms);
        dcc_cua_interrupt::set_soft_pause(true);
        (previous_guard, previous_lease)
    };

    let current_cycle = observed_yield_cycle();
    // Stale pre-capture cycle must be ignored.
    note_fresh_observation(
        501,
        601,
        "obs-stale",
        "runtime-session-a",
        current_cycle.saturating_sub(1),
    );
    let stale_err = approve_human_resume(501, 601, Some("obs-stale"), "runtime-session-a")
        .expect_err("stale observation cycle must not approve resume");
    assert!(stale_err.to_string().contains("observation"));

    // Matching cycle + runtime_session_id approves even without an extra poll_idle call.
    note_fresh_observation(501, 601, "obs-fresh", "runtime-session-a", current_cycle);
    let resumed = approve_human_resume(501, 601, Some("obs-fresh"), "runtime-session-a")
        .expect("matching fresh observation must approve resume");
    assert!(resumed);
    assert!(!dcc_cua_interrupt::is_soft_paused());

    let mut state = runtime()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    state.guard = previous_guard;
    state.lease = previous_lease;
    dcc_cua_interrupt::set_soft_pause(false);
}

#[rstest]
#[tokio::test]
async fn release_lease_for_target_unblocks_new_window_bind() {
    let _fixture = crate::tests::INPUT_QUEUE_FIXTURE.lock().await;
    let (previous_guard, previous_lease) = {
        let mut state = runtime()
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let previous_guard = state.guard.clone();
        let previous_lease = state.lease.clone();
        let lease = SharedPointerLeaseIdentity {
            lease_id: "test-window-closed".into(),
            process_id: 701,
            window_handle: 801,
            generation: 1,
        };
        state.lease = lease.clone();
        state.guard =
            HumanPointerTakeoverGuard::new(dcc_cua_interrupt::QuietPeriodConfig::new(0, 0, 0));
        let at_ms = now_ms();
        state.guard.activate(lease, at_ms);
        state
            .guard
            .on_pointer_activity(false, true, false, 0, at_ms);
        dcc_cua_interrupt::set_soft_pause(true);
        (previous_guard, previous_lease)
    };

    // Unrelated target stop must not release the active lease.
    release_lease_for_target(999, 999);
    assert!(bind_lease(702, 802).is_err());

    // Stopping the owning target releases the lease so a new window can bind.
    release_lease_for_target(701, 801);
    assert!(!dcc_cua_interrupt::is_soft_paused());
    bind_lease(702, 802).expect("released lease must allow binding a replacement window");

    let mut state = runtime()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    state.guard = previous_guard;
    state.lease = previous_lease;
    dcc_cua_interrupt::set_soft_pause(false);
}
