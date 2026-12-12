//! Final physical mutation boundaries for an immutable, actually captured HWND.
//! No activation, upstream input delegation, semantic provider or fallback.
mod capture_popup;
mod diagnostic;
pub use capture_popup::{
    send_guarded_capture_popup_keypress, send_guarded_capture_popup_text,
    send_guarded_capture_popup_text_with_delay,
};
use diagnostic::RejectedFenceDiagnostic;
use serde::Serialize;
use std::time::{Duration, Instant};
use thiserror::Error;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP, KEYEVENTF_UNICODE, SendInput,
    VK_RETURN, VK_TAB,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GetSystemMetrics, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN,
    SetCursorPos,
};

use crate::{
    ExactWindowNativeState, ExactWindowPixelEvidence, ExactWindowPixelInstanceEvidence, UiaError,
    UiaTarget, WindowsPointerButton, exact_window_native_state, exact_window_pixel_evidence,
    input::{click_input_batch, keyboard_input, modifier_virtual_key, virtual_key},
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
    Interrupted,
    ExecutionFrameUnavailable,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum WindowsGuardedInputOperation {
    Click,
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
}

impl WindowsGuardedInputOutcome {
    fn new(operation: WindowsGuardedInputOperation) -> Self {
        Self {
            operation,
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
        }
    }
}

#[derive(Clone, Debug, Error, Serialize)]
#[error("guarded physical input failed: {reason:?}")]
pub struct WindowsGuardedInputError {
    pub reason: WindowsPhysicalInputFailureReason,
    pub outcome: WindowsGuardedInputOutcome,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub native_input_fence:
        Option<Box<dcc_cua_protocol::native_input_diagnostic::NativeInputFenceDiagnostic>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub visibility_failure: Option<Box<crate::VisibleWindowCaptureDiagnostic>>,
    #[serde(skip)]
    pub native_capture_popup: Option<Box<crate::NativeCapturePopupInputDiagnostic>>,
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
    let proven_point = point_unobscured
        && evidence
            .visibility_failure
            .is_some_and(|proof| proof.reason == crate::VisibleWindowCaptureReason::RootOverlap);
    let visible = if point.is_some() {
        point_unobscured && (evidence.unobscured || proven_point)
    } else {
        evidence.unobscured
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
    fn check(
        &mut self,
        fence: WindowsPhysicalInputFence,
        point: Option<(i32, i32)>,
    ) -> Result<(), Reason>;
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
}

struct NativeBackend<G, I> {
    gate: G,
    interrupted: I,
    started: Instant,
    rejection: Option<RejectedFenceDiagnostic>,
}

fn check_physical_fence(
    fence: WindowsPhysicalInputFence,
    point: Option<(i32, i32)>,
    mut gate: impl FnMut() -> Result<(), UiaError>,
    mut interrupted: impl FnMut() -> bool,
    read_proof: impl FnOnce() -> Result<(ExactWindowPixelEvidence, bool), Reason>,
    read_desktop: impl FnOnce() -> [i32; 4],
    read_final_state: impl FnOnce() -> Result<ExactWindowNativeState, Reason>,
) -> Result<(), Reason> {
    if interrupted() {
        return Err(Reason::Interrupted);
    }
    gate().map_err(|_| Reason::DesktopUnavailable)?;
    let (evidence, point_unobscured) = read_proof()?;
    gate().map_err(|_| Reason::DesktopUnavailable)?;
    let desktop = read_desktop();
    // This full native identity/physical state read follows proof enumeration.
    let state = read_final_state()?;
    if interrupted() {
        return Err(Reason::Interrupted);
    }
    validate_physical_metadata(fence, evidence, state, desktop, point, point_unobscured)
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
        // Shared strict production occlusion collector; never exclude a sibling,
        // allow a failed DWM query, follow a popup or capture pixels here.
        let mut diagnostic = None;
        let result = check_physical_fence(
            fence,
            point,
            &mut self.gate,
            &mut self.interrupted,
            || {
                let evidence = exact_window_pixel_evidence(
                    fence.target.process_id,
                    fence.target.window_handle,
                )
                .map_err(|_| Reason::TargetUnavailable)?;
                let mut sample = RejectedFenceDiagnostic::new(fence, point, evidence);
                let point_unobscured = (|| {
                    Ok(match point {
                        Some(point)
                            if evidence.unobscured
                                || evidence.visibility_failure.is_some_and(|proof| {
                                    proof.reason == crate::VisibleWindowCaptureReason::RootOverlap
                                }) =>
                        {
                            let proof = crate::visible_capture::exact_window_point_evidence(
                                fence.target.process_id,
                                fence.target.window_handle,
                                point,
                            )
                            .map_err(|_| Reason::TargetUnavailable)?;
                            let visible = proof.visible;
                            sample.attach_point(proof);
                            visible
                        }
                        _ => false,
                    })
                })();
                diagnostic = Some(sample);
                point_unobscured.map(|visible| (evidence, visible))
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
        self.rejection = if result.is_err() { diagnostic } else { None };
        result
    }

    fn mutate(
        &mut self,
        fence: WindowsPhysicalInputFence,
        point: Option<(i32, i32)>,
        events: &[Event],
        cursor: Option<(i32, i32)>,
        cleanup_only: bool,
    ) -> Result<MutationReceipt, Reason> {
        let inputs = events.iter().copied().map(native_event).collect::<Vec<_>>();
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
        std::thread::sleep(Duration::from_millis(milliseconds));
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
}

impl<B: InputBackend> Transaction<'_, B> {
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
            } else if event.is_release()
                && let Some(index) = self
                    .pending_releases
                    .iter()
                    .rposition(|pending| *pending == event)
            {
                self.pending_releases.remove(index);
            }
        }
        if receipt.inserted != receipt.requested
            || (receipt.cursor_attempted && !receipt.cursor_succeeded)
        {
            return Err(Reason::InjectionIncomplete);
        }
        Ok(())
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
        self.outcome.cleanup_requested_events += receipt.requested;
        self.outcome.cleanup_inserted_events += receipt.inserted;
        // One bounded release-only batch, no retry and no new down/move/text.
        self.pending_releases.clear();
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
            .and_then(|()| self.backend.check(self.fence, self.point));
        match result {
            Ok(()) => {
                self.outcome.delivery_completed = true;
                self.outcome.post_dispatch_validated = true;
                Ok(self.outcome)
            }
            Err(reason) => {
                let diagnostic = self.backend.rejection_diagnostic();
                Err(WindowsGuardedInputError {
                    reason,
                    outcome: self.outcome,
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

fn checked_keys(keys: &[String], modifiers_only: bool) -> Result<Vec<u16>, Reason> {
    if keys.len() > 16 || (!modifiers_only && keys.is_empty()) {
        return Err(Reason::InvalidRequest);
    }
    let mut result = Vec::new();
    for key in keys {
        let value = modifier_virtual_key(key)
            .or_else(|| (!modifiers_only).then(|| virtual_key(key).ok()).flatten())
            .ok_or(Reason::InvalidRequest)?;
        if result.contains(&value) {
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
    };
    let result = (|| {
        if !(1..=2).contains(&count) {
            return Err(Reason::InvalidRequest);
        }
        let modifiers = checked_keys(modifiers, true)?;
        transaction.mutate(&[], Some(point))?;
        if !modifiers.is_empty() {
            transaction.mutate(
                &modifiers
                    .iter()
                    .map(|key| Event::Key(*key, false))
                    .collect::<Vec<_>>(),
                None,
            )?;
        }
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

fn run_drag<B: InputBackend>(
    backend: &mut B,
    fence: WindowsPhysicalInputFence,
    points: &[(i32, i32)],
    duration_ms: u64,
    button: WindowsPointerButton,
) -> Result<WindowsGuardedInputOutcome, WindowsGuardedInputError> {
    let mut transaction = Transaction {
        backend,
        fence,
        point: points.first().copied(),
        outcome: WindowsGuardedInputOutcome::new(WindowsGuardedInputOperation::Drag),
        pending_releases: Vec::new(),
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
        for &point in points {
            transaction.backend.check(fence, Some(point))?;
        }
        let start = points[0];
        transaction.mutate(&[], Some(start))?;
        transaction.mutate(&[Event::Mouse(button, false)], None)?;
        let started = transaction.backend.elapsed_ms();
        for (index, &point) in points.iter().enumerate().skip(1) {
            let deadline =
                started.saturating_add(duration_ms * index as u64 / (points.len() - 1) as u64);
            while transaction.backend.elapsed_ms() < deadline {
                transaction.backend.check(fence, transaction.point)?;
                transaction.backend.pause(
                    deadline
                        .saturating_sub(transaction.backend.elapsed_ms())
                        .min(20),
                );
            }
            transaction.point = Some(point);
            transaction.mutate(&[Event::Move(point.0, point.1)], None)?;
        }
        transaction.mutate(&[Event::Mouse(button, true)], None)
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
    if parts.len() > 3 {
        return Err(Reason::InvalidRequest);
    }
    let mut keys = Vec::new();
    for part in parts {
        let modifier = modifier_virtual_key(part).ok_or(Reason::InvalidRequest)?;
        if keys.contains(&modifier) || modifier == key {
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
        native_input_fence: None,
        visibility_failure: None,
        native_capture_popup: None,
    })?;
    let mut backend = NativeBackend {
        gate,
        interrupted,
        started: Instant::now(),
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

/// Delivers an already observed, bounded physical path without activation.
/// Every point is preflighted and every move/down/up has a fresh native fence.
pub fn send_guarded_drag(
    fence: WindowsPhysicalInputFence,
    points: &[(i32, i32)],
    duration_ms: u64,
    button: WindowsPointerButton,
    input_available: impl FnMut() -> Result<(), UiaError>,
    interrupted: impl FnMut() -> bool,
) -> Result<WindowsGuardedInputOutcome, WindowsGuardedInputError> {
    with_native_backend(
        WindowsGuardedInputOperation::Drag,
        input_available,
        interrupted,
        |backend| run_drag(backend, fence, points, duration_ms, button),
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
        |backend| run_key_sequence(backend, fence, steps, delay_ms, frame_visible),
    )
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
