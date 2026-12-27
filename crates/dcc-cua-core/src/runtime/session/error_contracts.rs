use super::*;

pub(in crate::runtime) fn confirm_startup_cleanup_not_needed(
    mut error: ComputerUseError,
) -> ComputerUseError {
    error
        .details
        .get_or_insert_default()
        .startup_cleanup_confirmed = Some(true);
    error
}

pub(in crate::runtime) fn pre_session_error(
    code: ComputerUseErrorCode,
    message: impl Into<String>,
) -> ComputerUseError {
    confirm_startup_cleanup_not_needed(ComputerUseError::new(code, message))
}

pub(super) fn parse_bound_tool_value(
    name: &str,
    result: &cua_driver_sdk::ToolResult,
) -> ComputerUseResult<Value> {
    serde_json::from_str(&result.raw_json).map_err(|error| {
        ComputerUseError::new(
            ComputerUseErrorCode::BackendUnavailable,
            format!("CUA {name} returned invalid JSON: {error}"),
        )
    })
}

pub(super) fn mutation_pre_dispatch_failure(
    context: &str,
    error: cua_driver_sdk::DriverError,
) -> ComputerUseError {
    pre_dispatch_failure(map_driver_error(context, error))
}

pub(super) fn pre_dispatch_failure(error: ComputerUseError) -> ComputerUseError {
    ComputerUseError::new(error.code, error.message).with_details(ComputerUseErrorDetails {
        phase: Some(ComputerUseErrorPhase::PreDispatch),
        action_attempted: Some(false),
        input_sent: Some(ComputerUseInputState::NotSent),
        completion: Some(ComputerUseCompletionState::Known),
        local_session_invalidated: Some(false),
        session_remains_active: Some(true),
        automatic_input: Some(false),
        blind_retry: Some(false),
        fresh_observation_required: Some(false),
        ..Default::default()
    })
}

pub(super) fn mutation_known_failure(
    context: &str,
    error: cua_driver_sdk::DriverError,
) -> ComputerUseError {
    let error = map_driver_error(context, error);
    ComputerUseError::new(error.code, error.message).with_details(ComputerUseErrorDetails {
        phase: Some(ComputerUseErrorPhase::ActionDispatch),
        action_attempted: Some(true),
        input_sent: Some(ComputerUseInputState::Unknown),
        completion: Some(ComputerUseCompletionState::Known),
        local_session_invalidated: Some(false),
        session_remains_active: Some(true),
        automatic_input: Some(false),
        blind_retry: Some(false),
        fresh_observation_required: Some(true),
        ..Default::default()
    })
}

#[cfg(any(windows, test))]
pub(super) fn local_mutation_attempt_failure(error: ComputerUseError) -> ComputerUseError {
    let original_details = error.details.map(|details| *details).unwrap_or_default();
    if (error.code == ComputerUseErrorCode::InteractiveDesktopUnavailable
        && original_details.action_attempted == Some(false)
        && original_details.input_sent == Some(ComputerUseInputState::NotSent)
        && matches!(
            original_details.phase,
            Some(ComputerUseErrorPhase::PreDispatch | ComputerUseErrorPhase::ActivationDispatch)
        ))
        || (original_details.phase == Some(ComputerUseErrorPhase::ActivationDispatch)
            && original_details.action_attempted != Some(true)
            && (original_details.input_sent == Some(ComputerUseInputState::Sent)
                || (error.code == ComputerUseErrorCode::InteractiveDesktopUnavailable
                    && original_details.input_sent == Some(ComputerUseInputState::Unknown))))
    {
        let input_may_have_been_sent = matches!(
            original_details.input_sent,
            Some(ComputerUseInputState::Sent | ComputerUseInputState::Unknown)
        );
        return ComputerUseError::new(error.code, error.message).with_details(
            ComputerUseErrorDetails {
                completion: Some(if input_may_have_been_sent {
                    ComputerUseCompletionState::Unknown
                } else {
                    original_details
                        .completion
                        .unwrap_or(ComputerUseCompletionState::Known)
                }),
                effect_unknown: if input_may_have_been_sent {
                    Some(true)
                } else {
                    original_details.effect_unknown
                },
                automatic_input: Some(false),
                blind_retry: Some(false),
                fresh_observation_required: Some(true),
                ..original_details
            },
        );
    }
    ComputerUseError::new(error.code, error.message).with_details(ComputerUseErrorDetails {
        phase: Some(ComputerUseErrorPhase::LocalMutationDispatch),
        action_attempted: Some(true),
        input_sent: Some(ComputerUseInputState::Unknown),
        completion: Some(ComputerUseCompletionState::Known),
        effect_unknown: Some(true),
        local_session_invalidated: Some(false),
        session_remains_active: Some(true),
        automatic_input: Some(false),
        blind_retry: Some(false),
        fresh_observation_required: Some(true),
        ..original_details
    })
}

#[cfg(any(windows, test))]
pub(super) fn local_activation_attempt_failure(error: ComputerUseError) -> ComputerUseError {
    let original_details = error.details.map(|details| *details).unwrap_or_default();
    let preserve_post_input_state = original_details.input_sent
        == Some(ComputerUseInputState::Sent)
        || (error.code == ComputerUseErrorCode::InteractiveDesktopUnavailable
            && original_details.input_sent == Some(ComputerUseInputState::Unknown));
    let input_sent = if preserve_post_input_state {
        original_details.input_sent
    } else {
        Some(ComputerUseInputState::NotSent)
    };
    let (completion, effect_unknown) = if preserve_post_input_state {
        (Some(ComputerUseCompletionState::Unknown), Some(true))
    } else {
        (Some(ComputerUseCompletionState::Known), Some(false))
    };
    ComputerUseError::new(error.code, error.message).with_details(ComputerUseErrorDetails {
        phase: Some(ComputerUseErrorPhase::ActivationDispatch),
        focus_mutation_attempted: Some(true),
        action_attempted: Some(false),
        input_sent,
        completion,
        effect_unknown,
        local_session_invalidated: Some(false),
        session_remains_active: Some(true),
        automatic_input: Some(false),
        blind_retry: Some(false),
        fresh_observation_required: Some(true),
        ..original_details
    })
}
