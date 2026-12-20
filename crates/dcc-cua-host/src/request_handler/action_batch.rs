//! Bounded multi-action batch execution and streamlined semantic action binding.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use agent_buddy_client::BuddyClient;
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
    action_completed_with_accessibility_response, action_completed_with_snapshot_response,
    action_confirmation_refusal, attach_action_effect, authorize_window_confirmation,
    authorized_session, confirmed_action_evidence_refresh, denied, error_code,
    finish_window_mutation_attempt, host_error_response, post_snapshot_delay,
    rebind_confirmed_action_evidence, require_keyboard_raw_input_grant, require_secret_vault,
    secret_vault_error, validate_post_snapshot_mode, wait_for_window_post_snapshot_delay,
};
use crate::action_confirmation::{
    ActionConfirmationOutcome, ConfirmationBinding, ConfirmationWindowIdentity,
    TrustedActionConfirmationRequest,
};
use crate::request_handler::confirmation_evidence::ConfirmedActionEvidenceRefresh;
use crate::timing::{HostTimingPhase as Phase, measure_phase as timed};

pub(crate) const DEFAULT_BATCH_SETTLE_MS: u64 = 150;
pub(crate) const MAX_BATCH_SETTLE_MS: u64 = 2_000;

fn default_batch_settle_ms() -> u64 {
    DEFAULT_BATCH_SETTLE_MS
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum BatchPostSnapshotMode {
    #[default]
    Auto,
    Semantic,
    Full,
}

#[derive(Debug, Clone, Default, serde::Deserialize)]
pub(crate) struct ActionBatchPostSnapshot {
    #[serde(default)]
    pub(crate) mode: BatchPostSnapshotMode,
    #[serde(default)]
    pub(crate) scope: Option<String>,
    #[serde(default)]
    pub(crate) diff: bool,
    #[serde(default)]
    pub(crate) disable_diff: bool,
    #[serde(default)]
    pub(crate) max_nodes: u32,
    #[serde(default)]
    pub(crate) max_depth: u32,
}

#[derive(Debug, serde::Deserialize)]
pub(crate) struct ActionBatchParams {
    pub(crate) session_id: String,
    pub(crate) task_grant_id: String,
    pub(crate) window_capability: String,
    pub(crate) observation_id: String,
    #[serde(default, deserialize_with = "crate::deserialize_null_as_default")]
    pub(crate) accessibility_state_id: String,
    pub(crate) actions: Vec<HostAction>,
    #[serde(default = "default_batch_settle_ms")]
    pub(crate) settle_ms: u64,
    #[serde(default)]
    pub(crate) post_snapshot: Option<ActionBatchPostSnapshot>,
    #[serde(default)]
    pub(crate) conflict_policy: ConflictPolicy,
}

pub(super) fn resolve_semantic_accessibility_state_id(
    host: &HostSession,
    action: &HostAction,
    supplied_state_id: &str,
) -> Result<Option<String>, HostError> {
    let requires_semantic_state = action.input_kind == "semantic"
        || action.element_index.is_some()
        || action.element_token.is_some();
    if !requires_semantic_state {
        return Ok((!supplied_state_id.is_empty()).then(|| supplied_state_id.to_owned()));
    }
    if !supplied_state_id.is_empty() {
        if host.latest_accessibility_state_id.as_deref() != Some(supplied_state_id) {
            return Err(HostError::ComputerUse(ComputerUseError::new(
                ComputerUseErrorCode::StaleObservation,
                "semantic action requires the latest accessibility_state_id",
            )));
        }
        return Ok(Some(supplied_state_id.to_owned()));
    }
    host.latest_accessibility_state_id
        .clone()
        .map(Some)
        .ok_or_else(|| {
            HostError::ComputerUse(ComputerUseError::new(
                ComputerUseErrorCode::StaleObservation,
                "semantic action requires the latest accessibility_state_id",
            ))
        })
}

fn step_deadline(
    host: &HostSession,
    session_id: &str,
    method: &str,
    action: &dcc_cua_core::ComputerUseAction,
) -> Result<Option<Instant>, HostError> {
    let needs_deadline = action.action == "key_sequence"
        || (cfg!(any(target_os = "linux", target_os = "macos"))
            && host.observation_mode == TaskObservationMode::PixelsOnly
            && matches!(action.action.as_str(), "move" | "click" | "drag"));
    if !needs_deadline {
        return Ok(None);
    }
    let lease = host
        .bound_task_authorization(session_id, method)
        .ok_or_else(|| {
            denied(
                HostProtocolErrorCode::TaskAuthorizationDenied,
                "key sequence lease",
            )
        })?;
    let remaining = lease
        .expires_at_unix_ms
        .saturating_sub(crate::task_authorization::unix_time_millis());
    Ok(Some(Instant::now() + Duration::from_millis(remaining)))
}

#[allow(clippy::too_many_arguments)]
pub(super) async fn handle_execute_action(
    security_services: &HostSecurityServices,
    sessions: &mut HashMap<String, HostSession>,
    mode: SnapshotTransport,
    buddy_client: &BuddyClient,
    session_id: String,
    task_grant_id: String,
    window_capability: String,
    mut observation_id: String,
    accessibility_state_id: String,
    mut action: HostAction,
    capture_after: bool,
    post_snapshot_delay_ms: u64,
    post_snapshot_max_depth: u32,
    post_snapshot_max_nodes: u32,
    post_snapshot_mode: PostSnapshotMode,
    conflict_policy: ConflictPolicy,
) -> Result<(Value, Option<Vec<u8>>), HostError> {
    let post_snapshot_delay = post_snapshot_delay(capture_after, post_snapshot_delay_ms)?;
    validate_post_snapshot_mode(capture_after, post_snapshot_mode)?;
    let host =
        authorized_session(sessions, &session_id, &task_grant_id, &window_capability).await?;
    require_raw_input_grant(&action, host.allow_raw_input)?;
    action.validate_secret_source()?;
    if host.observation_mode == TaskObservationMode::PixelsOnly {
        host.require_pixels_input_grant(&session_id, &action)?;
        if capture_after && post_snapshot_mode == PostSnapshotMode::Semantic {
            return Err(HostError::ComputerUse(ComputerUseError::new(
                ComputerUseErrorCode::InvalidAction,
                "pixels_only input cannot request a semantic post-action observation",
            )));
        }
    }
    host.require_latest_observation(&observation_id)?;
    let resolved_state_id =
        resolve_semantic_accessibility_state_id(host, &action, &accessibility_state_id)?;
    let safety_tier = action.safety_tier(host.latest_accessibility_root.as_ref());
    let authorization_category =
        action.authorization_category(host.latest_accessibility_root.as_ref());
    if let Some((policy_tier, code, message)) = safety_tier.rejection() {
        let mut response = json!({
            "type":"action_completed",
            "success":false,
            "policy_tier":policy_tier,
            "message":message,
            "error":code,
        });
        if let Some(guidance) =
            action.semantic_denial_guidance(host.latest_accessibility_root.as_ref())
        {
            response["guidance"] = guidance;
        }
        return Ok((response, None));
    }
    if safety_tier.requires_confirmation() || host.task_authorization.is_some() {
        let confirmation_observation =
            host.session.latest_observation().cloned().ok_or_else(|| {
                HostError::ComputerUse(ComputerUseError::new(
                    ComputerUseErrorCode::StaleObservation,
                    "take a fresh exact-target observation before requesting confirmation",
                ))
            })?;
        let mut action_value = serde_json::to_value(&action).map_err(|error| {
            HostError::Protocol(format!("could not bind task authorization: {error}"))
        })?;
        action_value["authorization_category"] = Value::String(authorization_category.clone());
        let confirmed_action_value = action_value.clone();
        let request = TrustedActionConfirmationRequest::for_bound_window_action_value(
            ConfirmationBinding::window(
                &session_id,
                &task_grant_id,
                &window_capability,
                ConfirmationWindowIdentity {
                    process_id: host.target_process_id,
                    window_handle: host.target_window_handle,
                },
                &observation_id,
                (host.observation_mode == TaskObservationMode::Semantic)
                    .then_some(resolved_state_id.as_deref())
                    .flatten(),
            ),
            &action.intent,
            action_value,
        )?;
        let outcome = authorize_window_confirmation(security_services, host, request).await;
        if outcome != ActionConfirmationOutcome::Allowed {
            let (mut response, attachments) = action_confirmation_refusal(outcome);
            response["policy_tier"] = json!(safety_tier.wire_label());
            response["effective_authorization_category"] = json!(authorization_category);
            return Ok((response, attachments));
        }
        if safety_tier.requires_confirmation()
            && host.observation_mode == TaskObservationMode::Semantic
            && confirmed_action_evidence_refresh(
                &action,
                host.session.confirmed_action_evidence_refresh_due(),
            ) == ConfirmedActionEvidenceRefresh::AccessibilityObservation
        {
            let refreshed_root = host
                .session
                .accessibility_snapshot(post_snapshot_max_nodes, post_snapshot_max_depth)
                .await;
            let refreshed_root = host.finish_observation_sensitive_attempt(refreshed_root)?;
            let refreshed_observation =
                host.session.latest_observation().cloned().ok_or_else(|| {
                    HostError::Protocol(
                        "confirmed action evidence refresh returned no observation".into(),
                    )
                })?;
            let rebound = rebind_confirmed_action_evidence(
                &action,
                &confirmed_action_value,
                ConfirmationWindowIdentity {
                    process_id: host.target_process_id,
                    window_handle: host.target_window_handle,
                },
                &confirmation_observation,
                &refreshed_observation,
                &refreshed_root,
            );
            let rebound = match rebound {
                Ok(observation_id) => observation_id,
                Err(error) => {
                    host.invalidate_observations();
                    return Err(HostError::ComputerUse(error));
                }
            };
            observation_id = rebound.clone();
            host.latest_observation_id = Some(rebound.clone());
            host.latest_accessibility_state_id = Some(rebound);
            host.latest_accessibility_root = Some(refreshed_root);
        }
    }
    require_keyboard_raw_input_grant(&action, host.allow_raw_input)?;
    let feedback = buddy::FeedbackIntent::authorized(&action);
    if let Some(handle) = action.secret_handle.clone() {
        let secret = require_secret_vault(security_services)?
            .resolve(&handle)
            .await
            .map_err(secret_vault_error)?;
        action.text = Some(secret.expose().to_owned());
        action.secret_handle = None;
    }
    // Foreground delivery joins the physical input queue even for semantic
    // actions, so use needs_input_turn rather than only raw-input detection.
    let needs_turn = action.needs_input_turn();
    let mut action = action.into_computer_use(observation_id)?;
    let input_turn = acquire_raw_input_turn_with_policy(needs_turn, conflict_policy)
        .await
        .inspect_err(|_| action.text.zeroize())?;
    revalidate_queued_action(host, &mut action)
        .await
        .inspect_err(|_| action.text.zeroize())?;
    let deadline = step_deadline(host, &session_id, "execute_action", &action)
        .inspect_err(|_| action.text.zeroize())?;
    let before_frame_digest = host.session.latest_target_frame_digest();
    let before_windows = timed(Phase::Verification, async {
        host.session.capture_window_list_snapshot()
    })
    .await;
    let interaction = buddy::InteractionGuard::begin_window_action(
        buddy_client,
        &session_id,
        host,
        &action,
        feedback,
    );
    let yield_guard = buddy::OverlayYieldGuard::yield_if_pixels_only(
        buddy_client,
        host.observation_mode,
        host.target_window_handle,
    );
    let result = timed(
        Phase::NativeAction,
        host.session.perform_action_with_deadline(&action, deadline),
    )
    .await;
    drop(yield_guard);
    action.text.zeroize();
    let result = host.finish_observation_sensitive_attempt(result);
    let result = if host.observation_mode == TaskObservationMode::PixelsOnly {
        finish_window_mutation_attempt(result, || host.invalidate_observations())
    } else {
        result
    };
    if let Some(guard) = interaction {
        guard.finish_window_action(host, result.as_ref().ok());
    }
    let mut result = result?;
    let action_id = format!("cua-action-{}", Uuid::new_v4());
    if capture_after && !crate::action_response::is_uia_action_pending(&result) {
        if let Err(error) = timed(
            Phase::PostActionWait,
            wait_for_window_post_snapshot_delay(host, post_snapshot_delay),
        )
        .await
        {
            drop(input_turn);
            let after_windows = timed(Phase::Verification, async {
                host.session.capture_window_list_snapshot()
            })
            .await;
            attach_action_effect(
                &mut result,
                host.target_window_handle,
                before_frame_digest,
                None,
                before_windows.as_deref(),
                after_windows.as_deref(),
            );
            host.invalidate_observations();
            let failure = host_error_response(&error);
            let (mut response, attachment) = action_completed_response(
                &session_id,
                action_id,
                "CUA action completed, but the post-action snapshot was interrupted",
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
        if post_snapshot_mode == PostSnapshotMode::Semantic {
            let accessibility = timed(
                Phase::PostObservation,
                host.session
                    .accessibility_snapshot(post_snapshot_max_nodes, post_snapshot_max_depth),
            )
            .await;
            let accessibility = host.finish_observation_sensitive_attempt(accessibility);
            drop(input_turn);
            let after_windows = timed(Phase::Verification, async {
                host.session.capture_window_list_snapshot()
            })
            .await;
            attach_action_effect(
                &mut result,
                host.target_window_handle,
                before_frame_digest,
                None,
                before_windows.as_deref(),
                after_windows.as_deref(),
            );
            return match accessibility {
                Ok(accessibility) => {
                    let observation =
                        host.session.latest_observation().cloned().ok_or_else(|| {
                            HostError::Protocol(
                                "semantic post-action snapshot returned no observation".into(),
                            )
                        })?;
                    let observation_id = observation.observation_id.clone();
                    host.latest_observation_id = Some(observation_id.clone());
                    host.latest_accessibility_state_id = Some(observation_id);
                    host.latest_accessibility_root = Some(accessibility.clone());
                    action_completed_with_accessibility_response(
                        &session_id,
                        action_id,
                        result,
                        observation,
                        accessibility,
                        mode,
                        &mut host.latest_shared_image,
                    )
                }
                Err(error) => {
                    host.invalidate_observations();
                    let code = error_code(&HostError::ComputerUse(error.clone()));
                    let (mut response, attachment) = action_completed_response(
                        &session_id,
                        action_id,
                        "CUA action completed, but the semantic post-action snapshot failed",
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
        let observe = ObserveGuard::begin(
            buddy_client,
            &session_id,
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
                    .screenshot_with_bounds(post_snapshot_max_nodes, post_snapshot_max_depth)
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
        let after_windows = timed(Phase::Verification, async {
            host.session.capture_window_list_snapshot()
        })
        .await;
        let after_frame_digest = screenshot
            .is_ok()
            .then(|| host.session.latest_target_frame_digest())
            .flatten();
        attach_action_effect(
            &mut result,
            host.target_window_handle,
            before_frame_digest,
            after_frame_digest,
            before_windows.as_deref(),
            after_windows.as_deref(),
        );
        return match screenshot {
            Ok(screenshot) => {
                let observation_id = screenshot.observation.observation_id.clone();
                host.record_snapshot_observation(observation_id, &screenshot.accessibility);
                let (mut response, attachment) = action_completed_with_snapshot_response(
                    &session_id,
                    action_id,
                    result,
                    screenshot,
                    mode,
                    &mut host.latest_shared_image,
                )?;
                response["post_snapshot"]["accessibility_state_id"] =
                    json!(host.latest_accessibility_state_id);
                response["post_snapshot"]["observation_mode"] = json!(host.observation_mode);
                Ok((response, attachment))
            }
            Err(error) => {
                host.invalidate_observations();
                let code = error_code(&HostError::ComputerUse(error.clone()));
                let (mut response, attachment) = action_completed_response(
                    &session_id,
                    action_id,
                    "CUA action completed, but the post-action snapshot failed",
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
    let after_windows = timed(Phase::Verification, async {
        host.session.capture_window_list_snapshot()
    })
    .await;
    attach_action_effect(
        &mut result,
        host.target_window_handle,
        before_frame_digest,
        None,
        before_windows.as_deref(),
        after_windows.as_deref(),
    );
    host.invalidate_observations();
    let (mut response, attachment) = action_completed_response(
        &session_id,
        action_id,
        "CUA action completed",
        result,
        mode,
        &mut host.latest_shared_image,
    )?;
    response["observation_required"] = Value::Bool(true);
    Ok((response, attachment))
}

pub(crate) fn classify_batch_step_error_response(
    index: usize,
    completed_steps: usize,
    step_results: &[Value],
    error: &HostError,
    step_dispatched: bool,
    settle_ms: u64,
) -> Value {
    let failure = host_error_response(error);
    let (is_completion_unknown, action_attempted) = if !step_dispatched {
        (false, false)
    } else if let HostError::ComputerUse(cu) = error {
        let unknown = cu.code == ComputerUseErrorCode::CompletionUnknown
            || cu.details.as_ref().and_then(|d| d.completion)
                == Some(dcc_cua_core::ComputerUseCompletionState::Unknown);
        let attempted = unknown
            || cu
                .details
                .as_ref()
                .and_then(|d| d.action_attempted)
                .unwrap_or_else(|| {
                    cu.details.as_ref().is_some_and(|d| {
                        d.phase == Some(dcc_cua_core::ComputerUseErrorPhase::ActionDispatch)
                    }) || cu.code == ComputerUseErrorCode::CaptureFailed
                });
        (unknown, attempted)
    } else {
        (false, false)
    };
    let step_outcome = if is_completion_unknown {
        "completion_unknown"
    } else if action_attempted {
        "execution_failed"
    } else {
        "refused"
    };
    let mut response = json!({
        "type": "action_batch_completed",
        "success": false,
        "completed_steps": completed_steps,
        "failed_index": index,
        "results": step_results,
        "code": failure["code"].clone(),
        "error": failure["code"].clone(),
        "message": failure["message"].clone(),
        "step_dispatched": step_dispatched,
        "step_outcome": step_outcome,
        "action_attempted": action_attempted,
        "completion_unknown": is_completion_unknown,
        "settle_ms": settle_ms,
        "observation_required": true,
    });
    if let Some(details) = failure.get("details") {
        response["details"] = details.clone();
    }
    response
}

pub(crate) fn classify_unsuccessful_batch_step_result(
    result: &ComputerUseToolResult,
) -> (&'static str, Value, bool) {
    let delivery = result.value.get("delivery").or_else(|| {
        result
            .value
            .get("cua")
            .and_then(|value| value.get("delivery"))
    });
    let input_sent = delivery
        .and_then(|value| value.get("input_sent"))
        .and_then(Value::as_bool);
    let path_sent = delivery
        .and_then(|value| value.get("path_sent"))
        .and_then(Value::as_bool);
    let delivered = delivery
        .and_then(|value| value.get("delivered"))
        .and_then(Value::as_bool);
    let completion_known = delivery
        .and_then(|value| value.get("completion_known"))
        .and_then(Value::as_bool);
    let action_executed = result
        .value
        .get("action_executed")
        .and_then(Value::as_bool)
        .or_else(|| {
            result
                .value
                .get("windows_uia")
                .and_then(|value| value.get("action_executed"))
                .and_then(Value::as_bool)
        });

    if input_sent == Some(true)
        || path_sent == Some(true)
        || delivered == Some(true)
        || action_executed == Some(true)
    {
        if completion_known == Some(false) {
            return ("completion_unknown", json!(true), true);
        }
        return ("execution_failed", json!(true), false);
    }

    if delivery.is_some() && input_sent.is_none() {
        return ("completion_unknown", Value::Null, true);
    }

    ("rejected", json!(false), false)
}

#[allow(clippy::too_many_arguments)]
fn batch_post_snapshot_packaging_failed_response(
    host: &mut HostSession,
    session_id: &str,
    batch_id: String,
    fallback_result: ComputerUseToolResult,
    completed_steps: usize,
    step_results: Value,
    settle_ms: Value,
    mode: SnapshotTransport,
    error: &HostError,
) -> Result<(Value, Option<Vec<u8>>), HostError> {
    host.invalidate_observations();
    let (mut response, attachment) = action_completed_response(
        session_id,
        batch_id,
        "CUA action batch completed, but post-batch snapshot packaging failed",
        fallback_result,
        mode,
        &mut host.latest_shared_image,
    )?;
    response["type"] = Value::String("action_batch_completed".into());
    response["completed_steps"] = json!(completed_steps);
    response["results"] = step_results;
    response["settle_ms"] = settle_ms;
    response["post_snapshot"] = json!({
        "success": false,
        "error": error.to_string(),
    });
    response["observation_required"] = Value::Bool(true);
    Ok((response, attachment))
}

pub(super) async fn handle_execute_batch(
    security_services: &HostSecurityServices,
    sessions: &mut HashMap<String, HostSession>,
    mode: SnapshotTransport,
    params: ActionBatchParams,
    buddy_client: &BuddyClient,
) -> Result<(Value, Option<Vec<u8>>), HostError> {
    if params.actions.is_empty() || params.actions.len() > MAX_ACTION_SEQUENCE_STEPS {
        return Err(HostError::ComputerUse(ComputerUseError::new(
            ComputerUseErrorCode::InvalidAction,
            format!("execute_batch requires 1..={MAX_ACTION_SEQUENCE_STEPS} actions"),
        )));
    }
    if params.settle_ms > MAX_BATCH_SETTLE_MS {
        return Err(HostError::ComputerUse(ComputerUseError::new(
            ComputerUseErrorCode::InvalidAction,
            format!("execute_batch settle_ms must be at most {MAX_BATCH_SETTLE_MS}"),
        )));
    }
    let post_cfg = params.post_snapshot.unwrap_or_default();
    let snapshot_scope = match post_cfg.scope.as_deref() {
        None | Some("all") => dcc_cua_core::AccessibilitySnapshotScope::All,
        Some("document") => dcc_cua_core::AccessibilitySnapshotScope::Document,
        Some("chrome") => dcc_cua_core::AccessibilitySnapshotScope::Chrome,
        Some(other) => {
            return Err(HostError::ComputerUse(ComputerUseError::new(
                ComputerUseErrorCode::InvalidAction,
                format!("unknown execute_batch post_snapshot.scope: {other}"),
            )));
        }
    };

    let host = authorized_session(
        sessions,
        &params.session_id,
        &params.task_grant_id,
        &params.window_capability,
    )
    .await?;
    if host.observation_mode == TaskObservationMode::PixelsOnly
        && post_cfg.mode == BatchPostSnapshotMode::Semantic
    {
        return Err(HostError::ComputerUse(ComputerUseError::new(
            ComputerUseErrorCode::InvalidAction,
            "pixels_only batch cannot request a semantic post-batch observation",
        )));
    }
    let effective_semantic_post = matches!(post_cfg.mode, BatchPostSnapshotMode::Semantic)
        || (matches!(post_cfg.mode, BatchPostSnapshotMode::Auto)
            && host.observation_mode != TaskObservationMode::PixelsOnly);
    if !effective_semantic_post
        && (post_cfg
            .scope
            .as_deref()
            .is_some_and(|scope| scope != "all")
            || post_cfg.diff
            || post_cfg.disable_diff)
    {
        return Err(HostError::ComputerUse(ComputerUseError::new(
            ComputerUseErrorCode::InvalidAction,
            "execute_batch post_snapshot.mode=full (or auto resolving to full pixel capture) does not support document/chrome scope or incremental diff options",
        )));
    }
    host.require_latest_observation(&params.observation_id)?;

    // Fail-closed pre-flight validation and authorization for every step before any input.
    let total_steps = params.actions.len();
    let mut requires_raw_input = false;
    let mut prepared_actions = Vec::with_capacity(total_steps);
    let mut prepared_feedback = Vec::with_capacity(total_steps);
    for (index, mut step) in params.actions.into_iter().enumerate() {
        require_raw_input_grant(&step, host.allow_raw_input)?;
        require_keyboard_raw_input_grant(&step, host.allow_raw_input)?;
        step.validate_secret_source()?;
        if host.observation_mode == TaskObservationMode::PixelsOnly {
            host.require_pixels_input_grant_for_method(&params.session_id, "execute_batch", &step)?;
        }
        let resolved_state_id =
            resolve_semantic_accessibility_state_id(host, &step, &params.accessibility_state_id)?;
        let safety_tier = step.safety_tier(host.latest_accessibility_root.as_ref());
        let authorization_category =
            step.authorization_category(host.latest_accessibility_root.as_ref());
        if let Some((policy_tier, code, message)) = safety_tier.rejection() {
            let mut response = json!({
                "type": "action_batch_completed",
                "success": false,
                "completed_steps": 0,
                "failed_index": index,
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
        if safety_tier.requires_confirmation() {
            return Err(denied(
                HostProtocolErrorCode::TaskAuthorizationDenied,
                "execute_batch refuses actions requiring interactive confirmation; dispatch them individually",
            ));
        }
        if host.task_authorization.is_some() {
            let mut action_value = serde_json::to_value(&step).map_err(|error| {
                HostError::Protocol(format!("could not bind task authorization: {error}"))
            })?;
            action_value["authorization_category"] = Value::String(authorization_category);
            let request = TrustedActionConfirmationRequest::for_bound_window_action_value(
                ConfirmationBinding::window(
                    &params.session_id,
                    &params.task_grant_id,
                    &params.window_capability,
                    ConfirmationWindowIdentity {
                        process_id: host.target_process_id,
                        window_handle: host.target_window_handle,
                    },
                    &params.observation_id,
                    (host.observation_mode == TaskObservationMode::Semantic)
                        .then_some(resolved_state_id.as_deref())
                        .flatten(),
                ),
                &step.intent,
                action_value,
            )?;
            let outcome = authorize_window_confirmation(security_services, host, request).await;
            if outcome != ActionConfirmationOutcome::Allowed {
                return Ok(action_confirmation_refusal(outcome));
            }
        }
        let feedback = buddy::FeedbackIntent::authorized(&step);
        if let Some(handle) = step.secret_handle.clone() {
            let secret = require_secret_vault(security_services)?
                .resolve(&handle)
                .await
                .map_err(secret_vault_error)?;
            step.text = Some(secret.expose().to_owned());
            step.secret_handle = None;
        }
        requires_raw_input |= step.needs_input_turn();
        let cua_action = step.into_computer_use(params.observation_id.clone())?;
        host.session
            .validate_batch_step_preflight(&cua_action, total_steps)?;
        prepared_actions.push(cua_action);
        prepared_feedback.push(Some(feedback));
    }

    let input_turn =
        acquire_raw_input_turn_with_policy(requires_raw_input, params.conflict_policy).await?;
    let before_frame_digest = host.session.latest_target_frame_digest();
    let before_windows = host.session.capture_window_list_snapshot();
    let mut completed_steps = 0_usize;
    let mut step_results = Vec::with_capacity(prepared_actions.len());
    let mut last_result: Option<ComputerUseToolResult> = None;
    // Hold one overlay yield guard across the whole pixels_only batch instead of
    // paying a Buddy hide/restore IPC round-trip (up to 160ms) on every step.
    let batch_yield_guard = OverlayYieldGuard::yield_if_pixels_only(
        buddy_client,
        host.observation_mode,
        host.target_window_handle,
    );

    let mut cursor = 0_usize;
    while cursor < prepared_actions.len() {
        let index = cursor;
        let batch_step_error = |failed_index: usize,
                                completed_steps: usize,
                                step_results: &[Value],
                                error: &HostError,
                                step_dispatched: bool| {
            classify_batch_step_error_response(
                failed_index,
                completed_steps,
                step_results,
                error,
                step_dispatched,
                params.settle_ms,
            )
        };

        // Fast-path: coalesce contiguous Windows pixels_only `key_sequence` steps
        // into one owned presentation/cursor suppression epoch and native backend.
        // Skip coalescing when a task authorization lease is attached because
        // live revocation checks are async and must run between sequences.
        let mut run_end = cursor;
        while run_end < prepared_actions.len() && prepared_actions[run_end].action == "key_sequence"
        {
            run_end += 1;
        }
        if run_end - cursor >= 2
            && host.task_authorization.is_none()
            && host
                .session
                .can_coalesce_batch_key_sequences(&prepared_actions[cursor..run_end])
        {
            let mut revalidation_error = None;
            for action in &mut prepared_actions[cursor..run_end] {
                if let Err(error) = revalidate_queued_action(host, action).await {
                    revalidation_error = Some(error);
                    break;
                }
            }
            if let Some(error) = revalidation_error {
                for action in &mut prepared_actions[cursor..] {
                    action.text.zeroize();
                }
                drop(input_turn);
                drop(batch_yield_guard);
                host.session.finish_batch_observations();
                host.invalidate_observations();
                if completed_steps == 0 {
                    return Err(error);
                }
                return Ok((
                    batch_step_error(index, completed_steps, &step_results, &error, false),
                    None,
                ));
            }
            let deadline = match step_deadline(
                host,
                &params.session_id,
                "execute_batch",
                &prepared_actions[cursor],
            ) {
                Ok(deadline) => deadline,
                Err(error) => {
                    for action in &mut prepared_actions[cursor..] {
                        action.text.zeroize();
                    }
                    drop(input_turn);
                    drop(batch_yield_guard);
                    host.session.finish_batch_observations();
                    host.invalidate_observations();
                    if completed_steps == 0 {
                        return Err(error);
                    }
                    return Ok((
                        batch_step_error(index, completed_steps, &step_results, &error, false),
                        None,
                    ));
                }
            };
            let run_feedback = prepared_feedback[cursor]
                .take()
                .expect("prepared batch feedback");
            let interaction = InteractionGuard::begin_window_action(
                buddy_client,
                &params.session_id,
                host,
                &prepared_actions[cursor],
                run_feedback,
            );
            let run_result = timed(
                Phase::NativeAction,
                host.session.perform_batch_key_sequences_with_deadline(
                    &prepared_actions[cursor..run_end],
                    deadline,
                ),
            )
            .await;
            for action in &mut prepared_actions[cursor..run_end] {
                action.text.zeroize();
            }
            if let Some(guard) = interaction {
                let last_ok = run_result.as_ref().ok().and_then(|results| results.last());
                guard.finish_window_action(host, last_ok);
            }
            match run_result {
                Ok(results) => {
                    for (offset, result) in results.into_iter().enumerate() {
                        let step_index = cursor + offset;
                        let succeeded =
                            result.status == dcc_cua_core::ComputerUseToolStatus::Succeeded;
                        step_results.push(json!({
                            "step_index": step_index,
                            "success": succeeded,
                            "value": result.value,
                            "text": result.text,
                        }));
                        if !succeeded {
                            let (step_outcome, action_attempted, completion_unknown) =
                                classify_unsuccessful_batch_step_result(&result);
                            for action in &mut prepared_actions[run_end..] {
                                action.text.zeroize();
                            }
                            drop(input_turn);
                            drop(batch_yield_guard);
                            host.session.finish_batch_observations();
                            host.invalidate_observations();
                            return Ok((
                                json!({
                                    "type": "action_batch_completed",
                                    "success": false,
                                    "completed_steps": completed_steps,
                                    "failed_index": step_index,
                                    "results": step_results,
                                    "step_dispatched": true,
                                    "step_outcome": step_outcome,
                                    "action_attempted": action_attempted,
                                    "completion_unknown": completion_unknown,
                                    "settle_ms": params.settle_ms,
                                    "observation_required": true,
                                }),
                                None,
                            ));
                        }
                        completed_steps += 1;
                        last_result = Some(result);
                    }
                    cursor = run_end;
                    continue;
                }
                Err((done, error)) => {
                    let done_len = done.len();
                    for (offset, result) in done.into_iter().enumerate() {
                        let step_index = cursor + offset;
                        let succeeded =
                            result.status == dcc_cua_core::ComputerUseToolStatus::Succeeded;
                        step_results.push(json!({
                            "step_index": step_index,
                            "success": succeeded,
                            "value": result.value,
                            "text": result.text,
                        }));
                        if succeeded {
                            completed_steps += 1;
                        }
                    }
                    let failed_index = cursor + done_len;
                    for action in &mut prepared_actions[run_end..] {
                        action.text.zeroize();
                    }
                    drop(input_turn);
                    drop(batch_yield_guard);
                    host.session.finish_batch_observations();
                    host.invalidate_observations();
                    let computer_use_error =
                        match host.finish_observation_sensitive_attempt::<()>(Err(error)) {
                            Ok(()) => unreachable!(),
                            Err(error) => error,
                        };
                    let host_error = HostError::ComputerUse(computer_use_error);
                    return Ok((
                        batch_step_error(
                            failed_index,
                            completed_steps,
                            &step_results,
                            &host_error,
                            true,
                        ),
                        None,
                    ));
                }
            }
        }

        let mut step_action = std::mem::take(&mut prepared_actions[cursor]);
        let feedback = prepared_feedback[cursor]
            .take()
            .expect("prepared batch feedback");
        cursor += 1;
        if let Err(error) = revalidate_queued_action(host, &mut step_action).await {
            step_action.text.zeroize();
            for action in &mut prepared_actions[cursor..] {
                action.text.zeroize();
            }
            drop(input_turn);
            drop(batch_yield_guard);
            host.session.finish_batch_observations();
            host.invalidate_observations();
            if completed_steps == 0 {
                return Err(error);
            }
            return Ok((
                batch_step_error(index, completed_steps, &step_results, &error, false),
                None,
            ));
        }
        let deadline = match step_deadline(host, &params.session_id, "execute_batch", &step_action)
        {
            Ok(deadline) => deadline,
            Err(error) => {
                step_action.text.zeroize();
                for action in &mut prepared_actions[cursor..] {
                    action.text.zeroize();
                }
                drop(input_turn);
                drop(batch_yield_guard);
                host.session.finish_batch_observations();
                host.invalidate_observations();
                if completed_steps == 0 {
                    return Err(error);
                }
                return Ok((
                    batch_step_error(index, completed_steps, &step_results, &error, false),
                    None,
                ));
            }
        };
        let interaction = InteractionGuard::begin_window_action(
            buddy_client,
            &params.session_id,
            host,
            &step_action,
            feedback,
        );
        let step_result = timed(
            Phase::NativeAction,
            host.session
                .perform_batch_step_with_deadline(&step_action, deadline),
        )
        .await;
        step_action.text.zeroize();
        let step_result = host.finish_observation_sensitive_attempt(step_result);
        if let Some(guard) = interaction {
            guard.finish_window_action(host, step_result.as_ref().ok());
        }
        match step_result {
            Ok(result) => {
                let succeeded = result.status == dcc_cua_core::ComputerUseToolStatus::Succeeded;
                let restore_failed = result.value["windows_uia"]["foreground_restore"]["success"]
                    == Value::Bool(false);
                step_results.push(json!({
                    "step_index": index,
                    "success": succeeded,
                    "value": result.value,
                    "text": result.text,
                }));
                if !succeeded {
                    let (step_outcome, action_attempted, completion_unknown) =
                        classify_unsuccessful_batch_step_result(&result);
                    for action in &mut prepared_actions[cursor..] {
                        action.text.zeroize();
                    }
                    drop(input_turn);
                    drop(batch_yield_guard);
                    host.session.finish_batch_observations();
                    host.invalidate_observations();
                    return Ok((
                        json!({
                            "type": "action_batch_completed",
                            "success": false,
                            "completed_steps": completed_steps,
                            "failed_index": index,
                            "results": step_results,
                            "step_dispatched": true,
                            "step_outcome": step_outcome,
                            "action_attempted": action_attempted,
                            "completion_unknown": completion_unknown,
                            "settle_ms": params.settle_ms,
                            "observation_required": true,
                        }),
                        None,
                    ));
                }
                completed_steps += 1;
                if restore_failed {
                    for action in &mut prepared_actions[cursor..] {
                        action.text.zeroize();
                    }
                    drop(input_turn);
                    drop(batch_yield_guard);
                    host.session.finish_batch_observations();
                    host.invalidate_observations();
                    return Ok((
                        json!({
                            "type": "action_batch_completed",
                            "success": false,
                            "completed_steps": completed_steps,
                            "failed_index": index,
                            "results": step_results,
                            "error": "foreground_restore_failed",
                            "message": "background UIA step completed but foreground restoration failed; stopping batch before subsequent steps",
                            "step_dispatched": true,
                            "step_outcome": "foreground_restore_failed",
                            "action_attempted": true,
                            "completion_unknown": false,
                            "settle_ms": params.settle_ms,
                            "observation_required": true,
                        }),
                        None,
                    ));
                }
                last_result = Some(result);
            }
            Err(error) => {
                for action in &mut prepared_actions[cursor..] {
                    action.text.zeroize();
                }
                drop(input_turn);
                drop(batch_yield_guard);
                host.session.finish_batch_observations();
                host.invalidate_observations();
                let host_error = HostError::ComputerUse(error);
                return Ok((
                    batch_step_error(index, completed_steps, &step_results, &host_error, true),
                    None,
                ));
            }
        }
    }

    drop(batch_yield_guard);
    host.session.finish_batch_observations();
    let mut last_result = last_result.ok_or_else(|| {
        HostError::Protocol("execute_batch completed without a tool result".into())
    })?;
    let batch_id = format!("cua-batch-{}", Uuid::new_v4());

    if let Err(error) = timed(
        Phase::PostActionWait,
        wait_for_window_post_snapshot_delay(host, Duration::from_millis(params.settle_ms)),
    )
    .await
    {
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
        let failure = host_error_response(&error);
        let (mut response, attachment) = action_completed_response(
            &params.session_id,
            batch_id,
            "CUA batch completed, but the post-batch settle wait was interrupted",
            last_result,
            mode,
            &mut host.latest_shared_image,
        )?;
        response["type"] = Value::String("action_batch_completed".into());
        response["completed_steps"] = json!(completed_steps);
        response["results"] = json!(step_results);
        response["settle_ms"] = json!(params.settle_ms);
        response["post_snapshot"] = json!({
            "success": false,
            "action_was_executed": true,
            "code": failure["code"].clone(),
            "message": failure["message"].clone(),
        });
        response["observation_required"] = Value::Bool(true);
        return Ok((response, attachment));
    }

    let use_semantic_post = match post_cfg.mode {
        BatchPostSnapshotMode::Semantic => true,
        BatchPostSnapshotMode::Full => false,
        BatchPostSnapshotMode::Auto => host.observation_mode == TaskObservationMode::Semantic,
    };

    if use_semantic_post {
        let options = dcc_cua_core::AccessibilitySnapshotOptions {
            scope: snapshot_scope,
            diff: post_cfg.diff,
            disable_diff: post_cfg.disable_diff,
        };
        let accessibility = timed(
            Phase::PostObservation,
            host.session.accessibility_snapshot_with_options(
                post_cfg.max_nodes,
                post_cfg.max_depth,
                options,
            ),
        )
        .await;
        let accessibility = host.finish_observation_sensitive_attempt(accessibility);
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
        return match accessibility {
            Ok(accessibility) => {
                let observation = host.session.latest_observation().cloned().ok_or_else(|| {
                    HostError::Protocol(
                        "semantic post-batch snapshot returned no observation".into(),
                    )
                })?;
                let observation_id = observation.observation_id.clone();
                let mut fallback_result = last_result.clone();
                fallback_result.images.clear();
                match action_completed_with_accessibility_response(
                    &params.session_id,
                    batch_id.clone(),
                    last_result,
                    observation,
                    accessibility.clone(),
                    mode,
                    &mut host.latest_shared_image,
                ) {
                    Ok((mut response, attachment)) => {
                        host.latest_observation_id = Some(observation_id.clone());
                        host.latest_accessibility_state_id = Some(observation_id);
                        host.latest_accessibility_root = host
                            .session
                            .latest_full_accessibility_root()
                            .cloned()
                            .or(Some(accessibility));
                        response["type"] = Value::String("action_batch_completed".into());
                        response["completed_steps"] = json!(completed_steps);
                        response["results"] = json!(step_results);
                        response["settle_ms"] = json!(params.settle_ms);
                        Ok((response, attachment))
                    }
                    Err(error) => batch_post_snapshot_packaging_failed_response(
                        host,
                        &params.session_id,
                        batch_id,
                        fallback_result,
                        completed_steps,
                        json!(step_results),
                        json!(params.settle_ms),
                        mode,
                        &error,
                    ),
                }
            }
            Err(error) => {
                host.invalidate_observations();
                let code = error_code(&HostError::ComputerUse(error.clone()));
                let (mut response, attachment) = action_completed_response(
                    &params.session_id,
                    batch_id,
                    "CUA batch completed, but the post-batch accessibility snapshot failed",
                    last_result,
                    mode,
                    &mut host.latest_shared_image,
                )?;
                response["type"] = Value::String("action_batch_completed".into());
                response["completed_steps"] = json!(completed_steps);
                response["results"] = json!(step_results);
                response["settle_ms"] = json!(params.settle_ms);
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
                .screenshot_with_bounds(post_cfg.max_nodes, post_cfg.max_depth)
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
    let after_windows = host.session.capture_window_list_snapshot();
    let after_frame_digest = screenshot
        .is_ok()
        .then(|| host.session.latest_target_frame_digest())
        .flatten();
    attach_action_effect(
        &mut last_result,
        host.target_window_handle,
        before_frame_digest,
        after_frame_digest,
        before_windows.as_deref(),
        after_windows.as_deref(),
    );
    match screenshot {
        Ok(screenshot) => {
            let observation_id = screenshot.observation.observation_id.clone();
            let accessibility = screenshot.accessibility.clone();
            let mut fallback_result = last_result.clone();
            fallback_result.images.clear();
            match action_completed_with_snapshot_response(
                &params.session_id,
                batch_id.clone(),
                last_result,
                screenshot,
                mode,
                &mut host.latest_shared_image,
            ) {
                Ok((mut response, attachment)) => {
                    host.record_snapshot_observation(observation_id, &accessibility);
                    response["type"] = Value::String("action_batch_completed".into());
                    response["completed_steps"] = json!(completed_steps);
                    response["results"] = json!(step_results);
                    response["settle_ms"] = json!(params.settle_ms);
                    response["post_snapshot"]["accessibility_state_id"] =
                        json!(host.latest_accessibility_state_id);
                    response["post_snapshot"]["observation_mode"] = json!(host.observation_mode);
                    Ok((response, attachment))
                }
                Err(error) => batch_post_snapshot_packaging_failed_response(
                    host,
                    &params.session_id,
                    batch_id,
                    fallback_result,
                    completed_steps,
                    json!(step_results),
                    json!(params.settle_ms),
                    mode,
                    &error,
                ),
            }
        }
        Err(error) => {
            host.invalidate_observations();
            let code = error_code(&HostError::ComputerUse(error.clone()));
            let (mut response, attachment) = action_completed_response(
                &params.session_id,
                batch_id,
                "CUA batch completed, but the post-batch snapshot failed",
                last_result,
                mode,
                &mut host.latest_shared_image,
            )?;
            response["type"] = Value::String("action_batch_completed".into());
            response["completed_steps"] = json!(completed_steps);
            response["results"] = json!(step_results);
            response["settle_ms"] = json!(params.settle_ms);
            response["post_snapshot"] = json!({
                "success": false,
                "action_was_executed": true,
                "code": code,
                "message": error.message,
            });
            response["observation_required"] = Value::Bool(true);
            Ok((response, attachment))
        }
    }
}
