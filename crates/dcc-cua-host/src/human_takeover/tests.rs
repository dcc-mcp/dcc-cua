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
async fn release_lease_for_target_preserves_takeover_pause_and_clears_ownership() {
    let _fixture = crate::tests::INPUT_QUEUE_FIXTURE.lock().await;
    let (previous_guard, previous_lease, previous_revision) = {
        let mut state = runtime()
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let previous_guard = state.guard.clone();
        let previous_lease = state.lease.clone();
        let previous_revision = state.activity_revision;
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
        (previous_guard, previous_lease, previous_revision)
    };

    // Unrelated target stop must not release the active lease.
    release_lease_for_target(999, 999);
    assert!(bind_lease(702, 802).is_err());

    // Stopping the owning target while takeover is active clears stale lease
    // ownership but preserves the human pause and latches explicit stop.
    release_lease_for_target(701, 801);
    let (released_lease, released_status) = {
        let state = runtime()
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        (state.lease.clone(), state.guard.status())
    };
    assert_eq!(released_lease.process_id, 0);
    assert_eq!(released_lease.window_handle, 0);
    assert!(released_status.stop_latched);
    assert!(!released_status.admission_open);
    assert!(dcc_cua_interrupt::is_soft_paused());

    // Claiming the released paused lease transfers ownership while keeping
    // explicit stop latched and input admission closed.
    bind_lease(702, 802).expect("released paused lease must be claimable for recovery");
    let claimed_status = {
        let state = runtime()
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        (state.lease.clone(), state.guard.status())
    };
    assert_eq!(claimed_status.0.process_id, 702);
    assert_eq!(claimed_status.0.window_handle, 802);
    assert!(claimed_status.1.stop_latched);
    assert!(!claimed_status.1.admission_open);
    assert!(dcc_cua_interrupt::is_soft_paused());
    assert!(
        bind_lease(703, 803).is_err(),
        "claimed paused lease must block another target until resumed"
    );

    // Recovery requires a fresh observation for the claimed target and
    // explicit approve_human_resume confirmation.
    let cycle = observed_yield_cycle();
    note_fresh_observation(702, 802, "obs-recovered", "session-702", cycle);
    let resumed = approve_human_resume(702, 802, Some("obs-recovered"), "session-702")
        .expect("claimed paused lease must recover after quiet and fresh observation");
    assert!(resumed);
    assert!(!dcc_cua_interrupt::is_soft_paused());
    let recovered_status = {
        let state = runtime()
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        state.guard.status()
    };
    assert_eq!(
        recovered_status.state,
        dcc_cua_core::PointerTakeoverState::Active
    );
    assert!(recovered_status.admission_open);
    assert!(!recovered_status.stop_latched);

    let mut state = runtime()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    state.guard = previous_guard;
    state.lease = previous_lease;
    state.activity_revision = previous_revision;
    dcc_cua_interrupt::set_soft_pause(false);
}

#[rstest]
#[tokio::test]
async fn release_lease_for_target_allows_rebinding_same_target_when_not_paused() {
    let _fixture = crate::tests::INPUT_QUEUE_FIXTURE.lock().await;
    let (previous_guard, previous_lease, previous_observer) = {
        let mut state = runtime()
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let previous_guard = state.guard.clone();
        let previous_lease = state.lease.clone();
        let previous_observer = state.observer.take();
        let lease = SharedPointerLeaseIdentity {
            lease_id: "test-window-normal".into(),
            process_id: 711,
            window_handle: 811,
            generation: 1,
        };
        state.lease = lease.clone();
        state.guard = HumanPointerTakeoverGuard::default();
        state.guard.activate(lease, now_ms());
        dcc_cua_interrupt::set_soft_pause(false);
        (previous_guard, previous_lease, previous_observer)
    };

    release_lease_for_target(711, 811);
    let after_release = {
        let state = runtime()
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        (state.lease.clone(), state.guard.status())
    };
    assert_eq!(after_release.0.process_id, 0);
    assert_eq!(after_release.0.window_handle, 0);
    assert_eq!(
        after_release.1.state,
        dcc_cua_core::PointerTakeoverState::Inactive
    );

    bind_lease(711, 811).expect("released normal lease must allow rebinding the same target");
    let after_rebind = {
        let mut state = runtime()
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let lease = state.lease.clone();
        state.guard = previous_guard;
        state.lease = previous_lease;
        state.observer = previous_observer;
        dcc_cua_interrupt::set_soft_pause(false);
        lease
    };
    assert_eq!(after_rebind.process_id, 711);
    assert_eq!(after_rebind.window_handle, 811);
}

#[rstest]
#[tokio::test]
async fn note_fresh_observation_rejects_repeated_gesture_revision() {
    let _fixture = crate::tests::INPUT_QUEUE_FIXTURE.lock().await;
    let (previous_guard, previous_lease, previous_revision) = {
        let mut state = runtime()
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let previous_guard = state.guard.clone();
        let previous_lease = state.lease.clone();
        let previous_revision = state.activity_revision;
        let lease = SharedPointerLeaseIdentity {
            lease_id: "test-window-rev".into(),
            process_id: 901,
            window_handle: 902,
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
        (previous_guard, previous_lease, previous_revision)
    };

    let pre_gesture_revision = observed_yield_cycle();
    // Simulate a second human gesture while already yielded (yield_cycle stays unchanged).
    {
        let mut state = runtime()
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        state.activity_revision = state.activity_revision.saturating_add(1);
    }
    note_fresh_observation(
        901,
        902,
        "obs-pre-gesture",
        "session-rev",
        pre_gesture_revision,
    );
    let err = approve_human_resume(901, 902, Some("obs-pre-gesture"), "session-rev")
        .expect_err("repeated yielded gesture must invalidate pre-gesture observation");
    assert!(err.to_string().contains("observation"));

    let mut state = runtime()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    state.guard = previous_guard;
    state.lease = previous_lease;
    state.activity_revision = previous_revision;
    dcc_cua_interrupt::set_soft_pause(false);
}

#[rstest]
#[tokio::test]
async fn inactive_guard_reactivates_when_observer_is_running() {
    let _fixture = crate::tests::INPUT_QUEUE_FIXTURE.lock().await;
    let (previous_guard, previous_lease, previous_observer) = {
        let mut state = runtime()
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let previous_guard = state.guard.clone();
        let previous_lease = state.lease.clone();
        let previous_observer = state.observer.take();
        let lease = SharedPointerLeaseIdentity {
            lease_id: "test-window-inactive".into(),
            process_id: 721,
            window_handle: 821,
            generation: 1,
        };
        state.lease = lease.clone();
        state.guard = HumanPointerTakeoverGuard::default();
        state.guard.activate(lease, now_ms());
        dcc_cua_interrupt::set_soft_pause(false);
        (previous_guard, previous_lease, previous_observer)
    };

    release_lease_for_target(721, 821);
    let ready = is_human_quiet_ready().expect("inactive guard must reactivate without deadlock");

    let status = {
        let mut state = runtime()
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let status = state.guard.status();
        state.guard = previous_guard;
        state.lease = previous_lease;
        state.observer = previous_observer;
        dcc_cua_interrupt::set_soft_pause(false);
        status
    };

    assert!(ready);
    assert_eq!(status.state, dcc_cua_core::PointerTakeoverState::Active);
    assert!(status.admission_open);
}

#[rstest]
#[tokio::test]
async fn desktop_takeover_recovers_with_fresh_observation_and_explicit_resume() {
    let _fixture = crate::tests::INPUT_QUEUE_FIXTURE.lock().await;
    let (previous_guard, previous_lease, previous_revision) = {
        let mut state = runtime()
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let previous_guard = state.guard.clone();
        let previous_lease = state.lease.clone();
        let previous_revision = state.activity_revision;
        let lease = SharedPointerLeaseIdentity {
            lease_id: "dcc-cua-host-process".into(),
            process_id: 0,
            window_handle: 0,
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
        (previous_guard, previous_lease, previous_revision)
    };

    let cycle = observed_yield_cycle();
    let missing_obs = approve_human_resume(0, 0, None, "desktop-runtime-a")
        .expect_err("desktop resume must require a fresh observation");
    assert!(missing_obs.to_string().contains("observation"));

    note_fresh_observation(0, 0, "desktop-obs-1", "desktop-runtime-a", cycle);
    let resumed = approve_human_resume(0, 0, Some("desktop-obs-1"), "desktop-runtime-a")
        .expect("desktop resume must succeed after quiet period and fresh observation");
    assert!(resumed);
    assert!(!dcc_cua_interrupt::is_soft_paused());

    let mut state = runtime()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    state.guard = previous_guard;
    state.lease = previous_lease;
    state.activity_revision = previous_revision;
    dcc_cua_interrupt::set_soft_pause(false);
}

#[rstest]
#[tokio::test]
async fn is_human_quiet_ready_returns_user_interrupted_when_stop_latched() {
    let _fixture = crate::tests::INPUT_QUEUE_FIXTURE.lock().await;
    let (previous_guard, previous_lease, previous_observer) = {
        let mut state = runtime()
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let previous_guard = state.guard.clone();
        let previous_lease = state.lease.clone();
        let previous_observer = state.observer.take();
        let lease = SharedPointerLeaseIdentity {
            lease_id: "test-window-latched".into(),
            process_id: 731,
            window_handle: 831,
            generation: 1,
        };
        state.lease = lease.clone();
        state.guard = HumanPointerTakeoverGuard::default();
        state.guard.activate(lease, now_ms());
        state
            .guard
            .explicit_stop(Some("session ended while paused".into()), now_ms());
        dcc_cua_interrupt::set_soft_pause(true);
        (previous_guard, previous_lease, previous_observer)
    };

    let err = is_human_quiet_ready()
        .expect_err("StoppedLatched must return UserInterrupted instead of Ok(false)");

    {
        let mut state = runtime()
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        state.guard = previous_guard;
        state.lease = previous_lease;
        state.observer = previous_observer;
        dcc_cua_interrupt::set_soft_pause(false);
    }

    assert!(
        err.to_string().contains("stop is latched"),
        "unexpected error message: {err}"
    );
}

#[rstest]
#[tokio::test]
async fn stopped_latched_pointer_activity_invalidates_fresh_observation() {
    let _fixture = crate::tests::INPUT_QUEUE_FIXTURE.lock().await;
    let (previous_guard, previous_lease, previous_revision) = {
        let mut state = runtime()
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let previous_guard = state.guard.clone();
        let previous_lease = state.lease.clone();
        let previous_revision = state.activity_revision;
        let lease = SharedPointerLeaseIdentity {
            lease_id: "test-window-latched-move".into(),
            process_id: 741,
            window_handle: 841,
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
        state
            .guard
            .explicit_stop(Some("session ended while paused".into()), at_ms);
        dcc_cua_interrupt::set_soft_pause(true);
        (previous_guard, previous_lease, previous_revision)
    };

    let cycle = observed_yield_cycle();
    note_fresh_observation(741, 841, "obs-before-move", "session-741", cycle);
    dispatch(dcc_cua_core::ObservedPointerActivity {
        kind: PointerActivityKind::Move,
        meaningful: true,
        held_buttons: dcc_cua_core::PointerButtonMask::from_bits(0),
        provenance: PointerEventProvenance::HumanPhysical,
    });
    let err = approve_human_resume(741, 841, Some("obs-before-move"), "session-741")
        .expect_err("pointer motion while StoppedLatched must invalidate fresh observation");

    {
        let mut state = runtime()
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        state.guard = previous_guard;
        state.lease = previous_lease;
        state.activity_revision = previous_revision;
        dcc_cua_interrupt::set_soft_pause(false);
    }

    assert!(
        err.to_string().contains("observation"),
        "unexpected error message: {err}"
    );
}
