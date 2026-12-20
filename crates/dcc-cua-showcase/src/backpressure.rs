//! Independent recording queue backpressure tracking and explicit overload
//! error classification (`RecordingQueueFull`, `ModelBacklogOverflow`,
//! `EncoderFallingBehind`).

use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{ShowcaseError, ShowcaseErrorCode};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BackpressureLevel {
    Healthy,
    Elevated,
    Saturated,
}

/// Configurable thresholds controlling when recording backpressure escalates to
/// explicit typed errors (`RecordingQueueFull`, `ModelBacklogOverflow`,
/// `EncoderFallingBehind`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackpressurePolicy {
    /// Fail with `RecordingQueueFull` once this many consecutive offers hit a full queue.
    /// `0` disables fail-fast (telemetry-only mode).
    pub max_consecutive_queue_full: u64,
    /// Fail with `ModelBacklogOverflow` if pending model requests exceed this limit.
    /// `0` disables model backlog failure.
    pub max_model_pending: usize,
    /// Fail with `EncoderFallingBehind` once this many consecutive frames exceed
    /// `encoder_lag_multiplier` times the nominal frame budget. `0` disables fail-fast.
    pub max_consecutive_slow_encodes: u64,
    /// Budget multiplier in percent (e.g. `150` = 1.5x nominal frame interval).
    pub encoder_budget_percent: u64,
}

impl Default for BackpressurePolicy {
    fn default() -> Self {
        Self {
            // Default preserves telemetry reporting without aborting existing
            // bursty recordings; callers can enable strict fail-fast thresholds.
            max_consecutive_queue_full: 0,
            max_model_pending: 0,
            max_consecutive_slow_encodes: 0,
            encoder_budget_percent: 150,
        }
    }
}

impl BackpressurePolicy {
    /// Strict real-time policy suitable for continuous Skydive-style streaming
    /// where sustained overload must surface explicitly instead of silently lagging.
    #[must_use]
    pub const fn strict_realtime() -> Self {
        Self {
            max_consecutive_queue_full: 12,
            max_model_pending: 4,
            max_consecutive_slow_encodes: 15,
            encoder_budget_percent: 150,
        }
    }
}

/// Snapshot of independent recording queue depth, encoder pace, and model backlog.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackpressureSnapshot {
    pub level: BackpressureLevel,
    pub queue_capacity: usize,
    pub queue_depth: usize,
    pub queue_high_watermark: usize,
    pub frames_enqueued: u64,
    pub frames_encoded: u64,
    pub queue_full_drops: u64,
    pub consecutive_queue_full: u64,
    pub frame_budget_us: u64,
    pub last_encode_us: u64,
    pub max_encode_us: u64,
    pub ema_encode_us: u64,
    pub consecutive_slow_encodes: u64,
    pub model_pending_requests: usize,
    pub model_backlog_drops: u64,
}

impl BackpressureSnapshot {
    #[must_use]
    pub fn to_json(&self) -> Value {
        json!(self)
    }
}

/// Lock-free atomic backpressure tracker shared between the recording producer
/// queue, model caller, and blocking encoder worker.
#[derive(Debug)]
pub struct RecordingBackpressureTracker {
    queue_capacity: usize,
    frame_budget_us: u64,
    policy: BackpressurePolicy,
    queue_depth: AtomicUsize,
    queue_high_watermark: AtomicUsize,
    frames_enqueued: AtomicU64,
    frames_encoded: AtomicU64,
    queue_full_drops: AtomicU64,
    consecutive_queue_full: AtomicU64,
    last_encode_us: AtomicU64,
    max_encode_us: AtomicU64,
    ema_encode_us: AtomicU64,
    consecutive_slow_encodes: AtomicU64,
    model_pending_requests: AtomicUsize,
    model_backlog_drops: AtomicU64,
}

impl RecordingBackpressureTracker {
    #[must_use]
    pub fn new(queue_capacity: usize, fps: u32, policy: BackpressurePolicy) -> Self {
        let frame_budget_us = 1_000_000_u64
            .checked_div(u64::from(fps.max(1)))
            .unwrap_or(33_333);
        Self {
            queue_capacity: queue_capacity.max(1),
            frame_budget_us,
            policy,
            queue_depth: AtomicUsize::new(0),
            queue_high_watermark: AtomicUsize::new(0),
            frames_enqueued: AtomicU64::new(0),
            frames_encoded: AtomicU64::new(0),
            queue_full_drops: AtomicU64::new(0),
            consecutive_queue_full: AtomicU64::new(0),
            last_encode_us: AtomicU64::new(0),
            max_encode_us: AtomicU64::new(0),
            ema_encode_us: AtomicU64::new(0),
            consecutive_slow_encodes: AtomicU64::new(0),
            model_pending_requests: AtomicUsize::new(0),
            model_backlog_drops: AtomicU64::new(0),
        }
    }

    /// Record a successfully enqueued frame in the independent recording queue.
    pub fn record_enqueued(&self) {
        self.frames_enqueued.fetch_add(1, Ordering::Relaxed);
        self.consecutive_queue_full.store(0, Ordering::Relaxed);
        let depth = self.queue_depth.fetch_add(1, Ordering::AcqRel) + 1;
        self.queue_high_watermark
            .fetch_max(depth, Ordering::Relaxed);
    }

    /// Record a frame dropped because the bounded recording queue was full.
    /// Returns an explicit `ShowcaseErrorCode::RecordingQueueFull` error when
    /// `policy.max_consecutive_queue_full` is configured and reached.
    pub fn record_queue_full(&self) -> Result<(), ShowcaseError> {
        let total = self.queue_full_drops.fetch_add(1, Ordering::Relaxed) + 1;
        let streak = self.consecutive_queue_full.fetch_add(1, Ordering::AcqRel) + 1;
        let limit = self.policy.max_consecutive_queue_full;
        if limit > 0 && streak >= limit {
            return Err(ShowcaseError::new(
                ShowcaseErrorCode::RecordingQueueFull,
                format!(
                    "recording queue saturated: {streak} consecutive drops ({total} total, capacity {})",
                    self.queue_capacity
                ),
            ));
        }
        Ok(())
    }

    /// Record that the encoder dequeued a frame from the recording queue.
    pub fn record_dequeued(&self) {
        let _ = self
            .queue_depth
            .fetch_update(Ordering::AcqRel, Ordering::Acquire, |d| {
                Some(d.saturating_sub(1))
            });
    }

    /// Record completion time for one encoded frame and detect sustained
    /// `EncoderFallingBehind` conditions.
    pub fn record_encoded(&self, elapsed: Duration) -> Result<(), ShowcaseError> {
        let us = u64::try_from(elapsed.as_micros()).unwrap_or(u64::MAX);
        self.frames_encoded.fetch_add(1, Ordering::Relaxed);
        self.last_encode_us.store(us, Ordering::Relaxed);
        self.max_encode_us.fetch_max(us, Ordering::Relaxed);
        let prev_ema = self.ema_encode_us.load(Ordering::Relaxed);
        let next_ema = if prev_ema == 0 {
            us
        } else {
            (prev_ema.saturating_mul(3).saturating_add(us)) / 4
        };
        self.ema_encode_us.store(next_ema, Ordering::Relaxed);

        let budget_limit_us = self
            .frame_budget_us
            .saturating_mul(self.policy.encoder_budget_percent.max(100))
            / 100;
        if us > budget_limit_us {
            let streak = self.consecutive_slow_encodes.fetch_add(1, Ordering::AcqRel) + 1;
            let limit = self.policy.max_consecutive_slow_encodes;
            if limit > 0 && streak >= limit {
                return Err(ShowcaseError::new(
                    ShowcaseErrorCode::EncoderFallingBehind,
                    format!(
                        "video encoder falling behind target cadence: {streak} consecutive frames exceeded {}us budget (last={us}us, ema={next_ema}us)",
                        budget_limit_us
                    ),
                ));
            }
        } else {
            self.consecutive_slow_encodes.store(0, Ordering::Relaxed);
        }
        Ok(())
    }

    /// Track upstream model inference backlog. Returns an explicit
    /// `ShowcaseErrorCode::ModelBacklogOverflow` error if `pending` exceeds
    /// `policy.max_model_pending`.
    pub fn update_model_pending(&self, pending: usize) -> Result<(), ShowcaseError> {
        self.model_pending_requests
            .store(pending, Ordering::Release);
        let limit = self.policy.max_model_pending;
        if limit > 0 && pending > limit {
            let drops = self.model_backlog_drops.fetch_add(1, Ordering::Relaxed) + 1;
            return Err(ShowcaseError::new(
                ShowcaseErrorCode::ModelBacklogOverflow,
                format!(
                    "model inference backlog overflow: {pending} pending requests exceeds limit {limit} ({drops} overflow events)"
                ),
            ));
        }
        Ok(())
    }

    #[must_use]
    pub fn queue_full_drops(&self) -> u64 {
        self.queue_full_drops.load(Ordering::Relaxed)
    }

    #[must_use]
    pub fn snapshot(&self) -> BackpressureSnapshot {
        let queue_depth = self.queue_depth.load(Ordering::Acquire);
        let consecutive_queue_full = self.consecutive_queue_full.load(Ordering::Acquire);
        let ema_encode_us = self.ema_encode_us.load(Ordering::Relaxed);
        let consecutive_slow_encodes = self.consecutive_slow_encodes.load(Ordering::Acquire);
        let model_pending_requests = self.model_pending_requests.load(Ordering::Acquire);

        let level = if consecutive_queue_full >= 3
            || consecutive_slow_encodes >= 5
            || (self.policy.max_model_pending > 0
                && model_pending_requests > self.policy.max_model_pending)
        {
            BackpressureLevel::Saturated
        } else if queue_depth.saturating_mul(4) >= self.queue_capacity.saturating_mul(3)
            || ema_encode_us.saturating_mul(100) >= self.frame_budget_us.saturating_mul(85)
            || consecutive_queue_full > 0
        {
            BackpressureLevel::Elevated
        } else {
            BackpressureLevel::Healthy
        };

        BackpressureSnapshot {
            level,
            queue_capacity: self.queue_capacity,
            queue_depth,
            queue_high_watermark: self.queue_high_watermark.load(Ordering::Relaxed),
            frames_enqueued: self.frames_enqueued.load(Ordering::Relaxed),
            frames_encoded: self.frames_encoded.load(Ordering::Relaxed),
            queue_full_drops: self.queue_full_drops.load(Ordering::Relaxed),
            consecutive_queue_full,
            frame_budget_us: self.frame_budget_us,
            last_encode_us: self.last_encode_us.load(Ordering::Relaxed),
            max_encode_us: self.max_encode_us.load(Ordering::Relaxed),
            ema_encode_us,
            consecutive_slow_encodes,
            model_pending_requests,
            model_backlog_drops: self.model_backlog_drops.load(Ordering::Relaxed),
        }
    }
}

#[cfg(test)]
mod tests;
