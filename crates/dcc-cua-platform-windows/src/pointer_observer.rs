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

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex, OnceLock, mpsc};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use thiserror::Error;
use uuid::Uuid;
use windows_sys::Win32::Foundation::{LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, DispatchMessageW, GetMessageW, MSG, MSLLHOOKSTRUCT, PostThreadMessageW,
    SetWindowsHookExW, TranslateMessage, UnhookWindowsHookEx, WH_MOUSE_LL, WM_LBUTTONDOWN,
    WM_LBUTTONUP, WM_MBUTTONDOWN, WM_MBUTTONUP, WM_MOUSEHWHEEL, WM_MOUSEMOVE, WM_MOUSEWHEEL,
    WM_QUIT, WM_RBUTTONDOWN, WM_RBUTTONUP, WM_XBUTTONDOWN, WM_XBUTTONUP,
};

const LLMHF_INJECTED: u32 = 0x0000_0001;
const LLMHF_LOWER_IL_INJECTED: u32 = 0x0000_0002;
const XBUTTON1: u16 = 0x0001;
const XBUTTON2: u16 = 0x0002;
const OBSERVER_START_TIMEOUT: Duration = Duration::from_secs(2);

static CONTROLLER_TAG: OnceLock<usize> = OnceLock::new();
static ACTIVE_SLOT: OnceLock<Mutex<Option<ObserverDispatch>>> = OnceLock::new();
static OBSERVER_RUNNING: AtomicBool = AtomicBool::new(false);

type ActivityCallback = Arc<dyn Fn(ObservedPointerActivity) + Send + Sync>;

struct ObserverDispatch {
    callback: ActivityCallback,
    expected_tag: usize,
    held_buttons: PointerButtonMask,
}

fn active_slot() -> &'static Mutex<Option<ObserverDispatch>> {
    ACTIVE_SLOT.get_or_init(|| Mutex::new(None))
}

/// Process-local non-zero provenance tag embedded into `MOUSEINPUT.dwExtraInfo`
/// for pointer events injected by this controller process.
#[must_use]
pub fn controller_pointer_provenance_tag() -> usize {
    *CONTROLLER_TAG.get_or_init(|| {
        let uuid_bytes = Uuid::new_v4().as_u128();
        let mixed = (uuid_bytes as usize)
            ^ ((uuid_bytes >> 64) as usize).rotate_left(17)
            ^ ((std::process::id() as usize).wrapping_mul(0x9E37_79B9));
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
/// Always unhooks and joins its message-pump thread when stopped or dropped.
pub struct WindowsPointerObserver {
    thread_id: Arc<AtomicU32>,
    running: Arc<AtomicBool>,
    join_handle: Option<JoinHandle<()>>,
}

impl WindowsPointerObserver {
    /// Start observing transient pointer activity for the duration of an active
    /// shared-pointer control lease.
    pub fn start(callback: ActivityCallback) -> Result<Self, PointerObserverError> {
        if OBSERVER_RUNNING
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            return Err(PointerObserverError::AlreadyActive);
        }

        let expected_tag = controller_pointer_provenance_tag();
        {
            let mut slot = active_slot()
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            *slot = Some(ObserverDispatch {
                callback,
                expected_tag,
                held_buttons: PointerButtonMask::EMPTY,
            });
        }

        let thread_id = Arc::new(AtomicU32::new(0));
        let running = Arc::new(AtomicBool::new(false));
        let thread_id_bg = Arc::clone(&thread_id);
        let running_bg = Arc::clone(&running);
        let (ready_tx, ready_rx) = mpsc::channel::<Result<(), PointerObserverError>>();

        let spawn_result = thread::Builder::new()
            .name("dcc-cua-pointer-observer".into())
            .spawn(move || {
                let tid = unsafe { windows_sys::Win32::System::Threading::GetCurrentThreadId() };
                thread_id_bg.store(tid, Ordering::Release);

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
                    clear_active_dispatch();
                    OBSERVER_RUNNING.store(false, Ordering::Release);
                    let _ = ready_tx.send(Err(PointerObserverError::HookInstallFailed(code)));
                    return;
                }

                running_bg.store(true, Ordering::Release);
                let _ = ready_tx.send(Ok(()));

                let mut msg = MSG::default();
                loop {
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
                clear_active_dispatch();
                OBSERVER_RUNNING.store(false, Ordering::Release);
            });

        let join_handle = match spawn_result {
            Ok(handle) => handle,
            Err(err) => {
                clear_active_dispatch();
                OBSERVER_RUNNING.store(false, Ordering::Release);
                return Err(PointerObserverError::SpawnFailed(err.to_string()));
            }
        };

        match ready_rx.recv_timeout(OBSERVER_START_TIMEOUT) {
            Ok(Ok(())) => Ok(Self {
                thread_id,
                running,
                join_handle: Some(join_handle),
            }),
            Ok(Err(err)) => {
                let _ = join_handle.join();
                Err(err)
            }
            Err(_) => {
                let tid = thread_id.load(Ordering::Acquire);
                if tid != 0 {
                    unsafe {
                        let _ = PostThreadMessageW(tid, WM_QUIT, 0, 0);
                    }
                }
                let _ = join_handle.join();
                clear_active_dispatch();
                OBSERVER_RUNNING.store(false, Ordering::Release);
                Err(PointerObserverError::StartTimedOut)
            }
        }
    }

    #[must_use]
    pub fn is_running(&self) -> bool {
        self.running.load(Ordering::Acquire)
    }

    /// Stop the hook thread, unhook `WH_MOUSE_LL`, and wait for thread exit.
    pub fn stop(&mut self) {
        let Some(handle) = self.join_handle.take() else {
            return;
        };
        let tid = self.thread_id.load(Ordering::Acquire);
        if tid != 0 {
            unsafe {
                let _ = PostThreadMessageW(tid, WM_QUIT, 0, 0);
            }
        }
        let _ = handle.join();
        self.running.store(false, Ordering::Release);
        clear_active_dispatch();
        OBSERVER_RUNNING.store(false, Ordering::Release);
    }
}

impl Drop for WindowsPointerObserver {
    fn drop(&mut self) {
        self.stop();
    }
}

fn clear_active_dispatch() {
    let mut slot = active_slot()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    *slot = None;
}

unsafe extern "system" fn low_level_mouse_proc(
    code: i32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if code >= 0 && lparam != 0 {
        let info = unsafe { &*(lparam as *const MSLLHOOKSTRUCT) };
        let event_and_cb = {
            let mut slot = active_slot()
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if let Some(dispatch) = slot.as_mut() {
                let observed = classify_mouse_message(
                    wparam as u32,
                    info.mouseData,
                    info.flags,
                    info.dwExtraInfo,
                    dispatch.expected_tag,
                    dispatch.held_buttons,
                );
                if let Some(event) = observed {
                    dispatch.held_buttons = event.held_buttons;
                    Some((event, Arc::clone(&dispatch.callback)))
                } else {
                    None
                }
            } else {
                None
            }
        };
        if let Some((event, callback)) = event_and_cb {
            callback(event);
        }
    }
    // Never consume or suppress pointer events.
    unsafe { CallNextHookEx(std::ptr::null_mut(), code, wparam, lparam) }
}

#[cfg(test)]
mod tests;
