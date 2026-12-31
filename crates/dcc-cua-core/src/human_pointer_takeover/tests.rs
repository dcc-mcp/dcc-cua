use super::*;
use rstest::rstest;

fn sample_lease(generation: u64) -> SharedPointerLeaseIdentity {
    SharedPointerLeaseIdentity {
        lease_id: "lease-1".into(),
        process_id: 1234,
        window_handle: 0x00AB_CDEF,
        generation,
    }
}

#[rstest]
fn controller_events_never_self_trigger_takeover() {
    let mut guard = HumanPointerTakeoverGuard::new(QuietPeriodConfig::new(100, 200, 150));
    guard.activate(sample_lease(1), 0);
    assert!(guard.can_admit_input());

    assert!(
        guard
            .on_pointer_activity(true, false, false, 0, 10)
            .is_none()
    );
    assert!(guard.can_admit_input());
    assert_eq!(guard.status().controller_events_ignored, 1);
    assert_eq!(guard.status().human_yield_count, 0);
}

#[rstest]
fn a_human_click_without_pointer_motion_yields_immediately() {
    let mut guard = HumanPointerTakeoverGuard::new(QuietPeriodConfig::new(100, 200, 150));
    guard.activate(sample_lease(1), 0);

    let yielded = guard
        .on_pointer_activity(false, false, true, 0b0001, 10)
        .expect("a human button transition should yield without motion");

    assert_eq!(yielded.kind, PointerTakeoverEventKind::HumanYieldStarted);
    assert_eq!(guard.status().human_yield_count, 1);
    assert!(!guard.can_admit_input());
}

#[rstest]
fn human_yield_closes_admission_immediately_and_requires_quiet_and_no_held_buttons() {
    let mut guard = HumanPointerTakeoverGuard::new(QuietPeriodConfig::new(100, 200, 150));
    let lease = sample_lease(1);
    guard.activate(lease.clone(), 0);

    // Human presses left mouse button.
    let yielded = guard
        .on_pointer_activity(false, true, true, 0b0001, 20)
        .expect("human button down should yield");
    assert_eq!(yielded.kind, PointerTakeoverEventKind::HumanYieldStarted);
    assert_eq!(yielded.state, PointerTakeoverState::YieldedHumanActive);
    assert!(!guard.can_admit_input());
    let cycle = guard.status().yield_cycle;
    assert_eq!(cycle, 1);

    // Even long past the quiet period, holding a button prevents idle eligibility.
    assert!(guard.poll_idle(5_000).is_none());
    assert_eq!(
        guard.status().state,
        PointerTakeoverState::YieldedHumanActive
    );

    // Button released; click quiet period (150 ms) restarts from release timestamp.
    let released = guard
        .on_pointer_activity(false, true, true, 0, 5_000)
        .expect("button release should be observed");
    assert_eq!(
        released.kind,
        PointerTakeoverEventKind::HumanActivityObserved
    );
    assert!(guard.poll_idle(5_149).is_none());

    let idle = guard
        .poll_idle(5_150)
        .expect("quiet period elapsed with no held button");
    assert_eq!(idle.kind, PointerTakeoverEventKind::IdleEligibilityReached);
    assert_eq!(idle.state, PointerTakeoverState::IdleEligible);
    // Idle eligibility is NOT authority to resume.
    assert!(!guard.can_admit_input());

    // Fresh observation and reconciled effect are both mandatory.
    let missing_obs = ResumeGateEvidence {
        lease: lease.clone(),
        yield_cycle: cycle,
        fresh_observation_valid: false,
        effect_reconciled: true,
    };
    assert_eq!(
        guard.try_resume(&missing_obs, 5_160),
        Err(ResumeDeniedReason::FreshObservationRequired)
    );

    let missing_reconcile = ResumeGateEvidence {
        lease: lease.clone(),
        yield_cycle: cycle,
        fresh_observation_valid: true,
        effect_reconciled: false,
    };
    assert_eq!(
        guard.try_resume(&missing_reconcile, 5_160),
        Err(ResumeDeniedReason::EffectNotReconciled)
    );

    // Changed lease/target or generation must be denied.
    let changed_lease = ResumeGateEvidence {
        lease: sample_lease(2),
        yield_cycle: cycle,
        fresh_observation_valid: true,
        effect_reconciled: true,
    };
    assert_eq!(
        guard.try_resume(&changed_lease, 5_160),
        Err(ResumeDeniedReason::LeaseOrTargetChanged)
    );

    // Matching lease with fresh observation and reconciled effect resumes.
    let valid = ResumeGateEvidence {
        lease: lease.clone(),
        yield_cycle: cycle,
        fresh_observation_valid: true,
        effect_reconciled: true,
    };
    let resumed = guard
        .try_resume(&valid, 5_160)
        .expect("valid evidence should authorize resume");
    assert_eq!(resumed.kind, PointerTakeoverEventKind::ResumeAuthorized);
    assert!(guard.can_admit_input());

    // A second yield cycle rejects stale evidence from the earlier cycle.
    let second_yield = guard
        .on_pointer_activity(false, true, false, 0, 6_000)
        .expect("new human move should yield again");
    assert_eq!(
        second_yield.kind,
        PointerTakeoverEventKind::HumanYieldStarted
    );
    assert_eq!(guard.status().yield_cycle, 2);
    assert!(guard.poll_idle(6_100).is_some());
    assert_eq!(
        guard.try_resume(&valid, 6_110),
        Err(ResumeDeniedReason::FreshObservationRequired)
    );
    let fresh = ResumeGateEvidence {
        lease,
        yield_cycle: 2,
        fresh_observation_valid: true,
        effect_reconciled: true,
    };
    assert!(guard.try_resume(&fresh, 6_110).is_ok());
}

#[rstest]
fn quiet_window_is_never_shortened_by_subsequent_pointer_move() {
    let mut guard = HumanPointerTakeoverGuard::new(QuietPeriodConfig::new(120, 200, 160));
    guard.activate(sample_lease(1), 0);

    // Click release at t=1000 establishes a deadline at t=1160.
    guard.on_pointer_activity(false, true, true, 0, 1_000);
    // Pointer move at t=1010 would only extend to t=1130; deadline must stay t=1160.
    guard.on_pointer_activity(false, true, false, 0, 1_010);

    assert!(guard.poll_idle(1_130).is_none());
    assert!(guard.poll_idle(1_159).is_none());
    assert!(guard.poll_idle(1_160).is_some());
}

#[rstest]
fn reactivating_same_lease_preserves_yield_and_unsupported_gates() {
    let mut guard = HumanPointerTakeoverGuard::new(QuietPeriodConfig::new(50, 100, 80));
    let lease = sample_lease(1);
    guard.activate(lease.clone(), 0);
    guard.on_pointer_activity(false, true, true, 0b0001, 10);
    assert!(!guard.can_admit_input());

    let still_yielded = guard.activate(lease.clone(), 20);
    assert_eq!(
        still_yielded.state,
        PointerTakeoverState::YieldedHumanActive
    );
    assert_eq!(still_yielded.held_button_bits, 0b0001);
    assert!(!guard.can_admit_input());

    guard.mark_unsupported("WH_MOUSE_LL unavailable", 30);
    let still_unsupported = guard.activate(lease.clone(), 40);
    assert_eq!(still_unsupported.state, PointerTakeoverState::Unsupported);
    assert!(!guard.can_admit_input());

    // Closing allows a fresh activation once monitoring is reinitialized.
    guard.close(50);
    let fresh = guard.activate(lease, 60);
    assert_eq!(fresh.state, PointerTakeoverState::Active);
    assert!(guard.can_admit_input());
}

#[rstest]
fn explicit_stop_remains_latched_across_idle_and_reactivate() {
    let mut guard = HumanPointerTakeoverGuard::new(QuietPeriodConfig::new(50, 100, 80));
    let lease = sample_lease(1);
    guard.activate(lease.clone(), 0);
    let stopped = guard.explicit_stop(Some("user stop".into()), 10);
    assert_eq!(stopped.state, PointerTakeoverState::StoppedLatched);
    assert!(!guard.can_admit_input());

    // Human activity and idle cannot clear stop latch.
    assert!(
        guard
            .on_pointer_activity(false, false, false, 0, 20)
            .is_none()
    );
    assert!(guard.poll_idle(10_000).is_none());

    // Re-activate without clearing latch stays stopped.
    let blocked = guard.activate(lease.clone(), 10_001);
    assert_eq!(blocked.state, PointerTakeoverState::StoppedLatched);
    assert!(!guard.can_admit_input());

    let valid = ResumeGateEvidence {
        lease: lease.clone(),
        yield_cycle: 0,
        fresh_observation_valid: true,
        effect_reconciled: true,
    };
    assert_eq!(
        guard.try_resume(&valid, 10_002),
        Err(ResumeDeniedReason::StopLatched)
    );

    // Only explicit clear allows a fresh lease activation.
    guard.clear_stop_latch();
    let reactivated = guard.activate(lease, 10_003);
    assert_eq!(reactivated.state, PointerTakeoverState::Active);
    assert!(guard.can_admit_input());
}

#[rstest]
fn unsupported_monitoring_is_explicit_and_denies_admission() {
    let mut guard = HumanPointerTakeoverGuard::default();
    let ev = guard.mark_unsupported("WH_MOUSE_LL unavailable", 100);
    assert_eq!(ev.state, PointerTakeoverState::Unsupported);
    assert!(!guard.can_admit_input());
    assert_eq!(
        guard.status().unsupported_reason.as_deref(),
        Some("WH_MOUSE_LL unavailable")
    );
    let valid = ResumeGateEvidence {
        lease: sample_lease(1),
        yield_cycle: 0,
        fresh_observation_valid: true,
        effect_reconciled: true,
    };
    assert_eq!(
        guard.try_resume(&valid, 200),
        Err(ResumeDeniedReason::MonitoringUnsupported)
    );
}

#[rstest]
fn non_meaningful_button_release_clears_held_bits_and_prevents_deadlock() {
    let mut guard = HumanPointerTakeoverGuard::new(QuietPeriodConfig::new(100, 200, 150));
    guard.activate(sample_lease(1), 0);

    // Meaningful press triggers yield and records held button.
    let yielded = guard
        .on_pointer_activity(false, true, true, 0b0001, 20)
        .expect("human button down should yield");
    assert_eq!(yielded.state, PointerTakeoverState::YieldedHumanActive);
    assert_eq!(guard.status().held_button_bits, 0b0001);

    // Button held still past the motion reset window; release arrives with meaningful=false.
    let released = guard
        .on_pointer_activity(false, false, true, 0, 1_000)
        .expect("non-meaningful button release while yielded must be tracked");
    assert_eq!(
        released.kind,
        PointerTakeoverEventKind::HumanActivityObserved
    );
    assert_eq!(guard.status().held_button_bits, 0);

    // Click quiet period restarts from the release timestamp.
    assert!(guard.poll_idle(1_149).is_none());
    let idle = guard
        .poll_idle(1_150)
        .expect("release must unblock idle eligibility");
    assert_eq!(idle.state, PointerTakeoverState::IdleEligible);
}

#[rstest]
fn stopped_latched_tracks_button_release_and_extends_quiet_window() {
    let mut guard = HumanPointerTakeoverGuard::new(QuietPeriodConfig::new(100, 200, 150));
    guard.activate(sample_lease(1), 0);

    guard
        .on_pointer_activity(false, true, true, 0b0001, 20)
        .expect("human button down should yield");
    let stopped = guard.explicit_stop(Some("session ended".into()), 50);
    assert_eq!(stopped.state, PointerTakeoverState::StoppedLatched);
    assert!(!guard.is_quiet_period_elapsed(10_000));

    // Releasing the held button while StoppedLatched must clear held bits and
    // extend the quiet deadline without clearing the stop latch.
    let released = guard
        .on_pointer_activity(false, false, true, 0, 1_000)
        .expect("button release while stopped latched must be tracked");
    assert_eq!(
        released.kind,
        PointerTakeoverEventKind::HumanActivityObserved
    );
    assert_eq!(released.state, PointerTakeoverState::StoppedLatched);
    assert!(!released.admission_open);
    assert_eq!(guard.status().held_button_bits, 0);
    assert!(!guard.is_quiet_period_elapsed(1_149));
    assert!(guard.is_quiet_period_elapsed(1_150));

    // Continued human pointer motion while StoppedLatched must also extend the
    // quiet deadline and emit HumanActivityObserved so callers invalidate
    // stale observation evidence.
    let moved = guard
        .on_pointer_activity(false, true, false, 0, 1_200)
        .expect("pointer move while stopped latched must extend quiet window");
    assert_eq!(moved.kind, PointerTakeoverEventKind::HumanActivityObserved);
    assert_eq!(moved.state, PointerTakeoverState::StoppedLatched);
    assert!(!moved.admission_open);
    assert!(!guard.is_quiet_period_elapsed(1_299));
    assert!(guard.is_quiet_period_elapsed(1_300));
}
