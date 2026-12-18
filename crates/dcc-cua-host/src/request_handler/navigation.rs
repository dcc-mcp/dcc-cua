//! Separate, constructor-bound navigation scope. No generic input dispatch.
use super::*;
#[cfg(windows)]
use crate::action_confirmation::{ConfirmationBinding, TrustedActionConfirmationRequest};

type Reply = Result<(Value, Option<Vec<u8>>), HostError>;
mod auto;
pub(super) use auto::automatic;
fn refused() -> HostError {
    HostError::coded_protocol(
        HostProtocolErrorCode::TaskAuthorizationDenied,
        "explicit live local navigation authorization required",
    )
}

#[cfg(windows)]
fn permission(
    host: &HostSession,
) -> Result<
    (
        dcc_cua_core::GuideScope,
        Arc<dcc_cua_core::RecordingAuthorization>,
    ),
    HostError,
> {
    let lease = host.task_authorization.as_ref().ok_or_else(refused)?;
    let scope = lease.guide_scope.as_ref().ok_or_else(refused)?;
    if scope.navigation_profile().is_none()
        || !scope.matches(host.target_process_id, host.target_window_handle)
        || !crate::task_authorization::valid_scoped_methods(
            &lease.allowed_host_methods,
            &lease.allowed_actions,
            Some(scope),
        )
        || host.allow_raw_input
        || host.observation_mode != TaskObservationMode::Semantic
    {
        return Err(refused());
    }
    // The broker shares one revocation/deadline fence across native operations.
    let lifetime = host
        .task_authorization_host
        .as_ref()
        .and_then(|issuer| issuer.recording_authorization(lease))
        .ok_or_else(refused)?;
    Ok((scope.clone(), lifetime))
}

pub(super) async fn observe(
    sessions: &mut HashMap<String, HostSession>,
    p: NavigationObserveParams,
) -> Reply {
    let host = authorized_session(
        sessions,
        &p.session_id,
        &p.task_grant_id,
        &p.window_capability,
    )
    .await?;
    #[cfg(not(windows))]
    {
        let _ = (host, p.index, p.host_diagnostics);
        Err(refused())
    }
    #[cfg(windows)]
    {
        let (scope, lifetime) = permission(host)?;
        let lease = host.task_authorization.as_ref().ok_or_else(refused)?;
        if !scope
            .navigation_profile()
            .is_some_and(|profile| profile.permits_index(p.index))
            || (p.host_diagnostics && !lease.allowed_actions.is_empty())
        {
            return Err(refused());
        }
        let value = if lease.allowed_actions.is_empty() {
            host.session
                .navigation_hint(&scope, p.index, lifetime, p.host_diagnostics)
                .await?
        } else {
            host.session
                .navigation_observe(&scope, p.index, lifetime)
                .await?
        };
        revalidate_queued_window_mutation(host).await?;
        ensure_session_not_interrupted(host).await?;
        Ok((value, None))
    }
}

pub(super) async fn region(
    sessions: &mut HashMap<String, HostSession>,
    p: CapturePreparationBindings,
    selection: Option<dcc_cua_protocol::guide::RegionSelection>,
) -> Reply {
    let host = authorized_session(
        sessions,
        &p.session_id,
        &p.task_grant_id,
        &p.window_capability,
    )
    .await?;
    #[cfg(not(windows))]
    {
        let _ = (host, selection);
        Err(refused())
    }
    #[cfg(windows)]
    {
        let (scope, lifetime) = permission(host)?;
        if !scope
            .navigation_profile()
            .is_some_and(|profile| profile.is_region())
            || !host
                .task_authorization
                .as_ref()
                .is_some_and(|lease| lease.allowed_actions.is_empty())
        {
            return Err(refused());
        }
        let value = host
            .session
            .workbench_region(&scope, selection, lifetime)
            .await?;
        revalidate_queued_window_mutation(host).await?;
        ensure_session_not_interrupted(host).await?;
        Ok((value, None))
    }
}

pub(super) async fn click(
    sessions: &mut HashMap<String, HostSession>,
    security: &HostSecurityServices,
    p: NavigationClickParams,
) -> Reply {
    let generation = interrupt_generation();
    let host = authorized_session(
        sessions,
        &p.session_id,
        &p.task_grant_id,
        &p.window_capability,
    )
    .await?;
    #[cfg(not(windows))]
    {
        let _ = (host, security, generation, p.index, p.target_ref);
        Err(refused())
    }
    #[cfg(windows)]
    {
        if p.index > 1 || Uuid::parse_str(&p.target_ref).is_err()
            || !host.task_authorization.as_ref().is_some_and(|lease|matches!(lease.allowed_actions.as_slice(),[action] if action.is_navigation())) {
            return Err(refused());
        }
        let (scope, lifetime) = permission(host)?;
        let profile = scope.navigation_profile().ok_or_else(refused)?;
        if !profile.permits_index(p.index) {
            return Err(refused());
        }
        let _turn = acquire_raw_input_turn(true).await?;
        revalidate_queued_window_mutation(host).await?;
        let confirmation = TrustedActionConfirmationRequest::for_bound_window_action_value(
            ConfirmationBinding::window(
                &p.session_id,
                &p.task_grant_id,
                &p.window_capability,
                ConfirmationWindowIdentity {
                    process_id: host.target_process_id,
                    window_handle: host.target_window_handle,
                },
                &p.target_ref,
                None,
            ),
            "navigate",
            json!({"action":profile.action().ok_or_else(refused)?,"input_kind":"navigation","authorization_category":"navigation",
                "index":p.index,"target_ref":p.target_ref}),
        )?;
        if crate::task_authorization::authorize_window_confirmation(security, host, confirmation)
            .await
            != ActionConfirmationOutcome::Allowed
        {
            return Err(refused());
        }
        revalidate_queued_window_mutation(host).await?;
        if generation != interrupt_generation() {
            return Err(refused());
        }
        let result = host
            .session
            .navigation_click(&scope, p.index, &p.target_ref, lifetime)
            .await;
        host.invalidate_observations();
        let value = host.finish_observation_sensitive_attempt(result)?;
        revalidate_queued_window_mutation(host).await?;
        Ok((value, None))
    }
}
