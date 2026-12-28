use super::*;

fn sample_lease(generation: u64) -> SharedPointerLeaseIdentity {
    SharedPointerLeaseIdentity {
        lease_id: "lease-1".into(),
        process_id: 1234,
        window_handle: 0x00AB_CDEF,
        generation,
    }
}

#[test]
fn controller_events_never_self_trigger_takeover() {
    let mut guard = HumanPointerTakeoverGuard::new(QuietPeriodConfig::new(100, 200, 150));
    guard.activate(sample_lease(1), 0);
    assert!(guard.can_admit_input());

    assert!(guard.on_pointer_activity(true, false, 0, 10).is_none());
    assert!(guard.can_admit_input());
    assert_eq!(guard.status().controller_events_ignored, 1);
    assert_eq!(guard.status().human_yield_count, 0);
}

#[test]
fn human_yield_closes_admission_immediately_and_requires_quiet_and_no_held_buttons() {
    let mut guard = HumanPointerTakeoverGuard::new(QuietPeriodConfig::new(100, 200, 150));
    let lease = sample_lease(1);
    guard.activate(lease.clone(), 0);

    // Human presses left mouse button.
    let yielded = guard
        .on_pointer_activity(false, true, 0b0001, 20)
        .expect("human button down should yield");
    assert_eq!(yielded.kind, PointerTakeoverEventKind::HumanYieldStarted);
    assert_eq!(yielded.state, PointerTakeoverState::YieldedHumanActive);
    assert!(!guard.can_admit_input());

    // Even long past the quiet period, holding a button prevents idle eligibility.
    assert!(guard.poll_idle(5_000).is_none());
    assert_eq!(
        guard.status().state,
        PointerTakeoverState::YieldedHumanActive
    );

    // Button released; click quiet period (150 ms) restarts from release timestamp.
    let released = guard
        .on_pointer_activity(false, true, 0, 5_000)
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
        fresh_observation_valid: false,
        effect_reconciled: true,
    };
    assert_eq!(
        guard.try_resume(&missing_obs, 5_160),
        Err(ResumeDeniedReason::FreshObservationRequired)
    );

    let missing_reconcile = ResumeGateEvidence {
        lease: lease.clone(),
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
        fresh_observation_valid: true,
        effect_reconciled: true,
    };
    assert_eq!(
        guard.try_resume(&changed_lease, 5_160),
        Err(ResumeDeniedReason::LeaseOrTargetChanged)
    );

    // Matching lease with fresh observation and reconciled effect resumes.
    let valid = ResumeGateEvidence {
        lease,
        fresh_observation_valid: true,
        effect_reconciled: true,
    };
    let resumed = guard
        .try_resume(&valid, 5_160)
        .expect("valid evidence should authorize resume");
    assert_eq!(resumed.kind, PointerTakeoverEventKind::ResumeAuthorized);
    assert!(guard.can_admit_input());
}

#[test]
fn explicit_stop_remains_latched_across_idle_and_reactivate() {
    let mut guard = HumanPointerTakeoverGuard::new(QuietPeriodConfig::new(50, 100, 80));
    let lease = sample_lease(1);
    guard.activate(lease.clone(), 0);
    let stopped = guard.explicit_stop(Some("user stop".into()), 10);
    assert_eq!(stopped.state, PointerTakeoverState::StoppedLatched);
    assert!(!guard.can_admit_input());

    // Human activity and idle cannot clear stop latch.
    assert!(guard.on_pointer_activity(false, false, 0, 20).is_none());
    assert!(guard.poll_idle(10_000).is_none());

    // Re-activate without clearing latch stays stopped.
    let blocked = guard.activate(lease.clone(), 10_001);
    assert_eq!(blocked.state, PointerTakeoverState::StoppedLatched);
    assert!(!guard.can_admit_input());

    let valid = ResumeGateEvidence {
        lease: lease.clone(),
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

#[test]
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
        fresh_observation_valid: true,
        effect_reconciled: true,
    };
    assert_eq!(
        guard.try_resume(&valid, 200),
        Err(ResumeDeniedReason::MonitoringUnsupported)
    );
}
