//! In-process native session API exposed by `dcc-cua-sdk`.
//!
//! On Windows this directly wraps `dcc-cua-platform-windows`'s persistent WGC
//! frame pool, hardware SIMD WIC JPEG encoder, Skydive-grade critically-damped
//! & cubic Hermite trajectory engine, and `< 1 ms` `WH_MOUSE_LL` human-takeover
//! monitor—with zero sidecar process spawn and zero PNG/Base64 stdio tax.

#[cfg(windows)]
pub use dcc_cua_platform_windows::native_session::escape_pressed_now;
#[cfg(windows)]
pub use dcc_cua_platform_windows::{
    CoordinateSpace, HardwareEncoderInfo, HardwareEncoderInventory, HardwareEncoderVendor,
    HardwareVideoCodec, HighResSleeper, InstalledAppInfo, InstalledAppsCatalog, KeyboardCadence,
    LaunchAppRequest, LaunchAppResult, MAX_UIA_SNAPSHOT_DEPTH, MAX_UIA_SNAPSHOT_NODES,
    MIN_UIA_SNAPSHOT_DEPTH, MIN_UIA_SNAPSHOT_NODES, NativeAction, NativeActionResult,
    NativeCapturedFrame, NativeRuntimeCapabilities, NativeSession, NativeSessionConfig,
    NativeSessionError, NativeUiElement, NativeUiElementChange, NativeUiElementSummary,
    NativeUiSnapshot, NativeUiSnapshotDiff, NativeWindowInfo, PointerPacing, ScheduledPoint,
    TrajectoryEvent, TrajectoryPhase, WaitForWindowQuery, WindowsPointerButton,
    capture_desktop_frame, clamp_uia_snapshot_limits, clear_warm_uia_session_cache,
    click_button_hold_ms, click_post_move_settle_ms, critically_damped_ease, diff_ui_snapshots,
    effective_flight_distance, enumerate_hardware_encoders, extract_interactive_ui_elements,
    extract_windows_exe, flight_duration_ms, interpolate_drag_eased, interpolate_stroke_hermite,
    is_tray_main_window_candidate, launch_app, launch_via_start_menu, list_installed_apps,
    list_visible_windows, open_url, parse_windows_lnk_candidates, probe_runtime_capabilities,
    resolve_windows_lnk_target, sample_approach_flight, snapshot_ui_elements, validate_open_url,
    wait_for_window, wake_tray_window,
};

#[cfg(windows)]
/// Bring the exact `(pid, hwnd)` top-level window to the foreground in-process.
pub fn activate_window_by_id(pid: u32, hwnd: u64) -> Result<bool, NativeSessionError> {
    let session = NativeSession::open(
        pid,
        hwnd,
        NativeSessionConfig {
            enable_human_takeover_hook: false,
            enable_persistent_wgc: false,
            ..Default::default()
        },
    )?;
    session.activate()
}

#[cfg(not(windows))]
mod fallback {
    use serde::{Deserialize, Serialize};
    use std::sync::Arc;

    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(rename_all = "snake_case")]
    pub enum PointerPacing {
        Instant,
        #[default]
        Fast,
        Balanced,
        Deliberate,
    }

    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(rename_all = "snake_case")]
    pub enum KeyboardCadence {
        Instant,
        #[default]
        Fast,
        Balanced,
        Deliberate,
    }

    #[repr(u32)]
    #[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(rename_all = "snake_case")]
    pub enum TrajectoryPhase {
        Approach = 0,
        PressDown = 1,
        DragMove = 2,
        ReleaseUp = 3,
        Hover = 4,
        Scroll = 5,
        KeyPress = 6,
    }

    #[repr(C)]
    #[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
    pub struct TrajectoryEvent {
        pub x: i32,
        pub y: i32,
        pub phase: TrajectoryPhase,
        pub button_down: u8,
        pub elapsed_ms: u64,
    }

    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(rename_all = "snake_case")]
    pub enum WindowsPointerButton {
        #[default]
        Left,
        Right,
        Middle,
    }

    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(rename_all = "snake_case")]
    pub enum CoordinateSpace {
        #[default]
        Window,
        Normalized1000,
        Screen,
    }

    #[derive(Clone, Debug, Serialize, Deserialize)]
    pub struct NativeWindowInfo {
        pub pid: u32,
        pub window_id: u64,
        pub title: String,
        pub app_name: String,
        pub class_name: String,
        pub owner_window_id: Option<u64>,
        pub bounds: [i32; 4],
        pub dpi: u32,
        pub is_foreground: bool,
        pub minimized: bool,
        pub visible: bool,
    }

    #[derive(Clone, Debug, Default, Serialize, Deserialize)]
    #[serde(default)]
    pub struct NativeSessionConfig {
        pub pacing: PointerPacing,
        pub keyboard_cadence: KeyboardCadence,
        pub enable_human_takeover_hook: bool,
        pub enable_persistent_wgc: bool,
        pub trusted_overlay_pids: Vec<u32>,
        pub trusted_overlay_hwnds: Vec<u64>,
    }

    #[derive(Clone, Debug, Serialize, Deserialize)]
    #[serde(tag = "action", rename_all = "snake_case")]
    pub enum NativeAction {
        PointerDown {
            x: i32,
            y: i32,
            #[serde(default)]
            space: CoordinateSpace,
            #[serde(default)]
            button: Option<WindowsPointerButton>,
            #[serde(default)]
            pacing: Option<PointerPacing>,
        },
        PointerMoveRaw {
            x: i32,
            y: i32,
            #[serde(default)]
            space: CoordinateSpace,
        },
        PointerUp {
            #[serde(default)]
            button: Option<WindowsPointerButton>,
        },
        KeyDown {
            key: String,
        },
        KeyUp {
            key: String,
        },
        ReleaseAllHeld,
        Activate,
    }

    #[derive(Clone, Debug)]
    pub struct NativeCapturedFrame {
        pub width: u32,
        pub height: u32,
        pub bounds: [i32; 4],
        pub dpi: u32,
        pub sequence: u64,
        pub capture_ms: u64,
        pub reused_cached: bool,
        pub bgra: Arc<Vec<u8>>,
    }

    impl NativeCapturedFrame {
        pub fn encode_jpeg(&self, _quality: f32) -> Result<Vec<u8>, String> {
            Err("native capture is only available on Windows in this build".into())
        }
    }

    #[derive(Clone, Debug, Serialize, Deserialize)]
    pub struct NativeActionResult {
        pub ok: bool,
        pub elapsed_ms: u64,
        pub events_sent: u32,
        pub final_point: Option<[i32; 2]>,
        pub human_interrupted: bool,
        pub focus_lost: bool,
        pub error: Option<String>,
    }

    #[derive(Debug)]
    pub struct NativeSessionError(pub String);

    impl std::fmt::Display for NativeSessionError {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str(&self.0)
        }
    }
    impl std::error::Error for NativeSessionError {}

    pub struct NativeSession;

    impl NativeSession {
        pub fn open(
            _pid: u32,
            _hwnd: u64,
            _config: NativeSessionConfig,
        ) -> Result<Self, NativeSessionError> {
            Err(NativeSessionError(
                "in-process NativeSession is currently implemented for Windows".into(),
            ))
        }
        pub fn register_trusted_overlay_pid(&mut self, _pid: u32) {}
        pub fn register_trusted_overlay_hwnd(&mut self, _hwnd: u64) {}
        pub fn human_interrupted(&self) -> bool {
            false
        }
        pub fn human_interrupted_flag(&self) -> std::sync::Arc<std::sync::atomic::AtomicBool> {
            std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false))
        }
        pub fn self_escape_held_flag(&self) -> std::sync::Arc<std::sync::atomic::AtomicUsize> {
            std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0))
        }
        pub fn reset_human_interrupt(&self) {}
        pub fn grab_frame(
            &mut self,
            _timeout_ms: u32,
        ) -> Result<NativeCapturedFrame, NativeSessionError> {
            Err(NativeSessionError("unsupported platform".into()))
        }
        pub fn execute(
            &mut self,
            _action: &NativeAction,
            _sink: Option<&mut dyn FnMut(TrajectoryEvent)>,
        ) -> Result<NativeActionResult, NativeSessionError> {
            Err(NativeSessionError("unsupported platform".into()))
        }
    }

    #[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
    pub struct InstalledAppInfo {
        pub name: String,
        pub launch_path: String,
        pub aumid: Option<String>,
        pub process_name: Option<String>,
        pub source: String,
    }

    #[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
    pub struct InstalledAppsCatalog {
        pub apps: Vec<InstalledAppInfo>,
        pub from_warm_cache: bool,
        pub cache_age_secs: Option<u64>,
        pub elapsed_ms: u64,
    }

    #[derive(Clone, Debug, Default, Serialize, Deserialize)]
    #[serde(default)]
    pub struct LaunchAppRequest {
        pub name: Option<String>,
        pub path: Option<String>,
        pub launch_path: Option<String>,
        pub aumid: Option<String>,
        pub arguments: Vec<String>,
        pub new_instance: bool,
        pub start_minimized: bool,
    }

    #[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
    pub struct LaunchAppResult {
        pub ok: bool,
        pub pid: Option<u32>,
        pub launch_kind: String,
        pub target: String,
        pub message: Option<String>,
    }

    #[derive(Clone, Debug, Default, Serialize, Deserialize)]
    #[serde(default)]
    pub struct WaitForWindowQuery {
        pub pid: Option<u32>,
        pub process_name: Option<String>,
        pub title_contains: Option<String>,
        pub timeout_ms: Option<u32>,
    }

    #[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
    pub struct NativeRuntimeCapabilities {
        pub platform: String,
        pub wgc_d3d11: bool,
        pub wic_jpeg: bool,
        pub human_takeover_hook: bool,
        pub warm_cache_available: bool,
        pub warm_cache_age_secs: Option<u64>,
        pub resident_host_detected: bool,
    }

    pub fn list_installed_apps(_use_warm_cache: bool) -> InstalledAppsCatalog {
        InstalledAppsCatalog {
            apps: Vec::new(),
            from_warm_cache: false,
            cache_age_secs: None,
            elapsed_ms: 0,
        }
    }

    pub fn launch_app(_req: &LaunchAppRequest) -> Result<LaunchAppResult, String> {
        Err("in-process launch_app is currently implemented for Windows".into())
    }

    pub fn launch_via_start_menu(
        _app_name: &str,
        _timeout_ms: u32,
    ) -> Result<LaunchAppResult, String> {
        Err("in-process launch_via_start_menu is currently implemented for Windows".into())
    }

    pub fn wait_for_window(_query: &WaitForWindowQuery) -> Option<NativeWindowInfo> {
        None
    }

    pub fn probe_runtime_capabilities() -> NativeRuntimeCapabilities {
        NativeRuntimeCapabilities {
            platform: std::env::consts::OS.into(),
            wgc_d3d11: false,
            wic_jpeg: false,
            human_takeover_hook: false,
            warm_cache_available: false,
            warm_cache_age_secs: None,
            resident_host_detected: false,
        }
    }

    pub fn list_visible_windows(
        _filter_pid: Option<u32>,
        _filter_hwnd: Option<u64>,
    ) -> Vec<NativeWindowInfo> {
        Vec::new()
    }

    pub fn activate_window_by_id(_pid: u32, _hwnd: u64) -> Result<bool, NativeSessionError> {
        Err(NativeSessionError("unsupported platform".into()))
    }

    pub fn escape_pressed_now() -> bool {
        false
    }

    #[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
    pub struct NativeUiElement {
        pub id: u32,
        pub role: String,
        pub name: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pub value: Option<String>,
        pub bounds: [i32; 4],
        pub center: [i32; 2],
        pub enabled: bool,
        pub focused: bool,
        pub editable: bool,
    }

    #[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
    pub struct NativeUiSnapshot {
        pub pid: u32,
        pub window_id: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pub document_title: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pub document_url: Option<String>,
        pub elements: Vec<NativeUiElement>,
        pub elapsed_ms: u64,
    }

    pub const MIN_UIA_SNAPSHOT_NODES: u32 = 24;
    pub const MAX_UIA_SNAPSHOT_NODES: u32 = 320;
    pub const MIN_UIA_SNAPSHOT_DEPTH: u32 = 2;
    pub const MAX_UIA_SNAPSHOT_DEPTH: u32 = 16;

    #[must_use]
    pub const fn clamp_uia_snapshot_limits(max_nodes: u32, max_depth: u32) -> (u32, u32) {
        let nodes = if max_nodes < MIN_UIA_SNAPSHOT_NODES {
            MIN_UIA_SNAPSHOT_NODES
        } else if max_nodes > MAX_UIA_SNAPSHOT_NODES {
            MAX_UIA_SNAPSHOT_NODES
        } else {
            max_nodes
        };
        let depth = if max_depth < MIN_UIA_SNAPSHOT_DEPTH {
            MIN_UIA_SNAPSHOT_DEPTH
        } else if max_depth > MAX_UIA_SNAPSHOT_DEPTH {
            MAX_UIA_SNAPSHOT_DEPTH
        } else {
            max_depth
        };
        (nodes, depth)
    }

    #[must_use]
    pub const fn click_post_move_settle_ms(pacing: PointerPacing) -> u64 {
        match pacing {
            PointerPacing::Instant => 2,
            PointerPacing::Fast | PointerPacing::Balanced | PointerPacing::Deliberate => 0,
        }
    }

    #[must_use]
    pub const fn click_button_hold_ms(pacing: PointerPacing) -> u64 {
        match pacing {
            PointerPacing::Instant => 6,
            PointerPacing::Fast => 12,
            PointerPacing::Balanced => 24,
            PointerPacing::Deliberate => 40,
        }
    }

    #[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
    pub struct NativeUiElementSummary {
        pub id: u32,
        pub role: String,
        pub name: String,
    }

    #[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
    pub struct NativeUiElementChange {
        pub id: u32,
        pub role: String,
        pub name: String,
        pub changes: Vec<String>,
    }

    #[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
    pub struct NativeUiSnapshotDiff {
        pub added: Vec<NativeUiElementSummary>,
        pub changed: Vec<NativeUiElementChange>,
        pub removed: Vec<NativeUiElementSummary>,
        pub unchanged_count: usize,
        pub compact: Vec<String>,
    }

    pub fn clear_warm_uia_session_cache() {}

    #[must_use]
    pub fn diff_ui_snapshots(
        _previous: &NativeUiSnapshot,
        _current: &NativeUiSnapshot,
    ) -> NativeUiSnapshotDiff {
        NativeUiSnapshotDiff::default()
    }

    pub fn open_url(_url: &str) -> Result<(), String> {
        Err("in-process open_url is currently implemented for Windows".into())
    }

    pub fn snapshot_ui_elements(
        _pid: u32,
        _hwnd: u64,
        _max_nodes: u32,
        _max_depth: u32,
    ) -> Result<NativeUiSnapshot, String> {
        Err("in-process snapshot_ui_elements is currently implemented for Windows".into())
    }

    pub fn capture_desktop_frame() -> Result<NativeCapturedFrame, String> {
        Err("in-process capture_desktop_frame is currently implemented for Windows".into())
    }

    pub fn wake_tray_window(_process_names: &[&str]) -> Option<NativeWindowInfo> {
        None
    }
}

#[cfg(not(windows))]
pub use fallback::*;
