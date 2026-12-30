//! Desktop-scope session and snapshot handlers extracted from `request_handler`.

use crate::request_handler::buddy::BuddyClient;
use crate::request_handler::buddy::TargetRef;

use super::buddy::{self, InteractionGuard, ObserveGuard, OverlayYieldGuard};
use super::*;

async fn wait_for_desktop_post_snapshot_delay(
    session: &mut HostDesktopSession,
    delay: Duration,
) -> Result<(), HostError> {
    let deadline = tokio::time::Instant::now() + delay;
    loop {
        ensure_desktop_session_not_interrupted(session).await?;
        let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
        if remaining.is_zero() {
            return Ok(());
        }
        tokio::time::sleep(remaining.min(Duration::from_millis(50))).await;
    }
}

pub(super) async fn handle_desktop_snapshot(
    driver: &ComputerUseDriver,
    mode: SnapshotTransport,
    desktop_shared_image: &mut Option<SharedImage>,
    buddy_client: &BuddyClient,
) -> Result<(Value, Option<Vec<u8>>), HostError> {
    let observe = ObserveGuard::begin(buddy_client, "desktop", None);
    let yield_guard = OverlayYieldGuard::yield_desktop(buddy_client);
    let snapshot = driver.desktop_snapshot().await;
    drop(yield_guard);
    let snapshot = match snapshot {
        Ok(snapshot) => {
            if let Some(guard) = observe {
                guard.finish(true);
            }
            snapshot
        }
        Err(error) => {
            if let Some(guard) = observe {
                guard.finish(false);
            }
            return Err(error.into());
        }
    };
    let (image, attachment) = match mode {
        SnapshotTransport::SharedMemory => {
            let shared = SharedImage::from_bytes(&snapshot.data, "image/png")
                .map_err(|error| HostError::Protocol(error.to_string()))?;
            let mut descriptor = serde_json::to_value(shared.descriptor())
                .map_err(|error| HostError::Protocol(error.to_string()))?;
            descriptor["encoding"] = Value::String("shared_memory".into());
            *desktop_shared_image = Some(shared);
            (descriptor, None)
        }
        SnapshotTransport::BinaryFrame => (
            json!({
                "name": "",
                "id": format!("desktop-{}", Uuid::new_v4()),
                "length": snapshot.data.len(),
                "mime_type": "image/png",
                "encoding": "binary_frame",
            }),
            Some(snapshot.data),
        ),
    };
    Ok((
        json!({"type":"desktop_snapshot", "state":snapshot.state, "image":image}),
        attachment,
    ))
}

#[allow(clippy::too_many_arguments)]
pub(super) async fn handle_open_desktop_session(
    driver: &ComputerUseDriver,
    desktop_sessions: &mut HashMap<String, HostDesktopSession>,
    active_session_count: usize,
    connection_id: &str,
    agent_name: &str,
    session_id: String,
    grant: TaskGrant,
    buddy_client: &BuddyClient,
) -> Result<(Value, Option<Vec<u8>>), HostError> {
    if desktop_sessions.contains_key(&session_id) {
        return Err(HostError::Protocol("desktop session already exists".into()));
    }
    ensure_connection_session_capacity(active_session_count)?;
    grant.validate_identity()?;
    grant.reject_task_authorization("open_desktop_session")?;
    let session_generation = interrupt_generation();
    let runtime_session_id = new_runtime_session_id("desktop");
    let mut session =
        driver.desktop_session_with_agent(agent_name.to_owned(), runtime_session_id.clone())?;
    let buddy_requested = buddy_client.is_connected();
    session.set_suppress_upstream_cursor_marker(buddy_requested)?;
    let mut started = session.start().await?;
    if !buddy_requested {
        buddy::clear_trusted_overlay_pid_if_disconnected(buddy_client, connection_id);
    } else if !buddy::emit_desktop_session_start(buddy_client, connection_id, &session_id) {
        if let Err(error) = session.restore_upstream_cursor_marker().await {
            let _ = session.stop().await;
            return Err(error.into());
        }
        started["marker"] = serde_json::to_value(session.marker())
            .map_err(|error| HostError::Protocol(error.to_string()))?;
    }
    let capability = format!("cua-desktop-{}", Uuid::new_v4());
    desktop_sessions.insert(
        session_id.clone(),
        HostDesktopSession {
            runtime_session_id,
            task_grant_id: grant.task_grant_id,
            allow_raw_input: grant.allow_raw_input,
            allow_trusted_confirmation: grant.allow_trusted_confirmation,
            capability: capability.clone(),
            interrupt_generation: session_generation,
            interrupted: false,
            session,
            latest_shared_image: None,
            remote_lease: None,
        },
    );
    Ok((
        json!({
            "type":"desktop_session_opened",
            "session_id":session_id,
            "desktop_capability":capability,
            "started":started,
        }),
        None,
    ))
}

pub(super) async fn handle_desktop_session_snapshot(
    desktop_sessions: &mut HashMap<String, HostDesktopSession>,
    mode: SnapshotTransport,
    session_id: String,
    task_grant_id: String,
    desktop_capability: String,
    buddy_client: &BuddyClient,
) -> Result<(Value, Option<Vec<u8>>), HostError> {
    let host = authorized_desktop_session(
        desktop_sessions,
        &session_id,
        &task_grant_id,
        &desktop_capability,
    )
    .await?;
    let observe = ObserveGuard::begin(buddy_client, &session_id, None);
    let yield_guard = OverlayYieldGuard::yield_desktop(buddy_client);
    let capture_takeover_cycle = crate::human_takeover::observed_yield_cycle();
    let snapshot = host.session.screenshot().await;
    drop(yield_guard);
    let snapshot = match snapshot {
        Ok(snapshot) => {
            if let Some(guard) = observe {
                guard.finish(true);
            }
            snapshot
        }
        Err(error) => {
            if let Some(guard) = observe {
                guard.finish(false);
            }
            return Err(error.into());
        }
    };
    let current_observation_id = snapshot.observation_id.clone();
    // Clear any prior lease before handoff so a packaging failure cannot leave
    // an older or undelivered observation ID reported as ready by preflight.
    let previous_sequence = host
        .remote_lease
        .take()
        .map(|lease| lease.transition_sequence);
    let (image, attachment, next_shared_image) = match mode {
        SnapshotTransport::SharedMemory => {
            let shared = SharedImage::from_bytes(&snapshot.data, "image/png")
                .map_err(|error| HostError::Protocol(error.to_string()))?;
            let mut descriptor = serde_json::to_value(shared.descriptor())
                .map_err(|error| HostError::Protocol(error.to_string()))?;
            descriptor["encoding"] = Value::String("shared_memory".into());
            (descriptor, None, Some(shared))
        }
        SnapshotTransport::BinaryFrame => (
            json!({
                "name": "",
                "id": current_observation_id,
                "length": snapshot.data.len(),
                "mime_type": "image/png",
                "encoding": "binary_frame",
            }),
            Some(snapshot.data),
            None,
        ),
    };
    let probe = dcc_cua_core::interactive_desktop_diagnostic();
    let mut lease = crate::remote_lease::DesktopLease::new(
        &probe,
        &snapshot.state,
        current_observation_id.clone(),
    );
    if let Some(sequence) = previous_sequence {
        lease.transition_sequence = sequence.saturating_add(1);
    }
    let lease_value =
        serde_json::to_value(&lease).map_err(|error| HostError::Protocol(error.to_string()))?;
    if let Some(shared) = next_shared_image {
        host.latest_shared_image = Some(shared);
    }
    host.remote_lease = Some(lease);
    crate::human_takeover::note_fresh_observation(
        0,
        0,
        &current_observation_id,
        &host.runtime_session_id,
        capture_takeover_cycle,
    );
    Ok((
        json!({
            "type":"desktop_snapshot",
            "session_id":session_id,
            "observation_id":snapshot.observation_id,
            "state":snapshot.state,
            "image":image,
            "desktop_lease":lease_value,
        }),
        attachment,
    ))
}

#[allow(clippy::too_many_arguments)]
pub(super) async fn handle_execute_desktop_action(
    security_services: &HostSecurityServices,
    desktop_sessions: &mut HashMap<String, HostDesktopSession>,
    mode: SnapshotTransport,
    session_id: String,
    task_grant_id: String,
    desktop_capability: String,
    observation_id: String,
    mut action: HostAction,
    capture_after: bool,
    post_snapshot_delay_ms: u64,
    buddy_client: &BuddyClient,
) -> Result<(Value, Option<Vec<u8>>), HostError> {
    let confirmation_host = security_services.confirmation_host.as_deref();
    let post_snapshot_delay = post_snapshot_delay(capture_after, post_snapshot_delay_ms)?;
    let host = authorized_desktop_session(
        desktop_sessions,
        &session_id,
        &task_grant_id,
        &desktop_capability,
    )
    .await?;
    if !host.allow_raw_input {
        return Err(denied(
            HostProtocolErrorCode::RawInputNotGranted,
            "raw input",
        ));
    }
    if let Some(lease) = host.remote_lease.as_ref() {
        lease
            .preflight_desktop(&dcc_cua_core::interactive_desktop_diagnostic())
            .map_err(HostError::ComputerUse)?;
    }
    action.validate_secret_source()?;
    let safety_tier = action.safety_tier_for_route(None, None);
    if let Some((policy_tier, code, message)) = safety_tier.rejection() {
        let mut response = json!({
            "type":"action_completed",
            "success":false,
            "policy_tier":policy_tier,
            "message":message,
            "error":code,
        });
        if let Some(guidance) = action.semantic_denial_guidance(None) {
            response["guidance"] = guidance;
        }
        return Ok((response, None));
    }
    if safety_tier.requires_confirmation() {
        let request = TrustedActionConfirmationRequest::for_desktop_action(
            &session_id,
            &task_grant_id,
            &desktop_capability,
            &observation_id,
            &action,
        )?;
        let outcome = authorize_action_confirmation(
            confirmation_host,
            host.allow_trusted_confirmation,
            request,
        )
        .await;
        if outcome != ActionConfirmationOutcome::Allowed {
            return Ok(action_confirmation_refusal(outcome));
        }
    }
    if let Some(handle) = action.secret_handle.clone() {
        let secret = require_secret_vault(security_services)?
            .resolve(&handle)
            .await
            .map_err(secret_vault_error)?;
        action.text = Some(secret.expose().to_owned());
        action.secret_handle = None;
    }
    let mut action = action.into_computer_use(observation_id)?;
    let input_turn = acquire_raw_input_turn(true)
        .await
        .inspect_err(|_| action.text.zeroize())?;
    // The trusted input queue can be held by another turn for a bounded time.
    // A stop broadcast during that wait must not dispatch a click afterwards.
    if let Err(error) = ensure_desktop_session_not_interrupted(host).await {
        action.text.zeroize();
        return Err(error);
    }
    if let Some(lease) = host.remote_lease.as_ref()
        && let Err(error) = lease
            .preflight_desktop(&dcc_cua_core::interactive_desktop_diagnostic())
            .map_err(HostError::ComputerUse)
    {
        action.text.zeroize();
        return Err(error);
    }
    let interaction =
        InteractionGuard::begin_action(buddy_client, &session_id, TargetRef::default(), &action);
    let result = timed(Phase::NativeAction, host.session.perform_action(&action)).await;
    action.text.zeroize();
    if let Some(guard) = interaction {
        guard.finish(result.is_ok());
    }
    let result = result?;
    // The action consumed the prior observation ID in core. Clear the retained
    // lease immediately so preflight cannot report readiness with a consumed ID
    // if capture_after is false or the post-action snapshot fails.
    let previous_sequence = host
        .remote_lease
        .take()
        .map(|lease| lease.transition_sequence);
    let action_id = format!("cua-desktop-action-{}", Uuid::new_v4());
    if capture_after {
        if let Err(error) = timed(
            Phase::PostActionWait,
            wait_for_desktop_post_snapshot_delay(host, post_snapshot_delay),
        )
        .await
        {
            drop(input_turn);
            let failure = host_error_response(&error);
            let (mut response, attachment) = action_completed_response(
                &session_id,
                action_id,
                "desktop CUA action completed, but the post-action snapshot was interrupted",
                result,
                mode,
                &mut host.latest_shared_image,
            )?;
            response["post_snapshot"] = json!({
                "success": false,
                "action_was_executed": true,
                "code": failure["code"].clone(),
                "message": failure["message"].clone(),
            });
            response["observation_required"] = Value::Bool(true);
            return Ok((response, attachment));
        }
        let observe = ObserveGuard::begin(buddy_client, &session_id, None);
        let yield_guard = OverlayYieldGuard::yield_desktop(buddy_client);
        let snapshot = timed(Phase::PostObservation, host.session.screenshot()).await;
        drop(yield_guard);
        drop(input_turn);
        return match snapshot {
            Ok(snapshot) => {
                if let Some(guard) = observe {
                    guard.finish(true);
                }
                let observation_id = snapshot.observation_id.clone();
                let state = snapshot.state.clone();
                let (mut response, attachment) = desktop_action_completed_with_snapshot_response(
                    &session_id,
                    action_id,
                    result,
                    snapshot,
                    mode,
                    &mut host.latest_shared_image,
                )?;
                let probe = dcc_cua_core::interactive_desktop_diagnostic();
                let mut lease =
                    crate::remote_lease::DesktopLease::new(&probe, &state, observation_id);
                if let Some(sequence) = previous_sequence {
                    lease.transition_sequence = sequence.saturating_add(1);
                }
                response["desktop_lease"] = serde_json::to_value(&lease)
                    .map_err(|error| HostError::Protocol(error.to_string()))?;
                host.remote_lease = Some(lease);
                Ok((response, attachment))
            }
            Err(error) => {
                if let Some(guard) = observe {
                    guard.finish(false);
                }
                let code = error_code(&HostError::ComputerUse(error.clone()));
                let (mut response, attachment) = action_completed_response(
                    &session_id,
                    action_id,
                    "desktop CUA action completed, but the post-action snapshot failed",
                    result,
                    mode,
                    &mut host.latest_shared_image,
                )?;
                response["post_snapshot"] = json!({
                    "success": false,
                    "action_was_executed": true,
                    "code": code,
                    "message": error.message,
                });
                response["observation_required"] = Value::Bool(true);
                Ok((response, attachment))
            }
        };
    }
    drop(input_turn);
    let (mut response, attachment) = action_completed_response(
        &session_id,
        action_id,
        "desktop CUA action completed",
        result,
        mode,
        &mut host.latest_shared_image,
    )?;
    response["observation_required"] = Value::Bool(true);
    Ok((response, attachment))
}

pub(super) async fn handle_stop_desktop_session(
    desktop_sessions: &mut HashMap<String, HostDesktopSession>,
    connection_id: &str,
    session_id: String,
    buddy_client: &BuddyClient,
) -> Result<(Value, Option<Vec<u8>>), HostError> {
    let mut host = desktop_sessions
        .remove(&session_id)
        .ok_or_else(HostError::session_not_found)?;
    let result = host.session.stop().await?;
    buddy::emit_session_end(buddy_client, connection_id, &session_id);
    Ok((
        json!({"type":"desktop_session_stopped", "session_id":session_id, "result":result}),
        None,
    ))
}

pub(super) async fn handle_desktop_session_preflight(
    desktop_sessions: &mut HashMap<String, HostDesktopSession>,
    session_id: String,
    task_grant_id: String,
    desktop_capability: String,
) -> Result<(Value, Option<Vec<u8>>), HostError> {
    let host = authorized_desktop_session(
        desktop_sessions,
        &session_id,
        &task_grant_id,
        &desktop_capability,
    )
    .await?;
    let Some(lease) = host.remote_lease.as_ref() else {
        return Ok((
            json!({
                "type": "desktop_session_preflight",
                "session_id": session_id,
                "status": "observation_required",
                "fresh_observation_required": true,
            }),
            None,
        ));
    };
    let result = lease.preflight_desktop(&dcc_cua_core::interactive_desktop_diagnostic())?;
    Ok((
        json!({
            "type": "desktop_session_preflight",
            "session_id": session_id,
            "lease": result,
        }),
        None,
    ))
}

pub(super) async fn handle_rebind_desktop_session(
    desktop_sessions: &mut HashMap<String, HostDesktopSession>,
    mode: SnapshotTransport,
    session_id: String,
    task_grant_id: String,
    desktop_capability: String,
    buddy_client: &BuddyClient,
) -> Result<(Value, Option<Vec<u8>>), HostError> {
    let (mut response, attachment) = handle_desktop_session_snapshot(
        desktop_sessions,
        mode,
        session_id,
        task_grant_id,
        desktop_capability,
        buddy_client,
    )
    .await?;
    response["rebound"] = Value::Bool(true);
    Ok((response, attachment))
}
