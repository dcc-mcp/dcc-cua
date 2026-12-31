use std::{
    io::{BufRead, BufReader, Read, Write},
    process::{Child, ChildStdin, Command, Stdio},
    sync::mpsc::{self, Receiver, RecvTimeoutError},
    thread::{self, JoinHandle},
    time::Duration,
};

use base64::Engine as _;
use dcc_cua_protocol::activation_probe::{ActivationProbePhase, ActivationProbeRole};
use serde_json::{Value, json};
use windows_sys::Win32::{
    Foundation::{GetLastError, RECT, SetLastError},
    System::Threading::{AttachThreadInput, GetCurrentProcessId, GetCurrentThreadId},
    UI::{
        Input::KeyboardAndMouse::{
            GetAsyncKeyState, INPUT, INPUT_0, INPUT_KEYBOARD, IsWindowEnabled, KEYBDINPUT,
            KEYEVENTF_KEYUP, SendInput, SetFocus, VK_LBUTTON, VK_MBUTTON, VK_MENU, VK_RBUTTON,
        },
        WindowsAndMessaging::{
            AllowSetForegroundWindow, BringWindowToTop, GA_ROOT, GUITHREADINFO, GW_OWNER,
            GetAncestor, GetForegroundWindow, GetGUIThreadInfo, GetWindow, GetWindowRect,
            GetWindowThreadProcessId, HWND_TOP, IsIconic, IsWindow, IsWindowVisible, IsZoomed,
            PostMessageW, SW_RESTORE, SW_SHOW, SWP_ASYNCWINDOWPOS, SWP_NOMOVE, SWP_NOSIZE,
            SWP_NOZORDER, SWP_SHOWWINDOW, SetForegroundWindow, SetWindowPos, ShowWindowAsync,
            WM_CLOSE,
        },
    },
};

use crate::{
    UiaAction, UiaError, UiaTarget, WindowsForegroundActivationAttempt,
    WindowsForegroundActivationDiagnostic, WindowsForegroundActivationPhase,
    WindowsForegroundRelation, WindowsPointerButton, WindowsRawInputSnapshot,
    WindowsWindowIdentity,
    activation_probe::probe_activation_input_queue,
    snapshot::{
        ElementFence, SnapshotState, is_stable_control_id, normalize, normalize_scoped,
        resolve_index_with_history,
    },
    visible_capture::ThreadDpiAwarenessGuard,
};

pub(crate) const STARTUP_TIMEOUT: Duration = Duration::from_secs(30);
pub(crate) const REQUEST_TIMEOUT: Duration = Duration::from_secs(15);
pub(crate) const UIA_WORKER_PROTOCOL_VERSION: u32 = 1;
const POWERSHELL_STDIN_BOOTSTRAP: &str = "$encoded = [Console]::In.ReadLine(); \
    $script = [Text.Encoding]::UTF8.GetString([Convert]::FromBase64String($encoded)); \
    Invoke-Expression $script";
const STDERR_LIMIT: u64 = 64 * 1024;
const BACKEND: &str = include_str!("../assets/windows_uia_backend.ps1");
const HELPERS: &str = include_str!("../assets/windows_uia_helpers.ps1");
const OWNERSHIP: &str = include_str!("../assets/windows_uia_ownership.ps1");

fn worker_script() -> String {
    // These bytes belong to this binary, never a file on the runtime search
    // path. Bootstrap completes before receiving any target or input request.
    #[cfg(uia_precompiled)]
    let native = {
        let bytes = include_bytes!(concat!(env!("OUT_DIR"), "/DccCuaUia.dll"));
        let assembly = base64::engine::general_purpose::STANDARD.encode(bytes);
        format!(
            "$null = [System.Reflection.Assembly]::Load([Convert]::FromBase64String('{assembly}'))"
        )
    };
    #[cfg(not(uia_precompiled))]
    let native = concat!(
        "Add-Type -TypeDefinition @\"\n",
        include_str!("../assets/windows_uia_native.cs"),
        "\n\"@"
    );
    BACKEND.replace(
        "# DCC_CUA_UIA_HELPERS",
        &format!("{native}\n{HELPERS}\n{OWNERSHIP}"),
    )
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum ActivationRaiseMode {
    NonTopMost,
}

pub(super) const fn activation_raise_mode() -> ActivationRaiseMode {
    ActivationRaiseMode::NonTopMost
}

pub(super) fn window_frame_matches(actual: [i32; 4], requested: [i32; 4]) -> bool {
    actual == requested
}

pub fn set_window_frame(
    target: UiaTarget,
    requested: [i32; 4],
    mutation_available: impl FnOnce() -> Result<(), UiaError>,
) -> Result<[i32; 4], UiaError> {
    mutation_available()?;
    let expected = require_exact_window_handle(target, "window frame mutation")?;
    if unsafe { IsZoomed(expected) } != 0 {
        return Err(UiaError::InvalidTarget(
            "set_window_frame requires a restored target; issue explicit restore_activate first"
                .into(),
        ));
    }
    let [x, y, width, height] = requested;
    if width <= 0 || height <= 0 {
        return Err(UiaError::InvalidAction(
            "window frame width and height must be positive".into(),
        ));
    }
    let applied = unsafe {
        SetWindowPos(
            expected,
            std::ptr::null_mut(),
            x,
            y,
            width,
            height,
            SWP_ASYNCWINDOWPOS | SWP_NOZORDER,
        )
    } != 0;
    if !applied {
        return Err(UiaError::OperationFailed(format!(
            "SetWindowPos failed: {}",
            std::io::Error::last_os_error()
        )));
    }
    for _ in 0..40 {
        let expected = require_exact_window_handle(target, "window frame validation")?;
        if unsafe { IsZoomed(expected) } != 0 {
            return Err(UiaError::InvalidTarget(
                "the exact target became maximized during frame readback".into(),
            ));
        }
        let mut rect = RECT::default();
        if unsafe { GetWindowRect(expected, &mut rect) } != 0 {
            let actual = [
                rect.left,
                rect.top,
                rect.right - rect.left,
                rect.bottom - rect.top,
            ];
            if window_frame_matches(actual, requested) {
                return Ok(actual);
            }
        }
        thread::sleep(Duration::from_millis(5));
    }
    Err(UiaError::OperationFailed(
        "the exact window did not reach the requested frame".into(),
    ))
}

pub fn post_close_window(
    target: UiaTarget,
    mutation_available: impl FnOnce() -> Result<(), UiaError>,
) -> Result<(), UiaError> {
    mutation_available()?;
    let expected = require_exact_window_handle(target, "window close")?;
    if unsafe { PostMessageW(expected, WM_CLOSE, 0, 0) } == 0 {
        return Err(UiaError::OperationFailed(format!(
            "PostMessageW(WM_CLOSE) failed: {}",
            std::io::Error::last_os_error()
        )));
    }
    for _ in 0..80 {
        if unsafe { IsWindow(expected) } == 0 {
            return Ok(());
        }
        thread::sleep(Duration::from_millis(25));
    }
    Err(UiaError::OperationFailed(
        "the exact window did not close after WM_CLOSE".into(),
    ))
}

fn live_window_identity(
    window_handle: windows_sys::Win32::Foundation::HWND,
) -> Option<WindowsWindowIdentity> {
    if window_handle.is_null() || unsafe { IsWindow(window_handle) } == 0 {
        return None;
    }
    let mut process_id = 0;
    unsafe { GetWindowThreadProcessId(window_handle, &mut process_id) };
    (process_id != 0).then_some(WindowsWindowIdentity {
        window_handle: window_handle as usize as u64,
        process_id,
    })
}

/// Sample the system and target GUI-thread state immediately after a scoped
/// synthetic mouse-button DOWN. This reports evidence; it does not claim that
/// an arbitrary target framework consumed the event.
pub fn snapshot_raw_pointer_input_after_down(
    target: UiaTarget,
    button: WindowsPointerButton,
) -> Result<WindowsRawInputSnapshot, UiaError> {
    let expected = target.window_handle as windows_sys::Win32::Foundation::HWND;
    if expected.is_null() || unsafe { IsWindow(expected) } == 0 {
        return Err(UiaError::InvalidTarget(
            "the exact target window no longer exists after button-down".into(),
        ));
    }
    let mut actual_target_process_id = 0;
    let target_thread =
        unsafe { GetWindowThreadProcessId(expected, &mut actual_target_process_id) };
    if target_thread == 0 || actual_target_process_id != target.process_id {
        return Err(UiaError::InvalidTarget(
            "the exact target window changed ownership after button-down".into(),
        ));
    }

    let virtual_key = match button {
        WindowsPointerButton::Left => VK_LBUTTON,
        WindowsPointerButton::Right => VK_RBUTTON,
        WindowsPointerButton::Middle => VK_MBUTTON,
    };
    let async_button_down =
        unsafe { GetAsyncKeyState(i32::from(virtual_key)) } as u16 & 0x8000 != 0;

    let foreground = live_window_identity(unsafe { GetForegroundWindow() });
    let foreground_relation = match foreground {
        Some(identity) if identity.window_handle == target.window_handle => {
            WindowsForegroundRelation::ExactTarget
        }
        Some(identity) if identity.process_id == target.process_id => {
            WindowsForegroundRelation::SameProcess
        }
        Some(_) => WindowsForegroundRelation::ForeignProcess,
        None => WindowsForegroundRelation::NoForeground,
    };

    let mut thread_info: GUITHREADINFO = unsafe { std::mem::zeroed() };
    thread_info.cbSize = std::mem::size_of::<GUITHREADINFO>() as u32;
    let capture_query_succeeded = unsafe { GetGUIThreadInfo(target_thread, &mut thread_info) } != 0;
    let target_thread_capture = capture_query_succeeded
        .then(|| live_window_identity(thread_info.hwndCapture))
        .flatten();
    let capture_owned_by_target_process =
        target_thread_capture.is_some_and(|identity| identity.process_id == target.process_id);

    Ok(WindowsRawInputSnapshot {
        async_button_down,
        target: WindowsWindowIdentity {
            window_handle: target.window_handle,
            process_id: target.process_id,
        },
        foreground,
        foreground_relation,
        target_thread_capture,
        capture_query_succeeded,
        capture_owned_by_target_process,
    })
}

pub struct UiaSession {
    buddy: Option<buddy_channel::Channel>,
    target: UiaTarget,
    bound_instance: Option<crate::ExactWindowPixelInstanceEvidence>,
    worker: Option<UiaWorker>,
    snapshot: Option<SnapshotState>,
    /// The immediately previous snapshot, retained so a token omitted from an
    /// incremental projection can still be rebound to its current element.
    previous_snapshot: Option<SnapshotState>,
    root_activation_snapshot: Option<(crate::ExactWindowPixelInstanceEvidence, std::time::Instant)>,
}

impl UiaSession {
    /// Retain the task's original native instance even across worker rebuilds.
    pub fn bind_instance(
        &mut self,
        original: crate::ExactWindowPixelInstanceEvidence,
    ) -> Result<(), UiaError> {
        if original.process_creation_time_100ns == 0
            || original.window_thread_id == 0
            || self.bound_instance.is_some_and(|bound| bound != original)
        {
            self.snapshot = None;
            self.previous_snapshot = None;
            self.root_activation_snapshot = None;
            return Err(UiaError::InvalidTarget(
                "UIA task window instance mismatch".into(),
            ));
        }
        self.bound_instance = Some(original);
        Ok(())
    }

    pub fn new(target: UiaTarget) -> Self {
        Self {
            target,
            bound_instance: None,
            buddy: buddy_channel::Channel::configured(target),
            worker: None,
            snapshot: None,
            previous_snapshot: None,
            root_activation_snapshot: None,
        }
    }

    pub fn snapshot(
        &mut self,
        max_nodes: u32,
        max_depth: u32,
        allow_owned_standard_menu_popup: bool,
    ) -> Result<Value, UiaError> {
        self.snapshot_scoped(
            max_nodes,
            max_depth,
            allow_owned_standard_menu_popup,
            crate::UiaSnapshotScope::All,
        )
    }

    pub fn snapshot_scoped(
        &mut self,
        max_nodes: u32,
        max_depth: u32,
        allow_owned_standard_menu_popup: bool,
        snapshot_scope: crate::UiaSnapshotScope,
    ) -> Result<Value, UiaError> {
        self.root_activation_snapshot = None;
        if let Some(channel) = self.buddy.as_mut() {
            self.snapshot = None;
            self.previous_snapshot = None;
            let (view, state) = channel.snapshot(max_nodes, snapshot_scope)?;
            self.snapshot = Some(state);
            return Ok(view);
        }
        let previous = self.snapshot.take();
        self.previous_snapshot = None;
        let before = self.checked_instance()?;
        self.bound_instance = Some(before);
        let payload = json!({
            "mode": "snapshot",
            "scope": self.scope(allow_owned_standard_menu_popup),
            "snapshot_scope": snapshot_scope.as_wire(),
            "max_depth": max_depth.clamp(1, 64),
            "max_nodes": max_nodes.clamp(1, 5_000),
        });
        let first = self.request(&payload);
        let raw = retry_read_only_after_backend_failure(first, || {
            self.worker = None;
            self.request(&payload)
        })
        .map_err(|error| match error {
            UiaError::WorkerReplyLost(message) => UiaError::BackendUnavailable(message),
            other => other,
        })?;
        ensure_ok(&raw)?;
        self.checked_instance()?;
        let (value, state) = normalize_scoped(
            &raw,
            self.target,
            snapshot_scope,
            before.process_creation_time_100ns,
            before.window_thread_id,
        )?;
        // Retain the previous state so tokens minted before this observation
        // can still be rebound to unchanged elements during an incremental
        // snapshot. Replaced on every snapshot, so only one generation survives.
        self.previous_snapshot = previous
            .filter(|prior| !state.filtered && !prior.filtered && prior.scope == state.scope);
        self.snapshot = Some(state);
        self.root_activation_snapshot = Some((before, std::time::Instant::now()));
        Ok(value)
    }

    fn checked_instance(&self) -> Result<crate::ExactWindowPixelInstanceEvidence, UiaError> {
        let current = crate::visible_capture::exact_window_instance_evidence(
            self.target.process_id,
            self.target.window_handle,
        )
        .map_err(|_| UiaError::InvalidTarget("Cannot verify the original UIA window".into()))?;
        if self
            .bound_instance
            .is_some_and(|original| original != current)
        {
            return Err(UiaError::InvalidTarget(
                "The original UIA window changed".into(),
            ));
        }
        Ok(current)
    }

    /// Keep only the process that talks to the exact-window provider. A new
    /// snapshot is mandatory before any element or activation can be used.
    #[must_use]
    pub fn into_readback(self) -> Option<Self> {
        let worker = self.worker?;
        Some(Self {
            worker: Some(worker),
            bound_instance: self.bound_instance,
            ..Self::new(self.target)
        })
    }

    pub fn mark_batch_mutated(&mut self) {
        if let Some(snapshot) = self.snapshot.as_mut() {
            snapshot.batch_mutated = true;
        }
    }

    pub fn perform(&mut self, action: &UiaAction) -> Result<Value, UiaError> {
        self.perform_inner(action, false, None)
    }

    /// Opt-in split dispatch. The caller must recheck interruption and the
    /// desktop immediately before the native Edit mutation.
    pub fn perform_with_edit_gate(
        &mut self,
        action: &UiaAction,
        gate: &dyn Fn() -> Result<(), UiaError>,
    ) -> Result<Value, UiaError> {
        self.perform_inner(action, false, Some(gate))
    }

    pub fn perform_batch_step(&mut self, action: &UiaAction) -> Result<Value, UiaError> {
        self.perform_inner(action, true, None)
    }

    fn perform_inner(
        &mut self,
        action: &UiaAction,
        preserve_snapshot: bool,
        edit_gate: Option<&dyn Fn() -> Result<(), UiaError>>,
    ) -> Result<Value, UiaError> {
        let history = &self.previous_snapshot;
        let state = self.snapshot.as_ref().ok_or_else(|| {
            UiaError::StaleSnapshot("take a fresh Windows UIA snapshot before acting".into())
        })?;
        let index = resolve_index_with_history(
            state,
            history.as_slice(),
            action.element_index,
            action.element_token.as_deref(),
        )?;
        let fence = state.fences[index].clone();
        if let Some(channel) = self.buddy.as_mut() {
            if preserve_snapshot {
                return Err(UiaError::UnsupportedAction(
                    "DCC Buddy navigation needs a fresh state for each action".into(),
                ));
            }
            self.snapshot = None;
            self.previous_snapshot = None;
            return channel.invoke(action, &fence.automation_id);
        }
        let owner = state
            .owners
            .get(index)
            .copied()
            .flatten()
            .ok_or_else(|| UiaError::StaleSnapshot("This node has no native owner".into()))?;
        if let Err(error) = self.checked_instance() {
            self.snapshot = None;
            self.previous_snapshot = None;
            self.root_activation_snapshot = None;
            return Err(error);
        }
        ensure_batch_target_identity_reusable(
            preserve_snapshot,
            state.batch_mutated,
            &fence.control_id,
        )?;
        reject_app_shell_text_target(action, &fence)?;
        let action_name = normalized_action(&action.action)?;
        let delivery_mode = action.delivery_mode.as_deref().unwrap_or("background");
        let background_lease = (delivery_mode == "background")
            .then(|| BackgroundForegroundLease::acquire(self.target.process_id));
        let foreground_before = background_lease.as_ref().map_or_else(
            || unsafe { GetForegroundWindow() } as usize,
            |lease| lease.saved_foreground,
        );
        let mut payload = json!({
            "mode": "act",
            "scope": self.scope(true),
            // Action lookup walks from the window root, while document-scoped
            // snapshots walk from the Document. A control deep inside a
            // document can exceed the snapshot's depth budget measured from
            // the window, so keep a generous bounded lookup depth. Fence,
            // scope, and target-policy checks remain unchanged.
            "max_depth": 256,
            "max_nodes": 5_000,
            "expected_fence": fence_value(&fence),
            "expected_owner": owner,
            "action": {
                "control_id": fence.control_id,
                "action": action_name,
                "delivery_mode": delivery_mode,
                "checked": action.checked.unwrap_or(false),
                "expected_file_path": action.expected_file_path,
                "expected_filter": action.expected_filter,
                "pattern_timeout_ms": action.pattern_timeout_ms,
            },
        });
        let cursor_before = (delivery_mode == "background")
            .then(physical_cursor_position)
            .flatten();
        let mut native_edit_sent = false;
        let raw = if let Some(gate) = edit_gate
            && native_edit::eligible(self.target, &fence, action)
            && native_edit::preflight(self.target, fence.native_window_handle as _)
        {
            payload["mode"] = json!("prepare_native_edit");
            self.request(&payload).and_then(|proof| {
                ensure_ok(&proof)?;
                if proof["route"] != "native_edit" {
                    payload["mode"] = json!("act");
                    payload["action"]["text"] = json!(action.text);
                    gate()?;
                    return self.request(&payload);
                }
                let response = native_edit::dispatch(
                    self.target,
                    &fence,
                    action.text.as_deref().unwrap(),
                    &proof,
                    gate,
                )?;
                native_edit_sent = true;
                Ok(response)
            })
        } else {
            payload["action"]["text"] = json!(action.text.as_deref().unwrap_or(""));
            self.request(&payload)
        };
        // Provider implementations may activate their window even when the
        // UIA client suppressed automatic focus. Observe this before restoration.
        let target_took_focus = if delivery_mode == "background" {
            let current = unsafe { GetForegroundWindow() };
            let mut pid = 0;
            if !current.is_null() {
                unsafe { GetWindowThreadProcessId(current, &mut pid) };
            }
            Some(current as usize != foreground_before && pid == self.target.process_id)
        } else {
            None
        };
        if !preserve_snapshot {
            self.snapshot = None;
            self.previous_snapshot = None;
            self.root_activation_snapshot = None;
        }
        let foreground = background_lease.map(BackgroundForegroundLease::finish);
        let foreground_restore_failed = foreground.as_ref().is_some_and(|(_, outcome)| {
            matches!(
                outcome,
                ForegroundRestoreOutcome::Completed { result: Err(_), .. }
            )
        });
        let raw = match raw.map_err(map_batch_worker_error) {
            Ok(raw) => raw,
            Err(error) => {
                self.snapshot = None;
                self.previous_snapshot = None;
                self.root_activation_snapshot = None;
                return Err(error);
            }
        };
        let mut result = match completed_action_result_with_evidence(
            &raw,
            delivery_mode,
            foreground_before,
            foreground,
        ) {
            Ok(result) => result,
            Err(error) => {
                self.snapshot = None;
                self.previous_snapshot = None;
                self.root_activation_snapshot = None;
                return Err(error);
            }
        };
        if native_edit_sent {
            result["native_edit_dispatched"] = json!(true);
        }
        if let Some(taken) = target_took_focus {
            result["target_foreground_before_restore"] = json!(taken);
            // This is an endpoint observation, distinct from the no-SendInput
            // contract. Do not attribute another user's motion to this action.
            result["cursor_position_changed"] =
                json!(cursor_change(cursor_before, physical_cursor_position()));
        }
        if foreground_restore_failed
            || result.get("success").and_then(Value::as_bool) == Some(false)
        {
            self.snapshot = None;
            self.previous_snapshot = None;
            self.root_activation_snapshot = None;
        } else if preserve_snapshot && let Some(snapshot) = self.snapshot.as_mut() {
            snapshot.batch_mutated = true;
        }
        if fence_requires_value_redaction(&fence) {
            redact_set_value_noop_result(&mut result);
        }
        Ok(result)
    }

    /// One existing-worker root request after explicit semantic activation failed.
    /// The request retains the existing 15-second worker timeout and cleanup;
    /// there is no startup, snapshot retry, or second SetFocus dispatch here.
    pub fn focus_root_after_activation_refusal(
        &mut self,
        before: crate::ExactWindowNativeState,
        mut diagnostic: WindowsForegroundActivationDiagnostic,
        activation_available: impl FnOnce() -> Result<(), UiaError>,
    ) -> crate::WindowsSemanticRootFocusOutcome {
        use crate::{
            WindowsSemanticRootFocusDiagnostic as Focus, WindowsSemanticRootFocusStatus as Status,
        };
        let mut focus = Focus {
            status: Status::UnavailableContext,
            focus_attempted: Some(false),
            provider_completed: false,
            foreground_observed: None,
        };
        let outcome = (|| -> Result<(), UiaError> {
            let snapshot = self.snapshot.take();
            let root_activation_snapshot = self.root_activation_snapshot.take();
            let snapshot = snapshot.ok_or_else(|| {
                UiaError::StaleSnapshot("root activation requires an existing UIA snapshot".into())
            })?;
            let (instance, observed_at) = root_activation_snapshot.ok_or_else(|| {
                UiaError::StaleSnapshot(
                    "root activation requires its original native instance".into(),
                )
            })?;
            if self.worker.is_none() {
                return Err(UiaError::BackendUnavailable(
                    "root activation cannot start a UIA worker".into(),
                ));
            }
            focus.status = Status::StaleContext;
            if observed_at.elapsed() > Duration::from_secs(5) {
                return Err(UiaError::StaleSnapshot(
                    "root activation UIA snapshot expired".into(),
                ));
            }
            focus.status = Status::PrerequisiteRejected;
            crate::exact_window_state::validate_instance(self.target, instance, &before)?;
            let frame = before.bounds.ok_or_else(|| {
                UiaError::InvalidTarget("root activation requires the original native frame".into())
            })?;
            let root = snapshot.fences.first().ok_or_else(|| {
                UiaError::StaleSnapshot("root activation snapshot has no root fence".into())
            })?;
            let payload = json!({
                "mode":"focus_root", "scope":self.scope(false),
                "expected_fence":fence_value(root),
            });
            activation_available()?;
            let current = crate::exact_window_native_state(
                self.target.process_id,
                self.target.window_handle,
            )?;
            crate::exact_window_state::validate_instance(self.target, instance, &current)?;
            let expected =
                require_available_window_handle(self.target, "semantic root activation")?;
            if observed_at.elapsed() > Duration::from_secs(5) {
                focus.status = Status::StaleContext;
                return Err(UiaError::StaleSnapshot(
                    "root activation UIA snapshot expired before dispatch".into(),
                ));
            }
            focus.status = Status::DispatchUnknown;
            focus.focus_attempted = Some(true);
            // Directly use the retained worker: request() must not cold-start one.
            let raw = self
                .worker
                .as_mut()
                .expect("worker checked above")
                .request(&payload)
                .map_err(|error| match error {
                    UiaError::WorkerReplyLost(message) => UiaError::BackendUnavailable(message),
                    other => other,
                })?;
            focus.focus_attempted = Some(
                raw.get("focus_attempted")
                    .and_then(Value::as_bool)
                    .unwrap_or(true),
            );
            focus.provider_completed =
                raw.get("provider_completed").and_then(Value::as_bool) == Some(true);
            match raw.get("root_focus_status").and_then(Value::as_str) {
                Some("completed")
                    if raw["ok"] == true
                        && focus.focus_attempted == Some(true)
                        && focus.provider_completed => {}
                Some("not_focusable") if focus.focus_attempted == Some(false) => {
                    focus.status = Status::NotFocusable;
                    return Err(UiaError::InvalidTarget(
                        "the exact UIA Window root is not keyboard focusable".into(),
                    ));
                }
                Some("prerequisite_rejected") if focus.focus_attempted == Some(false) => {
                    focus.status = Status::PrerequisiteRejected;
                    return Err(UiaError::InvalidTarget(
                        "the exact UIA Window root failed its action-time fence".into(),
                    ));
                }
                Some("provider_rejected") if focus.focus_attempted == Some(true) => {
                    focus.status = Status::ProviderRejected;
                    return Err(UiaError::OperationFailed(
                        "the UIA provider refused root focus".into(),
                    ));
                }
                _ => {
                    return Err(UiaError::BackendUnavailable(
                        "root focus completion could not be established".into(),
                    ));
                }
            }
            focus.status = Status::PostconditionFailed;
            let current = crate::exact_window_native_state(
                self.target.process_id,
                self.target.window_handle,
            )?;
            crate::exact_window_state::validate_instance(self.target, instance, &current)?;
            focus.foreground_observed = Some(current.foreground);
            if !current.foreground {
                focus.status = Status::ForegroundRefused;
                return Err(UiaError::OperationFailed(
                    "UIA root focus did not acquire the exact native foreground".into(),
                ));
            }
            require_available_window_handle(self.target, "semantic root activation completion")?;
            restore_window_frame_after_activation(expected, frame, &mut diagnostic)?;
            synchronize_activated_input_queue(expected, &diagnostic)?;
            let after = crate::exact_window_native_state(
                self.target.process_id,
                self.target.window_handle,
            )?;
            crate::exact_window_state::validate_instance(self.target, instance, &after)?;
            focus.foreground_observed = Some(after.foreground);
            if !after.foreground
                || !after.visible
                || after.minimized
                || after.maximized != before.maximized
                || after.bounds != Some(frame)
            {
                return Err(UiaError::OperationFailed(
                    "the exact native root activation postcondition changed".into(),
                ));
            }
            focus.status = Status::Activated;
            Ok(())
        })();
        let prerequisite_error = outcome.err().filter(|_| {
            focus.status == Status::PrerequisiteRejected && focus.focus_attempted == Some(false)
        });
        if focus.focus_attempted == Some(true) {
            diagnostic.final_foreground = live_window_identity(unsafe { GetForegroundWindow() });
        }
        diagnostic.semantic_root_focus = Some(focus);
        crate::WindowsSemanticRootFocusOutcome {
            diagnostic,
            prerequisite_error,
        }
    }

    fn scope(&self, allow_owned_standard_menu_popup: bool) -> Value {
        json!({
            "window_titles": [],
            "process_ids": [self.target.process_id],
            "process_names": [],
            "window_handles": [self.target.window_handle],
            "host_born": self.bound_instance.map(|i| i.process_creation_time_100ns),
            "host_thread": self.bound_instance.map(|i| i.window_thread_id),
            "native_scope_trusted": true,
            "allow_owned_standard_menu_popup": allow_owned_standard_menu_popup,
        })
    }

    fn request(&mut self, payload: &Value) -> Result<Value, UiaError> {
        if self.worker.is_none() {
            self.worker = Some(UiaWorker::start()?);
        }
        self.worker
            .as_mut()
            .expect("worker was initialized")
            .request(payload)
    }
}

pub(crate) fn reject_app_shell_text_target(
    action: &UiaAction,
    fence: &ElementFence,
) -> Result<(), UiaError> {
    let is_text_input = matches!(
        action.action.as_str(),
        "type" | "type_chars" | "set_text" | "set_value"
    );
    let is_web_url = action.text.as_deref().is_some_and(|text| {
        let text = text.trim();
        text.starts_with("https://") || text.starts_with("http://")
    });
    let name = fence.name.trim();
    let is_chat_title = name.eq_ignore_ascii_case("Chat title") || name == "聊天标题";

    if is_text_input && is_web_url && is_chat_title {
        return Err(UiaError::InvalidAction(
            "a chat title field cannot be used as a browser address target".into(),
        ));
    }
    Ok(())
}

pub(crate) fn ensure_batch_target_identity_reusable(
    preserve_snapshot: bool,
    batch_mutated: bool,
    control_id: &str,
) -> Result<(), UiaError> {
    if preserve_snapshot && batch_mutated && !is_stable_control_id(control_id) {
        return Err(UiaError::StaleSnapshot(
            "Windows UIA batch step cannot reuse a positional element token after a prior batch step without a fresh snapshot".into(),
        ));
    }
    Ok(())
}

pub(crate) fn map_batch_worker_error(error: UiaError) -> UiaError {
    match error {
        UiaError::WorkerReplyLost(message) => UiaError::CompletionUnknown(message),
        other => other,
    }
}

pub(crate) fn retry_read_only_after_backend_failure<T>(
    first: Result<T, UiaError>,
    retry: impl FnOnce() -> Result<T, UiaError>,
) -> Result<T, UiaError> {
    match first {
        Err(UiaError::BackendUnavailable(_) | UiaError::WorkerReplyLost(_)) => retry(),
        result => result,
    }
}

const SET_VALUE_NOOP_ERROR: &str = "set_value_noop";
const SET_VALUE_NOOP_SUGGESTED_FALLBACK: &str = "type --focused";
const REDACTED_VALUE: &str = "[REDACTED]";

pub(crate) fn fence_requires_value_redaction(fence: &ElementFence) -> bool {
    fence.is_password || fence.policy_category == "credential"
}

fn control_requires_value_redaction(raw: &Value) -> bool {
    let Some(control) = raw.get("control") else {
        return false;
    };
    control.get("is_password").and_then(Value::as_bool) == Some(true)
        || control.get("policy_category").and_then(Value::as_str) == Some("credential")
}

pub(crate) fn redact_set_value_noop_result(result: &mut Value) {
    if result.get("error").and_then(Value::as_str) == Some(SET_VALUE_NOOP_ERROR) {
        result["requested_value"] = json!(REDACTED_VALUE);
        result["observed_value"] = json!(REDACTED_VALUE);
    }
    if let Some(control) = result.get_mut("control").and_then(Value::as_object_mut)
        && control.get("value").is_some_and(|v| !v.is_null())
    {
        control.insert("value".into(), Value::Null);
    }
}

fn physical_cursor_position() -> Option<(i32, i32)> {
    use windows_sys::Win32::Foundation::POINT;
    use windows_sys::Win32::UI::WindowsAndMessaging::GetPhysicalCursorPos;
    let mut point = POINT { x: 0, y: 0 };
    // SAFETY: the API initializes this local POINT on success. The position
    // never leaves this process. Only the comparison is exposed to callers.
    (unsafe { GetPhysicalCursorPos(&mut point) } != 0).then_some((point.x, point.y))
}

pub(crate) fn cursor_change(before: Option<(i32, i32)>, after: Option<(i32, i32)>) -> Option<bool> {
    before.zip(after).map(|(start, end)| start != end)
}

pub(crate) fn completed_action_result_with_evidence(
    raw: &Value,
    delivery_mode: &str,
    foreground_before: usize,
    foreground_restore: Option<(usize, ForegroundRestoreOutcome)>,
) -> Result<Value, UiaError> {
    let is_set_value_noop = raw.get("ok").and_then(Value::as_bool) != Some(true)
        && raw.get("error").and_then(Value::as_str) == Some(SET_VALUE_NOOP_ERROR);
    if !is_set_value_noop {
        ensure_ok(raw)?;
    }
    let restore_attempted = foreground_restore.as_ref().is_some_and(|(_, outcome)| {
        matches!(
            outcome,
            ForegroundRestoreOutcome::Completed {
                attempted: true,
                ..
            }
        )
    });
    let foreground_restore = match foreground_restore {
        None => Value::Null,
        Some((_, ForegroundRestoreOutcome::Deferred)) => json!({
            "requested": true,
            "deferred": true,
            "status": "deferred",
        }),
        Some((_, ForegroundRestoreOutcome::Completed { result: Ok(()), .. })) => json!({
            "requested": true,
            "success": true,
        }),
        Some((
            _,
            ForegroundRestoreOutcome::Completed {
                result: Err(error), ..
            },
        )) => json!({
            "requested": true,
            "success": false,
            "message": error_detail(&error),
        }),
    };
    let foreground_after = unsafe { GetForegroundWindow() } as usize;
    let foreground_changed =
        foreground_before != 0 && foreground_before != foreground_after && foreground_after != 0;
    let uia_focus_attempted = raw.get("focus_attempted").and_then(Value::as_bool) == Some(true);
    let focus_mutation_attempted = uia_focus_attempted || restore_attempted || foreground_changed;
    let mut result = json!({
        "backend": "windows_uia",
        "success": !is_set_value_noop,
        "action_executed": true,
        "delivery_mode": delivery_mode,
        "focus_mutation_attempted": focus_mutation_attempted,
        "foreground_restore_attempted": restore_attempted,
        "foreground_changed": foreground_changed,
        "cursor_moved": false,
        "message": raw.get("message").cloned().unwrap_or(Value::Null),
        "control": raw.get("control").cloned().unwrap_or(Value::Null),
        "foreground_restore": foreground_restore,
    });
    if let Some(control) = result["control"].as_object_mut() {
        control.remove("scope_anchor");
    }
    if raw.get("status").and_then(Value::as_str) == Some("pending") {
        result["status"] = json!("pending");
        result["modal_may_have_opened"] = raw
            .get("modal_may_have_opened")
            .cloned()
            .unwrap_or(Value::Bool(true));
        result["via"] = raw
            .get("via")
            .cloned()
            .unwrap_or_else(|| json!("ui-automation"));
        if let Some(timeout_ms) = raw.get("timeout_ms").cloned() {
            result["timeout_ms"] = timeout_ms;
        }
    }
    if is_set_value_noop {
        result["error"] = json!(SET_VALUE_NOOP_ERROR);
        result["requested_value"] = raw
            .get("requested_value")
            .cloned()
            .unwrap_or_else(|| json!(""));
        result["observed_value"] = raw
            .get("observed_value")
            .cloned()
            .unwrap_or_else(|| json!(""));
        result["suggested_fallback"] = raw
            .get("suggested_fallback")
            .cloned()
            .filter(|value| value.as_str().is_some_and(|s| !s.is_empty()))
            .unwrap_or_else(|| json!(SET_VALUE_NOOP_SUGGESTED_FALLBACK));
        if control_requires_value_redaction(raw) {
            redact_set_value_noop_result(&mut result);
        }
    }
    Ok(result)
}

fn error_detail(error: &UiaError) -> &str {
    match error {
        UiaError::InvalidTarget(message)
        | UiaError::TargetMinimized(message)
        | UiaError::StaleSnapshot(message)
        | UiaError::PermissionDenied(message)
        | UiaError::InvalidAction(message)
        | UiaError::UnsupportedAction(message)
        | UiaError::NoAccessibilityProvider(message)
        | UiaError::BackendUnavailable(message)
        | UiaError::WorkerReplyLost(message)
        | UiaError::CompletionUnknown(message)
        | UiaError::OperationFailed(message) => message,
        UiaError::ActivationProbeFailed(_) => {
            "a window input queue did not answer the bounded activation responsiveness probe"
        }
        UiaError::InteractiveDesktopUnavailable { reason, .. } => reason,
        UiaError::ForegroundActivationRefused { reason, .. } => reason,
        UiaError::ProtocolMismatch { .. } => "UIA worker protocol mismatch",
        UiaError::UserInterrupted => "Windows window activation was interrupted",
        UiaError::Unsupported => "Windows UI Automation fallback is unavailable on this platform",
        UiaError::PostInput(source) => error_detail(source),
    }
}

fn foreground_activation_refused(
    reason: impl Into<String>,
    mut diagnostic: WindowsForegroundActivationDiagnostic,
) -> UiaError {
    diagnostic.final_foreground = live_window_identity(unsafe { GetForegroundWindow() });
    UiaError::ForegroundActivationRefused {
        reason: reason.into(),
        background_delivery_viable: true,
        suggested_delivery_mode: Some("background".into()),
        diagnostic: Some(Box::new(diagnostic)),
    }
}

fn activation_diagnostic(
    target: UiaTarget,
    expected: windows_sys::Win32::Foundation::HWND,
) -> WindowsForegroundActivationDiagnostic {
    WindowsForegroundActivationDiagnostic {
        caller_process_id: unsafe { GetCurrentProcessId() },
        caller_thread_id: unsafe { GetCurrentThreadId() },
        target: WindowsWindowIdentity {
            window_handle: target.window_handle,
            process_id: target.process_id,
        },
        target_thread_id: unsafe { GetWindowThreadProcessId(expected, std::ptr::null_mut()) },
        target_root_window_handle: unsafe { GetAncestor(expected, GA_ROOT) } as usize as u64,
        target_owner_window_handle: unsafe { GetWindow(expected, GW_OWNER) } as usize as u64,
        initial_foreground: live_window_identity(unsafe { GetForegroundWindow() }),
        final_foreground: None,
        // The existing activation and wrapper mutation phases fit within eleven
        // attempts. Never truncate a final detach or frame restoration result.
        attempts: Vec::with_capacity(16),
        foreground_poll_count: 0,
        semantic_root_focus: None,
        attached_focus: None,
    }
}

#[derive(Debug)]
pub(crate) enum ForegroundRestoreOutcome {
    Completed {
        attempted: bool,
        result: Result<(), UiaError>,
    },
    Deferred,
}

#[derive(Default)]
pub(crate) struct BackgroundForegroundState {
    active_count: usize,
    saved_foreground: usize,
    controlled_pids: Vec<u32>,
}

impl BackgroundForegroundState {
    pub(crate) fn begin_with_live(
        &mut self,
        live_foreground: usize,
        live_process_id: u32,
        process_id: u32,
    ) -> usize {
        if self.active_count == 0 {
            self.saved_foreground = live_foreground;
            self.controlled_pids.clear();
        } else if live_foreground != 0
            && live_process_id != 0
            && live_foreground != self.saved_foreground
            && !self.controlled_pids.contains(&live_process_id)
        {
            // Adopt a user-selected unrelated foreground window when a new lease joins.
            self.saved_foreground = live_foreground;
        }
        self.active_count += 1;
        if !self.controlled_pids.contains(&process_id) {
            self.controlled_pids.push(process_id);
        }
        self.saved_foreground
    }

    pub(crate) fn end(&mut self) -> Option<(usize, Vec<u32>)> {
        self.active_count = self.active_count.saturating_sub(1);
        if self.active_count > 0 {
            return None;
        }
        let controlled_pids = std::mem::take(&mut self.controlled_pids);
        let expected = self.saved_foreground;
        self.saved_foreground = 0;
        Some((expected, controlled_pids))
    }
}

fn background_foreground_state() -> &'static std::sync::Mutex<BackgroundForegroundState> {
    static STATE: std::sync::OnceLock<std::sync::Mutex<BackgroundForegroundState>> =
        std::sync::OnceLock::new();
    STATE.get_or_init(|| std::sync::Mutex::new(BackgroundForegroundState::default()))
}

struct BackgroundForegroundLease {
    saved_foreground: usize,
    finished: bool,
}

impl BackgroundForegroundLease {
    fn acquire(process_id: u32) -> Self {
        let mut state = background_foreground_state()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let live = (unsafe { GetForegroundWindow() }) as usize;
        let mut live_pid = 0;
        if state.active_count > 0 && live != 0 && live != state.saved_foreground {
            unsafe { GetWindowThreadProcessId(live as _, &mut live_pid) };
        }
        let saved_foreground = state.begin_with_live(live, live_pid, process_id);
        Self {
            saved_foreground,
            finished: false,
        }
    }

    fn finish(mut self) -> (usize, ForegroundRestoreOutcome) {
        self.finished = true;
        finish_background_foreground(self.saved_foreground)
    }
}

impl Drop for BackgroundForegroundLease {
    fn drop(&mut self) {
        if !self.finished {
            let _ = finish_background_foreground(self.saved_foreground);
        }
    }
}

fn finish_background_foreground(saved_foreground: usize) -> (usize, ForegroundRestoreOutcome) {
    let mut state = background_foreground_state()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let Some((expected, controlled_pids)) = state.end() else {
        return (saved_foreground, ForegroundRestoreOutcome::Deferred);
    };
    let (attempted, result) = restore_foreground_for_pids(expected, &controlled_pids);
    (
        expected,
        ForegroundRestoreOutcome::Completed { attempted, result },
    )
}

fn restore_foreground_for_pids(
    expected: usize,
    controlled_pids: &[u32],
) -> (bool, Result<(), UiaError>) {
    if !foreground_restore_still_required_for_pids(expected, controlled_pids) {
        return (false, Ok(()));
    }
    let expected = expected as windows_sys::Win32::Foundation::HWND;
    if expected.is_null() || unsafe { IsWindow(expected) } == 0 {
        return (false, Err(background_delivery_error()));
    }
    unsafe { SetForegroundWindow(expected) };
    if !foreground_restore_still_required_for_pids(expected as usize, controlled_pids) {
        return (true, Ok(()));
    }

    let current = unsafe { GetForegroundWindow() };
    let current_thread = unsafe { GetCurrentThreadId() };
    let foreground_thread = unsafe { GetWindowThreadProcessId(current, std::ptr::null_mut()) };
    let expected_thread = unsafe { GetWindowThreadProcessId(expected, std::ptr::null_mut()) };
    let attached_foreground = foreground_thread != 0
        && foreground_thread != current_thread
        && unsafe { AttachThreadInput(current_thread, foreground_thread, 1) } != 0;
    let attached_expected = expected_thread != 0
        && expected_thread != current_thread
        && expected_thread != foreground_thread
        && unsafe { AttachThreadInput(current_thread, expected_thread, 1) } != 0;
    unsafe {
        BringWindowToTop(expected);
        SetForegroundWindow(expected);
    }
    let mut preserved = false;
    for _ in 0..20 {
        if !foreground_restore_still_required_for_pids(expected as usize, controlled_pids) {
            preserved = true;
            break;
        }
        thread::sleep(Duration::from_millis(5));
    }
    unsafe {
        if attached_expected {
            AttachThreadInput(current_thread, expected_thread, 0);
        }
        if attached_foreground {
            AttachThreadInput(current_thread, foreground_thread, 0);
        }
    }
    if preserved {
        (true, Ok(()))
    } else {
        (true, Err(background_delivery_error()))
    }
}

pub fn activate_window(
    target: UiaTarget,
    activation_available: impl FnMut() -> Result<(), UiaError>,
) -> Result<(), UiaError> {
    activate_window_reporting_input(target, activation_available).map(|_| ())
}

/// Activate `target` while reporting whether a bare Alt-tap input event was
/// inserted into the OS input queue during activation.
pub fn activate_window_reporting_input(
    target: UiaTarget,
    mut activation_available: impl FnMut() -> Result<(), UiaError>,
) -> Result<bool, UiaError> {
    let expected = require_available_window_handle(target, "activation frame capture")?;
    let mut diagnostic = activation_diagnostic(target, expected);
    activation_available()?;
    let before = crate::exact_window_native_state(target.process_id, target.window_handle)?;
    crate::exact_window_state::validate_instance(target, before.instance, &before)?;
    let frame_before_activation = before
        .bounds
        .filter(|_| before.visible && !before.minimized);
    let alt_tap_sent = activate_window_after_gate(
        target,
        before.instance,
        &mut diagnostic,
        &mut activation_available,
    )?;
    let finalize = (|| {
        let instance = before.instance;
        let expected = require_available_window_handle(target, "activation final validation")?;
        let state = crate::exact_window_native_state(target.process_id, target.window_handle)?;
        crate::exact_window_state::validate_instance(target, instance, &state)?;
        if let Some(frame) = frame_before_activation {
            restore_window_frame_after_activation(expected, frame, &mut diagnostic)?;
        }
        synchronize_activated_input_queue(expected, &diagnostic)?;
        let state = crate::exact_window_native_state(target.process_id, target.window_handle)?;
        crate::exact_window_state::validate_instance(target, instance, &state)?;
        if unsafe { GetForegroundWindow() } != expected {
            return Err(foreground_activation_refused(
                "the exact target was no longer foreground at activation final validation",
                diagnostic,
            ));
        }
        Ok(())
    })();
    if let Err(error) = finalize {
        return Err(if alt_tap_sent {
            mark_post_input_desktop_unavailable(error)
        } else {
            error
        });
    }
    Ok(alt_tap_sent)
}

fn with_activation_frame_coordinates(
    operation: impl FnOnce() -> Result<(), UiaError>,
) -> Result<(), UiaError> {
    let _dpi = ThreadDpiAwarenessGuard::per_monitor_v2().map_err(|_| {
        UiaError::OperationFailed("native physical coordinate scope is unavailable".into())
    })?;
    operation()
}

fn restore_window_frame_after_activation(
    expected: windows_sys::Win32::Foundation::HWND,
    requested: [i32; 4],
    diagnostic: &mut WindowsForegroundActivationDiagnostic,
) -> Result<(), UiaError> {
    with_activation_frame_coordinates(|| {
        let mut current = RECT::default();
        if unsafe { GetWindowRect(expected, &mut current) } == 0 {
            return Err(UiaError::OperationFailed(
                "Windows could not read the exact target frame after activation".into(),
            ));
        }
        let actual = [
            current.left,
            current.top,
            current.right - current.left,
            current.bottom - current.top,
        ];
        if window_frame_matches(actual, requested) {
            return Ok(());
        }
        let [x, y, width, height] = requested;
        let api_return = unsafe {
            SetWindowPos(
                expected,
                std::ptr::null_mut(),
                x,
                y,
                width,
                height,
                SWP_ASYNCWINDOWPOS | SWP_NOZORDER | SWP_SHOWWINDOW,
            )
        };
        let os_error = (api_return == 0).then(|| unsafe { GetLastError() });
        diagnostic
            .attempts
            .push(WindowsForegroundActivationAttempt::new(
                WindowsForegroundActivationPhase::RestoreTargetFrame,
                api_return,
                None,
                os_error,
            ));
        if let Some(os_error) = os_error {
            return Err(UiaError::OperationFailed(format!(
                "SetWindowPos failed while preserving the activation frame: {}",
                std::io::Error::from_raw_os_error(os_error as i32)
            )));
        }
        for _ in 0..40 {
            let mut rect = RECT::default();
            if unsafe { GetWindowRect(expected, &mut rect) } != 0 {
                let actual = [
                    rect.left,
                    rect.top,
                    rect.right - rect.left,
                    rect.bottom - rect.top,
                ];
                if window_frame_matches(actual, requested) {
                    return Ok(());
                }
            }
            thread::sleep(Duration::from_millis(5));
        }
        Err(UiaError::OperationFailed(
            "the exact target frame changed during activation and could not be restored".into(),
        ))
    })
}

fn synchronize_activated_input_queue(
    expected: windows_sys::Win32::Foundation::HWND,
    diagnostic: &WindowsForegroundActivationDiagnostic,
) -> Result<(), UiaError> {
    probe_activation_input_queue(
        expected,
        ActivationProbeRole::Target,
        ActivationProbePhase::FinalSynchronization,
    )?;
    if unsafe { GetForegroundWindow() } != expected {
        return Err(foreground_activation_refused(
            "the exact target lost foreground while synchronizing activation input",
            diagnostic.clone(),
        ));
    }
    Ok(())
}

/// Upgrade an error raised after OS input (such as a bare Alt tap) may already
/// have been inserted so callers never receive `NotSent`.
pub fn mark_post_input_desktop_unavailable(error: UiaError) -> UiaError {
    match error {
        UiaError::InteractiveDesktopUnavailable {
            stage,
            reason,
            recovery,
        } => {
            let mut recovery = recovery.unwrap_or_default();
            recovery.phase = Some(crate::InteractiveDesktopErrorPhase::ActivationDispatch);
            recovery.focus_mutation_attempted = Some(true);
            recovery.input_sent = Some(crate::InteractiveDesktopInputState::Sent);
            recovery.completion = Some(crate::InteractiveDesktopCompletionState::Unknown);
            recovery.effect_unknown = Some(true);
            recovery.automatic_input = Some(false);
            recovery.blind_retry = Some(false);
            recovery.fresh_observation_required = Some(true);
            UiaError::InteractiveDesktopUnavailable {
                stage,
                reason,
                recovery: Some(recovery),
            }
        }
        already @ UiaError::PostInput(_) => already,
        other => UiaError::PostInput(Box::new(other)),
    }
}

fn unlock_foreground_lock_with_bare_alt_tap(
    expected_hwnd: windows_sys::Win32::Foundation::HWND,
    diagnostic: &mut WindowsForegroundActivationDiagnostic,
    activation_available: &mut impl FnMut() -> Result<(), UiaError>,
) -> Result<bool, UiaError> {
    activation_available()?;
    let mut alt_tap = [
        INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: VK_MENU,
                    wScan: 0,
                    dwFlags: 0,
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        },
        INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: VK_MENU,
                    wScan: 0,
                    dwFlags: KEYEVENTF_KEYUP,
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        },
    ];
    let inserted = unsafe {
        SendInput(
            alt_tap.len() as u32,
            alt_tap.as_mut_ptr(),
            std::mem::size_of::<INPUT>() as i32,
        )
    };
    let api_return = if inserted == alt_tap.len() as u32 {
        unsafe { SetForegroundWindow(expected_hwnd) }
    } else {
        0
    };
    let os_error = (api_return == 0).then(|| unsafe { GetLastError() });
    diagnostic
        .attempts
        .push(WindowsForegroundActivationAttempt::new(
            WindowsForegroundActivationPhase::RaisedForegroundRequest,
            api_return,
            None,
            os_error,
        ));
    Ok(inserted > 0)
}

fn activate_window_after_gate(
    target: UiaTarget,
    instance: crate::ExactWindowPixelInstanceEvidence,
    diagnostic: &mut WindowsForegroundActivationDiagnostic,
    activation_available: &mut impl FnMut() -> Result<(), UiaError>,
) -> Result<bool, UiaError> {
    use WindowsForegroundActivationPhase as Phase;
    let expected = require_available_window_handle(target, "activation")?;
    if unsafe { GetForegroundWindow() } == expected {
        return Ok(false);
    }

    let api_return = unsafe { SetForegroundWindow(expected) };
    diagnostic
        .attempts
        .push(WindowsForegroundActivationAttempt::new(
            Phase::InitialForegroundRequest,
            api_return,
            None,
            None,
        ));
    if unsafe { GetForegroundWindow() } == expected {
        return Ok(false);
    }

    let expected = require_available_window_handle(target, "fallback activation")?;
    let insert_after = match activation_raise_mode() {
        ActivationRaiseMode::NonTopMost => HWND_TOP,
    };
    let api_return = unsafe {
        SetWindowPos(
            expected,
            insert_after,
            0,
            0,
            0,
            0,
            SWP_ASYNCWINDOWPOS | SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW,
        )
    };
    let os_error = (api_return == 0).then(|| unsafe { GetLastError() });
    diagnostic
        .attempts
        .push(WindowsForegroundActivationAttempt::new(
            Phase::NonTopmostRaise,
            api_return,
            None,
            os_error,
        ));
    let api_return = unsafe { SetForegroundWindow(expected) };
    diagnostic
        .attempts
        .push(WindowsForegroundActivationAttempt::new(
            Phase::RaisedForegroundRequest,
            api_return,
            None,
            None,
        ));
    let mut alt_tap_sent = false;
    let should_alt_tap = crate::should_retry_with_alt_tap(
        unsafe { GetForegroundWindow() } as usize,
        expected as usize,
        api_return,
    );
    if should_alt_tap {
        alt_tap_sent =
            unlock_foreground_lock_with_bare_alt_tap(expected, diagnostic, activation_available)?;
    }
    let post_alt_tap = (|| {
        if should_alt_tap && unsafe { GetForegroundWindow() } != expected {
            let mut attached_gate = || {
                let result = activation_available();
                if alt_tap_sent {
                    result.map_err(mark_post_input_desktop_unavailable)
                } else {
                    result
                }
            };
            activate_with_attached_input(
                target,
                instance,
                expected,
                diagnostic,
                &mut attached_gate,
            )?;
        }
        let reads = std::cell::Cell::new(0u8);
        let activation = crate::queued_activation::run_queued_activation(
            target,
            instance,
            || {
                reads.set(reads.get().saturating_add(1));
                crate::exact_window_native_state(target.process_id, target.window_handle)
            },
            || {
                let api_return = unsafe { ShowWindowAsync(expected, SW_SHOW) };
                diagnostic
                    .attempts
                    .push(WindowsForegroundActivationAttempt::new(
                        Phase::QueuedShowWindowRequest,
                        api_return,
                        None,
                        None,
                    ));
                api_return
            },
            || thread::sleep(Duration::from_millis(5)),
        );
        diagnostic.foreground_poll_count += reads.get().saturating_sub(1);
        let activated = activation?;
        if activated {
            Ok(())
        } else {
            Err(foreground_activation_refused(
                "Windows could not make the exact target window foreground",
                diagnostic.clone(),
            ))
        }
    })();
    match post_alt_tap {
        Ok(()) => Ok(alt_tap_sent),
        Err(error) if alt_tap_sent => Err(mark_post_input_desktop_unavailable(error)),
        Err(error) => Err(error),
    }
}

fn activate_with_attached_input(
    target: UiaTarget,
    instance: crate::ExactWindowPixelInstanceEvidence,
    expected: windows_sys::Win32::Foundation::HWND,
    diagnostic: &mut WindowsForegroundActivationDiagnostic,
    activation_available: &mut impl FnMut() -> Result<(), UiaError>,
) -> Result<(), UiaError> {
    use WindowsForegroundActivationPhase as Phase;
    let current_thread = unsafe { GetCurrentThreadId() };
    let foreground = unsafe { GetForegroundWindow() };
    let foreground_thread = unsafe { GetWindowThreadProcessId(foreground, std::ptr::null_mut()) };
    let expected_thread = unsafe { GetWindowThreadProcessId(expected, std::ptr::null_mut()) };
    let (attached_foreground, attached_expected) =
        crate::attached_focus::run_responsive_attachment(
            &mut *activation_available,
            || {
                // Probe while input queues are still independent.
                if expected_thread != current_thread {
                    probe_activation_input_queue(
                        expected,
                        ActivationProbeRole::Target,
                        ActivationProbePhase::BeforeInputAttachment,
                    )?;
                }
                if !foreground.is_null()
                    && foreground != expected
                    && foreground_thread != current_thread
                {
                    probe_activation_input_queue(
                        foreground,
                        ActivationProbeRole::Foreground,
                        ActivationProbePhase::BeforeInputAttachment,
                    )?;
                }
                Ok(())
            },
            || {
                let mut attach = |phase, related_thread_id, enabled| {
                    let api_return =
                        unsafe { AttachThreadInput(current_thread, related_thread_id, enabled) };
                    let os_error = (api_return == 0).then(|| unsafe { GetLastError() });
                    diagnostic
                        .attempts
                        .push(WindowsForegroundActivationAttempt::new(
                            phase,
                            api_return,
                            Some(related_thread_id),
                            os_error,
                        ));
                    api_return != 0
                };
                let attached_foreground = foreground_thread != 0
                    && foreground_thread != current_thread
                    && attach(Phase::AttachForegroundInput, foreground_thread, 1);
                let attached_expected = expected_thread != 0
                    && expected_thread != current_thread
                    && expected_thread != foreground_thread
                    && attach(Phase::AttachTargetInput, expected_thread, 1);
                Ok((attached_foreground, attached_expected))
            },
        )?;
    // The caller may be a background Host thread while the target belongs to
    // another GUI thread. Grant the target a foreground request where Windows
    // permits it, then establish active/focus state while the input queues are
    // attached before asking SetForegroundWindow to commit the switch.
    unsafe {
        AllowSetForegroundWindow(target.process_id);
        SetFocus(expected);
    }
    let api_return = unsafe { BringWindowToTop(expected) };
    diagnostic
        .attempts
        .push(WindowsForegroundActivationAttempt::new(
            Phase::BringTargetToTop,
            api_return,
            None,
            None,
        ));
    let api_return = unsafe { SetForegroundWindow(expected) };
    diagnostic
        .attempts
        .push(WindowsForegroundActivationAttempt::new(
            Phase::AttachedForegroundRequest,
            api_return,
            None,
            None,
        ));
    let (focus, outcome) = crate::attached_focus::run_attached_focus(
        target,
        instance,
        crate::attached_focus::AttachedInputQueues {
            caller_thread_id: current_thread,
            target_thread_id: expected_thread,
            foreground_thread_id: foreground_thread,
            attached_target: attached_expected,
            attached_foreground,
        },
        || {
            activation_available()?;
            if unsafe { GetAncestor(expected, GA_ROOT) } != expected {
                return Err(UiaError::InvalidTarget(
                    "attached focus requires the exact top-level root".into(),
                ));
            }
            if unsafe { IsWindowEnabled(expected) } == 0 {
                return Err(UiaError::InvalidTarget(
                    "attached focus requires an enabled exact target".into(),
                ));
            }
            crate::exact_window_native_state(target.process_id, target.window_handle)
        },
        || {
            unsafe { SetLastError(0) };
            let previous = unsafe { SetFocus(expected) };
            let last_error_on_null = previous.is_null().then(|| unsafe { GetLastError() });
            Ok(crate::attached_focus::AttachedFocusCall {
                previous_focus_window_handle: previous as usize as u64,
                last_error_on_null,
                foreground_observed: unsafe { GetForegroundWindow() } == expected,
            })
        },
        || {
            for (attached, related_thread_id, phase) in [
                (attached_expected, expected_thread, Phase::DetachTargetInput),
                (
                    attached_foreground,
                    foreground_thread,
                    Phase::DetachForegroundInput,
                ),
            ] {
                if attached {
                    let api_return =
                        unsafe { AttachThreadInput(current_thread, related_thread_id, 0) };
                    let os_error = (api_return == 0).then(|| unsafe { GetLastError() });
                    diagnostic
                        .attempts
                        .push(WindowsForegroundActivationAttempt::new(
                            phase,
                            api_return,
                            Some(related_thread_id),
                            os_error,
                        ));
                }
            }
        },
    );
    diagnostic.attached_focus = focus;
    outcome
}

fn require_exact_window_handle(
    target: UiaTarget,
    operation: &str,
) -> Result<windows_sys::Win32::Foundation::HWND, UiaError> {
    let expected = target.window_handle as windows_sys::Win32::Foundation::HWND;
    let exists = !expected.is_null() && unsafe { IsWindow(expected) } != 0;
    let mut actual_process_id = 0;
    if exists {
        unsafe { GetWindowThreadProcessId(expected, &mut actual_process_id) };
    }
    if !exact_window_ownership_matches(exists, target.process_id, actual_process_id) {
        return Err(UiaError::InvalidTarget(format!(
            "the exact {operation} target no longer exists or belongs to the granted process"
        )));
    }
    Ok(expected)
}

fn require_available_window_handle(
    target: UiaTarget,
    operation: &str,
) -> Result<windows_sys::Win32::Foundation::HWND, UiaError> {
    let expected = require_exact_window_handle(target, operation)?;
    let exists = unsafe { IsWindow(expected) } != 0;
    let visible = exists && unsafe { IsWindowVisible(expected) } != 0;
    let minimized = exists && unsafe { IsIconic(expected) } != 0;
    let mut actual_process_id = 0;
    if exists {
        unsafe { GetWindowThreadProcessId(expected, &mut actual_process_id) };
    }
    if !exact_window_available_for_activation(
        exists,
        visible,
        minimized,
        target.process_id,
        actual_process_id,
    ) {
        let message = format!("the exact {operation} target must be visible and not minimized");
        return Err(if minimized {
            UiaError::TargetMinimized(message)
        } else {
            UiaError::InvalidTarget(message)
        });
    }
    Ok(expected)
}

pub(crate) const fn exact_window_ownership_matches(
    window_exists: bool,
    expected_process_id: u32,
    actual_process_id: u32,
) -> bool {
    window_exists && actual_process_id != 0 && actual_process_id == expected_process_id
}

pub(crate) const fn exact_window_available_for_activation(
    window_exists: bool,
    visible: bool,
    minimized: bool,
    expected_process_id: u32,
    actual_process_id: u32,
) -> bool {
    exact_window_ownership_matches(window_exists, expected_process_id, actual_process_id)
        && visible
        && !minimized
}

pub(crate) fn input_gated_window_mutation<T, E>(
    input_available: impl FnOnce() -> Result<(), E>,
    mutation: impl FnOnce() -> Result<T, E>,
) -> Result<T, E> {
    input_available()?;
    mutation()
}

/// Restore minimized or maximized state, then foreground one exact native instance.
/// No input is injected and no other process window is eligible.
pub fn restore_and_activate_window(
    target: UiaTarget,
    restore_input_available: impl FnMut() -> Result<(), UiaError>,
    activate_input_available: impl FnMut() -> Result<(), UiaError>,
) -> Result<crate::ExactWindowRestoreOutcome, crate::ExactWindowRestoreError> {
    use crate::exact_window_restore::{
        classify_restore_result, run_exact_restore_activate_sequence,
        run_restored_foreground_request,
    };
    let expected = require_exact_window_handle(target, "restore")
        .map_err(crate::ExactWindowRestoreError::BeforeDispatch)?;
    let mut diagnostic = activation_diagnostic(target, expected);
    let restore_api_returns = std::cell::RefCell::new(Vec::new());
    let attempted = std::cell::Cell::new(false);
    let native_instance = std::cell::Cell::new(None);
    let activation_gate = std::cell::RefCell::new(activate_input_available);
    let result = run_exact_restore_activate_sequence(
        target,
        restore_input_available,
        || (activation_gate.borrow_mut())(),
        || {
            let state = crate::exact_window_native_state(target.process_id, target.window_handle)?;
            if native_instance.get().is_none() {
                native_instance.set(Some(state.instance));
            }
            Ok(state)
        },
        || {
            attempted.set(true);
            let api_return = unsafe { ShowWindowAsync(expected, SW_RESTORE) };
            restore_api_returns.borrow_mut().push(api_return);
            if api_return == 0 {
                return Err(UiaError::OperationFailed(
                    "Windows refused to request restoration of the exact target".into(),
                ));
            }
            Ok(())
        },
        || {
            for &api_return in restore_api_returns.borrow().iter() {
                diagnostic
                    .attempts
                    .push(WindowsForegroundActivationAttempt::new(
                        WindowsForegroundActivationPhase::RestoreWindow,
                        api_return,
                        None,
                        None,
                    ));
            }
            let activation_reads = std::cell::Cell::new(0u8);
            let activation_result = run_restored_foreground_request(
                target,
                native_instance
                    .get()
                    .expect("restore sequence bound its first native read"),
                || (activation_gate.borrow_mut())(),
                || {
                    activation_reads.set(activation_reads.get().saturating_add(1));
                    crate::exact_window_native_state(target.process_id, target.window_handle)
                },
                || {
                    attempted.set(true);
                    let api_return = unsafe { SetForegroundWindow(expected) };
                    diagnostic
                        .attempts
                        .push(WindowsForegroundActivationAttempt::new(
                            WindowsForegroundActivationPhase::InitialForegroundRequest,
                            api_return,
                            None,
                            None,
                        ));
                    Ok(())
                },
                || thread::sleep(Duration::from_millis(5)),
            );
            diagnostic.foreground_poll_count += activation_reads.get().saturating_sub(1);
            let activated = activation_result?;
            if !activated {
                return Err(foreground_activation_refused(
                    "Windows refused the single explicit restored-target foreground request",
                    diagnostic.clone(),
                ));
            }
            synchronize_activated_input_queue(expected, &diagnostic)
        },
        || thread::sleep(Duration::from_millis(10)),
    );
    classify_restore_result(result, attempted.get()).map(|state| crate::ExactWindowRestoreOutcome {
        state,
        window_mutation_attempted: attempted.get(),
    })
}

fn foreground_restore_still_required_for_pids(expected: usize, controlled_pids: &[u32]) -> bool {
    let current = unsafe { GetForegroundWindow() };
    let mut current_process_id = 0;
    if !current.is_null() {
        unsafe { GetWindowThreadProcessId(current, &mut current_process_id) };
    }
    foreground_restore_required(
        expected,
        current as usize,
        current_process_id,
        controlled_pids,
    )
}

pub(crate) fn foreground_restore_required(
    expected: usize,
    current: usize,
    current_process_id: u32,
    controlled_process_ids: &[u32],
) -> bool {
    current != expected && (current == 0 || controlled_process_ids.contains(&current_process_id))
}

fn background_delivery_error() -> UiaError {
    UiaError::OperationFailed(
        "Windows UIA action completed but could not preserve the foreground window".into(),
    )
}

fn normalized_action(action: &str) -> Result<&str, UiaError> {
    match action {
        "set_value" => Ok("set_text"),
        "click" | "toggle" | "set_text" | "focus" | "select_option" => Ok(action),
        _ => Err(UiaError::InvalidAction(format!(
            "semantic action {action:?} is not supported by Windows UIA"
        ))),
    }
}

fn fence_value(fence: &ElementFence) -> Value {
    json!({
        "identity": fence.identity,
        "is_password": fence.is_password,
        "name": fence.name,
        "automation_id": fence.automation_id,
        "class_name": fence.class_name,
        "policy_tier": fence.policy_tier,
        "policy_category": fence.policy_category,
        "process_id": fence.process_id,
        "native_window_handle": fence.native_window_handle,
    })
}

pub(crate) fn ensure_ok(value: &Value) -> Result<(), UiaError> {
    if value.get("ok").and_then(Value::as_bool) == Some(true) {
        return Ok(());
    }
    let message = value
        .get("message")
        .and_then(Value::as_str)
        .unwrap_or("request failed")
        .to_owned();
    match value
        .get("error")
        .and_then(Value::as_str)
        .unwrap_or_default()
    {
        "stale_observation" | "not_found" => Err(UiaError::StaleSnapshot(message)),
        "permission_denied" => Err(UiaError::PermissionDenied(message)),
        "control_disabled" => Err(UiaError::InvalidAction(message)),
        "invalid_target" | "missing_window" => Err(UiaError::InvalidTarget(message)),
        "unsupported_action" => Err(UiaError::UnsupportedAction(message)),
        "no_accessibility_provider" => Err(UiaError::NoAccessibilityProvider(message)),
        _ => Err(UiaError::OperationFailed(message)),
    }
}

pub(crate) struct UiaWorker {
    process_id: u32,
    child: Option<Child>,
    stdin: Option<ChildStdin>,
    responses: Receiver<Vec<u8>>,
    stdout_reader: Option<JoinHandle<()>>,
    stderr_reader: Option<JoinHandle<Vec<u8>>>,
    stderr: Vec<u8>,
}

mod buddy_channel;
mod native_edit;
mod snapshot_budget;
mod uia_shell;

impl UiaWorker {
    pub(crate) fn start() -> Result<Self, UiaError> {
        let command = uia_shell::command()?;
        Self::start_with(&command)
    }

    fn start_with(command: &std::path::Path) -> Result<Self, UiaError> {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;

        let script = worker_script();
        let child = Command::new(command)
            .args([
                "-NoLogo",
                "-NoProfile",
                "-NonInteractive",
                "-Command",
                POWERSHELL_STDIN_BOOTSTRAP,
            ])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .creation_flags(CREATE_NO_WINDOW)
            .spawn();
        let mut child = match child {
            Ok(child) => child,
            Err(error) => {
                return Err(UiaError::BackendUnavailable(format!(
                    "start UIA worker: {error}"
                )));
            }
        };
        let process_id = child.id();
        let mut stdin = child.stdin.take().expect("piped UIA stdin");
        let encoded_script = base64::engine::general_purpose::STANDARD.encode(script.as_bytes());
        if let Err(error) = writeln!(stdin, "{encoded_script}").and_then(|()| stdin.flush()) {
            let _ = child.kill();
            let _ = child.wait();
            return Err(UiaError::BackendUnavailable(format!(
                "load in-memory UIA worker: {error}"
            )));
        }
        let stdout = child.stdout.take().expect("piped UIA stdout");
        let stderr = child.stderr.take().expect("piped UIA stderr");
        let (sender, responses) = mpsc::channel();
        let stdout_reader = thread::spawn(move || {
            let mut reader = BufReader::new(stdout);
            loop {
                let mut response = Vec::new();
                match reader.read_until(b'\n', &mut response) {
                    Ok(0) | Err(_) => break,
                    Ok(_) => {
                        while response
                            .last()
                            .is_some_and(|byte| matches!(byte, b'\r' | b'\n'))
                        {
                            response.pop();
                        }
                        if sender.send(response).is_err() {
                            break;
                        }
                    }
                }
            }
        });
        let stderr_reader = thread::spawn(move || read_bounded(stderr, STDERR_LIMIT));
        let mut worker = Self {
            process_id,
            child: Some(child),
            stdin: Some(stdin),
            responses,
            stdout_reader: Some(stdout_reader),
            stderr_reader: Some(stderr_reader),
            stderr: Vec::new(),
        };
        worker.wait_until_ready()?;
        Ok(worker)
    }

    fn wait_until_ready(&mut self) -> Result<(), UiaError> {
        let response = match self.responses.recv_timeout(STARTUP_TIMEOUT) {
            Ok(response) => response,
            Err(RecvTimeoutError::Timeout) => {
                return Err(self.fail(format!(
                    "UIA worker startup timed out after {} seconds",
                    STARTUP_TIMEOUT.as_secs()
                )));
            }
            Err(RecvTimeoutError::Disconnected) => {
                return Err(self.fail("UIA worker closed during startup"));
            }
        };
        let response: Value = serde_json::from_slice(&response)
            .map_err(|error| self.fail(format!("decode UIA worker readiness: {error}")))?;
        validate_worker_readiness_message(&response, self.process_id)?;
        Ok(())
    }

    pub(crate) fn request(&mut self, payload: &Value) -> Result<Value, UiaError> {
        if let Some(status) = self
            .child
            .as_mut()
            .ok_or_else(|| UiaError::BackendUnavailable("UIA worker is unavailable".into()))?
            .try_wait()
            .map_err(|error| UiaError::BackendUnavailable(format!("poll UIA worker: {error}")))?
        {
            return Err(self.fail(format!("UIA worker exited with status {status}")));
        }
        let mut payload = payload.clone();
        let payload = payload.as_object_mut().ok_or_else(|| {
            UiaError::InvalidAction("UIA worker request must be a JSON object".into())
        })?;
        payload.insert(
            "protocol_version".into(),
            json!(UIA_WORKER_PROTOCOL_VERSION),
        );
        let payload = Value::Object(payload.clone());
        let stdin = self.stdin.as_mut().expect("active UIA stdin");
        if let Err(error) = writeln!(stdin, "{payload}").and_then(|()| stdin.flush()) {
            return Err(self.fail(format!("send UIA request: {error}")));
        }
        let timeout = snapshot_budget::request_timeout(
            payload.get("mode").and_then(Value::as_str),
            std::env::var("DCC_CUA_UIA_SNAPSHOT_TIMEOUT_MS")
                .ok()
                .as_deref(),
            REQUEST_TIMEOUT,
        );
        let response = match self.responses.recv_timeout(timeout) {
            Ok(response) => response,
            Err(RecvTimeoutError::Timeout) => {
                return Err(self.fail_reply_lost(format!(
                    "UIA request timed out after {} seconds",
                    timeout.as_secs_f64()
                )));
            }
            Err(RecvTimeoutError::Disconnected) => {
                return Err(self.fail_reply_lost("UIA worker closed without a response"));
            }
        };
        let response: Value = serde_json::from_slice(&response)
            .map_err(|error| self.fail(format!("decode UIA response: {error}")))?;
        validate_worker_protocol_message(&response)?;
        Ok(response)
    }

    fn shutdown_with_detail(&mut self, message: impl Into<String>) -> String {
        self.shutdown();
        // Provider exceptions may contain text from an unverified subtree.
        // Do not append worker stderr to a caller-visible diagnostic.
        message.into()
    }

    fn fail(&mut self, message: impl Into<String>) -> UiaError {
        UiaError::BackendUnavailable(self.shutdown_with_detail(message))
    }

    fn fail_reply_lost(&mut self, message: impl Into<String>) -> UiaError {
        UiaError::WorkerReplyLost(self.shutdown_with_detail(message))
    }

    fn shutdown(&mut self) {
        self.stdin = None;
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
        if let Some(reader) = self.stdout_reader.take() {
            let _ = reader.join();
        }
        if let Some(reader) = self.stderr_reader.take() {
            self.stderr = reader.join().unwrap_or_default();
        }
    }
}

pub(crate) fn validate_worker_protocol_message(value: &Value) -> Result<(), UiaError> {
    let actual = value.get("protocol_version").and_then(Value::as_u64);
    if actual == Some(u64::from(UIA_WORKER_PROTOCOL_VERSION)) {
        return Ok(());
    }
    Err(UiaError::ProtocolMismatch {
        expected: UIA_WORKER_PROTOCOL_VERSION,
        actual,
    })
}

pub(crate) fn validate_worker_readiness_message(
    value: &Value,
    expected_process_id: u32,
) -> Result<(), UiaError> {
    if value.get("type").and_then(Value::as_str) != Some("ready") {
        return Err(UiaError::BackendUnavailable(
            "UIA worker returned an invalid readiness message".into(),
        ));
    }
    validate_worker_protocol_message(value)?;
    let actual_process_id = value.get("process_id").and_then(Value::as_u64);
    if actual_process_id == Some(u64::from(expected_process_id)) {
        return Ok(());
    }
    Err(UiaError::BackendUnavailable(format!(
        "UIA worker readiness identity mismatch: expected process {expected_process_id}, received {actual_process_id:?}"
    )))
}

impl Drop for UiaWorker {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn read_bounded(reader: impl Read, limit: u64) -> Vec<u8> {
    let mut reader = reader.take(limit);
    let mut output = Vec::new();
    let _ = reader.read_to_end(&mut output);
    output
}

#[cfg(test)]
mod tests;
