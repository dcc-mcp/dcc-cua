//! Final physical mutation boundaries for an immutable, actually captured HWND.
//! No activation, upstream input delegation, semantic provider or fallback.
#![allow(clippy::result_large_err)]

mod capture_popup;
mod drag_pacing;
use drag_pacing::Backpressure;
pub use drag_pacing::DragFeedback;
mod diagnostic;
pub use capture_popup::{
    send_guarded_capture_popup_keypress, send_guarded_capture_popup_text,
    send_guarded_capture_popup_text_with_delay,
};
use diagnostic::RejectedFenceDiagnostic;
use serde::Serialize;
use std::time::{Duration, Instant};
use thiserror::Error;
use windows_sys::Win32::Foundation::RECT;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE, KEYBDINPUT, KEYEVENTF_KEYUP,
    KEYEVENTF_UNICODE, MOUSEEVENTF_HWHEEL, MOUSEEVENTF_WHEEL, MOUSEINPUT, SendInput, VK_RETURN,
    VK_TAB,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    ClipCursor, GetClipCursor, GetSystemMetrics, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN,
    SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN, SetCursorPos,
};

use crate::{
    ExactWindowNativeState, ExactWindowPixelEvidence, ExactWindowPixelInstanceEvidence, UiaError,
    UiaTarget, WindowsPointerButton, exact_window_native_state,
    input::{
        click_input_batch, keyboard::modifier_name, keyboard_input, modifier_virtual_key,
        virtual_key,
    },
    visible_capture::{ThreadDpiAwarenessGuard, physical_rectangle_within_desktop},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WindowsPhysicalInputFence {
    pub target: UiaTarget,
    pub native_instance: ExactWindowPixelInstanceEvidence,
    pub native_window_bounds: [i32; 4],
    pub native_visible_bounds: [i32; 4],
    pub window_dpi: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum WindowsPhysicalInputFailureReason {
    InvalidRequest,
    TargetUnavailable,
    InstanceChanged,
    BoundsChanged,
    DpiChanged,
    TargetHidden,
    TargetMinimized,
    TargetNotForeground,
    TargetOccluded,
    PointOutsideTarget,
    TargetOutsideDesktop,
    DesktopUnavailable,
    InjectionIncomplete,
    /// At least one inserted modifier key has no confirmed release.
    ModifierReleaseIncomplete,
    Interrupted,
    ExecutionFrameUnavailable,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum WindowsGuardedInputOperation {
    Click,
    Scroll,
    Drag,
    Keypress,
    KeySequence,
    Text,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct KeySequenceTiming {
    pub steps: usize,
    /// From the first chord's foreground check through the last insertion.
    pub dispatch_ms: u64,
    /// Wall time spent in inter-chord sleeps, including scheduler delays.
    pub inter_step_wait_ms: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct WindowsGuardedInputOutcome {
    pub operation: WindowsGuardedInputOperation,
    /// Successful native insertions on the recording clock. Never serialize
    /// physical coordinates into a normal action receipt or retain text.
    #[serde(skip)]
    pub native_batches: Vec<(u64, Option<(i32, i32)>)>,
    pub mutation_attempted: bool,
    pub cursor_move_attempted: bool,
    pub cursor_move_succeeded: bool,
    pub requested_events: u32,
    pub inserted_events: u32,
    pub cleanup_requested_events: u32,
    pub cleanup_inserted_events: u32,
    pub delivery_completed: bool,
    pub post_dispatch_validated: bool,
    pub fresh_observation_required: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub key_sequence_timing: Option<KeySequenceTiming>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub drag_feedback: Option<DragFeedback>,
}

impl WindowsGuardedInputOutcome {
    fn new(operation: WindowsGuardedInputOperation) -> Self {
        Self {
            operation,
            native_batches: Vec::new(),
            mutation_attempted: false,
            cursor_move_attempted: false,
            cursor_move_succeeded: false,
            requested_events: 0,
            inserted_events: 0,
            cleanup_requested_events: 0,
            cleanup_inserted_events: 0,
            delivery_completed: false,
            post_dispatch_validated: false,
            fresh_observation_required: true,
            key_sequence_timing: None,
            drag_feedback: None,
        }
    }
}

#[derive(Clone, Debug, Error, Serialize)]
#[error("guarded physical input failed: {reason:?}")]
pub struct WindowsGuardedInputError {
    pub reason: WindowsPhysicalInputFailureReason,
    pub outcome: WindowsGuardedInputOutcome,
    /// Catalog names of modifiers whose release was not inserted, in press order.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub held_modifiers: Vec<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub native_input_fence:
        Option<Box<dcc_cua_protocol::native_input_diagnostic::NativeInputFenceDiagnostic>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub visibility_failure: Option<Box<crate::VisibleWindowCaptureDiagnostic>>,
    #[serde(skip)]
    pub native_capture_popup: Option<Box<crate::NativeCapturePopupInputDiagnostic>>,
    /// Fixed, content-free explanation from the failed physical check.
    #[serde(skip)]
    pub overlap_refusal: Option<&'static str>,
}

impl WindowsGuardedInputError {
    #[must_use]
    pub const fn is_pre_dispatch(&self) -> bool {
        !self.outcome.mutation_attempted
    }
}

type Reason = WindowsPhysicalInputFailureReason;

fn point_inside(point: (i32, i32), bounds: [i32; 4]) -> bool {
    bounds[2] > 0
        && bounds[3] > 0
        && point.0 >= bounds[0]
        && point.1 >= bounds[1]
        && i64::from(point.0) < i64::from(bounds[0]) + i64::from(bounds[2])
        && i64::from(point.1) < i64::from(bounds[1]) + i64::from(bounds[3])
}

// The same validator is used by the production final boundary and injected tests.
fn validate_physical_metadata(
    fence: WindowsPhysicalInputFence,
    evidence: ExactWindowPixelEvidence,
    state: ExactWindowNativeState,
    desktop: [i32; 4],
    point: Option<(i32, i32)>,
    point_unobscured: bool,
) -> Result<(), Reason> {
    validate_physical_metadata_with_keyboard_overlay(
        fence,
        evidence,
        state,
        desktop,
        point,
        point_unobscured,
        false,
    )
}

fn validate_physical_metadata_with_keyboard_overlay(
    fence: WindowsPhysicalInputFence,
    evidence: ExactWindowPixelEvidence,
    state: ExactWindowNativeState,
    desktop: [i32; 4],
    point: Option<(i32, i32)>,
    point_unobscured: bool,
    keyboard_pass_through: bool,
) -> Result<(), Reason> {
    if fence.target.process_id == 0
        || fence.target.window_handle == 0
        || fence.native_instance.process_creation_time_100ns == 0
        || fence.native_instance.window_thread_id == 0
        || fence.window_dpi == 0
        || fence.native_window_bounds[2] <= 4
        || fence.native_window_bounds[3] <= 4
        || fence.native_visible_bounds[2] <= 4
        || fence.native_visible_bounds[3] <= 4
    {
        return Err(Reason::InvalidRequest);
    }
    if evidence.process_id != fence.target.process_id
        || evidence.window_handle != fence.target.window_handle
        || state.process_id != fence.target.process_id
        || state.window_handle != fence.target.window_handle
        || evidence.instance != fence.native_instance
        || state.instance != fence.native_instance
    {
        return Err(Reason::InstanceChanged);
    }
    if evidence.bounds != fence.native_window_bounds
        || state.bounds != Some(fence.native_window_bounds)
        || evidence.visible_bounds != fence.native_visible_bounds
        || state.visible_bounds != Some(fence.native_visible_bounds)
    {
        return Err(Reason::BoundsChanged);
    }
    if evidence.dpi != fence.window_dpi || state.dpi != fence.window_dpi {
        return Err(Reason::DpiChanged);
    }
    if evidence.minimized || state.minimized {
        return Err(Reason::TargetMinimized);
    }
    if !evidence.visible || !state.visible {
        return Err(Reason::TargetHidden);
    }
    if !state.foreground {
        return Err(Reason::TargetNotForeground);
    }
    let root_overlap = evidence
        .visibility_failure
        .is_some_and(|proof| proof.reason == crate::VisibleWindowCaptureReason::RootOverlap);
    let proven_point = point_unobscured && root_overlap;
    let proven_keyboard = keyboard_pass_through && root_overlap;
    let visible = if point.is_some() {
        point_unobscured && (evidence.unobscured || proven_point)
    } else {
        evidence.unobscured || proven_keyboard
    };
    if !visible {
        return Err(Reason::TargetOccluded);
    }
    if !physical_rectangle_within_desktop(evidence.visible_bounds, desktop) {
        return Err(Reason::TargetOutsideDesktop);
    }
    if point.is_some_and(|point| {
        !point_inside(point, fence.native_window_bounds)
            || !point_inside(point, evidence.visible_bounds)
            || !point_inside(point, desktop)
    }) {
        return Err(Reason::PointOutsideTarget);
    }
    Ok(())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Event {
    Key(u16, bool),
    Unicode(u16, bool),
    Mouse(WindowsPointerButton, bool),
    Move(i32, i32),
    Wheel(i32, bool),
}

impl Event {
    fn release(self) -> Option<Self> {
        match self {
            Self::Key(key, false) => Some(Self::Key(key, true)),
            Self::Unicode(unit, false) => Some(Self::Unicode(unit, true)),
            Self::Mouse(button, false) => Some(Self::Mouse(button, true)),
            _ => None,
        }
    }
    fn is_release(self) -> bool {
        matches!(
            self,
            Self::Key(_, true) | Self::Unicode(_, true) | Self::Mouse(_, true)
        )
    }
}

#[derive(Clone, Copy)]
struct MutationReceipt {
    requested: u32,
    inserted: u32,
    cursor_attempted: bool,
    cursor_succeeded: bool,
}

// No wait, conversion or other callback may be placed between check and dispatch.
fn final_physical_boundary<T>(
    cleanup_only: bool,
    releases_only: bool,
    check: impl FnOnce() -> Result<(), Reason>,
    dispatch: impl FnOnce() -> T,
) -> Result<T, Reason> {
    if cleanup_only {
        if !releases_only {
            return Err(Reason::InvalidRequest);
        }
    } else {
        check()?;
    }
    Ok(dispatch())
}

trait InputBackend {
    fn capture_popup_rejection(&self) -> Option<crate::NativeCapturePopupInputDiagnostic> {
        None
    }

    fn rejection_diagnostic(&self) -> Option<RejectedFenceDiagnostic> {
        None
    }
    fn preflight(
        &mut self,
        fence: WindowsPhysicalInputFence,
        points: &[(i32, i32)],
    ) -> Result<(), Reason> {
        for &point in points {
            self.check(fence, Some(point))?;
        }
        Ok(())
    }
    fn check(
        &mut self,
        fence: WindowsPhysicalInputFence,
        point: Option<(i32, i32)>,
    ) -> Result<(), Reason>;
    fn check_final(
        &mut self,
        fence: WindowsPhysicalInputFence,
        point: Option<(i32, i32)>,
    ) -> Result<(), Reason> {
        self.check(fence, point)
    }
    fn mutate(
        &mut self,
        fence: WindowsPhysicalInputFence,
        point: Option<(i32, i32)>,
        events: &[Event],
        cursor: Option<(i32, i32)>,
        cleanup_only: bool,
    ) -> Result<MutationReceipt, Reason>;
    fn interrupted(&mut self) -> bool;
    fn elapsed_ms(&self) -> u64;
    fn pause(&mut self, milliseconds: u64);
    /// Whether a modifier virtual key is already physically held by the user.
    /// Native backends use `GetAsyncKeyState`; test backends can inject state.
    fn modifier_already_down(&mut self, _key: u16) -> bool {
        false
    }
}

struct NativeBackend<G, I> {
    gate: G,
    interrupted: I,
    started: Instant,
    timer: crate::cadence::HighResTimer,
    rejection: Option<RejectedFenceDiagnostic>,
}

#[allow(clippy::too_many_arguments)]
fn check_physical_fence_with_pre_gate(
    fence: WindowsPhysicalInputFence,
    point: Option<(i32, i32)>,
    pre_proof_gate: bool,
    mut gate: impl FnMut() -> Result<(), UiaError>,
    mut interrupted: impl FnMut() -> bool,
    read_proof: impl FnOnce() -> Result<(ExactWindowPixelEvidence, bool, bool), Reason>,
    read_desktop: impl FnOnce() -> [i32; 4],
    read_final_state: impl FnOnce() -> Result<ExactWindowNativeState, Reason>,
) -> Result<(), Reason> {
    if interrupted() {
        return Err(Reason::Interrupted);
    }
    if pre_proof_gate {
        gate().map_err(|_| Reason::DesktopUnavailable)?;
    }
    let (evidence, point_unobscured, keyboard_pass_through) = read_proof()?;
    gate().map_err(|_| Reason::DesktopUnavailable)?;
    let desktop = read_desktop();
    // This full native identity/physical state read follows proof enumeration.
    let state = read_final_state()?;
    if interrupted() {
        return Err(Reason::Interrupted);
    }
    validate_physical_metadata_with_keyboard_overlay(
        fence,
        evidence,
        state,
        desktop,
        point,
        point_unobscured,
        keyboard_pass_through,
    )
}

impl<G: FnMut() -> Result<(), UiaError>, I: FnMut() -> bool> NativeBackend<G, I> {
    fn check_route(
        &mut self,
        fence: WindowsPhysicalInputFence,
        points: &[(i32, i32)],
        _force_full_proof: bool,
    ) -> Result<(), Reason> {
        // Point delivery requires fresh native recipient evidence. Full-window
        // keyboard visibility and capture redactions remain independent.
        let point = points.first().copied();
        if points.iter().any(|&p| {
            !point_inside(p, fence.native_window_bounds)
                || !point_inside(p, fence.native_visible_bounds)
        }) {
            return Err(Reason::PointOutsideTarget);
        }
        // Keyboard injection must re-enumerate the target's full proof at the
        // mutation boundary. A TTL cache cannot prove that a new inactive
        // window has not covered the target between checks.
        let mut diagnostic = None;
        let result = check_physical_fence_with_pre_gate(
            fence,
            point,
            true,
            &mut self.gate,
            &mut self.interrupted,
            || {
                let (evidence, hit, keyboard_pass_through) =
                    crate::visible_capture::exact_evidence_for_input(
                        fence.target.process_id,
                        fence.target.window_handle,
                        points,
                    )
                    .map_err(|_| Reason::TargetUnavailable)?;
                let mut sample = RejectedFenceDiagnostic::new(
                    fence,
                    hit.as_ref().map(|(p, _)| *p).or(point),
                    evidence,
                );
                let visible = hit.as_ref().is_some_and(|(_, proof)| proof.visible);
                if let Some((_, proof)) = hit {
                    sample.attach_point(proof);
                }
                diagnostic = Some(sample);
                Ok((evidence, visible, keyboard_pass_through))
            },
            || unsafe {
                [
                    GetSystemMetrics(SM_XVIRTUALSCREEN),
                    GetSystemMetrics(SM_YVIRTUALSCREEN),
                    GetSystemMetrics(SM_CXVIRTUALSCREEN),
                    GetSystemMetrics(SM_CYVIRTUALSCREEN),
                ]
            },
            || {
                exact_window_native_state(fence.target.process_id, fence.target.window_handle)
                    .map_err(|_| Reason::TargetUnavailable)
            },
        );
        if result.is_ok() {
            self.rejection = None;
        } else {
            self.rejection = diagnostic;
        }
        result
    }
}

impl<G: FnMut() -> Result<(), UiaError>, I: FnMut() -> bool> InputBackend for NativeBackend<G, I> {
    fn rejection_diagnostic(&self) -> Option<RejectedFenceDiagnostic> {
        self.rejection.clone()
    }

    fn check(
        &mut self,
        fence: WindowsPhysicalInputFence,
        point: Option<(i32, i32)>,
    ) -> Result<(), Reason> {
        self.check_route(fence, point.as_slice(), false)
    }

    fn check_final(
        &mut self,
        fence: WindowsPhysicalInputFence,
        point: Option<(i32, i32)>,
    ) -> Result<(), Reason> {
        self.check_route(fence, point.as_slice(), true)
    }

    fn preflight(
        &mut self,
        fence: WindowsPhysicalInputFence,
        points: &[(i32, i32)],
    ) -> Result<(), Reason> {
        self.check_route(fence, points, true)
    }

    fn mutate(
        &mut self,
        fence: WindowsPhysicalInputFence,
        point: Option<(i32, i32)>,
        events: &[Event],
        cursor: Option<(i32, i32)>,
        cleanup_only: bool,
    ) -> Result<MutationReceipt, Reason> {
        // A held drag emits standalone moves. Preserve them under UI thread
        // pressure; click batches still use their original move/down/up flags.
        // Convert before the fence and avoid heap allocations for all chords
        // and click batches (<= 8 events) on the hot keystroke path.
        let mut inline_buf: [INPUT; 8] = unsafe { std::mem::zeroed() };
        let heap_buf: Vec<INPUT>;
        let inputs: &[INPUT] = match events {
            [Event::Move(x, y)] => {
                inline_buf[0] = crate::input::drag_waypoint((*x, *y));
                &inline_buf[..1]
            }
            _ if events.len() <= inline_buf.len() => {
                for (slot, &event) in inline_buf.iter_mut().zip(events.iter()) {
                    *slot = native_event(event);
                }
                &inline_buf[..events.len()]
            }
            _ => {
                heap_buf = events.iter().copied().map(native_event).collect::<Vec<_>>();
                &heap_buf
            }
        };
        let pin_click_point = match events {
            [
                Event::Move(x, y),
                Event::Mouse(_, false),
                Event::Mouse(_, true),
            ] => Some((*x, *y)),
            _ => None,
        };
        let releases_only =
            cursor.is_none() && !events.is_empty() && events.iter().all(|event| event.is_release());
        // Prepare INPUT packets before the last fence. Dispatch contains only
        // the one OS mutation, so the checker cannot precede conversion/waits.
        final_physical_boundary(
            cleanup_only,
            releases_only,
            || self.check(fence, point),
            || match cursor {
                Some((x, y)) => MutationReceipt {
                    requested: 0,
                    inserted: 0,
                    cursor_attempted: true,
                    cursor_succeeded: unsafe { SetCursorPos(x, y) } != 0,
                },
                None => {
                    // RAII 1px cursor pin during a click SendInput batch prevents
                    // micro-drift from moving the pointer off target mid-click.
                    struct PointerPinGuard {
                        pinned: bool,
                        previous: RECT,
                    }
                    impl Drop for PointerPinGuard {
                        fn drop(&mut self) {
                            if self.pinned {
                                unsafe {
                                    ClipCursor(&self.previous);
                                }
                            }
                        }
                    }
                    let _pin = pin_click_point.map(|(x, y)| {
                        let rect = RECT {
                            left: x,
                            top: y,
                            right: x.saturating_add(1),
                            bottom: y.saturating_add(1),
                        };
                        let mut previous = RECT::default();
                        let had_previous = unsafe { GetClipCursor(&mut previous) } != 0;
                        PointerPinGuard {
                            pinned: unsafe { ClipCursor(&rect) } != 0,
                            previous: if had_previous {
                                previous
                            } else {
                                RECT {
                                    left: unsafe { GetSystemMetrics(SM_XVIRTUALSCREEN) },
                                    top: unsafe { GetSystemMetrics(SM_YVIRTUALSCREEN) },
                                    right: unsafe { GetSystemMetrics(SM_XVIRTUALSCREEN) }
                                        + unsafe { GetSystemMetrics(SM_CXVIRTUALSCREEN) },
                                    bottom: unsafe { GetSystemMetrics(SM_YVIRTUALSCREEN) }
                                        + unsafe { GetSystemMetrics(SM_CYVIRTUALSCREEN) },
                                }
                            },
                        }
                    });
                    let requested = inputs.len() as u32;
                    let inserted = unsafe {
                        SendInput(
                            requested,
                            inputs.as_ptr(),
                            std::mem::size_of::<INPUT>() as i32,
                        )
                    };
                    MutationReceipt {
                        requested,
                        inserted,
                        cursor_attempted: false,
                        cursor_succeeded: false,
                    }
                }
            },
        )
    }

    fn interrupted(&mut self) -> bool {
        (self.interrupted)()
    }
    fn elapsed_ms(&self) -> u64 {
        self.started
            .elapsed()
            .as_millis()
            .try_into()
            .unwrap_or(u64::MAX)
    }
    fn pause(&mut self, milliseconds: u64) {
        self.timer.sleep_ms(milliseconds);
    }

    fn modifier_already_down(&mut self, key: u16) -> bool {
        // GetAsyncKeyState indexes the low-byte virtual key, so a held left or
        // right modifier is reported for both its side-specific and generic VK.
        let key = i32::from(key & 0xff);
        (unsafe { GetAsyncKeyState(key) }) as u16 & 0x8000 != 0
    }
}

fn native_event(event: Event) -> INPUT {
    match event {
        Event::Key(key, up) => keyboard_input(key, up),
        Event::Unicode(unit, up) => INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: 0,
                    wScan: unit,
                    dwFlags: KEYEVENTF_UNICODE | if up { KEYEVENTF_KEYUP } else { 0 },
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        },
        Event::Wheel(delta, horizontal) => INPUT {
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
                    dwExtraInfo: 0,
                },
            },
        },
        Event::Move(x, y) => click_input_batch((x, y), "left")[0],
        Event::Mouse(button, up) => click_input_batch(
            (0, 0),
            match button {
                WindowsPointerButton::Left => "left",
                WindowsPointerButton::Right => "right",
                WindowsPointerButton::Middle => "middle",
            },
        )[if up { 2 } else { 1 }],
    }
}

struct Transaction<'a, B> {
    backend: &'a mut B,
    fence: WindowsPhysicalInputFence,
    point: Option<(i32, i32)>,
    outcome: WindowsGuardedInputOutcome,
    pending_releases: Vec<Event>,
    pending_modifier_keys: Vec<u16>,
    skipped_held_modifiers: Vec<u16>,
}

impl<B: InputBackend> Transaction<'_, B> {
    /// Press only the requested modifiers that the user is not already holding.
    /// The transaction releases exactly the inserted keys in reverse order,
    /// including after partial input or a stop.
    /// Returns the subset of `keys` skipped because they were already held.
    fn press_modifiers(&mut self, keys: &[u16]) -> Result<Vec<u16>, Reason> {
        // Sample the physical key state immediately before press; skip both
        // the press and its cleanup release for keys the user already holds.
        let mut down = Vec::new();
        let mut held = Vec::new();
        for &key in keys {
            if self.backend.modifier_already_down(key) {
                held.push(key);
            } else {
                down.push(Event::Key(key, false));
            }
        }
        if !down.is_empty() {
            self.mutate(&down, None)?;
        }
        Ok(held)
    }

    fn mutate(&mut self, events: &[Event], cursor: Option<(i32, i32)>) -> Result<(), Reason> {
        let receipt = self
            .backend
            .mutate(self.fence, self.point, events, cursor, false)?;
        self.outcome.mutation_attempted = true;
        self.outcome.cursor_move_attempted |= receipt.cursor_attempted;
        self.outcome.cursor_move_succeeded |= receipt.cursor_succeeded;
        self.outcome.requested_events += receipt.requested;
        self.outcome.inserted_events += receipt.inserted;
        for event in events.iter().copied().take(receipt.inserted as usize) {
            if let Some(release) = event.release() {
                self.pending_releases.push(release);
                if let Event::Key(key, false) = event
                    && modifier_name(key).is_some()
                {
                    self.pending_modifier_keys.push(key);
                }
            } else if event.is_release()
                && let Some(index) = self
                    .pending_releases
                    .iter()
                    .rposition(|pending| *pending == event)
            {
                self.pending_releases.remove(index);
                if let Event::Key(key, true) = event
                    && let Some(position) =
                        self.pending_modifier_keys.iter().rposition(|k| *k == key)
                {
                    self.pending_modifier_keys.remove(position);
                }
            }
        }
        if receipt.inserted != receipt.requested
            || (receipt.cursor_attempted && !receipt.cursor_succeeded)
        {
            return Err(Reason::InjectionIncomplete);
        }
        if !events.is_empty()
            && (matches!(
                self.outcome.operation,
                WindowsGuardedInputOperation::Keypress | WindowsGuardedInputOperation::KeySequence
            ) || events
                .iter()
                .any(|e| matches!(e, Event::Mouse(..) | Event::Move(..) | Event::Wheel(..))))
        {
            self.note_batch();
        }
        Ok(())
    }

    fn note_batch(&mut self) {
        let Ok(now) = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH) else {
            return;
        };
        self.outcome
            .native_batches
            .push((now.as_millis() as u64, self.point));
    }

    fn cleanup(&mut self) -> Result<(), Reason> {
        if self.pending_releases.is_empty() {
            return Ok(());
        }
        let events = self
            .pending_releases
            .iter()
            .rev()
            .copied()
            .collect::<Vec<_>>();
        let receipt = self
            .backend
            .mutate(self.fence, self.point, &events, None, true)?;
        if self.outcome.operation == WindowsGuardedInputOperation::Keypress
            && receipt.inserted == receipt.requested
        {
            self.note_batch();
        }
        self.outcome.cleanup_requested_events += receipt.requested;
        self.outcome.cleanup_inserted_events += receipt.inserted;
        // One bounded release-only batch, no retry and no new down/move/text.
        // Keep the ledger consistent with the events SendInput actually inserted.
        let inserted = events.into_iter().take(receipt.inserted as usize);
        for event in inserted {
            if let Event::Key(key, true) = event
                && let Some(position) = self.pending_modifier_keys.iter().rposition(|k| *k == key)
            {
                self.pending_modifier_keys.remove(position);
            }
        }
        if receipt.requested != receipt.inserted {
            return Err(Reason::InjectionIncomplete);
        }
        Ok(())
    }

    fn finish(
        mut self,
        result: Result<(), Reason>,
    ) -> Result<WindowsGuardedInputOutcome, WindowsGuardedInputError> {
        let cleanup = self.cleanup();
        let result = result
            .and(cleanup)
            .and_then(|()| self.backend.check_final(self.fence, self.point));
        match result {
            Ok(()) => {
                self.outcome.delivery_completed = true;
                self.outcome.post_dispatch_validated = true;
                Ok(self.outcome)
            }
            Err(reason) => {
                let diagnostic = self.backend.rejection_diagnostic();
                let held_modifiers = self
                    .pending_modifier_keys
                    .iter()
                    .chain(self.skipped_held_modifiers.iter())
                    .filter_map(|key| modifier_name(*key))
                    .collect::<Vec<_>>();
                let reason = if held_modifiers.is_empty() {
                    reason
                } else {
                    Reason::ModifierReleaseIncomplete
                };
                Err(WindowsGuardedInputError {
                    reason,
                    overlap_refusal: diagnostic.as_ref().and_then(|d| d.overlap_refusal),
                    outcome: self.outcome,
                    held_modifiers,
                    native_input_fence: diagnostic
                        .as_ref()
                        .map(|diagnostic| Box::new(diagnostic.sample.clone())),
                    visibility_failure: diagnostic
                        .and_then(|diagnostic| diagnostic.visibility_failure)
                        .map(Box::new),
                    native_capture_popup: self.backend.capture_popup_rejection().map(Box::new),
                })
            }
        }
    }
}

/// Same vocabulary and duplicate checks for preflight and native dispatch.
pub fn valid_pointer_modifiers(names: &[String]) -> bool {
    checked_keys(names, true).is_ok()
}

fn checked_keys(keys: &[String], modifiers_only: bool) -> Result<Vec<u16>, Reason> {
    if keys.len() > 16 || (!modifiers_only && keys.is_empty()) {
        return Err(Reason::InvalidRequest);
    }
    let mut result = Vec::new();
    for key in keys {
        let value = modifier_virtual_key(key)
            .or_else(|| (!modifiers_only).then(|| virtual_key(key).ok()).flatten())
            .ok_or(Reason::InvalidRequest)?;
        if result.iter().any(|k| {
            crate::input::keyboard::modifier_family(*k)
                == crate::input::keyboard::modifier_family(value)
        }) {
            return Err(Reason::InvalidRequest);
        }
        result.push(value);
    }
    Ok(result)
}

fn run_click<B: InputBackend>(
    backend: &mut B,
    fence: WindowsPhysicalInputFence,
    point: (i32, i32),
    count: usize,
    button: WindowsPointerButton,
    modifiers: &[String],
) -> Result<WindowsGuardedInputOutcome, WindowsGuardedInputError> {
    let mut transaction = Transaction {
        backend,
        fence,
        point: Some(point),
        outcome: WindowsGuardedInputOutcome::new(WindowsGuardedInputOperation::Click),
        pending_releases: Vec::new(),
        pending_modifier_keys: Vec::new(),
        skipped_held_modifiers: Vec::new(),
    };
    let result = (|| {
        if !(1..=2).contains(&count) {
            return Err(Reason::InvalidRequest);
        }
        let modifiers = checked_keys(modifiers, true)?;
        transaction.mutate(&[], Some(point))?;
        let held = transaction.press_modifiers(&modifiers)?;
        transaction.skipped_held_modifiers = held;
        let batch = [
            Event::Move(point.0, point.1),
            Event::Mouse(button, false),
            Event::Mouse(button, true),
        ];
        for index in 0..count {
            transaction.mutate(&batch, None)?;
            if index + 1 < count {
                transaction.backend.pause(80);
            }
        }
        Ok(())
    })();
    transaction.finish(result)
}

fn run_scroll<B: InputBackend>(
    backend: &mut B,
    fence: WindowsPhysicalInputFence,
    point: (i32, i32),
    delta: (i32, i32),
    modifiers: &[String],
) -> Result<WindowsGuardedInputOutcome, WindowsGuardedInputError> {
    let mut tx = Transaction {
        backend,
        fence,
        point: Some(point),
        outcome: WindowsGuardedInputOutcome::new(WindowsGuardedInputOperation::Scroll),
        pending_releases: Vec::new(),
        pending_modifier_keys: Vec::new(),
        skipped_held_modifiers: Vec::new(),
    };
    let result = (|| {
        let (amount, horizontal) = match delta {
            (x, 0) if (1..=12).contains(&x.unsigned_abs()) => (x, true),
            (0, y) if (1..=12).contains(&y.unsigned_abs()) => (-y, false),
            _ => return Err(Reason::InvalidRequest),
        };
        let modifiers = checked_keys(modifiers, true)?;
        tx.mutate(&[], Some(point))?;
        let held = tx.press_modifiers(&modifiers)?;
        tx.skipped_held_modifiers = held;
        // One detent per guarded mutation. Blender counts separate wheel messages.
        for _ in 0..amount.unsigned_abs() {
            tx.mutate(&[Event::Wheel(amount.signum() * 120, horizontal)], None)?;
        }
        Ok(())
    })();
    tx.finish(result)
}

/// Schedule the start of the final guard, not an extra delay after it.
/// All points retain their original time origin. A short guard-cost estimate
/// compensates for load, while a bounded floor prevents a late wake from
/// immediately dumping multiple moves into the application's message queue.
struct DragPacer {
    start: u64,
    duration: u64,
    moves: u64,
    previous: u64,
    guard_cost: u64,
}

impl DragPacer {
    fn new(start: u64, duration: u64, moves: usize) -> Self {
        Self {
            start,
            duration,
            moves: moves as u64,
            previous: start,
            guard_cost: 0,
        }
    }

    fn after_press(began: u64, pressed: u64, duration: u64, moves: usize) -> Self {
        // The first move pays the same native recipient proof as button down.
        // Use that measured cost instead of a zero estimate until the first
        // move lands. The existing lead cap, final guard and release still apply.
        let mut pacer = Self::new(pressed, duration, moves);
        if moves >= 8 {
            pacer.guard_cost = pressed.saturating_sub(began).min(24);
        }
        pacer
    }
    #[allow(dead_code)]
    fn deadline(&self, index: usize) -> u64 {
        self.deadline_with_offset(index, 0)
    }

    fn deadline_with_offset(&self, index: usize, offset: u64) -> u64 {
        let slot = self.duration / self.moves;
        let nominal = self
            .start
            .saturating_add(self.duration * index as u64 / self.moves);
        // A final waypoint may never end a hold early. Do not extend a
        // gesture's requested deadline or add a second validation after it.
        if index as u64 == self.moves || slot < 8 {
            return nominal;
        }
        let lead = self.guard_cost.min(slot / 3).min(12);
        let floor = self.previous.saturating_add((slot / 4).min(8));
        nominal
            .saturating_add(offset)
            .saturating_sub(lead)
            .max(floor)
            .min(self.start.saturating_add(self.duration))
    }

    fn delivered(&mut self, began: u64, finished: u64) {
        let cost = finished.saturating_sub(began).min(24);
        self.guard_cost = (self.guard_cost * 3 + cost + 2) / 4;
        self.previous = finished;
    }
}

#[allow(dead_code)]
fn run_drag<B: InputBackend>(
    backend: &mut B,
    fence: WindowsPhysicalInputFence,
    points: &[(i32, i32)],
    duration_ms: u64,
    button: WindowsPointerButton,
    modifiers: &[String],
) -> Result<WindowsGuardedInputOutcome, WindowsGuardedInputError> {
    run_drag_with_feedback(
        backend,
        fence,
        points,
        duration_ms,
        button,
        modifiers,
        || None,
    )
}

fn run_drag_with_feedback<B: InputBackend>(
    backend: &mut B,
    fence: WindowsPhysicalInputFence,
    points: &[(i32, i32)],
    duration_ms: u64,
    button: WindowsPointerButton,
    modifiers: &[String],
    mut frame_age: impl FnMut() -> Option<(u64, u64)>,
) -> Result<WindowsGuardedInputOutcome, WindowsGuardedInputError> {
    let mut transaction = Transaction {
        backend,
        fence,
        point: points.first().copied(),
        outcome: WindowsGuardedInputOutcome::new(WindowsGuardedInputOperation::Drag),
        pending_releases: Vec::new(),
        pending_modifier_keys: Vec::new(),
        skipped_held_modifiers: Vec::new(),
    };
    let result = (|| {
        if !(2..=201).contains(&points.len())
            || !(1..=10_000).contains(&duration_ms)
            || points.first() == points.last()
        {
            return Err(Reason::InvalidRequest);
        }
        // Prove the complete bounded path before even moving the cursor. These
        // checks do not replace the final check before every actual mutation.
        let modifiers = checked_keys(modifiers, true)?;
        transaction.backend.preflight(fence, points)?;
        let start = points[0];
        transaction.mutate(&[], Some(start))?;
        let press_began = transaction.backend.elapsed_ms();
        // Sample held modifiers immediately before the drag press; skip both
        // press and cleanup release for keys the user already holds.
        let held = modifiers
            .iter()
            .copied()
            .filter(|key| transaction.backend.modifier_already_down(*key))
            .collect::<Vec<_>>();
        transaction.skipped_held_modifiers = held.clone();
        let mut press = Vec::with_capacity(modifiers.len() + 1);
        press.extend(
            modifiers
                .iter()
                .copied()
                .filter(|key| !held.contains(key))
                .map(|key| Event::Key(key, false)),
        );
        press.push(Event::Mouse(button, false));
        transaction.mutate(&press, None)?;
        let mut pacer = DragPacer::after_press(
            press_began,
            transaction.backend.elapsed_ms(),
            duration_ms,
            points.len() - 1,
        );
        let mut feedback = Backpressure::default();
        let step_ms = duration_ms / pacer.moves;
        for (index, &point) in points.iter().enumerate().skip(1) {
            let offset = if step_ms >= 8 && pacer.moves >= 8 && button == WindowsPointerButton::Left
            {
                feedback.adjust(
                    frame_age(),
                    step_ms,
                    pacer.moves - index as u64,
                    transaction.backend.elapsed_ms().saturating_sub(pacer.start),
                )
            } else {
                0
            };
            let deadline = pacer.deadline_with_offset(index, offset);
            while transaction.backend.elapsed_ms() < deadline {
                // A move always has a fresh final check. Avoid doing the same
                // desktop walk twice during the last interruptible wait slice.
                if transaction.backend.interrupted() {
                    return Err(Reason::Interrupted);
                }
                if deadline.saturating_sub(transaction.backend.elapsed_ms()) > 20 {
                    transaction.backend.check(fence, transaction.point)?;
                }
                transaction.backend.pause(
                    deadline
                        .saturating_sub(transaction.backend.elapsed_ms())
                        .min(20),
                );
            }
            transaction.point = Some(point);
            let began = transaction.backend.elapsed_ms();
            transaction.mutate(&[Event::Move(point.0, point.1)], None)?;
            pacer.delivered(began, transaction.backend.elapsed_ms());
        }
        if feedback.stats.sampled_moves > 0 {
            transaction.outcome.drag_feedback = Some(feedback.stats);
        }
        let mut release = vec![Event::Mouse(button, true)];
        release.extend(
            modifiers
                .iter()
                .rev()
                .filter(|key| !held.contains(key))
                .map(|key| Event::Key(*key, true)),
        );
        transaction.mutate(&release, None)
    })();
    transaction.finish(result)
}

fn run_keypress<B: InputBackend>(
    backend: &mut B,
    fence: WindowsPhysicalInputFence,
    keys: &[String],
    duration: Option<u64>,
) -> Result<WindowsGuardedInputOutcome, WindowsGuardedInputError> {
    let mut transaction = Transaction {
        backend,
        fence,
        point: None,
        outcome: WindowsGuardedInputOutcome::new(WindowsGuardedInputOperation::Keypress),
        pending_releases: Vec::new(),
        pending_modifier_keys: Vec::new(),
        skipped_held_modifiers: Vec::new(),
    };
    let result = (|| {
        let keys = checked_keys(keys, false)?;
        if duration.is_some_and(|duration| duration == 0 || duration > 60_000) {
            return Err(Reason::InvalidRequest);
        }
        let mut events = keys
            .iter()
            .map(|key| Event::Key(*key, false))
            .collect::<Vec<_>>();
        if let Some(duration) = duration {
            transaction.mutate(&events, None)?;
            let deadline = transaction.backend.elapsed_ms().saturating_add(duration);
            while transaction.backend.elapsed_ms() < deadline {
                if transaction.backend.interrupted() {
                    return Err(Reason::Interrupted);
                }
                transaction.backend.check(fence, None)?;
                transaction.backend.pause(
                    deadline
                        .saturating_sub(transaction.backend.elapsed_ms())
                        .min(20),
                );
            }
        } else {
            events.extend(keys.iter().rev().map(|key| Event::Key(*key, true)));
            transaction.mutate(&events, None)?;
        }
        Ok(())
    })();
    transaction.finish(result)
}

// Validate the entire timeline before the first native event. Each chord is
// released before the next tap, including when adjacent keys are identical.
fn sequence_chord(step: &str) -> Result<Vec<Event>, Reason> {
    if step.len() > 64 {
        return Err(Reason::InvalidRequest);
    }
    let mut parts = step.split('+').map(str::trim).collect::<Vec<_>>();
    let key = virtual_key(parts.pop().ok_or(Reason::InvalidRequest)?)
        .map_err(|_| Reason::InvalidRequest)?;
    if parts.len() > crate::input::keyboard::MODIFIER_LIMIT {
        return Err(Reason::InvalidRequest);
    }
    let mut keys = Vec::new();
    for part in parts {
        let modifier = modifier_virtual_key(part).ok_or(Reason::InvalidRequest)?;
        if keys.iter().any(|k| {
            crate::input::keyboard::modifier_family(*k)
                == crate::input::keyboard::modifier_family(modifier)
        }) || modifier == key
        {
            return Err(Reason::InvalidRequest);
        }
        keys.push(modifier);
    }
    keys.push(key);
    Ok(keys
        .iter()
        .map(|&key| Event::Key(key, false))
        .chain(keys.iter().rev().map(|&key| Event::Key(key, true)))
        .collect())
}

fn run_key_sequence<B: InputBackend>(
    backend: &mut B,
    fence: WindowsPhysicalInputFence,
    steps: &[String],
    delay_ms: u64,
    mut frame_visible: impl FnMut() -> bool,
) -> Result<WindowsGuardedInputOutcome, WindowsGuardedInputError> {
    let mut transaction = Transaction {
        backend,
        fence,
        point: None,
        outcome: WindowsGuardedInputOutcome::new(WindowsGuardedInputOperation::KeySequence),
        pending_releases: Vec::new(),
        pending_modifier_keys: Vec::new(),
        skipped_held_modifiers: Vec::new(),
    };
    let result = (|| {
        if !(1..=64).contains(&steps.len()) || delay_ms > 200 {
            return Err(Reason::InvalidRequest);
        }
        let timeline = steps
            .iter()
            .map(|step| sequence_chord(step))
            .collect::<Result<Vec<_>, _>>()?;
        let started = transaction.backend.elapsed_ms();
        let mut inter_step_wait_ms = 0;
        for (index, chord) in timeline.iter().enumerate() {
            if index > 0 && delay_ms != 0 {
                let before_pause = transaction.backend.elapsed_ms();
                transaction.backend.pause(delay_ms);
                inter_step_wait_ms += transaction.backend.elapsed_ms() - before_pause;
            }
            // mutate rechecks the exact foreground, visibility and interruption
            // immediately before inserting the down/up events of this chord.
            if !frame_visible() {
                return Err(Reason::ExecutionFrameUnavailable);
            }
            transaction.mutate(chord, None)?;
        }
        transaction.outcome.key_sequence_timing = Some(KeySequenceTiming {
            steps: timeline.len(),
            dispatch_ms: transaction.backend.elapsed_ms() - started,
            inter_step_wait_ms,
        });
        Ok(())
    })();
    transaction.finish(result)
}

fn push_text_char_events(character: char, result: &mut Vec<Event>) {
    if matches!(character, '\r' | '\n') {
        result.extend([Event::Key(VK_RETURN, false), Event::Key(VK_RETURN, true)]);
    } else if character == '\t' {
        result.extend([Event::Key(VK_TAB, false), Event::Key(VK_TAB, true)]);
    } else {
        for unit in character.encode_utf16(&mut [0; 2]).iter().copied() {
            result.extend([Event::Unicode(unit, false), Event::Unicode(unit, true)]);
        }
    }
}

fn send_unpaced_text_chunks<B: InputBackend>(
    transaction: &mut Transaction<'_, B>,
    text: &str,
) -> Result<(), Reason> {
    const UNPACED_CHUNK_CHARS: usize = 32;
    if text.is_empty() || text.encode_utf16().count() > 4096 {
        return Err(Reason::InvalidRequest);
    }
    let mut chunk: Vec<Event> = Vec::with_capacity(UNPACED_CHUNK_CHARS * 4);
    let mut chars_in_chunk = 0usize;
    let mut previous_cr = false;
    for character in text.chars() {
        if character == '\n' && previous_cr {
            previous_cr = false;
            continue;
        }
        previous_cr = character == '\r';
        push_text_char_events(character, &mut chunk);
        chars_in_chunk += 1;
        if chars_in_chunk >= UNPACED_CHUNK_CHARS {
            transaction.mutate(&chunk, None)?;
            chunk.clear();
            chars_in_chunk = 0;
        }
    }
    if !chunk.is_empty() {
        transaction.mutate(&chunk, None)?;
    }
    Ok(())
}

/// Total wall-clock pause budget for a single paced `type` / `type_chars` call.
/// Kept strictly below the 15-second `INPUT_CALL_TIMEOUT` so accepted requests
/// cannot time out mid-delivery into `CompletionUnknown`, even with dense
/// newline input (see `paced_text_budget_ms`).
const MAX_PACED_TEXT_TOTAL_MS: u64 = 12_000;

/// Sum the pauses the streaming state machine will actually issue, without
/// delivering anything. Mirrors the chunk flush and newline branches below so
/// the pre-dispatch budget check cannot undercount partial-chunk flushes
/// (e.g. `"a\n"` repeated flushes one chunk per line, not one per eight chars).
fn paced_text_budget_ms(text: &str, delay_ms: u64, line_pause_ms: u64) -> u64 {
    const CHUNK_CHARS: usize = 8;
    let mut total = 0u64;
    let mut previous_cr = false;
    let mut chars_in_chunk = 0usize;
    for character in text.chars() {
        if character == '\n' && previous_cr {
            previous_cr = false;
            continue;
        }
        previous_cr = character == '\r';
        if matches!(character, '\r' | '\n') {
            if chars_in_chunk > 0 {
                total = total.saturating_add(delay_ms);
                chars_in_chunk = 0;
            }
            total = total.saturating_add(line_pause_ms);
        } else {
            chars_in_chunk += 1;
            if chars_in_chunk >= CHUNK_CHARS {
                total = total.saturating_add(delay_ms);
                chars_in_chunk = 0;
            }
        }
    }
    total
}

/// Stream text line-by-line with bounded per-chunk and per-line pacing when
/// `delay_ms > 0`, so users can visibly watch the Agent type line by line while
/// keeping exact-window foreground fencing and instant Escape interruption.
fn run_text_with_delay<B: InputBackend>(
    backend: &mut B,
    fence: WindowsPhysicalInputFence,
    text: &str,
    delay_ms: u64,
) -> Result<WindowsGuardedInputOutcome, WindowsGuardedInputError> {
    let mut transaction = Transaction {
        backend,
        fence,
        point: None,
        outcome: WindowsGuardedInputOutcome::new(WindowsGuardedInputOperation::Text),
        pending_releases: Vec::new(),
        pending_modifier_keys: Vec::new(),
        skipped_held_modifiers: Vec::new(),
    };
    let result = if delay_ms == 0 {
        send_unpaced_text_chunks(&mut transaction, text)
    } else if delay_ms > 200 || text.is_empty() || text.encode_utf16().count() > 4096 {
        Err(Reason::InvalidRequest)
    } else {
        (|| {
            const CHUNK_CHARS: usize = 8;
            let line_pause_ms = delay_ms.saturating_mul(3).min(200);
            // Reject up front when the exact sum of pacing pauses would exceed
            // the total budget, so a newline-dense string cannot stream for
            // minutes (the old code accumulated up to ~819s with no limit).
            if paced_text_budget_ms(text, delay_ms, line_pause_ms) > MAX_PACED_TEXT_TOTAL_MS {
                return Err(Reason::InvalidRequest);
            }
            let mut previous_cr = false;
            let mut chunk: Vec<Event> = Vec::with_capacity(CHUNK_CHARS * 4);
            let mut chars_in_chunk = 0usize;
            for character in text.chars() {
                if character == '\n' && previous_cr {
                    previous_cr = false;
                    continue;
                }
                previous_cr = character == '\r';
                if matches!(character, '\r' | '\n') {
                    if !chunk.is_empty() {
                        transaction.mutate(&chunk, None)?;
                        chunk.clear();
                        chars_in_chunk = 0;
                        pause_interruptible(transaction.backend, delay_ms)?;
                    }
                    transaction.mutate(
                        &[Event::Key(VK_RETURN, false), Event::Key(VK_RETURN, true)],
                        None,
                    )?;
                    pause_interruptible(transaction.backend, line_pause_ms)?;
                } else {
                    push_text_char_events(character, &mut chunk);
                    chars_in_chunk += 1;
                    if chars_in_chunk >= CHUNK_CHARS {
                        transaction.mutate(&chunk, None)?;
                        chunk.clear();
                        chars_in_chunk = 0;
                        pause_interruptible(transaction.backend, delay_ms)?;
                    }
                }
            }
            if !chunk.is_empty() {
                transaction.mutate(&chunk, None)?;
            }
            Ok(())
        })()
    };
    transaction.finish(result)
}

/// Sleep in short slices so an Escape/cancel request is observed during a
/// pacing pause rather than only at the next fence check or mutation.
fn pause_interruptible<B: InputBackend>(backend: &mut B, milliseconds: u64) -> Result<(), Reason> {
    const SLICE_MS: u64 = 20;
    let mut remaining = milliseconds;
    while remaining > 0 {
        if backend.interrupted() {
            return Err(Reason::Interrupted);
        }
        let slice = remaining.min(SLICE_MS);
        backend.pause(slice);
        remaining -= slice;
    }
    if backend.interrupted() {
        return Err(Reason::Interrupted);
    }
    Ok(())
}

fn with_native_backend<G: FnMut() -> Result<(), UiaError>, I: FnMut() -> bool>(
    operation: WindowsGuardedInputOperation,
    gate: G,
    interrupted: I,
    run: impl FnOnce(
        &mut NativeBackend<G, I>,
    ) -> Result<WindowsGuardedInputOutcome, WindowsGuardedInputError>,
) -> Result<WindowsGuardedInputOutcome, WindowsGuardedInputError> {
    let _dpi = ThreadDpiAwarenessGuard::per_monitor_v2().map_err(|_| WindowsGuardedInputError {
        reason: Reason::TargetUnavailable,
        outcome: WindowsGuardedInputOutcome::new(operation),
        held_modifiers: Vec::new(),
        native_input_fence: None,
        visibility_failure: None,
        native_capture_popup: None,
        overlap_refusal: None,
    })?;
    let mut backend = NativeBackend {
        gate,
        interrupted,
        started: Instant::now(),
        timer: crate::cadence::HighResTimer::new(),
        rejection: None,
    };
    run(&mut backend)
}

/// No activation or retry. Caller must already have exact foreground. An
/// accepted delivery still requires fresh application-state verification.
pub fn send_guarded_click(
    fence: WindowsPhysicalInputFence,
    point: (i32, i32),
    count: usize,
    button: WindowsPointerButton,
    modifiers: &[String],
    input_available: impl FnMut() -> Result<(), UiaError>,
    interrupted: impl FnMut() -> bool,
) -> Result<WindowsGuardedInputOutcome, WindowsGuardedInputError> {
    with_native_backend(
        WindowsGuardedInputOperation::Click,
        input_available,
        interrupted,
        |backend| run_click(backend, fence, point, count, button, modifiers),
    )
}

/// Deliver signed line steps (positive down/right) to one verified window.
pub fn send_guarded_scroll(
    fence: WindowsPhysicalInputFence,
    point: (i32, i32),
    delta: (i32, i32),
    input_available: impl FnMut() -> Result<(), UiaError>,
    interrupted: impl FnMut() -> bool,
) -> Result<WindowsGuardedInputOutcome, WindowsGuardedInputError> {
    send_guarded_modified_scroll(fence, point, delta, &[], input_available, interrupted)
}

pub fn send_guarded_modified_scroll(
    fence: WindowsPhysicalInputFence,
    point: (i32, i32),
    delta: (i32, i32),
    modifiers: &[String],
    input_available: impl FnMut() -> Result<(), UiaError>,
    interrupted: impl FnMut() -> bool,
) -> Result<WindowsGuardedInputOutcome, WindowsGuardedInputError> {
    with_native_backend(
        WindowsGuardedInputOperation::Scroll,
        input_available,
        interrupted,
        |backend| run_scroll(backend, fence, point, delta, modifiers),
    )
}

/// Delivers an already observed, bounded physical path without activation.
/// Every point is preflighted and every move/down/up has a fresh native fence.
pub fn send_guarded_drag(
    fence: WindowsPhysicalInputFence,
    points: &[(i32, i32)],
    duration_ms: u64,
    button: WindowsPointerButton,
    modifiers: &[String],
    input_available: impl FnMut() -> Result<(), UiaError>,
    interrupted: impl FnMut() -> bool,
) -> Result<WindowsGuardedInputOutcome, WindowsGuardedInputError> {
    send_guarded_drag_with_feedback(
        fence,
        points,
        duration_ms,
        button,
        modifiers,
        input_available,
        interrupted,
        || None,
    )
}

/// As for send_guarded_drag. The optional clock returns (sequence, age in
/// milliseconds) from the owning capture session, never an authorization.
/// The native fence validates every modifier before any pointer movement.
#[allow(clippy::too_many_arguments)]
pub fn send_guarded_drag_with_feedback(
    fence: WindowsPhysicalInputFence,
    points: &[(i32, i32)],
    duration_ms: u64,
    button: WindowsPointerButton,
    modifiers: &[String],
    input_available: impl FnMut() -> Result<(), UiaError>,
    interrupted: impl FnMut() -> bool,
    frame_age: impl FnMut() -> Option<(u64, u64)>,
) -> Result<WindowsGuardedInputOutcome, WindowsGuardedInputError> {
    send_guarded_modified_drag(
        fence,
        points,
        duration_ms,
        DragInput { button, modifiers },
        input_available,
        interrupted,
        frame_age,
    )
}

pub struct DragInput<'a> {
    pub button: WindowsPointerButton,
    pub modifiers: &'a [String],
}

pub fn send_guarded_modified_drag(
    fence: WindowsPhysicalInputFence,
    points: &[(i32, i32)],
    duration_ms: u64,
    input: DragInput<'_>,
    input_available: impl FnMut() -> Result<(), UiaError>,
    interrupted: impl FnMut() -> bool,
    frame_age: impl FnMut() -> Option<(u64, u64)>,
) -> Result<WindowsGuardedInputOutcome, WindowsGuardedInputError> {
    with_native_backend(
        WindowsGuardedInputOperation::Drag,
        input_available,
        interrupted,
        |backend| {
            // Keep input deadlines competitive with the recorder, including
            // the final owned-button release. All dispatch fences stay live.
            crate::cadence::with_capture_priority(|| {
                run_drag_with_feedback(
                    backend,
                    fence,
                    points,
                    duration_ms,
                    input.button,
                    input.modifiers,
                    frame_age,
                )
            })
        },
    )
}

pub fn send_guarded_keypress(
    fence: WindowsPhysicalInputFence,
    keys: &[String],
    hold_duration_ms: Option<u64>,
    input_available: impl FnMut() -> Result<(), UiaError>,
    interrupted: impl FnMut() -> bool,
) -> Result<WindowsGuardedInputOutcome, WindowsGuardedInputError> {
    with_native_backend(
        WindowsGuardedInputOperation::Keypress,
        input_available,
        interrupted,
        |backend| run_keypress(backend, fence, keys, hold_duration_ms),
    )
}

fn run_key_sequence_batch<B: InputBackend>(
    backend: &mut B,
    fence: WindowsPhysicalInputFence,
    sequences: &[(&[String], u64)],
    mut frame_visible: impl FnMut() -> bool,
) -> Result<
    Vec<WindowsGuardedInputOutcome>,
    (Vec<WindowsGuardedInputOutcome>, WindowsGuardedInputError),
> {
    if sequences.is_empty() {
        return Ok(Vec::new());
    }
    let mut timelines = Vec::with_capacity(sequences.len());
    for &(steps, delay_ms) in sequences {
        if !(1..=64).contains(&steps.len()) || delay_ms > 200 {
            return Err((
                Vec::new(),
                WindowsGuardedInputError {
                    reason: Reason::InvalidRequest,
                    outcome: WindowsGuardedInputOutcome::new(
                        WindowsGuardedInputOperation::KeySequence,
                    ),
                    held_modifiers: Vec::new(),
                    native_input_fence: None,
                    visibility_failure: None,
                    native_capture_popup: None,
                    overlap_refusal: None,
                },
            ));
        }
        let timeline = match steps
            .iter()
            .map(|step| sequence_chord(step))
            .collect::<Result<Vec<_>, _>>()
        {
            Ok(timeline) => timeline,
            Err(reason) => {
                return Err((
                    Vec::new(),
                    WindowsGuardedInputError {
                        reason,
                        outcome: WindowsGuardedInputOutcome::new(
                            WindowsGuardedInputOperation::KeySequence,
                        ),
                        held_modifiers: Vec::new(),
                        native_input_fence: None,
                        visibility_failure: None,
                        native_capture_popup: None,
                        overlap_refusal: None,
                    },
                ));
            }
        };
        timelines.push((timeline, delay_ms));
    }

    let mut completed = Vec::with_capacity(timelines.len());
    for (seq_idx, (timeline, delay_ms)) in timelines.iter().enumerate() {
        let mut transaction = Transaction {
            backend,
            fence,
            point: None,
            outcome: WindowsGuardedInputOutcome::new(WindowsGuardedInputOperation::KeySequence),
            pending_releases: Vec::new(),
            pending_modifier_keys: Vec::new(),
            skipped_held_modifiers: Vec::new(),
        };
        let step_result = (|| {
            let started = transaction.backend.elapsed_ms();
            let mut inter_step_wait_ms = 0;
            for (index, chord) in timeline.iter().enumerate() {
                if (index > 0 || seq_idx > 0) && *delay_ms != 0 {
                    let before_pause = transaction.backend.elapsed_ms();
                    transaction.backend.pause(*delay_ms);
                    inter_step_wait_ms += transaction.backend.elapsed_ms() - before_pause;
                }
                if !frame_visible() {
                    return Err(Reason::ExecutionFrameUnavailable);
                }
                transaction.mutate(chord, None)?;
            }
            transaction.outcome.key_sequence_timing = Some(KeySequenceTiming {
                steps: timeline.len(),
                dispatch_ms: transaction.backend.elapsed_ms() - started,
                inter_step_wait_ms,
            });
            Ok(())
        })();

        // Run a full `cleanup + check_final` after every sequence so each step
        // carries a validated post-dispatch outcome and mid-batch focus or
        // visibility loss halts subsequent sequences immediately.
        match transaction.finish(step_result) {
            Ok(outcome) => completed.push(outcome),
            Err(error) => return Err((completed, error)),
        }
    }
    Ok(completed)
}

pub fn send_guarded_key_sequence(
    fence: WindowsPhysicalInputFence,
    steps: &[String],
    delay_ms: u64,
    frame_visible: impl FnMut() -> bool,
    input_available: impl FnMut() -> Result<(), UiaError>,
    interrupted: impl FnMut() -> bool,
) -> Result<WindowsGuardedInputOutcome, WindowsGuardedInputError> {
    with_native_backend(
        WindowsGuardedInputOperation::KeySequence,
        input_available,
        interrupted,
        |backend| {
            crate::cadence::with_capture_priority(|| {
                run_key_sequence(backend, fence, steps, delay_ms, frame_visible)
            })
        },
    )
}

/// Deliver a contiguous batch of key-sequence steps on one native backend and
/// high-resolution timer, preserving per-key live kernel + execution-frame
/// checks and a full `check_final` after every sequence.
pub fn send_guarded_key_sequence_batch(
    fence: WindowsPhysicalInputFence,
    sequences: &[(&[String], u64)],
    frame_visible: impl FnMut() -> bool,
    input_available: impl FnMut() -> Result<(), UiaError>,
    interrupted: impl FnMut() -> bool,
) -> Result<
    Vec<WindowsGuardedInputOutcome>,
    (Vec<WindowsGuardedInputOutcome>, WindowsGuardedInputError),
> {
    let _dpi = ThreadDpiAwarenessGuard::per_monitor_v2().map_err(|_| {
        (
            Vec::new(),
            WindowsGuardedInputError {
                reason: Reason::TargetUnavailable,
                outcome: WindowsGuardedInputOutcome::new(WindowsGuardedInputOperation::KeySequence),
                held_modifiers: Vec::new(),
                native_input_fence: None,
                visibility_failure: None,
                native_capture_popup: None,
                overlap_refusal: None,
            },
        )
    })?;
    let mut backend = NativeBackend {
        gate: input_available,
        interrupted,
        started: Instant::now(),
        timer: crate::cadence::HighResTimer::new(),
        rejection: None,
    };
    crate::cadence::with_capture_priority(|| {
        run_key_sequence_batch(&mut backend, fence, sequences, frame_visible)
    })
}

pub fn send_guarded_text(
    fence: WindowsPhysicalInputFence,
    text: &str,
    input_available: impl FnMut() -> Result<(), UiaError>,
    interrupted: impl FnMut() -> bool,
) -> Result<WindowsGuardedInputOutcome, WindowsGuardedInputError> {
    send_guarded_text_with_delay(fence, text, 0, input_available, interrupted)
}

pub fn send_guarded_text_with_delay(
    fence: WindowsPhysicalInputFence,
    text: &str,
    delay_ms: u64,
    input_available: impl FnMut() -> Result<(), UiaError>,
    interrupted: impl FnMut() -> bool,
) -> Result<WindowsGuardedInputOutcome, WindowsGuardedInputError> {
    with_native_backend(
        WindowsGuardedInputOperation::Text,
        input_available,
        interrupted,
        |backend| run_text_with_delay(backend, fence, text, delay_ms),
    )
}

#[cfg(test)]
mod tests;
