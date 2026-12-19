//! Input-to-compositor frame synchronization fence (`DisplayFrameFence`).
//!
//! Modeled after Skydive's `DisplayFrameFence`: binds a completed physical
//! input timestamp and pre-input sequence fence to the first compositor frame
//! strictly newer than the input (accounting for clock calibration bracket
//! uncertainty and optional RGB digest change detection).

use serde::{Deserialize, Serialize};

pub const MIN_DISPLAY_FENCE_WAIT_MS: u64 = 16;
pub const MAX_DISPLAY_FENCE_WAIT_MS: u64 = 10_000;
pub const DEFAULT_DISPLAY_FENCE_WAIT_MS: u64 = 500;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum DisplayFenceError {
    #[error("display fence stream_id must be non-zero")]
    InvalidStreamId,
    #[error(
        "display fence max_wait_ms ({0}) must be within {MIN_DISPLAY_FENCE_WAIT_MS}..={MAX_DISPLAY_FENCE_WAIT_MS}"
    )]
    InvalidWaitBudget(u64),
    #[error("display fence pixel-change mode requires baseline_rgb_digest")]
    MissingPixelBaseline,
}

/// Immutable synchronization fence minted immediately after an input mutation
/// completes, defining what constitutes the first post-input displayed frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DisplayFrameFence {
    pub stream_id: u64,
    /// Frame sequence already observed at or before input completion.
    pub min_sequence: u64,
    /// Monotonic QPC timestamp (100ns ticks) at input completion, when available.
    #[serde(default)]
    pub input_completed_qpc_100ns: Option<i64>,
    /// Wall-clock unix milliseconds at input completion (diagnostic/correlation).
    pub input_completed_unix_ms: u64,
    /// Maximum bounded time to wait for a matching post-input frame.
    pub max_wait_ms: u64,
    /// When `true` and `baseline_rgb_digest` is set, require a visible RGB change
    /// in addition to sequence/compositor freshness.
    #[serde(default)]
    pub require_pixel_change: bool,
    /// Optional 4-lane RGB digest of the pre-input baseline frame.
    #[serde(default)]
    pub baseline_rgb_digest: Option<u64>,
}

impl DisplayFrameFence {
    pub fn new(
        stream_id: u64,
        min_sequence: u64,
        input_completed_qpc_100ns: Option<i64>,
        input_completed_unix_ms: u64,
        max_wait_ms: u64,
    ) -> Result<Self, DisplayFenceError> {
        let fence = Self {
            stream_id,
            min_sequence,
            input_completed_qpc_100ns,
            input_completed_unix_ms,
            max_wait_ms,
            require_pixel_change: false,
            baseline_rgb_digest: None,
        };
        fence.validate()?;
        Ok(fence)
    }

    #[must_use]
    pub const fn with_pixel_change(mut self, baseline_rgb_digest: u64) -> Self {
        self.require_pixel_change = true;
        self.baseline_rgb_digest = Some(baseline_rgb_digest);
        self
    }

    pub fn validate(&self) -> Result<(), DisplayFenceError> {
        if self.stream_id == 0 {
            return Err(DisplayFenceError::InvalidStreamId);
        }
        if !(MIN_DISPLAY_FENCE_WAIT_MS..=MAX_DISPLAY_FENCE_WAIT_MS).contains(&self.max_wait_ms) {
            return Err(DisplayFenceError::InvalidWaitBudget(self.max_wait_ms));
        }
        if self.require_pixel_change && self.baseline_rgb_digest.is_none() {
            return Err(DisplayFenceError::MissingPixelBaseline);
        }
        Ok(())
    }

    /// Evaluate a candidate live frame against this fence without fabricating
    /// compositor timestamps.
    #[must_use]
    pub fn evaluate(&self, candidate: DisplayFrameCandidate) -> DisplayFenceEvaluation {
        if candidate.stream_id != self.stream_id {
            return DisplayFenceEvaluation::Invalidated {
                reason: DisplayFenceInvalidation::StreamReplaced,
            };
        }
        if candidate.sequence <= self.min_sequence {
            return DisplayFenceEvaluation::Waiting {
                reason: DisplayFenceWaitReason::SequenceNotAdvanced,
            };
        }
        let compositor_latency_us = match (
            self.input_completed_qpc_100ns,
            candidate.compositor_time_100ns,
        ) {
            (Some(input_qpc), Some(frame_qpc)) => {
                // Account for the conservative calibration uncertainty so a
                // frame sampled *before* input finished never satisfies the fence.
                let earliest_frame_qpc = frame_qpc
                    .saturating_sub(candidate.calibration_uncertainty_100ns.max(0));
                if earliest_frame_qpc <= input_qpc {
                    return DisplayFenceEvaluation::Waiting {
                        reason: DisplayFenceWaitReason::CompositorBeforeInput,
                    };
                }
                Some(frame_qpc.saturating_sub(input_qpc).max(0) as u64 / 10)
            }
            (Some(_), None) => {
                if !candidate.fallback_captured_after_input {
                    return DisplayFenceEvaluation::Waiting {
                        reason: DisplayFenceWaitReason::CaptureBeforeInput,
                    };
                }
                None
            }
            (None, _) => {
                if !candidate.fallback_captured_after_input {
                    return DisplayFenceEvaluation::Waiting {
                        reason: DisplayFenceWaitReason::CaptureBeforeInput,
                    };
                }
                None
            }
        };

        let pixel_changed = match (self.baseline_rgb_digest, candidate.rgb_digest) {
            (Some(base), Some(curr)) => Some(base != curr),
            _ => None,
        };
        if self.require_pixel_change && pixel_changed != Some(true) {
            return DisplayFenceEvaluation::Waiting {
                reason: DisplayFenceWaitReason::PixelsUnchanged,
            };
        }
        DisplayFenceEvaluation::Satisfied(DisplayFenceReceipt {
            stream_id: candidate.stream_id,
            sequence: candidate.sequence,
            compositor_latency_us,
            pixel_changed,
        })
    }
}

/// Candidate frame metadata supplied to `DisplayFrameFence::evaluate`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DisplayFrameCandidate {
    pub stream_id: u64,
    pub sequence: u64,
    pub compositor_time_100ns: Option<i64>,
    pub calibration_uncertainty_100ns: i64,
    pub fallback_captured_after_input: bool,
    pub rgb_digest: Option<u64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DisplayFenceWaitReason {
    SequenceNotAdvanced,
    CompositorBeforeInput,
    CaptureBeforeInput,
    PixelsUnchanged,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DisplayFenceInvalidation {
    StreamReplaced,
    SourcePaused,
    SourceStopped,
    UserInterrupted,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct DisplayFenceReceipt {
    pub stream_id: u64,
    pub sequence: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub compositor_latency_us: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pixel_changed: Option<bool>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum DisplayFenceEvaluation {
    Satisfied(DisplayFenceReceipt),
    Waiting { reason: DisplayFenceWaitReason },
    Invalidated { reason: DisplayFenceInvalidation },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum DisplayFenceOutcome {
    Satisfied {
        receipt: DisplayFenceReceipt,
        elapsed_ms: u64,
    },
    TimedOut {
        elapsed_ms: u64,
        last_sequence: u64,
        saw_post_input_frame_without_change: bool,
    },
    Invalidated {
        reason: DisplayFenceInvalidation,
        elapsed_ms: u64,
    },
}
