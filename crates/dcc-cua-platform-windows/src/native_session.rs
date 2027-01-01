//! High-performance in-process Windows native CUA session.
//!
//! Eliminates sidecar spawn, double-capture PNG/Base64 JSONL serialization, and
//! per-waypoint synchronous WGC/BitBlt verification stalls while preserving
//! exact-window identity checks, fail-closed occlusion safety, RAII modifier
//! cleanup, and `< 1 ms` event-driven human-takeover detection.
//!
//! Designed to be consumed directly in Rust (`dcc-skydive`) and via the C ABI
//! in `dcc-cua-sdk` (C++, Python, Node.js).

use std::collections::HashSet;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use thiserror::Error;
use windows::Win32::Foundation::{BOOL, HWND, LPARAM, POINT, RECT};
use windows::Win32::Graphics::Dwm::{
    DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS, DwmGetWindowAttribute,
};
use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetDpiForWindow, SetThreadDpiAwarenessContext,
};
use windows::Win32::UI::WindowsAndMessaging::{
    BringWindowToTop, EnumWindows, GA_ROOT, GA_ROOTOWNER, GWL_EXSTYLE, GWL_STYLE, GetAncestor,
    GetClassNameW, GetForegroundWindow, GetWindowLongPtrW, GetWindowRect, GetWindowTextLengthW,
    GetWindowTextW, GetWindowThreadProcessId, IsIconic, IsWindow, IsWindowVisible, SW_RESTORE,
    SW_SHOW, SetForegroundWindow, ShowWindow, WS_DISABLED, WS_EX_LAYERED, WS_EX_NOACTIVATE,
    WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WindowFromPoint,
};
use windows_sys::Win32::Foundation::CloseHandle;
use windows_sys::Win32::System::Threading::{
    OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE, KEYBDINPUT, KEYEVENTF_KEYUP,
    KEYEVENTF_UNICODE, MOUSEEVENTF_ABSOLUTE, MOUSEEVENTF_HWHEEL, MOUSEEVENTF_LEFTDOWN,
    MOUSEEVENTF_LEFTUP, MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP, MOUSEEVENTF_MOVE,
    MOUSEEVENTF_MOVE_NOCOALESCE, MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP,
    MOUSEEVENTF_VIRTUALDESK, MOUSEEVENTF_WHEEL, MOUSEINPUT, SendInput, VK_ESCAPE,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GetSystemMetrics, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN,
};

use crate::contracts::{UiaTarget, WindowsPointerButton};
use crate::input::{cursor_position, keyboard_input, modifier_virtual_key, virtual_key};
use crate::pointer_observer::{
    PointerActivityKind, WindowsPointerObserver, controller_pointer_provenance_tag,
};
use crate::print_window::capture_print_window;
use crate::trajectory::{
    HighResSleeper, KeyboardCadence, PointerPacing, TrajectoryEvent, TrajectoryPhase,
    interpolate_drag_eased, interpolate_stroke_hermite, sample_approach_flight,
};
use crate::wgc::{PersistentWgcCapture, SnapshotDevice};

const LAYERED_CLICK_THROUGH: u32 = WS_EX_LAYERED.0 | WS_EX_TRANSPARENT.0;
const PASS_THROUGH_FLAGS: u32 = WS_EX_LAYERED.0 | WS_EX_TRANSPARENT.0 | WS_EX_NOACTIVATE.0;
const TOPMOST_DISABLED_PASS_THROUGH: u32 = WS_EX_LAYERED.0 | WS_EX_TRANSPARENT.0 | WS_EX_TOPMOST.0;

#[derive(Debug, Error)]
pub enum NativeSessionError {
    #[error("invalid target: {0}")]
    InvalidTarget(String),
    #[error("target window is not in the foreground")]
    TargetNotForeground,
    #[error("target occluded by interactive window (pid={blocker_pid}, hwnd={blocker_hwnd})")]
    TargetOccluded { blocker_pid: u32, blocker_hwnd: u64 },
    #[error("interrupted by human input")]
    HumanInterrupted,
    #[error("capture failed: {0}")]
    CaptureFailed(String),
    #[error("input injection failed: {0}")]
    InputFailed(String),
    #[error("invalid action: {0}")]
    InvalidAction(String),
}

struct PmV2DpiGuard(windows::Win32::UI::HiDpi::DPI_AWARENESS_CONTEXT);

impl PmV2DpiGuard {
    fn enter() -> Self {
        let prev =
            unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
        Self(prev)
    }
}

impl Drop for PmV2DpiGuard {
    fn drop(&mut self) {
        if !self.0.0.is_null() {
            unsafe {
                let _ = SetThreadDpiAwarenessContext(self.0);
            }
        }
    }
}

/// Physical-pixel window descriptor returned by [`list_visible_windows`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct NativeWindowInfo {
    pub pid: u32,
    pub window_id: u64,
    pub title: String,
    pub app_name: String,
    pub class_name: String,
    pub owner_window_id: Option<u64>,
    /// Physical `[x, y, width, height]` (DWM extended bounds when available).
    pub bounds: [i32; 4],
    pub dpi: u32,
    pub is_foreground: bool,
    pub minimized: bool,
    pub visible: bool,
}

fn process_basename(pid: u32) -> String {
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if handle.is_null() {
            return String::new();
        }
        let mut buf = [0u16; 1024];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(handle, PROCESS_NAME_WIN32, buf.as_mut_ptr(), &mut len);
        let _ = CloseHandle(handle);
        if ok == 0 || len == 0 {
            return String::new();
        }
        let full = String::from_utf16_lossy(&buf[..len as usize]);
        std::path::Path::new(&full)
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or(&full)
            .to_owned()
    }
}

fn read_window_title(hwnd: HWND) -> String {
    let len = unsafe { GetWindowTextLengthW(hwnd) };
    if len <= 0 {
        return String::new();
    }
    let mut buf = vec![0u16; (len as usize) + 1];
    let written = unsafe { GetWindowTextW(hwnd, &mut buf) };
    if written <= 0 {
        return String::new();
    }
    String::from_utf16_lossy(&buf[..written as usize])
}

fn read_window_class(hwnd: HWND) -> String {
    let mut buf = [0u16; 256];
    let written = unsafe { GetClassNameW(hwnd, &mut buf) };
    if written <= 0 {
        return String::new();
    }
    String::from_utf16_lossy(&buf[..written as usize])
}

fn window_physical_bounds(hwnd: HWND) -> Option<[i32; 4]> {
    let mut rect = RECT::default();
    let dwm_ok = unsafe {
        DwmGetWindowAttribute(
            hwnd,
            DWMWA_EXTENDED_FRAME_BOUNDS,
            (&raw mut rect).cast(),
            std::mem::size_of::<RECT>() as u32,
        )
    }
    .is_ok();
    if !dwm_ok && unsafe { GetWindowRect(hwnd, &mut rect) }.is_err() {
        return None;
    }
    let w = rect.right - rect.left;
    let h = rect.bottom - rect.top;
    (w > 0 && h > 0).then_some([rect.left, rect.top, w, h])
}

fn window_is_cloaked(hwnd: HWND) -> bool {
    let mut cloaked: u32 = 0;
    unsafe {
        DwmGetWindowAttribute(
            hwnd,
            DWMWA_CLOAKED,
            (&raw mut cloaked).cast(),
            std::mem::size_of::<u32>() as u32,
        )
    }
    .is_ok()
        && cloaked != 0
}

/// Enumerate visible top-level windows directly in-process (`< 2 ms`, zero spawn).
#[must_use]
pub fn list_visible_windows(
    filter_pid: Option<u32>,
    filter_hwnd: Option<u64>,
) -> Vec<NativeWindowInfo> {
    let _dpi = PmV2DpiGuard::enter();
    let fg = unsafe { GetForegroundWindow() }.0 as usize as u64;

    struct State {
        filter_pid: Option<u32>,
        filter_hwnd: Option<u64>,
        fg: u64,
        out: Vec<NativeWindowInfo>,
    }

    unsafe extern "system" fn enum_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
        let state = unsafe { &mut *(lparam.0 as *mut State) };
        let id = hwnd.0 as usize as u64;
        if let Some(want) = state.filter_hwnd
            && id != want
        {
            return BOOL(1);
        }
        let mut pid = 0u32;
        unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
        if pid == 0 {
            return BOOL(1);
        }
        if let Some(want_pid) = state.filter_pid
            && pid != want_pid
        {
            return BOOL(1);
        }
        let visible = unsafe { IsWindowVisible(hwnd) }.as_bool();
        if !visible && state.filter_hwnd.is_none() {
            return BOOL(1);
        }
        let minimized = unsafe { IsIconic(hwnd) }.as_bool();
        if !minimized && window_is_cloaked(hwnd) && state.filter_hwnd.is_none() {
            return BOOL(1);
        }
        let ex_style = unsafe { GetWindowLongPtrW(hwnd, GWL_EXSTYLE) } as u32;
        if (ex_style & WS_EX_TOOLWINDOW.0) != 0 && state.filter_hwnd.is_none() {
            return BOOL(1);
        }
        let title = read_window_title(hwnd);
        if title.is_empty() && state.filter_hwnd.is_none() {
            return BOOL(1);
        }
        let bounds = window_physical_bounds(hwnd).unwrap_or([0, 0, 0, 0]);
        if !minimized && (bounds[2] < 32 || bounds[3] < 32) && state.filter_hwnd.is_none() {
            return BOOL(1);
        }
        let owner = unsafe { GetAncestor(hwnd, GA_ROOTOWNER) }.0 as usize as u64;
        let owner_window_id = (owner != 0 && owner != id).then_some(owner);
        let dpi = unsafe { GetDpiForWindow(hwnd) }.max(96);
        let class_name = read_window_class(hwnd);
        let app_name = process_basename(pid);
        state.out.push(NativeWindowInfo {
            pid,
            window_id: id,
            title,
            app_name,
            class_name,
            owner_window_id,
            bounds,
            dpi,
            is_foreground: id == state.fg,
            minimized,
            visible,
        });
        BOOL(1)
    }

    let mut state = State {
        filter_pid,
        filter_hwnd,
        fg,
        out: Vec::new(),
    };
    unsafe {
        let _ = EnumWindows(Some(enum_proc), LPARAM((&raw mut state) as isize));
    }
    state.out
}

/// Pure classifier deciding whether a hidden top-level Win32 window is a real
/// application main window sitting in the Windows System Tray (e.g. WeChat 4.0
/// `Weixin.exe` `Qt51514QWindowIcon`, WXWork, QQ, Feishu, DingTalk, WorkBuddy)
/// rather than an invisible helper/IME/tray-message/GDI+ window.
pub fn is_tray_main_window_candidate(
    title: &str,
    class_name: &str,
    bounds: [i32; 4],
    is_toolwindow: bool,
    has_owner: bool,
) -> bool {
    if is_toolwindow || has_owner {
        return false;
    }
    let trimmed = title.trim();
    if trimmed.is_empty() {
        return false;
    }
    if bounds[2] < 300 || bounds[3] < 200 {
        return false;
    }
    let cls = class_name.to_ascii_lowercase();
    if cls.is_empty()
        || cls == "ime"
        || cls == "button"
        || cls == "static"
        || cls.contains("trayicon")
        || cls.contains("messagewindow")
        || cls.contains("hotplug")
        || cls.contains("crashpad")
        || cls.contains("tooltip")
        || cls.contains("popupshadow")
        || cls.contains("gdi+")
        || cls.contains("msctfime")
    {
        return false;
    }
    true
}

fn normalize_proc_stem(raw: &str) -> String {
    let trimmed = raw.trim().to_ascii_lowercase();
    let stem = trimmed.strip_suffix(".exe").unwrap_or(&trimmed);
    stem.chars().filter(|c| c.is_ascii_alphanumeric()).collect()
}

/// Find a running system-tray-hidden main window whose executable stem matches
/// any entry in `process_names` (e.g. `&["weixin", "wechat"]`), unhide and
/// restore it (`SW_SHOW` + `SW_RESTORE` + `SetForegroundWindow`), and return
/// its live [`NativeWindowInfo`] once visible.
pub fn wake_tray_window(process_names: &[&str]) -> Option<NativeWindowInfo> {
    let targets: Vec<String> = process_names
        .iter()
        .map(|s| normalize_proc_stem(s))
        .filter(|s| !s.is_empty())
        .collect();
    if targets.is_empty() {
        return None;
    }
    let _dpi = PmV2DpiGuard::enter();

    struct Candidate {
        hwnd: HWND,
        pid: u32,
        area: u64,
        visible: bool,
    }
    struct State {
        targets: Vec<String>,
        best: Option<Candidate>,
    }

    unsafe extern "system" fn enum_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
        let state = unsafe { &mut *(lparam.0 as *mut State) };
        let mut pid = 0u32;
        unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
        if pid == 0 {
            return BOOL(1);
        }
        let app_name = process_basename(pid);
        let norm = normalize_proc_stem(&app_name);
        if !state.targets.iter().any(|t| t == &norm) {
            return BOOL(1);
        }
        let ex_style = unsafe { GetWindowLongPtrW(hwnd, GWL_EXSTYLE) } as u32;
        let is_toolwindow = (ex_style & WS_EX_TOOLWINDOW.0) != 0;
        let id = hwnd.0 as usize as u64;
        let owner = unsafe { GetAncestor(hwnd, GA_ROOTOWNER) }.0 as usize as u64;
        let has_owner = owner != 0 && owner != id;
        let title = read_window_title(hwnd);
        let class_name = read_window_class(hwnd);
        let bounds = window_physical_bounds(hwnd).unwrap_or([0, 0, 0, 0]);
        if !is_tray_main_window_candidate(&title, &class_name, bounds, is_toolwindow, has_owner) {
            return BOOL(1);
        }
        let visible = unsafe { IsWindowVisible(hwnd) }.as_bool();
        let area = u64::from(bounds[2].max(0) as u32) * u64::from(bounds[3].max(0) as u32);
        let replace = match &state.best {
            None => true,
            Some(prev) => (visible, area) > (prev.visible, prev.area),
        };
        if replace {
            state.best = Some(Candidate {
                hwnd,
                pid,
                area,
                visible,
            });
        }
        BOOL(1)
    }

    let mut state = State {
        targets,
        best: None,
    };
    unsafe {
        let _ = EnumWindows(Some(enum_proc), LPARAM((&raw mut state) as isize));
    }
    let chosen = state.best?;
    unsafe {
        let _ = ShowWindow(chosen.hwnd, SW_SHOW);
        if IsIconic(chosen.hwnd).as_bool() || !chosen.visible {
            let _ = ShowWindow(chosen.hwnd, SW_RESTORE);
        }
        let _ = BringWindowToTop(chosen.hwnd);
        let _ = SetForegroundWindow(chosen.hwnd);
    }
    // Give Qt/Electron/Win32 a brief frame to flip WS_VISIBLE and settle bounds.
    let deadline = Instant::now() + Duration::from_millis(350);
    while Instant::now() < deadline {
        if unsafe { IsWindowVisible(chosen.hwnd) }.as_bool() {
            break;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    if !unsafe { IsWindowVisible(chosen.hwnd) }.as_bool() {
        return None;
    }
    let hwnd_u64 = chosen.hwnd.0 as usize as u64;
    let fg = unsafe { GetForegroundWindow() }.0 as usize as u64;
    let bounds = window_physical_bounds(chosen.hwnd).unwrap_or([0, 0, 0, 0]);
    let dpi = unsafe { GetDpiForWindow(chosen.hwnd) }.max(96);
    Some(NativeWindowInfo {
        pid: chosen.pid,
        window_id: hwnd_u64,
        title: read_window_title(chosen.hwnd),
        app_name: process_basename(chosen.pid),
        class_name: read_window_class(chosen.hwnd),
        owner_window_id: None,
        bounds,
        dpi,
        is_foreground: hwnd_u64 == fg,
        minimized: unsafe { IsIconic(chosen.hwnd) }.as_bool(),
        visible: true,
    })
}

/// Configuration for [`NativeSession::open`].
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct NativeSessionConfig {
    pub pacing: PointerPacing,
    pub keyboard_cadence: KeyboardCadence,
    pub enable_human_takeover_hook: bool,
    pub enable_persistent_wgc: bool,
    pub trusted_overlay_pids: Vec<u32>,
    pub trusted_overlay_hwnds: Vec<u64>,
}

impl Default for NativeSessionConfig {
    fn default() -> Self {
        Self {
            pacing: PointerPacing::Fast,
            keyboard_cadence: KeyboardCadence::Fast,
            enable_human_takeover_hook: true,
            enable_persistent_wgc: true,
            trusted_overlay_pids: vec![std::process::id()],
            trusted_overlay_hwnds: Vec::new(),
        }
    }
}

/// Coordinate space used by [`NativeAction`] pointer coordinates.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CoordinateSpace {
    /// Physical pixels relative to the target window's top-left corner.
    #[default]
    Window,
    /// `0..=999` normalized grid mapped onto the target window bounds.
    Normalized1000,
    /// Absolute physical virtual-screen coordinates.
    Screen,
}

/// Declarative action executed by [`NativeSession::execute`].
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum NativeAction {
    Move {
        x: i32,
        y: i32,
        #[serde(default)]
        space: CoordinateSpace,
        #[serde(default)]
        pacing: Option<PointerPacing>,
    },
    Click {
        x: i32,
        y: i32,
        #[serde(default)]
        space: CoordinateSpace,
        #[serde(default)]
        button: Option<WindowsPointerButton>,
        #[serde(default)]
        count: Option<u8>,
        #[serde(default)]
        modifiers: Vec<String>,
        #[serde(default)]
        pacing: Option<PointerPacing>,
    },
    Scroll {
        x: i32,
        y: i32,
        #[serde(default)]
        space: CoordinateSpace,
        #[serde(default)]
        delta_x: i32,
        #[serde(default)]
        delta_y: i32,
        #[serde(default)]
        modifiers: Vec<String>,
        #[serde(default)]
        pacing: Option<PointerPacing>,
    },
    Drag {
        from_x: i32,
        from_y: i32,
        to_x: i32,
        to_y: i32,
        #[serde(default)]
        space: CoordinateSpace,
        #[serde(default)]
        button: Option<WindowsPointerButton>,
        #[serde(default)]
        duration_ms: Option<u64>,
        #[serde(default)]
        modifiers: Vec<String>,
        #[serde(default)]
        pacing: Option<PointerPacing>,
    },
    Stroke {
        points: Vec<[i32; 2]>,
        #[serde(default)]
        space: CoordinateSpace,
        #[serde(default)]
        button: Option<WindowsPointerButton>,
        #[serde(default)]
        duration_ms: Option<u64>,
        #[serde(default)]
        modifiers: Vec<String>,
        #[serde(default)]
        pacing: Option<PointerPacing>,
    },
    Keypress {
        keys: Vec<String>,
        #[serde(default)]
        duration_ms: Option<u64>,
    },
    KeySequence {
        chords: Vec<String>,
        #[serde(default)]
        delay_ms: Option<u64>,
    },
    TypeText {
        text: String,
        #[serde(default)]
        cadence: Option<KeyboardCadence>,
    },
    /// Move to `(x, y)` and press `button` down without releasing yet, for
    /// closed-loop visual-servo dragging or continuous viewport scrubbing.
    /// Automatically released on `PointerUp`, `ReleaseAllHeld`, or session drop.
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
    /// Sub-millisecond streaming pointer step (`< 0.1 ms`, zero flight sleep)
    /// preserving any held button state and emitting live `TrajectoryEvent`s.
    PointerMoveRaw {
        x: i32,
        y: i32,
        #[serde(default)]
        space: CoordinateSpace,
    },
    /// Immediately release a previously held pointer button.
    PointerUp {
        #[serde(default)]
        button: Option<WindowsPointerButton>,
    },
    /// Press and hold a single key until `KeyUp` / `ReleaseAllHeld` / session drop.
    KeyDown {
        key: String,
    },
    /// Release a previously held single key.
    KeyUp {
        key: String,
    },
    /// Unconditionally release all session-held buttons and keys.
    ReleaseAllHeld,
    Activate,
}

/// Captured zero-copy refcounted BGRA frame from [`NativeSession::grab_frame`].
#[derive(Clone, Debug)]
pub struct NativeCapturedFrame {
    pub width: u32,
    pub height: u32,
    /// Physical window `[x, y, width, height]` on the virtual desktop.
    pub bounds: [i32; 4],
    pub dpi: u32,
    pub sequence: u64,
    pub capture_ms: u64,
    pub reused_cached: bool,
    pub bgra: Arc<Vec<u8>>,
}

impl NativeCapturedFrame {
    /// Encode this BGRA frame directly to JPEG using native Windows SIMD WIC (`~4–10 ms`).
    pub fn encode_jpeg(&self, quality: f32) -> Result<Vec<u8>, String> {
        let stride = (self.width as usize) * 4;
        crate::wic_jpeg::encode_bgra_to_wic_jpeg(
            &self.bgra,
            self.width,
            self.height,
            stride,
            quality,
        )
    }
}

/// Structured execution receipt returned by [`NativeSession::execute`].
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

/// Live in-process Windows CUA session bound to one `(pid, hwnd)`.
pub struct NativeSession {
    pid: u32,
    hwnd: u64,
    config: NativeSessionConfig,
    wgc: Option<PersistentWgcCapture>,
    snapshot_device: SnapshotDevice,
    last_frame: Option<NativeCapturedFrame>,
    next_seq: u64,
    sleeper: HighResSleeper,
    pointer_observer: Option<WindowsPointerObserver>,
    human_interrupted: Arc<AtomicBool>,
    self_escape_held: Arc<AtomicUsize>,
    trusted_pids: HashSet<u32>,
    trusted_hwnds: HashSet<u64>,
    held_buttons: Vec<WindowsPointerButton>,
    held_keys: Vec<u16>,
}

// SAFETY: `NativeSession` exclusively owns its WGC/D3D11 capture handle and
// kernel waitable timer and requires `&mut self` (or `Mutex`) for all mutation.
unsafe impl Send for NativeSession {}

impl NativeSession {
    /// Open an in-process session bound to exact `(pid, hwnd)`.
    pub fn open(
        pid: u32,
        hwnd: u64,
        config: NativeSessionConfig,
    ) -> Result<Self, NativeSessionError> {
        let _dpi = PmV2DpiGuard::enter();
        validate_hwnd_owned(pid, hwnd)?;

        let mut trusted_pids: HashSet<u32> = config.trusted_overlay_pids.iter().copied().collect();
        trusted_pids.insert(std::process::id());
        let trusted_hwnds: HashSet<u64> = config.trusted_overlay_hwnds.iter().copied().collect();

        let wgc = if config.enable_persistent_wgc {
            PersistentWgcCapture::new(pid, hwnd).ok()
        } else {
            None
        };

        let human_interrupted = Arc::new(AtomicBool::new(false));
        let self_escape_held = Arc::new(AtomicUsize::new(0));
        let pointer_observer = if config.enable_human_takeover_hook {
            let flag = Arc::clone(&human_interrupted);
            let observer = WindowsPointerObserver::start(Arc::new(move |activity| {
                if !activity.provenance.is_controller_owned()
                    && (activity.meaningful
                        || matches!(activity.kind, PointerActivityKind::ButtonDown(_)))
                {
                    flag.store(true, Ordering::Release);
                }
            }))
            .map_err(|err| {
                NativeSessionError::InvalidTarget(format!(
                    "failed to start human takeover pointer observer: {err}"
                ))
            })?;
            Some(observer)
        } else {
            None
        };

        Ok(Self {
            pid,
            hwnd,
            config,
            wgc,
            snapshot_device: SnapshotDevice::default(),
            last_frame: None,
            next_seq: 1,
            sleeper: HighResSleeper::new(),
            pointer_observer,
            human_interrupted,
            self_escape_held,
            trusted_pids,
            trusted_hwnds,
            held_buttons: Vec::new(),
            held_keys: Vec::new(),
        })
    }

    #[must_use]
    pub const fn pid(&self) -> u32 {
        self.pid
    }

    #[must_use]
    pub const fn hwnd(&self) -> u64 {
        self.hwnd
    }

    pub fn set_pacing(&mut self, pacing: PointerPacing) {
        self.config.pacing = pacing;
    }

    pub fn set_keyboard_cadence(&mut self, cadence: KeyboardCadence) {
        self.config.keyboard_cadence = cadence;
    }

    /// Trust a companion overlay process (e.g., `guidekit-overlay.exe`) so
    /// Z-order route checks never treat it as an occluding foreign window.
    pub fn register_trusted_overlay_pid(&mut self, pid: u32) {
        if pid != 0 {
            self.trusted_pids.insert(pid);
        }
    }

    /// Trust a specific companion overlay HWND.
    pub fn register_trusted_overlay_hwnd(&mut self, hwnd: u64) {
        if hwnd != 0 {
            self.trusted_hwnds.insert(hwnd);
        }
    }

    #[must_use]
    pub fn human_interrupted(&self) -> bool {
        self.human_interrupted.load(Ordering::Acquire)
            || (self.self_escape_held.load(Ordering::Acquire) == 0 && escape_pressed_now())
    }

    #[must_use]
    pub fn human_interrupted_flag(&self) -> Arc<AtomicBool> {
        Arc::clone(&self.human_interrupted)
    }

    #[must_use]
    pub fn self_escape_held_flag(&self) -> Arc<AtomicUsize> {
        Arc::clone(&self.self_escape_held)
    }

    pub fn reset_human_interrupt(&self) {
        self.human_interrupted.store(false, Ordering::Release);
    }

    /// Query fresh physical window metadata (`< 0.2 ms`).
    pub fn window_info(&self) -> Result<NativeWindowInfo, NativeSessionError> {
        list_visible_windows(Some(self.pid), Some(self.hwnd))
            .into_iter()
            .next()
            .ok_or_else(|| {
                NativeSessionError::InvalidTarget("target window no longer exists".into())
            })
    }

    /// Bring the bound window to the foreground directly in-process (`< 15 ms`).
    pub fn activate(&self) -> Result<bool, NativeSessionError> {
        validate_hwnd_owned(self.pid, self.hwnd)?;
        let raw_hwnd = HWND(self.hwnd as usize as *mut _);
        if unsafe { IsIconic(raw_hwnd) }.as_bool() {
            unsafe {
                let _ = windows::Win32::UI::WindowsAndMessaging::ShowWindow(
                    raw_hwnd,
                    windows::Win32::UI::WindowsAndMessaging::SW_RESTORE,
                );
            }
            std::thread::sleep(Duration::from_millis(40));
        }
        let target = UiaTarget {
            process_id: self.pid,
            window_handle: self.hwnd,
        };
        crate::activate_window(target, || Ok(()))
            .map_err(|err| NativeSessionError::InputFailed(err.to_string()))?;
        let deadline = Instant::now() + Duration::from_millis(160);
        while Instant::now() < deadline {
            if unsafe { GetForegroundWindow() } == raw_hwnd {
                return Ok(true);
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        Ok(unsafe { GetForegroundWindow() } == raw_hwnd)
    }

    /// Grab one zero-copy BGRA frame from the persistent WGC frame pool
    /// (falling back to single-frame WGC or `PrintWindow`, and returning the
    /// cached frame immediately when a static window produced no new compositor
    /// damage within `timeout_ms`).
    pub fn grab_frame(
        &mut self,
        timeout_ms: u32,
    ) -> Result<NativeCapturedFrame, NativeSessionError> {
        let _dpi = PmV2DpiGuard::enter();
        validate_hwnd_owned(self.pid, self.hwnd)?;
        let started = Instant::now();
        let raw_hwnd = HWND(self.hwnd as usize as *mut _);
        let bounds = window_physical_bounds(raw_hwnd)
            .ok_or_else(|| NativeSessionError::CaptureFailed("window bounds unavailable".into()))?;
        let dpi = unsafe { GetDpiForWindow(raw_hwnd) }.max(96);
        let timeout = Duration::from_millis(u64::from(timeout_ms.clamp(4, 2000)));

        // Fast path 1: persistent WGC frame pool (already warmed, ~2–12 ms!).
        // When we already have a cached frame, poll at most one 60Hz VSync slice
        // (16 ms) for new compositor damage so static windows return immediately.
        if let Some(wgc) = self.wgc.as_mut() {
            let poll_timeout = if self.last_frame.is_some() {
                timeout.min(Duration::from_millis(16))
            } else {
                timeout
            };
            match wgc.next_frame(poll_timeout) {
                Ok((bgra, width, height)) => {
                    let frame = NativeCapturedFrame {
                        width,
                        height,
                        bounds,
                        dpi,
                        sequence: self.next_seq,
                        capture_ms: started.elapsed().as_millis() as u64,
                        reused_cached: false,
                        bgra: Arc::new(bgra),
                    };
                    self.next_seq += 1;
                    self.last_frame = Some(frame.clone());
                    return Ok(frame);
                }
                Err(err) if err.is_timeout() => {
                    // Static window produced no new compositor commit during `timeout`.
                    // If we already have a cached frame matching current window dimensions,
                    // return it in < 0.5 ms!
                    if let Some(cached) = self.last_frame.as_ref()
                        && cached.bounds == bounds
                    {
                        let mut reused = cached.clone();
                        reused.capture_ms = started.elapsed().as_millis() as u64;
                        reused.reused_cached = true;
                        return Ok(reused);
                    }
                    // Otherwise refresh WGC subscription once to force an initial frame.
                    if wgc.refresh_subscription().is_ok()
                        && let Ok((bgra, width, height)) =
                            wgc.next_frame(Duration::from_millis(220))
                    {
                        let frame = NativeCapturedFrame {
                            width,
                            height,
                            bounds,
                            dpi,
                            sequence: self.next_seq,
                            capture_ms: started.elapsed().as_millis() as u64,
                            reused_cached: false,
                            bgra: Arc::new(bgra),
                        };
                        self.next_seq += 1;
                        self.last_frame = Some(frame.clone());
                        return Ok(frame);
                    }
                }
                Err(_) => {
                    // Window may have resized or lost device; recreate lazily below.
                    self.wgc = PersistentWgcCapture::new(self.pid, self.hwnd).ok();
                }
            }
        }

        // Fast path 2: warm single-frame SnapshotDevice WGC capture.
        if let Ok(wgc_frame) =
            self.snapshot_device
                .capture(self.pid, self.hwnd, Duration::from_millis(260))
        {
            let frame = NativeCapturedFrame {
                width: wgc_frame.width,
                height: wgc_frame.height,
                bounds,
                dpi,
                sequence: self.next_seq,
                capture_ms: started.elapsed().as_millis() as u64,
                reused_cached: false,
                bgra: Arc::new(wgc_frame.bgra),
            };
            self.next_seq += 1;
            self.last_frame = Some(frame.clone());
            return Ok(frame);
        }

        // Fast path 3: PrintWindow fallback for software/headless windows.
        // `capture_print_window` sizes its bitmap from `GetWindowRect` (`pw.bounds`),
        // so crop pixels to the DWM extended frame rectangle used by Window-space actions.
        let pw = capture_print_window(self.pid, self.hwnd)
            .map_err(|err| NativeSessionError::CaptureFailed(err.to_string()))?;
        let (bgra, width, height, frame_bounds) =
            if pw.bounds == bounds && pw.width as i32 == bounds[2] && pw.height as i32 == bounds[3]
            {
                (pw.bgra, pw.width, pw.height, bounds)
            } else {
                crop_bgra_to_bounds(&pw.bgra, pw.width, pw.height, pw.bounds, bounds)
                    .unwrap_or((pw.bgra, pw.width, pw.height, pw.bounds))
            };
        let frame = NativeCapturedFrame {
            width,
            height,
            bounds: frame_bounds,
            dpi,
            sequence: self.next_seq,
            capture_ms: started.elapsed().as_millis() as u64,
            reused_cached: false,
            bgra: Arc::new(bgra),
        };
        self.next_seq += 1;
        self.last_frame = Some(frame.clone());
        Ok(frame)
    }

    /// Execute one guarded native action with smooth critically-damped flight,
    /// cubic Hermite stroke interpolation, event-driven human-takeover abort,
    /// and live `TrajectoryEvent` callbacks for GPU overlay sync (GuideKit).
    pub fn execute(
        &mut self,
        action: &NativeAction,
        mut sink: Option<&mut dyn FnMut(TrajectoryEvent)>,
    ) -> Result<NativeActionResult, NativeSessionError> {
        self.execute_inner(action, &mut sink)
    }

    fn execute_inner(
        &mut self,
        action: &NativeAction,
        sink: &mut Option<&mut dyn FnMut(TrajectoryEvent)>,
    ) -> Result<NativeActionResult, NativeSessionError> {
        let _dpi = PmV2DpiGuard::enter();
        let started = Instant::now();

        if matches!(action, NativeAction::Activate) {
            let fg = self.activate()?;
            return Ok(NativeActionResult {
                ok: fg,
                elapsed_ms: started.elapsed().as_millis() as u64,
                events_sent: 0,
                final_point: None,
                human_interrupted: false,
                focus_lost: !fg,
                error: (!fg).then(|| "window did not reach foreground".into()),
            });
        }
        if matches!(action, NativeAction::ReleaseAllHeld) {
            let sent = self.release_session_held();
            return Ok(NativeActionResult {
                ok: true,
                elapsed_ms: started.elapsed().as_millis() as u64,
                events_sent: sent,
                final_point: None,
                human_interrupted: false,
                focus_lost: false,
                error: None,
            });
        }
        if let NativeAction::PointerUp { button } = action {
            let button = button.unwrap_or(WindowsPointerButton::Left);
            let sent = self.release_session_button(button);
            let pos = cursor_position().ok();
            if let Some((px, py)) = pos {
                emit(
                    sink,
                    TrajectoryEvent {
                        x: px,
                        y: py,
                        phase: TrajectoryPhase::ReleaseUp,
                        button_down: 0,
                        elapsed_ms: started.elapsed().as_millis() as u64,
                    },
                );
            }
            return Ok(NativeActionResult {
                ok: true,
                elapsed_ms: started.elapsed().as_millis() as u64,
                events_sent: sent,
                final_point: pos.map(|(x, y)| [x, y]),
                human_interrupted: false,
                focus_lost: false,
                error: None,
            });
        }
        if let NativeAction::KeyUp { key } = action {
            let vks = resolve_chord_vks(std::slice::from_ref(key))?;
            let mut sent = 0u32;
            for vk in vks {
                sent += self.release_session_key(vk);
            }
            return Ok(NativeActionResult {
                ok: true,
                elapsed_ms: started.elapsed().as_millis() as u64,
                events_sent: sent,
                final_point: None,
                human_interrupted: false,
                focus_lost: false,
                error: None,
            });
        }

        if let Err(err) = self.check_ready_for_input() {
            let _ = self.release_session_held();
            return Err(err);
        }
        let bounds = window_physical_bounds(HWND(self.hwnd as usize as *mut _))
            .ok_or_else(|| NativeSessionError::InvalidTarget("window bounds unavailable".into()))?;

        match action {
            NativeAction::Move {
                x,
                y,
                space,
                pacing,
            } => {
                let target = resolve_point(*x, *y, *space, bounds)?;
                self.check_point_unoccluded(target)?;
                let pacing = pacing.unwrap_or(self.config.pacing);
                let sent = self.fly_to(target, pacing, TrajectoryPhase::Hover, started, sink)?;
                Ok(NativeActionResult {
                    ok: true,
                    elapsed_ms: started.elapsed().as_millis() as u64,
                    events_sent: sent,
                    final_point: Some([target.0, target.1]),
                    human_interrupted: false,
                    focus_lost: false,
                    error: None,
                })
            }
            NativeAction::Click {
                x,
                y,
                space,
                button,
                count,
                modifiers,
                pacing,
            } => {
                let target = resolve_point(*x, *y, *space, bounds)?;
                self.check_point_unoccluded(target)?;
                let button = button.unwrap_or(WindowsPointerButton::Left);
                let count = count.unwrap_or(1).clamp(1, 3);
                let pacing = pacing.unwrap_or(self.config.pacing);
                let mod_vks = resolve_modifier_vks(modifiers)?;
                let mut guard = HeldInputGuard::new(Arc::clone(&self.self_escape_held));
                let mut sent =
                    self.fly_to(target, pacing, TrajectoryPhase::Approach, started, sink)?;
                sent += self.press_modifiers(&mod_vks, &mut guard)?;
                for idx in 0..count {
                    self.abort_check()?;
                    self.check_point_unoccluded(target)?;
                    sent += send_mouse_button(button, true)?;
                    guard.hold_button(button);
                    emit(
                        sink,
                        TrajectoryEvent {
                            x: target.0,
                            y: target.1,
                            phase: TrajectoryPhase::PressDown,
                            button_down: 1,
                            elapsed_ms: started.elapsed().as_millis() as u64,
                        },
                    );
                    let hold_ms = match pacing {
                        PointerPacing::Instant => 0,
                        PointerPacing::Fast => 12,
                        PointerPacing::Balanced => 24,
                        PointerPacing::Deliberate => 40,
                    };
                    if hold_ms > 0 {
                        self.sleep_interruptible(Duration::from_millis(hold_ms))?;
                    }
                    sent += send_mouse_button(button, false)?;
                    guard.release_button(button);
                    emit(
                        sink,
                        TrajectoryEvent {
                            x: target.0,
                            y: target.1,
                            phase: TrajectoryPhase::ReleaseUp,
                            button_down: 0,
                            elapsed_ms: started.elapsed().as_millis() as u64,
                        },
                    );
                    if idx + 1 < count {
                        self.sleep_interruptible(Duration::from_millis(70))?;
                    }
                }
                sent += guard.release_all()?;
                Ok(NativeActionResult {
                    ok: true,
                    elapsed_ms: started.elapsed().as_millis() as u64,
                    events_sent: sent,
                    final_point: Some([target.0, target.1]),
                    human_interrupted: false,
                    focus_lost: false,
                    error: None,
                })
            }
            NativeAction::Scroll {
                x,
                y,
                space,
                delta_x,
                delta_y,
                modifiers,
                pacing,
            } => {
                let target = resolve_point(*x, *y, *space, bounds)?;
                self.check_point_unoccluded(target)?;
                let pacing = pacing.unwrap_or(self.config.pacing);
                let mod_vks = resolve_modifier_vks(modifiers)?;
                let mut guard = HeldInputGuard::new(Arc::clone(&self.self_escape_held));
                let mut sent =
                    self.fly_to(target, pacing, TrajectoryPhase::Approach, started, sink)?;
                sent += self.press_modifiers(&mod_vks, &mut guard)?;
                for &(amount, horiz) in &[(*delta_x, true), (*delta_y, false)] {
                    let detents = amount.unsigned_abs().min(24);
                    let wheel = if horiz {
                        amount.signum() * 120
                    } else {
                        -amount.signum() * 120
                    };
                    for _ in 0..detents {
                        self.abort_check()?;
                        self.check_point_unoccluded(target)?;
                        sent += send_mouse_wheel(wheel, horiz)?;
                        emit(
                            sink,
                            TrajectoryEvent {
                                x: target.0,
                                y: target.1,
                                phase: TrajectoryPhase::Scroll,
                                button_down: 0,
                                elapsed_ms: started.elapsed().as_millis() as u64,
                            },
                        );
                    }
                }
                sent += guard.release_all()?;
                Ok(NativeActionResult {
                    ok: true,
                    elapsed_ms: started.elapsed().as_millis() as u64,
                    events_sent: sent,
                    final_point: Some([target.0, target.1]),
                    human_interrupted: false,
                    focus_lost: false,
                    error: None,
                })
            }
            NativeAction::Drag {
                from_x,
                from_y,
                to_x,
                to_y,
                space,
                button,
                duration_ms,
                modifiers,
                pacing,
            } => {
                let from = resolve_point(*from_x, *from_y, *space, bounds)?;
                let to = resolve_point(*to_x, *to_y, *space, bounds)?;
                let dist = f64::from(to.0 - from.0).hypot(f64::from(to.1 - from.1));
                let dur = duration_ms.unwrap_or_else(|| smart_drag_ms(dist));
                let schedule = interpolate_drag_eased(from, to, dur, 120);
                self.execute_scheduled_stroke(
                    &schedule,
                    button.unwrap_or(WindowsPointerButton::Left),
                    modifiers,
                    pacing.unwrap_or(self.config.pacing),
                    started,
                    sink,
                )
            }
            NativeAction::Stroke {
                points,
                space,
                button,
                duration_ms,
                modifiers,
                pacing,
            } => {
                if points.len() < 2 {
                    return Err(NativeSessionError::InvalidAction(
                        "stroke requires at least 2 points".into(),
                    ));
                }
                let resolved: Vec<(i32, i32)> = points
                    .iter()
                    .map(|p| resolve_point(p[0], p[1], *space, bounds))
                    .collect::<Result<_, _>>()?;
                let total_len: f64 = resolved
                    .windows(2)
                    .map(|w| f64::from(w[1].0 - w[0].0).hypot(f64::from(w[1].1 - w[0].1)))
                    .sum();
                let dur = duration_ms.unwrap_or_else(|| smart_stroke_ms(total_len, resolved.len()));
                let schedule = interpolate_stroke_hermite(&resolved, dur, 120);
                self.execute_scheduled_stroke(
                    &schedule,
                    button.unwrap_or(WindowsPointerButton::Left),
                    modifiers,
                    pacing.unwrap_or(self.config.pacing),
                    started,
                    sink,
                )
            }
            NativeAction::Keypress { keys, duration_ms } => {
                let vks = resolve_chord_vks(keys)?;
                let mut guard = HeldInputGuard::new(Arc::clone(&self.self_escape_held));
                let mut sent = 0u32;
                let cadence = self.config.keyboard_cadence;
                for &vk in &vks {
                    self.abort_check()?;
                    let is_escape = (vk & 0xff) == VK_ESCAPE;
                    if is_escape {
                        self.self_escape_held.fetch_add(1, Ordering::AcqRel);
                    }
                    match send_key(vk, false) {
                        Ok(n) => {
                            sent += n;
                            guard.hold_key(vk);
                        }
                        Err(err) => {
                            if is_escape {
                                self.self_escape_held.fetch_sub(1, Ordering::AcqRel);
                            }
                            return Err(err);
                        }
                    }
                    if cadence.modifier_settle_ms() > 0 && vks.len() > 1 {
                        self.sleep_interruptible(Duration::from_millis(
                            cadence.modifier_settle_ms(),
                        ))?;
                    }
                }
                emit(
                    sink,
                    TrajectoryEvent {
                        x: bounds[0] + bounds[2] / 2,
                        y: bounds[1] + bounds[3] / 2,
                        phase: TrajectoryPhase::KeyPress,
                        button_down: 0,
                        elapsed_ms: started.elapsed().as_millis() as u64,
                    },
                );
                let hold = duration_ms.unwrap_or_else(|| cadence.key_hold_ms());
                if hold > 0 {
                    self.sleep_interruptible(Duration::from_millis(hold.min(10_000)))?;
                }
                sent += guard.release_all()?;
                Ok(NativeActionResult {
                    ok: true,
                    elapsed_ms: started.elapsed().as_millis() as u64,
                    events_sent: sent,
                    final_point: None,
                    human_interrupted: false,
                    focus_lost: false,
                    error: None,
                })
            }
            NativeAction::KeySequence { chords, delay_ms } => {
                let gap = delay_ms.unwrap_or_else(|| self.config.keyboard_cadence.inter_key_ms());
                let mut total_sent = 0u32;
                for (i, chord) in chords.iter().enumerate() {
                    let keys: Vec<String> = chord
                        .split('+')
                        .map(|s| s.trim().to_owned())
                        .filter(|s| !s.is_empty())
                        .collect();
                    let sub = self.execute_inner(
                        &NativeAction::Keypress {
                            keys,
                            duration_ms: None,
                        },
                        sink,
                    )?;
                    total_sent += sub.events_sent;
                    if i + 1 < chords.len() && gap > 0 {
                        self.sleep_interruptible(Duration::from_millis(gap.min(2000)))?;
                    }
                }
                Ok(NativeActionResult {
                    ok: true,
                    elapsed_ms: started.elapsed().as_millis() as u64,
                    events_sent: total_sent,
                    final_point: None,
                    human_interrupted: false,
                    focus_lost: false,
                    error: None,
                })
            }
            NativeAction::TypeText { text, cadence } => {
                let cadence = cadence.unwrap_or(self.config.keyboard_cadence);
                let mut sent = 0u32;
                let units: Vec<u16> = text.encode_utf16().collect();
                for (idx, &unit) in units.iter().enumerate() {
                    self.abort_check()?;
                    sent += send_unicode_unit(unit)?;
                    if idx + 1 < units.len() && cadence.inter_key_ms() > 0 {
                        self.sleep_interruptible(Duration::from_millis(cadence.inter_key_ms()))?;
                    }
                }
                Ok(NativeActionResult {
                    ok: true,
                    elapsed_ms: started.elapsed().as_millis() as u64,
                    events_sent: sent,
                    final_point: None,
                    human_interrupted: false,
                    focus_lost: false,
                    error: None,
                })
            }
            NativeAction::PointerDown {
                x,
                y,
                space,
                button,
                pacing,
            } => {
                let target = resolve_point(*x, *y, *space, bounds)?;
                self.check_point_unoccluded(target)?;
                let button = button.unwrap_or(WindowsPointerButton::Left);
                let pacing = pacing.unwrap_or(self.config.pacing);
                let mut sent =
                    self.fly_to(target, pacing, TrajectoryPhase::Approach, started, sink)?;
                self.abort_check()?;
                self.check_point_unoccluded(target)?;
                sent += send_mouse_button(button, true)?;
                if !self.held_buttons.contains(&button) {
                    self.held_buttons.push(button);
                }
                emit(
                    sink,
                    TrajectoryEvent {
                        x: target.0,
                        y: target.1,
                        phase: TrajectoryPhase::PressDown,
                        button_down: 1,
                        elapsed_ms: started.elapsed().as_millis() as u64,
                    },
                );
                Ok(NativeActionResult {
                    ok: true,
                    elapsed_ms: started.elapsed().as_millis() as u64,
                    events_sent: sent,
                    final_point: Some([target.0, target.1]),
                    human_interrupted: false,
                    focus_lost: false,
                    error: None,
                })
            }
            NativeAction::PointerMoveRaw { x, y, space } => {
                let target = resolve_point(*x, *y, *space, bounds)?;
                if let Err(err) = self.check_point_unoccluded(target) {
                    let _ = self.release_session_held();
                    return Err(err);
                }
                let sent = send_absolute_move_nocoalesce(target.0, target.1)?;
                let down = u8::from(!self.held_buttons.is_empty());
                emit(
                    sink,
                    TrajectoryEvent {
                        x: target.0,
                        y: target.1,
                        phase: if down != 0 {
                            TrajectoryPhase::DragMove
                        } else {
                            TrajectoryPhase::Hover
                        },
                        button_down: down,
                        elapsed_ms: started.elapsed().as_millis() as u64,
                    },
                );
                Ok(NativeActionResult {
                    ok: true,
                    elapsed_ms: started.elapsed().as_millis() as u64,
                    events_sent: sent,
                    final_point: Some([target.0, target.1]),
                    human_interrupted: false,
                    focus_lost: false,
                    error: None,
                })
            }
            NativeAction::KeyDown { key } => {
                let vks = resolve_chord_vks(std::slice::from_ref(key))?;
                let mut sent = 0u32;
                for &vk in &vks {
                    self.abort_check()?;
                    let is_escape = (vk & 0xff) == VK_ESCAPE;
                    if is_escape {
                        self.self_escape_held.fetch_add(1, Ordering::AcqRel);
                    }
                    match send_key(vk, false) {
                        Ok(n) => {
                            sent += n;
                            if !self.held_keys.contains(&vk) {
                                self.held_keys.push(vk);
                            }
                        }
                        Err(err) => {
                            if is_escape {
                                self.self_escape_held.fetch_sub(1, Ordering::AcqRel);
                            }
                            return Err(err);
                        }
                    }
                }
                emit(
                    sink,
                    TrajectoryEvent {
                        x: bounds[0] + bounds[2] / 2,
                        y: bounds[1] + bounds[3] / 2,
                        phase: TrajectoryPhase::KeyPress,
                        button_down: 0,
                        elapsed_ms: started.elapsed().as_millis() as u64,
                    },
                );
                Ok(NativeActionResult {
                    ok: true,
                    elapsed_ms: started.elapsed().as_millis() as u64,
                    events_sent: sent,
                    final_point: None,
                    human_interrupted: false,
                    focus_lost: false,
                    error: None,
                })
            }
            NativeAction::PointerUp { .. }
            | NativeAction::KeyUp { .. }
            | NativeAction::ReleaseAllHeld
            | NativeAction::Activate => unreachable!("handled above"),
        }
    }

    fn execute_scheduled_stroke(
        &mut self,
        schedule: &[crate::trajectory::ScheduledPoint],
        button: WindowsPointerButton,
        modifiers: &[String],
        pacing: PointerPacing,
        started: Instant,
        sink: &mut Option<&mut dyn FnMut(TrajectoryEvent)>,
    ) -> Result<NativeActionResult, NativeSessionError> {
        let first = schedule.first().ok_or_else(|| {
            NativeSessionError::InvalidAction("empty drag/stroke schedule".into())
        })?;
        let last = schedule.last().expect("non-empty schedule");
        self.check_point_unoccluded((first.x, first.y))?;
        self.check_point_unoccluded((last.x, last.y))?;
        let mod_vks = resolve_modifier_vks(modifiers)?;
        let mut guard = HeldInputGuard::new(Arc::clone(&self.self_escape_held));

        // 1. Critically-damped approach flight to stroke start
        let mut sent = self.fly_to(
            (first.x, first.y),
            pacing,
            TrajectoryPhase::Approach,
            started,
            sink,
        )?;
        sent += self.press_modifiers(&mod_vks, &mut guard)?;

        // 2. Press mouse button down at exact start point (re-verify occlusion after flight)
        self.abort_check()?;
        self.check_point_unoccluded((first.x, first.y))?;
        sent += send_mouse_button(button, true)?;
        guard.hold_button(button);
        emit(
            sink,
            TrajectoryEvent {
                x: first.x,
                y: first.y,
                phase: TrajectoryPhase::PressDown,
                button_down: 1,
                elapsed_ms: started.elapsed().as_millis() as u64,
            },
        );

        // Give canvas/window a brief 12 ms settle so pointer-down registers before drag delta.
        self.sleep_interruptible(Duration::from_millis(12))?;
        let stroke_origin = Instant::now();

        // 3. Emit high-res non-coalesced Hermite/eased moves at 120Hz
        for wp in schedule.iter().skip(1) {
            let target_time = stroke_origin + Duration::from_millis(wp.offset_ms);
            if !self
                .sleeper
                .sleep_until(target_time, || self.should_abort())
            {
                let _ = guard.release_all();
                return Err(self.abort_error());
            }
            self.abort_check()?;
            self.check_point_unoccluded((wp.x, wp.y))?;
            sent += send_absolute_move_nocoalesce(wp.x, wp.y)?;
            emit(
                sink,
                TrajectoryEvent {
                    x: wp.x,
                    y: wp.y,
                    phase: TrajectoryPhase::DragMove,
                    button_down: 1,
                    elapsed_ms: started.elapsed().as_millis() as u64,
                },
            );
        }

        // Brief 10 ms dwell at endpoint before release so last canvas segment commits cleanly.
        self.sleep_interruptible(Duration::from_millis(10))?;
        sent += send_mouse_button(button, false)?;
        guard.release_button(button);
        emit(
            sink,
            TrajectoryEvent {
                x: last.x,
                y: last.y,
                phase: TrajectoryPhase::ReleaseUp,
                button_down: 0,
                elapsed_ms: started.elapsed().as_millis() as u64,
            },
        );
        sent += guard.release_all()?;

        Ok(NativeActionResult {
            ok: true,
            elapsed_ms: started.elapsed().as_millis() as u64,
            events_sent: sent,
            final_point: Some([last.x, last.y]),
            human_interrupted: false,
            focus_lost: false,
            error: None,
        })
    }

    fn fly_to(
        &self,
        to: (i32, i32),
        pacing: PointerPacing,
        phase: TrajectoryPhase,
        started: Instant,
        sink: &mut Option<&mut dyn FnMut(TrajectoryEvent)>,
    ) -> Result<u32, NativeSessionError> {
        let from = cursor_position().unwrap_or(to);
        let path = sample_approach_flight(from, to, pacing, 120);
        let flight_origin = Instant::now();
        let mut sent = 0u32;
        for wp in &path {
            if wp.offset_ms > 0 {
                let deadline = flight_origin + Duration::from_millis(wp.offset_ms);
                if !self.sleeper.sleep_until(deadline, || self.should_abort()) {
                    return Err(self.abort_error());
                }
            }
            self.abort_check()?;
            sent += send_absolute_move_nocoalesce(wp.x, wp.y)?;
            emit(
                sink,
                TrajectoryEvent {
                    x: wp.x,
                    y: wp.y,
                    phase,
                    button_down: 0,
                    elapsed_ms: started.elapsed().as_millis() as u64,
                },
            );
        }
        Ok(sent)
    }

    fn press_modifiers(
        &self,
        vks: &[u16],
        guard: &mut HeldInputGuard,
    ) -> Result<u32, NativeSessionError> {
        let mut sent = 0u32;
        for &vk in vks {
            let already_down =
                (unsafe { GetAsyncKeyState(i32::from(vk & 0xff)) } as u16 & 0x8000) != 0;
            if !already_down {
                self.abort_check()?;
                sent += send_key(vk, false)?;
                guard.hold_key(vk);
            }
        }
        if sent > 0 && self.config.keyboard_cadence.modifier_settle_ms() > 0 {
            self.sleep_interruptible(Duration::from_millis(
                self.config.keyboard_cadence.modifier_settle_ms(),
            ))?;
        }
        Ok(sent)
    }

    fn check_ready_for_input(&self) -> Result<(), NativeSessionError> {
        validate_hwnd_owned(self.pid, self.hwnd)?;
        if self.human_interrupted() {
            return Err(NativeSessionError::HumanInterrupted);
        }
        let raw_hwnd = HWND(self.hwnd as usize as *mut _);
        if unsafe { IsIconic(raw_hwnd) }.as_bool()
            || !unsafe { IsWindowVisible(raw_hwnd) }.as_bool()
        {
            return Err(NativeSessionError::InvalidTarget(
                "target window is minimized or hidden".into(),
            ));
        }
        if unsafe { GetForegroundWindow() } != raw_hwnd {
            return Err(NativeSessionError::TargetNotForeground);
        }
        Ok(())
    }

    /// Fast `< 0.5 ms` Z-order check ensuring no foreign interactive window
    /// covers `point` above our target. Trusted companion overlays (GuideKit)
    /// and passive click-through system layers (NVIDIA GeForce Overlay) pass
    /// immediately without WGC/BitBlt stalls.
    fn check_point_unoccluded(&self, point: (i32, i32)) -> Result<(), NativeSessionError> {
        struct Search<'a> {
            target_hwnd: u64,
            target_pid: u32,
            point: (i32, i32),
            trusted_pids: &'a HashSet<u32>,
            trusted_hwnds: &'a HashSet<u64>,
            blocker: Option<(u32, u64)>,
        }

        unsafe extern "system" fn inspect(hwnd: HWND, lparam: LPARAM) -> BOOL {
            let s = unsafe { &mut *(lparam.0 as *mut Search<'_>) };
            let id = hwnd.0 as usize as u64;
            if id == s.target_hwnd {
                return BOOL(0); // Reached target in Z-order; clear!
            }
            if !unsafe { IsWindowVisible(hwnd) }.as_bool()
                || unsafe { IsIconic(hwnd) }.as_bool()
                || window_is_cloaked(hwnd)
            {
                return BOOL(1);
            }
            let Some([x, y, w, h]) = window_physical_bounds(hwnd) else {
                return BOOL(1);
            };
            if s.point.0 < x || s.point.0 >= x + w || s.point.1 < y || s.point.1 >= y + h {
                return BOOL(1);
            }
            let mut pid = 0u32;
            unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
            if pid == s.target_pid
                || s.trusted_pids.contains(&pid)
                || s.trusted_hwnds.contains(&id)
                || crate::visible_capture::is_trusted_buddy_overlay_pid(pid)
            {
                return BOOL(1);
            }
            let style = unsafe { GetWindowLongPtrW(hwnd, GWL_STYLE) } as u32;
            let ex = unsafe { GetWindowLongPtrW(hwnd, GWL_EXSTYLE) } as u32;
            let passive_overlay = (ex & PASS_THROUGH_FLAGS) == PASS_THROUGH_FLAGS
                || ((style & WS_DISABLED.0) != 0
                    && (ex & TOPMOST_DISABLED_PASS_THROUGH) == TOPMOST_DISABLED_PASS_THROUGH)
                || ((ex & LAYERED_CLICK_THROUGH) == LAYERED_CLICK_THROUGH && {
                    // Win32 routes pointer events straight through `WS_EX_LAYERED |
                    // WS_EX_TRANSPARENT` windows (such as click-through Tauri/Electron
                    // desktop companions or HUDs without `WS_EX_NOACTIVATE`). Confirm via
                    // kernel `WindowFromPoint` that this window does not intercept input
                    // at `s.point` before letting Z-order enumeration continue.
                    let hit = unsafe {
                        WindowFromPoint(POINT {
                            x: s.point.0,
                            y: s.point.1,
                        })
                    };
                    let hit_root = if hit.0.is_null() {
                        HWND::default()
                    } else {
                        unsafe { GetAncestor(hit, GA_ROOT) }
                    };
                    hit != hwnd && hit_root != hwnd
                });
            if passive_overlay {
                return BOOL(1);
            }
            s.blocker = Some((pid, id));
            BOOL(0)
        }

        let mut search = Search {
            target_hwnd: self.hwnd,
            target_pid: self.pid,
            point,
            trusted_pids: &self.trusted_pids,
            trusted_hwnds: &self.trusted_hwnds,
            blocker: None,
        };
        unsafe {
            let _ = EnumWindows(Some(inspect), LPARAM((&raw mut search) as isize));
        }
        if let Some((blocker_pid, blocker_hwnd)) = search.blocker {
            return Err(NativeSessionError::TargetOccluded {
                blocker_pid,
                blocker_hwnd,
            });
        }
        Ok(())
    }

    fn should_abort(&self) -> bool {
        if self.human_interrupted() {
            return true;
        }
        let raw_hwnd = HWND(self.hwnd as usize as *mut _);
        unsafe { GetForegroundWindow() != raw_hwnd }
    }

    fn abort_error(&self) -> NativeSessionError {
        if self.human_interrupted() {
            NativeSessionError::HumanInterrupted
        } else {
            NativeSessionError::TargetNotForeground
        }
    }

    fn abort_check(&self) -> Result<(), NativeSessionError> {
        if self.should_abort() {
            Err(self.abort_error())
        } else {
            Ok(())
        }
    }

    fn sleep_interruptible(&self, duration: Duration) -> Result<(), NativeSessionError> {
        let deadline = Instant::now() + duration;
        if self.sleeper.sleep_until(deadline, || self.should_abort()) {
            Ok(())
        } else {
            Err(self.abort_error())
        }
    }
    fn release_session_button(&mut self, btn: WindowsPointerButton) -> u32 {
        if let Some(pos) = self.held_buttons.iter().rposition(|&b| b == btn) {
            self.held_buttons.remove(pos);
        }
        send_mouse_button(btn, false).unwrap_or(0)
    }

    fn release_session_key(&mut self, vk: u16) -> u32 {
        let mut sent = 0u32;
        let was_held = if let Some(pos) = self.held_keys.iter().rposition(|&k| k == vk) {
            self.held_keys.remove(pos);
            true
        } else {
            false
        };
        if let Ok(n) = send_key(vk, true) {
            sent += n;
        }
        if was_held && (vk & 0xff) == VK_ESCAPE {
            self.self_escape_held.fetch_sub(1, Ordering::AcqRel);
        }
        sent
    }

    fn release_session_held(&mut self) -> u32 {
        let mut sent = 0u32;
        while let Some(btn) = self.held_buttons.pop() {
            if let Ok(n) = send_mouse_button(btn, false) {
                sent += n;
            }
        }
        while let Some(vk) = self.held_keys.pop() {
            if let Ok(n) = send_key(vk, true) {
                sent += n;
            }
            if (vk & 0xff) == VK_ESCAPE {
                self.self_escape_held.fetch_sub(1, Ordering::AcqRel);
            }
        }
        sent
    }
}

impl Drop for NativeSession {
    fn drop(&mut self) {
        let _ = self.release_session_held();
        if let Some(mut obs) = self.pointer_observer.take() {
            obs.stop();
        }
    }
}

struct HeldInputGuard {
    buttons: Vec<WindowsPointerButton>,
    keys: Vec<u16>,
    self_escape_held: Arc<AtomicUsize>,
}

impl HeldInputGuard {
    fn new(self_escape_held: Arc<AtomicUsize>) -> Self {
        Self {
            buttons: Vec::new(),
            keys: Vec::new(),
            self_escape_held,
        }
    }

    fn hold_button(&mut self, btn: WindowsPointerButton) {
        self.buttons.push(btn);
    }

    fn release_button(&mut self, btn: WindowsPointerButton) {
        if let Some(pos) = self.buttons.iter().rposition(|&b| b == btn) {
            self.buttons.remove(pos);
        }
    }

    fn hold_key(&mut self, vk: u16) {
        self.keys.push(vk);
    }

    fn release_all(&mut self) -> Result<u32, NativeSessionError> {
        let mut sent = 0u32;
        let mut first_err: Option<NativeSessionError> = None;

        while let Some(btn) = self.buttons.last().copied() {
            match send_mouse_button(btn, false) {
                Ok(n) => {
                    self.buttons.pop();
                    sent += n;
                }
                Err(err) => {
                    if first_err.is_none() {
                        first_err = Some(err);
                    }
                    break;
                }
            }
        }
        while let Some(vk) = self.keys.last().copied() {
            match send_key(vk, true) {
                Ok(n) => {
                    self.keys.pop();
                    if (vk & 0xff) == VK_ESCAPE {
                        self.self_escape_held.fetch_sub(1, Ordering::AcqRel);
                    }
                    sent += n;
                }
                Err(err) => {
                    if first_err.is_none() {
                        first_err = Some(err);
                    }
                    break;
                }
            }
        }
        match first_err {
            Some(err) => Err(err),
            None => Ok(sent),
        }
    }
}

impl Drop for HeldInputGuard {
    fn drop(&mut self) {
        let _ = self.release_all();
        // If any VK_ESCAPE key-up still failed during drop, balance ownership
        // so future physical Escape presses are never permanently masked.
        for vk in self.keys.drain(..) {
            if (vk & 0xff) == VK_ESCAPE {
                self.self_escape_held.fetch_sub(1, Ordering::AcqRel);
            }
        }
    }
}

fn emit(sink: &mut Option<&mut dyn FnMut(TrajectoryEvent)>, event: TrajectoryEvent) {
    if let Some(cb) = sink.as_deref_mut() {
        cb(event);
    }
}

/// Lock-free check for whether the physical Escape key is currently pressed.
#[must_use]
pub fn escape_pressed_now() -> bool {
    (unsafe { GetAsyncKeyState(i32::from(VK_ESCAPE)) } as u16 & 0x8000) != 0
}

fn validate_hwnd_owned(pid: u32, hwnd: u64) -> Result<(), NativeSessionError> {
    if pid == 0 || hwnd == 0 {
        return Err(NativeSessionError::InvalidTarget(
            "pid and hwnd must be non-zero".into(),
        ));
    }
    let raw = HWND(hwnd as usize as *mut _);
    if !unsafe { IsWindow(raw) }.as_bool() {
        return Err(NativeSessionError::InvalidTarget(
            "window handle no longer exists".into(),
        ));
    }
    let mut actual_pid = 0u32;
    let tid = unsafe { GetWindowThreadProcessId(raw, Some(&mut actual_pid)) };
    if tid == 0 || actual_pid != pid {
        return Err(NativeSessionError::InvalidTarget(format!(
            "window {hwnd} belongs to pid {actual_pid}, expected {pid}"
        )));
    }
    let root = unsafe { GetAncestor(raw, GA_ROOT) };
    if !root.0.is_null() && root != raw {
        return Err(NativeSessionError::InvalidTarget(
            "window handle must be a top-level root HWND".into(),
        ));
    }
    Ok(())
}

fn crop_bgra_to_bounds(
    bgra: &[u8],
    src_width: u32,
    src_height: u32,
    src_bounds: [i32; 4],
    dst_bounds: [i32; 4],
) -> Option<(Vec<u8>, u32, u32, [i32; 4])> {
    if src_width == 0 || src_height == 0 {
        return None;
    }
    let expected_len = (src_width as usize)
        .checked_mul(src_height as usize)?
        .checked_mul(4)?;
    if bgra.len() < expected_len {
        return None;
    }

    let [sx, sy, sw, sh] = src_bounds;
    let [dx, dy, dw, dh] = dst_bounds;
    if sw <= 0 || sh <= 0 || dw <= 0 || dh <= 0 {
        return None;
    }

    let left = i64::from(sx).max(i64::from(dx));
    let top = i64::from(sy).max(i64::from(dy));
    let right = (i64::from(sx) + i64::from(sw)).min(i64::from(dx) + i64::from(dw));
    let bottom = (i64::from(sy) + i64::from(sh)).min(i64::from(dy) + i64::from(dh));
    if right <= left || bottom <= top {
        return None;
    }

    let offset_x = (left - i64::from(sx)) as usize;
    let offset_y = (top - i64::from(sy)) as usize;
    let crop_w = (right - left) as usize;
    let crop_h = (bottom - top) as usize;
    if offset_x.checked_add(crop_w)? > src_width as usize
        || offset_y.checked_add(crop_h)? > src_height as usize
    {
        return None;
    }

    let src_stride = src_width as usize * 4;
    let dst_stride = crop_w * 4;
    let mut out = vec![0u8; dst_stride * crop_h];
    for row in 0..crop_h {
        let src_start = (offset_y + row) * src_stride + offset_x * 4;
        let dst_start = row * dst_stride;
        out[dst_start..dst_start + dst_stride]
            .copy_from_slice(&bgra[src_start..src_start + dst_stride]);
    }

    Some((
        out,
        crop_w as u32,
        crop_h as u32,
        [left as i32, top as i32, crop_w as i32, crop_h as i32],
    ))
}

fn resolve_point(
    x: i32,
    y: i32,
    space: CoordinateSpace,
    bounds: [i32; 4],
) -> Result<(i32, i32), NativeSessionError> {
    let [bx, by, bw, bh] = bounds;
    if bw <= 0 || bh <= 0 {
        return Err(NativeSessionError::InvalidTarget(
            "window bounds are empty".into(),
        ));
    }
    let (px, py) = match space {
        CoordinateSpace::Window => (
            bx.checked_add(x).ok_or_else(|| {
                NativeSessionError::InvalidAction("window X coordinate overflow".into())
            })?,
            by.checked_add(y).ok_or_else(|| {
                NativeSessionError::InvalidAction("window Y coordinate overflow".into())
            })?,
        ),
        CoordinateSpace::Normalized1000 => {
            if !(0..=999).contains(&x) || !(0..=999).contains(&y) {
                return Err(NativeSessionError::InvalidAction(format!(
                    "normalized coordinate ({x}, {y}) is outside [0, 999]"
                )));
            }
            let dx = ((i64::from(x) * i64::from(bw) + 500) / 1000).min(i64::from(bw - 1));
            let dy = ((i64::from(y) * i64::from(bh) + 500) / 1000).min(i64::from(bh - 1));
            (bx + dx as i32, by + dy as i32)
        }
        CoordinateSpace::Screen => (x, y),
    };
    let right = i64::from(bx) + i64::from(bw);
    let bottom = i64::from(by) + i64::from(bh);
    let inside = i64::from(px) >= i64::from(bx)
        && i64::from(px) < right
        && i64::from(py) >= i64::from(by)
        && i64::from(py) < bottom;
    if !inside {
        return Err(NativeSessionError::InvalidAction(format!(
            "resolved point ({px}, {py}) lies outside target window bounds [{bx}, {by}, {bw}, {bh}]"
        )));
    }
    Ok((px, py))
}

fn smart_drag_ms(dist_px: f64) -> u64 {
    ((180.0 + dist_px * 0.45).round() as u64).clamp(180, 650)
}

fn smart_stroke_ms(total_len_px: f64, ctrl_pts: usize) -> u64 {
    let base = 240.0 + total_len_px * 0.50 + (ctrl_pts.saturating_sub(2) as f64) * 18.0;
    (base.round() as u64).clamp(240, 900)
}

fn resolve_modifier_vks(names: &[String]) -> Result<Vec<u16>, NativeSessionError> {
    let mut out = Vec::with_capacity(names.len());
    for name in names {
        let vk = modifier_virtual_key(name).ok_or_else(|| {
            NativeSessionError::InvalidAction(format!("unknown modifier key `{name}`"))
        })?;
        if !out.contains(&vk) {
            out.push(vk);
        }
    }
    Ok(out)
}

fn resolve_chord_vks(keys: &[String]) -> Result<Vec<u16>, NativeSessionError> {
    if keys.is_empty() {
        return Err(NativeSessionError::InvalidAction(
            "keypress requires at least one key".into(),
        ));
    }
    let mut out = Vec::with_capacity(keys.len());
    for key in keys {
        let vk = modifier_virtual_key(key)
            .or_else(|| virtual_key(key).ok())
            .ok_or_else(|| NativeSessionError::InvalidAction(format!("unknown key `{key}`")))?;
        out.push(vk);
    }
    Ok(out)
}

fn send_absolute_move_nocoalesce(x: i32, y: i32) -> Result<u32, NativeSessionError> {
    let vx = unsafe { GetSystemMetrics(SM_XVIRTUALSCREEN) };
    let vy = unsafe { GetSystemMetrics(SM_YVIRTUALSCREEN) };
    let vw = unsafe { GetSystemMetrics(SM_CXVIRTUALSCREEN) }.max(1);
    let vh = unsafe { GetSystemMetrics(SM_CYVIRTUALSCREEN) }.max(1);
    let nx = (((i64::from(x - vx) * 65535) + i64::from(vw / 2))
        / i64::from(vw.saturating_sub(1).max(1)))
    .clamp(0, 65535) as i32;
    let ny = (((i64::from(y - vy) * 65535) + i64::from(vh / 2))
        / i64::from(vh.saturating_sub(1).max(1)))
    .clamp(0, 65535) as i32;
    let input = INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dx: nx,
                dy: ny,
                mouseData: 0,
                dwFlags: MOUSEEVENTF_MOVE
                    | MOUSEEVENTF_ABSOLUTE
                    | MOUSEEVENTF_VIRTUALDESK
                    | MOUSEEVENTF_MOVE_NOCOALESCE,
                time: 0,
                dwExtraInfo: controller_pointer_provenance_tag(),
            },
        },
    };
    send_inputs(&[input])
}

fn send_mouse_button(button: WindowsPointerButton, down: bool) -> Result<u32, NativeSessionError> {
    let flags = match (button, down) {
        (WindowsPointerButton::Left, true) => MOUSEEVENTF_LEFTDOWN,
        (WindowsPointerButton::Left, false) => MOUSEEVENTF_LEFTUP,
        (WindowsPointerButton::Right, true) => MOUSEEVENTF_RIGHTDOWN,
        (WindowsPointerButton::Right, false) => MOUSEEVENTF_RIGHTUP,
        (WindowsPointerButton::Middle, true) => MOUSEEVENTF_MIDDLEDOWN,
        (WindowsPointerButton::Middle, false) => MOUSEEVENTF_MIDDLEUP,
    };
    let input = INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dx: 0,
                dy: 0,
                mouseData: 0,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: controller_pointer_provenance_tag(),
            },
        },
    };
    send_inputs(&[input])
}

fn send_mouse_wheel(delta: i32, horizontal: bool) -> Result<u32, NativeSessionError> {
    let input = INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dx: 0,
                dy: 0,
                mouseData: delta as u32,
                dwFlags: if horizontal {
                    MOUSEEVENTF_HWHEEL
                } else {
                    MOUSEEVENTF_WHEEL
                },
                time: 0,
                dwExtraInfo: controller_pointer_provenance_tag(),
            },
        },
    };
    send_inputs(&[input])
}

fn send_key(vk: u16, up: bool) -> Result<u32, NativeSessionError> {
    let input = keyboard_input(vk, up);
    send_inputs(&[input])
}

fn send_unicode_unit(unit: u16) -> Result<u32, NativeSessionError> {
    let down = INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: 0,
                wScan: unit,
                dwFlags: KEYEVENTF_UNICODE,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    };
    let up = INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: 0,
                wScan: unit,
                dwFlags: KEYEVENTF_UNICODE | KEYEVENTF_KEYUP,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    };
    send_inputs(&[down, up])
}

fn send_inputs(inputs: &[INPUT]) -> Result<u32, NativeSessionError> {
    let count = u32::try_from(inputs.len()).unwrap_or(u32::MAX);
    let inserted =
        unsafe { SendInput(count, inputs.as_ptr(), std::mem::size_of::<INPUT>() as i32) };
    if inserted == count {
        Ok(inserted)
    } else {
        Err(NativeSessionError::InputFailed(format!(
            "SendInput inserted {inserted}/{count}: {}",
            std::io::Error::last_os_error()
        )))
    }
}

#[cfg(test)]
mod tests;
