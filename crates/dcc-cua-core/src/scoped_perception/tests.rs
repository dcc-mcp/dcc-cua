use super::*;
use crate::{
    ComputerUseSessionEvent, ComputerUseSessionInputState, ComputerUseSessionTargetEvent,
    ComputerUseSessionTargetState,
};
use rstest::rstest;

fn target() -> ComputerUseInputTarget {
    ComputerUseInputTarget {
        session_id: "cua-session-1".into(),
        process_id: 42,
        window_handle: 77,
    }
}

fn input_state(
    target: ComputerUseInputTarget,
    status: ComputerUseInputStatus,
    sequence: u64,
    observed_at: u64,
    code: &str,
) -> ComputerUseSessionInputState {
    ComputerUseSessionInputState {
        status,
        code: code.into(),
        reason: None,
        observed_at,
        sequence,
        target,
    }
}

#[allow(clippy::too_many_arguments)]
fn target_state(
    target: ComputerUseInputTarget,
    status: ComputerUseTargetStatus,
    visible: bool,
    minimized: bool,
    foreground: bool,
    sequence: u64,
    observed_at: u64,
    code: &str,
) -> ComputerUseSessionTargetState {
    ComputerUseSessionTargetState {
        status,
        code: code.into(),
        visible,
        minimized,
        foreground,
        observed_at,
        sequence,
        target,
    }
}

#[allow(clippy::too_many_arguments)]
fn page(
    seq: u64,
    observed_at: u64,
    readiness: ComputerUseInputStatus,
    status: ComputerUseTargetStatus,
    visible: bool,
    minimized: bool,
    foreground: bool,
    code: &str,
) -> ComputerUseSessionEventsPage {
    let t = target();
    ComputerUseSessionEventsPage {
        after_sequence: seq.saturating_sub(1),
        latest_sequence: seq,
        oldest_available_sequence: Some(1),
        resync_required: false,
        timed_out: false,
        current_state: input_state(t.clone(), readiness, seq, observed_at, code),
        current_target_state: target_state(
            t,
            status,
            visible,
            minimized,
            foreground,
            seq,
            observed_at,
            code,
        ),
        events: vec![],
    }
}

#[rstest]
fn real_cua_page_projection_is_deterministic_and_filters_changes() {
    let caps = compiled_capabilities();
    assert!(caps.read_only);
    assert!(!caps.grants_input_authority);

    let mut filter = create_page_filter(&target(), 5).unwrap();

    let p1 = page(
        1,
        100,
        ComputerUseInputStatus::Ready,
        ComputerUseTargetStatus::Available,
        true,
        false,
        true,
        "target_available",
    );
    let o1a = project_session_events_page(&p1, 5, PerceptionAuthorityState::Authorized).unwrap();
    let o1b = project_session_events_page(&p1, 5, PerceptionAuthorityState::Authorized).unwrap();
    assert_eq!(o1a.scope, o1b.scope);
    assert_eq!(o1a.event_key, o1b.event_key);
    assert_eq!(filter.observe_state(&o1a), FilterDecision::Baseline);

    // Same sequence with different timestamp is a replay.
    let p1_replay = page(
        1,
        250,
        ComputerUseInputStatus::Ready,
        ComputerUseTargetStatus::Available,
        true,
        false,
        true,
        "target_available_renamed_diag",
    );
    let o1_replay =
        project_session_events_page(&p1_replay, 5, PerceptionAuthorityState::Authorized).unwrap();
    assert_eq!(
        filter.observe_state(&o1_replay),
        FilterDecision::StaleOrReplay
    );

    // New sequence with unchanged semantic state emits Unchanged.
    let p2_same = page(
        2,
        300,
        ComputerUseInputStatus::Ready,
        ComputerUseTargetStatus::Available,
        true,
        false,
        true,
        "different_diagnostic_text_ignored",
    );
    let o2 =
        project_session_events_page(&p2_same, 5, PerceptionAuthorityState::Authorized).unwrap();
    assert_eq!(filter.observe_state(&o2), FilterDecision::Unchanged);

    // Meaningful foreground transition emits Changed.
    let p3_bg = page(
        3,
        400,
        ComputerUseInputStatus::Ready,
        ComputerUseTargetStatus::Available,
        true,
        false,
        false,
        "target_not_foreground",
    );
    let o3 = project_session_events_page(&p3_bg, 5, PerceptionAuthorityState::Authorized).unwrap();
    assert_eq!(filter.observe_state(&o3), FilterDecision::Changed);

    // Old generation rejected.
    let o4_old_gen =
        project_session_events_page(&p3_bg, 4, PerceptionAuthorityState::Authorized).unwrap();
    assert_eq!(
        filter.observe_state(&o4_old_gen),
        FilterDecision::WrongScope
    );

    // Stop invalidates subsequent observations.
    filter.stop();
    let p4 = page(
        4,
        500,
        ComputerUseInputStatus::Suspended,
        ComputerUseTargetStatus::Minimized,
        false,
        true,
        false,
        "target_minimized",
    );
    let o4 = project_session_events_page(&p4, 5, PerceptionAuthorityState::Authorized).unwrap();
    assert_eq!(filter.observe_state(&o4), FilterDecision::Stopped);
}

#[rstest]
fn resync_mixed_target_revoked_and_stopped_pages_are_rejected() {
    let mut resync = page(
        10,
        100,
        ComputerUseInputStatus::Ready,
        ComputerUseTargetStatus::Available,
        true,
        false,
        true,
        "target_available",
    );
    resync.resync_required = true;
    assert_eq!(
        project_session_events_page(&resync, 5, PerceptionAuthorityState::Authorized),
        Err(ScopedPerceptionError::ResyncRequired)
    );

    let mut mixed = page(
        10,
        100,
        ComputerUseInputStatus::Ready,
        ComputerUseTargetStatus::Available,
        true,
        false,
        true,
        "target_available",
    );
    mixed.current_target_state.target.window_handle = 999;
    assert_eq!(
        project_session_events_page(&mixed, 5, PerceptionAuthorityState::Authorized),
        Err(ScopedPerceptionError::MixedTarget)
    );

    let valid = page(
        10,
        100,
        ComputerUseInputStatus::Ready,
        ComputerUseTargetStatus::Available,
        true,
        false,
        true,
        "target_available",
    );
    assert_eq!(
        project_session_events_page(&valid, 5, PerceptionAuthorityState::Revoked),
        Err(ScopedPerceptionError::AuthorityRevoked)
    );
    assert_eq!(
        project_session_events_page(&valid, 5, PerceptionAuthorityState::Stopped),
        Err(ScopedPerceptionError::Stopped)
    );
}

#[rstest]
fn session_event_envelopes_preserve_distinct_occurrences() {
    let t = target();
    let e1 = ComputerUseSessionEventEnvelope::Input(ComputerUseSessionEvent {
        kind: ComputerUseSessionEventKind::InputSuspended,
        sequence: 2,
        previous: input_state(t.clone(), ComputerUseInputStatus::Ready, 1, 10, "ok"),
        current: input_state(t.clone(), ComputerUseInputStatus::Suspended, 2, 20, "lock"),
        resume_requirements: None,
    });
    let e2 = ComputerUseSessionEventEnvelope::Target(ComputerUseSessionTargetEvent {
        kind: ComputerUseSessionTargetEventKind::TargetMinimized,
        sequence: 3,
        previous: target_state(
            t.clone(),
            ComputerUseTargetStatus::Available,
            true,
            false,
            true,
            1,
            10,
            "ok",
        ),
        current: target_state(
            t.clone(),
            ComputerUseTargetStatus::Minimized,
            false,
            true,
            false,
            3,
            30,
            "min",
        ),
        recovery_requirements: None,
        continuation_requirements: None,
    });

    let o1 =
        project_session_event_envelope(&e1, &t, 5, PerceptionAuthorityState::Authorized).unwrap();
    let o2 =
        project_session_event_envelope(&e2, &t, 5, PerceptionAuthorityState::Authorized).unwrap();
    assert_eq!(o1.kind, PerceptionEventKind::Occurrence);
    assert_eq!(o2.kind, PerceptionEventKind::Occurrence);
    assert_ne!(o1.occurrence_id, o2.occurrence_id);
    assert_ne!(o1.event_key, o2.event_key);

    let other_target = ComputerUseInputTarget {
        window_handle: 999,
        ..t
    };
    assert_eq!(
        project_session_event_envelope(&e1, &other_target, 5, PerceptionAuthorityState::Authorized),
        Err(ScopedPerceptionError::MixedTarget)
    );
}
