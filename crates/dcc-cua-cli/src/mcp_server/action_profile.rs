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
    pre_dispatch: Counter,
    native: Counter,
    queue: Counter,
    post_wait: Counter,
    post_observation: Counter,
    verification: Counter,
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
            let counter = match stage.phase {
                HostTimingPhase::PreDispatch => &self.pre_dispatch,
                HostTimingPhase::RawInputQueue => &self.queue,
                HostTimingPhase::NativeAction => &self.native,
                HostTimingPhase::PostActionWait => &self.post_wait,
                HostTimingPhase::PostObservation => &self.post_observation,
                HostTimingPhase::Verification => &self.verification,
                _ => continue,
            };
            counter.add(stage.count, stage.total_ns);
        }
    }
}

impl ActionProfile {
    pub(super) fn record_projection(&self, elapsed: Duration) {
        self.projection
            .add(1, elapsed.as_nanos().try_into().unwrap_or(u64::MAX));
    }

    pub(super) fn report(&self) -> Value {
        json!({"scope":"local_host_execute_action_and_mcp_probes",
            "returned":self.requested.summary(),"pre_dispatch":self.pre_dispatch.summary(),
            "input_queue":self.queue.summary(),
            "native_action":self.native.summary(),"post_wait":self.post_wait.summary(),
            "post_observation":self.post_observation.summary(),"verification":self.verification.summary(),
            "pixel_projection":self.projection.summary()})
    }
}
