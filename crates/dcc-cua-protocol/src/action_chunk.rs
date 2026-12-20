//! Bounded action sequences and timed-slice continuous trajectories.
//!
//! Inspired by Lumine2 Server's chunked time-sliced action protocol (6 x 33ms
//! continuous input slices per observation) and speculative multi-action batching,
//! while enforcing DCC-CUA's fail-closed observation fence and physical Escape
//! interruption invariants on every step/slice.

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

pub const MAX_ACTION_SEQUENCE_STEPS: usize = 16;
pub const MAX_TRAJECTORY_SLICES: usize = 16;
pub const MIN_SLICE_DURATION_MS: u32 = 16;
pub const MAX_SLICE_DURATION_MS: u32 = 100;
pub const MAX_TRAJECTORY_DURATION_MS: u32 = 500;
pub const MAX_SLICE_DELTA_PX: i32 = 2_000;
pub const MAX_SLICE_WHEEL_STEPS: i32 = 20;
pub const MAX_SLICE_HELD_KEYS: usize = 6;
pub const MAX_SLICE_MOUSE_BUTTONS: usize = 3;

const ALLOWED_SEQUENCE_ACTIONS: &[&str] = &[
    "click",
    "double_click",
    "right_click",
    "move",
    "drag",
    "scroll",
    "type_text",
    "keypress",
    "hotkey",
    "wait",
];

const ALLOWED_MOUSE_BUTTONS: &[&str] = &["left", "middle", "right"];

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ActionChunkError {
    #[error("observation_id must be a non-empty string")]
    MissingObservationId,
    #[error("sequence must contain 1..={MAX_ACTION_SEQUENCE_STEPS} steps")]
    InvalidStepCount,
    #[error("step {index} uses unsupported action '{action}'")]
    UnsupportedAction { index: usize, action: String },
    #[error("fence_check_before_step must remain true (fail-closed)")]
    FenceCheckDisabled,
    #[error("trajectory must contain 1..={MAX_TRAJECTORY_SLICES} slices")]
    InvalidSliceCount,
    #[error(
        "slice {index} duration_ms={duration_ms} must be within {MIN_SLICE_DURATION_MS}..={MAX_SLICE_DURATION_MS}"
    )]
    InvalidSliceDuration { index: usize, duration_ms: u32 },
    #[error("trajectory total duration {total_ms}ms exceeds {MAX_TRAJECTORY_DURATION_MS}ms")]
    TrajectoryTooLong { total_ms: u32 },
    #[error("slice {index} pointer delta ({dx}, {dy}) exceeds +/-{MAX_SLICE_DELTA_PX}")]
    DeltaOutOfRange { index: usize, dx: i32, dy: i32 },
    #[error("slice {index} wheel delta ({wheel_x}, {wheel_y}) exceeds +/-{MAX_SLICE_WHEEL_STEPS}")]
    WheelOutOfRange {
        index: usize,
        wheel_x: i32,
        wheel_y: i32,
    },
    #[error("slice {index} has too many held_keys (max {MAX_SLICE_HELD_KEYS})")]
    TooManyHeldKeys { index: usize },
    #[error("slice {index} has invalid or excessive mouse_buttons")]
    InvalidMouseButtons { index: usize },
    #[error("timed trajectories must remain interruptible between slices")]
    TrajectoryNotInterruptible,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ActionSequenceStep {
    pub action: String,
    #[serde(default)]
    pub x: Option<f64>,
    #[serde(default)]
    pub y: Option<f64>,
    #[serde(default)]
    pub to_x: Option<f64>,
    #[serde(default)]
    pub to_y: Option<f64>,
    #[serde(default)]
    pub button: Option<String>,
    #[serde(default)]
    pub text: Option<String>,
    #[serde(default)]
    pub keys: Vec<String>,
    #[serde(default)]
    pub scroll_x: Option<i32>,
    #[serde(default)]
    pub scroll_y: Option<i32>,
    #[serde(default)]
    pub duration_ms: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ActionSequenceRequest {
    pub observation_id: String,
    pub steps: Vec<ActionSequenceStep>,
    #[serde(default = "default_true")]
    pub fence_check_before_step: bool,
    #[serde(default = "default_true")]
    pub capture_final: bool,
}

impl ActionSequenceRequest {
    pub fn validate(&self) -> Result<(), ActionChunkError> {
        if self.observation_id.trim().is_empty() {
            return Err(ActionChunkError::MissingObservationId);
        }
        if !self.fence_check_before_step {
            return Err(ActionChunkError::FenceCheckDisabled);
        }
        if self.steps.is_empty() || self.steps.len() > MAX_ACTION_SEQUENCE_STEPS {
            return Err(ActionChunkError::InvalidStepCount);
        }
        for (index, step) in self.steps.iter().enumerate() {
            if !ALLOWED_SEQUENCE_ACTIONS.contains(&step.action.as_str()) {
                return Err(ActionChunkError::UnsupportedAction {
                    index,
                    action: step.action.clone(),
                });
            }
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TimedSlice {
    pub duration_ms: u32,
    #[serde(default)]
    pub dx: i32,
    #[serde(default)]
    pub dy: i32,
    #[serde(default)]
    pub wheel_x: i32,
    #[serde(default)]
    pub wheel_y: i32,
    #[serde(default)]
    pub held_keys: Vec<String>,
    #[serde(default)]
    pub mouse_buttons: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TimedTrajectoryRequest {
    pub observation_id: String,
    pub slices: Vec<TimedSlice>,
    #[serde(default = "default_true")]
    pub interruptible: bool,
    #[serde(default = "default_true")]
    pub capture_final: bool,
}

impl TimedTrajectoryRequest {
    pub fn validate(&self) -> Result<u32, ActionChunkError> {
        if self.observation_id.trim().is_empty() {
            return Err(ActionChunkError::MissingObservationId);
        }
        if !self.interruptible {
            return Err(ActionChunkError::TrajectoryNotInterruptible);
        }
        if self.slices.is_empty() || self.slices.len() > MAX_TRAJECTORY_SLICES {
            return Err(ActionChunkError::InvalidSliceCount);
        }
        let mut total_ms = 0_u32;
        for (index, slice) in self.slices.iter().enumerate() {
            if !(MIN_SLICE_DURATION_MS..=MAX_SLICE_DURATION_MS).contains(&slice.duration_ms) {
                return Err(ActionChunkError::InvalidSliceDuration {
                    index,
                    duration_ms: slice.duration_ms,
                });
            }
            if slice.dx.abs() > MAX_SLICE_DELTA_PX || slice.dy.abs() > MAX_SLICE_DELTA_PX {
                return Err(ActionChunkError::DeltaOutOfRange {
                    index,
                    dx: slice.dx,
                    dy: slice.dy,
                });
            }
            if slice.wheel_x.abs() > MAX_SLICE_WHEEL_STEPS
                || slice.wheel_y.abs() > MAX_SLICE_WHEEL_STEPS
            {
                return Err(ActionChunkError::WheelOutOfRange {
                    index,
                    wheel_x: slice.wheel_x,
                    wheel_y: slice.wheel_y,
                });
            }
            if slice.held_keys.len() > MAX_SLICE_HELD_KEYS
                || slice.held_keys.iter().any(|k| k.trim().is_empty())
            {
                return Err(ActionChunkError::TooManyHeldKeys { index });
            }
            if slice.mouse_buttons.len() > MAX_SLICE_MOUSE_BUTTONS
                || slice
                    .mouse_buttons
                    .iter()
                    .any(|b| !ALLOWED_MOUSE_BUTTONS.contains(&b.as_str()))
            {
                return Err(ActionChunkError::InvalidMouseButtons { index });
            }
            total_ms = total_ms.saturating_add(slice.duration_ms);
        }
        if total_ms > MAX_TRAJECTORY_DURATION_MS {
            return Err(ActionChunkError::TrajectoryTooLong { total_ms });
        }
        Ok(total_ms)
    }
}

/// Export a flat JSON Schema suitable for constrained decoding / grammar masking
/// in local or cloud VLM inference servers (e.g., Lumine2, vLLM, SGLang).
pub fn compact_action_grammar_schema() -> Value {
    json!({
        "$schema": "https://json-schema.org/draft/2020-12/schema",
        "title": "dcc_cua_compact_action_chunk",
        "type": "object",
        "additionalProperties": false,
        "required": ["mode", "observation_id"],
        "properties": {
            "mode": {
                "type": "string",
                "enum": ["sequence", "trajectory"]
            },
            "observation_id": {
                "type": "string",
                "minLength": 1,
                "maxLength": 128
            },
            "thought": {
                "type": "string",
                "maxLength": 512
            },
            "steps": {
                "type": "array",
                "minItems": 1,
                "maxItems": MAX_ACTION_SEQUENCE_STEPS,
                "items": {
                    "type": "object",
                    "additionalProperties": false,
                    "required": ["action"],
                    "properties": {
                        "action": { "type": "string", "enum": ALLOWED_SEQUENCE_ACTIONS },
                        "x": { "type": "number" },
                        "y": { "type": "number" },
                        "to_x": { "type": "number" },
                        "to_y": { "type": "number" },
                        "button": { "type": "string", "enum": ALLOWED_MOUSE_BUTTONS },
                        "text": { "type": "string", "maxLength": 1024 },
                        "keys": {
                            "type": "array",
                            "maxItems": MAX_SLICE_HELD_KEYS,
                            "items": { "type": "string", "minLength": 1, "maxLength": 32 }
                        },
                        "scroll_x": { "type": "integer", "minimum": -MAX_SLICE_WHEEL_STEPS, "maximum": MAX_SLICE_WHEEL_STEPS },
                        "scroll_y": { "type": "integer", "minimum": -MAX_SLICE_WHEEL_STEPS, "maximum": MAX_SLICE_WHEEL_STEPS },
                        "duration_ms": { "type": "integer", "minimum": 0, "maximum": MAX_TRAJECTORY_DURATION_MS }
                    }
                }
            },
            "slices": {
                "type": "array",
                "minItems": 1,
                "maxItems": MAX_TRAJECTORY_SLICES,
                "items": {
                    "type": "object",
                    "additionalProperties": false,
                    "required": ["duration_ms"],
                    "properties": {
                        "duration_ms": {
                            "type": "integer",
                            "minimum": MIN_SLICE_DURATION_MS,
                            "maximum": MAX_SLICE_DURATION_MS
                        },
                        "dx": { "type": "integer", "minimum": -MAX_SLICE_DELTA_PX, "maximum": MAX_SLICE_DELTA_PX },
                        "dy": { "type": "integer", "minimum": -MAX_SLICE_DELTA_PX, "maximum": MAX_SLICE_DELTA_PX },
                        "wheel_x": { "type": "integer", "minimum": -MAX_SLICE_WHEEL_STEPS, "maximum": MAX_SLICE_WHEEL_STEPS },
                        "wheel_y": { "type": "integer", "minimum": -MAX_SLICE_WHEEL_STEPS, "maximum": MAX_SLICE_WHEEL_STEPS },
                        "held_keys": {
                            "type": "array",
                            "maxItems": MAX_SLICE_HELD_KEYS,
                            "items": { "type": "string", "minLength": 1, "maxLength": 32 }
                        },
                        "mouse_buttons": {
                            "type": "array",
                            "maxItems": MAX_SLICE_MOUSE_BUTTONS,
                            "items": { "type": "string", "enum": ALLOWED_MOUSE_BUTTONS }
                        }
                    }
                }
            }
        }
    })
}

const fn default_true() -> bool {
    true
}

/// Cursor motion speed presets modeled after Skydive's logarithmic timing
/// calibration (anchored at a 600 px nominal travel distance).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CursorSpeedPreset {
    /// Slower, deliberate movement for precision gizmos and visual demos.
    Deliberate,
    /// Balanced natural timing between speed and readability.
    #[default]
    Balanced,
    /// Instantaneous move (0 ms travel duration).
    Fast,
}

impl CursorSpeedPreset {
    /// Nominal travel duration (ms) at `CURSOR_REFERENCE_DISTANCE_PX`.
    #[must_use]
    pub const fn reference_duration_ms(self) -> u32 {
        match self {
            Self::Deliberate => 420,
            Self::Balanced => 220,
            Self::Fast => 0,
        }
    }

    /// Suggested waypoint count for smooth eased drag interpolation.
    #[must_use]
    pub const fn drag_step_count(self, distance_px: f64) -> usize {
        match self {
            Self::Fast => 2,
            Self::Balanced => {
                let scaled = (distance_px / 60.0) as usize;
                if scaled < 6 {
                    6
                } else if scaled > 24 {
                    24
                } else {
                    scaled
                }
            }
            Self::Deliberate => {
                let scaled = (distance_px / 35.0) as usize;
                if scaled < 10 {
                    10
                } else if scaled > 36 {
                    36
                } else {
                    scaled
                }
            }
        }
    }
}

/// Reference distance (pixels) where `logarithmic_move_duration_ms` equals the
/// preset's nominal duration.
pub const CURSOR_REFERENCE_DISTANCE_PX: f64 = 600.0;

/// Compute a Fitts-style logarithmic pointer duration (ms) for `distance_px`.
///
/// `CursorSpeedPreset::Fast` always returns `0`. Non-finite or non-positive
/// distances return `0`. Results are clamped to `MAX_TRAJECTORY_DURATION_MS`.
#[must_use]
pub fn logarithmic_move_duration_ms(distance_px: f64, preset: CursorSpeedPreset) -> u32 {
    if preset == CursorSpeedPreset::Fast || !distance_px.is_finite() || distance_px <= 0.0 {
        return 0;
    }
    let reference_ms = f64::from(preset.reference_duration_ms());
    let ratio = (1.0 + distance_px / 24.0).ln() / (1.0 + CURSOR_REFERENCE_DISTANCE_PX / 24.0).ln();
    let duration = (reference_ms * ratio).round();
    if duration <= 16.0 {
        16
    } else if duration >= f64::from(MAX_TRAJECTORY_DURATION_MS) {
        MAX_TRAJECTORY_DURATION_MS
    } else {
        duration as u32
    }
}

/// Generate smooth ease-in-out drag waypoints from `from` to `to` for `preset`.
///
/// Always starts at `from` and ends exactly at `to`.
#[must_use]
pub fn interpolate_drag_waypoints(
    from: (f64, f64),
    to: (f64, f64),
    preset: CursorSpeedPreset,
) -> Vec<(f64, f64)> {
    let dx = to.0 - from.0;
    let dy = to.1 - from.1;
    let distance = (dx * dx + dy * dy).sqrt();
    if !distance.is_finite() || distance == 0.0 {
        return vec![from, to];
    }
    let steps = preset.drag_step_count(distance);
    let mut points = Vec::with_capacity(steps + 1);
    for i in 0..=steps {
        let t = i as f64 / steps as f64;
        // Cubic smoothstep ease-in-out: zero velocity at endpoints.
        let eased = if preset == CursorSpeedPreset::Fast {
            t
        } else {
            t * t * (3.0 - 2.0 * t)
        };
        points.push((from.0 + dx * eased, from.1 + dy * eased));
    }
    points[0] = from;
    if let Some(last) = points.last_mut() {
        *last = to;
    }
    points
}
