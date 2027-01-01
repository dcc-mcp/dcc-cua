use super::*;
use dcc_cua_host::{HOST_TIMING_SCHEMA, HostTimingStageSummary};
use rstest::rstest;

#[rstest]
fn action_profile_keeps_returned_action_totals_and_nested_counts_separate() {
    use HostTimingPhase as Phase;
    let profile = ActionProfile::default();
    let sample = HostTimingSample {
        schema: HOST_TIMING_SCHEMA,
        sequence: 1,
        kind: HostTimingRequestKind::ExecuteAction,
        outcome: HostTimingOutcome::Returned,
        elapsed_ns: 100,
        stages: [
            (Phase::BatchLease, 1, 3),
            (Phase::PreDispatch, 6, 12),
            (Phase::OverlayYield, 2, 20),
            (Phase::OverlayRestore, 2, 5),
            (Phase::PostObservation, 1, 50),
            (Phase::ValidationCapture, 2, 8),
            (Phase::PublicationCapture, 2, 23),
        ]
        .into_iter()
        .map(|(phase, count, total_ns)| HostTimingStageSummary {
            phase,
            count,
            total_ns,
            dropped_count: 0,
        })
        .collect(),
    };
    profile.record(HostTimingSample {
        kind: HostTimingRequestKind::Snapshot,
        ..sample.clone()
    });
    profile.record(HostTimingSample {
        outcome: HostTimingOutcome::Error,
        ..sample.clone()
    });
    profile.record(sample);
    let report = profile.report();
    for (name, count, total_ns) in [
        ("returned", 1, 100),
        ("batch_lease", 1, 3),
        ("pre_dispatch", 6, 12),
        ("overlay_yield", 2, 20),
        ("overlay_restore", 2, 5),
        ("post_observation", 1, 50),
        ("validation_capture", 2, 8),
        ("publication_capture", 2, 23),
        ("capture_exclusion", 0, 0),
        ("post_observation_outer", 0, 0),
        ("response_projection", 0, 0),
    ] {
        assert_eq!(report[name], json!({"count": count, "total_ns": total_ns}));
    }
}

#[rstest]
fn action_profile_keeps_diagnostic_phases_isolated_from_host_samples() {
    use HostTimingPhase as Phase;
    let profile = ActionProfile::default();
    let sample = HostTimingSample {
        schema: HOST_TIMING_SCHEMA,
        sequence: 1,
        kind: HostTimingRequestKind::ExecuteAction,
        outcome: HostTimingOutcome::Returned,
        elapsed_ns: 10_000,
        stages: [
            (Phase::PostObservation, 1, 4_000),
            (Phase::PostObservationOutsideCapture, 1, 5_000),
            (Phase::ResponseProjection, 1, 300),
        ]
        .into_iter()
        .map(|(phase, count, total_ns)| HostTimingStageSummary {
            phase,
            count,
            total_ns,
            dropped_count: 0,
        })
        .collect(),
    };
    profile.record(sample);
    profile.record_mcp_projection(Duration::from_nanos(700));
    let report = profile.report();
    assert_eq!(
        report["post_observation"],
        json!({"count": 1, "total_ns": 4000})
    );
    assert_eq!(
        report["post_observation_outer"],
        json!({"count": 1, "total_ns": 5000})
    );
    assert_eq!(
        report["response_projection"],
        json!({"count": 2, "total_ns": 1000})
    );
}
