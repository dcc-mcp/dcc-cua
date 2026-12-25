use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use dcc_cua_interrupt::{broadcast_interrupt, interrupt_generation, interrupt_generation_changed};
use windows::Win32::Foundation::{COLORREF, HANDLE, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Globalization::GetUserDefaultLocaleName;
use windows::Win32::Graphics::Dwm::{DWMWA_EXTENDED_FRAME_BOUNDS, DwmGetWindowAttribute};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, CombineRgn, CreateSolidBrush, DeleteObject, EndPaint, FillRect, GetMonitorInfoW,
    HGDIOBJ, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow, PAINTSTRUCT, RGN_DIFF,
    RGN_ERROR, SetWindowRgn,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetDpiForWindow,
    SetThreadDpiAwarenessContext,
};
use windows::Win32::UI::Input::KeyboardAndMouse::VK_ESCAPE;
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW,
    GetClientRect, GetMessageW, GetPropW, GetSystemMetrics, GetWindowRect,
    GetWindowThreadProcessId, HC_ACTION, HHOOK, HTTRANSPARENT, HWND_NOTOPMOST, HWND_TOPMOST,
    IsWindow, IsWindowVisible, KBDLLHOOKSTRUCT, KillTimer, LLKHF_INJECTED, LWA_ALPHA,
    MA_NOACTIVATE, MSG, PM_NOREMOVE, PeekMessageW, PostThreadMessageW, RegisterClassW, RemovePropW,
    SM_REMOTESESSION, SPI_GETCLIENTAREAANIMATION, SW_HIDE, SWP_NOACTIVATE, SWP_NOMOVE,
    SWP_NOOWNERZORDER, SWP_NOSIZE, SWP_NOZORDER, SWP_SHOWWINDOW,
    SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SetLayeredWindowAttributes, SetPropW, SetTimer,
    SetWindowPos, SetWindowsHookExW, ShowWindow, SystemParametersInfoW, TranslateMessage,
    UnhookWindowsHookEx, WH_KEYBOARD_LL, WINDOW_EX_STYLE, WINDOW_STYLE, WM_APP, WM_KEYDOWN,
    WM_KEYUP, WM_MOUSEACTIVATE, WM_NCHITTEST, WM_PAINT, WM_QUIT, WM_SYSKEYDOWN, WM_SYSKEYUP,
    WM_TIMER, WNDCLASSW, WNDPROC, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
    WS_EX_TRANSPARENT, WS_POPUP,
};
use windows::core::{BOOL, HRESULT, PCWSTR, w};

mod animation_layer;
pub(crate) mod capture_exclusion;
pub(super) mod cooperative_capture;
pub(crate) mod cursor_registration;
mod escape_hub_lifecycle;
mod execution_frame;
mod frame_wait;
mod owned_input_suppression;
pub(super) use owned_input_suppression::Guard as PlatformInputSuppressionGuard;
mod presentation;

pub(super) use capture_exclusion::InputCursorGuard as PlatformInputCursorGuard;
pub(super) use cooperative_capture::CaptureGuard as PlatformCaptureExclusionGuard;
pub(super) use escape_hub_lifecycle::{
    EscapeHubAcquireAction, EscapeHubReleaseAction, acquire_action as escape_hub_acquire_action,
    release_action as escape_hub_release_action,
};
use presentation::{TargetPresentationPolicy, current_target_presentation};

use super::{
    ExecutionFenceStatus, FenceError, FenceFailure, FenceFailureKind, FenceTarget,
    IndicatorMotionPolicy, IndicatorMotionStatus,
};
use crate::theme_tokens;

const FRAME_CLASS: PCWSTR = w!("DccCuaControlFrame");
const OVERLAY_INSTANCE_PROP: PCWSTR = w!("DccCuaOwnedPresenterInstance");
static NEXT_OVERLAY_INSTANCE: AtomicUsize = AtomicUsize::new(1);
const FRAME_INTERVAL: Duration = Duration::from_millis(33);
const FRAME_INTERVAL_STATIONARY: Duration = Duration::from_millis(66);
const FRAME_INTERVAL_REMOTE_STATIONARY: Duration = Duration::from_millis(100);
const STATIONARY_BACKOFF_THRESHOLD: u8 = 3;
pub(super) const WM_SUPPRESSION_WAKE: u32 = WM_APP + 1;
const ESCAPE_HOOK_WATCHDOG_INTERVAL_MS: u32 = 1_000;
pub(super) const FENCE_START_TIMEOUT: Duration = Duration::from_secs(8);

fn startup_wait(base: Duration) -> Duration {
    let extra = crate::window_start_budget_ms().saturating_sub(15_000);
    // Leave part of the outer deadline for IPC, target checks and cleanup.
    base + Duration::from_millis(extra * 2 / 5)
}
const TARGET_FRAME_ALPHA_MAX: u8 = theme_tokens::FRAME_ALPHA_MAX;

const ACTION_COLOR: COLORREF = rgb(
    theme_tokens::STATUS_ACTION.0,
    theme_tokens::STATUS_ACTION.1,
    theme_tokens::STATUS_ACTION.2,
);

static ESCAPE_HUB_STATE: OnceLock<Mutex<EscapeHubState>> = OnceLock::new();
static ESCAPE_DOWN: AtomicBool = AtomicBool::new(false);
static ACTIVE_FENCES: AtomicUsize = AtomicUsize::new(0);

const fn rgb(red: u8, green: u8, blue: u8) -> COLORREF {
    COLORREF((blue as u32) << 16 | (green as u32) << 8 | red as u32)
}

pub(super) fn system_language_tag() -> String {
    let mut locale = [0_u16; 85];
    let length = unsafe { GetUserDefaultLocaleName(&mut locale) };
    if length <= 1 {
        return "en".into();
    }
    String::from_utf16_lossy(&locale[..length as usize - 1])
}

#[derive(Clone)]
pub(super) struct PlatformCaptureExclusionSource {
    active: Arc<AtomicBool>,
    input_capture: Arc<cooperative_capture::Pool>,
}

fn classify_visibility(
    owned_input: bool,
    visibility: Result<(), FenceError>,
) -> Result<bool, FenceError> {
    match visibility {
        Ok(()) => Ok(false),
        Err(FenceError::CaptureExclusion(_)) if owned_input => Ok(true),
        Err(error) => Err(error),
    }
}

impl PlatformCaptureExclusionSource {
    /// Only a live WGC producer can discard a frame and wait for another.
    /// Final publication, one-shot reads and prepared capture stay strict.
    pub(super) fn live_input_blocks_frame(&self) -> Result<bool, FenceError> {
        let require_active = || {
            if self.active.load(Ordering::Acquire) {
                Ok(())
            } else {
                Err(FenceError::CaptureExclusion(
                    "the owning execution fence session is inactive".into(),
                ))
            }
        };
        require_active()?;
        let blocked = self.input_capture.inspect_while_present(|resources| {
            classify_visibility(
                matches!(
                    resources,
                    cooperative_capture::ExclusionResources::Input { .. }
                ),
                capture_exclusion::confirm_overlays_hidden(),
            )
        })?;
        require_active()?;
        Ok(blocked.unwrap_or(false))
    }

    pub(super) fn validate_active(&self) -> Result<(), FenceError> {
        if self.active.load(Ordering::Acquire) {
            self.input_capture
                .validate_while_present(capture_exclusion::confirm_overlays_hidden)?;
            if self.active.load(Ordering::Acquire) {
                return Ok(());
            }
        }
        Err(FenceError::CaptureExclusion(
            "the owning execution fence session is inactive".into(),
        ))
    }

    pub(super) fn begin(&self) -> Result<PlatformCaptureExclusionGuard, FenceError> {
        self.begin_until(None)
    }

    pub(super) fn begin_until(
        &self,
        deadline: Option<std::time::Instant>,
    ) -> Result<PlatformCaptureExclusionGuard, FenceError> {
        self.validate_active()?;
        cooperative_capture::begin_capture(&self.input_capture, &self.active, true, deadline)
    }

    pub(super) fn begin_input_cursor(&self) -> Result<PlatformInputCursorGuard, FenceError> {
        self.validate_active()?;
        capture_exclusion::begin_input_cursor(&self.active, false)
    }
}

pub(super) fn wait_for_cursor_restorations() -> Result<(), FenceError> {
    capture_exclusion::wait_for_cursor_restorations(capture_exclusion::CAPTURE_EXCLUSION_TIMEOUT)
}

/// This capability comes only from one PlatformFence, never from an HWND or
/// request field. It neither enumerates nor suppresses another renderer/cursor.
#[derive(Clone)]
pub(super) struct PlatformInputSuppressionSource {
    renderer: Arc<owned_input_suppression::RendererSuppression>,
    active: Arc<AtomicBool>,
    stop: Arc<AtomicBool>,
    generation: u64,
    target: (u32, u64),
    input_capture: Arc<cooperative_capture::Pool>,
}

impl PlatformInputSuppressionSource {
    pub(super) fn execution_frame_visible(&self) -> bool {
        self.renderer
            .execution_frame
            .lock()
            .ok()
            .and_then(|guard| *guard)
            .is_some_and(execution_frame::Exposure::exposed)
    }

    pub(super) fn begin_with_capture(
        &self,
        process_id: u32,
        window_handle: u64,
        recording: bool,
    ) -> Result<cooperative_capture::OwnedEpoch, FenceError> {
        let presentation = self.begin(process_id, window_handle)?;
        cooperative_capture::begin_input(&self.input_capture, &self.active, presentation, recording)
    }

    pub(super) fn validate_active(&self) -> Result<(), FenceError> {
        if self.active.load(Ordering::Acquire)
            && !self.stop.load(Ordering::Acquire)
            && !interrupt_generation_changed(self.generation, interrupt_generation())
        {
            return Ok(());
        }
        Err(FenceError::Backend(
            "the owning execution fence stopped or was interrupted".into(),
        ))
    }

    pub(super) fn begin(
        &self,
        process_id: u32,
        window_handle: u64,
    ) -> Result<PlatformInputSuppressionGuard, FenceError> {
        if self.target != (process_id, window_handle) {
            return Err(FenceError::InvalidTarget(
                "owned execution fence input suppression belongs to another target".into(),
            ));
        }
        self.renderer.acquire(|| self.validate_active().is_ok())
    }
}

pub(super) struct PlatformFence {
    input_suppression: PlatformInputSuppressionSource,
    stop: Arc<AtomicBool>,
    active: Arc<AtomicBool>,
    interrupted: Arc<AtomicBool>,
    motion: IndicatorMotionStatus,
    backend_failure: Arc<Mutex<Option<FenceFailure>>>,
    thread: Option<JoinHandle<()>>,
}

impl PlatformFence {
    pub(super) fn start(
        target: FenceTarget,
        requested_motion: IndicatorMotionPolicy,
        generation: u64,
    ) -> Result<Self, FenceError> {
        let escape_hub = EscapeHubLease::acquire()?;
        let remote_session = is_remote_session();
        let motion = IndicatorMotionStatus::resolve_from_environment(
            requested_motion,
            system_animation_preference(),
            remote_session,
        );
        let stop = Arc::new(AtomicBool::new(false));
        let active = Arc::new(AtomicBool::new(false));
        let interrupted = Arc::new(AtomicBool::new(false));
        let backend_failure = Arc::new(Mutex::new(None));
        let input_suppression = PlatformInputSuppressionSource {
            renderer: Arc::new(owned_input_suppression::RendererSuppression::default()),
            active: Arc::clone(&active),
            stop: Arc::clone(&stop),
            generation,
            target: (target.process_id, target.window_handle),
            input_capture: Arc::default(),
        };
        let capture_exclusion = capture_exclusion::state();
        let cross_process_registration_gate = capture_exclusion::CrossProcessGate::acquire()?;
        let registration_gate = capture_exclusion::RegistrationGate::acquire()?;
        let capture_registration = capture_exclusion::Registration::begin(capture_exclusion);
        let runtime = FenceRuntime {
            hub_active: Arc::clone(&escape_hub.active),
            generation,
        };
        let (ready_tx, ready_rx) = std::sync::mpsc::sync_channel(1);
        let thread_stop = Arc::clone(&stop);
        let thread_active = Arc::clone(&active);
        let thread_interrupted = Arc::clone(&interrupted);
        let thread_backend_failure = Arc::clone(&backend_failure);
        let thread_escape_hub = escape_hub;
        let thread_input_suppression = Arc::clone(&input_suppression.renderer);
        let reduced_cadence = remote_session || !motion.motion_enabled;
        let thread = thread::Builder::new()
            .name("dcc-cua-execution-fence".into())
            .spawn(move || {
                let _escape_hub = thread_escape_hub;
                let mut capture_registration = capture_registration;
                let result = run_fence(
                    target,
                    reduced_cadence,
                    &thread_stop,
                    &thread_active,
                    &thread_interrupted,
                    &runtime,
                    &ready_tx,
                    &thread_backend_failure,
                    &mut capture_registration,
                    &thread_input_suppression,
                );
                thread_active.store(false, Ordering::Release);
                thread_input_suppression.stop();
                if let Err(error) = result {
                    if let Ok(mut stored) = thread_backend_failure.lock() {
                        *stored = Some(FenceFailure::from(&error));
                    }
                    let _ = ready_tx.try_send(Err(error));
                }
            })
            .map_err(|error| {
                FenceError::Backend(format!("failed to start execution fence thread: {error}"))
            })?;
        drop(registration_gate);
        let ready = ready_rx.recv_timeout(startup_wait(FENCE_START_TIMEOUT));
        drop(cross_process_registration_gate);

        // The cross-process gate may be held for the full startup window. If
        // the user interrupted while we waited for it, do not report a
        // successfully started fence: run_fence signals readiness before it
        // checks the interrupt generation, so success here would leave an
        // interrupted fence marked ready. Fail with cleanup instead.
        if interrupt_generation_changed(generation, interrupt_generation()) {
            stop.store(true, Ordering::Release);
            let _ = thread.join();
            return Err(FenceError::Backend(
                "execution fence start was interrupted while acquiring capture exclusion".into(),
            ));
        }

        match ready {
            Ok(Ok(())) => Ok(Self {
                input_suppression,
                stop,
                active,
                interrupted,
                motion,
                backend_failure,
                thread: Some(thread),
            }),
            Ok(Err(error)) => {
                stop.store(true, Ordering::Release);
                let _ = thread.join();
                Err(error)
            }
            Err(error) => {
                stop.store(true, Ordering::Release);
                let _ = thread.join();
                Err(FenceError::Backend(format!(
                    "timed out while starting execution fence: {error}"
                )))
            }
        }
    }

    pub(super) fn status(&self) -> ExecutionFenceStatus {
        ExecutionFenceStatus {
            managed_by: "dcc-cua",
            stop_key: "Escape",
            interrupted: self.interrupted(),
            target_frame_visible: self.input_suppression.execution_frame_visible(),
            motion: self.motion,
        }
    }

    pub(super) fn interrupted(&self) -> bool {
        self.interrupted.load(Ordering::Acquire)
    }

    pub(super) fn failure(&self, interrupted: bool) -> Option<FenceFailure> {
        let failure = self.backend_failure.lock().map_or_else(
            |_| {
                Some(FenceFailure::from(&FenceError::Backend(
                    "execution fence error state is unavailable".into(),
                )))
            },
            |failure| failure.clone(),
        );
        let running = self.active.load(Ordering::Acquire);
        if interrupted
            || (failure.is_none() && running)
            || (running
                && failure
                    .as_ref()
                    .is_some_and(|failure| !failure.kind.is_session_fatal()))
        {
            return None;
        }
        failure.or_else(|| {
            Some(FenceFailure {
                kind: FenceFailureKind::Backend,
                message: "execution fence stopped unexpectedly".into(),
            })
        })
    }

    pub(super) fn capture_exclusion_source(&self) -> PlatformCaptureExclusionSource {
        PlatformCaptureExclusionSource {
            active: Arc::clone(&self.active),
            input_capture: Arc::clone(&self.input_suppression.input_capture),
        }
    }

    pub(super) fn input_suppression_source(&self) -> PlatformInputSuppressionSource {
        self.input_suppression.clone()
    }

    pub(super) fn begin_capture_exclusion(
        &self,
    ) -> Result<PlatformCaptureExclusionGuard, FenceError> {
        cooperative_capture::begin_capture(
            &self.input_suppression.input_capture,
            &self.active,
            false,
            None,
        )
    }
}

impl Drop for PlatformFence {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        self.input_suppression.renderer.stop();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

struct OverlayWindow(HWND, usize);

impl OverlayWindow {
    fn renderer_owns(window: HWND) -> bool {
        let mut pid = 0;
        let thread = unsafe { GetWindowThreadProcessId(window, Some(&mut pid)) };
        thread == unsafe { GetCurrentThreadId() } && pid == std::process::id()
    }

    fn new(window: HWND) -> Result<Self, FenceError> {
        if !Self::renderer_owns(window)
            || !unsafe { GetPropW(window, OVERLAY_INSTANCE_PROP) }
                .0
                .is_null()
        {
            return Err(FenceError::Backend(
                "new execution frame instance is not owned by its renderer".into(),
            ));
        }
        let instance = NEXT_OVERLAY_INSTANCE
            .fetch_update(Ordering::AcqRel, Ordering::Acquire, |value| {
                value.checked_add(1)
            })
            .map_err(|_| FenceError::Backend("execution frame instance tokens exhausted".into()));
        let allocated = instance.as_ref().ok().copied();
        let result = instance.and_then(|instance| {
            unsafe {
                SetPropW(
                    window,
                    OVERLAY_INSTANCE_PROP,
                    Some(HANDLE(instance as *mut _)),
                )
            }
            .map_err(|error| {
                FenceError::Backend(format!("bind owned execution frame instance: {error}"))
            })?;
            Ok(Self(window, instance))
        });
        let current = unsafe { GetPropW(window, OVERLAY_INSTANCE_PROP) }.0 as usize;
        if result.is_err()
            && Self::renderer_owns(window)
            && (current == 0 || allocated == Some(current))
        {
            let _ = unsafe { DestroyWindow(window) };
        }
        result
    }

    fn still_owned(&self) -> bool {
        Self::renderer_owns(self.0)
            && unsafe { GetPropW(self.0, OVERLAY_INSTANCE_PROP) }.0 as usize == self.1
    }
}

struct InputRendererLifetime<'a> {
    active: &'a AtomicBool,
    suppression: &'a owned_input_suppression::RendererSuppression,
}

impl Drop for InputRendererLifetime<'_> {
    fn drop(&mut self) {
        self.active.store(false, Ordering::Release);
        self.suppression.stop();
    }
}

impl Drop for OverlayWindow {
    fn drop(&mut self) {
        if !self.still_owned() {
            return;
        }
        let _ = unsafe { RemovePropW(self.0, OVERLAY_INSTANCE_PROP) };
        let _ = unsafe { DestroyWindow(self.0) };
    }
}

/// Hidden PMv2 window used to resolve the selected monitor's effective DPI.
pub(super) struct DpiProbeWindow(HWND);

impl DpiProbeWindow {
    pub(super) fn create(_awareness: &ThreadDpiAwareness) -> Result<Self, FenceError> {
        create_window(FRAME_CLASS, Some(frame_window_proc), "", 0).map(Self)
    }

    pub(super) const fn handle(&self) -> HWND {
        self.0
    }

    fn dpi_for_target(&self, target: HWND, target_rect: RECT) -> Option<u32> {
        if unsafe { IsWindowVisible(self.handle()).as_bool() } {
            return None;
        }
        let monitor = unsafe { MonitorFromWindow(target, MONITOR_DEFAULTTONEAREST) };
        if monitor.0.is_null() {
            return None;
        }
        let mut info = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if !unsafe { GetMonitorInfoW(monitor, &mut info) }.as_bool() {
            return None;
        }
        let (x, y) = dpi_probe_point(target_rect, info.rcMonitor);
        unsafe {
            SetWindowPos(
                self.handle(),
                None,
                x,
                y,
                0,
                0,
                SWP_NOACTIVATE | SWP_NOZORDER | SWP_NOSIZE,
            )
        }
        .ok()?;
        if unsafe { IsWindowVisible(self.handle()).as_bool() } {
            return None;
        }
        let dpi = unsafe { GetDpiForWindow(self.handle()) };
        (dpi > 0).then_some(dpi)
    }
}

impl Drop for DpiProbeWindow {
    fn drop(&mut self) {
        let _ = unsafe { DestroyWindow(self.handle()) };
    }
}

struct RegisteredKeyboardHook(HHOOK);

impl RegisteredKeyboardHook {
    fn install() -> Result<Self, String> {
        unsafe { SetWindowsHookExW(WH_KEYBOARD_LL, Some(low_level_keyboard_hook), None, 0) }
            .map(Self)
            .map_err(|error| format!("install Escape stop hook: {error}"))
    }
}

impl Drop for RegisteredKeyboardHook {
    fn drop(&mut self) {
        let _ = unsafe { UnhookWindowsHookEx(self.0) };
    }
}

struct RegisteredThreadTimer(usize);

impl RegisteredThreadTimer {
    fn install() -> Result<Self, String> {
        let timer = unsafe { SetTimer(None, 0, ESCAPE_HOOK_WATCHDOG_INTERVAL_MS, None) };
        if timer == 0 {
            return Err(format!(
                "install Escape hook watchdog timer: {}",
                windows::core::Error::from_win32()
            ));
        }
        Ok(Self(timer))
    }
}

impl Drop for RegisteredThreadTimer {
    fn drop(&mut self) {
        let _ = unsafe { KillTimer(None, self.0) };
    }
}

struct EscapeHub {
    active: Arc<AtomicBool>,
    stop_requested: Arc<AtomicBool>,
    thread_id: Arc<AtomicU32>,
    thread: Option<JoinHandle<()>>,
}

#[derive(Default)]
struct EscapeHubState {
    hub: Option<EscapeHub>,
    leases: usize,
}

struct EscapeHubLease {
    active: Arc<AtomicBool>,
}

struct FenceRuntime {
    hub_active: Arc<AtomicBool>,
    generation: u64,
}

impl EscapeHub {
    fn start() -> Result<Self, String> {
        let active = Arc::new(AtomicBool::new(false));
        let stop_requested = Arc::new(AtomicBool::new(false));
        let thread_id = Arc::new(AtomicU32::new(0));
        let thread_active = Arc::clone(&active);
        let worker_stop_requested = Arc::clone(&stop_requested);
        let worker_thread_id = Arc::clone(&thread_id);
        let (ready_tx, ready_rx) = std::sync::mpsc::sync_channel(1);
        let thread = thread::Builder::new()
            .name("dcc-cua-escape-hub".into())
            .spawn(move || {
                let result = run_escape_hub(
                    &thread_active,
                    &worker_stop_requested,
                    &worker_thread_id,
                    &ready_tx,
                );
                if let Err(error) = result {
                    let _ = ready_tx.try_send(Err(error));
                }
                thread_active.store(false, Ordering::Release);
            })
            .map_err(|error| format!("failed to start Escape hub: {error}"))?;
        match ready_rx.recv_timeout(startup_wait(Duration::from_secs(2))) {
            Ok(Ok(())) => Ok(Self {
                active,
                stop_requested,
                thread_id,
                thread: Some(thread),
            }),
            Ok(Err(error)) => {
                let _ = thread.join();
                Err(error)
            }
            Err(error) => {
                stop_requested.store(true, Ordering::Release);
                request_escape_hub_stop(thread_id.load(Ordering::Acquire));
                let _ = thread.join();
                Err(format!("timed out while starting Escape hub: {error}"))
            }
        }
    }

    fn stop(&mut self) {
        self.stop_requested.store(true, Ordering::Release);
        let thread_id = self.thread_id.swap(0, Ordering::AcqRel);
        let thread_is_running = self
            .thread
            .as_ref()
            .is_some_and(|thread| !thread.is_finished());
        if thread_is_running {
            request_escape_hub_stop(thread_id);
        }
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
        self.active.store(false, Ordering::Release);
    }
}

impl Drop for EscapeHub {
    fn drop(&mut self) {
        self.stop();
    }
}

impl EscapeHubLease {
    fn acquire() -> Result<Self, FenceError> {
        let state = ESCAPE_HUB_STATE.get_or_init(|| Mutex::new(EscapeHubState::default()));
        let mut state = state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let active = state
            .hub
            .as_ref()
            .is_some_and(|hub| hub.active.load(Ordering::Acquire));
        match escape_hub_acquire_action(state.hub.is_some(), active) {
            EscapeHubAcquireAction::Reuse => {}
            EscapeHubAcquireAction::Start | EscapeHubAcquireAction::Restart => {
                drop(state.hub.take());
                state.hub = Some(EscapeHub::start().map_err(FenceError::Backend)?);
            }
        }
        let active = Arc::clone(
            &state
                .hub
                .as_ref()
                .expect("Escape hub is initialized before leasing")
                .active,
        );
        state.leases = state
            .leases
            .checked_add(1)
            .ok_or_else(|| FenceError::Backend("Escape hub lease limit was exhausted".into()))?;
        ACTIVE_FENCES.fetch_add(1, Ordering::AcqRel);
        Ok(Self { active })
    }
}

impl Drop for EscapeHubLease {
    fn drop(&mut self) {
        let state = ESCAPE_HUB_STATE.get_or_init(|| Mutex::new(EscapeHubState::default()));
        let mut state = state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        debug_assert!(state.leases > 0, "Escape hub lease underflow");
        if state.leases == 0 {
            return;
        }
        let release = escape_hub_release_action(state.leases);
        state.leases -= 1;
        if ACTIVE_FENCES.fetch_sub(1, Ordering::AcqRel) == 1 {
            ESCAPE_DOWN.store(false, Ordering::Release);
        }
        if release == EscapeHubReleaseAction::Stop
            && let Some(hub) = state.hub.take()
        {
            drop(hub);
        }
    }
}

fn request_escape_hub_stop(thread_id: u32) {
    if thread_id != 0 {
        let _ = unsafe { PostThreadMessageW(thread_id, WM_QUIT, WPARAM(0), LPARAM(0)) };
    }
}

fn run_escape_hub(
    active: &AtomicBool,
    stop_requested: &AtomicBool,
    thread_id: &AtomicU32,
    ready: &std::sync::mpsc::SyncSender<Result<(), String>>,
) -> Result<(), String> {
    let mut message = MSG::default();
    let _ = unsafe { PeekMessageW(&mut message, None, 0, 0, PM_NOREMOVE) };
    thread_id.store(unsafe { GetCurrentThreadId() }, Ordering::Release);
    if stop_requested.load(Ordering::Acquire) {
        return Ok(());
    }
    let mut hook = RegisteredKeyboardHook::install()?;
    let watchdog = RegisteredThreadTimer::install()?;
    if stop_requested.load(Ordering::Acquire) {
        return Ok(());
    }
    active.store(true, Ordering::Release);
    ready
        .try_send(Ok(()))
        .map_err(|error| format!("signal Escape hub readiness: {error}"))?;
    loop {
        let result = unsafe { GetMessageW(&mut message, None, 0, 0) };
        if result.0 == -1 {
            return Err(format!(
                "read Escape hub message: {}",
                windows::core::Error::from_win32()
            ));
        }
        if result.0 == 0 {
            break;
        }
        if stop_requested.load(Ordering::Acquire) {
            break;
        }
        if message.message == WM_TIMER && message.wParam.0 == watchdog.0 {
            hook = RegisteredKeyboardHook::install()?;
            continue;
        }
        unsafe {
            let _ = TranslateMessage(&message);
            DispatchMessageW(&message);
        }
    }
    drop(hook);
    Ok(())
}

unsafe extern "system" fn low_level_keyboard_hook(
    code: i32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if code == HC_ACTION as i32 {
        let event = wparam.0 as u32;
        let keyboard = unsafe { (lparam.0 as *const KBDLLHOOKSTRUCT).as_ref() };
        if let Some(is_down) = keyboard.and_then(|keyboard| {
            escape_key_transition_for_active_fences(
                ACTIVE_FENCES.load(Ordering::Acquire),
                code,
                event,
                keyboard.vkCode,
                keyboard.flags.0,
            )
        }) {
            if is_down {
                if !ESCAPE_DOWN.swap(true, Ordering::AcqRel) {
                    broadcast_interrupt();
                }
            } else {
                ESCAPE_DOWN.store(false, Ordering::Release);
            }
            return LRESULT(1);
        }
    }
    unsafe { CallNextHookEx(None, code, wparam, lparam) }
}

pub(super) fn escape_key_transition_for_active_fences(
    active_fences: usize,
    code: i32,
    message: u32,
    virtual_key: u32,
    flags: u32,
) -> Option<bool> {
    if active_fences == 0 {
        return None;
    }
    escape_key_transition(code, message, virtual_key, flags)
}

pub(super) fn escape_key_transition(
    code: i32,
    message: u32,
    virtual_key: u32,
    flags: u32,
) -> Option<bool> {
    if code != HC_ACTION as i32
        || virtual_key != VK_ESCAPE.0 as u32
        || flags & LLKHF_INJECTED.0 != 0
    {
        return None;
    }
    match message {
        WM_KEYDOWN | WM_SYSKEYDOWN => Some(true),
        WM_KEYUP | WM_SYSKEYUP => Some(false),
        _ => None,
    }
}

pub(super) struct ThreadDpiAwareness {
    previous: DPI_AWARENESS_CONTEXT,
}

impl ThreadDpiAwareness {
    pub(super) fn enter() -> Result<Self, FenceError> {
        let previous =
            unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
        if previous.0.is_null() {
            return Err(FenceError::Backend(
                "Windows refused per-monitor-v2 DPI awareness for the execution fence thread"
                    .into(),
            ));
        }
        Ok(Self { previous })
    }
}

impl Drop for ThreadDpiAwareness {
    fn drop(&mut self) {
        let _ = unsafe { SetThreadDpiAwarenessContext(self.previous) };
    }
}

fn is_remote_session() -> bool {
    unsafe { GetSystemMetrics(SM_REMOTESESSION) != 0 }
}

pub(super) const fn adaptive_frame_interval(
    changed: bool,
    stationary_frames: u8,
    reduced_cadence: bool,
) -> Duration {
    if changed || stationary_frames < STATIONARY_BACKOFF_THRESHOLD {
        FRAME_INTERVAL
    } else if reduced_cadence {
        FRAME_INTERVAL_REMOTE_STATIONARY
    } else {
        FRAME_INTERVAL_STATIONARY
    }
}

fn system_animation_preference() -> Option<bool> {
    let mut enabled = BOOL(1);
    unsafe {
        SystemParametersInfoW(
            SPI_GETCLIENTAREAANIMATION,
            0,
            Some((&raw mut enabled).cast()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
    }
    .ok()
    .map(|()| enabled.as_bool())
}

#[allow(clippy::too_many_arguments)]
fn run_fence(
    target: FenceTarget,
    reduced_cadence: bool,
    stop: &AtomicBool,
    active: &AtomicBool,
    interrupted: &AtomicBool,
    runtime: &FenceRuntime,
    ready: &std::sync::mpsc::SyncSender<Result<(), FenceError>>,
    rendering_failure: &Mutex<Option<FenceFailure>>,
    capture_registration: &mut capture_exclusion::Registration<'_>,
    input_suppression: &owned_input_suppression::RendererSuppression,
) -> Result<(), FenceError> {
    let dpi_awareness = ThreadDpiAwareness::enter()?;
    let target_window = HWND(target.window_handle as *mut core::ffi::c_void);
    validate_target(target_window, target.process_id)?;
    input_suppression.bind_thread(unsafe { GetCurrentThreadId() });
    let mut execution_frame = match execution_frame::ExecutionFrame::new() {
        Ok(frame) => Some(frame),
        Err(error) => {
            if let Ok(mut stored) = rendering_failure.lock() {
                *stored = Some(FenceFailure::from(&FenceError::Rendering(
                    error.to_string(),
                )));
            }
            None
        }
    };
    let _input_lifetime = InputRendererLifetime {
        active,
        suppression: input_suppression,
    };
    let dpi_probe = DpiProbeWindow::create(&dpi_awareness).ok();
    let _ = read_target_geometry(target_window, dpi_probe.as_ref())?;
    let _ = read_monitor_geometry(target_window)?;

    active.store(true, Ordering::Release);
    ready.try_send(Ok(())).map_err(|error| {
        FenceError::Backend(format!("signal execution fence readiness: {error}"))
    })?;

    let mut cursor_exclusion = capture_exclusion::CursorSuppression::default();
    let mut anim_layer = animation_layer::AnimationLayerState::new(reduced_cadence);
    let mut last_state: Option<(TargetPresentationPolicy, Option<TargetGeometry>, bool, bool)> =
        None;
    let mut stationary_frames: u8 = 0;
    while !stop.load(Ordering::Acquire) {
        if !runtime.hub_active.load(Ordering::Acquire) {
            return Err(FenceError::Backend("Escape hub stopped".into()));
        }
        if interrupt_generation_changed(runtime.generation, interrupt_generation()) {
            interrupted.store(true, Ordering::Release);
            stop.store(true, Ordering::Release);
            break;
        }
        validate_target(target_window, target.process_id)?;
        let presentation = current_target_presentation(target_window);
        let next_target = if presentation.is_visible() {
            Some(read_target_geometry(target_window, dpi_probe.as_ref())?)
        } else {
            None
        };
        let active_target =
            next_target.filter(|_| presentation == TargetPresentationPolicy::ExactTargetForeground);
        let suppressed = last_state
            .as_ref()
            .is_some_and(|(_, _, input_hidden, capture_hidden)| *input_hidden || *capture_hidden);
        let visual_state = if suppressed {
            animation_layer::LayerVisualState::Paused
        } else if active_target.is_some() {
            animation_layer::LayerVisualState::Acting
        } else if presentation.is_visible() {
            animation_layer::LayerVisualState::Observing
        } else {
            animation_layer::LayerVisualState::Hidden
        };
        let geom_sig = active_target.map(|g| (g.x, g.y, g.width, g.height, g.dpi));
        let layer_plan = anim_layer.tick(visual_state, geom_sig);
        let exposure = match execution_frame.as_mut() {
            Some(frame) => {
                let exp = frame.update(target_window, active_target)?;
                if exp.is_some()
                    && let Some(alpha) = layer_plan.update_compositor_alpha
                {
                    frame.set_compositor_alpha(alpha)?;
                }
                exp
            }
            None => None,
        };
        *input_suppression
            .execution_frame
            .lock()
            .map_err(|_| FenceError::Backend("execution frame state is unavailable".into()))? =
            exposure;
        let owned_input_hidden = input_suppression.hide_if_requested(|| true)?;
        let capture_hidden =
            capture_exclusion::hide_and_acknowledge(capture_registration, &mut cursor_exclusion);
        let current_state = (
            presentation,
            next_target,
            owned_input_hidden,
            capture_hidden,
        );
        let changed = last_state.as_ref() != Some(&current_state);
        last_state = Some(current_state);
        if changed {
            stationary_frames = 0;
        } else {
            stationary_frames = stationary_frames.saturating_add(1);
        }
        let interval = adaptive_frame_interval(changed, stationary_frames, reduced_cadence);
        frame_wait::wait_for_frame(stop, interrupted, runtime, interval)?;
    }
    Ok(())
}

fn validate_target(window: HWND, expected_pid: u32) -> Result<(), FenceError> {
    if !unsafe { IsWindow(Some(window)).as_bool() } {
        return Err(FenceError::InvalidTarget(
            "control target window no longer exists".into(),
        ));
    }
    let mut actual_pid = 0;
    unsafe { GetWindowThreadProcessId(window, Some(&mut actual_pid)) };
    if actual_pid != expected_pid {
        return Err(FenceError::InvalidTarget(
            "control target window changed process ownership".into(),
        ));
    }
    Ok(())
}

fn create_window(
    class_name: PCWSTR,
    procedure: WNDPROC,
    title: &str,
    alpha: u8,
) -> Result<HWND, FenceError> {
    register_class(class_name, procedure)?;
    let instance = unsafe { GetModuleHandleW(None) }
        .map_err(|error| FenceError::Backend(format!("resolve module handle: {error}")))?;
    let title = wide(title);
    let window = unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE(
                WS_EX_TOOLWINDOW.0 | WS_EX_NOACTIVATE.0 | WS_EX_TRANSPARENT.0 | WS_EX_LAYERED.0,
            ),
            class_name,
            PCWSTR(title.as_ptr()),
            WINDOW_STYLE(WS_POPUP.0),
            0,
            0,
            1,
            1,
            None,
            None,
            Some(instance.into()),
            None,
        )
    }
    .map_err(|error| FenceError::Backend(format!("create execution frame window: {error}")))?;
    if let Err(error) = unsafe { SetLayeredWindowAttributes(window, COLORREF(0), alpha, LWA_ALPHA) }
    {
        let _ = unsafe { DestroyWindow(window) };
        return Err(FenceError::Backend(format!(
            "set execution frame opacity: {error}"
        )));
    }
    Ok(window)
}

fn register_class(class_name: PCWSTR, procedure: WNDPROC) -> Result<(), FenceError> {
    let instance = unsafe { GetModuleHandleW(None) }
        .map_err(|error| FenceError::Backend(format!("resolve module handle: {error}")))?;
    let class = WNDCLASSW {
        lpfnWndProc: procedure,
        hInstance: instance.into(),
        lpszClassName: class_name,
        ..Default::default()
    };
    let atom = unsafe { RegisterClassW(&class) };
    if atom == 0 {
        let error = windows::core::Error::from_win32();
        if error.code()
            != HRESULT::from_win32(windows::Win32::Foundation::ERROR_CLASS_ALREADY_EXISTS.0)
        {
            return Err(FenceError::Backend(format!(
                "register execution frame window class: {error}"
            )));
        }
    }
    Ok(())
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct TargetGeometry {
    pub(super) x: i32,
    pub(super) y: i32,
    pub(super) width: i32,
    pub(super) height: i32,
    pub(super) dpi: u32,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct MonitorGeometry {
    pub(super) left: i32,
    pub(super) top: i32,
    pub(super) right: i32,
    pub(super) bottom: i32,
    pub(super) work_left: i32,
    pub(super) work_top: i32,
    pub(super) work_right: i32,
    pub(super) work_bottom: i32,
}

fn read_target_geometry(
    target: HWND,
    dpi_probe: Option<&DpiProbeWindow>,
) -> Result<TargetGeometry, FenceError> {
    let mut window_rect = RECT::default();
    unsafe { GetWindowRect(target, &mut window_rect) }
        .map_err(|error| FenceError::Backend(format!("read target bounds: {error}")))?;
    let mut extended_frame = RECT::default();
    let extended_frame = unsafe {
        DwmGetWindowAttribute(
            target,
            DWMWA_EXTENDED_FRAME_BOUNDS,
            (&raw mut extended_frame).cast(),
            std::mem::size_of::<RECT>() as u32,
        )
    }
    .ok()
    .map(|()| extended_frame);
    let target_rect = visible_target_rect(window_rect, extended_frame);
    let probe_dpi = dpi_probe.and_then(|probe| probe.dpi_for_target(target, target_rect));
    let dpi = resolve_indicator_dpi(probe_dpi, unsafe { GetDpiForWindow(target) });
    if target_rect.right <= target_rect.left || target_rect.bottom <= target_rect.top {
        return Err(FenceError::InvalidTarget(
            "control target window has empty bounds".into(),
        ));
    }
    Ok(TargetGeometry {
        x: target_rect.left,
        y: target_rect.top,
        width: target_rect.right - target_rect.left,
        height: target_rect.bottom - target_rect.top,
        dpi,
    })
}

pub(super) fn resolve_indicator_dpi(
    controlled_probe_dpi: Option<u32>,
    target_window_dpi: u32,
) -> u32 {
    controlled_probe_dpi
        .filter(|dpi| *dpi > 0)
        .unwrap_or(target_window_dpi)
        .max(96)
}

pub(super) fn dpi_probe_point(target_rect: RECT, monitor_rect: RECT) -> (i32, i32) {
    let intersection_left = target_rect.left.max(monitor_rect.left);
    let intersection_top = target_rect.top.max(monitor_rect.top);
    let intersection_right = target_rect.right.min(monitor_rect.right);
    let intersection_bottom = target_rect.bottom.min(monitor_rect.bottom);
    let (left, top, right, bottom) =
        if intersection_right > intersection_left && intersection_bottom > intersection_top {
            (
                intersection_left,
                intersection_top,
                intersection_right,
                intersection_bottom,
            )
        } else {
            (
                monitor_rect.left,
                monitor_rect.top,
                monitor_rect.right,
                monitor_rect.bottom,
            )
        };
    (left + (right - left) / 2, top + (bottom - top) / 2)
}

pub(super) fn visible_target_rect(fallback: RECT, extended_frame: Option<RECT>) -> RECT {
    extended_frame
        .filter(|bounds| bounds.right > bounds.left && bounds.bottom > bounds.top)
        .unwrap_or(fallback)
}

fn read_monitor_geometry(target: HWND) -> Result<MonitorGeometry, FenceError> {
    let monitor = unsafe { MonitorFromWindow(target, MONITOR_DEFAULTTONEAREST) };
    let mut info = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    if !unsafe { GetMonitorInfoW(monitor, &mut info) }.as_bool() {
        return Err(FenceError::Backend(format!(
            "read target monitor: {}",
            windows::core::Error::from_win32()
        )));
    }
    Ok(MonitorGeometry {
        left: info.rcMonitor.left,
        top: info.rcMonitor.top,
        right: info.rcMonitor.right,
        bottom: info.rcMonitor.bottom,
        work_left: info.rcWork.left,
        work_top: info.rcWork.top,
        work_right: info.rcWork.right,
        work_bottom: info.rcWork.bottom,
    })
}

unsafe extern "system" fn frame_window_proc(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if let Some(result) = overlay_input_result(message) {
        return result;
    }
    if message != WM_PAINT {
        return unsafe { DefWindowProcW(window, message, wparam, lparam) };
    }
    let mut paint = PAINTSTRUCT::default();
    let device = unsafe { BeginPaint(window, &raw mut paint) };
    if !device.0.is_null() {
        let mut bounds = RECT::default();
        let _ = unsafe { GetClientRect(window, &raw mut bounds) };
        let brush = unsafe { CreateSolidBrush(ACTION_COLOR) };
        let _ = unsafe { FillRect(device, &bounds, brush) };
        let _ = unsafe { DeleteObject(HGDIOBJ(brush.0)) };
    }
    let _ = unsafe { EndPaint(window, &paint) };
    LRESULT(0)
}

pub(super) fn overlay_input_result(message: u32) -> Option<LRESULT> {
    match message {
        WM_NCHITTEST => Some(LRESULT(HTTRANSPARENT as isize)),
        WM_MOUSEACTIVATE => Some(LRESULT(MA_NOACTIVATE as isize)),
        _ => None,
    }
}

fn scale(value: i32, dpi: u32) -> i32 {
    ((i64::from(value) * i64::from(dpi) + 48) / 96) as i32
}

fn wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain(std::iter::once(0)).collect()
}

#[cfg(test)]
mod tests;
