//! Bounded encoder telemetry. No pixels, paths or frame histories retained.
use serde_json::{Value, json};
use std::time::Duration;

// 0.25 ms bins up to one second. The overflow bucket is reported separately.
#[derive(Default)]
pub(super) struct StageTimer {
    bins: Vec<u32>,
    count: u64,
    peak_us: u64,
}

impl StageTimer {
    const STEP_US: u64 = 250;
    const OVERFLOW: usize = 4001;

    pub(super) fn push(&mut self, elapsed: Duration) {
        if self.bins.is_empty() {
            self.bins.resize(Self::OVERFLOW + 1, 0);
        }
        let us = u64::try_from(elapsed.as_micros()).unwrap_or(u64::MAX);
        let bin = us.div_ceil(Self::STEP_US).min(Self::OVERFLOW as u64) as usize;
        self.bins[bin] = self.bins[bin].saturating_add(1);
        self.count += 1;
        self.peak_us = self.peak_us.max(us);
    }

    fn percentile(&self, fraction: u64) -> Option<u64> {
        let mut remaining = (self.count * fraction).div_ceil(100);
        for (bin, count) in self.bins.iter().take(Self::OVERFLOW).enumerate() {
            remaining = remaining.saturating_sub(u64::from(*count));
            if remaining == 0 {
                return Some(bin as u64 * Self::STEP_US);
            }
        }
        None
    }

    pub(super) fn report(&self) -> Value {
        json!({
            "n": self.count,
            "p50_upper_us": self.percentile(50),
            "p95_upper_us": self.percentile(95),
            "max_us": (self.count > 0).then_some(self.peak_us),
            "over_one_second": self.bins.get(Self::OVERFLOW).copied().unwrap_or_default()
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_samples_are_unknown_and_overflow_is_not_clipped() {
        let mut timer = StageTimer::default();
        assert!(timer.report()["p50_upper_us"].is_null());
        for us in [0, 251, 1000000, 1500000] {
            timer.push(Duration::from_micros(us));
        }
        let report = timer.report();
        assert_eq!(report["p50_upper_us"], 500);
        assert!(report["p95_upper_us"].is_null());
        assert_eq!(report["max_us"], 1500000);
        assert_eq!(report["over_one_second"], 1);
    }
}
