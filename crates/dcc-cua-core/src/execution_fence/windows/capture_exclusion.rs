use std::fs::{File, OpenOptions};
use std::os::windows::fs::OpenOptionsExt;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM};
use windows::Win32::System::Threading::{CreateEventW, OpenEventW, SYNCHRONIZATION_SYNCHRONIZE};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetClassNameW, GetWindowThreadProcessId, IsWindow, IsWindowVisible, SW_HIDE,
    SW_SHOWNOACTIVATE, ShowWindowAsync,
};
use windows::core::{BOOL, w};

use super::cursor_registration::{OwnedCursorWindow, registered_window};
use crate::execution_fence::FenceError;

pub(super) const CAPTURE_EXCLUSION_TIMEOUT: Duration = Duration::from_secs(1);
/// `PlatformFence::start` holds the cross-process gate while it waits up to
/// `FENCE_START_TIMEOUT` for the fence thread to become ready. A competing
/// session that only waits `CAPTURE_EXCLUSION_TIMEOUT` for that same gate
/// fails with `overlay_exclusion_unavailable` during a legitimate startup.
/// The acquisition budget must therefore cover the maximum hold window.
pub(super) const CROSS_PROCESS_GATE_ACQUIRE_TIMEOUT: Duration =
    super::FENCE_START_TIMEOUT.saturating_add(Duration::from_secs(2));

// Ordinary captures retain their per-stage timeouts. A publication shares
// one absolute limit across gate contention, registration and cursor ACK.
pub(super) fn stage_deadline(timeout: Duration, limit: Option<Instant>) -> Instant {
    let deadline = Instant::now() + timeout;
    limit.map_or(deadline, |end| end.min(deadline))
}

pub(super) fn check_publication_deadline(limit: Option<Instant>) -> Result<(), FenceError> {
    if limit.is_some_and(|end| Instant::now() >= end) {
        return Err(FenceError::CaptureExclusion(
            "capture exclusion exceeded the native publication or frame deadline".into(),
        ));
    }
    Ok(())
}

pub(super) fn wait_for_retry(deadline: Instant) {
    let remaining = deadline.saturating_duration_since(Instant::now());
    thread::sleep(remaining.min(Duration::from_millis(1)));
}

/// The gate file is opened with `share_mode(0)`, so a live holder surfaces as
/// a sharing/lock violation. That is the only open failure waiting can
/// resolve; permanent failures (for example access denied) must fail fast
/// instead of consuming the whole acquisition budget.
pub(super) fn is_retryable_gate_open_error(error: &std::io::Error) -> bool {
    matches!(error.raw_os_error(), Some(32 | 33)) // ERROR_SHARING_VIOLATION / ERROR_LOCK_VIOLATION
        || error.kind() == std::io::ErrorKind::WouldBlock
}

const CAPTURE_REQUEST_NAME: windows::core::PCWSTR =
    w!("Local\\DccCuaControlBannerCaptureExclusionV1");
const CURSOR_CLASS_NAME: &str = "Cua.AgentCursorOverlay";
const CROSS_PROCESS_GATE_FILE: &str = "dcc-cua-control-banner-capture-v1.lock";
const CURSOR_WATCH_ACTIVE_INTERVAL: Duration = Duration::from_millis(10);
const CURSOR_WATCH_IDLE_INTERVAL: Duration = Duration::from_millis(100);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DccCuaOverlayKind {
    AgentCursor,
}

pub(crate) fn dcc_cua_overlay_kind(class_name: &str) -> Option<DccCuaOverlayKind> {
    match class_name {
        CURSOR_CLASS_NAME => Some(DccCuaOverlayKind::AgentCursor),
        _ => None,
    }
}

/// A crash-safe, cross-process lease serializing cursor capture exclusion with
/// exact-window capture.
pub(super) struct CrossProcessGate {
    _file: File,
}

impl CrossProcessGate {
    pub(super) fn try_acquire() -> std::io::Result<Self> {
        let lock_path = std::env::temp_dir().join(CROSS_PROCESS_GATE_FILE);
        OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .share_mode(0)
            .open(lock_path)
            .map(|file| Self { _file: file })
    }

    pub(super) fn acquire() -> Result<Self, FenceError> {
        let lock_path = std::env::temp_dir().join(CROSS_PROCESS_GATE_FILE);
        let deadline = Instant::now() + CROSS_PROCESS_GATE_ACQUIRE_TIMEOUT;
        loop {
            match OpenOptions::new()
                .read(true)
                .write(true)
                .create(true)
                .truncate(false)
                .share_mode(0)
                .open(&lock_path)
            {
                Ok(file) => return Ok(Self { _file: file }),
                Err(error) if is_retryable_gate_open_error(&error) && Instant::now() < deadline => {
                    thread::sleep(Duration::from_millis(1));
                }
                Err(error) => {
                    let kind = error.kind();
                    return Err(FenceError::CaptureExclusion(format!(
                        "unable to acquire cross-process DCC-CUA cursor capture exclusion ({kind:?})"
                    )));
                }
            }
        }
    }
}

struct CrossProcessCaptureRequest(usize);

impl CrossProcessCaptureRequest {
    fn begin() -> Result<Self, FenceError> {
        let event =
            unsafe { CreateEventW(None, true, false, CAPTURE_REQUEST_NAME) }.map_err(|error| {
                FenceError::Backend(format!(
                    "create cross-process capture exclusion request: {error}"
                ))
            })?;
        Ok(Self(event.0 as usize))
    }
}

impl Drop for CrossProcessCaptureRequest {
    fn drop(&mut self) {
        let _ = unsafe { CloseHandle(windows::Win32::Foundation::HANDLE(self.0 as *mut _)) };
    }
}

fn cross_process_capture_requested() -> bool {
    let Ok(event) =
        (unsafe { OpenEventW(SYNCHRONIZATION_SYNCHRONIZE, false, CAPTURE_REQUEST_NAME) })
    else {
        return false;
    };
    let _ = unsafe { CloseHandle(event) };
    true
}

struct VisibleOverlayEnumeration {
    visible_overlay_found: bool,
    failed: bool,
    hidden_cursor_windows: *mut Vec<OwnedCursorWindow>,
}

struct OwnedCursorEnumeration {
    hidden_cursor_windows: *mut Vec<OwnedCursorWindow>,
    failed: bool,
}

unsafe extern "system" fn hide_registered_cursor(window: HWND, context: LPARAM) -> BOOL {
    if !unsafe { IsWindowVisible(window) }.as_bool() {
        return BOOL(1);
    }
    let Some(owned) = registered_window(window) else {
        return BOOL(1);
    };
    let enumeration = unsafe { &mut *(context.0 as *mut OwnedCursorEnumeration) };
    let hidden_cursor_windows = unsafe { &mut *enumeration.hidden_cursor_windows };
    if !hidden_cursor_windows.contains(&owned) {
        hidden_cursor_windows.push(owned);
    }
    let requested = unsafe { ShowWindowAsync(window, SW_HIDE) }.as_bool();
    enumeration.failed |= !requested || unsafe { IsWindowVisible(window) }.as_bool();
    BOOL(1)
}

fn hide_registered_cursors(hidden_cursor_windows: &mut Vec<OwnedCursorWindow>) -> bool {
    let mut enumeration = OwnedCursorEnumeration {
        hidden_cursor_windows,
        failed: false,
    };
    let result = unsafe {
        EnumWindows(
            Some(hide_registered_cursor),
            LPARAM(&mut enumeration as *mut OwnedCursorEnumeration as isize),
        )
    };
    result.is_ok() && !enumeration.failed
}

fn synchronize_registered_cursors(requested: bool, cursors: &mut CursorSuppression) {
    let state = state();
    let mut pending_restores = state
        .cursor_gate
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    if requested || state.input_cursor_requested.load(Ordering::Acquire) {
        if cursor_restores_acknowledged(&mut pending_restores.pending) {
            let _ = hide_registered_cursors(&mut cursors.0);
        }
    } else {
        restore_cursors_locked(&mut cursors.0, &mut pending_restores);
    }
}

/// Keep process-local cursor ownership responsive to a peer Host's capture
/// request even while no execution fence is running. Foreign windows are
/// observed but never hidden by this worker.
pub(crate) fn ensure_cursor_watcher() {
    static WATCHER: OnceLock<bool> = OnceLock::new();
    WATCHER.get_or_init(|| {
        thread::Builder::new()
            .name("dcc-cua-cursor-capture-exclusion".into())
            .spawn(|| {
                loop {
                    let requested = {
                        let mut cursors = state()
                            .watcher_cursors
                            .lock()
                            .unwrap_or_else(|error| error.into_inner());
                        let requested = cross_process_capture_requested();
                        synchronize_registered_cursors(requested, &mut cursors);
                        requested
                    };
                    thread::sleep(
                        if requested || state().input_cursor_requested.load(Ordering::Acquire) {
                            CURSOR_WATCH_ACTIVE_INTERVAL
                        } else {
                            CURSOR_WATCH_IDLE_INTERVAL
                        },
                    );
                }
            })
            .is_ok()
    });
}

unsafe extern "system" fn find_visible_overlay(window: HWND, context: LPARAM) -> BOOL {
    let enumeration = unsafe { &mut *(context.0 as *mut VisibleOverlayEnumeration) };
    let mut class_name = [0_u16; 128];
    let length = unsafe { GetClassNameW(window, &mut class_name) };
    if length == 0 {
        enumeration.failed = true;
        return BOOL(0);
    }
    let class_name = String::from_utf16_lossy(&class_name[..length as usize]);
    if unsafe { IsWindowVisible(window) }.as_bool()
        && dcc_cua_overlay_kind(&class_name) == Some(DccCuaOverlayKind::AgentCursor)
    {
        let Some(owned) = registered_window(window) else {
            enumeration.visible_overlay_found = true;
            return BOOL(1);
        };
        let hidden_cursor_windows = unsafe { &mut *enumeration.hidden_cursor_windows };
        if !hidden_cursor_windows.contains(&owned) {
            hidden_cursor_windows.push(owned);
        }
        let _ = unsafe { ShowWindowAsync(window, SW_HIDE) };
        if unsafe { IsWindowVisible(window) }.as_bool() {
            enumeration.visible_overlay_found = true;
        }
    }
    BOOL(1)
}

fn hide_cursor_overlays_and_confirm_all_hidden(
    hidden_cursor_windows: &mut Vec<OwnedCursorWindow>,
) -> bool {
    let mut pending_restores = state()
        .cursor_gate
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    if !cursor_restores_acknowledged(&mut pending_restores.pending) {
        return false;
    }
    let mut enumeration = VisibleOverlayEnumeration {
        visible_overlay_found: false,
        failed: false,
        hidden_cursor_windows,
    };
    let result = unsafe {
        EnumWindows(
            Some(find_visible_overlay),
            LPARAM(&mut enumeration as *mut VisibleOverlayEnumeration as isize),
        )
    };
    !enumeration.failed && !enumeration.visible_overlay_found && result.is_ok()
}

struct CursorRestores {
    pending: Vec<OwnedCursorWindow>,
    deferred: Vec<OwnedCursorWindow>,
}

pub(super) struct CaptureExclusionState {
    registration_gate: AtomicBool,
    registered: AtomicUsize,
    suppressed: AtomicBool,
    input_cursor_requested: AtomicBool,
    watcher_cursors: std::sync::Mutex<CursorSuppression>,
    cursor_gate: std::sync::Mutex<CursorRestores>,
    requested: AtomicU64,
    acknowledged: AtomicUsize,
}

impl CaptureExclusionState {
    const fn new() -> Self {
        Self {
            registration_gate: AtomicBool::new(false),
            registered: AtomicUsize::new(0),
            suppressed: AtomicBool::new(false),
            input_cursor_requested: AtomicBool::new(false),
            watcher_cursors: std::sync::Mutex::new(CursorSuppression(Vec::new())),
            cursor_gate: std::sync::Mutex::new(CursorRestores {
                pending: Vec::new(),
                deferred: Vec::new(),
            }),
            requested: AtomicU64::new(0),
            acknowledged: AtomicUsize::new(0),
        }
    }
}

pub(super) fn state() -> &'static CaptureExclusionState {
    static STATE: OnceLock<CaptureExclusionState> = OnceLock::new();
    STATE.get_or_init(CaptureExclusionState::new)
}

pub(super) struct Registration(&'static CaptureExclusionState);

impl Registration {
    pub(super) fn begin(state: &'static CaptureExclusionState) -> Self {
        state.registered.fetch_add(1, Ordering::AcqRel);
        Self(state)
    }
}

impl Drop for Registration {
    fn drop(&mut self) {
        self.0.registered.fetch_sub(1, Ordering::AcqRel);
    }
}

pub(super) struct RegistrationGate(&'static CaptureExclusionState);

impl RegistrationGate {
    pub(super) fn acquire() -> Result<Self, FenceError> {
        Self::acquire_until(None)
    }

    fn acquire_until(limit: Option<Instant>) -> Result<Self, FenceError> {
        let state = state();
        let deadline = stage_deadline(CAPTURE_EXCLUSION_TIMEOUT, limit);
        loop {
            check_publication_deadline(limit)?;
            if state
                .registration_gate
                .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
                .is_ok()
            {
                return Ok(Self(state));
            }
            if Instant::now() >= deadline {
                return Err(FenceError::CaptureExclusion(
                    "timed out while serializing capture exclusion".into(),
                ));
            }
            wait_for_retry(deadline);
        }
    }
}

impl Drop for RegistrationGate {
    fn drop(&mut self) {
        self.0.registration_gate.store(false, Ordering::Release);
    }
}

pub(crate) struct Guard {
    state: &'static CaptureExclusionState,
    hidden_cursor_windows: Vec<OwnedCursorWindow>,
    _registration_gate: RegistrationGate,
    _cross_process_request: CrossProcessCaptureRequest,
    _cross_process_gate: CrossProcessGate,
}

impl Drop for Guard {
    fn drop(&mut self) {
        self.state.suppressed.store(false, Ordering::Release);
        restore_cursors(&mut self.hidden_cursor_windows);
    }
}

pub(super) fn begin_with_gate(
    active: &AtomicBool,
    cross_process_gate: CrossProcessGate,
    limit: Option<Instant>,
) -> Result<Guard, FenceError> {
    let state = state();
    let registration_gate = RegistrationGate::acquire_until(limit)?;
    check_publication_deadline(limit)?;
    let cross_process_request = CrossProcessCaptureRequest::begin()?;
    check_publication_deadline(limit)?;
    let mut guard = Guard {
        state,
        hidden_cursor_windows: Vec::new(),
        _registration_gate: registration_gate,
        _cross_process_request: cross_process_request,
        _cross_process_gate: cross_process_gate,
    };
    state.requested.fetch_add(1, Ordering::AcqRel);
    state.acknowledged.store(0, Ordering::Release);
    state.suppressed.store(true, Ordering::Release);
    let deadline = stage_deadline(CAPTURE_EXCLUSION_TIMEOUT, limit);
    loop {
        check_publication_deadline(limit)?;
        let registered = state.registered.load(Ordering::Acquire);
        let acknowledged = state.acknowledged.load(Ordering::Acquire);
        if acknowledged >= registered
            && hide_cursor_overlays_and_confirm_all_hidden(&mut guard.hidden_cursor_windows)
        {
            check_publication_deadline(limit)?;
            break;
        }
        if !active.load(Ordering::Acquire) {
            return Err(FenceError::CaptureExclusion(
                "execution fence stopped before DCC-CUA cursor capture exclusion".into(),
            ));
        }
        if Instant::now() >= deadline {
            check_publication_deadline(limit)?;
            let mut visible: Vec<(DccCuaOverlayKind, u32, usize)> = Vec::new();
            let _ = unsafe {
                EnumWindows(
                    Some(visible_overlay_owner),
                    LPARAM(std::ptr::from_mut(&mut visible) as isize),
                )
            };
            return Err(FenceError::CaptureExclusion(format!(
                "timed out while excluding DCC-CUA cursors from exact-window capture (fences {acknowledged}/{registered}, visible cursors {visible:?})",
            )));
        }
        wait_for_retry(deadline);
    }
    Ok(guard)
}

unsafe extern "system" fn visible_overlay_owner(window: HWND, context: LPARAM) -> BOOL {
    let visible = unsafe { &mut *(context.0 as *mut Vec<(DccCuaOverlayKind, u32, usize)>) };
    if visible.len() < 8 && unsafe { IsWindowVisible(window) }.as_bool() {
        let mut class = [0_u16; 128];
        let len = unsafe { GetClassNameW(window, &mut class) };
        if let Some(kind) = dcc_cua_overlay_kind(&String::from_utf16_lossy(&class[..len as usize]))
        {
            let mut pid = 0;
            unsafe { GetWindowThreadProcessId(window, Some(&mut pid)) };
            visible.push((kind, pid, window.0 as usize));
        }
    }
    BOOL(1)
}

unsafe extern "system" fn check_hidden_overlay(window: HWND, context: LPARAM) -> BOOL {
    let confirmed = unsafe { &mut *(context.0 as *mut bool) };
    if !unsafe { IsWindowVisible(window) }.as_bool() {
        return BOOL(1);
    }
    let mut class = [0_u16; 128];
    let length = unsafe { GetClassNameW(window, &mut class) };
    if length == 0
        || dcc_cua_overlay_kind(&String::from_utf16_lossy(&class[..length as usize])).is_some()
    {
        *confirmed = false;
        return BOOL(0);
    }
    BOOL(1)
}

pub(super) fn confirm_overlays_hidden() -> Result<(), FenceError> {
    let mut confirmed = true;
    let result = unsafe {
        EnumWindows(
            Some(check_hidden_overlay),
            LPARAM(&raw mut confirmed as isize),
        )
    };
    if result.is_ok() && confirmed {
        return Ok(());
    }
    Err(FenceError::CaptureExclusion(
        "an agent cursor overlay remains visible during owned input capture".into(),
    ))
}

pub(crate) struct InputCursorGuard {
    state: &'static CaptureExclusionState,
    cursors: CursorSuppression,
    _registration_gate: RegistrationGate,
    _cross_process_gate: CrossProcessGate,
}

impl Drop for InputCursorGuard {
    fn drop(&mut self) {
        let mut pending_restores = self
            .state
            .cursor_gate
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        self.state
            .input_cursor_requested
            .store(false, Ordering::Release);
        restore_cursors_locked(&mut self.cursors.0, &mut pending_restores);
    }
}

pub(super) fn begin_input_cursor(active: &AtomicBool) -> Result<InputCursorGuard, FenceError> {
    let cross_process_gate = CrossProcessGate::acquire()?;
    let registration_gate = RegistrationGate::acquire()?;
    let state = state();
    let mut guard = InputCursorGuard {
        state,
        cursors: CursorSuppression::default(),
        _registration_gate: registration_gate,
        _cross_process_gate: cross_process_gate,
    };
    let deadline = Instant::now() + CAPTURE_EXCLUSION_TIMEOUT;
    loop {
        let hidden = {
            let mut pending_restores = state
                .cursor_gate
                .lock()
                .unwrap_or_else(|error| error.into_inner());
            state.input_cursor_requested.store(true, Ordering::Release);
            active.load(Ordering::Acquire)
                && cursor_restores_acknowledged(&mut pending_restores.pending)
                && hide_registered_cursors(&mut guard.cursors.0)
                && active.load(Ordering::Acquire)
        };
        if hidden && Instant::now() < deadline {
            break;
        }
        if !active.load(Ordering::Acquire) || Instant::now() >= deadline {
            return Err(FenceError::CaptureExclusion(
                "registered cursor input exclusion was not acknowledged".into(),
            ));
        }
        thread::sleep(Duration::from_millis(1));
    }
    Ok(guard)
}

pub(super) fn hide_and_acknowledge(
    state: &CaptureExclusionState,
    acknowledged_request: &mut u64,
    cursors: &mut CursorSuppression,
) -> bool {
    if !state.suppressed.load(Ordering::Acquire) && !cross_process_capture_requested() {
        synchronize_registered_cursors(false, cursors);
        return false;
    }
    let requested = state.requested.load(Ordering::Acquire);
    let cursors_hidden = hide_cursor_overlays_and_confirm_all_hidden(&mut cursors.0);
    if cursors_hidden && *acknowledged_request != requested {
        state.acknowledged.fetch_add(1, Ordering::AcqRel);
        *acknowledged_request = requested;
    }
    true
}

fn restore_cursors(windows: &mut Vec<OwnedCursorWindow>) {
    let mut pending_restores = state()
        .cursor_gate
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    restore_cursors_locked(windows, &mut pending_restores);
}

/// Wait until every owned asynchronous cursor restore has a visible native ACK.
/// This is the settlement boundary for a successful session cleanup receipt.
pub(crate) fn wait_for_cursor_restorations(timeout: Duration) -> Result<(), FenceError> {
    let deadline = Instant::now() + timeout;
    loop {
        let settled = {
            // The watcher may still own hidden cursors which it has not handed
            // to the restore queues. Drain that ownership under the same lock
            // used by its worker before treating empty queues as completion.
            // Respect another process's live capture request throughout.
            let mut cursors = state()
                .watcher_cursors
                .lock()
                .unwrap_or_else(|error| error.into_inner());
            synchronize_registered_cursors(cross_process_capture_requested(), &mut cursors);
            let mut restores = state()
                .cursor_gate
                .lock()
                .unwrap_or_else(|error| error.into_inner());
            restore_cursors_locked(&mut Vec::new(), &mut restores);
            cursors.0.is_empty() && restores.pending.is_empty() && restores.deferred.is_empty()
        };
        if settled {
            return Ok(());
        }
        if Instant::now() >= deadline {
            return Err(FenceError::CaptureExclusion(
                "owned cursor restoration was not acknowledged before cleanup".into(),
            ));
        }
        thread::sleep(Duration::from_millis(1));
    }
}

fn cursor_restores_acknowledged(pending_restores: &mut Vec<OwnedCursorWindow>) -> bool {
    pending_restores.retain(|owned| {
        let window = HWND(owned.raw as *mut _);
        if !unsafe { IsWindow(Some(window)) }.as_bool() {
            return false;
        }
        match registered_window(window) {
            Some(current) if current != *owned => false,
            Some(_) => !unsafe { IsWindowVisible(window) }.as_bool(),
            None => true,
        }
    });
    pending_restores.is_empty()
}

fn restore_cursors_locked(windows: &mut Vec<OwnedCursorWindow>, restores: &mut CursorRestores) {
    cursor_restores_acknowledged(&mut restores.pending);
    for owned in windows.drain(..) {
        if !restores.deferred.contains(&owned) {
            restores.deferred.push(owned);
        }
    }
    if state().input_cursor_requested.load(Ordering::Acquire) {
        return;
    }
    for owned in std::mem::take(&mut restores.deferred) {
        let window = HWND(owned.raw as *mut _);
        if !unsafe { IsWindow(Some(window)) }.as_bool() {
            continue;
        }
        match registered_window(window) {
            Some(current) if current == owned => {
                if !unsafe { IsWindowVisible(window) }.as_bool()
                    && !restores.pending.contains(&owned)
                {
                    if unsafe { ShowWindowAsync(window, SW_SHOWNOACTIVATE) }.as_bool() {
                        restores.pending.push(owned);
                    } else if !restores.deferred.contains(&owned) {
                        restores.deferred.push(owned);
                    }
                }
            }
            Some(_) => {}
            None => restores.deferred.push(owned),
        }
    }
}

#[derive(Default)]
pub(super) struct CursorSuppression(Vec<OwnedCursorWindow>);

impl Drop for CursorSuppression {
    fn drop(&mut self) {
        restore_cursors(&mut self.0);
    }
}

#[cfg(test)]
mod tests;
