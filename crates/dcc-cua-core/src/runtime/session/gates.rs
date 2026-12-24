use super::*;

pub(crate) async fn gated_upstream_session_refresh<T, Operation, Refresh>(
    input_availability: ComputerUseResult<()>,
    refresh: Operation,
) -> ComputerUseResult<T>
where
    Operation: FnOnce() -> Refresh,
    Refresh: Future<Output = ComputerUseResult<T>>,
{
    input_availability?;
    refresh().await
}

pub(crate) async fn gated_exact_window_observation<T, Check, Operation, Capture>(
    mut check: Check,
    operation: Operation,
) -> ComputerUseResult<T>
where
    Check: FnMut() -> ComputerUseResult<()>,
    Operation: FnOnce() -> Capture,
    Capture: Future<Output = ComputerUseResult<T>>,
{
    check()?;
    let result = operation().await?;
    check()?;
    Ok(result)
}

pub(crate) async fn gated_exact_window_publication<
    Captured,
    Finalized,
    Published,
    Check,
    Capture,
    CaptureOutput,
    Finalize,
    FinalizeOutput,
    Publish,
>(
    mut check: Check,
    capture: Capture,
    finalize: Finalize,
    publish: Publish,
) -> ComputerUseResult<Published>
where
    Check: FnMut() -> ComputerUseResult<()>,
    Capture: FnOnce() -> CaptureOutput,
    CaptureOutput: Future<Output = ComputerUseResult<Captured>>,
    Finalize: FnOnce(Captured) -> FinalizeOutput,
    FinalizeOutput: Future<Output = ComputerUseResult<Finalized>>,
    Publish: FnOnce(Finalized) -> Published,
{
    check()?;
    let captured = capture().await?;
    check()?;
    let finalized = finalize(captured).await?;
    check()?;
    Ok(publish(finalized))
}

pub(crate) async fn gated_cursor_operation<T, CheckInput, Operation, Output>(
    moves_cursor: bool,
    check_input: CheckInput,
    operation: Operation,
) -> ComputerUseResult<T>
where
    CheckInput: FnOnce() -> ComputerUseResult<()>,
    Operation: FnOnce() -> Output,
    Output: Future<Output = ComputerUseResult<T>>,
{
    if moves_cursor {
        check_input()?;
    }
    operation().await
}

pub(crate) fn ensure_target_available_for_action(target: &WindowTarget) -> ComputerUseResult<()> {
    if target.is_minimized {
        return Err(target_pre_dispatch_refusal(
            ComputerUseErrorCode::TargetMinimized,
            "the exact target is minimized; issue the explicit restore_activate window operation, then take a fresh observation before retrying",
        ));
    }
    if !target.is_on_screen {
        return Err(target_pre_dispatch_refusal(
            ComputerUseErrorCode::TargetUnavailable,
            "the exact target is unavailable; wait for a typed target_available event and take a fresh observation before retrying",
        ));
    }
    Ok(())
}

fn target_pre_dispatch_refusal(
    code: ComputerUseErrorCode,
    message: &'static str,
) -> ComputerUseError {
    ComputerUseError::new(code, message).with_details(ComputerUseErrorDetails {
        phase: Some(ComputerUseErrorPhase::PreDispatch),
        action_attempted: Some(false),
        input_sent: Some(ComputerUseInputState::NotSent),
        completion: Some(ComputerUseCompletionState::Known),
        effect_unknown: Some(false),
        local_session_invalidated: Some(false),
        session_remains_active: Some(true),
        automatic_input: Some(false),
        blind_retry: Some(false),
        fresh_observation_required: Some(true),
        ..Default::default()
    })
}

pub(crate) fn ensure_target_available_for_bootstrap_activation(
    target: &WindowTarget,
) -> ComputerUseResult<()> {
    if target.is_minimized {
        // `activate_before` is the explicit recovery path for this state. The
        // exact PID/HWND was already resolved, and the platform activation
        // must restore it before the session publishes any observation.
        return Ok(());
    }
    ensure_target_available_for_action(target)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum BrowserToolDisposition {
    ReadOnlyEvidence,
    PotentialMutation,
}

pub(super) fn browser_tool_route(name: &str, arguments: &Value) -> Option<BrowserToolDisposition> {
    match name {
        "get_browser_state" => Some(BrowserToolDisposition::ReadOnlyEvidence),
        "browser_dialog" => match arguments["action"].as_str() {
            Some("inspect") => Some(BrowserToolDisposition::ReadOnlyEvidence),
            Some("accept" | "dismiss") => Some(BrowserToolDisposition::PotentialMutation),
            _ => None,
        },
        "browser_cdp" if super::browser::is_read_only_cdp_method(&arguments["method"]) => {
            Some(BrowserToolDisposition::ReadOnlyEvidence)
        }
        "browser_cdp" | "browser_prepare" => Some(BrowserToolDisposition::PotentialMutation),
        _ => None,
    }
}

pub(super) fn browser_tool_requires_input(name: &str, arguments: &Value) -> bool {
    // Read-only CDP inspection is an observation, not browser input.
    browser_tool_route(name, arguments) == Some(BrowserToolDisposition::PotentialMutation)
        && !(name == "browser_cdp" && super::browser::is_read_only_cdp_method(&arguments["method"]))
}

#[cfg(any(windows, test))]
pub(crate) fn run_preinvalidated_window_mutation<T, E>(
    invalidate: impl FnOnce(),
    mutation: impl FnOnce() -> Result<T, E>,
) -> Result<T, E> {
    invalidate();
    mutation()
}

#[cfg(any(windows, test))]
pub(crate) fn run_gated_preinvalidated_window_mutation<T, E>(
    gate: impl FnOnce() -> Result<(), E>,
    invalidate: impl FnOnce(),
    mutation: impl FnOnce() -> Result<T, E>,
) -> Result<T, E> {
    gate()?;
    run_preinvalidated_window_mutation(invalidate, mutation)
}

pub(crate) async fn preflight_live_observation_start<T, Revalidate, Output>(
    existing_state: Option<&Value>,
    observation_availability: ComputerUseResult<()>,
    revalidate_target: Revalidate,
) -> ComputerUseResult<(LiveObservationStartDisposition, T)>
where
    Revalidate: FnOnce() -> Output,
    Output: Future<Output = ComputerUseResult<T>>,
{
    observation_availability?;
    let target = revalidate_target().await?;
    Ok((live_observation_start_disposition(existing_state), target))
}

impl ComputerUseSession {
    pub(in crate::runtime) fn ensure_active(&self) -> ComputerUseResult<()> {
        if let Some(authorization) = &self.native_task_authorization {
            authorization.validate(
                &self.session_id,
                self.scope.process_id.unwrap_or_default(),
                self.scope.window_handle.unwrap_or_default(),
            )?;
        }
        if self.active {
            Ok(())
        } else {
            Err(ComputerUseError::new(
                ComputerUseErrorCode::BackendUnavailable,
                "Computer Use session is not active",
            ))
        }
    }

    pub(super) fn validate_target_policy(&self, target: &WindowTarget) -> ComputerUseResult<()> {
        crate::window_target::validate_target_policy_with_authorization(
            target,
            &self.session_id,
            self.native_task_authorization.as_deref(),
        )
    }
}
