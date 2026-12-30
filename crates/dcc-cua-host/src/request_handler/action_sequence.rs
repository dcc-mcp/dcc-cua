//! Bounded multi-action sequence execution with per-step fail-closed fence checks
//! and a single final post-action observation.

use std::collections::HashMap;

use crate::request_handler::buddy::BuddyClient;
use dcc_cua_core::{ComputerUseError, ComputerUseErrorCode, ComputerUseToolResult};
use dcc_cua_protocol::action_chunk::MAX_ACTION_SEQUENCE_STEPS;
use serde_json::{Value, json};
use uuid::Uuid;
use zeroize::Zeroize;

use super::buddy::{self, InteractionGuard, ObserveGuard, OverlayYieldGuard};

use super::session_helpers::{
    ConflictPolicy, acquire_raw_input_turn_with_policy, require_raw_input_grant,
    revalidate_queued_action,
};
use super::{
    HostAction, HostError, HostProtocolErrorCode, HostSecurityServices, HostSession,
    PostSnapshotMode, SnapshotTransport, TaskObservationMode, action_completed_response,
    action_completed_with_snapshot_response, attach_action_effect, authorized_session, denied,
    finish_window_mutation_attempt, post_snapshot_delay, require_keyboard_raw_input_grant,
    require_secret_vault, secret_vault_error, validate_post_snapshot_mode,
    wait_for_window_post_snapshot_delay,
};
use crate::timing::{HostTimingPhase as Phase, measure_phase as timed};

#[derive(Debug, serde::Deserialize)]
pub(crate) struct ActionSequenceParams {
    pub(crate) session_id: String,
    pub(crate) task_grant_id: String,
    pub(crate) window_capability: String,
    pub(crate) observation_id: String,
    pub(crate) actions: Vec<HostAction>,
    #[serde(default)]
    pub(crate) capture_after: bool,
    #[serde(default)]
    pub(crate) post_snapshot_delay_ms: u64,
    #[serde(default)]
    pub(crate) post_snapshot_max_depth: u32,
    #[serde(default)]
    pub(crate) post_snapshot_max_nodes: u32,
    #[serde(default)]
    pub(crate) post_snapshot_mode: PostSnapshotMode,
    #[serde(default)]
    pub(crate) conflict_policy: ConflictPolicy,
}

pub(super) async fn handle_execute_action_sequence(
    security_services: &HostSecurityServices,
    sessions: &mut HashMap<String, HostSession>,
    mode: SnapshotTransport,
    params: ActionSequenceParams,
    buddy_client: &BuddyClient,
) -> Result<(Value, Option<Vec<u8>>), HostError> {
    if params.actions.is_empty() || params.actions.len() > MAX_ACTION_SEQUENCE_STEPS {
        return Err(HostError::ComputerUse(ComputerUseError::new(
            ComputerUseErrorCode::InvalidAction,
            format!("execute_action_sequence requires 1..={MAX_ACTION_SEQUENCE_STEPS} actions"),
        )));
    }
    let post_delay = post_snapshot_delay(params.capture_after, params.post_snapshot_delay_ms)?;
    validate_post_snapshot_mode(params.capture_after, params.post_snapshot_mode)?;
    let host = authorized_session(
        sessions,
        &params.session_id,
        &params.task_grant_id,
        &params.window_capability,
    )
    .await?;
    let lease_policy = params.actions.iter().map(HostAction::lease_policy).fold(
        crate::remote_lease::DesktopLeasePolicy::default(),
        crate::remote_lease::DesktopLeasePolicy::merge,
    );
    host.preflight_remote_lease(lease_policy).await?;
    host.require_latest_observation(&params.observation_id)?;

    // Fail-closed pre-flight validation of every step before acquiring the queue or dispatching.
    let mut requires_raw_input = false;
    let mut prepared_actions = Vec::with_capacity(params.actions.len());
    for mut step in params.actions {
        require_raw_input_grant(&step, host.allow_raw_input)?;
        require_keyboard_raw_input_grant(&step, host.allow_raw_input)?;
        step.validate_secret_source()?;
        if host.observation_mode == TaskObservationMode::PixelsOnly {
            host.require_pixels_input_grant(&params.session_id, &step)?;
            if params.capture_after && params.post_snapshot_mode == PostSnapshotMode::Semantic {
                return Err(HostError::ComputerUse(ComputerUseError::new(
                    ComputerUseErrorCode::InvalidAction,
                    "pixels_only sequence cannot request a semantic post-action observation",
                )));
            }
        }
        let safety_tier = step.safety_tier_for_route(
            host.latest_accessibility_root.as_ref(),
            Some(host.observation_mode),
        );
        if let Some((policy_tier, code, message)) = safety_tier.rejection() {
            let mut response = json!({
                "type": "action_sequence_completed",
                "success": false,
                "completed_steps": 0,
                "policy_tier": policy_tier,
                "error": code,
                "message": message,
            });
            if let Some(guidance) =
                step.semantic_denial_guidance(host.latest_accessibility_root.as_ref())
            {
                response["guidance"] = guidance;
            }
            return Ok((response, None));
        }
        if safety_tier.requires_confirmation() || host.task_authorization.is_some() {
            return Err(denied(
                HostProtocolErrorCode::TaskAuthorizationDenied,
                "execute_action_sequence refuses actions requiring interactive confirmation; dispatch them individually",
            ));
        }
        if let Some(handle) = step.secret_handle.clone() {
            let secret = require_secret_vault(security_services)?
                .resolve(&handle)
                .await
                .map_err(secret_vault_error)?;
            step.text = Some(secret.expose().to_owned());
            step.secret_handle = None;
        }
        requires_raw_input |= step.needs_input_turn();
        prepared_actions.push(step.into_computer_use(params.observation_id.clone())?);
    }

    let input_turn = acquire_raw_input_turn_with_policy(requires_raw_input, params.conflict_policy)
        .await
        .inspect_err(|_| {
            for action in &mut prepared_actions {
                action.text.zeroize();
            }
        })?;
    if let Err(error) = host.preflight_remote_lease(lease_policy).await {
        for action in &mut prepared_actions {
            action.text.zeroize();
        }
        drop(input_turn);
        return Err(error);
    }
    let before_frame_digest = host.session.latest_target_frame_digest();
    let before_windows = host.session.capture_window_list_snapshot();
    let mut completed_steps = 0_usize;
    let mut last_result: Option<ComputerUseToolResult> = None;
    for mut action in prepared_actions {
        if let Err(error) = revalidate_queued_action(host, &mut action, input_turn.is_some()).await
        {
            action.text.zeroize();
            drop(input_turn);
            host.invalidate_observations();
            return Err(error);
        }
        let interaction = InteractionGuard::begin_window_action(
            buddy_client,
            &params.session_id,
            host,
            &action,
            None,
        );
        let yield_guard = OverlayYieldGuard::yield_if_pixels_only(
            buddy_client,
            host.observation_mode,
            host.target_window_handle,
        );
        let step_result = timed(
            Phase::NativeAction,
            host.session.perform_action_with_deadline(&action, None),
        )
        .await;
        drop(yield_guard);
        action.text.zeroize();
        let step_result = host.finish_observation_sensitive_attempt(step_result);
        let step_result = if host.observation_mode == TaskObservationMode::PixelsOnly {
            finish_window_mutation_attempt(step_result, || host.invalidate_observations())
        } else {
            step_result
        };
        if let Some(guard) = interaction {
            guard.finish_window_action(host, step_result.as_ref().ok());
        }
        match step_result {
            Ok(result) => {
                completed_steps += 1;
                last_result = Some(result);
            }
            Err(error) => {
                drop(input_turn);
                host.invalidate_observations();
                return Err(HostError::ComputerUse(error));
            }
        }
    }

    let mut last_result = last_result.ok_or_else(|| {
        HostError::Protocol("execute_action_sequence completed without a tool result".into())
    })?;
    let sequence_id = format!("cua-seq-{}", Uuid::new_v4());
    if params.capture_after {
        if let Err(error) = timed(
            Phase::PostActionWait,
            wait_for_window_post_snapshot_delay(host, post_delay),
        )
        .await
        {
            drop(input_turn);
            host.invalidate_observations();
            return Err(error);
        }
        let observe = ObserveGuard::begin(
            buddy_client,
            &params.session_id,
            Some(buddy::host_target_ref(host)),
        );
        let _yield_guard = OverlayYieldGuard::yield_if_pixels_only(
            buddy_client,
            host.observation_mode,
            host.target_window_handle,
        );
        let screenshot = timed(Phase::PostObservation, async {
            if host.observation_mode == TaskObservationMode::PixelsOnly {
                host.session.screenshot_pixels_only().await
            } else {
                host.session
                    .screenshot_with_bounds(
                        params.post_snapshot_max_nodes,
                        params.post_snapshot_max_depth,
                    )
                    .await
            }
        })
        .await;
        let screenshot = host.finish_observation_sensitive_attempt(screenshot);
        drop(_yield_guard);
        if let Some(guard) = observe {
            guard.finish(screenshot.is_ok());
        }
        drop(input_turn);
        let screenshot = screenshot?;
        let after_windows = host.session.capture_window_list_snapshot();
        let after_frame_digest = host.session.latest_target_frame_digest();
        attach_action_effect(
            &mut last_result,
            host.target_window_handle,
            before_frame_digest,
            after_frame_digest,
            before_windows.as_deref(),
            after_windows.as_deref(),
        );
        let observation_id = screenshot.observation.observation_id.clone();
        host.record_snapshot_observation(observation_id, &screenshot.accessibility);
        host.renew_remote_lease(&screenshot.observation, &screenshot.accessibility)
            .await;
        let (mut response, attachment) = action_completed_with_snapshot_response(
            &params.session_id,
            sequence_id,
            last_result,
            screenshot,
            mode,
            &mut host.latest_shared_image,
        )?;
        response["type"] = Value::String("action_sequence_completed".into());
        response["completed_steps"] = json!(completed_steps);
        response["post_snapshot"]["desktop_lease"] = json!(host.remote_lease);
        return Ok((response, attachment));
    }

    drop(input_turn);
    let after_windows = host.session.capture_window_list_snapshot();
    attach_action_effect(
        &mut last_result,
        host.target_window_handle,
        before_frame_digest,
        None,
        before_windows.as_deref(),
        after_windows.as_deref(),
    );
    host.invalidate_observations();
    let (mut response, attachment) = action_completed_response(
        &params.session_id,
        sequence_id,
        "CUA action sequence completed",
        last_result,
        mode,
        &mut host.latest_shared_image,
    )?;
    response["type"] = Value::String("action_sequence_completed".into());
    response["completed_steps"] = json!(completed_steps);
    Ok((response, attachment))
}
