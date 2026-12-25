use super::*;
pub(super) mod action_dispatch;
mod application_name;
pub(crate) use application_name::resolved_application_name;
mod gates;
mod input_target_policy;
#[cfg(any(windows, test))]
use gates::run_gated_preinvalidated_window_mutation;
use gates::{BrowserToolDisposition, browser_tool_requires_input, browser_tool_route};
pub(crate) use gates::{
    ensure_target_available_for_action, ensure_target_available_for_bootstrap_activation,
    gated_cursor_operation, gated_exact_window_observation, gated_exact_window_publication,
    gated_upstream_session_refresh, preflight_live_observation_start,
};
use input_target_policy::reject_ambiguous_embedded_browser_navigation;
mod banner;
mod browser;
pub(super) use browser::BROWSER_TOOL_CALL_TIMEOUT;
mod capture_preparation;
mod error_contracts;
mod native_recording;
#[cfg(any(windows, test))]
pub(crate) use capture_preparation::preparation_error as map_capture_preparation_error;
pub(crate) mod observation;
mod pixel_start;
#[cfg(windows)]
mod semantic_activation;
#[cfg(test)]
mod tests;
#[cfg(any(target_os = "linux", target_os = "macos"))]
mod unix_pixels;
mod window_restore;
use error_contracts::*;

impl std::fmt::Debug for ComputerUseSession {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("ComputerUseSession")
            .field("app_name", &self.app_name)
            .field("session_id", &self.session_id)
            .field("active", &self.active)
            .field("escalated", &self.escalated)
            .finish_non_exhaustive()
    }
}

#[cfg(windows)]
fn windows_fast_preflight_rejection(
    action: &ComputerUseAction,
    target: &WindowTarget,
) -> Option<ComputerUseToolResult> {
    if action.action != "drag" || !uses_windows_foreground_fast_path(action) {
        return None;
    }
    select_windows_foreground_drag_backend(action)
        .err()
        .map(|reason| {
            let backend_id = action.input_backend_id.as_deref().unwrap_or_default();
            input_backend_rejection_result(backend_id, &reason, target)
        })
}

impl ComputerUseSession {
    /// Bind one constructor-owned normal login-application permission before
    /// startup. The capability cannot be reused by a different runtime session.
    pub fn set_native_task_authorization(
        &mut self,
        authorization: Arc<crate::NativeTaskAuthorization>,
    ) -> ComputerUseResult<()> {
        if self.active || self.target.is_some() || self.native_task_authorization.is_some() {
            return Err(ComputerUseError::new(
                ComputerUseErrorCode::InvalidTarget,
                "normal application authorization must be bound once before session startup",
            ));
        }
        authorization.bind_session(
            &self.session_id,
            self.scope.process_id.unwrap_or_default(),
            self.scope.window_handle.unwrap_or_default(),
        )?;
        self.native_task_authorization = Some(authorization);
        Ok(())
    }

    /// Suppress the fallback upstream agent cursor marker when `dcc-buddy` is
    /// connected and owns the visual companion overlay.
    pub fn set_suppress_upstream_cursor_marker(&mut self, suppress: bool) -> ComputerUseResult<()> {
        if self.active || matches!(self.upstream_session_state, UpstreamSessionState::Active) {
            return Err(ComputerUseError::new(
                ComputerUseErrorCode::InvalidAction,
                "cannot change cursor marker suppression while session is active",
            ));
        }
        self.suppress_upstream_cursor_marker = suppress;
        if suppress {
            self.marker.backend = "dcc-buddy";
            self.marker.visible = false;
        } else {
            self.marker.backend = "cua-driver-sdk";
        }
        Ok(())
    }

    /// Restore the fallback upstream cursor marker if a `dcc-buddy` handoff
    /// failed or disconnected during startup.
    pub async fn restore_upstream_cursor_marker(&mut self) -> ComputerUseResult<()> {
        if !self.suppress_upstream_cursor_marker {
            return Ok(());
        }
        if matches!(self.upstream_session_state, UpstreamSessionState::Active) {
            enable_session_marker_without_cleanup(
                &self.driver,
                &self.session_id,
                "restore CUA cursor marker",
            )
            .await?;
            self.marker.visible = self.driver.upstream_cursor_renderer_enabled();
        }
        self.suppress_upstream_cursor_marker = false;
        self.marker.backend = "cua-driver-sdk";
        Ok(())
    }

    /// Return the monotonic receipt for all action-scoped evidence.
    #[must_use]
    pub const fn action_evidence_epoch(&self) -> ActionEvidenceEpoch {
        self.action_evidence_epoch
    }

    pub(super) fn new(
        driver: ComputerUseDriver,
        scope: ComputerUseTargetScope,
        app_name: String,
        agent_name: String,
        session_id: String,
    ) -> ComputerUseResult<Self> {
        scope.validate()?;
        if session_id.trim().is_empty() {
            return Err(ComputerUseError::new(
                ComputerUseErrorCode::InvalidAction,
                "session_id must not be empty",
            ));
        }
        let label = localized_control_label(&agent_name, &app_name);
        Ok(Self {
            driver,
            scope,
            app_name,
            agent_name,
            session_id,
            marker: ComputerUseMarker {
                visible: false,
                label,
                backend: "cua-driver-sdk",
            },
            execution_fence: None,
            target: None,
            observation: None,
            latest_target_frame_digest: None,
            latest_target_frame_png: None,
            last_accessibility_snapshot: None,
            diff_baseline: None,
            sdk_element_tokens: None,
            #[cfg(any(windows, test))]
            observed_element_bounds: None,
            #[cfg(windows)]
            native_frame_metadata: None,
            #[cfg(windows)]
            native_menu_metadata: None,
            #[cfg(windows)]
            capture_popup_metadata: None,
            #[cfg(windows)]
            capture_popup_initial_root: None,
            #[cfg(windows)]
            capture_preparation: None,
            action_evidence_epoch: ActionEvidenceEpoch::default(),
            #[cfg(windows)]
            snapshot_device: Default::default(),
            live_observation: None,
            post_action_live_sequence_fence: None,
            observation_transition_live_sequence_fence: None,
            showcase: None,
            last_recording_video: None,
            local_cleanup: LocalSessionCleanup::default(),
            recording_active: false,
            recording_expected_video: false,
            recording_health: None,
            recording_keepalive: None,
            recording_authorization: None,
            recording_audio_grant: None,
            native_task_authorization: None,
            #[cfg(windows)]
            windows_uia: None,
            #[cfg(windows)]
            uia_readback: None,
            upstream_session_state: UpstreamSessionState::Inactive,
            last_upstream_session_refresh: None,
            active: false,
            escalated: false,
            uia_timeout_escalated: false,
            pixel_observation_route: None,
            suppress_upstream_cursor_marker: false,
            #[cfg(any(target_os = "linux", target_os = "macos"))]
            unix_pixels: None,
            #[cfg(feature = "test-support")]
            synthetic_test_session: false,
            #[cfg(feature = "test-support")]
            synthetic_remote_lease_window_state: None,
        })
    }

    /// Start CUA's bounded window session and show its color-coded marker.
    pub async fn start(&mut self) -> ComputerUseResult<Value> {
        self.start_with_request(&ComputerUseSessionStartRequest::default())
            .await
    }

    /// Start one bounded window session with explicit bootstrap options.
    ///
    /// `activate_before` is deliberately opt-in. It restores and activates
    /// only a PID/HWND-bound target before CUA initializes its capture session,
    /// which lets minimized windows recover without exposing an unscoped
    /// native-tool call.
    pub async fn start_with_request(
        &mut self,
        request: &ComputerUseSessionStartRequest,
    ) -> ComputerUseResult<Value> {
        self.ensure_local_cleanup_reusable()?;
        self.require_capture_preparation_settled()?;
        if self.active {
            return Err(ComputerUseError::new(
                ComputerUseErrorCode::InvalidAction,
                "window session is already active",
            ));
        }
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        self.drain_unix_pixels().await;
        self.pixel_observation_route = None;
        request.validate_for_scope(&self.scope)?;
        let target = self.resolve_target().await?;
        let (target, activation) = if request.activate_before {
            let (target, activation) = self.bootstrap_activate(&target).await?;
            (target, Some(activation))
        } else {
            (target, None)
        };
        self.upstream_session_state = match self.start_upstream_session("start CUA session").await {
            Ok(()) => {
                self.last_upstream_session_refresh = Some(Instant::now());
                UpstreamSessionState::Active
            }
            Err(error) => {
                #[cfg(windows)]
                if let Some(reason) = visual_only_start_degradation(&error) {
                    self.last_upstream_session_refresh = None;
                    UpstreamSessionState::VisualOnly { reason }
                } else {
                    return Err(error);
                }
                #[cfg(not(windows))]
                return Err(error);
            }
        };
        self.finish_started_session(target, request, activation)
            .await
    }

    async fn bootstrap_activate(
        &mut self,
        expected: &WindowTarget,
    ) -> ComputerUseResult<(WindowTarget, Value)> {
        self.require_observed_window_activation_available()?;
        let availability = ensure_target_available_for_bootstrap_activation(expected);
        self.finish_observation_sensitive_attempt(availability)?;
        #[cfg(windows)]
        let activation = {
            let session_active = self.active;
            let activation = activate_windows_with_interrupt_gate(
                dcc_cua_platform_windows::UiaTarget {
                    process_id: expected.pid,
                    window_handle: expected.window_id,
                },
                || windows_platform_window_activation_gate("bootstrap_activation"),
            )
            .map_err(|error| {
                let mapped = map_windows_window_mutation_error(
                    "bootstrap exact CUA window activation",
                    error,
                );
                if mapped.code == ComputerUseErrorCode::InteractiveDesktopUnavailable {
                    interactive_desktop::with_session_status(mapped, session_active)
                } else {
                    mapped
                }
            });
            self.finish_observation_sensitive_attempt(activation)?;
            ComputerUseToolResult {
                status: ComputerUseToolStatus::Succeeded,
                value: json!({
                    "success": true,
                    "path": "windows_exact_foreground",
                }),
                text: "Activated the exact Windows PID/HWND target.".into(),
                images: Vec::new(),
                degraded: false,
            }
        };
        #[cfg(not(windows))]
        let activation = {
            let result = call_driver_tool(
                &self.driver.driver,
                "bring_to_front",
                json!({
                    "pid": expected.pid,
                    "window_id": expected.window_id,
                })
                .to_string(),
                "bootstrap exact CUA window activation",
            )
            .await
            .map_err(|error| {
                if error
                    .details
                    .as_ref()
                    .is_some_and(|details| details.timed_out == Some(true))
                {
                    activation_completion_unknown(error)
                } else {
                    error
                }
            })?;
            ensure_tool_ok("bootstrap exact CUA window activation", &result)?;
            native_tool_result(result)?
        };
        let (target, activation) = self
            .finish_exact_activation(expected, activation, "bootstrap activation")
            .await?;
        #[cfg(windows)]
        if target.is_minimized || !target.is_on_screen {
            return Err(ComputerUseError::new(
                ComputerUseErrorCode::InputFailed,
                "CUA bootstrap activation did not restore the exact target to a capturable state",
            ));
        }
        Ok((
            target.clone(),
            json!({
                "success": true,
                "target": target,
                "cua": activation.value,
                "text": activation.text,
                "degraded": activation.degraded,
            }),
        ))
    }

    async fn start_upstream_session(&self, context: &str) -> ComputerUseResult<()> {
        let result = call_driver_tool(
            &self.driver.driver,
            "start_session",
            json!({
                "session": self.session_id,
                "cursor_theme": {"theme_id": MOUSE_CURSOR_THEME, "reduced_motion": "auto"},
                "_public_session_label": self.marker.label,
            })
            .to_string(),
            context,
        )
        .await?;
        ensure_tool_ok(context, &result)?;
        if self.suppress_upstream_cursor_marker {
            return disable_session_marker(&self.driver, &self.session_id, context).await;
        }
        enable_session_marker(&self.driver, &self.session_id, context).await
    }

    async fn refresh_upstream_session_before_state_if_needed(&mut self) -> ComputerUseResult<()> {
        if !matches!(self.upstream_session_state, UpstreamSessionState::Active) {
            return Ok(());
        }
        if !self.upstream_session_refresh_due() {
            return Ok(());
        }
        let input_availability = self.require_observed_input_available();
        let result = gated_upstream_session_refresh(input_availability, || {
            self.start_upstream_session("refresh CUA session before state read")
        })
        .await;
        self.finish_upstream_refresh_attempt(result)?;
        self.complete_upstream_session_refresh();
        Ok(())
    }

    async fn refresh_upstream_session_before_observation_if_needed(
        &mut self,
    ) -> ComputerUseResult<()> {
        if !matches!(self.upstream_session_state, UpstreamSessionState::Active) {
            return Ok(());
        }
        if !self.upstream_session_refresh_due() {
            return Ok(());
        }
        let input_availability = self.require_observed_input_available();
        let result = gated_upstream_session_refresh(input_availability, || {
            self.start_upstream_session("refresh CUA session before observation")
        })
        .await;
        self.finish_upstream_refresh_attempt(result)?;
        self.complete_upstream_session_refresh();
        Ok(())
    }

    fn complete_upstream_session_refresh(&mut self) {
        self.last_upstream_session_refresh = Some(Instant::now());
        self.invalidate_action_observations();
    }

    fn upstream_session_refresh_due(&self) -> bool {
        self.last_upstream_session_refresh
            .is_none_or(|refreshed| refreshed.elapsed() >= SESSION_REFRESH_INTERVAL)
    }

    fn require_current_upstream_session_for_evidence(&mut self) -> ComputerUseResult<()> {
        if !matches!(self.upstream_session_state, UpstreamSessionState::Active) {
            self.invalidate_action_observations();
            return Err(ComputerUseError::new(
                ComputerUseErrorCode::BackendUnavailable,
                "the upstream semantic session is unavailable; this session is restricted to explicitly approved exact-window visual fallback",
            ));
        }
        if !self.upstream_session_refresh_due() {
            return Ok(());
        }
        self.invalidate_action_observations();
        Err(ComputerUseError::new(
            ComputerUseErrorCode::SessionRefreshRequired,
            "the upstream session requires a fresh exact-target observation; retry the requested operation only after the fresh observation succeeds",
        )
        .with_details(ComputerUseErrorDetails {
            phase: Some(ComputerUseErrorPhase::PreDispatch),
            action_attempted: Some(false),
            input_sent: Some(ComputerUseInputState::NotSent),
            completion: Some(ComputerUseCompletionState::Known),
            local_session_invalidated: Some(false),
            session_remains_active: Some(true),
            automatic_input: Some(false),
            blind_retry: Some(false),
            fresh_observation_required: Some(true),
            exact_target_revalidation_required: Some(true),
            ..Default::default()
        }))
    }

    fn finish_upstream_refresh_attempt<T>(
        &mut self,
        result: ComputerUseResult<T>,
    ) -> ComputerUseResult<T> {
        match result {
            Ok(value) => Ok(value),
            Err(error) => {
                self.invalidate_action_observations();
                if error.code != ComputerUseErrorCode::InputFailed
                    || error
                        .details
                        .as_ref()
                        .is_none_or(|details| details.timed_out != Some(true))
                {
                    return Err(error);
                }
                Err(
                    ComputerUseError::new(ComputerUseErrorCode::CompletionUnknown, error.message)
                        .with_details(ComputerUseErrorDetails {
                            timed_out: Some(true),
                            phase: Some(ComputerUseErrorPhase::UpstreamSessionRefresh),
                            action_attempted: Some(false),
                            input_sent: Some(ComputerUseInputState::NotSent),
                            completion: Some(ComputerUseCompletionState::Unknown),
                            local_session_invalidated: Some(false),
                            session_remains_active: Some(true),
                            automatic_input: Some(false),
                            blind_retry: Some(false),
                            fresh_observation_required: Some(true),
                            exact_target_revalidation_required: Some(true),
                            ..Default::default()
                        }),
                )
            }
        }
    }

    /// Call an extension CUA tool while retaining this session's exact target.
    /// Typed action/browser/lifecycle routes remain the only path for their
    /// sensitive operations.
    pub async fn call_tool(
        &mut self,
        name: &str,
        arguments: Value,
    ) -> ComputerUseResult<ComputerUseToolResult> {
        validate_native_tool_request(name, &arguments)?;
        if !native_tool_allowed_in_window_session(name) {
            return Err(native_tool_route_error(name));
        }
        self.ensure_active()?;
        self.require_current_upstream_session_for_evidence()?;
        self.require_observed_input_available()?;
        let _ = name;
        let target = self.require_observed_target_available().await?;
        let schema = self.driver.tool_schema(name).await?;
        let mut object = arguments.as_object().cloned().ok_or_else(|| {
            ComputerUseError::new(
                ComputerUseErrorCode::InvalidAction,
                "native CUA tool arguments must be a JSON object",
            )
        })?;
        let properties = schema["properties"].as_object().ok_or_else(|| {
            ComputerUseError::new(
                ComputerUseErrorCode::BackendUnavailable,
                format!("CUA tool {name:?} returned an invalid input schema"),
            )
        })?;
        for reserved in ["pid", "window_id", "session"] {
            if object.remove(reserved).is_some() && !properties.contains_key(reserved) {
                return Err(ComputerUseError::new(
                    ComputerUseErrorCode::InvalidAction,
                    format!("native CUA tool argument {reserved:?} is not target-bindable"),
                ));
            }
        }
        if properties.contains_key("pid") {
            object.insert("pid".into(), json!(target.pid));
        }
        if properties.contains_key("window_id") {
            object.insert("window_id".into(), json!(target.window_id));
        }
        if properties.contains_key("session") {
            object.insert("session".into(), json!(self.session_id));
        }
        // SDK session labels route lifecycle state. They are added to every
        // closed tool schema and do not prove that a tool is window-bound.
        if !properties.contains_key("pid") && !properties.contains_key("window_id") {
            return self.finish_observation_sensitive_attempt(Err(ComputerUseError::new(
                ComputerUseErrorCode::InvalidTarget,
                format!("CUA tool {name:?} is not bindable to an exact window session"),
            )));
        }
        self.require_observed_target_available().await?;
        self.require_observed_exact_window_observation_available()?;
        let context = format!("call CUA {name}");
        let result = await_input_call(
            self.driver
                .driver
                .call_tool(name.to_owned(), Value::Object(object).to_string()),
            INPUT_CALL_TIMEOUT,
            &context,
        )
        .await;
        let result = self.finish_typed_dispatch_result(&context, result).await;
        let result = self.finish_observed_tool_attempt(&context, result)?;
        self.require_observed_exact_window_observation_available()?;
        self.require_observed_target_available().await?;
        native_tool_result(result)
    }

    /// Read clipboard types, optionally including privacy-sensitive text.
    pub async fn clipboard_read(&mut self, include_text: bool) -> ComputerUseResult<Value> {
        self.ensure_active()?;
        self.revalidate_observed_target().await?;
        self.call_bound_tool_value("clipboard_read", json!({"include_text": include_text}))
            .await
    }

    /// Replace the clipboard with exactly one validated value.
    pub async fn clipboard_write(
        &mut self,
        request: &ComputerUseClipboardWriteRequest,
    ) -> ComputerUseResult<Value> {
        validate_clipboard_write_request(request)?;
        self.ensure_active()?;
        self.revalidate_observed_target().await?;
        self.call_bound_tool_value(
            "clipboard_write",
            serde_json::to_value(request).map_err(|error| {
                ComputerUseError::new(ComputerUseErrorCode::InvalidAction, error.to_string())
            })?,
        )
        .await
    }

    /// Start trajectory/evidence recording for this exact CUA session.
    pub async fn recording_start(
        &mut self,
        request: &ComputerUseRecordingStartRequest,
    ) -> ComputerUseResult<Value> {
        let wants_audio = request.recording_audio
            == dcc_cua_protocol::recording_audio::RecordingAudioMode::TargetProcessTree;
        if wants_audio != self.recording_audio_grant.is_some()
            || (wants_audio && (!self.uses_native_video_recording() || !request.record_video))
        {
            return Err(ComputerUseError::new(
                ComputerUseErrorCode::InvalidAction,
                "recording audio requires the independent trusted exact-window grant and native video",
            ));
        }
        validate_recording_start_request(request)?;
        self.ensure_active()?;
        if self.uses_native_video_recording() {
            return self.native_recording_start(request).await;
        }
        self.require_observed_target_available().await?;
        if self.recording_active {
            return Err(ComputerUseError::new(
                ComputerUseErrorCode::InvalidAction,
                "showcase recording is already active",
            ));
        }
        self.recording_start_after_target_validation(request).await
    }

    async fn recording_start_after_target_validation(
        &mut self,
        request: &ComputerUseRecordingStartRequest,
    ) -> ComputerUseResult<Value> {
        let trajectory = self
            .call_bound_tool_value(
                "start_recording",
                json!({
                    "output_dir": request.output_dir,
                    "record_video": false,
                }),
            )
            .await?;
        self.recording_active = true;
        if !request.record_video {
            self.last_recording_video.take();
            self.start_recording_keepalive(false, &trajectory);
            return Ok(trajectory);
        }

        let live_observation = match self
            .ensure_live_observation(&ComputerUseLiveObservationStartRequest {
                // A recording stream is a media source. Keep it at video
                // cadence instead of inheriting the lightweight observation
                // default.
                fps: 30,
                ..Default::default()
            })
            .await
        {
            Ok(outcome) => outcome,
            Err(error) => {
                let _ = self
                    .call_bound_tool_value("stop_recording", json!({}))
                    .await;
                self.recording_active = false;
                return Err(error);
            }
        };
        let owns_live_observation =
            live_observation.disposition == LiveObservationStartDisposition::StartedNew;
        let observation = self
            .live_observation
            .as_ref()
            .expect("live observation was started");
        match ShowcaseRecorder::start(
            observation.subscribe_showcase(),
            &request.output_dir,
            observation.fps(),
        )
        .await
        {
            Ok(recorder) => {
                let video = recorder.state();
                self.showcase = Some(ActiveShowcase {
                    recorder,
                    owns_live_observation,
                });
                self.last_recording_video.take();
                self.start_recording_keepalive(true, &trajectory);
                Ok(json!({"trajectory": trajectory, "video": video}))
            }
            Err(error) => {
                let _ = self
                    .call_bound_tool_value("stop_recording", json!({}))
                    .await;
                self.recording_active = false;
                if owns_live_observation {
                    self.stop_live_observation().await;
                }
                Err(map_showcase_error(error))
            }
        }
    }

    /// Stop recording and return the finalized recording state.
    pub async fn recording_stop(&mut self) -> ComputerUseResult<Value> {
        if self.uses_native_video_recording() {
            return self.native_recording_stop().await;
        }
        self.ensure_active()?;
        if !self.recording_active {
            return Err(ComputerUseError::new(
                ComputerUseErrorCode::InvalidAction,
                "showcase recording is not active",
            ));
        }
        self.stop_recording_keepalive().await;
        let video = match self.showcase.take() {
            Some(showcase) => {
                let owns_live_observation = showcase.owns_live_observation;
                let result = showcase
                    .recorder
                    .stop()
                    .await
                    .map_err(map_showcase_error)
                    .map(Some);
                if owns_live_observation {
                    self.stop_live_observation().await;
                }
                result
            }
            None => Ok(None),
        };
        // Recorder teardown is session-owned, not target-owned. Verify the
        // current owner after the keepalive exits: upstream stop_recording is
        // process-global, so a stale session must never stop a newer owner's
        // trajectory.
        let current = probe_recording_state(&self.driver, &self.session_id).await;
        let trajectory = match current {
            Ok(current) => {
                let owned = self
                    .recording_health
                    .as_ref()
                    .is_some_and(|health| health.observe_trajectory(&current));
                if owned {
                    call_recording_tool_without_refresh(
                        &self.driver,
                        &self.session_id,
                        "stop_recording",
                        "stop CUA recording",
                    )
                    .await
                } else {
                    Ok(current)
                }
            }
            Err(error) => Err(error),
        };
        if trajectory.is_ok() {
            self.recording_active = false;
        }
        let video = video?;
        if let Some(video) = video.as_ref() {
            self.last_recording_video = Some(RecordingVideoTerminalEvidence::try_from_finalized(
                video.clone(),
            )?);
        }
        let trajectory = trajectory?;
        Ok(video.map_or(
            trajectory.clone(),
            |video| json!({"trajectory": trajectory, "video": video}),
        ))
    }

    /// Read the current recording state without exposing arbitrary CUA calls.
    pub async fn recording_state(&mut self) -> ComputerUseResult<Value> {
        self.ensure_active()?;
        if self.uses_native_video_recording() {
            return Ok(self.native_recording_state());
        }
        // This is session-owned diagnostic state. It must remain queryable
        // when the target HWND disappears so callers can see a degraded lease
        // and stop the recording lifecycle without an unrelated target fence.
        let trajectory = probe_recording_state(&self.driver, &self.session_id).await?;
        let active_video = self
            .showcase
            .as_ref()
            .map(|showcase| showcase.recorder.state());
        let video = active_video.as_ref().or_else(|| {
            self.last_recording_video
                .as_ref()
                .map(RecordingVideoTerminalEvidence::state)
        });
        let issues = self
            .recording_health
            .as_ref()
            .map_or_else(Vec::new, |health| {
                if self.recording_active {
                    health.observe_trajectory(&trajectory);
                    health.observe_video(video, self.recording_expected_video);
                }
                health.issue_names()
            });
        Ok(aggregate_recording_state(
            self.recording_active,
            self.recording_expected_video,
            &trajectory,
            video,
            &issues,
        ))
    }

    fn complete_action(&mut self, mut result: ComputerUseToolResult) -> ComputerUseToolResult {
        self.post_action_live_sequence_fence = self
            .live_observation
            .as_mut()
            .and_then(LiveObservation::mark_decision_boundary);
        result.value = attach_banner_status(result.value, self.banner_status());
        result
    }

    #[cfg(any(windows, test))]
    fn complete_mutating_action(&mut self, result: ComputerUseToolResult) -> ComputerUseToolResult {
        self.invalidate_action_observations();
        self.complete_action(result)
    }

    #[cfg(windows)]
    fn complete_attempted_fast_action(
        &mut self,
        result: ComputerUseToolResult,
    ) -> ComputerUseToolResult {
        self.complete_mutating_action(result)
    }

    #[cfg(any(windows, test))]
    fn run_gated_implicit_activation_attempt<T>(
        &mut self,
        preflight: ComputerUseResult<()>,
        activation: impl FnOnce() -> ComputerUseResult<T>,
    ) -> ComputerUseResult<T> {
        run_gated_preinvalidated_window_mutation(
            || preflight,
            || self.invalidate_action_observations(),
            || activation().map_err(local_activation_attempt_failure),
        )
    }

    #[cfg(any(windows, test))]
    pub(super) fn finish_local_mutation_attempt<T>(
        &mut self,
        result: ComputerUseResult<T>,
    ) -> ComputerUseResult<T> {
        match result {
            Ok(value) => Ok(value),
            Err(error) => {
                self.invalidate_action_observations();
                let error = local_mutation_attempt_failure(error);
                Err(
                    if error.code == ComputerUseErrorCode::InteractiveDesktopUnavailable
                        && error
                            .details
                            .as_ref()
                            .and_then(|details| details.session_remains_active)
                            .is_none()
                    {
                        interactive_desktop::with_session_status(error, self.active)
                    } else {
                        error
                    },
                )
            }
        }
    }

    /// Invalidate action-scoped evidence without stopping live observation,
    /// showcase, or recording owners.
    pub fn invalidate_action_observations(&mut self) {
        #[cfg(windows)]
        {
            self.native_frame_metadata = None;
            self.native_menu_metadata = None;
            self.capture_popup_metadata = None;
        }
        self.sdk_element_tokens = None;
        #[cfg(any(windows, test))]
        {
            self.observed_element_bounds = None;
        }
        self.action_evidence_epoch = self.action_evidence_epoch.advanced();
        if let Some(fence) = self
            .live_observation
            .as_ref()
            .and_then(LiveObservation::latest_fence)
        {
            self.observation_transition_live_sequence_fence = Some(fence);
        }
        self.observation = None;
        self.latest_target_frame_digest = None;
        self.latest_target_frame_png = None;
        self.last_accessibility_snapshot = None;
        // Action authorization state is discarded, but the diff baseline is
        // deliberately preserved so a follow-up snapshot can still be
        // incremental. It is invalidated only when the session or target
        // changes (see invalidate_local_session / snapshot target rebinding).
        self.post_action_live_sequence_fence = None;
        #[cfg(windows)]
        {
            self.windows_uia = None;
            self.uia_readback = None;
        }
    }

    fn ensure_observed_target_available(&mut self, target: &WindowTarget) -> ComputerUseResult<()> {
        #[cfg(feature = "test-support")]
        if self.synthetic_test_session {
            return Ok(());
        }
        let result = ensure_target_available_for_action(target);
        self.finish_observation_sensitive_attempt(result)
    }

    fn finish_observed_tool_attempt(
        &mut self,
        context: &str,
        result: ComputerUseResult<cua_driver_sdk::ToolResult>,
    ) -> ComputerUseResult<cua_driver_sdk::ToolResult> {
        let result = self.finish_observation_sensitive_attempt(result)?;
        let validation = ensure_tool_ok(context, &result);
        self.finish_observation_sensitive_attempt(validation)?;
        Ok(result)
    }

    async fn finish_typed_dispatch_result<T>(
        &mut self,
        context: &str,
        result: ComputerUseResult<Result<T, cua_driver_sdk::DriverError>>,
    ) -> ComputerUseResult<T> {
        self.finish_typed_dispatch_result_inner(context, result, false)
            .await
    }

    pub(super) async fn finish_typed_dispatch_result_for_batch<T>(
        &mut self,
        context: &str,
        result: ComputerUseResult<Result<T, cua_driver_sdk::DriverError>>,
    ) -> ComputerUseResult<T> {
        self.finish_typed_dispatch_result_inner(context, result, true)
            .await
    }

    async fn finish_typed_dispatch_result_inner<T>(
        &mut self,
        context: &str,
        result: ComputerUseResult<Result<T, cua_driver_sdk::DriverError>>,
        preserve_batch_observation: bool,
    ) -> ComputerUseResult<T> {
        match result {
            Ok(Ok(value)) => {
                if !preserve_batch_observation {
                    self.invalidate_action_observations();
                }
                Ok(value)
            }
            Ok(Err(cua_driver_sdk::DriverError::ActionInterrupted {
                completion: cua_driver_sdk::worker::ActionCompletion::Unknown,
                reason,
            })) => {
                let error = ComputerUseError::new(
                    ComputerUseErrorCode::InputFailed,
                    format!("{context}: {reason}"),
                );
                self.invalidate_local_session().await;
                Err(action_dispatch_completion_unknown(error))
            }
            Ok(Err(cua_driver_sdk::DriverError::ActionInterrupted {
                completion: cua_driver_sdk::worker::ActionCompletion::NotStarted,
                reason,
            })) => Err(pre_dispatch_failure(ComputerUseError::new(
                ComputerUseErrorCode::InputFailed,
                format!("{context}: {reason}"),
            ))),
            Ok(Err(cua_driver_sdk::DriverError::ActionInterrupted {
                completion: cua_driver_sdk::worker::ActionCompletion::Completed,
                reason,
            })) => {
                self.invalidate_action_observations();
                Err(ComputerUseError::new(
                    ComputerUseErrorCode::InputFailed,
                    format!("{context}: {reason}"),
                )
                .with_details(ComputerUseErrorDetails {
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
                }))
            }
            Ok(Err(error @ cua_driver_sdk::DriverError::Tool { .. })) => {
                self.invalidate_action_observations();
                Err(mutation_known_failure(context, error))
            }
            Ok(Err(
                error @ (cua_driver_sdk::DriverError::Transport { .. }
                | cua_driver_sdk::DriverError::Protocol { .. }
                | cua_driver_sdk::DriverError::Worker { .. }
                | cua_driver_sdk::DriverError::Remote { .. }),
            )) => {
                let error = map_driver_error(context, error);
                self.invalidate_local_session().await;
                Err(action_dispatch_completion_unknown(error))
            }
            Ok(Err(
                error @ (cua_driver_sdk::DriverError::Configuration { .. }
                | cua_driver_sdk::DriverError::InvalidArguments { .. }
                | cua_driver_sdk::DriverError::Shutdown
                | cua_driver_sdk::DriverError::RuntimeAlreadyExists),
            )) => Err(mutation_pre_dispatch_failure(context, error)),
            Err(error) => {
                self.invalidate_local_session().await;
                Err(action_dispatch_completion_unknown(error))
            }
        }
    }

    fn finish_observed_target_revalidation(
        &mut self,
        result: ComputerUseResult<WindowTarget>,
    ) -> ComputerUseResult<WindowTarget> {
        self.finish_observation_sensitive_attempt(result)
    }

    pub(super) async fn revalidate_observed_target(&mut self) -> ComputerUseResult<WindowTarget> {
        let result = self.revalidate_target().await;
        self.finish_observed_target_revalidation(result)
    }

    pub(super) async fn require_observed_target_available(
        &mut self,
    ) -> ComputerUseResult<WindowTarget> {
        let target = self.revalidate_observed_target().await?;
        self.ensure_observed_target_available(&target)?;
        Ok(target)
    }

    fn finish_observed_input_attempt<T>(
        &mut self,
        result: ComputerUseResult<T>,
    ) -> ComputerUseResult<T> {
        self.finish_observation_sensitive_attempt(result)
    }

    fn finish_observed_input_gate(
        &mut self,
        result: ComputerUseResult<()>,
    ) -> ComputerUseResult<()> {
        let session_active = self.active;
        let result = result.map_err(|error| {
            if error.code == ComputerUseErrorCode::InteractiveDesktopUnavailable {
                interactive_desktop::with_session_status(error, session_active)
            } else {
                error
            }
        });
        self.finish_observed_input_attempt(result)
    }

    pub(super) fn require_observed_input_available(&mut self) -> ComputerUseResult<()> {
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        self.require_not_read_only_pixels()?;
        self.require_capture_preparation_settled()?;
        #[cfg(feature = "test-support")]
        if self.synthetic_test_session {
            return Ok(());
        }
        let result = interactive_desktop::require_input_available();
        self.finish_observed_input_gate(result)
    }

    pub(super) fn require_observed_window_activation_available(&mut self) -> ComputerUseResult<()> {
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        self.require_not_read_only_pixels()?;
        self.require_capture_preparation_settled()?;
        let result = interactive_desktop::require_window_activation_available();
        self.finish_observed_input_gate(result)
    }

    fn require_observed_exact_window_observation_available(&mut self) -> ComputerUseResult<()> {
        #[cfg(feature = "test-support")]
        if self.synthetic_test_session {
            return Ok(());
        }
        let result = interactive_desktop::require_exact_window_observation_available();
        self.finish_observed_input_gate(result)
    }

    fn rebaseline_live_observation_transition_fence(&mut self) {
        let Some(live) = &mut self.live_observation else {
            return;
        };
        // After a completed action the producer may already have captured the
        // response. Only a later invalidation (e.g. desktop suspension) clears
        // that completion fence and requires a new baseline at safe resume.
        if self.observation_transition_live_sequence_fence.is_some()
            && self
                .post_action_live_sequence_fence
                .and_then(|fence| fence.sequence_for(live.stream_id()))
                .is_none()
            && let Some(fence) = live.mark_decision_boundary()
        {
            self.observation_transition_live_sequence_fence = Some(fence);
        }
    }

    async fn revalidate_observed_exact_publication_target(
        &mut self,
        expected: &WindowTarget,
    ) -> ComputerUseResult<WindowTarget> {
        self.require_observed_exact_window_observation_available()?;
        let observed = self.require_observed_target_available().await?;
        if observed.pid != expected.pid || observed.window_id != expected.window_id {
            return self.finish_observation_sensitive_attempt(Err(ComputerUseError::new(
                ComputerUseErrorCode::TargetUnavailable,
                "the exact target identity changed before observation publication",
            )));
        }
        Ok(observed)
    }

    pub(super) async fn preflight_mutating_bound_tool(
        &mut self,
    ) -> ComputerUseResult<WindowTarget> {
        self.require_current_upstream_session_for_evidence()?;
        self.require_observed_input_available()?;
        let target = self.require_observed_target_available().await?;
        self.require_observed_input_available()?;
        Ok(target)
    }

    pub(super) async fn call_bound_tool(
        &mut self,
        name: &str,
        arguments: Value,
    ) -> ComputerUseResult<cua_driver_sdk::ToolResult> {
        self.require_current_upstream_session_for_evidence()?;
        self.call_bound_tool_without_refresh(name, arguments).await
    }

    pub(super) async fn call_bound_tool_without_refresh(
        &mut self,
        name: &str,
        arguments: Value,
    ) -> ComputerUseResult<cua_driver_sdk::ToolResult> {
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        self.require_not_read_only_pixels()?;
        let mut object = arguments.as_object().cloned().ok_or_else(|| {
            ComputerUseError::new(
                ComputerUseErrorCode::InvalidAction,
                "bound CUA tool arguments must be a JSON object",
            )
        })?;
        object.insert("session".into(), json!(self.session_id));
        let result = call_driver_tool(
            &self.driver.driver,
            name,
            Value::Object(object).to_string(),
            &format!("call CUA {name}"),
        )
        .await;
        self.finish_observed_tool_attempt(&format!("call CUA {name}"), result)
    }

    async fn call_mutating_bound_tool_without_refresh(
        &mut self,
        name: &str,
        arguments: Value,
    ) -> ComputerUseResult<cua_driver_sdk::ToolResult> {
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        self.require_not_read_only_pixels()?;
        let mut object = arguments.as_object().cloned().ok_or_else(|| {
            ComputerUseError::new(
                ComputerUseErrorCode::InvalidAction,
                "bound CUA tool arguments must be a JSON object",
            )
        })?;
        object.insert("session".into(), json!(self.session_id));
        let context = format!("call CUA {name}");
        let result = await_input_call(
            self.driver
                .driver
                .call_tool(name.to_owned(), Value::Object(object).to_string()),
            INPUT_CALL_TIMEOUT,
            &context,
        )
        .await;
        let result = self.finish_typed_dispatch_result(&context, result).await;
        self.finish_observed_tool_attempt(&context, result)
    }

    async fn call_bound_tool_value(
        &mut self,
        name: &str,
        arguments: Value,
    ) -> ComputerUseResult<Value> {
        let result = self.call_bound_tool(name, arguments).await?;
        parse_bound_tool_value(name, &result)
    }

    async fn call_bound_tool_value_without_refresh(
        &mut self,
        name: &str,
        arguments: Value,
    ) -> ComputerUseResult<Value> {
        let result = self
            .call_bound_tool_without_refresh(name, arguments)
            .await?;
        parse_bound_tool_value(name, &result)
    }

    pub async fn stop(&mut self) -> ComputerUseResult<ComputerUseSessionStopResult> {
        // Revoke passive capture immediately. A pending native call is not
        // canceled by this request; its supervisor still owns ordered rollback.
        #[cfg(windows)]
        if let Some(preparation) = &self.capture_preparation {
            let _ = preparation
                .stop(dcc_cua_protocol::capture_preparation::PreparationFailure::Stopped);
        }
        if self.recording_active
            && let Err(error) = self.recording_stop().await
        {
            self.local_cleanup
                .remember(ComputerUseCleanupPhase::RecordingStop, error);
        }
        self.stop_live_observation().await;
        if !self.active {
            self.invalidate_local_session().await;
            return Ok(self.local_stop_result());
        }
        let result = if self.target.is_some()
            && matches!(self.upstream_session_state, UpstreamSessionState::Active)
        {
            match call_driver_tool(
                &self.driver.driver,
                "end_session",
                json!({"session": self.session_id}).to_string(),
                "stop CUA session",
            )
            .await
            {
                Ok(result) => ensure_tool_ok("stop CUA session", &result),
                Err(error) => Err(error),
            }
        } else {
            Ok(())
        };
        self.invalidate_local_session().await;
        result?;
        Ok(self.local_stop_result())
    }

    async fn invalidate_local_session(&mut self) {
        // Revoke capability before the first await, including if the caller
        // cancels cleanup. Owned drains below never probe a lost native target
        // or the process-global upstream recording lease.
        self.active = false;
        self.upstream_session_state = UpstreamSessionState::Inactive;
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        self.drain_unix_pixels().await;
        self.pixel_observation_route = None;
        self.last_upstream_session_refresh = None;
        self.marker.visible = false;
        self.target = None;
        // A new session must not diff against the previous one's tree.
        self.diff_baseline = None;
        self.invalidate_action_observations();
        self.post_action_live_sequence_fence = None;
        self.observation_transition_live_sequence_fence = None;
        self.recording_active = false;
        self.execution_fence.take();
        self.stop_recording_keepalive().await;
        if self.showcase.is_some() {
            let _ = self.finalize_owned_recording_video(None).await;
        }
        self.stop_live_observation().await;
        #[cfg(windows)]
        self.settle_owned_cursor_restorations().await;
    }

    fn local_stop_result(&self) -> ComputerUseSessionStopResult {
        let mut result = ComputerUseSessionStopResult::completed(
            self.marker.clone(),
            self.local_cleanup.stop_issues(),
        )
        .with_cleanup_pending(self.local_cleanup.pending());
        result.recording_video = self
            .last_recording_video
            .as_ref()
            .map(RecordingVideoTerminalEvidence::cleanup_outcome);
        #[cfg(windows)]
        if let Some(preparation) = &self.capture_preparation {
            match preparation.state() {
                Ok(state) => {
                    result.cleanup_pending |= !state.cleanup_verified;
                    result.success &= state.cleanup_verified;
                    result.capture_preparation = Some(state);
                }
                Err(_) => {
                    result.cleanup_pending = true;
                    result.success = false;
                }
            }
        }
        if self.local_cleanup.last_source.is_some() || self.local_cleanup.source_pending {
            let source = self.local_cleanup.last_source.as_ref();
            result.live_observation = Some(ComputerUseLiveObservationCleanupOutcome {
                active: false,
                cleanup_complete: source.is_some_and(|source| source["cleanup_complete"] == true)
                    && !self.local_cleanup.source_pending,
                cleanup_pending: self.local_cleanup.source_pending,
                stream_id: source.and_then(|source| source["stream_id"].as_u64()),
            });
        }
        result
    }

    fn ensure_local_cleanup_reusable(&self) -> ComputerUseResult<()> {
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        self.require_unix_cleanup_settled()?;
        if self.local_cleanup.pending() || !self.local_cleanup.issues.is_empty() {
            return Err(ComputerUseError::new(
                if self.local_cleanup.pending() {
                    ComputerUseErrorCode::CompletionUnknown
                } else {
                    ComputerUseErrorCode::CaptureFailed
                },
                "previous owned cleanup is unresolved or failed; create a new session object",
            ));
        }
        Ok(())
    }

    /// Read the owning lifecycle without starting an accessibility provider.
    pub async fn session_state(&mut self) -> ComputerUseResult<Value> {
        self.ensure_active()?;
        if !matches!(self.upstream_session_state, UpstreamSessionState::Active) {
            let native = self.window_state().await?;
            let state = super::session_status::native_window_session_state(
                native,
                &self.session_id,
                self.upstream_session_status(),
            )?;
            return Ok(attach_banner_status(state, self.banner_status()));
        }
        self.refresh_upstream_session_before_state_if_needed()
            .await?;
        let lifecycle = self
            .call_bound_tool_value_without_refresh("get_session", json!({}))
            .await?;
        let state = super::session_status::window_session_state(lifecycle, &self.session_id)?;
        Ok(attach_banner_status(state, self.banner_status()))
    }

    /// Control or inspect the visible CUA mouse marker for this session.
    pub async fn cursor_tool(&mut self, name: &str, arguments: Value) -> ComputerUseResult<Value> {
        if !cursor_tool_allowed(name) {
            return Err(ComputerUseError::new(
                ComputerUseErrorCode::InvalidAction,
                format!("cursor tool {name:?} is not exposed by this host"),
            ));
        }
        validate_native_tool_request(name, &arguments)?;
        let object = arguments.as_object().cloned().ok_or_else(|| {
            ComputerUseError::new(
                ComputerUseErrorCode::InvalidAction,
                "cursor tool arguments must be a JSON object",
            )
        })?;
        if object.contains_key("session") {
            return Err(ComputerUseError::new(
                ComputerUseErrorCode::InvalidAction,
                "cursor tool session is host-owned",
            ));
        }
        let moves_cursor = name == "move_cursor";
        if moves_cursor {
            validate_window_cursor_move(&object)?;
        }
        let enabled = match name {
            "set_agent_cursor_enabled" => Some(
                object
                    .get("enabled")
                    .and_then(Value::as_bool)
                    .ok_or_else(|| {
                        ComputerUseError::new(
                            ComputerUseErrorCode::InvalidAction,
                            "set_agent_cursor_enabled requires enabled",
                        )
                    })?,
            ),
            "set_agent_cursor" => object.get("enabled").and_then(Value::as_bool),
            _ => None,
        };
        let (driver_tool, driver_object) = match name {
            "set_agent_cursor_enabled" => ("set_agent_cursor", object),
            "set_agent_cursor_motion" => (
                "set_agent_cursor",
                serde_json::Map::from_iter([("motion".into(), Value::Object(object))]),
            ),
            "set_agent_cursor_theme" => (
                "set_agent_cursor",
                serde_json::Map::from_iter([("theme".into(), Value::Object(object))]),
            ),
            _ => (name, object),
        };
        self.ensure_active()?;
        let input_availability = if moves_cursor {
            self.require_observed_input_available()
        } else {
            Ok(())
        };
        gated_cursor_operation(
            moves_cursor,
            || input_availability,
            || async move {
                let target = if moves_cursor {
                    self.preflight_mutating_bound_tool().await?
                } else {
                    self.revalidate_observed_target().await?
                };
                let result = if moves_cursor {
                    let x = driver_object["x"].as_f64().expect("validated cursor x");
                    let y = driver_object["y"].as_f64().expect("validated cursor y");
                    let [_, _, width, height] = target.bounds;
                    if x >= f64::from(width) || y >= f64::from(height) {
                        return Err(ComputerUseError::new(
                            ComputerUseErrorCode::InvalidAction,
                            "move_cursor coordinates must stay inside the target window",
                        ));
                    }
                    // Driver 0.86.0 retired move_cursor in favor of hover via click(button="none").
                    let hover_args = json!({
                        "pid": target.pid,
                        "window_id": target.window_id,
                        "x": x,
                        "y": y,
                        "button": "none",
                        "delivery_mode": "background",
                    });
                    let result = self
                        .call_mutating_bound_tool_without_refresh("click", hover_args)
                        .await;
                    let result = self.finish_observation_sensitive_attempt(result)?;
                    self.require_observed_target_available().await?;
                    if let Err(error) = self.require_observed_input_available() {
                        return Err(interactive_desktop::mark_post_dispatch_known_error(error));
                    }
                    serde_json::from_str(&result.raw_json).map_err(|error| {
                        ComputerUseError::new(
                            ComputerUseErrorCode::BackendUnavailable,
                            format!("CUA {name} returned invalid JSON: {error}"),
                        )
                    })?
                } else {
                    self.call_bound_tool_value(driver_tool, Value::Object(driver_object))
                        .await?
                };
                if let Some(enabled) = enabled {
                    self.marker.visible = enabled;
                }
                Ok(result)
            },
        )
        .await
    }

    /// Explicitly approve pixel fallback after the window accessibility ladder is exhausted.
    pub async fn escalate(
        &mut self,
        reason: &str,
        detail: Option<&str>,
    ) -> ComputerUseResult<Value> {
        validate_escalation_request(reason, detail)?;
        self.ensure_active()?;
        #[cfg(windows)]
        {
            let target = self.require_observed_target_available().await?;
            self.activate_windows_uia_fallback(&target);
        }
        #[cfg(not(windows))]
        self.require_observed_target_available().await?;
        self.escalated = true;
        self.uia_timeout_escalated = reason == "uia_timeout";
        Ok(json!({
            "approved": true,
            "capture_scope": "window",
            "fallback": "pixel",
            "reason": reason,
            "detail": detail,
        }))
    }

    pub async fn resume_after_user_approval(&mut self) -> ComputerUseResult<Value> {
        if self.active {
            return Err(ComputerUseError::new(
                ComputerUseErrorCode::InvalidAction,
                "stop the active session before resuming after user approval",
            ));
        }
        self.start().await
    }

    /// Return the last CUA-validated exact target without exposing mutable state.
    pub fn target(&self) -> Option<Value> {
        self.target.as_ref().map(|target| json!(target))
    }

    /// Revalidate and return the current exact-window state.
    pub async fn window_state(&mut self) -> ComputerUseResult<Value> {
        self.window_state_with_frame_metadata(false).await
    }

    /// Test-only helper allowing Host request-path tests to supply a captured
    /// exact-window state payload without opening a native window.
    #[cfg(feature = "test-support")]
    #[doc(hidden)]
    pub fn set_synthetic_remote_lease_window_state(&mut self, state: Value) {
        self.synthetic_test_session = true;
        self.synthetic_remote_lease_window_state = Some(state);
    }

    /// Read-only exact-window state used for remote desktop lease renewal and
    /// preflight without clearing native frame/menu metadata or invalidating
    /// observations.
    pub async fn remote_lease_window_state(&self) -> ComputerUseResult<Value> {
        #[cfg(feature = "test-support")]
        if let Some(state) = self.synthetic_remote_lease_window_state.as_ref() {
            return Ok(state.clone());
        }
        self.ensure_active()?;
        #[cfg(windows)]
        {
            #[cfg(feature = "test-support")]
            if self.synthetic_test_session {
                return self.target.as_ref().map_or_else(
                    || {
                        Err(ComputerUseError::new(
                            ComputerUseErrorCode::TargetUnavailable,
                            "no exact window target is bound for lease inspection",
                        ))
                    },
                    |target| {
                        Ok(json!({
                            "process_id": target.pid,
                            "window_handle": target.window_id,
                            "exists": true,
                            "visible": target.is_on_screen,
                            "minimized": target.is_minimized,
                            "foreground": target.is_foreground,
                            "bounds": target.bounds,
                        }))
                    },
                );
            }
            let (pid, window_handle) =
                resolve_windows_lease_target(&self.scope, self.target.as_ref()).ok_or_else(
                    || {
                        ComputerUseError::new(
                            ComputerUseErrorCode::TargetUnavailable,
                            "no exact window target is bound for lease inspection",
                        )
                    },
                )?;
            let state = dcc_cua_platform_windows::exact_window_native_state(pid, window_handle)
                .map_err(|error| {
                    map_windows_window_mutation_error("read exact native window state", error)
                })?;
            let mut result = json!({
                "process_id": state.process_id,
                "window_handle": state.window_handle,
                "exists": true,
                "visible": state.visible && !state.minimized,
                "minimized": state.minimized,
                "maximized": state.maximized,
                "foreground": state.foreground,
                "bounds": state.bounds,
                "dpi": state.dpi,
                "visible_bounds": state.visible_bounds,
                "native_instance": state.instance,
                "backend": "windows-exact-native-state",
            });
            attach_window_occlusion(
                &mut result,
                state.process_id,
                state.window_handle,
                self.execution_fence.as_ref(),
            )?;
            Ok(result)
        }
        #[cfg(not(windows))]
        {
            #[cfg(feature = "test-support")]
            if self.synthetic_test_session
                && let Some(target) = self.target.as_ref()
            {
                return Ok(json!({
                    "process_id": target.pid,
                    "window_handle": target.window_id,
                    "exists": true,
                    "visible": target.is_on_screen,
                    "minimized": target.is_minimized,
                    "foreground": target.is_foreground,
                    "bounds": target.bounds,
                }));
            }
            let target = if self.unix_pixels.is_some() {
                self.revalidate_target()
                    .await
                    .map_err(normalize_unix_pixels_lease_error)?
            } else {
                let original = self.target.as_ref().ok_or_else(|| {
                    ComputerUseError::new(
                        ComputerUseErrorCode::TargetUnavailable,
                        "no exact window target is bound for lease inspection",
                    )
                })?;
                let rows = list_windows_with_driver(&self.driver.driver, None, false).await?;
                let target = select_bound_target_for_lease(original, rows)?;
                self.validate_target_policy(&target)?;
                target
            };
            Ok(json!({
                "process_id": target.pid,
                "window_handle": target.window_id,
                "exists": true,
                "visible": target.is_on_screen,
                "minimized": target.is_minimized,
                "foreground": target.is_foreground,
                "bounds": target.bounds,
            }))
        }
    }

    /// Explicit metadata-only observation. Internal mutation readbacks use
    /// window_state instead and never mint a subsequent movement authority.
    pub async fn native_window_state_for_frame(&mut self) -> ComputerUseResult<Value> {
        #[cfg(not(windows))]
        return Err(ComputerUseError::new(
            ComputerUseErrorCode::BackendUnavailable,
            "native frame metadata is available only on Windows",
        ));
        #[cfg(windows)]
        {
            self.native_frame_metadata = None;
            self.native_menu_metadata = None;
            #[cfg(feature = "test-support")]
            if self.synthetic_test_session {
                return Err(ComputerUseError::new(
                    ComputerUseErrorCode::BackendUnavailable,
                    "synthetic test sessions cannot read native frame metadata",
                ));
            }
            if self.pixel_observation_route != Some(PixelObservationRoute::ExplicitPixelsOnly)
                || self.scope.process_id.is_none_or(|pid| pid == 0)
                || self.scope.window_handle.is_none_or(|hwnd| hwnd == 0)
            {
                return Err(ComputerUseError::new(
                    ComputerUseErrorCode::InvalidAction,
                    "native frame metadata requires explicit pixels_only and an exact PID/HWND",
                ));
            }
            self.window_state_with_frame_metadata(true).await
        }
    }

    async fn window_state_with_frame_metadata(
        &mut self,
        mint_metadata: bool,
    ) -> ComputerUseResult<Value> {
        #[cfg(not(windows))]
        let _ = mint_metadata;
        #[cfg(windows)]
        {
            self.native_frame_metadata = None;
            self.native_menu_metadata = None;
        }
        self.ensure_active()?;
        #[cfg(all(windows, feature = "test-support"))]
        let use_native_state = !self.synthetic_test_session;
        #[cfg(all(windows, not(feature = "test-support")))]
        let use_native_state = true;
        #[cfg(windows)]
        if use_native_state && self.scope.process_id.is_some() && self.scope.window_handle.is_some()
        {
            let target = self.revalidate_observed_target().await?;
            let state =
                dcc_cua_platform_windows::exact_window_native_state(target.pid, target.window_id)
                    .map_err(|error| {
                        map_windows_window_mutation_error("read exact native window state", error)
                    });
            let state = self.finish_observation_sensitive_attempt(state)?;
            if state.minimized || !state.visible {
                self.invalidate_action_observations();
            }
            let metadata_id = if mint_metadata {
                self.remember_native_frame_metadata(state)
            } else {
                None
            };
            let mut result = json!({
                "process_id":state.process_id,"window_handle":state.window_handle,"exists":true,
                "visible":state.visible && !state.minimized,"minimized":state.minimized,
                "maximized":state.maximized,
                "foreground":state.foreground,"bounds":state.bounds,"dpi":state.dpi,
                "dpi_scale":crate::observation_bounds::dpi_scale_from_dpi(state.dpi),
                "bounds_coordinate_space":crate::observation_bounds::PHYSICAL_DESKTOP_COORDINATE_SPACE,
                "visible_bounds":state.visible_bounds,
                "native_instance":state.instance,"backend":"windows-exact-native-state",
            });
            if attach_window_occlusion(
                &mut result,
                state.process_id,
                state.window_handle,
                self.execution_fence.as_ref(),
            )
            .is_err()
            {
                result["occlusion"] = json!("unknown");
                result["root_overlap"] = Value::Null;
            }
            if let Some(id) = metadata_id {
                result["window_state_id"] = json!(id);
            }
            if mint_metadata {
                result["focused_popup_diagnostic"] =
                    json!(dcc_cua_platform_windows::native_focused_popup_diagnostic(
                        target.pid,
                        target.window_id,
                    ));
                result["native_capture_popup_inventory"] =
                    json!(dcc_cua_platform_windows::native_capture_popup_inventory(
                        target.pid,
                        target.window_id
                    ));
            }
            return Ok(result);
        }
        let target = self.revalidate_observed_target().await?;
        if target.is_minimized || !target.is_on_screen {
            self.invalidate_action_observations();
        }
        Ok(json!({
            "process_id": target.pid,
            "window_handle": target.window_id,
            "exists": true,
            "visible": target.is_on_screen,
            "minimized": target.is_minimized,
            "foreground": target.is_foreground,
            "bounds": target.bounds,
        }))
    }

    /// Read the exact target's availability without activating it or sending
    /// input. Windows always probes the PID/HWND bound at session start, even
    /// when discovery originally used a title.
    pub async fn target_availability(
        &mut self,
    ) -> ComputerUseResult<crate::ComputerUseTargetAvailability> {
        self.ensure_active()?;
        #[cfg(windows)]
        let target = {
            let original = self.target.as_ref().ok_or_else(|| {
                ComputerUseError::new(
                    ComputerUseErrorCode::MissingWindow,
                    "session target is missing",
                )
            })?;
            let exact_scope = ComputerUseTargetScope {
                process_id: Some(original.pid),
                window_handle: Some(original.window_id),
                window_title: None,
            };
            match crate::window_target::resolve_exact(&exact_scope) {
                Ok(Some(target))
                    if target.pid == original.pid && target.window_id == original.window_id =>
                {
                    target
                }
                _ => {
                    self.invalidate_action_observations();
                    return Ok(crate::ComputerUseTargetAvailability {
                        status: crate::ComputerUseTargetStatus::Unavailable,
                        code: "target_unavailable".into(),
                        visible: false,
                        minimized: false,
                        foreground: false,
                    });
                }
            }
        };
        #[cfg(not(windows))]
        let target = self.revalidate_observed_target().await?;
        let availability = crate::ComputerUseTargetAvailability {
            status: if target.is_minimized {
                crate::ComputerUseTargetStatus::Minimized
            } else if target.is_on_screen {
                crate::ComputerUseTargetStatus::Available
            } else {
                crate::ComputerUseTargetStatus::Unavailable
            },
            code: if target.is_minimized {
                "target_minimized"
            } else if target.is_on_screen {
                "target_available"
            } else {
                "target_unavailable"
            }
            .into(),
            visible: target.is_on_screen,
            minimized: target.is_minimized,
            foreground: target.is_foreground,
        };
        if availability.status != crate::ComputerUseTargetStatus::Available {
            self.invalidate_action_observations();
        }
        Ok(availability)
    }

    async fn finish_exact_activation(
        &self,
        expected: &WindowTarget,
        activation: ComputerUseToolResult,
        context: &str,
    ) -> ComputerUseResult<(WindowTarget, ComputerUseToolResult)> {
        let target = self.resolve_target().await?;
        if target.pid != expected.pid || target.window_id != expected.window_id {
            return Err(ComputerUseError::new(
                ComputerUseErrorCode::TargetUnavailable,
                format!("the exact target identity changed during {context}"),
            ));
        }
        #[cfg(windows)]
        let (target, activation) = {
            let mut target = target;
            let mut activation = activation;
            if !target.is_foreground {
                activate_windows_with_interrupt_gate(
                    dcc_cua_platform_windows::UiaTarget {
                        process_id: target.pid,
                        window_handle: target.window_id,
                    },
                    || windows_platform_window_activation_gate("exact_activation_fallback"),
                )
                .map_err(|error| {
                    map_windows_window_mutation_error("activate the exact Windows target", error)
                })?;
                target = self.resolve_target().await?;
                if target.pid != expected.pid || target.window_id != expected.window_id {
                    return Err(ComputerUseError::new(
                        ComputerUseErrorCode::TargetUnavailable,
                        format!("the exact target identity changed during {context}"),
                    ));
                }
                activation.value["fallback"] = json!("windows_exact_foreground");
            }
            (target, activation)
        };
        if !target.is_foreground {
            return Err(ComputerUseError::new(
                ComputerUseErrorCode::InputFailed,
                "CUA reported activation success but the exact target is not foreground",
            ));
        }
        Ok((target, activation))
    }

    /// Activate only the exact target through CUA's scoped window action.
    pub async fn activate(&mut self) -> ComputerUseResult<Value> {
        self.ensure_active()?;
        self.require_observed_window_activation_available()?;
        let target = self.require_observed_target_available().await?;
        #[cfg(windows)]
        {
            let expected_pid = target.pid;
            let expected_window = target.window_id;
            let (root_focus_diagnostic, alt_tap_sent) =
                self.activate_windows_with_semantic_root(&target).await?;
            let target = match self.require_observed_target_available().await {
                Ok(target) => target,
                Err(error) => {
                    return Err(if alt_tap_sent {
                        interactive_desktop::mark_error_after_input(error)
                    } else {
                        error
                    });
                }
            };
            if let Err(error) = self.require_observed_window_activation_available() {
                return Err(if alt_tap_sent {
                    interactive_desktop::mark_error_after_input(error)
                } else {
                    error
                });
            }
            if target.pid != expected_pid || target.window_id != expected_window {
                return Err(ComputerUseError::new(
                    ComputerUseErrorCode::TargetUnavailable,
                    "the exact target identity changed during session activation",
                ));
            }
            if !target.is_foreground {
                let error = ComputerUseError::new(
                    ComputerUseErrorCode::ForegroundActivationRefused,
                    "the exact Windows target is not foreground after activation",
                )
                .with_details(ComputerUseErrorDetails {
                    phase: Some(ComputerUseErrorPhase::ActivationDispatch),
                    focus_mutation_attempted: Some(true),
                    action_attempted: Some(false),
                    input_sent: Some(ComputerUseInputState::NotSent),
                    completion: Some(ComputerUseCompletionState::Known),
                    automatic_input: Some(false),
                    blind_retry: Some(false),
                    fresh_observation_required: Some(true),
                    background_delivery_viable: Some(true),
                    suggested_delivery_mode: Some("background".into()),
                    ..Default::default()
                });
                return Err(if alt_tap_sent {
                    interactive_desktop::mark_error_after_input(error)
                } else {
                    error
                });
            }
            self.target = Some(target.clone());
            let mut activation_path = json!({"path":"windows_exact_foreground"});
            if let Some(diagnostic) = root_focus_diagnostic {
                activation_path["semantic_root_focus"] = json!(diagnostic);
            }
            Ok(json!({
                "success": true,
                "target": target,
                "cua": activation_path,
                "text": "Activated the exact Windows PID/HWND target.",
                "degraded": false,
                "automatic_input": false,
                "fresh_observation_required": true,
            }))
        }
        #[cfg(not(windows))]
        {
            let result = match await_input_call(
                self.driver.driver.call_tool(
                    "bring_to_front".into(),
                    json!({
                        "pid": target.pid,
                        "window_id": target.window_id,
                        "session": self.session_id,
                    })
                    .to_string(),
                ),
                INPUT_CALL_TIMEOUT,
                "window activation",
            )
            .await
            {
                Ok(result) => result,
                Err(error) => {
                    self.invalidate_action_observations();
                    return Err(activation_completion_unknown(error));
                }
            }
            .map_err(|error| map_driver_error("activate CUA window", error))?;
            ensure_tool_ok("activate CUA window", &result)?;
            let activation = native_tool_result(result)?;
            let (target, activation) = self
                .finish_exact_activation(&target, activation, "session activation")
                .await?;
            Ok(json!({
                "success": true,
                "target": target,
                "cua": activation.value,
                "text": activation.text,
                "degraded": activation.degraded,
            }))
        }
    }

    /// Force-terminate only the exact process bound to this session.
    ///
    /// This is intentionally separate from `stop`: stopping ends the CUA
    /// control session, while termination is a destructive application
    /// operation that requires an explicit Host grant.
    pub async fn terminate_app(&mut self) -> ComputerUseResult<Value> {
        self.ensure_active()?;
        let target = self.revalidate_observed_target().await?;
        let termination = self
            .call_bound_tool_value("kill_app", json!({"pid": target.pid}))
            .await?;
        let cleanup = self.stop().await?;
        Ok(json!({
            "success": true,
            "target": target,
            "termination": termination,
            "cleanup": cleanup,
        }))
    }

    pub(super) async fn resolve_target(&self) -> ComputerUseResult<WindowTarget> {
        #[cfg(feature = "test-support")]
        if self.synthetic_test_session {
            return self.target.clone().ok_or_else(|| {
                ComputerUseError::new(
                    ComputerUseErrorCode::MissingWindow,
                    "synthetic test session target is missing",
                )
            });
        }
        #[cfg(windows)]
        if self.scope.window_handle.is_some() {
            let target = crate::window_target::resolve_exact(&self.scope)?.ok_or_else(|| {
                ComputerUseError::new(
                    ComputerUseErrorCode::MissingWindow,
                    "exact native window resolution is unavailable on this platform",
                )
            })?;
            self.validate_target_policy(&target)?;
            return Ok(target);
        }
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        if let Some(handle) = &self.unix_pixels {
            return crate::runtime::unix_pixels::operate(
                handle.clone(),
                crate::runtime::unix_pixels::NativePixels::target,
            )
            .await;
        }
        let rows = self.list_windows().await?;
        let matches = rows
            .into_iter()
            .filter(|row| self.scope.matches(row))
            .collect::<Vec<_>>();
        if matches.len() != 1 {
            return Err(ComputerUseError::new(
                ComputerUseErrorCode::MissingWindow,
                format!(
                    "expected exactly one scoped window, found {}",
                    matches.len()
                ),
            ));
        }
        let target = matches.into_iter().next().expect("one match");
        self.validate_target_policy(&target)?;
        Ok(target)
    }

    pub(super) async fn revalidate_target(&self) -> ComputerUseResult<WindowTarget> {
        let target = self.resolve_target().await?;
        let original = self.target.as_ref().ok_or_else(|| {
            ComputerUseError::new(
                ComputerUseErrorCode::MissingWindow,
                "session target is missing",
            )
        })?;
        if target.pid != original.pid || target.window_id != original.window_id {
            return Err(ComputerUseError::new(
                ComputerUseErrorCode::TargetUnavailable,
                "the exact target identity changed",
            ));
        }
        Ok(target)
    }

    async fn list_windows(&self) -> ComputerUseResult<Vec<WindowTarget>> {
        let query = crate::ComputerUseWindowQuery {
            process_id: self.scope.process_id,
            window_handle: self.scope.window_handle,
            window_title: self.scope.window_title.clone(),
            ..Default::default()
        };
        let mut windows = query
            .filter_inventory(
                list_windows_with_driver(&self.driver.driver, self.scope.process_id, false).await?,
            )?
            .into_iter()
            .filter_map(|value| WindowTarget::from_value(&value))
            .collect::<Vec<_>>();
        mark_foreground_window(&mut windows);
        Ok(windows)
    }
}

#[cfg(windows)]
fn attach_window_occlusion(
    result: &mut Value,
    process_id: u32,
    window_handle: u64,
    execution_fence: Option<&SessionExecutionFence>,
) -> ComputerUseResult<()> {
    attach_window_occlusion_with(
        result,
        execution_fence,
        |fence| {
            fence.begin_capture_exclusion().map_err(|error| {
                map_indicator_error(
                    "exclude the execution fence from exact-window occlusion check",
                    error,
                )
            })
        },
        || {
            crate::with_current_task_trusted_buddy_overlay_pid(|| {
                dcc_cua_platform_windows::exact_window_pixel_evidence(process_id, window_handle)
            })
        },
    )
}

#[cfg(windows)]
fn attach_window_occlusion_with<F, G>(
    result: &mut Value,
    execution_fence: Option<&F>,
    begin_exclusion: impl FnOnce(&F) -> ComputerUseResult<G>,
    read_evidence: impl FnOnce() -> Result<
        dcc_cua_platform_windows::ExactWindowPixelEvidence,
        dcc_cua_platform_windows::VisibleWindowCaptureError,
    >,
) -> ComputerUseResult<()> {
    let _capture_exclusion = execution_fence.map(begin_exclusion).transpose()?;
    match read_evidence() {
        Ok(evidence) => {
            if evidence.unobscured {
                result["occlusion"] = json!("clear");
                result["root_overlap"] = json!(false);
            } else if let Some(failure) = evidence.visibility_failure {
                let is_root_overlap = failure.reason
                    == dcc_cua_platform_windows::VisibleWindowCaptureReason::RootOverlap;
                result["occlusion"] = json!(if is_root_overlap {
                    "root_overlap"
                } else {
                    "obstructed"
                });
                result["root_overlap"] = json!(is_root_overlap);
                if is_root_overlap {
                    result["occlusion_blocker_process_id"] = json!(failure.blocker_process_id);
                    result["occlusion_blocker_window_handle"] =
                        json!(failure.blocker_window_handle);
                }
            } else {
                result["occlusion"] = json!("unknown");
                result["root_overlap"] = Value::Null;
            }
        }
        Err(_) => {
            result["occlusion"] = json!("unknown");
            result["root_overlap"] = Value::Null;
        }
    }
    Ok(())
}

#[cfg(any(windows, test))]
fn resolve_windows_lease_target(
    scope: &crate::ComputerUseTargetScope,
    target: Option<&WindowTarget>,
) -> Option<(u32, u64)> {
    let pid = scope.process_id.or_else(|| target.map(|t| t.pid))?;
    let window_handle = scope
        .window_handle
        .or_else(|| target.map(|t| t.window_id))?;
    Some((pid, window_handle))
}

#[cfg(any(not(windows), test))]
fn normalize_unix_pixels_lease_error(mut error: ComputerUseError) -> ComputerUseError {
    if error.code == ComputerUseErrorCode::InvalidTarget
        && matches!(
            error.message.as_str(),
            "XID does not advertise the explicitly selected PID"
                | "the bound Linux process instance changed"
                | "the bound X11 window was destroyed or its owner changed; explicitly bind a new session"
                | "X11 pixel binding is no longer usable"
                | "the exact X11 title selector changed"
                | "the retained macOS process instance changed"
                | "the selected CGWindowID is no longer owned by the bound PID"
                | "macOS process instance is unavailable"
                | "macOS process identity changed"
                | "the macOS window no longer matches its original scope"
        )
    {
        error.code = ComputerUseErrorCode::TargetUnavailable;
    }
    error
}

#[cfg(any(not(windows), test))]
fn select_bound_target_for_lease(
    original: &WindowTarget,
    rows: Vec<Value>,
) -> ComputerUseResult<WindowTarget> {
    let query = crate::ComputerUseWindowQuery {
        process_id: Some(original.pid),
        window_handle: Some(original.window_id),
        ..Default::default()
    };
    let filtered = query.filter_inventory(rows.clone())?;
    if filtered.len() != 1 {
        return Err(ComputerUseError::new(
            ComputerUseErrorCode::TargetUnavailable,
            format!(
                "expected exactly one bound window during lease inspection, found {}",
                filtered.len()
            ),
        ));
    }
    let mut all_windows = rows
        .into_iter()
        .filter_map(|value| WindowTarget::from_value(&value))
        .collect::<Vec<_>>();
    // Mark foreground across the full inventory before selecting the bound
    // window so z-index fallback cannot report a background target as active.
    if !all_windows.iter().any(|window| window.is_foreground) {
        mark_foreground_by_z_index(&mut all_windows);
    }
    all_windows
        .into_iter()
        .find(|row| row.pid == original.pid && row.window_id == original.window_id)
        .ok_or_else(|| {
            ComputerUseError::new(
                ComputerUseErrorCode::TargetUnavailable,
                "bound window is missing from lease inspection inventory",
            )
        })
}
