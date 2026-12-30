use super::*;
use rstest::rstest;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
enum RenderState {
    Running,
    Finished,
}

fn sample(
    source: u64,
    generation: u64,
    sequence: u64,
    state: RenderState,
) -> ScopedObservation<u64, RenderState> {
    let scope = PerceptionScope::new(source, generation).unwrap();
    let key = state_event_key(&source.to_string(), generation, sequence);
    ScopedObservation::new_state(scope, key, sequence, sequence * 17, state).unwrap()
}

fn occurrence(
    source: u64,
    generation: u64,
    sequence: u64,
    occurrence_id: &str,
    state: RenderState,
) -> ScopedObservation<u64, RenderState> {
    let scope = PerceptionScope::new(source, generation).unwrap();
    let key = occurrence_event_key(&source.to_string(), generation, occurrence_id);
    ScopedObservation::new_occurrence(scope, key, occurrence_id, sequence, sequence * 17, state)
        .unwrap()
}

#[rstest]
fn capabilities_are_strictly_read_only_without_runtime() {
    let caps = compiled_capabilities();
    assert_eq!(caps.capability.as_ref(), SCOPED_PERCEPTION_CAPABILITY);
    assert!(caps.read_only);
    assert!(!caps.grants_input_authority);
    assert!(!caps.infers_user_intent);
    assert!(caps.supports_state_change_filter);
    assert!(caps.supports_occurrence_events);
    assert!(caps.supports_resync_rejection);
    assert!(caps.supports_explicit_stop_invalidation);
    assert!(caps.supports_generation_fencing);
    assert!(caps.supports_revocation_invalidation);
    assert_eq!(caps.max_payload_bytes, MAX_PAYLOAD_BYTES);

    let encoded: String = serde_json::to_string(&caps).unwrap();
    let decoded: ScopedPerceptionCapabilities = serde_json::from_str(&encoded).unwrap();
    assert_eq!(decoded, caps);
    assert!(matches!(decoded.capability, Cow::Owned(_)));
}

#[rstest]
fn two_consumers_get_identical_deterministic_state_changes() {
    let scope = PerceptionScope::new(31, 7).unwrap();
    let mut consumer_a = ScopedChangeFilter::new(scope.clone()).unwrap();
    let mut consumer_b = ScopedChangeFilter::new(scope).unwrap();
    let mut emitted = vec![];
    for (seq, state) in [
        (1, RenderState::Running),
        (2, RenderState::Running),
        (3, RenderState::Finished),
        (3, RenderState::Finished),
        (2, RenderState::Running),
        (4, RenderState::Finished),
    ] {
        let obs = sample(31, 7, seq, state);
        let a = consumer_a.observe_state(&obs);
        let b = consumer_b.observe_state(&obs);
        assert_eq!(a, b);
        if a.emits_observation() {
            emitted.push((seq, obs.event_key));
        }
    }
    assert_eq!(emitted, vec![(3, "state:31:g7:s3".to_owned())]);
}

#[rstest]
fn distinct_occurrences_are_not_state_collapsed() {
    let scope = PerceptionScope::new(31, 7).unwrap();
    let mut filter = ScopedChangeFilter::new(scope).unwrap();

    let first = occurrence(31, 7, 1, "render-001", RenderState::Finished);
    let second = occurrence(31, 7, 2, "render-002", RenderState::Finished);
    let dup = occurrence(31, 7, 3, "render-001", RenderState::Finished);

    assert_eq!(
        filter.observe_occurrence(&first),
        FilterDecision::Occurrence
    );
    assert_eq!(
        filter.observe_occurrence(&second),
        FilterDecision::Occurrence
    );
    assert_eq!(
        filter.observe_occurrence(&dup),
        FilterDecision::DuplicateOccurrence
    );
    // State filter rejects occurrence kind rather than collapsing it.
    assert_eq!(filter.observe_state(&first), FilterDecision::WrongKind);
}

#[rstest]
fn wrong_source_and_old_generation_are_rejected() {
    let scope = PerceptionScope::new(31, 7).unwrap();
    let mut filter = ScopedChangeFilter::new(scope).unwrap();
    assert_eq!(
        filter.observe_state(&sample(31, 7, 1, RenderState::Running)),
        FilterDecision::Baseline
    );
    for (src, generation) in [(42, 7), (31, 6), (31, 8)] {
        let decision = filter.observe_state(&sample(src, generation, 100, RenderState::Finished));
        assert_eq!(decision, FilterDecision::WrongScope);
        assert!(decision.is_rejected());
    }
    assert_eq!(
        filter.observe_state(&sample(31, 7, 2, RenderState::Finished)),
        FilterDecision::Changed
    );
}

#[rstest]
fn stop_and_revoke_invalidate_pending_observations() {
    let mut stopped = ScopedChangeFilter::new(PerceptionScope::new(31, 7).unwrap()).unwrap();
    assert_eq!(
        stopped.observe_state(&sample(31, 7, 1, RenderState::Running)),
        FilterDecision::Baseline
    );
    stopped.stop();
    assert!(!stopped.is_active());
    assert_eq!(stopped.authority_state(), PerceptionAuthorityState::Stopped);
    assert_eq!(
        stopped.observe_state(&sample(31, 7, 2, RenderState::Finished)),
        FilterDecision::Stopped
    );
    assert_eq!(
        stopped.observe_occurrence(&occurrence(31, 7, 3, "render-x", RenderState::Finished)),
        FilterDecision::Stopped
    );

    let mut revoked = ScopedChangeFilter::new(PerceptionScope::new(31, 7).unwrap()).unwrap();
    assert_eq!(
        revoked.observe_state(&sample(31, 7, 1, RenderState::Running)),
        FilterDecision::Baseline
    );
    revoked.revoke();
    assert!(!revoked.is_active());
    assert_eq!(revoked.authority_state(), PerceptionAuthorityState::Revoked);
    assert_eq!(
        revoked.observe_state(&sample(31, 7, 2, RenderState::Finished)),
        FilterDecision::Revoked
    );
    assert_eq!(
        revoked.observe_occurrence(&occurrence(31, 7, 3, "render-y", RenderState::Finished)),
        FilterDecision::Revoked
    );
}

#[rstest]
fn payload_and_identity_bounds_are_enforced() {
    assert_eq!(
        PerceptionSourceId::new("", 10, 20),
        Err(ScopedPerceptionError::InvalidSourceId)
    );
    assert_eq!(
        PerceptionSourceId::new("sess", 0, 20),
        Err(ScopedPerceptionError::InvalidTargetBinding)
    );
    assert_eq!(
        PerceptionScope::new(1_u64, 0),
        Err(ScopedPerceptionError::InvalidGeneration)
    );
    let scope = PerceptionScope::new(1_u64, 1).unwrap();
    let oversized = "a".repeat(MAX_PAYLOAD_BYTES + 1);
    assert!(matches!(
        ScopedObservation::new_state(scope, "k", 1, 1, oversized),
        Err(ScopedPerceptionError::PayloadTooLarge { .. })
    ));

    let max_source =
        PerceptionSourceId::new("s".repeat(MAX_SOURCE_ID_CHARS), u32::MAX, u64::MAX).unwrap();
    let max_scope = PerceptionScope::new(max_source.clone(), u64::MAX).unwrap();
    let max_occ_id = "o".repeat(MAX_OCCURRENCE_ID_CHARS);
    let max_key = occurrence_event_key(&max_source.canonical_key(), u64::MAX, &max_occ_id);
    assert!(max_key.chars().count() <= MAX_EVENT_KEY_CHARS);
    assert!(
        ScopedObservation::new_occurrence(max_scope, max_key, max_occ_id, u64::MAX, 1, true)
            .is_ok()
    );
}

#[rstest]
fn generated_snapshot_stream_reports_exact_transitions() {
    for seed in 0_u64..32 {
        let mut filter = ScopedChangeFilter::new(PerceptionScope::new(seed, 1).unwrap()).unwrap();
        let mut count = 0;
        let mut expected = 0;
        let mut previous = None;
        for seq in 1..=128 {
            let state = if ((seq * 17 + seed * 11) % 13) < 4 {
                RenderState::Finished
            } else {
                RenderState::Running
            };
            if previous.as_ref().is_some_and(|v| v != &state) {
                expected += 1;
            }
            let obs = sample(seed, 1, seq, state.clone());
            if filter.observe_state(&obs) == FilterDecision::Changed {
                count += 1;
            }
            assert_eq!(filter.observe_state(&obs), FilterDecision::StaleOrReplay);
            previous = Some(state);
        }
        assert_eq!(count, expected);
    }
}
