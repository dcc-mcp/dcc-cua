//! Opt-in Windows low-level pointer observer for shared-control human takeover.
//!
//! Observes only transient pointer activity kind, provenance, and held-button
//! state while an active shared-pointer control lease opts in. Never consumes
//! or suppresses human input, never records cursor coordinates or key contents,
//! and never monitors when inactive.
//!
//! Provenance note: on remote/RDP sessions human mouse input may arrive with
//! `LLMHF_INJECTED` set. An event is treated as controller-owned only when
//! `LLMHF_INJECTED` is set, `LLMHF_LOWER_IL_INJECTED` is clear, and
//! `dwExtraInfo` matches this process's unique non-zero provenance tag. Every
//! other event (physical, remote/RDP, or unknown injector) yields safely.

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock, mpsc};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use thiserror::Error;
use uuid::Uuid;
use windows_sys::Win32::Foundation::{LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, VK_LBUTTON, VK_MBUTTON, VK_RBUTTON, VK_XBUTTON1, VK_XBUTTON2,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, DispatchMessageW, GetMessageW, GetSystemMetrics, MSG, MSLLHOOKSTRUCT,
    PM_NOREMOVE, PeekMessageW, PostThreadMessageW, SM_SWAPBUTTON, SetWindowsHookExW,
    TranslateMessage, UnhookWindowsHookEx, WH_MOUSE_LL, WM_LBUTTONDOWN, WM_LBUTTONUP,
    WM_MBUTTONDOWN, WM_MBUTTONUP, WM_MOUSEHWHEEL, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_QUIT,
    WM_RBUTTONDOWN, WM_RBUTTONUP, WM_XBUTTONDOWN, WM_XBUTTONUP,
};

const LLMHF_INJECTED: u32 = 0x0000_0001;
const LLMHF_LOWER_IL_INJECTED: u32 = 0x0000_0002;
const XBUTTON1: u16 = 0x0001;
const XBUTTON2: u16 = 0x0002;
const OBSERVER_START_TIMEOUT: Duration = Duration::from_secs(2);
const CALLBACK_QUEUE_CAPACITY: usize = 256;

static CONTROLLER_TAG: OnceLock<usize> = OnceLock::new();
static ACTIVE_SLOT: OnceLock<Mutex<Option<ObserverDispatch>>> = OnceLock::new();
static NEXT_OBSERVER_ID: AtomicU64 = AtomicU64::new(1);
static OBSERVER_RUNNING_ID: AtomicU64 = AtomicU64::new(0);

type ActivityCallback = Arc<dyn Fn(ObservedPointerActivity) + Send + Sync>;

struct ObserverDispatch {
    id: u64,
    event_tx: mpsc::SyncSender<ObservedPointerActivity>,
    expected_tag: usize,
    held_buttons: PointerButtonMask,
    motion: HumanMotion,
    running: Arc<AtomicBool>,
    handoff_failed: Arc<AtomicBool>,
}

#[derive(Debug, Default)]
struct HumanMotion {
    start: Option<(i32, i32)>,
    last: Option<(i32, i32)>,
    last_vector: Option<(f64, f64)>,
    last_at: Option<std::time::Instant>,
    path_px: f64,
    turn_degrees: f64,
    meaningful_until: Option<std::time::Instant>,
}

impl HumanMotion {
    fn observe(&mut self, point: (i32, i32), kind: PointerActivityKind) -> bool {
        let now = std::time::Instant::now();
        if self
            .last_at
            .is_some_and(|last| now.duration_since(last) > Duration::from_millis(750))
        {
            *self = Self::default();
        }
        self.last_at = Some(now);
        if matches!(
            kind,
            PointerActivityKind::Move | PointerActivityKind::ButtonDown(_)
        ) {
            if let Some(last) = self.last {
                let dx = f64::from(point.0 - last.0);
                let dy = f64::from(point.1 - last.1);
                let distance = (dx * dx + dy * dy).sqrt();
                if distance >= 2.0 {
                    self.path_px += distance;
                    if let Some((prev_x, prev_y)) = self.last_vector {
                        let denom = (prev_x * prev_x + prev_y * prev_y).sqrt() * distance;
                        if denom > 0.0 {
                            let cosine = ((prev_x * dx + prev_y * dy) / denom).clamp(-1.0, 1.0);
                            self.turn_degrees += cosine.acos().to_degrees();
                        }
                    }
                    self.last_vector = Some((dx, dy));
                    self.last = Some(point);
                }
            } else {
                self.start = Some(point);
                self.last = Some(point);
            }
        }
        let meaningful = self.start.zip(self.last).is_some_and(|(start, last)| {
            let dx = f64::from(last.0 - start.0);
            let dy = f64::from(last.1 - start.1);
            let displacement = (dx * dx + dy * dy).sqrt();
            self.path_px >= 80.0
                && displacement >= 32.0
                && (self.turn_degrees >= 25.0 || displacement >= 64.0)
        });
        if meaningful {
            self.meaningful_until = Some(now + Duration::from_millis(500));
        }
        meaningful || self.meaningful_until.is_some_and(|until| now <= until)
    }
}

fn active_slot() -> &'static Mutex<Option<ObserverDispatch>> {
    ACTIVE_SLOT.get_or_init(|| Mutex::new(None))
}

fn query_initial_held_buttons() -> PointerButtonMask {
    let swapped = unsafe { GetSystemMetrics(SM_SWAPBUTTON) != 0 };
    let (left_vk, right_vk) = if swapped {
        (VK_RBUTTON, VK_LBUTTON)
    } else {
        (VK_LBUTTON, VK_RBUTTON)
    };
    let mut mask = PointerButtonMask::EMPTY;
    for (vkey, button) in [
        (left_vk, PointerButton::Left),
        (right_vk, PointerButton::Right),
        (VK_MBUTTON, PointerButton::Middle),
        (VK_XBUTTON1, PointerButton::X1),
        (VK_XBUTTON2, PointerButton::X2),
    ] {
        let down = unsafe { (GetAsyncKeyState(i32::from(vkey)) as u16 & 0x8000) != 0 };
        if down {
            mask = mask.with_button(button, true);
        }
    }
    mask
}

/// Process-local non-zero provenance tag embedded into `MOUSEINPUT.dwExtraInfo`
/// for pointer events injected by this controller process.
///
/// Masked to a non-zero 32-bit value because Windows kernel input/hook paths
/// can truncate `dwExtraInfo` to the lower 32 bits even in 64-bit processes.
#[must_use]
pub fn controller_pointer_provenance_tag() -> usize {
    *CONTROLLER_TAG.get_or_init(|| {
        let uuid_bytes = Uuid::new_v4().as_u128();
        let mixed = ((uuid_bytes as u32)
            ^ ((uuid_bytes >> 32) as u32)
            ^ ((uuid_bytes >> 64) as u32).rotate_left(17)
            ^ std::process::id().wrapping_mul(0x9E37_79B9)) as usize;
        // Keep non-zero so `dwExtraInfo == 0` can never match.
        if mixed == 0 { 0xDCCA_0678 } else { mixed }
    })
}

/// Mouse buttons tracked as a transient held-state bitmask during a lease.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PointerButton {
    Left,
    Right,
    Middle,
    X1,
    X2,
}

impl PointerButton {
    #[must_use]
    pub const fn bit(self) -> u8 {
        match self {
            Self::Left => 1 << 0,
            Self::Right => 1 << 1,
            Self::Middle => 1 << 2,
            Self::X1 => 1 << 3,
            Self::X2 => 1 << 4,
        }
    }
}

/// Compact bitmask of currently held non-controller pointer buttons.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PointerButtonMask(u8);

impl PointerButtonMask {
    pub const EMPTY: Self = Self(0);

    #[must_use]
    pub const fn from_bits(bits: u8) -> Self {
        Self(bits & 0b0001_1111)
    }

    #[must_use]
    pub const fn bits(self) -> u8 {
        self.0
    }

    #[must_use]
    pub const fn is_empty(self) -> bool {
        self.0 == 0
    }

    #[must_use]
    pub const fn with_button(self, button: PointerButton, pressed: bool) -> Self {
        if pressed {
            Self(self.0 | button.bit())
        } else {
            Self(self.0 & !button.bit())
        }
    }
}

/// Transient pointer event kind without coordinates or raw payloads.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PointerActivityKind {
    Move,
    Wheel,
    ButtonDown(PointerButton),
    ButtonUp(PointerButton),
}

/// Provenance classification derived from Win32 `MSLLHOOKSTRUCT` flags and
/// this process's unique `dwExtraInfo` tag.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PointerEventProvenance {
    ControllerInjected,
    HumanPhysical,
    UnknownOrRemote,
}

impl PointerEventProvenance {
    #[must_use]
    pub const fn is_controller_owned(self) -> bool {
        matches!(self, Self::ControllerInjected)
    }
}

/// Sanitized pointer observation emitted by `WindowsPointerObserver`.
/// Deliberately omits cursor coordinates and raw hook structures.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ObservedPointerActivity {
    pub provenance: PointerEventProvenance,
    pub kind: PointerActivityKind,
    pub held_buttons: PointerButtonMask,
    pub meaningful: bool,
}

/// Classify provenance from `MSLLHOOKSTRUCT.flags` and `dwExtraInfo`.
///
/// Only events with `LLMHF_INJECTED` set, `LLMHF_LOWER_IL_INJECTED` clear, and
/// an exact non-zero match to `expected_controller_tag` are classified as
/// `ControllerInjected`. Unknown or remote/RDP injected events yield safely.
#[must_use]
pub const fn classify_provenance(
    flags: u32,
    extra_info: usize,
    expected_controller_tag: usize,
) -> PointerEventProvenance {
    let injected = (flags & LLMHF_INJECTED) != 0;
    let lower_il_injected = (flags & LLMHF_LOWER_IL_INJECTED) != 0;
    if expected_controller_tag != 0
        && extra_info == expected_controller_tag
        && injected
        && !lower_il_injected
    {
        PointerEventProvenance::ControllerInjected
    } else if !injected && !lower_il_injected {
        PointerEventProvenance::HumanPhysical
    } else {
        PointerEventProvenance::UnknownOrRemote
    }
}

/// Translate a Win32 `WH_MOUSE_LL` message into a sanitized observation.
///
/// Controller-owned events never mutate the tracked human `held_buttons` mask.
#[must_use]
pub fn classify_mouse_message(
    msg: u32,
    mouse_data: u32,
    flags: u32,
    extra_info: usize,
    expected_controller_tag: usize,
    prev_held_buttons: PointerButtonMask,
) -> Option<ObservedPointerActivity> {
    let kind = match msg {
        WM_MOUSEMOVE => PointerActivityKind::Move,
        WM_MOUSEWHEEL | WM_MOUSEHWHEEL => PointerActivityKind::Wheel,
        WM_LBUTTONDOWN => PointerActivityKind::ButtonDown(PointerButton::Left),
        WM_LBUTTONUP => PointerActivityKind::ButtonUp(PointerButton::Left),
        WM_RBUTTONDOWN => PointerActivityKind::ButtonDown(PointerButton::Right),
        WM_RBUTTONUP => PointerActivityKind::ButtonUp(PointerButton::Right),
        WM_MBUTTONDOWN => PointerActivityKind::ButtonDown(PointerButton::Middle),
        WM_MBUTTONUP => PointerActivityKind::ButtonUp(PointerButton::Middle),
        WM_XBUTTONDOWN | WM_XBUTTONUP => {
            let xbutton = ((mouse_data >> 16) & 0xFFFF) as u16;
            let button = match xbutton {
                XBUTTON1 => PointerButton::X1,
                XBUTTON2 => PointerButton::X2,
                _ => return None,
            };
            if msg == WM_XBUTTONDOWN {
                PointerActivityKind::ButtonDown(button)
            } else {
                PointerActivityKind::ButtonUp(button)
            }
        }
        _ => return None,
    };

    let provenance = classify_provenance(flags, extra_info, expected_controller_tag);
    let held_buttons = if provenance.is_controller_owned() {
        prev_held_buttons
    } else {
        match kind {
            PointerActivityKind::ButtonDown(button) => prev_held_buttons.with_button(button, true),
            PointerActivityKind::ButtonUp(button) => prev_held_buttons.with_button(button, false),
            PointerActivityKind::Move | PointerActivityKind::Wheel => prev_held_buttons,
        }
    };

    Some(ObservedPointerActivity {
        provenance,
        kind,
        held_buttons,
        meaningful: false,
    })
}

/// Errors produced when starting the opt-in Windows low-level pointer observer.
#[derive(Debug, Error)]
pub enum PointerObserverError {
    #[error("a Windows pointer observer is already active in this process")]
    AlreadyActive,
    #[error("failed to spawn pointer observer thread: {0}")]
    SpawnFailed(String),
    #[error("failed to install WH_MOUSE_LL hook: os error {0}")]
    HookInstallFailed(u32),
    #[error("pointer observer did not report readiness within timeout")]
    StartTimedOut,
}

/// RAII handle for an active opt-in `WH_MOUSE_LL` pointer observer.
///
/// Always unhooks and joins its message-pump and callback threads when stopped
/// or dropped.
pub struct WindowsPointerObserver {
    observer_id: u64,
    thread_id: Arc<AtomicU32>,
    cancelled: Arc<AtomicBool>,
    running: Arc<AtomicBool>,
    handoff_failed: Arc<AtomicBool>,
    join_handle: Option<JoinHandle<()>>,
    callback_handle: Option<JoinHandle<()>>,
}

impl WindowsPointerObserver {
    /// Start observing transient pointer activity for the duration of an active
    /// shared-pointer control lease.
    pub fn start(callback: ActivityCallback) -> Result<Self, PointerObserverError> {
        let observer_id = NEXT_OBSERVER_ID.fetch_add(1, Ordering::Relaxed);
        if OBSERVER_RUNNING_ID
            .compare_exchange(0, observer_id, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            return Err(PointerObserverError::AlreadyActive);
        }

        let (event_tx, event_rx) =
            mpsc::sync_channel::<ObservedPointerActivity>(CALLBACK_QUEUE_CAPACITY);
        let callback_handle = match thread::Builder::new()
            .name("dcc-cua-pointer-callback".into())
            .spawn(move || {
                while let Ok(event) = event_rx.recv() {
                    callback(event);
                }
            }) {
            Ok(handle) => handle,
            Err(err) => {
                clear_observer_global_state(observer_id);
                return Err(PointerObserverError::SpawnFailed(err.to_string()));
            }
        };

        let expected_tag = controller_pointer_provenance_tag();
        let running = Arc::new(AtomicBool::new(false));
        let handoff_failed = Arc::new(AtomicBool::new(false));
        let cancelled = Arc::new(AtomicBool::new(false));
        {
            let mut slot = active_slot()
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            *slot = Some(ObserverDispatch {
                id: observer_id,
                event_tx,
                expected_tag,
                held_buttons: PointerButtonMask::EMPTY,
                motion: HumanMotion::default(),
                running: Arc::clone(&running),
                handoff_failed: Arc::clone(&handoff_failed),
            });
        }

        let thread_id = Arc::new(AtomicU32::new(0));
        let thread_id_bg = Arc::clone(&thread_id);
        let cancelled_bg = Arc::clone(&cancelled);
        let running_bg = Arc::clone(&running);
        let (ready_tx, ready_rx) = mpsc::channel::<Result<(), PointerObserverError>>();

        let spawn_result = thread::Builder::new()
            .name("dcc-cua-pointer-observer".into())
            .spawn(move || {
                let mut msg = MSG::default();
                // Force creation of the thread message queue before publishing thread_id.
                unsafe {
                    let _ = PeekMessageW(&raw mut msg, std::ptr::null_mut(), 0, 0, PM_NOREMOVE);
                }
                let tid = unsafe { windows_sys::Win32::System::Threading::GetCurrentThreadId() };
                thread_id_bg.store(tid, Ordering::Release);

                if cancelled_bg.load(Ordering::Acquire) {
                    clear_observer_global_state(observer_id);
                    return;
                }

                let hook = unsafe {
                    SetWindowsHookExW(
                        WH_MOUSE_LL,
                        Some(low_level_mouse_proc),
                        std::ptr::null_mut(),
                        0,
                    )
                };
                if hook.is_null() {
                    let code = std::io::Error::last_os_error().raw_os_error().unwrap_or(0) as u32;
                    clear_observer_global_state(observer_id);
                    let _ = ready_tx.send(Err(PointerObserverError::HookInstallFailed(code)));
                    return;
                }

                let initial_buttons = query_initial_held_buttons();
                {
                    let mut slot = active_slot()
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    if let Some(dispatch) = slot.as_mut().filter(|d| d.id == observer_id) {
                        dispatch.held_buttons = initial_buttons;
                    }
                }

                if cancelled_bg.load(Ordering::Acquire) {
                    unsafe {
                        let _ = UnhookWindowsHookEx(hook);
                    }
                    clear_observer_global_state(observer_id);
                    return;
                }

                running_bg.store(true, Ordering::Release);
                if ready_tx.send(Ok(())).is_err() || cancelled_bg.load(Ordering::Acquire) {
                    running_bg.store(false, Ordering::Release);
                    unsafe {
                        let _ = UnhookWindowsHookEx(hook);
                    }
                    clear_observer_global_state(observer_id);
                    return;
                }

                loop {
                    if cancelled_bg.load(Ordering::Acquire) {
                        break;
                    }
                    let ret = unsafe { GetMessageW(&raw mut msg, std::ptr::null_mut(), 0, 0) };
                    if ret <= 0 {
                        break;
                    }
                    unsafe {
                        TranslateMessage(&raw const msg);
                        DispatchMessageW(&raw const msg);
                    }
                }

                unsafe {
                    let _ = UnhookWindowsHookEx(hook);
                }
                running_bg.store(false, Ordering::Release);
                clear_observer_global_state(observer_id);
            });

        let join_handle = match spawn_result {
            Ok(handle) => handle,
            Err(err) => {
                clear_observer_global_state(observer_id);
                let _ = callback_handle.join();
                return Err(PointerObserverError::SpawnFailed(err.to_string()));
            }
        };

        match ready_rx.recv_timeout(OBSERVER_START_TIMEOUT) {
            Ok(Ok(())) => Ok(Self {
                observer_id,
                thread_id,
                cancelled,
                running,
                handoff_failed,
                join_handle: Some(join_handle),
                callback_handle: Some(callback_handle),
            }),
            Ok(Err(err)) => {
                let _ = join_handle.join();
                clear_observer_global_state(observer_id);
                let _ = callback_handle.join();
                Err(err)
            }
            Err(_) => {
                cancelled.store(true, Ordering::Release);
                let tid = thread_id.load(Ordering::Acquire);
                if tid != 0 {
                    unsafe {
                        let _ = PostThreadMessageW(tid, WM_QUIT, 0, 0);
                    }
                }
                let _ = join_handle.join();
                clear_observer_global_state(observer_id);
                let _ = callback_handle.join();
                Err(PointerObserverError::StartTimedOut)
            }
        }
    }

    #[must_use]
    pub fn is_running(&self) -> bool {
        self.running.load(Ordering::Acquire) && !self.handoff_failed.load(Ordering::Acquire)
    }

    #[must_use]
    pub fn handoff_failed(&self) -> bool {
        self.handoff_failed.load(Ordering::Acquire)
    }

    /// Stop the hook thread, unhook `WH_MOUSE_LL`, and wait for thread exit.
    pub fn stop(&mut self) {
        let Some(handle) = self.join_handle.take() else {
            return;
        };
        self.cancelled.store(true, Ordering::Release);
        let tid = self.thread_id.load(Ordering::Acquire);
        if tid != 0 {
            unsafe {
                let _ = PostThreadMessageW(tid, WM_QUIT, 0, 0);
            }
        }
        let _ = handle.join();
        self.running.store(false, Ordering::Release);
        clear_observer_global_state(self.observer_id);
        if let Some(cb_handle) = self.callback_handle.take() {
            let _ = cb_handle.join();
        }
    }
}

impl Drop for WindowsPointerObserver {
    fn drop(&mut self) {
        self.stop();
    }
}

fn clear_observer_global_state(observer_id: u64) {
    let mut slot = active_slot()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if slot.as_ref().is_some_and(|d| d.id == observer_id) {
        *slot = None;
    }
    let _ =
        OBSERVER_RUNNING_ID.compare_exchange(observer_id, 0, Ordering::AcqRel, Ordering::Acquire);
}

unsafe extern "system" fn low_level_mouse_proc(
    code: i32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if code >= 0 && lparam != 0 {
        let info = unsafe { &*(lparam as *const MSLLHOOKSTRUCT) };
        let mut slot = active_slot()
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(dispatch) = slot.as_mut()
            && let Some(mut event) = classify_mouse_message(
                wparam as u32,
                info.mouseData,
                info.flags,
                info.dwExtraInfo,
                dispatch.expected_tag,
                dispatch.held_buttons,
            )
        {
            if event.provenance.is_controller_owned() {
                // Reset the anchor so a controller jump cannot turn a small
                // subsequent human nudge into a large fake displacement.
                dispatch.motion = HumanMotion::default();
            } else {
                event.meaningful = dispatch.motion.observe((info.pt.x, info.pt.y), event.kind);
            }
            dispatch.held_buttons = event.held_buttons;
            if dispatch.event_tx.try_send(event).is_err() {
                dispatch.handoff_failed.store(true, Ordering::Release);
                dispatch.running.store(false, Ordering::Release);
            }
        }
    }
    // Never consume or suppress pointer events.
    unsafe { CallNextHookEx(std::ptr::null_mut(), code, wparam, lparam) }
}

#[cfg(test)]
mod tests;
