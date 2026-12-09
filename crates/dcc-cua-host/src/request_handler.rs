mod action_sequence;
mod browser_activation;
pub(crate) mod buddy;
mod capture_popup;
use super::*;
use crate::request_contract::*;
use zeroize::Zeroize;
mod capture_preparation;
mod confirmation_evidence;
mod desktop_session;
mod evidence_epoch;
pub(crate) mod native_menu;
pub(crate) mod request_timing;
mod session_helpers;
mod verification;
use crate::timing::{HostTimingPhase as Phase, measure_phase as timed};
pub(crate) use action_sequence::ActionSequenceParams;
pub(super) use capture_preparation::passive_preparation_snapshot_response;
pub(super) use capture_preparation::validate_snapshot_capture_diagnostics;
pub(crate) use confirmation_evidence::*;
pub(super) use evidence_epoch::*;
pub(super) use request_timing::handle_request_with_security_services;
pub(crate) use session_helpers::*;

async fn handle_request_inner(
    driver: &ComputerUseDriver,
    security_services: &HostSecurityServices,
    connection: &mut ConnectionSessions,
    snapshot_transport: &mut Option<SnapshotTransport>,
    desktop_shared_image: &mut Option<SharedImage>,
    cancellation_registry: &CancellationRegistry,
    request: Request,
) -> Result<(Value, Option<Vec<u8>>), HostError> {
    security_services.require_provider_transport_request(&request)?;
    if let Request::Hello(params) = &request {
        if snapshot_transport.is_some() {
            return Err(HostError::Protocol(
                "hello has already completed on this connection".into(),
            ));
        }
        let transport = SnapshotTransport::from_hello(params)?;
        connection.agent_name = params.client_name.clone();
        *snapshot_transport = Some(transport);
        return Ok((
            json!({
                "type": "hello",
                "protocol_version": HOST_PROTOCOL_VERSION,
                "connection_id": connection.connection_id,
                "client_name": params.client_name,
                "snapshot_transport": match transport {
                    SnapshotTransport::SharedMemory => "shared_memory",
                    SnapshotTransport::BinaryFrame => "binary_frame",
                },
                "capabilities": if security_services.extension_transport_only { vec!["browser_extension_native_messaging_v1", "browser_extension_mcp_transport_v1", "host_ping"] } else { host_capabilities(cursor_render_backend(
                    driver.upstream_cursor_renderer_enabled(),
                ) != "unavailable") },
            }),
            None,
        ));
    }
    let mode = snapshot_transport
        .ok_or_else(|| HostError::Protocol("hello is required before stateful requests".into()))?;
    let agent_name = connection.agent_name.clone();
    task_authorization_scope::enforce_task_authorized_method(connection, &request)?;
    // Buddy liveness probing/reconnect happens in the outer request boundary
    // (request_timing.rs), before the trusted-overlay PID scope is computed.
    let ConnectionSessions {
        connection_id,
        agent_name: _,
        windows: sessions,
        desktops: desktop_sessions,
        launches: launch_sessions,
        buddy: buddy_client,
        allow_buddy_reconnect: _,
        last_buddy_connect_attempt: _,
    } = connection;
    buddy::clear_trusted_overlay_pid_if_disconnected(buddy_client, connection_id);
    let request = match browser_extension::route_host_request(
        request,
        sessions,
        buddy_client,
        security_services,
    )
    .await
    {
        browser_extension::RoutedBrowserExtensionRequest::Unhandled(request) => *request,
        browser_extension::RoutedBrowserExtensionRequest::Handled(result) => return result,
    };
    match request {
        Request::Hello(_) => unreachable!(),
        Request::Ping {} => Ok((ping_response(), None)),
        Request::Doctor {} => Ok((driver.diagnostics().await, None)),
        Request::BrowserExtensionTransportBinding {}
        | Request::BrowserExtensionResidentBinding { .. }
        | Request::RegisterBrowserExtension { .. }
        | Request::BrowserExtensionNext { .. }
        | Request::CompleteBrowserExtension { .. }
        | Request::UnregisterBrowserExtension { .. }
        | Request::BrowserExtensionStatus { .. }
        | Request::BrowserExtensionCall { .. }
        | Request::BrowserExtensionPair { .. } => unreachable!("extension request was routed"),
        Request::InterruptAll {} => Ok((
            session_helpers::interrupt_all(
                driver,
                sessions,
                desktop_sessions,
                launch_sessions,
                buddy_client,
            )
            .await,
            None,
        )),
        Request::Cancel {
            session_id,
            task_grant_id,
            window_capability,
        } => Ok((
            cancel_wait(
                cancellation_registry,
                &session_id,
                &task_grant_id,
                &window_capability,
            )?,
            None,
        )),
        Request::CancelWindowWait { wait_id } => {
            Ok((cancel_window_wait(cancellation_registry, &wait_id)?, None))
        }
        Request::ListApps {} => {
            let apps = driver.list_apps().await?;
            Ok((json!({"type":"apps", "apps":apps}), None))
        }
        Request::ListTools {} => Ok((
            json!({"type":"tools", "tools":driver.list_tools().await?}),
            None,
        )),
        Request::ListWindows {
            app,
            pid,
            window_id,
            window_title,
            on_screen_only,
        } => Ok((
            list_windows_response(
                driver,
                app.as_deref(),
                pid,
                window_id,
                window_title.as_deref(),
                on_screen_only,
            )
            .await?,
            None,
        )),
        Request::WaitForWindow(request) => Ok((
            json!({"type":"window_ready", "result":timed(Phase::ConditionWait, driver.wait_for_window(&request)).await?}),
            None,
        )),
        Request::DesktopSnapshot {} => {
            desktop_session::handle_desktop_snapshot(
                driver,
                mode,
                desktop_shared_image,
                buddy_client,
            )
            .await
        }
        Request::ScreenSize {} => Ok((
            json!({"type":"screen_size", "result":driver.screen_size().await?}),
            None,
        )),
        Request::CursorPosition {} => Ok((
            json!({"type":"cursor_position", "result":driver.cursor_position().await?}),
            None,
        )),
        Request::OpenDesktopSession { session_id, grant } => {
            desktop_session::handle_open_desktop_session(
                driver,
                desktop_sessions,
                sessions.len() + desktop_sessions.len() + launch_sessions.len(),
                connection_id,
                &agent_name,
                session_id,
                grant,
                buddy_client,
            )
            .await
        }
        Request::DesktopSessionSnapshot {
            session_id,
            task_grant_id,
            desktop_capability,
        } => {
            desktop_session::handle_desktop_session_snapshot(
                desktop_sessions,
                mode,
                session_id,
                task_grant_id,
                desktop_capability,
                buddy_client,
            )
            .await
        }
        Request::ExecuteDesktopAction {
            session_id,
            task_grant_id,
            desktop_capability,
            observation_id,
            action,
            capture_after,
            post_snapshot_delay_ms,
        } => {
            desktop_session::handle_execute_desktop_action(
                security_services,
                desktop_sessions,
                mode,
                session_id,
                task_grant_id,
                desktop_capability,
                observation_id,
                action,
                capture_after,
                post_snapshot_delay_ms,
                buddy_client,
            )
            .await
        }
        Request::StopDesktopSession { session_id } => {
            desktop_session::handle_stop_desktop_session(
                desktop_sessions,
                connection_id,
                session_id,
                buddy_client,
            )
            .await
        }
        Request::LaunchApp {
            session_id,
            grant,
            launch,
        } => {
            if session_id.trim().is_empty() {
                return Err(HostError::Protocol(
                    "launch session_id must not be empty".into(),
                ));
            }
            if sessions.contains_key(&session_id) || launch_sessions.contains_key(&session_id) {
                return Err(HostError::Protocol("session already exists".into()));
            }
            ensure_connection_session_capacity(
                sessions.len() + desktop_sessions.len() + launch_sessions.len(),
            )?;
            grant.validate_identity()?;
            grant.reject_task_authorization("launch_app")?;
            if !grant.allow_app_launch {
                return Err(denied(
                    HostProtocolErrorCode::AppLaunchNotGranted,
                    "application launch",
                ));
            }
            let runtime_session_id = new_runtime_session_id("launch");
            buddy::emit_launch_progress(
                buddy_client,
                &session_id,
                &grant.application_label,
                None,
                dcc_buddy_protocol::BuddyStatus::Connecting,
                "Starting application",
            );
            let result = driver
                .launch_app_for_session(&launch, &runtime_session_id)
                .await;
            let result = match result {
                Ok(result) => result,
                Err(error) => {
                    buddy::emit_launch_failed(
                        buddy_client,
                        connection_id,
                        &session_id,
                        &grant.application_label,
                    );
                    return Err(error.into());
                }
            };
            let process_id = result["structuredContent"]["pid"]
                .as_u64()
                .and_then(|pid| u32::try_from(pid).ok());
            if let Some(process_id) = process_id {
                buddy::emit_launch_progress(
                    buddy_client,
                    &session_id,
                    &grant.application_label,
                    Some(process_id),
                    dcc_buddy_protocol::BuddyStatus::Connecting,
                    "Waiting for application window",
                );
                launch_sessions.insert(
                    session_id.clone(),
                    HostLaunchSession {
                        runtime_session_id,
                        task_grant_id: grant.task_grant_id.clone(),
                        application_label: grant.application_label.clone(),
                        process_id,
                    },
                );
            } else {
                let _ = driver.end_launch_session(&runtime_session_id).await;
                buddy::emit_session_end(buddy_client, connection_id, &session_id);
            }
            Ok((
                json!({
                    "type":"app_launched",
                    "session_id":session_id,
                    "task_grant_id":grant.task_grant_id,
                    "lifecycle_bound":process_id.is_some(),
                    "result":result,
                }),
                None,
            ))
        }
        Request::TerminateApp {
            session_id,
            task_grant_id,
            window_capability,
        } => {
            let result = {
                let host =
                    authorized_session(sessions, &session_id, &task_grant_id, &window_capability)
                        .await?;
                if !host.allow_app_terminate {
                    return Err(denied(
                        HostProtocolErrorCode::AppTerminateNotGranted,
                        "application termination",
                    ));
                }
                let result = host.session.terminate_app().await;
                host.finish_observation_sensitive_attempt(result)?
            };
            sessions.remove(&session_id);
            buddy::emit_session_end(buddy_client, connection_id, &session_id);
            Ok((
                json!({
                    "type":"app_terminated",
                    "session_id":session_id,
                    "result":result,
                }),
                None,
            ))
        }
        Request::ClipboardRead {
            session_id,
            task_grant_id,
            window_capability,
            include_text,
        } => {
            let host =
                authorized_session(sessions, &session_id, &task_grant_id, &window_capability)
                    .await?;
            if !host.allow_clipboard_read {
                return Err(denied(
                    HostProtocolErrorCode::ClipboardReadNotGranted,
                    "clipboard read",
                ));
            }
            let result = host.session.clipboard_read(include_text).await;
            let result = host.finish_observation_sensitive_attempt(result)?;
            Ok((
                json!({"type":"clipboard_read", "session_id":session_id, "result":result}),
                None,
            ))
        }
        Request::ClipboardCaptureSecret {
            session_id,
            task_grant_id,
            window_capability,
            observation_id,
            secret_handle,
        } => {
            let host =
                authorized_session(sessions, &session_id, &task_grant_id, &window_capability)
                    .await?;
            let response = capture_clipboard_secret(
                host,
                security_services,
                BoundSecretRequest::new(&session_id, &task_grant_id, &window_capability),
                &observation_id,
                &secret_handle,
            )
            .await;
            Ok((response?, None))
        }
        Request::ClipboardWrite {
            session_id,
            task_grant_id,
            window_capability,
            write,
        } => {
            let host =
                authorized_session(sessions, &session_id, &task_grant_id, &window_capability)
                    .await?;
            if !host.allow_clipboard_write {
                return Err(denied(
                    HostProtocolErrorCode::ClipboardWriteNotGranted,
                    "clipboard write",
                ));
            }
            let result = host.session.clipboard_write(&write).await;
            let result = host.finish_observation_sensitive_attempt(result)?;
            Ok((
                json!({"type":"clipboard_written", "session_id":session_id, "result":result}),
                None,
            ))
        }
        Request::CapturePreparationBegin(params) => {
            capture_preparation::begin(sessions, params).await
        }
        Request::CapturePreparationState(params) => {
            capture_preparation::state(sessions, params).await
        }
        Request::CapturePreparationStop(params) => {
            capture_preparation::stop(sessions, params).await
        }
        Request::CapturePreparationSnapshot(params) => {
            capture_preparation::snapshot(sessions, mode, params, buddy_client).await
        }
        Request::RecordingStart {
            session_id,
            task_grant_id,
            window_capability,
            request,
        } => {
            let host =
                authorized_session(sessions, &session_id, &task_grant_id, &window_capability)
                    .await?;
            if !host.allow_recording {
                return Err(denied(
                    HostProtocolErrorCode::RecordingNotGranted,
                    "recording",
                ));
            }
            let result = host.session.recording_start(&request).await;
            let result = host.finish_observation_sensitive_attempt(result)?;
            Ok((
                json!({"type":"recording_started", "session_id":session_id, "result":result}),
                None,
            ))
        }
        Request::RecordingStop {
            session_id,
            task_grant_id,
            window_capability,
        } => {
            let host =
                authorized_session(sessions, &session_id, &task_grant_id, &window_capability)
                    .await?;
            if !host.allow_recording {
                return Err(denied(
                    HostProtocolErrorCode::RecordingNotGranted,
                    "recording",
                ));
            }
            let result = host.session.recording_stop().await;
            let result = host.finish_observation_sensitive_attempt(result)?;
            Ok((
                json!({"type":"recording_stopped", "session_id":session_id, "result":result}),
                None,
            ))
        }
        Request::RecordingState {
            session_id,
            task_grant_id,
            window_capability,
        } => {
            let host =
                authorized_session(sessions, &session_id, &task_grant_id, &window_capability)
                    .await?;
            if !host.allow_recording {
                return Err(denied(
                    HostProtocolErrorCode::RecordingNotGranted,
                    "recording",
                ));
            }
            let result = host.session.recording_state().await;
            let result = host.finish_observation_sensitive_attempt(result)?;
            Ok((
                json!({"type":"recording_state", "session_id":session_id, "result":result}),
                None,
            ))
        }
        Request::LiveObservationStart {
            session_id,
            task_grant_id,
            window_capability,
            request,
        } => {
            let host =
                authorized_session(sessions, &session_id, &task_grant_id, &window_capability)
                    .await?;
            if !host.allow_live_observation {
                return Err(HostError::Protocol(
                    "live observation is not granted".into(),
                ));
            }
            let result = host.session.start_live_observation(&request).await;
            let result = host.finish_observation_sensitive_attempt(result)?;
            host.invalidate_observations();
            Ok((
                json!({"type":"live_observation_started", "session_id":session_id, "result":result}),
                None,
            ))
        }
        Request::LiveObservationState {
            session_id,
            task_grant_id,
            window_capability,
        } => {
            let host =
                authorized_session(sessions, &session_id, &task_grant_id, &window_capability)
                    .await?;
            if !host.allow_live_observation {
                return Err(HostError::Protocol(
                    "live observation is not granted".into(),
                ));
            }
            let result = host.session.live_observation_state();
            Ok((
                json!({"type":"live_observation_state", "session_id":session_id, "result":result}),
                None,
            ))
        }
        Request::LiveObservationStop {
            session_id,
            task_grant_id,
            window_capability,
        } => {
            let host =
                authorized_session(sessions, &session_id, &task_grant_id, &window_capability)
                    .await?;
            if !host.allow_live_observation {
                return Err(HostError::Protocol(
                    "live observation is not granted".into(),
                ));
            }
            let result = host.session.stop_live_observation().await;
            host.invalidate_observations();
            Ok((
                json!({"type":"live_observation_stopped", "session_id":session_id, "result":result}),
                None,
            ))
        }
        Request::OpenSession {
            session_id,
            mut grant,
            activate_before,
            indicator_motion,
            idle_timeout_ms,
        } => {
            if sessions.contains_key(&session_id) {
                return Err(HostError::Protocol("session already exists".into()));
            }
            grant.validate_identity()?;
            if !(MIN_SESSION_IDLE_TIMEOUT_MS..=MAX_SESSION_IDLE_TIMEOUT_MS)
                .contains(&idle_timeout_ms)
            {
                return Err(HostError::Protocol(format!(
                    "idle_timeout_ms must be between {MIN_SESSION_IDLE_TIMEOUT_MS} and {MAX_SESSION_IDLE_TIMEOUT_MS}"
                )));
            }
            let launched = launch_sessions.get(&session_id).cloned();
            if launched.is_none() {
                ensure_connection_session_capacity(
                    sessions.len() + desktop_sessions.len() + launch_sessions.len(),
                )?;
            }
            if let Some(launched) = &launched {
                bind_launched_process(launched, &mut grant)?;
            }
            let allow_restore_activate = restore_activate_available(&grant);
            let capability = grant
                .task_authorization_window_capability
                .clone()
                .unwrap_or_else(|| format!("cua-window-{}", Uuid::new_v4()));
            let preauthorized = crate::task_authorization_scope::preauthorize_task_session(
                security_services,
                connection_id,
                &grant,
                &session_id,
                &capability,
                activate_before,
            )
            .await?;
            let browser = task_browser_session(&preauthorized)?;
            let runtime_session_id = launched
                .as_ref()
                .map(|session| session.runtime_session_id.clone())
                .unwrap_or_else(|| new_runtime_session_id("window"));
            let start_request = ComputerUseSessionStartRequest {
                activate_before,
                indicator_motion,
            };
            let buddy_owns_cursor = buddy_client.is_connected();
            let (mut session, started) = timed(
                Phase::SessionPreparation,
                start_granted_window_session(
                    driver,
                    &grant,
                    launched.as_ref(),
                    &agent_name,
                    &runtime_session_id,
                    &start_request,
                    preauthorized.as_ref().and_then(|lease| {
                        security_services
                            .task_authorization_host
                            .as_ref()?
                            .native_target_authorization(lease)
                    }),
                    buddy_owns_cursor,
                ),
            )
            .await?;
            #[cfg(any(target_os = "linux", target_os = "macos"))]
            enable_granted_pixel_input(
                &grant,
                preauthorized.as_ref(),
                security_services,
                &mut session,
            )
            .await?;
            let Some(target) = session.target() else {
                let _ = session.stop().await;
                return Err(HostError::Protocol("CUA did not return a target".into()));
            };
            let input_target = match input_target_from_cua(&session_id, &target) {
                Ok(target) => target,
                Err(error) => {
                    let _ = session.stop().await;
                    return Err(error);
                }
            };
            let (target_process_id, target_window_handle) =
                (input_target.process_id, input_target.window_handle);
            let task_authorization =
                match crate::task_authorization_scope::finalize_task_session_authorization(
                    security_services,
                    connection_id,
                    &grant,
                    &session_id,
                    &capability,
                    ConfirmationWindowIdentity {
                        process_id: target_process_id,
                        window_handle: target_window_handle,
                    },
                    preauthorized,
                )
                .await
                {
                    Ok(lease) => lease,
                    Err(error) => {
                        let _ = session.stop().await;
                        return Err(error);
                    }
                };
            let showcase = prepare_granted_session_recording(
                security_services,
                &grant,
                task_authorization.as_ref(),
                &mut session,
            )
            .await?;
            let buddy_owns_cursor = buddy::attach_open_window(
                connection,
                &mut session,
                &input_target,
                &target,
                task_authorization.is_some(),
            )
            .await?;
            let status = session.status();
            let marker = status["marker"].clone();
            let banner = status["banner"].clone();
            let upstream_session = status["upstream_session"].clone();
            let cursor = json!({
                "visible": marker["visible"],
                "shape": if buddy_owns_cursor { "dcc_buddy" } else { "mouse_pointer" },
                "theme": started["cursor_theme"],
                "render_backend": if buddy_owns_cursor {
                    "dcc-buddy"
                } else {
                    cursor_render_backend(driver.upstream_cursor_renderer_enabled())
                },
                "motion_backend": if buddy_owns_cursor { "dcc-buddy" } else { "cua-driver-sdk" },
            });
            connection.launches.remove(&session_id);
            let (input_readiness, observed_at) = crate::session_events::input_readiness_sample();
            let input_events =
                crate::session_events::SessionInputEventQueue::new_with_restore_capability(
                    input_target,
                    input_readiness,
                    dcc_cua_core::ComputerUseTargetAvailability::from_window_state(&target),
                    allow_restore_activate,
                    observed_at,
                );
            let initial_input_state = input_events.current().clone();
            let initial_target_state = input_events.target_state().clone();
            let initial_sequence = input_events.latest_sequence();
            let synchronized_action_evidence_epoch = session.action_evidence_epoch();
            connection.windows.insert(
                session_id.clone(),
                HostSession {
                    extension_observation: None,
                    runtime_session_id,
                    target_process_id,
                    target_window_handle,
                    task_grant_id: grant.task_grant_id,
                    observation_mode: grant.observation_mode,
                    allow_raw_input: grant.allow_raw_input,
                    allow_app_terminate: grant.allow_app_terminate,
                    allow_clipboard_read: grant.allow_clipboard_read,
                    allow_clipboard_write: grant.allow_clipboard_write,
                    allow_recording: grant.allow_recording,
                    allow_live_observation: grant.allow_live_observation,
                    allow_browser_input: grant.allow_browser_input,
                    allow_browser_extension: grant.allow_browser_extension,
                    _resident_extension_binding: (grant.allow_browser_extension
                        && target_process_id != 0
                        && target_window_handle != 0)
                        .then(|| {
                            crate::browser_extension::register_resident_extension_binding(
                                session_id.clone(),
                                target_process_id,
                                target_window_handle,
                                capability.clone(),
                            )
                        }),
                    allow_browser_prepare: grant.allow_browser_prepare,
                    allowed_browser_origins: grant.allowed_browser_origins,
                    allow_browser_download: grant.allow_browser_download,
                    allow_native_tool: grant.allow_native_tool,
                    allow_menu_invoke: grant.allow_menu_invoke,
                    allow_session_escalation: grant.allow_session_escalation,
                    allow_trusted_confirmation: grant.allow_trusted_confirmation,
                    task_authorization: task_authorization.clone(),
                    task_authorization_host: security_services.task_authorization_host.clone(),
                    allow_restore_activate,
                    capability: capability.clone(),
                    interrupted: false,
                    session,
                    synchronized_action_evidence_epoch,
                    browser_evidence_epoch: None,
                    browser,
                    latest_observation_id: None,
                    latest_accessibility_state_id: None,
                    latest_accessibility_root: None,
                    latest_shared_image: None,
                    latest_preparation_image: None,
                    input_events,
                    idle_timeout: Duration::from_millis(idle_timeout_ms),
                    last_activity: Instant::now(),
                },
            );
            let mut response = json!({
                "type": "session_opened",
                "session_id": session_id,
                "window_capability": capability,
                "observation_mode": grant.observation_mode,
                "target": target_wire(&target),
                "marker": marker,
                "banner": banner,
                "upstream_session": upstream_session,
                "cursor": cursor,
                "showcase": showcase,
                "input_state": initial_input_state,
                "target_state": initial_target_state,
                "latest_sequence": initial_sequence,
                "idle_timeout_ms": idle_timeout_ms,
            });
            if let Some(owned_browser) = started.get("owned_browser") {
                response["owned_browser"] = owned_browser.clone();
            }
            if let Some(authorization) = task_authorization {
                response["task_authorization"] = task_authorization_response(authorization);
            }
            if let Some(activation) = started.get("activation") {
                response["activation"] = activation.clone();
            }
            Ok((response, None))
        }
        Request::GetWindowState {
            session_id,
            task_grant_id,
            window_capability,
        } => {
            let host =
                authorized_session(sessions, &session_id, &task_grant_id, &window_capability)
                    .await?;
            let state = if host.require_native_menu_dismiss_grant(&session_id).is_ok() {
                host.session.native_window_state_for_menu_dismiss().await
            } else if !cfg!(target_os = "linux")
                && host.observation_mode == crate::TaskObservationMode::PixelsOnly
            {
                host.session.native_window_state_for_frame().await
            } else {
                host.session.window_state().await
            };
            let state = host.finish_observation_sensitive_attempt(state)?;
            Ok((
                observed_window_state_response(host, &session_id, state),
                None,
            ))
        }
        Request::ChangeWindowState {
            session_id,
            task_grant_id,
            window_capability,
            operation,
            window_state_id,
        } => {
            let mutation_generation = interrupt_generation();
            let host =
                authorized_session(sessions, &session_id, &task_grant_id, &window_capability)
                    .await?;
            if matches!(operation, WindowOperation::DismissMenu) {
                return native_menu::dismiss_menu(
                    host,
                    &session_id,
                    window_state_id.as_deref(),
                    mutation_generation,
                )
                .await;
            }
            native_menu::validate_other_operation(host, &operation, window_state_id.as_deref())?;
            let _input_turn = RAW_INPUT_QUEUE.lock().await;
            let (operation, result) = match operation {
                WindowOperation::Activate => {
                    let result = host.session.activate().await;
                    let result = host.finish_observation_sensitive_attempt(result);
                    let result =
                        finish_window_mutation_attempt(result, || host.invalidate_observations())?;
                    ("activate", result)
                }
                WindowOperation::RestoreActivate => {
                    if !host.allow_restore_activate {
                        return Err(HostError::ComputerUse(ComputerUseError::new(
                            ComputerUseErrorCode::InvalidTarget,
                            "restore_activate requires an exact process_id and window_handle grant binding",
                        )));
                    }
                    let result = host.session.restore_activate().await;
                    let result = host.finish_observation_sensitive_attempt(result);
                    let result =
                        finish_window_mutation_attempt(result, || host.invalidate_observations());
                    let availability = host.session.target_availability().await;
                    if let Ok(availability) =
                        host.finish_observation_sensitive_attempt(availability)
                    {
                        host.observe_target_availability(availability);
                    }
                    ("restore_activate", result?)
                }
                WindowOperation::Close => {
                    if !host.allow_trusted_confirmation {
                        return Err(HostError::ComputerUse(ComputerUseError::new(
                            ComputerUseErrorCode::InvalidAction,
                            "close requires explicit trusted action-time confirmation",
                        )));
                    }
                    let result = host.session.close_window().await;
                    let result = host.finish_observation_sensitive_attempt(result);
                    let result =
                        finish_window_mutation_attempt(result, || host.invalidate_observations())?;
                    return Ok((
                        window_state_changed_response(
                            &session_id,
                            "close",
                            json!({"exists": false}),
                            result,
                        ),
                        None,
                    ));
                }
                WindowOperation::DismissMenu => {
                    unreachable!("dismiss_menu has its purpose-bound dispatch above")
                }
            };
            let state = host.session.window_state().await;
            let state = host.finish_observation_sensitive_attempt(state)?;
            host.observe_target_state(&state);
            Ok((
                window_state_changed_response(&session_id, operation, state, result),
                None,
            ))
        }
        Request::MinimizeWindow {
            session_id,
            task_grant_id,
            window_capability,
            observation_id,
        } => {
            let host =
                authorized_session(sessions, &session_id, &task_grant_id, &window_capability)
                    .await?;
            host.require_latest_observation(&observation_id)?;
            host.require_minimize_grant(&session_id)?;
            let _input_turn = RAW_INPUT_QUEUE.lock().await;
            revalidate_queued_window_mutation(host).await?;
            let result = host.session.minimize_window(&observation_id).await;
            let result = host.finish_observation_sensitive_attempt(result);
            let result = finish_window_mutation_attempt(result, || host.invalidate_observations())?;
            let state = host.session.window_state().await;
            let state = host.finish_observation_sensitive_attempt(state)?;
            host.observe_target_state(&state);
            Ok((
                window_state_changed_response(&session_id, "minimize", state, result),
                None,
            ))
        }
        Request::SetWindowFrame {
            session_id,
            task_grant_id,
            window_capability,
            window_state_id,
            frame,
        } => {
            let mutation_generation = interrupt_generation();
            let host =
                authorized_session(sessions, &session_id, &task_grant_id, &window_capability)
                    .await?;
            if host.observation_mode == crate::TaskObservationMode::PixelsOnly {
                // This branch consumes its trusted metadata even if a queued
                // request is refused. It never falls back to the legacy route.
                let prior_epoch = host.session.action_evidence_epoch();
                let result = async {
                    host.require_window_frame_grant(&session_id)?;
                    let state_id = window_state_id.as_deref().filter(|id| !id.is_empty() && id.len() <= 128)
                        .ok_or_else(|| HostError::ComputerUse(ComputerUseError::new(
                            ComputerUseErrorCode::StaleObservation,
                            "set_window_frame requires a fresh native window_state_id",
                        )))?;
                    let _input_turn = RAW_INPUT_QUEUE.lock().await;
                    revalidate_queued_window_mutation(host).await?;
                    ensure_session_not_interrupted(host).await?;
                    if interrupt_generation() != mutation_generation {
                        return Err(HostError::ComputerUse(ComputerUseError::new(
                            ComputerUseErrorCode::UserInterrupted,
                            "frame mutation was interrupted while awaiting its trusted queue or lease",
                        )));
                    }
                    host.require_window_frame_grant(&session_id)?;
                    let result = host.session.set_window_frame_from_native_state(state_id, &frame).await;
                    host.finish_observation_sensitive_attempt(result).map_err(HostError::from)
                }.await.map_err(native_frame_pre_dispatch_failure);
                if host.session.action_evidence_epoch() == prior_epoch {
                    host.session.invalidate_action_observations();
                }
                host.invalidate_observations();
                let result = result?;
                let state = result["state"].clone();
                host.observe_target_state(&state);
                return Ok((
                    json!({
                        "type":"window_frame_set", "session_id":session_id,
                        "result":result, "state":state,
                    }),
                    None,
                ));
            }
            if window_state_id.is_some() {
                return Err(HostError::ComputerUse(ComputerUseError::new(
                    ComputerUseErrorCode::InvalidAction,
                    "native window_state_id is reserved for explicit pixels_only frame mutations",
                )));
            }
            frame.validate()?;
            let _input_turn = RAW_INPUT_QUEUE.lock().await;
            let result = host.session.set_window_frame(&frame).await;
            let result = host.finish_observation_sensitive_attempt(result);
            let result = finish_window_mutation_attempt(result, || host.invalidate_observations())?;
            Ok((
                json!({
                    "type":"window_frame_set",
                    "session_id":session_id,
                    "result":result,
                }),
                None,
            ))
        }
        Request::InvokeMenu {
            session_id,
            task_grant_id,
            window_capability,
            request,
        } => {
            request.validate()?;
            let host =
                authorized_session(sessions, &session_id, &task_grant_id, &window_capability)
                    .await?;
            if !host.allow_menu_invoke {
                return Err(denied(
                    HostProtocolErrorCode::MenuInvokeNotGranted,
                    "native menu invocation",
                ));
            }
            let _input_turn = RAW_INPUT_QUEUE.lock().await;
            let result = host.session.invoke_menu(&request).await;
            let result = host.finish_observation_sensitive_attempt(result);
            let result = finish_window_mutation_attempt(result, || host.invalidate_observations())?;
            Ok((
                json!({
                    "type":"menu_invoked",
                    "session_id":session_id,
                    "result":result,
                }),
                None,
            ))
        }
        Request::Snapshot {
            session_id,
            task_grant_id,
            window_capability,
            max_depth,
            max_nodes,
            activate_before,
            capture_diagnostics,
            native_capture_popup_window_handles,
        } => {
            let host =
                authorized_session(sessions, &session_id, &task_grant_id, &window_capability)
                    .await?;
            validate_snapshot_capture_diagnostics(host.observation_mode, capture_diagnostics)?;
            if host.observation_mode == TaskObservationMode::PixelsOnly && activate_before {
                return Err(HostError::Protocol(
                    "pixels_only snapshot cannot activate the target; use an explicitly authorized change_window_state method".into(),
                ));
            }
            let activation = if activate_before {
                let activation = host.session.activate().await;
                Some(host.finish_observation_sensitive_attempt(activation)?)
            } else {
                None
            };
            let (screenshot, overlays, mut popup_observation) = capture_popup::capture_snapshot(
                host,
                &session_id,
                &native_capture_popup_window_handles,
                capture_diagnostics,
                max_nodes,
                max_depth,
                buddy_client,
            )
            .await?;
            let observation_id = screenshot.observation.observation_id.clone();
            let accessibility = screenshot.accessibility;
            host.record_snapshot_observation(observation_id.clone(), &accessibility);
            let node_count = accessibility["elements"].as_array().map_or(0, Vec::len);
            let target = json!({
                "process_id": screenshot.observation.process_id,
                "window_handle": screenshot.observation.window_handle,
                "window_title": screenshot.observation.window_title,
            });
            let prepared = match action_response::snapshot_image_transport(
                screenshot.data,
                &screenshot.observation,
                overlays,
                &mut popup_observation,
                mode,
                &mut host.latest_shared_image,
            ) {
                Ok(prepared) => prepared,
                Err(error) => {
                    host.invalidate_observations();
                    return Err(error);
                }
            };
            let mut response = json!({
                "type": "snapshot",
                "observation_id": observation_id,
                "accessibility_state_id": host.latest_accessibility_state_id,
                "observation_mode": host.observation_mode,
                "target": target,
                "coordinate_space": screenshot.observation.coordinate_space(),
                "observation": screenshot.observation,
                "root": accessibility,
                "node_count": node_count,
                "image": prepared.primary,
                "activation": activation,
            });
            if !prepared.attachments.is_empty() {
                response["attachments"] = json!(prepared.attachments);
                response["native_capture_popup_observation"] = popup_observation;
            }
            Ok((response, prepared.attachment))
        }
        Request::Zoom {
            session_id,
            task_grant_id,
            window_capability,
            request,
        } => {
            let host =
                authorized_session(sessions, &session_id, &task_grant_id, &window_capability)
                    .await?;
            let observation_id = request.observation_id.clone();
            let result = host.session.zoom(&request).await;
            let result = host.finish_observation_sensitive_attempt(result)?;
            let (mut response, attachment) = native_tool_response_with_transport(
                Some(&session_id),
                "zoom",
                result,
                mode,
                &mut host.latest_shared_image,
            )?;
            response["type"] = Value::String("zoom".into());
            response["observation_id"] = Value::String(observation_id);
            Ok((response, attachment))
        }
        Request::AccessibilitySnapshot {
            session_id,
            task_grant_id,
            window_capability,
            max_depth,
            max_nodes,
            scope,
            diff,
            disable_diff,
        } => {
            let host =
                authorized_session(sessions, &session_id, &task_grant_id, &window_capability)
                    .await?;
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
            let root = timed(
                Phase::Snapshot,
                host.session
                    .accessibility_snapshot_with_options(max_nodes, max_depth, options),
            )
            .await;
            let root = host.finish_observation_sensitive_attempt(root)?;
            let observation_id = host
                .session
                .latest_observation_id()
                .ok_or_else(|| {
                    HostError::Protocol("accessibility snapshot returned no observation".into())
                })?
                .to_owned();
            let state_id = observation_id.clone();
            host.latest_observation_id = Some(observation_id.clone());
            host.latest_accessibility_state_id = Some(state_id.clone());
            // Diff projections omit unchanged nodes; keep the full tree for
            // semantic authorization and follow-up actions.
            host.latest_accessibility_root = host
                .session
                .latest_full_accessibility_root()
                .cloned()
                .or_else(|| Some(root.clone()));
            let target = host
                .session
                .target()
                .ok_or_else(|| HostError::Protocol("CUA did not return a target".into()))?;
            Ok((
                json!({
                    "type":"accessibility_snapshot",
                    "observation_id":observation_id,
                    "accessibility_state_id":state_id,
                    "target":target_wire(&target),
                    "document_title":root["document_title"].clone(),
                    "document_url":root["document_url"].clone(),
                    "focused_element":root["focused_element"].clone(),
                    "selected_elements":root["selected_elements"].clone(),
                    "snapshot_scope":root["snapshot_scope"].clone(),
                    "root":root,
                    "node_count":root["elements"].as_array().map_or(0, Vec::len),
                }),
                None,
            ))
        }
        Request::VerifyState {
            session_id,
            task_grant_id,
            window_capability,
            expect,
            timeout_ms,
            stable_samples,
            include_screenshot,
        } => {
            let host =
                authorized_session(sessions, &session_id, &task_grant_id, &window_capability)
                    .await?;
            verification::verify(
                host,
                &session_id,
                mode,
                expect,
                timeout_ms,
                stable_samples,
                include_screenshot,
            )
            .await
        }
        Request::CallTool {
            session_id,
            task_grant_id,
            window_capability,
            tool,
            arguments,
        } => {
            let host =
                authorized_session(sessions, &session_id, &task_grant_id, &window_capability)
                    .await?;
            if !host.allow_native_tool {
                return Err(denied(
                    HostProtocolErrorCode::NativeToolNotGranted,
                    "native CUA tool calls",
                ));
            }
            let result = host.session.call_tool(&tool, arguments).await;
            let result = host.finish_observation_sensitive_attempt(result)?;
            native_tool_response_with_transport(
                Some(&session_id),
                &tool,
                result,
                mode,
                &mut host.latest_shared_image,
            )
        }
        Request::CallGlobalTool {
            grant,
            tool,
            arguments,
        } => {
            grant.validate_identity()?;
            grant.reject_task_authorization("call_global_tool")?;
            if !grant.allow_native_tool {
                return Err(denied(
                    HostProtocolErrorCode::NativeToolNotGranted,
                    "global native CUA tool calls",
                ));
            }
            let result = driver.call_global_tool(&tool, arguments).await?;
            native_tool_response_with_transport(None, &tool, result, mode, desktop_shared_image)
        }
        Request::BrowserSnapshot {
            session_id,
            task_grant_id,
            window_capability,
            request,
        } => {
            let host =
                authorized_session(sessions, &session_id, &task_grant_id, &window_capability)
                    .await?;
            let observe = buddy::ObserveGuard::begin(
                buddy_client,
                &session_id,
                Some(buddy::host_target_ref(host)),
            );
            let result = host.browser.snapshot(&mut host.session, request).await;
            let publishes_snapshot_evidence = result
                .as_ref()
                .is_ok_and(|result| result.publishes_snapshot_evidence());
            let result = host.finish_browser_snapshot_attempt(result, publishes_snapshot_evidence);
            if let Some(guard) = observe {
                guard.finish(result.is_ok());
            }
            let result = result?;
            browser_response(
                "browser_snapshot",
                session_id,
                result,
                mode,
                &mut host.latest_shared_image,
            )
        }
        Request::BrowserPrepare {
            session_id,
            task_grant_id,
            window_capability,
            request,
        } => {
            let host =
                authorized_session(sessions, &session_id, &task_grant_id, &window_capability)
                    .await?;
            if !host.allow_browser_prepare {
                return Err(denied(
                    HostProtocolErrorCode::BrowserPrepareNotGranted,
                    "browser preparation",
                ));
            }
            let result = host.browser.prepare(&mut host.session, request).await;
            let result = host.finish_observation_sensitive_attempt(result)?;
            browser_response(
                "browser_prepared",
                session_id,
                result,
                mode,
                &mut host.latest_shared_image,
            )
        }
        Request::BrowserNavigate {
            session_id,
            task_grant_id,
            window_capability,
            request,
        } => {
            let host =
                authorized_session(sessions, &session_id, &task_grant_id, &window_capability)
                    .await?;
            if !host.allow_browser_input {
                return Err(denied(
                    HostProtocolErrorCode::BrowserInputNotGranted,
                    "browser input",
                ));
            }
            let origin = exact_http_origin(&request.url)?;
            host.require_allowed_browser_origin(&origin)?;
            let interaction = buddy::InteractionGuard::begin_browser_navigate(
                buddy_client,
                &session_id,
                buddy::host_target_ref(host),
                &request.url,
            );
            let result = host.browser.navigate(&mut host.session, request).await;
            let result = host.finish_observation_sensitive_attempt(result);
            if let Some(guard) = interaction {
                guard.finish(result.is_ok());
            }
            let result = result?;
            browser_response(
                "browser_navigated",
                session_id,
                result,
                mode,
                &mut host.latest_shared_image,
            )
        }
        Request::BrowserActivateTab {
            session_id,
            task_grant_id,
            window_capability,
            request,
        } => {
            browser_activation::activate_tab(
                sessions,
                session_id,
                task_grant_id,
                window_capability,
                request,
                mode,
            )
            .await
        }
        Request::BrowserClick {
            session_id,
            task_grant_id,
            window_capability,
            request,
        } => {
            let host =
                authorized_session(sessions, &session_id, &task_grant_id, &window_capability)
                    .await?;
            if !host.allow_browser_input {
                return Err(denied(
                    HostProtocolErrorCode::BrowserInputNotGranted,
                    "browser input",
                ));
            }
            host.require_current_browser_evidence_epoch()?;
            host.require_current_allowed_browser_origin()?;
            let interaction = buddy::InteractionGuard::begin_browser_click(
                buddy_client,
                &session_id,
                buddy::host_target_ref(host),
                &request,
            );
            let result = host.browser.click(&mut host.session, request).await;
            let result = host.finish_observation_sensitive_attempt(result);
            if let Some(guard) = interaction {
                guard.finish(result.is_ok());
            }
            let result = result?;
            browser_response(
                "browser_clicked",
                session_id,
                result,
                mode,
                &mut host.latest_shared_image,
            )
        }
        Request::BrowserType {
            session_id,
            task_grant_id,
            window_capability,
            request,
        } => {
            let host =
                authorized_session(sessions, &session_id, &task_grant_id, &window_capability)
                    .await?;
            if !host.allow_browser_input {
                return Err(denied(
                    HostProtocolErrorCode::BrowserInputNotGranted,
                    "browser input",
                ));
            }
            host.require_current_browser_evidence_epoch()?;
            host.require_current_allowed_browser_origin()?;
            let browser_element_ref = request.element_ref.clone();
            let browser_text_len = request.text.as_deref().map_or(0, |s| s.chars().count());
            let request = match resolve_browser_type_request(
                host,
                security_services,
                BoundSecretRequest::new(&session_id, &task_grant_id, &window_capability),
                request,
            )
            .await?
            {
                BrowserTypeResolution::Resolved(request) => request,
                BrowserTypeResolution::Refused(response) => return Ok((response, None)),
            };
            let interaction = buddy::InteractionGuard::begin_browser_type(
                buddy_client,
                &session_id,
                buddy::host_target_ref(host),
                browser_element_ref,
                browser_text_len,
            );
            let result = host.browser.type_text(&mut host.session, request).await;
            let result = host.finish_observation_sensitive_attempt(result);
            if let Some(guard) = interaction {
                guard.finish(result.is_ok());
            }
            let result = result?;
            browser_response(
                "browser_typed",
                session_id,
                result,
                mode,
                &mut host.latest_shared_image,
            )
        }
        Request::BrowserPointer {
            session_id,
            task_grant_id,
            window_capability,
            request,
        } => {
            let host =
                authorized_session(sessions, &session_id, &task_grant_id, &window_capability)
                    .await?;
            if !host.allow_browser_input {
                return Err(denied(
                    HostProtocolErrorCode::BrowserInputNotGranted,
                    "browser input",
                ));
            }
            host.require_current_browser_evidence_epoch()?;
            host.require_current_allowed_browser_origin()?;
            let interaction = buddy::InteractionGuard::begin_browser_pointer(
                buddy_client,
                &session_id,
                buddy::host_target_ref(host),
                &request,
            );
            let result = host.browser.pointer(&mut host.session, request).await;
            let result = host.finish_observation_sensitive_attempt(result);
            if let Some(guard) = interaction {
                guard.finish(result.is_ok());
            }
            let result = result?;
            browser_response(
                "browser_pointer_completed",
                session_id,
                result,
                mode,
                &mut host.latest_shared_image,
            )
        }
        Request::BrowserSetInputFiles {
            session_id,
            task_grant_id,
            window_capability,
            request,
        } => {
            let host =
                authorized_session(sessions, &session_id, &task_grant_id, &window_capability)
                    .await?;
            if !host.allow_browser_input {
                return Err(denied(
                    HostProtocolErrorCode::BrowserInputNotGranted,
                    "browser input",
                ));
            }
            host.require_current_browser_evidence_epoch()?;
            host.require_current_allowed_browser_origin()?;
            let result = host
                .browser
                .set_input_files(&mut host.session, request)
                .await;
            let result = host.finish_observation_sensitive_attempt(result)?;
            browser_response(
                "browser_files_uploaded",
                session_id,
                result,
                mode,
                &mut host.latest_shared_image,
            )
        }
        Request::BrowserDownload {
            session_id,
            task_grant_id,
            window_capability,
            request,
        } => {
            let host =
                authorized_session(sessions, &session_id, &task_grant_id, &window_capability)
                    .await?;
            if !host.allow_browser_download {
                return Err(denied(
                    HostProtocolErrorCode::BrowserDownloadNotGranted,
                    "browser download",
                ));
            }
            host.require_current_browser_evidence_epoch()?;
            host.require_current_allowed_browser_origin()?;
            let result = host.browser.download(&mut host.session, request).await;
            let result = host.finish_observation_sensitive_attempt(result)?;
            browser_response(
                "browser_downloaded",
                session_id,
                result,
                mode,
                &mut host.latest_shared_image,
            )
        }
        Request::BrowserDialog {
            session_id,
            task_grant_id,
            window_capability,
            request,
        } => {
            let host =
                authorized_session(sessions, &session_id, &task_grant_id, &window_capability)
                    .await?;
            if !host.allow_browser_input {
                return Err(denied(
                    HostProtocolErrorCode::BrowserInputNotGranted,
                    "browser input",
                ));
            }
            host.require_current_allowed_browser_origin()?;
            let result = host.browser.dialog(&mut host.session, request).await;
            let result = host.finish_observation_sensitive_attempt(result)?;
            browser_response(
                "browser_dialog_completed",
                session_id,
                result,
                mode,
                &mut host.latest_shared_image,
            )
        }
        Request::Find {
            session_id,
            task_grant_id,
            window_capability,
            query,
        } => {
            let max_results = query.validate()?;
            let host =
                authorized_session(sessions, &session_id, &task_grant_id, &window_capability)
                    .await?;
            host.refresh_input_readiness();
            let availability = host.session.target_availability().await;
            finish_target_sensitive_cached_read(host, availability)?;
            let root = host.latest_accessibility_root.as_ref().ok_or_else(|| {
                HostError::ComputerUse(ComputerUseError::new(
                    ComputerUseErrorCode::StaleObservation,
                    "take a snapshot before finding accessibility elements",
                ))
            })?;
            let state_id = host.latest_accessibility_state_id.clone().ok_or_else(|| {
                HostError::ComputerUse(ComputerUseError::new(
                    ComputerUseErrorCode::StaleObservation,
                    "accessibility state is unavailable; take a snapshot first",
                ))
            })?;
            let matches = find_elements(root, &query, max_results);
            let node_count = root["elements"].as_array().map_or(0, Vec::len);
            let target = host
                .session
                .target()
                .ok_or_else(|| HostError::Protocol("CUA did not return a target".into()))?;
            Ok((
                json!({
                    "type":"find_results",
                    "accessibility_state_id":state_id,
                    "target":target_wire(&target),
                    "matches":matches,
                    "node_count":node_count,
                }),
                None,
            ))
        }
        Request::WaitFor {
            session_id,
            task_grant_id,
            window_capability,
            condition,
        } => {
            let (timeout_ms, interval_ms) = condition.validate()?;
            let cancellation = register_wait(
                cancellation_registry,
                &session_id,
                &task_grant_id,
                &window_capability,
            )?;
            let host =
                authorized_session(sessions, &session_id, &task_grant_id, &window_capability)
                    .await?;
            timed(
                Phase::ConditionWait,
                crate::wait::handle_wait_for(
                    host,
                    &cancellation.handle,
                    &session_id,
                    &condition,
                    timeout_ms,
                    interval_ms,
                ),
            )
            .await
        }
        Request::ExecuteAction {
            session_id,
            task_grant_id,
            window_capability,
            mut observation_id,
            accessibility_state_id,
            mut action,
            capture_after,
            post_snapshot_delay_ms,
            post_snapshot_max_depth,
            post_snapshot_max_nodes,
            post_snapshot_mode,
            conflict_policy,
        } => {
            let post_snapshot_delay = post_snapshot_delay(capture_after, post_snapshot_delay_ms)?;
            validate_post_snapshot_mode(capture_after, post_snapshot_mode)?;
            let host =
                authorized_session(sessions, &session_id, &task_grant_id, &window_capability)
                    .await?;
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
            if (action.element_index.is_some() || action.element_token.is_some())
                && host.latest_accessibility_state_id.as_deref()
                    != Some(accessibility_state_id.as_str())
            {
                return Err(HostError::ComputerUse(ComputerUseError::new(
                    ComputerUseErrorCode::StaleObservation,
                    "semantic action requires the latest accessibility_state_id",
                )));
            }
            let safety_tier = action.safety_tier(host.latest_accessibility_root.as_ref());
            let authorization_category =
                action.authorization_category(host.latest_accessibility_root.as_ref());
            if let Some((policy_tier, code, message)) = safety_tier.rejection() {
                return Ok((
                    json!({
                        "type":"action_completed",
                        "success":false,
                        "policy_tier":policy_tier,
                        "message":message,
                        "error":code,
                    }),
                    None,
                ));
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
                action_value["authorization_category"] = Value::String(authorization_category);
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
                            .then_some(accessibility_state_id.as_str()),
                    ),
                    &action.intent,
                    action_value,
                )?;
                let outcome = authorize_window_confirmation(security_services, host, request).await;
                if outcome != ActionConfirmationOutcome::Allowed {
                    return Ok(action_confirmation_refusal(outcome));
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
                    let refreshed_root =
                        host.finish_observation_sensitive_attempt(refreshed_root)?;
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
            if let Some(handle) = action.secret_handle.clone() {
                let secret = require_secret_vault(security_services)?
                    .resolve(&handle)
                    .await
                    .map_err(secret_vault_error)?;
                action.text = Some(secret.expose().to_owned());
                action.secret_handle = None;
            }
            let raw_input = action.input_kind == "raw_input" || action.uses_physical_keyboard();
            let mut action = action.into_computer_use(observation_id)?;
            let input_turn = acquire_raw_input_turn_with_policy(raw_input, conflict_policy).await?;
            revalidate_queued_action(host, &mut action).await?;
            let deadline = if action.action == "key_sequence"
                || (cfg!(any(target_os = "linux", target_os = "macos"))
                    && host.observation_mode == TaskObservationMode::PixelsOnly
                    && matches!(action.action.as_str(), "move" | "click" | "drag"))
            {
                let lease = host
                    .bound_task_authorization(&session_id, "execute_action")
                    .ok_or_else(|| {
                        denied(
                            HostProtocolErrorCode::TaskAuthorizationDenied,
                            "key sequence lease",
                        )
                    })?;
                let monotonic_base = Instant::now();
                let remaining = lease
                    .expires_at_unix_ms
                    .saturating_sub(crate::task_authorization::unix_time_millis());
                Some(monotonic_base + Duration::from_millis(remaining))
            } else {
                None
            };
            let before_frame_digest = host.session.latest_target_frame_digest();
            let before_windows = host.session.capture_window_list_snapshot();
            let interaction = buddy::InteractionGuard::begin_action(
                buddy_client,
                &session_id,
                buddy::host_target_ref(host),
                &action,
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
                guard.finish(result.is_ok());
            }
            let mut result = result?;
            let action_id = format!("cua-action-{}", Uuid::new_v4());
            if capture_after {
                if let Err(error) = timed(
                    Phase::PostActionWait,
                    wait_for_window_post_snapshot_delay(host, post_snapshot_delay),
                )
                .await
                {
                    drop(input_turn);
                    let after_windows = host.session.capture_window_list_snapshot();
                    attach_action_effect(
                        &mut result,
                        host.target_window_handle,
                        before_frame_digest,
                        None,
                        before_windows.as_deref(),
                        after_windows.as_deref(),
                    );
                    host.latest_observation_id = None;
                    host.latest_accessibility_state_id = None;
                    host.latest_accessibility_root = None;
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
                        host.session.accessibility_snapshot(
                            post_snapshot_max_nodes,
                            post_snapshot_max_depth,
                        ),
                    )
                    .await;
                    let accessibility = host.finish_observation_sensitive_attempt(accessibility);
                    drop(input_turn);
                    let after_windows = host.session.capture_window_list_snapshot();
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
                                        "semantic post-action snapshot returned no observation"
                                            .into(),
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
                            host.latest_observation_id = None;
                            host.latest_accessibility_state_id = None;
                            host.latest_accessibility_root = None;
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
                let observe = buddy::ObserveGuard::begin(
                    buddy_client,
                    &session_id,
                    Some(buddy::host_target_ref(host)),
                );
                let _yield_guard = buddy::OverlayYieldGuard::yield_if_pixels_only(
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
                                post_snapshot_max_nodes,
                                post_snapshot_max_depth,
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
                let after_windows = host.session.capture_window_list_snapshot();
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
                        response["post_snapshot"]["observation_mode"] =
                            json!(host.observation_mode);
                        Ok((response, attachment))
                    }
                    Err(error) => {
                        host.latest_observation_id = None;
                        host.latest_accessibility_state_id = None;
                        host.latest_accessibility_root = None;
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
            let after_windows = host.session.capture_window_list_snapshot();
            attach_action_effect(
                &mut result,
                host.target_window_handle,
                before_frame_digest,
                None,
                before_windows.as_deref(),
                after_windows.as_deref(),
            );
            host.latest_observation_id = None;
            host.latest_accessibility_state_id = None;
            host.latest_accessibility_root = None;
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
        Request::ResumeSession {
            session_id,
            task_grant_id,
            window_capability,
        } => {
            let host =
                authorized_session(sessions, &session_id, &task_grant_id, &window_capability)
                    .await?;
            host.session.resume_after_user_approval().await?;
            Ok((
                json!({"type":"session_resumed", "session_id":session_id}),
                None,
            ))
        }
        Request::GetSessionState {
            session_id,
            task_grant_id,
            window_capability,
        } => {
            let host =
                authorized_session(sessions, &session_id, &task_grant_id, &window_capability)
                    .await?;
            let state = host.session.session_state().await;
            let state = host.finish_observation_sensitive_attempt(state)?;
            Ok((
                json!({"type":"session_state", "session_id":session_id, "state":state}),
                None,
            ))
        }
        Request::GetInputState {
            session_id,
            task_grant_id,
            window_capability,
        } => {
            let host =
                session_with_capability(sessions, &session_id, &task_grant_id, &window_capability)?;
            host.refresh_input_readiness();
            let availability = host.session.target_availability().await;
            if let Ok(availability) = host.finish_observation_sensitive_attempt(availability) {
                host.observe_target_availability(availability);
            }
            Ok((
                json!({
                    "type": "input_state",
                    "session_id": session_id,
                    "state": host.input_events.current(),
                    "target_state": host.input_events.target_state(),
                    "latest_sequence": host.input_events.latest_sequence(),
                }),
                None,
            ))
        }
        Request::SessionHealth {
            session_id,
            task_grant_id,
            window_capability,
            policy,
        } => {
            let host =
                session_with_capability(sessions, &session_id, &task_grant_id, &window_capability)?;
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
            let health = ComputerUseSessionHealth::evaluate(ComputerUseSessionHealthEvaluation {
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
            });
            Ok((
                json!({"type":"session_health", "session_id":session_id, "health":health}),
                None,
            ))
        }
        Request::PollSessionEvents {
            session_id,
            task_grant_id,
            window_capability,
            after_sequence,
            timeout_ms,
        } => {
            handle_poll_session_events(
                sessions,
                session_id,
                task_grant_id,
                window_capability,
                after_sequence,
                timeout_ms,
            )
            .await
        }
        Request::CursorTool {
            session_id,
            task_grant_id,
            window_capability,
            tool,
            arguments,
        } => {
            handle_cursor_tool(
                sessions,
                session_id,
                task_grant_id,
                window_capability,
                tool,
                arguments,
            )
            .await
        }
        Request::EscalateSession {
            session_id,
            task_grant_id,
            window_capability,
            reason,
            detail,
        } => {
            handle_escalate_session(
                sessions,
                session_id,
                task_grant_id,
                window_capability,
                reason,
                detail,
            )
            .await
        }
        Request::ExecuteActionSequence(params) => {
            action_sequence::handle_execute_action_sequence(
                security_services,
                sessions,
                mode,
                *params,
                buddy_client,
            )
            .await
        }
        Request::StopSession { session_id } => {
            let mut host = take_connection_session(sessions, &session_id)?;
            let result = timed(Phase::SessionCleanup, host.session.stop()).await?;
            buddy::emit_session_end(buddy_client, connection_id, &session_id);
            Ok((session_stopped_response(&session_id, result), None))
        }
    }
}
