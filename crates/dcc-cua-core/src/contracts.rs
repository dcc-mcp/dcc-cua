// Public agent-facing contracts and the shared limits enforced by runtime policy.
use std::sync::atomic::AtomicU64;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FramePurpose {
    Validation,
    Publication,
}

pub use cua_driver_sdk::{
    ConfiguredDriverOptions, DriverAuthorizationAction, DriverAuthorizationDecision,
    DriverAuthorizationHost, DriverAuthorizationHostError, DriverAuthorizationRequest,
    EmbeddedEnvironmentVariable, PrivateWorkerOptions, RuntimeAuthorizationOptions,
    SessionPermissionMode,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use thiserror::Error;

pub use crate::execution_fence::IndicatorMotionPolicy;

pub(crate) const MAX_TEXT_UTF16_UNITS: usize = 4_096;
pub(crate) const MAX_TYPE_CHAR_DELAY_MS: u64 = 200;
pub(crate) const MAX_KEY_TOKENS: usize = 16;
pub(crate) const MAX_MODIFIER_TOKENS: usize = 8;
pub(crate) const MAX_MODIFIER_CHARS: usize = 32;
pub(crate) const MAX_INPUT_BACKEND_ID_CHARS: usize = 64;
pub const WINDOWS_SEND_INPUT_BACKEND_ID: &str = "windows.send_input.v1";
pub const WINDOWS_RELATIVE_SEND_INPUT_BACKEND_ID: &str = "windows.send_input.relative_drag.v1";
pub const WINDOWS_COMBINED_DOWN_DRAG_BACKEND_ID: &str = "windows.send_input.combined_down_drag.v1";
pub const WINDOWS_SYNTHETIC_TOUCH_BACKEND_ID: &str = "windows.synthetic_touch.v1";
pub(crate) const MAX_DRAG_POINTS: usize = 256;
pub(crate) const MAX_DRAG_DURATION_MS: u64 = 10_000;
pub(crate) const MAX_DRAG_STEPS: u32 = 200;
pub(crate) const MAX_SCROLL_AMOUNT: u32 = 50;
pub(crate) const MAX_ELEMENT_TOKEN_CHARS: usize = 512;
pub(crate) const MAX_LAUNCH_ARGUMENTS: usize = 32;
pub(crate) const MAX_LAUNCH_URLS: usize = 16;
pub(crate) use dcc_cua_protocol::MAX_LOCAL_PATH_CHARS;
pub(crate) const MAX_WINDOW_QUERY_CHARS: usize = 512;
pub(crate) const MAX_WINDOW_WAIT_TIMEOUT_MS: u64 = 30_000;
pub(crate) const MAX_WINDOW_WAIT_INTERVAL_MS: u64 = 1_000;
pub(crate) const MAX_MENU_PATH_SEGMENTS: usize = 16;
pub(crate) const MAX_MENU_PATH_SEGMENT_CHARS: usize = 200;
pub(crate) const MAX_NATIVE_TOOL_NAME_CHARS: usize = 128;
pub(crate) const MAX_NATIVE_TOOL_ARGUMENT_BYTES: usize = 1024 * 1024;
pub(crate) const MAX_NATIVE_TOOL_IMAGES: usize = 8;
pub(crate) const MAX_NATIVE_TOOL_IMAGE_BYTES: usize = dcc_cua_protocol::MAX_BINARY_FRAME_BYTES;
pub(crate) const MAX_NATIVE_TOOL_TOTAL_IMAGE_BYTES: usize =
    dcc_cua_protocol::MAX_BINARY_FRAME_BYTES;
pub(crate) const MOUSE_CURSOR_THEME: &str = "com.dcc-mcp.cursor";
pub(crate) const DEFAULT_SNAPSHOT_MAX_ELEMENTS: u32 = 512;
pub(crate) const DEFAULT_SNAPSHOT_MAX_DEPTH: u32 = 16;
pub(crate) const MAX_SNAPSHOT_ELEMENTS: u32 = 5_000;
pub(crate) const MAX_SNAPSHOT_DEPTH: u32 = 32;

/// Which part of the scoped window an accessibility snapshot walks.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AccessibilitySnapshotScope {
    #[default]
    All,
    Document,
    Chrome,
}

impl AccessibilitySnapshotScope {
    pub fn from_wire(value: &str) -> Option<Self> {
        match value {
            "all" => Some(Self::All),
            "document" => Some(Self::Document),
            "chrome" => Some(Self::Chrome),
            _ => None,
        }
    }

    #[must_use]
    pub fn as_wire(self) -> &'static str {
        match self {
            Self::All => "all",
            Self::Document => "document",
            Self::Chrome => "chrome",
        }
    }
}

/// Bounded options for a single `accessibility_snapshot` call.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AccessibilitySnapshotOptions {
    pub scope: AccessibilitySnapshotScope,
    /// Return only nodes changed since the previous observation in this session.
    pub diff: bool,
    /// Force a full refresh even when `diff` is requested.
    pub disable_diff: bool,
}

impl AccessibilitySnapshotOptions {
    #[must_use]
    pub fn diff_enabled(self) -> bool {
        self.diff && !self.disable_diff
    }
}

pub(crate) static OBSERVATION_COUNTER: AtomicU64 = AtomicU64::new(1);
pub const DEFAULT_LIVE_OBSERVATION_FPS: u32 = 10;
pub const MAX_LIVE_OBSERVATION_FPS: u32 = 30;
pub const DEFAULT_LIVE_OBSERVATION_MAX_DIMENSION: u32 = 1_568;
pub const MIN_LIVE_OBSERVATION_MAX_DIMENSION: u32 = 256;
pub const MAX_LIVE_OBSERVATION_MAX_DIMENSION: u32 = 4_096;

/// Monotonic receipt for the action evidence currently owned by a session.
///
/// Callers may retain observation-derived identifiers only while this value
/// remains unchanged. The numeric representation stays private so consumers
/// compare typed receipts instead of manufacturing generations.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct ActionEvidenceEpoch(u64);

impl ActionEvidenceEpoch {
    pub(crate) fn advanced(self) -> Self {
        Self(
            self.0
                .checked_add(1)
                .expect("action evidence epoch exhausted"),
        )
    }

    pub(crate) fn opaque_token(self) -> String {
        format!("action-evidence-v1:{:016x}", self.0)
    }
}

/// Exact identity supplied by the adapter/runtime. Agent input cannot widen it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ComputerUseTargetScope {
    pub process_id: Option<u32>,
    pub window_handle: Option<u64>,
    pub window_title: Option<String>,
}

/// Closed launch specification for a browser process owned by one DCC-CUA task.
///
/// Callers select only the browser family and ephemeral profile behavior. The
/// runtime resolves the executable and derives the resulting PID, native
/// window, and CDP target; none of those identities are caller-nominated.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComputerUseOwnedBrowserLaunchSpec {
    pub browser: ComputerUseOwnedBrowserFamily,
    pub profile: ComputerUseOwnedBrowserProfile,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ComputerUseOwnedBrowserFamily {
    Chromium,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ComputerUseOwnedBrowserProfile {
    IsolatedNew,
}

impl ComputerUseTargetScope {
    pub fn validate(&self) -> ComputerUseResult<()> {
        if self.process_id.is_none() && self.window_handle.is_none() && self.window_title.is_none()
        {
            return Err(ComputerUseError::new(
                ComputerUseErrorCode::MissingWindow,
                "Computer Use requires an exact process_id, window_handle, or window_title",
            ));
        }
        if self
            .window_title
            .as_deref()
            .is_some_and(|title| title.is_empty() || title.chars().count() > MAX_WINDOW_QUERY_CHARS)
        {
            return Err(ComputerUseError::new(
                ComputerUseErrorCode::InvalidTarget,
                format!("window_title must contain 1..{MAX_WINDOW_QUERY_CHARS} characters"),
            ));
        }
        Ok(())
    }
}

/// Options for starting one exact-window Computer Use session.
///
/// Bootstrap activation is opt-in because it deliberately changes foreground
/// state. When requested, callers must bind both the process and native window
/// identity so activation cannot widen a title-only or process-only scope.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComputerUseSessionStartRequest {
    #[serde(default)]
    pub activate_before: bool,
    #[serde(default)]
    pub indicator_motion: IndicatorMotionPolicy,
}

impl ComputerUseSessionStartRequest {
    pub(crate) fn validate_for_scope(
        &self,
        scope: &ComputerUseTargetScope,
    ) -> ComputerUseResult<()> {
        if self.activate_before && (scope.process_id.is_none() || scope.window_handle.is_none()) {
            return Err(ComputerUseError::new(
                ComputerUseErrorCode::InvalidTarget,
                "activate_before requires an exact process_id and window_handle",
            ));
        }
        Ok(())
    }
}

/// Bounded selector used to wait for a native window to become available.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ComputerUseWindowQuery {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub app: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub process_id: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window_handle: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window_title: Option<String>,
    #[serde(default)]
    pub on_screen_only: bool,
}

impl ComputerUseWindowQuery {
    /// Apply selectors without treating unresolved potentially matching metadata as absence.
    pub fn filter_inventory(&self, rows: Vec<Value>) -> ComputerUseResult<Vec<Value>> {
        crate::window_target::filter_inventory(self, rows)
    }
    pub fn validate_selectors(&self) -> ComputerUseResult<()> {
        if self.app.as_deref().is_some_and(|value| value.is_empty())
            || self
                .window_title
                .as_deref()
                .is_some_and(|value| value.is_empty())
        {
            return Err(ComputerUseError::new(
                ComputerUseErrorCode::InvalidTarget,
                "window query selectors cannot be empty",
            ));
        }
        for (name, value) in [
            ("app", self.app.as_deref()),
            ("window_title", self.window_title.as_deref()),
        ] {
            if value.is_some_and(|value| value.chars().count() > MAX_WINDOW_QUERY_CHARS) {
                return Err(ComputerUseError::new(
                    ComputerUseErrorCode::InvalidTarget,
                    format!("{name} exceeds {MAX_WINDOW_QUERY_CHARS} characters"),
                ));
            }
        }
        Ok(())
    }

    pub fn validate(&self) -> ComputerUseResult<()> {
        self.validate_selectors()?;
        if self.app.is_none()
            && self.process_id.is_none()
            && self.window_handle.is_none()
            && self.window_title.is_none()
        {
            return Err(ComputerUseError::new(
                ComputerUseErrorCode::MissingWindow,
                "window query requires app, process_id, window_handle, or window_title",
            ));
        }
        Ok(())
    }

    #[must_use]
    pub fn matches_window(&self, window: &Value) -> bool {
        self.matches_window_app(window)
            && self
                .process_id
                .is_none_or(|pid| window["pid"] == json!(pid))
            && self
                .window_handle
                .is_none_or(|handle| window["window_id"] == json!(handle))
            && self
                .window_title
                .as_deref()
                .is_none_or(|title| window["title"].as_str() == Some(title))
    }

    pub(crate) fn matches_window_app(&self, window: &Value) -> bool {
        self.app.as_deref().is_none_or(|app| {
            window["app_name"]
                .as_str()
                .filter(|name| !name.is_empty())
                .is_some_and(|name| {
                    name.eq_ignore_ascii_case(app)
                        || (window["backend"] == "windows-native-window-inventory"
                            && name
                                .to_ascii_lowercase()
                                .strip_suffix(".exe")
                                .is_some_and(|stem| {
                                    !stem.is_empty() && stem.eq_ignore_ascii_case(app)
                                }))
                })
        })
    }
}

/// Request for a bounded poll of the native window inventory.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ComputerUseWindowWaitRequest {
    pub query: ComputerUseWindowQuery,
    #[serde(default)]
    pub timeout_ms: Option<u64>,
    #[serde(default)]
    pub interval_ms: Option<u64>,
}

impl ComputerUseWindowWaitRequest {
    pub(crate) fn limits(&self) -> ComputerUseResult<(u64, u64)> {
        self.query.validate()?;
        Ok((
            self.timeout_ms
                .unwrap_or(5_000)
                .min(MAX_WINDOW_WAIT_TIMEOUT_MS),
            self.interval_ms
                .unwrap_or(100)
                .clamp(10, MAX_WINDOW_WAIT_INTERVAL_MS),
        ))
    }
}

/// Exact top-level window frame in CUA desktop coordinates.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ComputerUseWindowFrameRequest {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

impl ComputerUseWindowFrameRequest {
    pub fn validate(&self) -> ComputerUseResult<()> {
        if ![self.x, self.y, self.width, self.height]
            .into_iter()
            .all(f64::is_finite)
            || self.width < 1.0
            || self.height < 1.0
        {
            return Err(ComputerUseError::new(
                ComputerUseErrorCode::InvalidAction,
                "window frame coordinates must be finite and dimensions must be at least 1",
            ));
        }
        Ok(())
    }
}

/// A live native application-menu path resolved one level at a time by CUA.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ComputerUseMenuRequest {
    pub path: Vec<String>,
}

impl ComputerUseMenuRequest {
    pub fn validate(&self) -> ComputerUseResult<()> {
        if self.path.is_empty()
            || self.path.len() > MAX_MENU_PATH_SEGMENTS
            || self.path.iter().any(|segment| {
                segment.trim().is_empty() || segment.chars().count() > MAX_MENU_PATH_SEGMENT_CHARS
            })
        {
            return Err(ComputerUseError::new(
                ComputerUseErrorCode::InvalidAction,
                format!(
                    "menu path requires 1..{MAX_MENU_PATH_SEGMENTS} non-empty segments of at most {MAX_MENU_PATH_SEGMENT_CHARS} characters"
                ),
            ));
        }
        Ok(())
    }
}

/// One native action in screenshot coordinates.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ComputerUseAction {
    pub action: String,
    #[serde(default)]
    pub observation_id: Option<String>,
    #[serde(default)]
    pub element_index: Option<u32>,
    #[serde(default)]
    pub element_token: Option<String>,
    /// Optional dispatch-time assertion for native file-dialog confirmation:
    /// the backend must re-read the filename edit and abort the click if it no
    /// longer matches this path. Bounded to the file path length at validation.
    #[serde(default)]
    pub expected_file_path: Option<String>,
    /// Optional dispatch-time assertion on the active file filter label.
    #[serde(default)]
    pub expected_filter: Option<String>,
    #[serde(default)]
    pub delivery_mode: Option<String>,
    #[serde(default)]
    pub input_backend_id: Option<String>,
    pub x: Option<f64>,
    pub y: Option<f64>,
    pub button: Option<String>,
    pub scroll_x: Option<i32>,
    pub scroll_y: Option<i32>,
    #[serde(default)]
    pub scroll_by: Option<String>,
    #[serde(default)]
    pub path: Vec<ComputerUsePoint>,
    pub text: Option<String>,
    #[serde(default)]
    pub delay_ms: Option<u64>,
    #[serde(default)]
    pub duration_ms: Option<u64>,
    #[serde(default)]
    pub steps: Option<u32>,
    #[serde(default)]
    pub type_chars_only: bool,
    #[serde(default)]
    pub keys: Vec<String>,
    #[serde(default)]
    pub modifiers: Vec<String>,
}

/// A bounded crop of the latest exact-window observation.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ComputerUseZoomRequest {
    pub observation_id: String,
    pub x1: f64,
    pub y1: f64,
    pub x2: f64,
    pub y2: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ComputerUsePoint {
    pub x: f64,
    pub y: f64,
}

/// One stable, policy-significant reason for widening a window session to the
/// explicitly approved visual fallback.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct ComputerUseEscalationReasonDescriptor {
    pub value: &'static str,
    pub meaning: &'static str,
}

/// Machine-readable escalation vocabulary shared by validation, CLI help, and
/// the Host manifest. Existing string APIs remain intentionally compatible.
pub const COMPUTER_USE_ESCALATION_REASONS: &[ComputerUseEscalationReasonDescriptor] = &[
    ComputerUseEscalationReasonDescriptor {
        value: "ax_tree_pixel_mismatch",
        meaning: "the semantic tree and current pixels disagree",
    },
    ComputerUseEscalationReasonDescriptor {
        value: "background_delivery_failed",
        meaning: "a bounded background action could not be delivered",
    },
    ComputerUseEscalationReasonDescriptor {
        value: "foreground_ineffective",
        meaning: "an approved foreground action had no verified effect",
    },
    ComputerUseEscalationReasonDescriptor {
        value: "no_window_target",
        meaning: "no exact window target can satisfy the requested capture",
    },
    ComputerUseEscalationReasonDescriptor {
        value: "uia_timeout",
        meaning: "the exact-window UIAutomation read timed out",
    },
    ComputerUseEscalationReasonDescriptor {
        value: "other",
        meaning: "another bounded reason documented in escalation_detail",
    },
];

pub const MAX_ESCALATION_DETAIL_CHARS: usize = 200;

/// One stable, machine-readable reason why a standalone dcc-cua instance
/// cannot host a stateful DCC-MCP skill such as `ui-control`.
///
/// These reasons are deliberately distinct from the gateway's skill lifecycle
/// codes (notably `skill-already-loaded`): a missing in-process executor is a
/// capability degradation, never an idempotent "already loaded" outcome.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct SkillCapabilityDegradationDescriptor {
    pub value: &'static str,
    pub meaning: &'static str,
    pub next_hop: &'static str,
}

/// Bounded vocabulary for stateful-skill capability degradations on a
/// standalone instance. Shared by the CLI manifest, the MCP error payload and
/// documentation so callers get one deterministic classification and an
/// actionable next hop instead of a misleading lifecycle status.
pub const SKILL_CAPABILITY_DEGRADATIONS: &[SkillCapabilityDegradationDescriptor] = &[
    SkillCapabilityDegradationDescriptor {
        value: "in_process_executor_unavailable",
        meaning: "the standalone instance has no persistent in-process executor for stateful UI tools",
        next_hop: "use the dcc-cua exact-window route (snapshot --pid PID --window-id HWND --pixels-only) instead of load-skill ui-control on this instance",
    },
    SkillCapabilityDegradationDescriptor {
        value: "skill_not_available",
        meaning: "the requested skill is not available on this standalone instance",
        next_hop: "check dcc-cua doctor and load a skill only on an instance that advertises it",
    },
];

/// The canonical reason for a standalone instance that cannot host a stateful
/// `ui-control` skill because no persistent in-process executor is set.
pub const SKILL_EXECUTOR_DEGRADATION: &SkillCapabilityDegradationDescriptor =
    &SKILL_CAPABILITY_DEGRADATIONS[0];

/// Metadata binding model coordinates to one fresh target capture.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ComputerUseObservation {
    pub observation_id: String,
    pub window_handle: u64,
    pub process_id: u32,
    pub window_title: String,
    pub width: u32,
    pub height: u32,
    pub source_rect: [i32; 4],
    pub capture_backend: String,
    pub capture_provenance: Value,
    pub session_id: String,
}

/// Exact CUA application selector used by the host and CLI launch surface.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ComputerUseLaunchRequest {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bundle_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub aumid: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub launch_path: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub urls: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub additional_arguments: Vec<String>,
    #[serde(default)]
    pub creates_new_application_instance: bool,
    #[serde(default)]
    pub start_minimized: bool,
}

/// One explicit value that may replace the system clipboard.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ComputerUseClipboardWriteRequest {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file_path: Option<String>,
}

/// A bounded recording destination owned by the caller's task grant.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ComputerUseRecordingStartRequest {
    pub output_dir: String,
    #[serde(
        default,
        skip_serializing_if = "dcc_cua_protocol::recording_audio::RecordingAudioMode::is_none"
    )]
    pub recording_audio: dcc_cua_protocol::recording_audio::RecordingAudioMode,
    #[serde(default)]
    pub record_video: bool,
}

/// Optional event-driven wait on an existing live observation. Only a
/// sequence and change hint are returned, never actionable evidence.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LiveChangeWait {
    pub stream_id: u64,
    pub after_sequence: u64,
    pub timeout_ms: u64,
    /// Media consumers can wake on a new source frame without comparing pixels.
    #[serde(default, skip_serializing_if = "LiveObservationWakeMode::is_change")]
    pub wake_on: LiveObservationWakeMode,
    /// Optional local predicate in full-resolution source pixels.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub region: Option<LiveChangeRegion>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LiveObservationWakeMode {
    #[default]
    Change,
    Frame,
}

impl LiveObservationWakeMode {
    fn is_change(&self) -> bool {
        *self == Self::Change
    }
}

/// Coordinates belong to a known full native source, never a scaled preview.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LiveChangeRegion {
    pub source_width: u32,
    pub source_height: u32,
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

impl LiveChangeRegion {
    pub(crate) fn valid(self) -> bool {
        self.width != 0
            && self.height != 0
            && self
                .x
                .checked_add(self.width)
                .is_some_and(|x| x <= self.source_width)
            && self
                .y
                .checked_add(self.height)
                .is_some_and(|y| y <= self.source_height)
    }
}

impl LiveChangeWait {
    pub fn validate(&self) -> ComputerUseResult<()> {
        if self.wake_on == LiveObservationWakeMode::Frame && self.region.is_some() {
            return Err(ComputerUseError::new(
                ComputerUseErrorCode::InvalidAction,
                "wake_on frame does not accept a pixel comparison region",
            ));
        }
        if self.region.is_some_and(|r| !r.valid()) {
            return Err(ComputerUseError::new(
                ComputerUseErrorCode::InvalidAction,
                "live region must be a nonempty rectangle inside the declared source",
            ));
        }
        if self.stream_id == 0 || self.after_sequence == 0 || !(1..=500).contains(&self.timeout_ms)
        {
            return Err(ComputerUseError::new(
                ComputerUseErrorCode::InvalidAction,
                "wait_for_change requires a positive stream_id and after_sequence, and timeout_ms in 1..=500",
            ));
        }
        Ok(())
    }
}

/// A bounded exact-window latest-frame feed for latency-sensitive agents.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ComputerUseLiveObservationStartRequest {
    #[serde(default = "default_live_observation_fps")]
    pub fps: u32,
    #[serde(default = "default_live_observation_max_dimension")]
    pub max_dimension: u32,
}

impl Default for ComputerUseLiveObservationStartRequest {
    fn default() -> Self {
        Self {
            fps: DEFAULT_LIVE_OBSERVATION_FPS,
            max_dimension: DEFAULT_LIVE_OBSERVATION_MAX_DIMENSION,
        }
    }
}

impl ComputerUseLiveObservationStartRequest {
    pub fn validate(&self) -> ComputerUseResult<()> {
        if !(1..=MAX_LIVE_OBSERVATION_FPS).contains(&self.fps) {
            return Err(ComputerUseError::new(
                ComputerUseErrorCode::InvalidAction,
                format!("live observation fps must be 1..={MAX_LIVE_OBSERVATION_FPS}"),
            ));
        }
        if !(MIN_LIVE_OBSERVATION_MAX_DIMENSION..=MAX_LIVE_OBSERVATION_MAX_DIMENSION)
            .contains(&self.max_dimension)
        {
            return Err(ComputerUseError::new(
                ComputerUseErrorCode::InvalidAction,
                format!(
                    "live observation max_dimension must be {MIN_LIVE_OBSERVATION_MAX_DIMENSION}..={MAX_LIVE_OBSERVATION_MAX_DIMENSION}"
                ),
            ));
        }
        Ok(())
    }
}

const fn default_live_observation_fps() -> u32 {
    DEFAULT_LIVE_OBSERVATION_FPS
}

const fn default_live_observation_max_dimension() -> u32 {
    DEFAULT_LIVE_OBSERVATION_MAX_DIMENSION
}

#[derive(Debug, Clone, PartialEq)]
pub struct ComputerUseScreenshot {
    pub data: Vec<u8>,
    pub observation: ComputerUseObservation,
    pub accessibility: Value,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ComputerUseDesktopSnapshot {
    pub data: Vec<u8>,
    pub state: Value,
    pub observation_id: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ComputerUseImage {
    pub data: Vec<u8>,
    pub mime_type: String,
}

/// Result of an open-ended CUA SDK tool call. The raw MCP result stays
/// available for extension tools; image pixels are decoded separately so a
/// Host can forward them as binary frames instead of base64 JSON.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ComputerUseToolStatus {
    Succeeded,
    Rejected,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ComputerUseToolResult {
    pub status: ComputerUseToolStatus,
    pub value: Value,
    pub text: String,
    pub images: Vec<ComputerUseImage>,
    pub degraded: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ComputerUseVerification {
    pub value: Value,
    pub image: Option<ComputerUseImage>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ComputerUseErrorCode {
    BackendUnavailable,
    OverlayExclusionUnavailable,
    NoAccessibilityProvider,
    BrowserRefused,
    ClipboardRefused,
    RecordingRefused,
    MissingWindow,
    AmbiguousWindowSelector,
    InvalidTarget,
    TargetMinimized,
    TargetUnavailable,
    ForeignProcessTerminationDenied,
    /// A same-process owned window has taken over foreground input from the
    /// exact granted HWND. Callers must explicitly rebind to the suggested
    /// window; the runtime never widens the target implicitly.
    TargetModalChanged,
    StaleObservation,
    FreshObservationRequired,
    UserInterrupted,
    InvalidAction,
    UnsupportedAction,
    InteractiveDesktopUnavailable,
    InputFailed,
    SessionRefreshRequired,
    CompletionUnknown,
    CaptureFailed,
    BlankCapture,
    ForegroundActivationRefused,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ComputerUseWindowInventoryCandidate {
    pub process_id: Option<u32>,
    pub window_handle: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ComputerUseWindowInventoryDiagnostic {
    pub complete: bool,
    /// Native API/error context, without titles or executable paths.
    pub reason: String,
    pub partial_candidates: Vec<ComputerUseWindowInventoryCandidate>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ComputerUseNativeToolRouteCategory {
    GlobalCall,
    TaskBound,
    DedicatedCommand,
    PersistentTask,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ComputerUseNativeToolRouteReason {
    GlobalToolRequiresUnscopedCall,
    BrowserRequiresTaskBoundSession,
    LaunchRequiresDedicatedCommand,
    RequiresPersistentTaskSession,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ComputerUseNativeToolRouteEntrypoint {
    CallGlobalTool,
    McpServerStartTask,
    LaunchSubcommand,
    McpServerStartTaskOrHostSession,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ComputerUseNativeToolRouteDiagnostic {
    pub category: ComputerUseNativeToolRouteCategory,
    pub reason: ComputerUseNativeToolRouteReason,
    pub recommended_entrypoint: ComputerUseNativeToolRouteEntrypoint,
}

/// Closed, content-free diagnostics for the dedicated application launch path.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ComputerUseLaunchFailureCategory {
    RequestInvalid,
    ApplicationResolutionFailed,
    ProcessStartFailed,
    NonInteractiveDesktop,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ComputerUseLaunchDiagnostic {
    pub category: ComputerUseLaunchFailureCategory,
}

/// Closed, content-free diagnostics for the application termination path.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ComputerUseTerminationFailureCategory {
    OwnershipDenied,
    SelectorAmbiguous,
    TargetDisappeared,
    TerminationFailed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ComputerUseTerminationDiagnostic {
    pub category: ComputerUseTerminationFailureCategory,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub matched_window_count: Option<usize>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ComputerUseErrorDetails {
    /// Incomplete discovery candidates are diagnostic only, never target authority.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window_inventory: Option<ComputerUseWindowInventoryDiagnostic>,
    /// Closed routing guidance for tools that cannot cross the one-shot CLI boundary.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub native_tool_route: Option<ComputerUseNativeToolRouteDiagnostic>,
    /// Closed diagnostic category for a failed dedicated application launch.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub launch: Option<ComputerUseLaunchDiagnostic>,
    /// Closed diagnostic category for a failed application termination attempt.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub termination: Option<ComputerUseTerminationDiagnostic>,
    /// Runtime-owned acknowledgement for cleanup after a failed session start.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub startup_cleanup_confirmed: Option<bool>,
    /// Measurements retained from the rejected native fence; never input authority.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub native_input_fence:
        Option<dcc_cua_protocol::native_input_diagnostic::NativeInputFenceDiagnostic>,
    /// Content-free native capture proof. Never contains window titles, UI text,
    /// executable paths, arbitrary backend messages, or captured content.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub capture: Option<ComputerUseCaptureDiagnostic>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub capture_preparation: Option<dcc_cua_protocol::capture_preparation::PreparationError>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub frame_quality: Option<dcc_cua_protocol::frame_quality::FrameAssessment>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub in_process_qt: Option<dcc_cua_protocol::in_process_qt::InProcessQtCaptureReceipt>,
    /// Numeric observations of existing foreground activation calls only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub foreground_activation: Option<ComputerUseForegroundActivationDiagnostic>,
    /// Content-free measurements of a failed Windows queue probe, without input authority.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub activation_probe: Option<dcc_cua_protocol::activation_probe::ActivationProbeDiagnostic>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timed_out: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub phase: Option<ComputerUseErrorPhase>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub action_attempted: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub focus_mutation_attempted: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input_sent: Option<ComputerUseInputState>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub completion: Option<ComputerUseCompletionState>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effect_unknown: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub local_session_invalidated: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_remains_active: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub automatic_input: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blind_retry: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fresh_observation_required: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exact_target_revalidation_required: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub automatic_rebind: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub explicit_rebind_required: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub suggested_target: Option<ComputerUseTargetScope>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub background_delivery_viable: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub suggested_delivery_mode: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bounds_observation: Option<crate::observation_bounds::ObservationRect>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub center_observation: Option<crate::observation_bounds::ObservationPoint>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub observation_width: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub observation_height: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bounds_confidence: Option<crate::observation_bounds::BoundsConfidence>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bounds_coordinate_mismatch: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bounds_estimated_scale: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub suggested_fallback: Option<String>,
    /// Stable recovery classification for remote lease preflight failures.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recovery_reason: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComputerUseForegroundWindowIdentity {
    pub window_handle: u64,
    pub process_id: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ComputerUseForegroundActivationPhase {
    RestoreWindow,
    InitialForegroundRequest,
    NonTopmostRaise,
    RaisedForegroundRequest,
    AttachForegroundInput,
    AttachTargetInput,
    BringTargetToTop,
    AttachedForegroundRequest,
    DetachTargetInput,
    DetachForegroundInput,
    QueuedShowWindowRequest,
    RestoreTargetFrame,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComputerUseForegroundActivationAttempt {
    pub phase: ComputerUseForegroundActivationPhase,
    pub api_return: i32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub related_thread_id: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub os_error: Option<u32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ComputerUseSemanticRootFocusStatus {
    UnavailableContext,
    StaleContext,
    PrerequisiteRejected,
    NotFocusable,
    ProviderRejected,
    DispatchUnknown,
    ForegroundRefused,
    PostconditionFailed,
    Activated,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComputerUseSemanticRootFocusDiagnostic {
    pub status: ComputerUseSemanticRootFocusStatus,
    pub focus_attempted: Option<bool>,
    pub provider_completed: bool,
    pub foreground_observed: Option<bool>,
}

/// A raw previous-focus HWND, including NULL, does not prove foreground activation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComputerUseAttachedFocusDiagnostic {
    pub previous_focus_window_handle: u64,
    pub last_error_on_null: Option<u32>,
    pub foreground_observed: bool,
}

/// Content-free measurements, not a claim that Windows' refusal cause is known.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComputerUseForegroundActivationDiagnostic {
    pub caller_process_id: u32,
    pub caller_thread_id: u32,
    pub target: ComputerUseForegroundWindowIdentity,
    pub target_thread_id: u32,
    pub target_root_window_handle: u64,
    pub target_owner_window_handle: u64,
    pub initial_foreground: Option<ComputerUseForegroundWindowIdentity>,
    pub final_foreground: Option<ComputerUseForegroundWindowIdentity>,
    #[serde(deserialize_with = "deserialize_foreground_activation_attempts")]
    pub attempts: Vec<ComputerUseForegroundActivationAttempt>,
    #[serde(deserialize_with = "deserialize_foreground_activation_poll_count")]
    pub foreground_poll_count: u8,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub semantic_root_focus: Option<ComputerUseSemanticRootFocusDiagnostic>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attached_focus: Option<ComputerUseAttachedFocusDiagnostic>,
}

fn deserialize_foreground_activation_attempts<'de, D>(
    deserializer: D,
) -> Result<Vec<ComputerUseForegroundActivationAttempt>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let attempts = Vec::<ComputerUseForegroundActivationAttempt>::deserialize(deserializer)?;
    if attempts.len() > 16 {
        return Err(serde::de::Error::custom(
            "foreground activation has more than 16 API attempts",
        ));
    }
    Ok(attempts)
}

fn deserialize_foreground_activation_poll_count<'de, D>(deserializer: D) -> Result<u8, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let count = u8::deserialize(deserializer)?;
    if count > 20 {
        return Err(serde::de::Error::custom(
            "foreground activation has more than 20 polls",
        ));
    }
    Ok(count)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ComputerUseCaptureStage {
    NativeEvidence,
    CaptureIdentity,
    VisibleDesktopProof,
    PublicationValidation,
    NativeCapturePopupInput,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ComputerUseCaptureReason {
    NativeReadFailed,
    CaptureIdentityUnavailable,
    TargetUnavailable,
    TargetNotVisible,
    TargetMinimized,
    TargetBoundsInvalid,
    TargetOutsideDesktop,
    RootCloakingUnavailable,
    RootBoundsUnavailable,
    RootBoundsInvalid,
    RootEnumerationIncomplete,
    TargetNotReached,
    TargetBoundsChanged,
    RootOverlap,
    PixelEvidenceChanged,
    InvalidSelection,
    RootUnavailable,
    RootNotUsable,
    GuiStateUnavailable,
    FocusOutsideRoot,
    CaptureNotSelected,
    PopupUnavailable,
    PopupIdentityMismatch,
    PopupNotUsable,
    EnumerationIncomplete,
    UnselectedOccluder,
    NativeStateChanged,
    NativeStateUnavailable,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ComputerUseRootBoundsRole {
    TargetRoot,
    AboveTargetRoot,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ComputerUseRootBoundsClass {
    Positive,
    ZeroArea,
    Inverted,
    Overflow,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ComputerUseRootBoundsFailureDiagnostic {
    pub root_role: ComputerUseRootBoundsRole,
    pub proof_target_root_window_handle: u64,
    pub dwm_raw_rect_edges: [i32; 4],
    pub dwm_classification: ComputerUseRootBoundsClass,
    pub visible: bool,
    pub cloaked: Option<u32>,
    pub win32_read_after_dwm_rejection: bool,
    pub win32_raw_rect_edges: Option<[i32; 4]>,
    pub win32_classification: Option<ComputerUseRootBoundsClass>,
    pub win32_os_error: Option<i32>,
    pub zero_area_status_mismatch: Option<bool>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ComputerUseNativeDpiContext {
    Unavailable,
    Unaware,
    UnawareGdiScaled,
    SystemAware,
    PerMonitorAware,
    PerMonitorAwareV2,
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ComputerUseDesktopTargetVerificationPhase {
    BeforeReadback,
    AfterReadback,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ComputerUseDesktopHitClass {
    Null,
    TargetOrChild,
    SameProcessOtherWindow,
    ForeignProcessWindow,
    OwnerUnavailable,
}

/// Capture-time root occlusion state recorded before readback (not re-enumerated on hit-test
/// failure). A transient occluder appearing during readback can still report `unobscured` in
/// the `after_readback` phase.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ComputerUseDesktopRootOcclusionCheck {
    Unobscured,
    RedactedRegionsPresent,
}

/// Sanitized, content-free metadata for a failed desktop hit test during
/// `visible_desktop_proof / target_not_visible`. Foreign handles and PIDs are read transiently
/// during classification only and are never retained in or serialized with the diagnostic.
/// Window titles and pixels are never read, and this receipt never authorizes capture or input.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ComputerUseDesktopTargetFailureDiagnostic {
    pub phase: ComputerUseDesktopTargetVerificationPhase,
    pub target_visible: bool,
    pub target_minimized: bool,
    pub target_cloaked: Option<u32>,
    pub target_is_foreground: bool,
    pub foreground_same_process: Option<bool>,
    /// Pre-readback capture-time root occlusion state (not re-enumerated on hit-test failure).
    pub root_occlusion_check: ComputerUseDesktopRootOcclusionCheck,
    pub redacted_region_count: u32,
    pub thread_dpi_context: ComputerUseNativeDpiContext,
    pub target_dpi: u32,
    pub virtual_desktop: [i32; 4],
    pub target_bounds: [i32; 4],
    pub target_inside_virtual_desktop: bool,
    pub probe_points_tested: u8,
    pub target_or_child_hits: u8,
    pub null_hits: u8,
    pub same_process_other_window_hits: u8,
    pub foreign_process_window_hits: u8,
    #[serde(default)]
    pub owner_unavailable_hits: u8,
    pub sample_point: [i32; 2],
    pub sample_hit_class: ComputerUseDesktopHitClass,
    pub authorizes_capture_or_input: bool,
    pub readback_hit_test_required: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ComputerUseCaptureDiagnostic {
    pub stage: ComputerUseCaptureStage,
    pub reason: ComputerUseCaptureReason,
    pub target_process_id: u32,
    pub target_window_handle: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_bounds: Option<[i32; 4]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blocker_process_id: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blocker_window_handle: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blocker_bounds: Option<[i32; 4]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cloaked: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub os_error: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub root_bounds_failure: Option<ComputerUseRootBoundsFailureDiagnostic>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub desktop_target_failure: Option<ComputerUseDesktopTargetFailureDiagnostic>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ComputerUseErrorPhase {
    PreDispatch,
    ActionDispatch,
    LocalMutationDispatch,
    ActivationDispatch,
    UpstreamSessionRefresh,
    EvidenceDispatch,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ComputerUseInputState {
    NotSent,
    Sent,
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ComputerUseCompletionState {
    Known,
    Unknown,
}

#[derive(Debug, Error, Clone, PartialEq)]
#[error("{code:?}: {message}")]
pub struct ComputerUseError {
    pub code: ComputerUseErrorCode,
    pub message: String,
    pub details: Option<Box<ComputerUseErrorDetails>>,
}

impl ComputerUseError {
    pub fn new(code: ComputerUseErrorCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            details: None,
        }
    }

    #[must_use]
    pub fn with_details(mut self, details: ComputerUseErrorDetails) -> Self {
        self.details = Some(Box::new(details));
        self
    }

    pub(crate) fn with_launch_category(
        mut self,
        category: ComputerUseLaunchFailureCategory,
    ) -> Self {
        self.details.get_or_insert_default().launch =
            Some(ComputerUseLaunchDiagnostic { category });
        self
    }

    pub fn with_termination_diagnostic(
        mut self,
        category: ComputerUseTerminationFailureCategory,
        matched_window_count: Option<usize>,
    ) -> Self {
        self.details.get_or_insert_default().termination = Some(ComputerUseTerminationDiagnostic {
            category,
            matched_window_count,
        });
        self
    }
}

/// Attach a closed termination diagnostic category without weakening identity or ownership codes.
pub fn classify_terminate_error(error: ComputerUseError) -> ComputerUseError {
    if error
        .details
        .as_ref()
        .and_then(|details| details.termination.as_ref())
        .is_some()
    {
        return error;
    }
    let category = match error.code {
        ComputerUseErrorCode::ForeignProcessTerminationDenied => {
            Some(ComputerUseTerminationFailureCategory::OwnershipDenied)
        }
        ComputerUseErrorCode::AmbiguousWindowSelector => {
            Some(ComputerUseTerminationFailureCategory::SelectorAmbiguous)
        }
        ComputerUseErrorCode::MissingWindow | ComputerUseErrorCode::TargetUnavailable => {
            Some(ComputerUseTerminationFailureCategory::TargetDisappeared)
        }
        ComputerUseErrorCode::InputFailed => {
            Some(ComputerUseTerminationFailureCategory::TerminationFailed)
        }
        _ => None,
    };
    match category {
        Some(category) => error.with_termination_diagnostic(category, None),
        None => error,
    }
}

pub type ComputerUseResult<T> = Result<T, ComputerUseError>;

/// The visible marker carried by CUA's color-coded cursor/session badge.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ComputerUseMarker {
    pub visible: bool,
    pub label: String,
    pub backend: &'static str,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ComputerUseCleanupPhase {
    RecordingStop,
    LiveObservationStop,
    CursorRestore,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ComputerUseCleanupIssue {
    pub phase: ComputerUseCleanupPhase,
    pub code: ComputerUseErrorCode,
    pub message: String,
}

impl ComputerUseCleanupIssue {
    pub(crate) fn from_error(phase: ComputerUseCleanupPhase, error: ComputerUseError) -> Self {
        Self {
            phase,
            code: error.code,
            message: error.message,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ComputerUseRecordingCleanupOutcome {
    pub active: bool,
    pub finalized: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub manifest_path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub current_partial: Option<String>,
    pub segment_paths: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub capture_sidecar: Option<ComputerUseRecordingSidecarOutcome>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error_code: Option<ComputerUseErrorCode>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ComputerUseRecordingSidecarOutcome {
    pub path: String,
    pub sha256: String,
    pub records: u64,
    pub frames: u64,
    pub finalized: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ComputerUseLiveObservationCleanupOutcome {
    pub active: bool,
    pub cleanup_complete: bool,
    pub cleanup_pending: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stream_id: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ComputerUseSessionStopResult {
    pub success: bool,
    pub active: bool,
    pub cleanup_pending: bool,
    pub cleanup_issues: Vec<ComputerUseCleanupIssue>,
    pub marker: ComputerUseMarker,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub recording_video: Option<ComputerUseRecordingCleanupOutcome>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub live_observation: Option<ComputerUseLiveObservationCleanupOutcome>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub capture_preparation:
        Option<dcc_cua_protocol::capture_preparation::CapturePreparationStatus>,
}

impl ComputerUseSessionStopResult {
    pub(crate) fn completed(
        marker: ComputerUseMarker,
        cleanup_issues: Vec<ComputerUseCleanupIssue>,
    ) -> Self {
        Self {
            success: cleanup_issues.is_empty(),
            active: false,
            cleanup_pending: false,
            cleanup_issues,
            marker,
            recording_video: None,
            live_observation: None,
            capture_preparation: None,
        }
    }

    pub(crate) fn with_cleanup_pending(mut self, pending: bool) -> Self {
        self.cleanup_pending = pending;
        self.success &= !pending;
        self
    }
}
