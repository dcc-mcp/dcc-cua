#[cfg(windows)]
use std::sync::{Arc, Mutex};

#[cfg(windows)]
use dcc_cua_platform_windows::{UiaAction, UiaError, UiaSession, UiaTarget};
use serde_json::{Value, json};

#[cfg(windows)]
use crate::policy::{bounded_snapshot_depth, bounded_snapshot_elements};
use crate::runtime::ComputerUseSession;
use crate::window_target::WindowTarget;
#[cfg(any(windows, test))]
use crate::{ComputerUseAction, ComputerUseMarker, ComputerUseToolResult, ComputerUseToolStatus};
#[cfg(windows)]
use crate::{
    ComputerUseCompletionState, ComputerUseError, ComputerUseErrorCode, ComputerUseErrorDetails,
    ComputerUseErrorPhase, ComputerUseInputState, ComputerUseResult,
};

#[cfg(any(windows, test))]
pub(crate) fn accessibility_has_closed_policy_tiers(accessibility: &Value) -> bool {
    let Some(elements) = accessibility["elements"].as_array() else {
        return false;
    };
    !elements.is_empty()
        && elements.iter().all(|element| {
            matches!(
                element["policy_tier"].as_str(),
                Some("hard_deny" | "action_confirmation" | "pre_approval" | "task_grant")
            )
        })
}

#[cfg(windows)]
#[derive(Clone)]
pub(crate) struct WindowsUiaFallback {
    target: UiaTarget,
    session: Arc<Mutex<UiaSession>>,
}

/// A hot UIA transport with no element tokens or root-activation evidence.
/// It can only be consumed by a new snapshot for the exact same target.
#[cfg(windows)]
pub(crate) struct UiaReadback(WindowsUiaFallback);

#[cfg(windows)]
impl WindowsUiaFallback {
    fn into_readback(self) -> Option<UiaReadback> {
        // Never race a pending action or a cancelled blocking worker.
        let session = Arc::try_unwrap(self.session)
            .ok()?
            .into_inner()
            .ok()?
            .into_readback()?;
        Some(UiaReadback(Self {
            target: self.target,
            session: Arc::new(Mutex::new(session)),
        }))
    }

    pub(crate) fn new(process_id: u32, window_handle: u64) -> Self {
        let target = UiaTarget {
            process_id,
            window_handle,
        };
        Self {
            target,
            session: Arc::new(Mutex::new(UiaSession::new(target))),
        }
    }

    pub(crate) fn matches(&self, process_id: u32, window_handle: u64) -> bool {
        self.target.process_id == process_id && self.target.window_handle == window_handle
    }

    pub(crate) async fn snapshot_scoped(
        &self,
        max_nodes: u32,
        max_depth: u32,
        scope: dcc_cua_platform_windows::UiaSnapshotScope,
        initial: Option<dcc_cua_platform_windows::ExactWindowPixelInstanceEvidence>,
    ) -> ComputerUseResult<Value> {
        let session = Arc::clone(&self.session);
        tokio::task::spawn_blocking(move || {
            let mut session = session
                .lock()
                .map_err(|_| backend_error("Windows UIA session lock was poisoned"))?;
            let initial = initial.ok_or_else(|| {
                map_error(UiaError::InvalidTarget(
                    "Original native window instance unavailable".into(),
                ))
            })?;
            session.bind_instance(initial).map_err(map_error)?;
            session
                .snapshot_scoped(max_nodes, max_depth, true, scope)
                .map_err(map_error)
        })
        .await
        .map_err(|error| backend_error(format!("Windows UIA task failed: {error}")))?
    }

    pub(crate) async fn perform(
        &self,
        action: &ComputerUseAction,
    ) -> ComputerUseResult<ComputerUseToolResult> {
        self.perform_inner(action, false).await
    }

    pub(crate) async fn perform_batch_step(
        &self,
        action: &ComputerUseAction,
    ) -> ComputerUseResult<ComputerUseToolResult> {
        self.perform_inner(action, true).await
    }

    async fn perform_inner(
        &self,
        action: &ComputerUseAction,
        preserve_snapshot: bool,
    ) -> ComputerUseResult<ComputerUseToolResult> {
        let session = Arc::clone(&self.session);
        let action = UiaAction {
            action: action.action.clone(),
            element_index: action.element_index,
            element_token: action.element_token.clone(),
            text: action.text.clone(),
            checked: None,
            expected_file_path: action.expected_file_path.clone(),
            expected_filter: action.expected_filter.clone(),
            delivery_mode: action.delivery_mode.clone(),
            pattern_timeout_ms: None,
        };
        let generation = dcc_cua_interrupt::interrupt_generation();
        let value = tokio::task::spawn_blocking(move || {
            let mut session = session
                .lock()
                .map_err(|_| backend_error("Windows UIA session lock was poisoned"))?;
            if preserve_snapshot {
                session.perform_batch_step(&action)
            } else if std::env::var_os("DCC_CUA_UIA_NATIVE_EDIT").as_deref()
                == Some(std::ffi::OsStr::new("1"))
            {
                session.perform_with_edit_gate(&action, &|| {
                    if dcc_cua_interrupt::interrupt_generation() != generation {
                        return Err(UiaError::UserInterrupted);
                    }
                    crate::runtime::windows_platform_input_gate("native_edit")
                })
            } else {
                session.perform(&action)
            }
            .map_err(map_error)
        })
        .await
        .map_err(|error| backend_error(format!("Windows UIA task failed: {error}")))??;
        Ok(windows_uia_tool_result(value))
    }

    pub(crate) async fn focus_root_after_activation_refusal(
        &self,
        before: dcc_cua_platform_windows::ExactWindowNativeState,
        diagnostic: dcc_cua_platform_windows::WindowsForegroundActivationDiagnostic,
        interrupt_generation: u64,
    ) -> ComputerUseResult<dcc_cua_platform_windows::WindowsSemanticRootFocusOutcome> {
        let session = Arc::clone(&self.session);
        tokio::task::spawn_blocking(move || {
            let mut session = session.lock().map_err(|_| {
                backend_error("Windows UIA session lock was poisoned before root activation")
            })?;
            Ok(
                session.focus_root_after_activation_refusal(before, diagnostic, || {
                    if dcc_cua_interrupt::interrupt_generation() != interrupt_generation {
                        return Err(UiaError::PermissionDenied(
                            "root activation was interrupted".into(),
                        ));
                    }
                    crate::runtime::windows_platform_window_activation_gate(
                        "semantic_root_activation",
                    )
                }),
            )
        })
        .await
        .map_err(|_| backend_error("Windows UIA root activation worker completion is unknown"))?
    }

    pub(crate) fn mark_batch_mutated(&self) {
        if let Ok(mut session) = self.session.lock() {
            session.mark_batch_mutated();
        }
    }
}

impl ComputerUseSession {
    pub(crate) fn mark_windows_uia_batch_mutated(&self) {
        #[cfg(windows)]
        if let Some(fallback) = self.windows_uia.as_ref() {
            fallback.mark_batch_mutated();
        }
    }
    #[cfg(windows)]
    pub(crate) fn activate_windows_uia_fallback(&mut self, target: &WindowTarget) {
        if self
            .windows_uia
            .as_ref()
            .is_none_or(|fallback| !fallback.matches(target.pid, target.window_id))
        {
            self.windows_uia = Some(
                self.uia_readback
                    .take()
                    .map(|idle| idle.0)
                    .filter(|worker| worker.matches(target.pid, target.window_id))
                    .unwrap_or_else(|| WindowsUiaFallback::new(target.pid, target.window_id)),
            );
        }
    }

    #[cfg(windows)]
    pub(crate) fn take_confirmed_readback(
        &mut self,
        action: &ComputerUseAction,
        result: &ComputerUseToolResult,
    ) -> Option<UiaReadback> {
        if !can_retain_readback(action, result) {
            return None;
        }
        self.windows_uia.take()?.into_readback()
    }

    pub(crate) async fn visual_fallback_accessibility(
        &mut self,
        target: &WindowTarget,
        max_elements: u32,
        max_depth: u32,
        visual_fallback: &str,
    ) -> Value {
        // Escalation is the caller's explicit approval to continue with pixels
        // after the accessibility ladder has already failed. Retrying the same
        // UIA provider here can add another full request timeout before a
        // foreground pixel action and defeats that bounded fallback contract.
        if self.uia_timeout_escalated {
            return unavailable_visual_fallback_accessibility(target, visual_fallback);
        }
        #[cfg(not(windows))]
        let _ = (max_elements, max_depth);
        #[cfg(windows)]
        if let Ok(value) = self
            .windows_accessibility_snapshot(target, max_elements, max_depth)
            .await
        {
            return value;
        }
        unavailable_visual_fallback_accessibility(target, visual_fallback)
    }
}

fn unavailable_visual_fallback_accessibility(
    target: &WindowTarget,
    visual_fallback: &str,
) -> Value {
    json!({
        "degraded": true,
        "accessibility_available": false,
        "fallback": visual_fallback,
        "window_id": target.window_id,
        "pid": target.pid,
    })
}

impl ComputerUseSession {
    #[cfg(windows)]
    pub(crate) async fn windows_accessibility_snapshot(
        &mut self,
        target: &WindowTarget,
        max_elements: u32,
        max_depth: u32,
    ) -> ComputerUseResult<Value> {
        self.windows_accessibility_snapshot_scoped(
            target,
            max_elements,
            max_depth,
            crate::AccessibilitySnapshotScope::All,
        )
        .await
    }

    #[cfg(windows)]
    pub(crate) async fn windows_accessibility_snapshot_scoped(
        &mut self,
        target: &WindowTarget,
        max_elements: u32,
        max_depth: u32,
        scope: crate::AccessibilitySnapshotScope,
    ) -> ComputerUseResult<Value> {
        let scope = match scope {
            crate::AccessibilitySnapshotScope::All => {
                dcc_cua_platform_windows::UiaSnapshotScope::All
            }
            crate::AccessibilitySnapshotScope::Document => {
                dcc_cua_platform_windows::UiaSnapshotScope::Document
            }
            crate::AccessibilitySnapshotScope::Chrome => {
                dcc_cua_platform_windows::UiaSnapshotScope::Chrome
            }
        };
        self.activate_windows_uia_fallback(target);
        let result = self
            .windows_uia
            .as_ref()
            .expect("Windows UIA fallback was initialized")
            .snapshot_scoped(
                bounded_snapshot_elements(max_elements),
                bounded_snapshot_depth(max_depth),
                scope,
                self.initial_window_instance,
            )
            .await;
        // Invalidation normally preserves the display diff baseline. Ownership
        // failures cannot retain it: even the removal list can expose old data.
        if result.is_err() {
            self.diff_baseline = None;
            self.invalidate_action_observations();
        }
        result
    }
}

#[cfg(windows)]
pub(crate) fn map_error(error: UiaError) -> ComputerUseError {
    if let UiaError::PostInput(source) = error {
        return crate::interactive_desktop::mark_error_after_input(map_error(*source));
    }
    if let UiaError::CompletionUnknown(message) = error {
        return ComputerUseError::new(ComputerUseErrorCode::CompletionUnknown, message)
            .with_details(ComputerUseErrorDetails {
                phase: Some(ComputerUseErrorPhase::ActionDispatch),
                action_attempted: Some(true),
                input_sent: Some(ComputerUseInputState::Unknown),
                completion: Some(ComputerUseCompletionState::Unknown),
                session_remains_active: Some(true),
                automatic_input: Some(false),
                blind_retry: Some(false),
                fresh_observation_required: Some(true),
                ..Default::default()
            });
    }
    let code = match &error {
        UiaError::UserInterrupted => ComputerUseErrorCode::UserInterrupted,
        UiaError::InvalidTarget(_) => ComputerUseErrorCode::InvalidTarget,
        UiaError::TargetMinimized(_) => ComputerUseErrorCode::TargetMinimized,
        UiaError::StaleSnapshot(_) => ComputerUseErrorCode::StaleObservation,
        UiaError::InteractiveDesktopUnavailable { recovery, .. } => {
            let mapped = ComputerUseError::new(
                ComputerUseErrorCode::InteractiveDesktopUnavailable,
                error.to_string(),
            );
            return match recovery {
                Some(recovery) => mapped.with_details(
                    crate::interactive_desktop::from_windows_recovery_details(recovery),
                ),
                None => mapped,
            };
        }
        UiaError::PermissionDenied(_) | UiaError::InvalidAction(_) => {
            ComputerUseErrorCode::InvalidAction
        }
        UiaError::UnsupportedAction(_) => ComputerUseErrorCode::UnsupportedAction,
        UiaError::NoAccessibilityProvider(_) => ComputerUseErrorCode::NoAccessibilityProvider,
        UiaError::Unsupported
        | UiaError::BackendUnavailable(_)
        | UiaError::WorkerReplyLost(_)
        | UiaError::CompletionUnknown(_)
        | UiaError::OperationFailed(_)
        | UiaError::ActivationProbeFailed(_)
        | UiaError::ProtocolMismatch { .. }
        | UiaError::ForegroundActivationRefused { .. } => ComputerUseErrorCode::BackendUnavailable,
        UiaError::PostInput(_) => unreachable!("handled above"),
    };
    ComputerUseError::new(code, error.to_string())
}

#[cfg(any(windows, test))]
fn can_retain_readback(action: &ComputerUseAction, result: &ComputerUseToolResult) -> bool {
    // Retain only a verifier that was never sent the input text or file paths.
    let non_text = matches!(action.action.as_str(), "click" | "toggle") && action.text.is_none();
    let native_edit = action.action == "set_text"
        && action.delivery_mode.as_deref() == Some("background")
        && result.value["windows_uia"]["native_edit_dispatched"] == true;
    (non_text || native_edit)
        && action.expected_file_path.is_none()
        && action.expected_filter.is_none()
        && result.status == ComputerUseToolStatus::Succeeded
        && result.value["success"] == true
        && result.value["status"] != "pending"
}

#[cfg(any(windows, test))]
pub(crate) fn windows_uia_tool_result(value: Value) -> ComputerUseToolResult {
    let is_set_value_noop = value.get("error").and_then(Value::as_str) == Some("set_value_noop");
    let is_pending = value.get("status").and_then(Value::as_str) == Some("pending");
    let rejected =
        is_set_value_noop || value.get("success").and_then(Value::as_bool) == Some(false);
    let text = if is_pending {
        value
            .get("message")
            .and_then(Value::as_str)
            .unwrap_or(
                "Windows UIA pattern invocation timed out; a modal dialog may have opened. Take a fresh snapshot.",
            )
            .to_owned()
    } else if is_set_value_noop {
        value
            .get("message")
            .and_then(Value::as_str)
            .unwrap_or("ValuePattern.SetValue succeeded but the control value did not match the requested text")
            .to_owned()
    } else if rejected {
        value
            .get("message")
            .and_then(Value::as_str)
            .unwrap_or("Windows UIA semantic action was rejected")
            .to_owned()
    } else {
        "Windows UIA semantic action completed".into()
    };
    ComputerUseToolResult {
        status: if rejected {
            ComputerUseToolStatus::Rejected
        } else {
            ComputerUseToolStatus::Succeeded
        },
        value,
        text,
        images: Vec::new(),
        degraded: rejected,
    }
}

#[cfg(any(windows, test))]
pub(crate) fn wrap_windows_uia_action_result(
    result: &mut ComputerUseToolResult,
    action: &ComputerUseAction,
    target: &WindowTarget,
    marker: &ComputerUseMarker,
    capture_provenance: &Value,
) {
    let success = result.status == ComputerUseToolStatus::Succeeded;
    let is_set_value_noop =
        result.value.get("error").and_then(Value::as_str) == Some("set_value_noop");
    let is_pending = result.value.get("status").and_then(Value::as_str) == Some("pending");
    let redacted =
        result.value.get("requested_value").and_then(Value::as_str) == Some("[REDACTED]");
    let reported_action = if redacted {
        let mut sanitized = action.clone();
        if sanitized.text.is_some() {
            sanitized.text = Some("[REDACTED]".into());
        }
        sanitized
    } else {
        action.clone()
    };
    let windows_uia = result.value.take();
    let mut wrapped = json!({
        "success": success,
        "action": reported_action,
        "target": target,
        "marker": marker,
        "capture_provenance": capture_provenance,
        "windows_uia": windows_uia,
    });
    if is_set_value_noop {
        wrapped["error"] = json!("set_value_noop");
        if let Some(requested) = wrapped["windows_uia"].get("requested_value").cloned() {
            wrapped["requested_value"] = requested;
        }
        if let Some(observed) = wrapped["windows_uia"].get("observed_value").cloned() {
            wrapped["observed_value"] = observed;
        }
        if let Some(fallback) = wrapped["windows_uia"].get("suggested_fallback").cloned() {
            wrapped["suggested_fallback"] = fallback;
        }
    }
    if is_pending {
        wrapped["status"] = json!("pending");
        wrapped["modal_may_have_opened"] = wrapped["windows_uia"]
            .get("modal_may_have_opened")
            .cloned()
            .unwrap_or(Value::Bool(true));
        wrapped["via"] = wrapped["windows_uia"]
            .get("via")
            .cloned()
            .unwrap_or_else(|| json!("ui-automation"));
        wrapped["observation_required"] = json!(true);
    }
    result.value = wrapped;
}

#[cfg(windows)]
fn backend_error(message: impl Into<String>) -> ComputerUseError {
    ComputerUseError::new(ComputerUseErrorCode::BackendUnavailable, message)
}

#[cfg(test)]
mod tests;
