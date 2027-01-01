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

    pub(super) fn record_mcp_projection(&self, elapsed: Duration) {
        self.phases[HostTimingPhase::ResponseProjection as usize]
            .add(1, elapsed.as_nanos().try_into().unwrap_or(u64::MAX));
    }

    /// Only `execute_action` contributes MCP tool-result projection timing;
    /// other task methods must not pollute the action profile.
    pub(super) fn for_method(&self, method: &str) -> Option<&Self> {
        (method == "execute_action").then_some(self)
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
            "post_observation_outer": summary(Phase::PostObservationOutsideCapture),
            "response_projection": summary(Phase::ResponseProjection),
            "pixel_projection": self.projection.summary(),
        })
    }
}

/// Measure only the MCP tool-result projection itself, and only on success.
/// The surrounding `call_tool` elapsed time covers the whole Host RPC and
/// must never be counted as response projection.
pub(super) fn project_tool_result(
    profile: Option<&ActionProfile>,
    host: Value,
    attachment_bytes: Option<&[u8]>,
    summary: Option<&str>,
    projection: crate::mcp_output::ResponseProjection,
) -> Result<Value, String> {
    let start = profile.map(|_| std::time::Instant::now());
    let result =
        crate::mcp_output::project_tool_result(host, attachment_bytes, summary, projection);
    if let (Ok(_), Some(profile), Some(start)) = (&result, profile, start) {
        profile.record_mcp_projection(start.elapsed());
    }
    result
}

#[cfg(test)]
mod tests;
