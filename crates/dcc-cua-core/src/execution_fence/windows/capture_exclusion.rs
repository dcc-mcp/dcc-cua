use std::fs::{File, OpenOptions};
use std::os::windows::fs::OpenOptionsExt;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard, OnceLock};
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

/// Sub-15ms thread-local waitable timer for short capture-exclusion retry sleeps
/// without altering the global Windows system timer period (`timeBeginPeriod`).
fn sleep_short_retry(duration: Duration) {
    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
    use windows_sys::Win32::System::Threading::{
        CREATE_WAITABLE_TIMER_HIGH_RESOLUTION, CreateWaitableTimerExW, INFINITE, SetWaitableTimer,
        WaitForSingleObject,
    };
    const TIMER_MODIFY_STATE_AND_SYNCHRONIZE: u32 = 0x0010_0002;

    struct ThreadRetryTimer(HANDLE);
    impl Drop for ThreadRetryTimer {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe { CloseHandle(self.0) };
            }
        }
    }
    thread_local! {
        static RETRY_TIMER: ThreadRetryTimer = ThreadRetryTimer(unsafe {
            CreateWaitableTimerExW(
                std::ptr::null(),
                std::ptr::null(),
                CREATE_WAITABLE_TIMER_HIGH_RESOLUTION,
                TIMER_MODIFY_STATE_AND_SYNCHRONIZE,
            )
        });
    }

    if duration.is_zero() {
        return;
    }
    let ticks_100ns = (duration.as_nanos() / 100).max(1).min(i64::MAX as u128) as i64;
    let due_time = -ticks_100ns;
    let slept = RETRY_TIMER.with(|timer| {
        if timer.0.is_null() {
            return false;
        }
        let armed =
            unsafe { SetWaitableTimer(timer.0, &due_time, 0, None, std::ptr::null(), 0) != 0 };
        armed && unsafe { WaitForSingleObject(timer.0, INFINITE) } == 0
    });
    if !slept {
        thread::sleep(duration);
    }
}

pub(super) fn wait_for_retry(deadline: Instant) {
    let remaining = deadline.saturating_duration_since(Instant::now());
    sleep_short_retry(remaining.min(Duration::from_millis(1)));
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
// For this ASCII class the byte and UTF-16 lengths agree. Leave space for
// one extra code unit and the NUL so a truncated longer name cannot match.
const _: () = assert!(CURSOR_CLASS_NAME.is_ascii());
const CURSOR_CLASS_BUFFER_LEN: usize = CURSOR_CLASS_NAME.len() + 2;
const CROSS_PROCESS_GATE_FILE: &str = "dcc-cua-control-banner-capture-v1.lock";
const CURSOR_WATCH_ACTIVE_INTERVAL: Duration = Duration::from_millis(10);
const CURSOR_WATCH_IDLE_INTERVAL: Duration = Duration::from_millis(100);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DccCuaOverlayKind {
    AgentCursor,
}

fn dcc_cua_overlay_kind(class_name: &[u16]) -> Option<DccCuaOverlayKind> {
    (class_name.len() == CURSOR_CLASS_NAME.len()
        && class_name
            .iter()
            .copied()
            .eq(CURSOR_CLASS_NAME.bytes().map(u16::from)))
    .then_some(DccCuaOverlayKind::AgentCursor)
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
                    sleep_short_retry(Duration::from_millis(1));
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

// Only this process can suppress its registered cursor. Leave the full
// desktop traversal to the capture owner's independent final proof.
fn hide_registered_cursors(hidden: &mut Vec<OwnedCursorWindow>) -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::FindWindowExW;
    let mut previous = std::ptr::null_mut();
    let mut settled = true;
    for _ in 0..256 {
        let raw = unsafe {
            FindWindowExW(
                std::ptr::null_mut(),
                previous,
                w!("Cua.AgentCursorOverlay").as_ptr(),
                std::ptr::null(),
            )
        };
        if raw.is_null() {
            return settled;
        }
        previous = raw;
        let window = HWND(raw);
        if !unsafe { IsWindowVisible(window).as_bool() } {
            continue;
        }
        let Some(owned) = registered_window(window) else {
            continue;
        };
        if !hidden.contains(&owned) {
            hidden.push(owned);
        }
        let requested = unsafe { ShowWindowAsync(window, SW_HIDE) }.as_bool();
        settled &= requested && !unsafe { IsWindowVisible(window).as_bool() };
    }
    false
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum CursorIntent {
    Park,
    Suppress,
    Present,
}

fn cursor_intent(registered: usize, capturing: bool, input: bool) -> CursorIntent {
    if registered == 0 {
        CursorIntent::Park
    } else if capturing || input {
        CursorIntent::Suppress
    } else {
        CursorIntent::Present
    }
}

// An upstream renderer lives for the process, while a task owns only a lease.
// Park only the renderer registered by this process. A new session consumes
// the parked identities once and revalidates them before any restore.
fn park_idle_cursors(queues: &mut CursorRestores, held: &mut Vec<OwnedCursorWindow>) -> bool {
    let settled = cursor_restores_acknowledged(&mut queues.pending);
    for owned in held.drain(..).chain(queues.deferred.drain(..)) {
        if !queues.parked.contains(&owned) {
            queues.parked.push(owned);
        }
    }
    queues.parked.retain(|owned| {
        let hwnd = HWND(owned.raw as *mut _);
        unsafe { IsWindow(Some(hwnd)).as_bool() }
    });
    hide_registered_cursors(&mut queues.parked) && settled
}

fn synchronize_registered_cursors(requested: bool, cursors: &mut CursorSuppression) -> bool {
    let state = state();
    let mut queues = state
        .cursor_gate
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    let (registered, local_capture) = {
        let counts = state.acknowledgements();
        (counts.registered, counts.active)
    };
    match cursor_intent(
        registered,
        requested || local_capture,
        state.input_cursor_requested.load(Ordering::Acquire),
    ) {
        CursorIntent::Park => park_idle_cursors(&mut queues, &mut cursors.0),
        CursorIntent::Suppress => {
            cursor_restores_acknowledged(&mut queues.pending)
                && hide_registered_cursors(&mut cursors.0)
        }
        CursorIntent::Present => {
            cursors.0.append(&mut queues.parked);
            restore_cursors_locked(&mut cursors.0, &mut queues);
            queues.pending.is_empty() && queues.deferred.is_empty()
        }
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

fn visible_overlay_kind(
    visible: impl FnMut() -> bool,
    read_class: impl FnOnce(&mut [u16]) -> i32,
) -> Result<Option<DccCuaOverlayKind>, ()> {
    inspect_overlay(OverlayPass::Acquire, visible, read_class)
}

#[derive(PartialEq, Eq)]
enum OverlayPass {
    Acquire,
    Verify,
}

fn inspect_overlay(
    pass: OverlayPass,
    mut visible: impl FnMut() -> bool,
    read_class: impl FnOnce(&mut [u16]) -> i32,
) -> Result<Option<DccCuaOverlayKind>, ()> {
    if !visible() {
        return Ok(None);
    }
    let mut class_name = [0_u16; CURSOR_CLASS_BUFFER_LEN];
    let length = read_class(&mut class_name);
    // Verification never acts on unrelated windows. A successfully read,
    // nonmatching class returns None for either result of a second visibility
    // query. Keep both probes for candidates and failed reads, and keep the
    // full acquisition path when we may have to hide a registered cursor.
    let kind = if length > 0 && (length as usize) < class_name.len() {
        let kind = dcc_cua_overlay_kind(&class_name[..length as usize]);
        if pass == OverlayPass::Verify && kind.is_none() {
            return Ok(None);
        }
        Ok(kind)
    } else {
        Err(())
    };
    // EnumWindows can hand us a window that vanishes during GetClassNameW.
    // A still-visible window with an unreadable class must block capture.
    if !visible() {
        return Ok(None);
    }
    kind
}

unsafe extern "system" fn find_visible_overlay(window: HWND, context: LPARAM) -> BOOL {
    let enumeration = unsafe { &mut *(context.0 as *mut VisibleOverlayEnumeration) };
    let kind = visible_overlay_kind(
        || unsafe { IsWindowVisible(window) }.as_bool(),
        |class| unsafe { GetClassNameW(window, class) },
    );
    let Ok(kind) = kind else {
        enumeration.failed = true;
        return BOOL(0);
    };
    if kind == Some(DccCuaOverlayKind::AgentCursor) {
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
) -> Result<(), &'static str> {
    let mut pending_restores = state()
        .cursor_gate
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    if !cursor_restores_acknowledged(&mut pending_restores.pending) {
        return Err("an owned cursor restore is pending");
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
    if enumeration.failed {
        return Err("a visible window's class is unavailable");
    }
    if result.is_err() {
        return Err("top-level window enumeration failed");
    }
    if enumeration.visible_overlay_found {
        return Err("a cursor overlay is still visible");
    }
    Ok(())
}

struct CursorRestores {
    parked: Vec<OwnedCursorWindow>,
    pending: Vec<OwnedCursorWindow>,
    deferred: Vec<OwnedCursorWindow>,
}

// The request, its acknowledgements and the set size must change together.
// No native inspection or cursor lock is taken while holding this mutex.
#[derive(Default)]
struct CaptureAcknowledgements {
    request: u64,
    active: bool,
    registered: usize,
    acknowledged: usize,
}

impl CaptureAcknowledgements {
    fn begin(&mut self) -> Result<(), FenceError> {
        self.request = self.request.checked_add(1).ok_or_else(|| {
            FenceError::CaptureExclusion("capture request sequence exhausted".into())
        })?;
        self.acknowledged = 0;
        self.active = true;
        Ok(())
    }

    fn current(&self) -> Option<u64> {
        self.active.then_some(self.request)
    }
}

pub(super) struct CaptureExclusionState {
    registration_gate: AtomicBool,
    input_cursor_requested: AtomicBool,
    watcher_cursors: Mutex<CursorSuppression>,
    cursor_gate: Mutex<CursorRestores>,
    acknowledgements: Mutex<CaptureAcknowledgements>,
}

impl CaptureExclusionState {
    fn new() -> Self {
        Self {
            registration_gate: AtomicBool::new(false),
            input_cursor_requested: AtomicBool::new(false),
            watcher_cursors: Mutex::new(CursorSuppression(Vec::new())),
            cursor_gate: Mutex::new(CursorRestores {
                parked: Vec::new(),
                pending: Vec::new(),
                deferred: Vec::new(),
            }),
            acknowledgements: Mutex::default(),
        }
    }

    fn acknowledgements(&self) -> MutexGuard<'_, CaptureAcknowledgements> {
        self.acknowledgements
            .lock()
            .unwrap_or_else(|error| error.into_inner())
    }
}

pub(super) fn state() -> &'static CaptureExclusionState {
    static STATE: OnceLock<CaptureExclusionState> = OnceLock::new();
    STATE.get_or_init(CaptureExclusionState::new)
}

pub(super) struct Registration<'a> {
    state: &'a CaptureExclusionState,
    acknowledged_request: Option<u64>,
}

impl<'a> Registration<'a> {
    pub(super) fn begin(state: &'a CaptureExclusionState) -> Self {
        state.acknowledgements().registered += 1;
        Self {
            state,
            acknowledged_request: None,
        }
    }

    fn acknowledge(&mut self, observed: Option<u64>, hidden: bool) {
        if !hidden || observed.is_none() || observed == self.acknowledged_request {
            return;
        }
        let mut counts = self.state.acknowledgements();
        if counts.current() == observed {
            counts.acknowledged += 1;
            self.acknowledged_request = observed;
        }
    }
}

impl Drop for Registration<'_> {
    fn drop(&mut self) {
        let mut counts = self.state.acknowledgements();
        // A retiring renderer cannot donate its ACK to a still-running one.
        if self.acknowledged_request == Some(counts.request) {
            counts.acknowledged -= 1;
        }
        counts.registered -= 1;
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
        self.state.acknowledgements().active = false;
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
    // A peer event alone may hide cursors, but cannot acknowledge a local
    // request before its new generation and zero count are published.
    state.acknowledgements().begin()?;
    let mut guard = Guard {
        state,
        hidden_cursor_windows: Vec::new(),
        _registration_gate: registration_gate,
        _cross_process_request: cross_process_request,
        _cross_process_gate: cross_process_gate,
    };
    let deadline = stage_deadline(CAPTURE_EXCLUSION_TIMEOUT, limit);
    loop {
        check_publication_deadline(limit)?;
        let (acknowledged, registered) = {
            let counts = state.acknowledgements();
            (counts.acknowledged, counts.registered)
        };
        let inspection = if acknowledged == registered {
            hide_cursor_overlays_and_confirm_all_hidden(&mut guard.hidden_cursor_windows)
        } else {
            Err("waiting for capture acknowledgements")
        };
        if !active.load(Ordering::Acquire) {
            return Err(FenceError::CaptureExclusion(
                "execution fence stopped before DCC-CUA cursor capture exclusion".into(),
            ));
        }
        let Err(inspection) = inspection else {
            check_publication_deadline(limit)?;
            break;
        };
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
                "timed out while excluding DCC-CUA cursors from exact-window capture (fences {acknowledged}/{registered}, visible cursors {visible:?}, inspection: {inspection})",
            )));
        }
        wait_for_retry(deadline);
    }
    Ok(guard)
}

unsafe extern "system" fn visible_overlay_owner(window: HWND, context: LPARAM) -> BOOL {
    let visible = unsafe { &mut *(context.0 as *mut Vec<(DccCuaOverlayKind, u32, usize)>) };
    if visible.len() < 8 && unsafe { IsWindowVisible(window) }.as_bool() {
        let mut class = [0_u16; CURSOR_CLASS_BUFFER_LEN];
        let len = unsafe { GetClassNameW(window, &mut class) };
        if let Some(kind) = dcc_cua_overlay_kind(&class[..len as usize]) {
            let mut pid = 0;
            unsafe { GetWindowThreadProcessId(window, Some(&mut pid)) };
            visible.push((kind, pid, window.0 as usize));
        }
    }
    BOOL(1)
}

fn overlay_blocker(inspection: Result<Option<DccCuaOverlayKind>, ()>) -> Option<&'static str> {
    match inspection {
        Ok(None) => None,
        Ok(Some(_)) => Some("an agent cursor overlay remains visible during owned input capture"),
        Err(()) => Some("visible window class unavailable during owned input capture"),
    }
}

unsafe extern "system" fn check_hidden_overlay(window: HWND, context: LPARAM) -> BOOL {
    // SAFETY: EnumWindows is synchronous. Its caller holds the exclusive
    // reference to this diagnostic for the entire enumeration.
    let blocker = unsafe { &mut *(context.0 as *mut Option<&'static str>) };
    *blocker = overlay_blocker(inspect_overlay(
        OverlayPass::Verify,
        || unsafe { IsWindowVisible(window) }.as_bool(),
        |class| unsafe { GetClassNameW(window, class) },
    ));
    BOOL(i32::from(blocker.is_none()))
}

pub(super) fn confirm_overlays_hidden() -> Result<(), FenceError> {
    let mut blocker: Option<&'static str> = None;
    // SAFETY: blocker remains valid and is only accessed by the callback
    // while the synchronous enumeration runs.
    let result = unsafe {
        EnumWindows(
            Some(check_hidden_overlay),
            LPARAM(&raw mut blocker as isize),
        )
    };
    match blocker {
        Some(reason) => Err(FenceError::CaptureExclusion(reason.into())),
        None if result.is_ok() => Ok(()),
        None => Err(FenceError::CaptureExclusion(
            "could not verify overlays during owned input capture".into(),
        )),
    }
}

pub(crate) struct InputCursorGuard {
    state: &'static CaptureExclusionState,
    cursors: CursorSuppression,
    _peer_request: Option<CrossProcessCaptureRequest>,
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

pub(super) fn begin_input_cursor(
    active: &AtomicBool,
    recording: bool,
) -> Result<InputCursorGuard, FenceError> {
    let cross_process_gate = CrossProcessGate::acquire()?;
    let registration_gate = RegistrationGate::acquire()?;
    let state = state();
    let mut guard = InputCursorGuard {
        state,
        cursors: CursorSuppression::default(),
        // A local cursor guard cannot hide a cooperating renderer in a different Host.
        // Keep the same request as a snapshot alive through the final button-up.
        // Only owners hide their own cursors. Every live frame is still checked.
        _peer_request: recording
            .then(CrossProcessCaptureRequest::begin)
            .transpose()?,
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
        sleep_short_retry(Duration::from_millis(1));
    }
    Ok(guard)
}

pub(super) fn hide_and_acknowledge(
    registration: &mut Registration<'_>,
    cursors: &mut CursorSuppression,
) -> bool {
    let requested = registration.state.acknowledgements().current();
    if requested.is_none() && !cross_process_capture_requested() {
        synchronize_registered_cursors(false, cursors);
        return false;
    }
    // Each renderer acknowledges only its own cursor. The capture owner
    // still verifies all foreign and local overlays after receiving all ACKs.
    let hidden = synchronize_registered_cursors(true, cursors);
    registration.acknowledge(requested, hidden);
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
            let settled =
                synchronize_registered_cursors(cross_process_capture_requested(), &mut cursors);
            let mut restores = state()
                .cursor_gate
                .lock()
                .unwrap_or_else(|error| error.into_inner());
            restore_cursors_locked(&mut Vec::new(), &mut restores);
            settled
                && cursors.0.is_empty()
                && restores.pending.is_empty()
                && restores.deferred.is_empty()
        };
        if settled {
            return Ok(());
        }
        if Instant::now() >= deadline {
            return Err(FenceError::CaptureExclusion(
                "owned cursor restoration was not acknowledged before cleanup".into(),
            ));
        }
        sleep_short_retry(Duration::from_millis(1));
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
    if restores.deferred.is_empty() {
        return;
    }
    let (leased, capturing) = {
        let counts = state().acknowledgements();
        (counts.registered, counts.active)
    };
    if cursor_intent(
        leased,
        capturing,
        state().input_cursor_requested.load(Ordering::Acquire),
    ) != CursorIntent::Present
        || cross_process_capture_requested()
    {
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
