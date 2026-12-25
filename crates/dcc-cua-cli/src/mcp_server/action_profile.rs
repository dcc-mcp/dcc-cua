//! Bounded, content-free phase totals for opt-in local benchmarks.
//! No input, image, window identity or application text is retained.

use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::time::Duration;

use dcc_cua_host::{
    HostTimingObserver, HostTimingOutcome, HostTimingPhase, HostTimingRequestKind, HostTimingSample,
};
use serde_json::{Value, json};

#[derive(Default)]
struct Counter {
    calls: AtomicU64,
    nanoseconds: AtomicU64,
}

impl Counter {
    fn add(&self, calls: u64, ns: u64) {
        self.calls.fetch_add(calls, Relaxed);
        self.nanoseconds.fetch_add(ns, Relaxed);
    }
    fn summary(&self) -> Value {
        json!({"count":self.calls.load(Relaxed),"total_ns":self.nanoseconds.load(Relaxed)})
    }
}

#[derive(Default)]
pub(super) struct ActionProfile {
    requested: Counter,
    phases: [Counter; HostTimingPhase::COUNT],
    projection: Counter,
}

impl HostTimingObserver for ActionProfile {
    fn record(&self, sample: HostTimingSample) {
        if sample.kind != HostTimingRequestKind::ExecuteAction
            || sample.outcome != HostTimingOutcome::Returned
        {
            return;
        }
        self.requested.add(1, sample.elapsed_ns);
        for stage in sample.stages {
            self.phases[stage.phase as usize].add(stage.count, stage.total_ns);
        }
    }
}

impl ActionProfile {
    pub(super) fn record_projection(&self, elapsed: Duration) {
        self.projection
            .add(1, elapsed.as_nanos().try_into().unwrap_or(u64::MAX));
    }

    pub(super) fn report(&self) -> Value {
        use HostTimingPhase as Phase;
        let summary = |phase: Phase| self.phases[phase as usize].summary();
        json!({
            "scope": "local_host_execute_action_and_mcp_probes",
            "returned": self.requested.summary(),
            "session_authorization": summary(Phase::SessionAuthorization),
            "input_queue": summary(Phase::RawInputQueue),
            "batch_lease": summary(Phase::BatchLease),
            "pre_dispatch": summary(Phase::PreDispatch),
            "overlay_yield": summary(Phase::OverlayYield),
            "overlay_restore": summary(Phase::OverlayRestore),
            "native_action": summary(Phase::NativeAction),
            "post_wait": summary(Phase::PostActionWait),
            "post_observation": summary(Phase::PostObservation),
            "initial_target": summary(Phase::InitialTarget),
            "capture_exclusion": summary(Phase::CaptureExclusion),
            "validation_capture": summary(Phase::ValidationCapture),
            "target_refresh": summary(Phase::TargetRefresh),
            "publication_target": summary(Phase::PublicationTarget),
            "publication_capture": summary(Phase::PublicationCapture),
            "verification": summary(Phase::Verification),
            "pixel_projection": self.projection.summary(),
        })
    }
}

#[cfg(test)]
mod tests {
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
        ] {
            assert_eq!(report[name], json!({"count": count, "total_ns": total_ns}));
        }
    }
}
