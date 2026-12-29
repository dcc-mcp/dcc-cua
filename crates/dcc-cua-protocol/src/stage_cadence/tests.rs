use rstest::rstest;

use super::*;

fn recorded_stage() -> StageCadenceJournal {
    let mut journal = StageCadenceJournal::new("doc", 0, 1, 3).unwrap();
    let lease = journal
        .accept_native_operation("first", 1, 100, 500, 3, true)
        .unwrap();
    journal
        .record_stage_sample(
            &lease,
            "shape",
            StageClockReading {
                stage_completed_at_ms: Some(110),
                viewport_redrawn_at_ms: Some(120),
                obs_frame_changed_at_ms: Some(130),
            },
            3,
            true,
        )
        .unwrap();
    journal
}

#[rstest]
fn restoring_a_journal_never_reopens_a_committed_stage_or_operation() {
    let mut journal = recorded_stage();
    journal.expected_total_stages = 2;
    let saved = serde_json::to_vec(&journal).unwrap();
    let restored: StageCadenceJournal = serde_json::from_slice(&saved).unwrap();
    assert_eq!(
        restored.accept_native_operation("first", 2, 200, 500, 3, true),
        Err(StageCadenceError::DuplicateDelivery)
    );
    assert_eq!(
        restored.accept_native_operation("different", 1, 200, 500, 3, true),
        Err(StageCadenceError::DuplicateDelivery)
    );
    assert!(
        restored
            .accept_native_operation("next", 2, 200, 500, 3, true)
            .is_ok()
    );
}

#[rstest]
fn reopen_cannot_turn_missing_or_duplicate_stage_evidence_into_completion() {
    let pass = ReopenVerification {
        expected_part_count: 1,
        reopened_part_count: 1,
        geometry_digest_matches: true,
    };
    let mut journal = recorded_stage();
    journal.record_reopen_verification(pass.clone()).unwrap();
    assert!(journal.completed_all_stages());
    let mut incomplete = journal.clone();
    incomplete.stages[0].stage_completed_at_ms = None;
    assert!(!incomplete.completed_all_stages());
    let mut duplicate = journal.clone();
    duplicate.expected_total_stages = 2;
    duplicate.stages.push(duplicate.stages[0].clone());
    assert!(!duplicate.completed_all_stages());
    let failed = ReopenVerification {
        geometry_digest_matches: false,
        ..pass
    };
    assert_eq!(
        journal.record_reopen_verification(failed),
        Err(StageCadenceError::ReopenMismatch)
    );
    assert!(!journal.completed_all_stages());
}

#[rstest]
fn a_shorter_candidate_cannot_confirm_the_full_reference_prefix() {
    let reference = recorded_stage();
    let candidate = StageCadenceJournal::new("doc", 0, 1, 4).unwrap();
    let comparison = compare_stage_prefix(&reference, &candidate);
    assert!(!comparison.prefix_matches);
    assert_eq!(comparison.first_mismatch_stage, Some(1));
}

#[rstest]
fn prior_unacknowledged_shortcut_wait_does_not_exhaust_accepted_operation_timer() {
    let mut journal = StageCadenceJournal::new("empty-doc", 0, 72, 1).unwrap();
    // Simulate a 45,950 ms callback gap on an unacknowledged foreground shortcut.
    journal
        .record_unacknowledged_shortcut(1_000, 46_950)
        .unwrap();

    // Native operation accepted afterward must start its own timer at 47,000 ms.
    let lease = journal
        .accept_native_operation("op-1", 1, 47_000, 5_000, 1, true)
        .unwrap();
    assert_eq!(lease.accepted_at_ms, 47_000);
    assert_eq!(lease.deadline_at_ms, 52_000);
    assert!(!lease.expired_at(47_857));
    assert_eq!(lease.remaining_budget_ms(47_857), 4_143);
}

#[rstest]
fn separated_clocks_report_stage_viewport_and_obs_durations_independently() {
    let mut journal = StageCadenceJournal::new("empty-doc", 0, 72, 1).unwrap();
    let lease = journal
        .accept_native_operation("op-stage-1", 1, 10_000, 5_000, 1, true)
        .unwrap();
    journal
        .record_stage_sample(
            &lease,
            "geom-sha-001",
            StageClockReading {
                stage_completed_at_ms: Some(10_001),
                viewport_redrawn_at_ms: Some(10_857),
                obs_frame_changed_at_ms: Some(10_900),
            },
            1,
            true,
        )
        .unwrap();

    let sample = &journal.stages[0];
    assert_eq!(sample.stage_execution_ms(), Some(1));
    assert_eq!(sample.viewport_redraw_lag_ms(), Some(856));
    assert_eq!(sample.obs_frame_lag_ms(), Some(43));
    assert_eq!(sample.total_operation_elapsed_ms(), Some(900));
}

#[rstest]
fn clock_regression_fails_closed() {
    let sample = StageCadenceSample {
        stage_index: 1,
        operation_id: "op-1".into(),
        geometry_digest: "geom-1".into(),
        command_accepted_at_ms: 5_000,
        stage_completed_at_ms: Some(4_999),
        viewport_redrawn_at_ms: None,
        obs_frame_changed_at_ms: None,
    };
    assert_eq!(
        sample.validate_clocks(),
        Err(StageCadenceError::ClockRegression)
    );

    let redraw_regression = StageCadenceSample {
        stage_index: 1,
        operation_id: "op-1".into(),
        geometry_digest: "geom-1".into(),
        command_accepted_at_ms: 5_000,
        stage_completed_at_ms: Some(5_010),
        viewport_redrawn_at_ms: Some(5_005),
        obs_frame_changed_at_ms: None,
    };
    assert_eq!(
        redraw_regression.validate_clocks(),
        Err(StageCadenceError::ClockRegression)
    );
}

#[rstest]
fn full_72_stage_run_matches_27_stage_interrupted_prefix_and_verifies_41_parts_on_reopen() {
    let mut partial = StageCadenceJournal::new("max-empty-doc", 0, 72, 1).unwrap();
    for stage in 1..=27_u32 {
        let base = u64::from(stage) * 1_000;
        let lease = partial
            .accept_native_operation(format!("ref-op-{stage}"), stage, base, 5_000, 1, true)
            .unwrap();
        partial
            .record_stage_sample(
                &lease,
                format!("part-digest-{stage:02}"),
                StageClockReading {
                    stage_completed_at_ms: Some(base + 1),
                    viewport_redrawn_at_ms: Some(base + 40),
                    obs_frame_changed_at_ms: Some(base + 73),
                },
                1,
                true,
            )
            .unwrap();
    }
    assert!(!partial.completed_all_stages());

    let mut full = StageCadenceJournal::new("max-empty-doc", 0, 72, 2).unwrap();
    for stage in 1..=72_u32 {
        let base = u64::from(stage) * 1_000;
        let lease = full
            .accept_native_operation(format!("fg-op-{stage}"), stage, base, 5_000, 2, true)
            .unwrap();
        full.record_stage_sample(
            &lease,
            format!("part-digest-{stage:02}"),
            StageClockReading {
                stage_completed_at_ms: Some(base + 1),
                viewport_redrawn_at_ms: Some(base + 30),
                obs_frame_changed_at_ms: Some(base + 63),
            },
            2,
            true,
        )
        .unwrap();
    }
    full.record_reopen_verification(ReopenVerification {
        expected_part_count: 41,
        reopened_part_count: 41,
        geometry_digest_matches: true,
    })
    .unwrap();
    assert!(full.completed_all_stages());

    let cmp = compare_stage_prefix(&partial, &full);
    assert_eq!(cmp.compared_stages, 27);
    assert_eq!(cmp.matched_prefix_stages, 27);
    assert!(cmp.prefix_matches);
    assert_eq!(cmp.first_mismatch_stage, None);
}

#[rstest]
fn interruption_foreground_loss_and_duplicate_delivery_fail_closed() {
    let mut journal = StageCadenceJournal::new("max-empty-doc", 0, 72, 5).unwrap();
    assert_eq!(
        journal.accept_native_operation("op-int", 1, 100, 5_000, 6, true),
        Err(StageCadenceError::Interrupted)
    );
    assert_eq!(
        journal.accept_native_operation("op-fg", 1, 100, 5_000, 5, false),
        Err(StageCadenceError::ForegroundLost)
    );

    let lease = journal
        .accept_native_operation("op-1", 1, 100, 5_000, 5, true)
        .unwrap();
    journal
        .record_stage_sample(
            &lease,
            "geom-1",
            StageClockReading {
                stage_completed_at_ms: Some(101),
                viewport_redrawn_at_ms: Some(120),
                obs_frame_changed_at_ms: Some(150),
            },
            5,
            true,
        )
        .unwrap();

    // Duplicate operation ID or stage index must be rejected without double-committing.
    assert_eq!(
        journal.accept_native_operation("op-1", 2, 200, 5_000, 5, true),
        Err(StageCadenceError::DuplicateDelivery)
    );
    assert_eq!(
        journal.accept_native_operation("op-other", 1, 200, 5_000, 5, true),
        Err(StageCadenceError::DuplicateDelivery)
    );
    assert_eq!(journal.stages.len(), 1);
}
