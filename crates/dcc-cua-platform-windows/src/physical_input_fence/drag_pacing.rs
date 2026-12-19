//! Time feedback is advisory. It cannot grant input authority, replace a
//! preflight, produce a waypoint or change the target of a gesture.
use serde::Serialize;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct DragFeedback {
    pub sampled_moves: u32,
    pub new_frames: u32,
    pub delayed_moves: u32,
    pub max_frame_age_ms: u64,
    pub max_offset_ms: u64,
    pub recovery_moves: u32,
}

#[derive(Default)]
pub(super) struct Backpressure {
    previous_sequence: Option<u64>,
    previous_frame_ms: Option<u64>,
    observed_period_ms: Option<u64>,
    lag_ms: u64,
    pub(super) stats: DragFeedback,
}

impl Backpressure {
    // Estimate source cadence from the actual source clock, excluding time
    // spent at rest before button-down. A stalled stream cannot train its own
    // threshold upward. Isolated long gaps and missing samples never extend it.
    fn observe_period(&mut self, seq: u64, frame_ms: u64, slot_ms: u64) {
        if let (Some(last), Some(previous)) = (self.previous_sequence, self.previous_frame_ms)
            && let Some(steps) = seq.checked_sub(last)
            && let Some(interval) = frame_ms.saturating_sub(previous).checked_div(steps)
            && previous > 0
            && interval > 0
            && interval <= slot_ms * 3
        {
            let recent = self.observed_period_ms.unwrap_or(slot_ms);
            self.observed_period_ms = Some((recent * 3 + interval + 2) / 4);
        }
        self.previous_frame_ms = Some(frame_ms);
    }

    // Retain the two-slot threshold for smooth input. A slower source can
    // add at most half a slot before backpressure. The phase cap is unchanged.
    pub(super) fn adjust(
        &mut self,
        sample: Option<(u64, u64)>,
        step_ms: u64,
        remaining: u64,
        elapsed: u64,
    ) -> u64 {
        let period = step_ms.clamp(16, 50);
        let recovery = (period / 8).max(1);
        if let Some((seq, age)) = sample
            .filter(|(seq, _)| *seq != 0 && self.previous_sequence.is_none_or(|last| *seq >= last))
        {
            let advanced = self.previous_sequence != Some(seq);
            self.stats.sampled_moves += 1;
            self.stats.new_frames += u32::from(advanced);
            // Never count time spent at rest before button-down as pressure.
            let age = age.min(elapsed);
            self.stats.max_frame_age_ms = self.stats.max_frame_age_ms.max(age);
            if advanced {
                self.observe_period(seq, elapsed - age, period);
                self.previous_sequence = Some(seq);
            }
            let extra_grace = self
                .observed_period_ms
                .unwrap_or(period)
                .saturating_sub(period)
                .min(period / 2);
            let threshold = 2 * period + extra_grace;
            if age > threshold {
                let extra = ((age - threshold) / 2).clamp(2, period);
                let before = self.lag_ms;
                self.lag_ms = self
                    .lag_ms
                    .saturating_add(extra)
                    .min(3 * period)
                    .min(remaining.saturating_mul(recovery));
                self.stats.delayed_moves += u32::from(self.lag_ms > before);
            } else if advanced && self.lag_ms > 0 {
                self.lag_ms = self.lag_ms.saturating_sub(recovery);
                self.stats.recovery_moves += 1;
            }
        } else {
            // The viewport is optional. Never wait indefinitely on a paused,
            // disconnected or replaced source.
            self.previous_frame_ms = None;
            self.observed_period_ms = None;
            self.lag_ms = self.lag_ms.saturating_sub(recovery);
        }
        // Reserve enough moves to recover before the requested endpoint.
        self.lag_ms = self.lag_ms.min(remaining.saturating_mul(recovery));
        self.stats.max_offset_ms = self.stats.max_offset_ms.max(self.lag_ms);
        self.lag_ms
    }
}
