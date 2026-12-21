use super::*;

#[cfg(any(windows, test))]
pub(in crate::runtime) fn ensure_batch_step_keeps_foreground(
    preserve_batch_observation: bool,
    delivery_mode: Option<&str>,
    target_is_foreground: bool,
) -> ComputerUseResult<()> {
    if preserve_batch_observation && delivery_mode == Some("foreground") && !target_is_foreground {
        return Err(ComputerUseError::new(
            ComputerUseErrorCode::ForegroundActivationRefused,
            "batch step lost target foreground focus after observation; take a fresh snapshot before retrying",
        ));
    }
    Ok(())
}

pub(super) fn attach_post_dispatch_result_conversion_details(
    error: ComputerUseError,
) -> ComputerUseError {
    if error.details.is_some() {
        return error;
    }
    let code = error.code;
    ComputerUseError::new(code, error.message).with_details(ComputerUseErrorDetails {
        phase: Some(ComputerUseErrorPhase::ActionDispatch),
        action_attempted: Some(true),
        input_sent: Some(ComputerUseInputState::Sent),
        completion: Some(ComputerUseCompletionState::Known),
        session_remains_active: Some(true),
        automatic_input: Some(false),
        blind_retry: Some(false),
        fresh_observation_required: Some(true),
        ..Default::default()
    })
}

impl ComputerUseSession {
    /// Run deterministic action-shape and observation-binding validation for one
    /// batch step before acquiring the raw input queue or dispatching any input.
    pub fn validate_batch_step_preflight(
        &self,
        action: &ComputerUseAction,
        total_steps: usize,
    ) -> ComputerUseResult<()> {
        #[cfg(windows)]
        let exact_windows_pixels =
            self.pixel_observation_route == Some(PixelObservationRoute::ExplicitPixelsOnly);
        #[cfg(not(windows))]
        let exact_windows_pixels = false;
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        let unix_input = matches!(
            self.upstream_session_state,
            UpstreamSessionState::UnixPixelsOnly {
                input_available: true
            }
        ) && matches!(
            action.action.as_str(),
            "move" | "click" | "drag" | "key_sequence"
        );
        #[cfg(not(any(target_os = "linux", target_os = "macos")))]
        let unix_input = false;
        validate_action(action)?;
        validate_action_route(action, exact_windows_pixels || unix_input)?;
        validate_window_action_coordinates(action)?;
        if let Some(observation) = &self.observation {
            validate_action_observation(action, observation)?;
        }
        if total_steps > 1
            && action.delivery_mode.as_deref() == Some("foreground")
            && self
                .target
                .as_ref()
                .is_some_and(|target| !target.is_foreground)
        {
            return Err(ComputerUseError::new(
                ComputerUseErrorCode::ForegroundActivationRefused,
                "multi-step foreground batches require the target window to already be in the foreground",
            ));
        }
        Ok(())
    }

    /// Execute one scoped action through CUA after a fresh target fence.
    pub async fn perform_action(
        &mut self,
        action: &ComputerUseAction,
    ) -> ComputerUseResult<ComputerUseToolResult> {
        self.perform_action_with_deadline(action, None).await
    }

    /// Apply a trusted task deadline to native timeline dispatch. The deadline
    /// comes from the Host lease, never from the requested action payload.
    pub async fn perform_action_with_deadline(
        &mut self,
        action: &ComputerUseAction,
        authorization_deadline: Option<Instant>,
    ) -> ComputerUseResult<ComputerUseToolResult> {
        self.perform_action_with_deadline_inner(action, authorization_deadline, false)
            .await
    }

    /// Execute one step inside a bounded batch while preserving the batch's
    /// active observation across intermediate steps. Callers must invoke
    /// `finish_batch_observations` when the batch completes or aborts.
    pub async fn perform_batch_step_with_deadline(
        &mut self,
        action: &ComputerUseAction,
        authorization_deadline: Option<Instant>,
    ) -> ComputerUseResult<ComputerUseToolResult> {
        let result = self
            .perform_action_with_deadline_inner(action, authorization_deadline, true)
            .await?;
        if result.status == ComputerUseToolStatus::Succeeded {
            self.mark_windows_uia_batch_mutated();
        }
        Ok(result)
    }

    /// Discard batch-scoped observation caches after a batch completes or fails.
    pub fn finish_batch_observations(&mut self) {
        self.invalidate_action_observations();
    }

    /// Returns true when a contiguous slice of `key_sequence` batch steps can
    /// share a single native Windows pixel input epoch and backend.
    pub fn can_coalesce_batch_key_sequences(&self, actions: &[ComputerUseAction]) -> bool {
        #[cfg(windows)]
        {
            #[cfg(feature = "test-support")]
            if self.synthetic_test_session {
                return false;
            }
            actions.len() >= 2
                && self.pixel_observation_route == Some(PixelObservationRoute::ExplicitPixelsOnly)
                && self.capture_popup_metadata.is_none()
                && actions.iter().all(|a| a.action == "key_sequence")
        }
        #[cfg(not(windows))]
        {
            let _ = actions;
            false
        }
    }

    /// Execute a contiguous run of `pixels_only` `key_sequence` steps under one
    /// owned execution-fence suppression lease and native backend.
    pub async fn perform_batch_key_sequences_with_deadline(
        &mut self,
        actions: &[ComputerUseAction],
        authorization_deadline: Option<Instant>,
    ) -> Result<Vec<ComputerUseToolResult>, (Vec<ComputerUseToolResult>, ComputerUseError)> {
        #[cfg(not(windows))]
        {
            let _ = (actions, authorization_deadline);
            Err((
                Vec::new(),
                ComputerUseError::new(
                    ComputerUseErrorCode::BackendUnavailable,
                    "coalesced key-sequence batch is only supported on Windows pixels_only sessions",
                ),
            ))
        }
        #[cfg(windows)]
        {
            if self.pixel_observation_route != Some(PixelObservationRoute::ExplicitPixelsOnly)
                || self.capture_popup_metadata.is_some()
                || actions.iter().any(|action| action.action != "key_sequence")
            {
                return Err((
                    Vec::new(),
                    ComputerUseError::new(
                        ComputerUseErrorCode::InvalidAction,
                        "coalesced batch requires explicit-pixels key_sequence actions without pending capture popup metadata",
                    ),
                ));
            }
            if authorization_deadline.is_none() {
                return Err((
                    Vec::new(),
                    ComputerUseError::new(
                        ComputerUseErrorCode::InvalidAction,
                        "key_sequence requires a trusted task deadline",
                    ),
                ));
            }
            let pixel_started_generation = dcc_cua_interrupt::interrupt_generation();
            if let Err(err) = self.ensure_active() {
                return Err((Vec::new(), err));
            }
            let observation = match self.observation.clone() {
                Some(obs) => obs,
                None => {
                    return Err((
                        Vec::new(),
                        ComputerUseError::new(
                            ComputerUseErrorCode::StaleObservation,
                            "take a screenshot before performing Computer Use actions",
                        ),
                    ));
                }
            };
            for action in actions {
                if let Err(err) = validate_action(action)
                    .and_then(|()| validate_action_route(action, true))
                    .and_then(|()| validate_window_action_coordinates(action))
                {
                    return Err((Vec::new(), err));
                }
                if action.observation_id.as_deref() != Some(observation.observation_id.as_str()) {
                    return Err((
                        Vec::new(),
                        ComputerUseError::new(
                            ComputerUseErrorCode::StaleObservation,
                            "action observation_id does not match the latest screenshot",
                        ),
                    ));
                }
                if let Err(err) = validate_action_observation(action, &observation) {
                    return Err((Vec::new(), err));
                }
            }
            let target = match self.require_observed_target_available().await {
                Ok(t) => t,
                Err(err) => return Err((Vec::new(), err)),
            };
            if target.window_id != observation.window_handle || target.pid != observation.process_id
            {
                return Err((
                    Vec::new(),
                    ComputerUseError::new(
                        ComputerUseErrorCode::StaleObservation,
                        "the exact target window changed after the screenshot",
                    ),
                ));
            }
            if let Err(err) = self
                .reject_owned_modal_takeover(&target)
                .and_then(|()| self.require_observed_input_available())
            {
                return Err((Vec::new(), err));
            }
            let owner =
                match self.pixel_input_owner(pixel_started_generation, authorization_deadline) {
                    Ok(owner) => owner,
                    Err(err) => return Err((Vec::new(), err)),
                };
            match super::windows_pixel_input::perform_exact_pixel_key_sequence_batch(
                actions,
                &observation,
                &self.scope,
                &self.session_id,
                &target,
                owner,
            )
            .await
            {
                Ok(results) => {
                    let completed = results
                        .into_iter()
                        .map(|r| self.complete_action(r))
                        .collect();
                    Ok(completed)
                }
                Err((done, err)) => {
                    self.invalidate_action_observations();
                    let completed = done.into_iter().map(|r| self.complete_action(r)).collect();
                    let err = match self.finish_observation_sensitive_attempt::<()>(Err(err)) {
                        Ok(()) => unreachable!(),
                        Err(e) => e,
                    };
                    Err((completed, err))
                }
            }
        }
    }

    async fn perform_action_with_deadline_inner(
        &mut self,
        action: &ComputerUseAction,
        authorization_deadline: Option<Instant>,
        preserve_batch_observation: bool,
    ) -> ComputerUseResult<ComputerUseToolResult> {
        if action.action == "key_sequence" && authorization_deadline.is_none() {
            return Err(ComputerUseError::new(
                ComputerUseErrorCode::InvalidAction,
                "key_sequence requires a trusted task deadline",
            ));
        }
        #[cfg(windows)]
        let capture_popup_metadata = self.capture_popup_metadata.take();
        #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
        let pixel_started_generation = dcc_cua_interrupt::interrupt_generation();
        self.ensure_active()?;
        #[cfg(windows)]
        let exact_windows_pixels =
            self.pixel_observation_route == Some(PixelObservationRoute::ExplicitPixelsOnly);
        #[cfg(not(windows))]
        let exact_windows_pixels = false;
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        let unix_input = matches!(
            self.upstream_session_state,
            UpstreamSessionState::UnixPixelsOnly {
                input_available: true
            }
        ) && matches!(
            action.action.as_str(),
            "move" | "click" | "drag" | "key_sequence"
        );
        #[cfg(not(any(target_os = "linux", target_os = "macos")))]
        let unix_input = false;
        validate_action_route(action, exact_windows_pixels || unix_input)?;
        validate_window_action_coordinates(action)?;
        let observation = self.observation.clone().ok_or_else(|| {
            ComputerUseError::new(
                ComputerUseErrorCode::StaleObservation,
                "take a screenshot before performing Computer Use actions",
            )
        })?;
        if action.observation_id.as_deref() != Some(observation.observation_id.as_str()) {
            return Err(ComputerUseError::new(
                ComputerUseErrorCode::StaleObservation,
                "action observation_id does not match the latest screenshot",
            ));
        }
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        if unix_input {
            return self
                .guarded_unix_action(
                    action,
                    observation,
                    authorization_deadline,
                    pixel_started_generation,
                    preserve_batch_observation,
                )
                .await;
        }
        if self.action_requires_current_upstream_evidence(action, &observation) {
            self.require_current_upstream_session_for_evidence()?;
        }
        let target = self.require_observed_target_available().await?;
        if target.window_id != observation.window_handle || target.pid != observation.process_id {
            return Err(ComputerUseError::new(
                ComputerUseErrorCode::StaleObservation,
                "the exact target window changed after the screenshot",
            ));
        }
        reject_ambiguous_embedded_browser_navigation(action, &target)?;
        self.reject_owned_modal_takeover(&target)?;
        if action_requires_physical_input_desktop(action, &observation) {
            self.require_observed_input_available()?;
        }
        validate_action_observation(action, &observation)?;
        #[cfg(windows)]
        if self.pixel_observation_route == Some(PixelObservationRoute::ExplicitPixelsOnly) {
            #[cfg(feature = "test-support")]
            if self.synthetic_test_session {
                return Err(ComputerUseError::new(
                    ComputerUseErrorCode::BackendUnavailable,
                    "synthetic sessions cannot dispatch native pixel input",
                ));
            }
            let capture_popup = capture_popup::keyboard_context(
                capture_popup_metadata,
                action,
                &observation,
                &self.scope,
                &self.session_id,
            )?;
            let outcome =
                super::windows_pixel_input::perform_exact_pixel_action_with_capture_popup(
                    action,
                    &observation,
                    &self.scope,
                    &self.session_id,
                    &target,
                    self.pixel_input_owner(pixel_started_generation, authorization_deadline)?,
                    capture_popup,
                )
                .await;
            // A native dispatch or uncertain partial result must never reuse its token.
            if !preserve_batch_observation || outcome.is_err() {
                self.invalidate_action_observations();
            }
            let result = self.finish_observation_sensitive_attempt(outcome)?;
            return Ok(self.complete_action(result));
        }
        if let Some(reason) = explicit_input_backend_rejection(action) {
            let backend_id = action.input_backend_id.as_deref().unwrap_or_default();
            let mut result = input_backend_rejection_result(backend_id, &reason, &target);
            result.value = json!({
                "success": false,
                "action": action,
                "target": target,
                "marker": self.marker,
                "capture_provenance": observation.capture_provenance,
                "cua": result.value,
            });
            return Ok(self.complete_action(result));
        }
        #[cfg(windows)]
        if is_windows_uia_semantic_action(action, &observation) {
            let fallback = self.windows_uia.as_ref().ok_or_else(|| {
                ComputerUseError::new(
                    ComputerUseErrorCode::StaleObservation,
                    "take a fresh Windows UIA snapshot before performing this semantic action",
                )
            })?;
            // UIA Invoke/Toggle/Value patterns are semantic automation, not
            // physical pointer or keyboard injection. Keep the truthful
            // generic activity while the platform adapter performs them.
            let result = if preserve_batch_observation {
                fallback.perform_batch_step(action).await
            } else {
                fallback.perform(action).await
            }
            .map_err(|error| {
                self.enrich_unsupported_element_click_error(action, &observation, error)
            });
            let result = self.finish_local_mutation_attempt(result);
            let mut result = self.finish_observation_sensitive_attempt(result)?;
            crate::windows_uia_fallback::wrap_windows_uia_action_result(
                &mut result,
                action,
                &target,
                &self.marker,
                &observation.capture_provenance,
            );
            return Ok(if preserve_batch_observation {
                self.complete_action(result)
            } else {
                let idle = self.take_confirmed_readback(action, &result);
                let completed = self.complete_mutating_action(result);
                self.uia_readback = idle;
                completed
            });
        }
        self.require_observed_input_available()?;
        let fallback = observation.capture_provenance["accessibility_available"] == false;
        let resolved_action = if fallback {
            None
        } else {
            self.resolve_sdk_element_action(action, &observation)?
        };
        let sdk_action = resolved_action.as_ref().unwrap_or(action);
        let local_coordinates = fallback || Self::action_uses_local_window_coordinates(sdk_action);
        let visual_action;
        let effective_action = if local_coordinates {
            visual_action = action_for_window_visual_fallback(sdk_action, &observation)?;
            &visual_action
        } else {
            sdk_action
        };
        let held_click = held_coordinate_click_as_drag(effective_action);
        let effective_action = held_click.as_ref().unwrap_or(effective_action);
        #[cfg(windows)]
        let uses_local_windows_fast_path = fallback
            || effective_action.input_backend_id.is_some()
            || uses_windows_local_foreground_path(effective_action);
        #[cfg(windows)]
        if uses_local_windows_fast_path
            && let Some(mut result) = windows_fast_preflight_rejection(effective_action, &target)
        {
            result.value = json!({
                "success": false,
                "action": action,
                "target": target,
                "marker": self.marker,
                "capture_provenance": observation.capture_provenance,
                "cua": result.value,
            });
            return Ok(self.complete_action(result));
        }
        #[cfg(windows)]
        let (target, implicit_input_sent) = if effective_action.delivery_mode.as_deref()
            == Some("foreground")
            && !target.is_foreground
        {
            super::action_dispatch::ensure_batch_step_keeps_foreground(
                preserve_batch_observation,
                effective_action.delivery_mode.as_deref(),
                target.is_foreground,
            )?;
            let activation_preflight = self.require_observed_input_available();
            let sent = self.run_gated_implicit_activation_attempt(activation_preflight, || {
                activate_windows_with_interrupt_gate_reporting_input(
                    dcc_cua_platform_windows::UiaTarget {
                        process_id: target.pid,
                        window_handle: target.window_id,
                    },
                    || windows_platform_input_gate("foreground_action_activation"),
                )
                .map_err(|error| {
                    map_windows_window_mutation_error(
                        "activate the exact Windows target before pointer input",
                        error,
                    )
                })
            })?;
            let target = match self.require_observed_target_available().await {
                Ok(target) => target,
                Err(error) => {
                    return Err(if sent {
                        interactive_desktop::mark_error_after_input(error)
                    } else {
                        error
                    });
                }
            };
            if let Err(error) = self.require_observed_input_available() {
                return Err(if sent {
                    interactive_desktop::mark_error_after_input(error)
                } else {
                    error
                });
            }
            if !target.is_foreground {
                let error = ComputerUseError::new(
                    ComputerUseErrorCode::InputFailed,
                    "the exact Windows target is not foreground before pointer input",
                );
                return Err(if sent {
                    interactive_desktop::mark_error_after_input(error)
                } else {
                    error
                });
            }
            (target, sent)
        } else {
            (target, false)
        };
        #[cfg(windows)]
        if uses_local_windows_fast_path {
            let fast_result = perform_windows_foreground_fast_action(
                effective_action,
                &self.session_id,
                &target,
                self.suppress_upstream_cursor_marker,
                preserve_batch_observation,
                implicit_input_sent,
            )
            .await;
            let fast_result = self.finish_local_mutation_attempt(fast_result);
            if let Some(mut result) = self.finish_observation_sensitive_attempt(fast_result)? {
                let success = result.status == ComputerUseToolStatus::Succeeded;
                result.value = json!({
                    "success": success,
                    "action": action,
                    "target": target,
                    "marker": self.marker,
                    "capture_provenance": observation.capture_provenance,
                    "cua": result.value,
                });
                return Ok(
                    if preserve_batch_observation
                        && result.status == ComputerUseToolStatus::Succeeded
                    {
                        self.complete_action(result)
                    } else {
                        self.complete_attempted_fast_action(result)
                    },
                );
            }
        }
        #[cfg(windows)]
        let target = {
            let target = self.require_observed_target_available().await?;
            if target.window_id != observation.window_handle || target.pid != observation.process_id
            {
                return Err(ComputerUseError::new(
                    ComputerUseErrorCode::StaleObservation,
                    "the exact target window changed before Windows input dispatch",
                ));
            }
            self.require_observed_input_available()?;
            target
        };
        #[cfg(windows)]
        if effective_action.action == "move"
            && effective_action.delivery_mode.as_deref() == Some("foreground")
        {
            let mut point = json!({"x": effective_action.x, "y": effective_action.y});
            map_window_cursor_move(
                point.as_object_mut().expect("cursor point is an object"),
                &target,
            )?;
            let x = point["x"].as_f64().expect("validated cursor x") as i32;
            let y = point["y"].as_f64().expect("validated cursor y") as i32;
            let activation_preflight = self.require_observed_input_available();
            super::action_dispatch::ensure_batch_step_keeps_foreground(
                preserve_batch_observation,
                effective_action.delivery_mode.as_deref(),
                target.is_foreground,
            )?;
            if preserve_batch_observation {
                activation_preflight?;
            } else {
                self.run_gated_implicit_activation_attempt(activation_preflight, || {
                    activate_windows_with_interrupt_gate(
                        dcc_cua_platform_windows::UiaTarget {
                            process_id: target.pid,
                            window_handle: target.window_id,
                        },
                        || windows_platform_input_gate("foreground_cursor_move"),
                    )
                    .map_err(|error| {
                        map_windows_window_mutation_error(
                            "validate the exact Windows target before moving the pointer",
                            error,
                        )
                    })
                })?;
            }
            {
                let result = dcc_cua_platform_windows::move_cursor_desktop(x, y).map_err(|error| {
                    ComputerUseError::new(
                        ComputerUseErrorCode::BackendUnavailable,
                        format!("move foreground cursor: {error}"),
                    )
                });
                self.finish_local_mutation_attempt(result)?;
            }
            let result = ComputerUseToolResult {
                status: ComputerUseToolStatus::Succeeded,
                value: json!({
                    "success": true,
                    "action": action,
                    "target": target,
                    "marker": self.marker,
                    "capture_provenance": observation.capture_provenance,
                    "cua": {"scope": "window", "path": "SetCursorPos", "x": x, "y": y},
                }),
                text: format!("Moved the OS pointer inside the target window to ({x}, {y})."),
                images: Vec::new(),
                degraded: false,
            };
            return Ok(if preserve_batch_observation {
                self.complete_action(result)
            } else {
                self.complete_mutating_action(result)
            });
        }
        #[cfg(windows)]
        if should_use_windows_foreground_unicode_type(effective_action) {
            let preflight = self.require_observed_input_available();
            super::action_dispatch::ensure_batch_step_keeps_foreground(
                preserve_batch_observation,
                effective_action.delivery_mode.as_deref(),
                target.is_foreground,
            )?;
            if preserve_batch_observation {
                preflight?;
            } else {
                self.run_gated_implicit_activation_attempt(preflight, || {
                    activate_target_for_foreground_unicode_type(&target)
                })?;
            }
            let result = perform_windows_foreground_unicode_type(
                action,
                effective_action,
                &target,
                &self.marker,
                &observation.capture_provenance,
            )
            .await;
            let result = self.finish_local_mutation_attempt(result)?;
            return Ok(if preserve_batch_observation {
                self.complete_action(result)
            } else {
                self.complete_mutating_action(result)
            });
        }
        self.require_current_upstream_session_for_evidence()?;
        let command = Self::sdk_action_command(
            effective_action,
            &self.session_id,
            &target,
            local_coordinates,
        )?;
        let name = command.tool;
        let result = await_input_call(
            self.driver
                .driver
                .call_tool(name.to_owned(), command.arguments.to_string()),
            INPUT_CALL_TIMEOUT,
            "action",
        )
        .await;
        let result = if preserve_batch_observation {
            self.finish_typed_dispatch_result_for_batch(&format!("execute CUA {name}"), result)
                .await
        } else {
            self.finish_typed_dispatch_result(&format!("execute CUA {name}"), result)
                .await
        };
        let result = self.finish_observation_sensitive_attempt(result)?;
        let validation = ensure_tool_ok(&format!("execute CUA {name}"), &result);
        self.finish_observation_sensitive_attempt(validation)?;
        let result =
            native_tool_result(result).map_err(attach_post_dispatch_result_conversion_details);
        let mut result = self.finish_observation_sensitive_attempt(result)?;
        result.value = json!({
            "success": true,
            "action": action,
            "target": target,
            "marker": self.marker,
            "capture_provenance": observation.capture_provenance,
            "cua": result.value,
        });
        Ok(self.complete_action(result))
    }
}
