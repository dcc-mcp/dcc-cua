use super::*;

pub(super) async fn interrupt_all(
    driver: &ComputerUseDriver,
    sessions: &mut HashMap<String, HostSession>,
    desktop_sessions: &mut HashMap<String, HostDesktopSession>,
    launch_sessions: &mut HashMap<String, HostLaunchSession>,
    buddy_client: &crate::request_handler::buddy::BuddyClient,
) -> Value {
    let generation = broadcast_interrupt();
    let (window_sessions, desktop_sessions, launch_sessions) = stop_sessions(
        driver,
        sessions,
        desktop_sessions,
        launch_sessions,
        buddy_client,
    )
    .await;
    json!({
        "type": "interrupt_broadcast",
        "scope": "host_process",
        "generation": generation,
        "stopped_window_sessions": window_sessions,
        "stopped_desktop_sessions": desktop_sessions,
        "stopped_launch_sessions": launch_sessions,
    })
}

pub(crate) fn exact_http_origin(value: &str) -> Result<String, HostError> {
    let url = url::Url::parse(value)
        .map_err(|_| HostError::Protocol("browser URL must be absolute".into()))?;
    if !matches!(url.scheme(), "http" | "https") {
        return Err(HostError::Protocol(
            "authorized browser navigation requires an HTTP(S) URL".into(),
        ));
    }
    Ok(url.origin().ascii_serialization())
}

#[allow(clippy::too_many_arguments)]
pub(crate) async fn start_granted_window_session(
    driver: &ComputerUseDriver,
    grant: &TaskGrant,
    launched: Option<&HostLaunchSession>,
    agent_name: &str,
    runtime_session_id: &str,
    start_request: &ComputerUseSessionStartRequest,
    native_target_authorization: Option<Arc<dcc_cua_core::NativeTaskAuthorization>>,
    suppress_upstream_cursor_marker: bool,
) -> Result<(dcc_cua_core::ComputerUseSession, Value), HostError> {
    if let Some(launch) = grant.owned_browser_launch {
        if launched.is_some() {
            return Err(HostError::Protocol(
                "owned browser tasks cannot reuse an application launch session".into(),
            ));
        }
        return driver
            .owned_browser_session_with_agent_with_marker(
                launch,
                grant.application_label.clone(),
                agent_name,
                runtime_session_id,
                start_request,
                suppress_upstream_cursor_marker,
            )
            .await
            .map_err(HostError::from);
    }
    let scope = ComputerUseTargetScope {
        process_id: grant.process_id,
        window_handle: grant.window_handle,
        window_title: grant.window_title.clone(),
    };
    let mut session = driver.session_with_agent(
        scope,
        grant.application_label.clone(),
        agent_name,
        runtime_session_id,
    )?;
    session.set_suppress_upstream_cursor_marker(suppress_upstream_cursor_marker)?;
    if let Some(authorization) = native_target_authorization {
        session.set_native_task_authorization(authorization)?;
    }
    let started = if grant.observation_mode == TaskObservationMode::PixelsOnly {
        if start_request.activate_before {
            return Err(HostError::Protocol(
                "pixels_only session startup cannot activate the target".into(),
            ));
        }
        session.start_pixels_only().await?
    } else {
        session.start_with_request(start_request).await?
    };
    Ok((session, started))
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
pub(crate) async fn enable_granted_pixel_input(
    grant: &TaskGrant,
    preauthorized: Option<&TrustedTaskAuthorizationLease>,
    security_services: &HostSecurityServices,
    session: &mut dcc_cua_core::ComputerUseSession,
) -> Result<(), HostError> {
    if grant.observation_mode == TaskObservationMode::PixelsOnly && grant.allow_raw_input {
        let lease = preauthorized.and_then(|lease| {
            security_services
                .task_authorization_host
                .as_ref()?
                .recording_authorization(lease)
        });
        let Some(lease) = lease else {
            let _ = session.stop().await;
            return Err(denied(
                HostProtocolErrorCode::TaskAuthorizationDenied,
                "revocation-aware exact-window input lease",
            ));
        };
        if let Err(error) = session.enable_guarded_unix_input(lease).await {
            let _ = session.stop().await;
            return Err(error.into());
        }
    }
    Ok(())
}

/// Bind the constructor-owned recording fence before any optional recorder
/// starts. Refusal tears down the same opened session before returning.
pub(crate) async fn prepare_granted_session_recording(
    security_services: &HostSecurityServices,
    grant: &TaskGrant,
    task_authorization: Option<&TrustedTaskAuthorizationLease>,
    session: &mut dcc_cua_core::ComputerUseSession,
) -> Result<Option<Value>, HostError> {
    if (grant.allow_recording || grant.allow_live_observation)
        && let Some(lease) = task_authorization
    {
        let authorization = security_services
            .task_authorization_host
            .as_ref()
            .and_then(|host| host.recording_authorization(lease));
        let Some(authorization) = authorization else {
            let _ = session.stop().await;
            return Err(HostError::coded_protocol(
                HostProtocolErrorCode::TaskAuthorizationDenied,
                "native capture requires a constructor-owned producer revocation fence",
            ));
        };
        session.set_recording_authorization(authorization);
        if let Some(audio) = lease.recording_audio_grant.clone() {
            session.set_recording_audio_grant(audio);
        }
    }
    let showcase = if let Some(output_dir) = grant.showcase_output_dir.as_deref() {
        if !grant.allow_recording {
            let _ = session.stop().await;
            return Err(HostError::Protocol(
                "showcase recording requires allow_recording".into(),
            ));
        }
        match session
            .recording_start(&ComputerUseRecordingStartRequest {
                recording_audio: Default::default(),
                output_dir: output_dir.to_owned(),
                record_video: true,
            })
            .await
        {
            Ok(result) => Some(result),
            Err(error) => {
                let _ = session.stop().await;
                return Err(error.into());
            }
        }
    } else {
        None
    };
    Ok(showcase)
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ConflictPolicy {
    #[default]
    Queue,
    RejectInFlight,
}

pub(crate) async fn handle_escalate_session(
    sessions: &mut HashMap<String, HostSession>,
    session_id: String,
    task_grant_id: String,
    window_capability: String,
    reason: String,
    detail: Option<String>,
) -> Result<(Value, Option<Vec<u8>>), HostError> {
    let host =
        authorized_session(sessions, &session_id, &task_grant_id, &window_capability).await?;
    if !host.allow_session_escalation {
        return Err(denied(
            HostProtocolErrorCode::SessionEscalationNotGranted,
            "session escalation",
        ));
    }
    let result = host.session.escalate(&reason, detail.as_deref()).await;
    let result = host.finish_observation_sensitive_attempt(result)?;
    Ok((
        json!({"type":"session_escalated", "session_id":session_id, "result":result}),
        None,
    ))
}

pub(crate) async fn handle_cursor_tool(
    sessions: &mut HashMap<String, HostSession>,
    session_id: String,
    task_grant_id: String,
    window_capability: String,
    tool: String,
    arguments: Value,
) -> Result<(Value, Option<Vec<u8>>), HostError> {
    let host =
        authorized_session(sessions, &session_id, &task_grant_id, &window_capability).await?;
    let result = {
        let _input_turn = acquire_raw_input_turn(true).await?;
        revalidate_queued_window_mutation(host).await?;
        let result = host.session.cursor_tool(&tool, arguments).await;
        host.finish_observation_sensitive_attempt(result)?
    };
    let marker = host.session.status()["marker"].clone();
    Ok((
        json!({"type":"cursor_tool_result", "session_id":session_id, "tool":tool, "result":result, "marker":marker}),
        None,
    ))
}

pub(crate) async fn handle_poll_session_events(
    sessions: &mut HashMap<String, HostSession>,
    session_id: String,
    task_grant_id: String,
    window_capability: String,
    after_sequence: u64,
    timeout_ms: u64,
) -> Result<(Value, Option<Vec<u8>>), HostError> {
    let timeout = poll_session_events_timeout(timeout_ms)?;
    let deadline = tokio::time::Instant::now() + timeout;
    loop {
        let deadline_reached = tokio::time::Instant::now() >= deadline;
        let mut page = {
            let host =
                session_with_capability(sessions, &session_id, &task_grant_id, &window_capability)?;
            ensure_session_not_interrupted(host).await?;
            host.refresh_input_readiness();
            let availability = host.session.target_availability().await;
            if let Ok(availability) = host.finish_observation_sensitive_attempt(availability) {
                host.observe_target_availability(availability);
            }
            host.input_events
                .page_after(after_sequence, deadline_reached)
        };
        if page.resync_required || !page.events.is_empty() {
            page.timed_out = false;
        }
        if page.timed_out || page.resync_required || !page.events.is_empty() {
            return Ok((session_events_response(&session_id, page)?, None));
        }
        let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
        tokio::time::sleep(interrupt_poll_slice(remaining)).await;
    }
}

pub(crate) fn require_raw_input_grant(
    action: &HostAction,
    allow_raw_input: bool,
) -> Result<(), HostError> {
    if action.input_kind == "raw_input" && !allow_raw_input {
        return Err(denied(
            HostProtocolErrorCode::RawInputNotGranted,
            "raw input",
        ));
    }
    Ok(())
}

/// Browser DOM operations default to background delivery. Only a request that
/// can activate the native window must join the physical input queue.
pub(super) async fn browser_delivery_turn(
    host: &mut HostSession,
    delivery: Option<&str>,
) -> Result<Option<input_turn::InputTurn>, HostError> {
    let turn = acquire_raw_input_turn(delivery == Some("foreground")).await?;
    if turn.is_some() {
        revalidate_queued_window_mutation(host).await?;
    }
    Ok(turn)
}

pub(crate) async fn acquire_raw_input_turn(
    enabled: bool,
) -> Result<Option<input_turn::InputTurn>, HostError> {
    acquire_raw_input_turn_with_policy(enabled, ConflictPolicy::Queue).await
}

pub(crate) async fn acquire_raw_input_turn_with_policy(
    enabled: bool,
    policy: ConflictPolicy,
) -> Result<Option<input_turn::InputTurn>, HostError> {
    if !enabled {
        return Ok(None);
    }
    timed(Phase::RawInputQueue, input_turn::acquire(policy))
        .await
        .map(Some)
}

/// A presentation PNG may spend time waiting for capture, blending or
/// encoding after initial admission. Recheck the live grant before publishing
/// any bytes, even when the requested guide happened to be absent.
pub(crate) async fn revalidate_presentation_frame(
    host: &mut HostSession,
    started: u64,
) -> Result<(), HostError> {
    let check = async {
        crate::task_authorization::validate_active_task_authorization(
            host.task_authorization_host.as_deref(),
            host.task_authorization.as_ref(),
        )
        .await?;
        ensure_session_not_interrupted(host).await?;
        if started != interrupt_generation() {
            return Err(HostError::ComputerUse(ComputerUseError::new(
                ComputerUseErrorCode::UserInterrupted,
                "presentation capture was interrupted before publication",
            )));
        }
        Ok(())
    }
    .await;
    if check.is_err() {
        host.invalidate_observations();
        host.latest_shared_image = None;
    }
    check
}

pub(crate) async fn revalidate_queued_window_mutation(
    host: &mut HostSession,
) -> Result<(), HostError> {
    revalidate_human_takeover(host)?;
    // A stop may arrive while another session owns the physical input queue.
    ensure_session_not_interrupted(host).await?;
    crate::task_authorization::validate_active_task_authorization(
        host.task_authorization_host.as_deref(),
        host.task_authorization.as_ref(),
    )
    .await
}

fn revalidate_human_takeover(host: &mut HostSession) -> Result<(), HostError> {
    crate::human_takeover::bind_lease(host.target_process_id, host.target_window_handle)?;
    if crate::human_takeover::observed_yield_cycle() != host.latest_takeover_cycle {
        host.invalidate_observations();
        return Err(HostError::ComputerUse(ComputerUseError::new(
            ComputerUseErrorCode::UserInterrupted,
            "human pointer takeover changed the target; refresh the observation before retrying",
        )));
    }
    Ok(())
}

pub(crate) async fn revalidate_queued_action(
    host: &mut HostSession,
    action: &mut dcc_cua_core::ComputerUseAction,
    has_input_turn: bool,
) -> Result<(), HostError> {
    if has_input_turn && let Err(error) = revalidate_human_takeover(host) {
        action.text.zeroize();
        return Err(error);
    }
    if has_input_turn && dcc_cua_interrupt::is_soft_paused() {
        action.text.zeroize();
        host.invalidate_observations();
        return Err(HostError::ComputerUse(ComputerUseError::new(
            ComputerUseErrorCode::UserInterrupted,
            "human pointer takeover is active; refresh observation before retrying",
        )));
    }
    if (host.observation_mode == TaskObservationMode::PixelsOnly
        || host.task_authorization.is_some())
        && let Err(error) = revalidate_queued_window_mutation(host).await
    {
        action.text.zeroize();
        return Err(error);
    }
    Ok(())
}

pub(crate) fn ensure_connection_session_capacity(
    active_session_count: usize,
) -> Result<(), HostError> {
    if active_session_count < MAX_SESSIONS_PER_CONNECTION {
        return Ok(());
    }
    Err(HostError::coded_protocol(
        HostProtocolErrorCode::SessionLimitReached,
        format!(
            "connection session limit reached (maximum {})",
            MAX_SESSIONS_PER_CONNECTION
        ),
    ))
}

pub(crate) fn denied(code: HostProtocolErrorCode, capability: &'static str) -> HostError {
    HostError::coded_protocol(code, format!("{capability} is not granted"))
}

pub(crate) fn require_keyboard_raw_input_grant(
    action: &HostAction,
    allow_raw_input: bool,
) -> Result<(), HostError> {
    if action.uses_physical_keyboard() && !allow_raw_input {
        return Err(denied(
            HostProtocolErrorCode::RawInputNotGranted,
            "raw keyboard input (clipboard_write does not grant keypress or keyboard_shortcut)",
        ));
    }
    Ok(())
}

pub(crate) fn finish_window_mutation_attempt<T, E>(
    result: Result<T, E>,
    invalidate: impl FnOnce(),
) -> Result<T, E> {
    invalidate();
    result
}

pub(crate) fn session_stopped_response(
    session_id: &str,
    result: ComputerUseSessionStopResult,
) -> Value {
    let mut response = json!({
        "type": "session_stopped",
        "session_id": session_id,
        "success": result.success,
        "active": result.active,
        "cleanup_pending": result.cleanup_pending,
        "cleanup_issues": result.cleanup_issues,
        "marker": result.marker,
    });
    if let Some(video) = result.recording_video {
        response["recording_video"] = json!(video);
    }
    if let Some(source) = result.live_observation {
        response["live_observation"] = json!(source);
    }
    if let Some(preparation) = result.capture_preparation {
        response["capture_preparation"] = json!(preparation);
    }
    response
}

pub(crate) fn observed_window_state_response(
    host: &mut HostSession,
    session_id: &str,
    state: Value,
) -> Value {
    let qt_discovery =
        crate::in_process_qt::discovery_value(host.target_process_id, host.target_window_handle);
    host.observe_target_state(&state);
    json!({"type":"window_state", "session_id":session_id, "state":state, "in_process_qt": qt_discovery})
}

pub(crate) fn finish_target_sensitive_cached_read(
    host: &mut HostSession,
    availability: ComputerUseResult<dcc_cua_core::ComputerUseTargetAvailability>,
) -> ComputerUseResult<()> {
    let availability = host.finish_observation_sensitive_attempt(availability)?;
    let status = availability.status;
    host.observe_target_availability(availability);
    if host.input_events.current().status == dcc_cua_core::ComputerUseInputStatus::Suspended {
        return Err(cached_target_pre_dispatch_refusal(
            ComputerUseErrorCode::InteractiveDesktopUnavailable,
            host.input_events
                .current()
                .reason
                .clone()
                .unwrap_or_else(|| "interactive desktop is unavailable".into()),
        ));
    }
    match status {
        dcc_cua_core::ComputerUseTargetStatus::Available => Ok(()),
        dcc_cua_core::ComputerUseTargetStatus::Minimized => {
            Err(cached_target_pre_dispatch_refusal(
                ComputerUseErrorCode::TargetMinimized,
                "the exact target is minimized and cached accessibility evidence is stale",
            ))
        }
        dcc_cua_core::ComputerUseTargetStatus::Unavailable => {
            Err(cached_target_pre_dispatch_refusal(
                ComputerUseErrorCode::TargetUnavailable,
                "the exact target is unavailable and cached accessibility evidence is stale",
            ))
        }
    }
}

pub(crate) fn cached_target_pre_dispatch_refusal(
    code: ComputerUseErrorCode,
    message: impl Into<String>,
) -> ComputerUseError {
    ComputerUseError::new(code, message).with_details(dcc_cua_core::ComputerUseErrorDetails {
        phase: Some(dcc_cua_core::ComputerUseErrorPhase::PreDispatch),
        action_attempted: Some(false),
        input_sent: Some(dcc_cua_core::ComputerUseInputState::NotSent),
        completion: Some(dcc_cua_core::ComputerUseCompletionState::Known),
        effect_unknown: Some(false),
        local_session_invalidated: Some(false),
        session_remains_active: Some(true),
        automatic_input: Some(false),
        blind_retry: Some(false),
        fresh_observation_required: Some(true),
        ..Default::default()
    })
}

pub(crate) fn bind_launched_process(
    launched: &HostLaunchSession,
    grant: &mut TaskGrant,
) -> Result<(), HostError> {
    if grant.task_grant_id != launched.task_grant_id
        || grant.application_label != launched.application_label
    {
        return Err(HostError::Protocol(
            "launch and window session grants do not match".into(),
        ));
    }
    if grant
        .process_id
        .is_some_and(|process_id| process_id != launched.process_id)
    {
        return Err(HostError::Protocol(
            "window session does not target the launched process".into(),
        ));
    }
    grant.process_id = Some(launched.process_id);
    Ok(())
}

pub(crate) fn restore_activate_available(grant: &TaskGrant) -> bool {
    cfg!(windows) && grant.process_id.is_some() && grant.window_handle.is_some()
}

pub(crate) fn session_health_state_changed(
    evidence_epoch_before: dcc_cua_core::ActionEvidenceEpoch,
    transition_sequence_before: u64,
    action_evidence_epoch: dcc_cua_core::ActionEvidenceEpoch,
    transition_sequence: u64,
) -> bool {
    evidence_epoch_before != action_evidence_epoch
        || transition_sequence_before != transition_sequence
}

pub(crate) async fn refresh_session_health_input_and_target(host: &mut HostSession) -> bool {
    host.refresh_input_readiness();
    let availability = host.session.target_availability().await;
    let target_probe_failed = availability.is_err();
    if let Ok(availability) = host.finish_observation_sensitive_attempt(availability) {
        host.observe_target_availability(availability);
    }
    target_probe_failed
}

pub(crate) fn native_frame_pre_dispatch_failure(error: HostError) -> HostError {
    let HostError::ComputerUse(mut error) = error else {
        return error;
    };
    let details = error.details.get_or_insert_default();
    if details.action_attempted.is_none() {
        details.phase = Some(dcc_cua_core::ComputerUseErrorPhase::PreDispatch);
        details.action_attempted = Some(false);
        details.input_sent = Some(dcc_cua_core::ComputerUseInputState::NotSent);
        details.completion = Some(dcc_cua_core::ComputerUseCompletionState::Known);
        details.effect_unknown = Some(false);
        details.automatic_input = Some(false);
        details.blind_retry = Some(false);
        details.fresh_observation_required = Some(true);
    }
    HostError::ComputerUse(error)
}

#[allow(clippy::too_many_arguments)]
pub(crate) async fn handle_accessibility_snapshot(
    sessions: &mut HashMap<String, HostSession>,
    buddy_client: &crate::request_handler::buddy::BuddyClient,
    session_id: String,
    task_grant_id: String,
    window_capability: String,
    max_depth: u32,
    max_nodes: u32,
    scope: Option<String>,
    diff: bool,
    disable_diff: bool,
) -> Result<(Value, Option<Vec<u8>>), HostError> {
    let host =
        authorized_session(sessions, &session_id, &task_grant_id, &window_capability).await?;
    let snapshot_scope = match scope.as_deref() {
        None | Some("all") => dcc_cua_core::AccessibilitySnapshotScope::All,
        Some("document") => dcc_cua_core::AccessibilitySnapshotScope::Document,
        Some("chrome") => dcc_cua_core::AccessibilitySnapshotScope::Chrome,
        Some(other) => {
            return Err(HostError::coded_protocol(
                HostProtocolErrorCode::ProtocolMismatch,
                format!("unknown accessibility snapshot scope: {other}"),
            ));
        }
    };
    let options = dcc_cua_core::AccessibilitySnapshotOptions {
        scope: snapshot_scope,
        diff,
        disable_diff,
    };
    // A semantic observation is visible work, even when no pixels are requested.
    // Only the existing session target goes to the companion, never the tree.
    let observe = buddy::ObserveGuard::begin_semantic(
        buddy_client,
        &session_id,
        Some(buddy::host_target_ref(host)),
    );
    let capture_takeover_cycle = crate::human_takeover::observed_yield_cycle();
    let root = timed(
        Phase::Snapshot,
        host.session
            .accessibility_snapshot_with_options(max_nodes, max_depth, options),
    )
    .await;
    let root = host.finish_observation_sensitive_attempt(root)?;
    let observation = host.session.latest_observation().cloned().ok_or_else(|| {
        HostError::Protocol("accessibility snapshot returned no observation".into())
    })?;
    let observation_id = observation.observation_id.clone();
    let state_id = observation_id.clone();
    host.record_takeover_cycle(capture_takeover_cycle);
    host.latest_observation_id = Some(observation_id.clone());
    host.latest_accessibility_state_id = Some(state_id.clone());
    // Diff projections omit unchanged nodes; keep the full tree for
    // semantic authorization and follow-up actions.
    host.latest_accessibility_root = host
        .session
        .latest_full_accessibility_root()
        .cloned()
        .or_else(|| Some(root.clone()));
    // This path publishes semantic observations directly instead of using the
    // pixel snapshot helper, so it must publish the same resume evidence bound
    // to the cycle sampled before capture began.
    crate::human_takeover::note_fresh_observation(
        host.target_process_id,
        host.target_window_handle,
        &observation_id,
        &host.runtime_session_id,
        capture_takeover_cycle,
    );
    host.renew_remote_lease(&observation, &root).await;
    let target = host
        .session
        .target()
        .ok_or_else(|| HostError::Protocol("CUA did not return a target".into()))?;
    if let Some(guard) = observe {
        guard.finish(true);
    }
    let mut response = json!({
        "type":"accessibility_snapshot",
        "observation_id":observation_id,
        "accessibility_state_id":state_id,
        "target":target_wire(&target),
        "document_title":root["document_title"].clone(),
        "document_url":root["document_url"].clone(),
        "focused_element":root["focused_element"].clone(),
        "selected_elements":root["selected_elements"].clone(),
        "snapshot_scope":root["snapshot_scope"].clone(),
        "node_count":root["elements"].as_array().map_or(0, Vec::len),
        "desktop_lease":host.remote_lease,
    });
    response["root"] = root;
    Ok((response, None))
}

pub(super) async fn probe_session_health(
    host: &mut HostSession,
    policy: ComputerUseSessionHealthPolicy,
) -> ComputerUseSessionHealth {
    let evidence_epoch_before = host.session.action_evidence_epoch();
    let transition_sequence_before = host.input_events.latest_sequence();
    let mut target_probe_failed = refresh_session_health_input_and_target(host).await;
    let recording = if host.allow_recording {
        let state = host.session.recording_state().await;
        match host.finish_observation_sensitive_attempt(state) {
            Ok(state) => ComputerUseRecordingHealth::from_state(true, &state, &policy),
            Err(_) => ComputerUseRecordingHealth::from_state(true, &Value::Null, &policy),
        }
    } else {
        ComputerUseRecordingHealth::from_state(false, &Value::Null, &policy)
    };
    // Close the preflight fence after the recording probe so an input
    // or exact-target transition cannot produce a mixed safe snapshot.
    target_probe_failed |= refresh_session_health_input_and_target(host).await;
    let action_evidence_epoch = host.session.action_evidence_epoch();
    let transition_sequence = host.input_events.latest_sequence();
    let interrupted = host.interrupted
        || host.session.execution_fence_interrupted()
        || host.session.execution_fence_failure().is_some();
    ComputerUseSessionHealth::evaluate(ComputerUseSessionHealthEvaluation {
        policy,
        input_state: host.input_events.current().clone(),
        target_state: host.input_events.target_state().clone(),
        recording,
        action_evidence_epoch,
        transition_sequence,
        state_changed_during_probe: session_health_state_changed(
            evidence_epoch_before,
            transition_sequence_before,
            action_evidence_epoch,
            transition_sequence,
        ),
        interrupted,
        target_probe_failed,
    })
}
