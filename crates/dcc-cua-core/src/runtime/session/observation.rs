use super::*;
#[cfg(windows)]
use crate::pixel_timing::{PixelObservationPhase as PixelPhase, PixelObservationTimer};

pub(crate) mod live_snapshot;
use live_snapshot::EncodedLiveSnapshot;

fn live_snapshot_dimensions(
    source: (u32, u32),
    max_dimension: u32,
    physical: bool,
) -> ComputerUseResult<(u32, u32)> {
    if physical {
        // A resize between route selection and frame arrival cannot silently
        // turn a one-to-one native observation into a scaled input token.
        if source.0.max(source.1) > max_dimension {
            return Err(ComputerUseError::new(
                ComputerUseErrorCode::StaleObservation,
                "physical frame grew beyond the live snapshot limit during capture",
            ));
        }
        return Ok(source);
    }
    Ok(fit_dimensions_with_bounds(
        source.0,
        source.1,
        max_dimension,
        max_dimension,
    ))
}

fn require_actionable_native_frame(
    preparation: Option<&dcc_cua_showcase::PreparedCaptureFrameProvenance>,
) -> ComputerUseResult<()> {
    if preparation.is_some() {
        return Err(ComputerUseError::new(
            ComputerUseErrorCode::InvalidAction,
            "passive prepared pixels cannot become actionable observation evidence; start a fresh ordinary capture source",
        )
        .with_details(ComputerUseErrorDetails {
            action_attempted: Some(false),
            input_sent: Some(ComputerUseInputState::NotSent),
            automatic_rebind: Some(false),
            ..Default::default()
        }));
    }
    Ok(())
}

pub(super) fn require_sdk_window_image(
    result: &cua_driver_sdk::ToolResult,
) -> ComputerUseResult<&cua_driver_sdk::ImageContent> {
    result.images.first().ok_or_else(|| {
        // A successful SDK tree response can still carry a capture failure.
        // Keep its diagnostic without treating the tree as a pixel observation.
        let reason = result
            .structured_json
            .as_deref()
            .and_then(|raw| serde_json::from_str::<Value>(raw).ok())
            .and_then(|value| value.get("screenshot_error")?.as_str().map(str::to_owned))
            .filter(|reason| !reason.trim().is_empty());
        let message = match reason {
            Some(reason) => format!("CUA window state returned no screenshot: {reason}"),
            None => "CUA window state returned no screenshot".into(),
        };
        ComputerUseError::new(ComputerUseErrorCode::CaptureFailed, message)
    })
}

impl ComputerUseSession {
    /// Report whether a user-confirmed action must renew its exact-target
    /// evidence before dispatch. The renewal itself remains read-only; callers
    /// must still preserve the original action and authorization binding.
    #[must_use]
    pub fn confirmed_action_evidence_refresh_due(&self) -> bool {
        self.active
            && matches!(self.upstream_session_state, UpstreamSessionState::Active)
            && self.upstream_session_refresh_due()
    }

    pub(crate) fn finish_observation_sensitive_attempt<T>(
        &mut self,
        mut result: ComputerUseResult<T>,
    ) -> ComputerUseResult<T> {
        if let Err(error) = &mut result
            && error.code == ComputerUseErrorCode::InteractiveDesktopUnavailable
        {
            let details = error.details.get_or_insert_default();
            details.local_session_invalidated.get_or_insert(false);
            details.session_remains_active.get_or_insert(self.active);
        }
        if result
            .as_ref()
            .is_err_and(|error| error.code == ComputerUseErrorCode::MissingWindow)
        {
            // The exact PID/HWND fence no longer exists. Drop local target
            // ownership now so stop() cannot re-enter an upstream provider
            // that was bound to the vanished window.
            self.target = None;
        }
        if result.as_ref().is_err_and(|error| {
            matches!(
                error.code,
                ComputerUseErrorCode::MissingWindow
                    | ComputerUseErrorCode::InvalidTarget
                    | ComputerUseErrorCode::TargetMinimized
                    | ComputerUseErrorCode::TargetUnavailable
                    | ComputerUseErrorCode::BlankCapture
                    | ComputerUseErrorCode::InteractiveDesktopUnavailable
            )
        }) {
            self.invalidate_action_observations();
        }
        result
    }

    pub(super) fn reject_owned_modal_takeover(
        &mut self,
        target: &WindowTarget,
    ) -> ComputerUseResult<()> {
        #[cfg(windows)]
        if let Some(modal) = crate::window_target::windows_foreground_owned_takeover(target)? {
            // Detection never widens the exact target grant. Clear the stale
            // parent Banner and require a fresh explicit PID/HWND bind.
            self.execution_fence = None;
            return Err(ComputerUseError::new(
                ComputerUseErrorCode::TargetModalChanged,
                "a same-process owned window has taken over input",
            )
            .with_details(ComputerUseErrorDetails {
                phase: Some(ComputerUseErrorPhase::PreDispatch),
                action_attempted: Some(false),
                input_sent: Some(ComputerUseInputState::NotSent),
                automatic_rebind: Some(false),
                explicit_rebind_required: Some(true),
                suggested_target: Some(ComputerUseTargetScope {
                    process_id: Some(modal.pid),
                    window_handle: Some(modal.window_id),
                    window_title: Some(modal.title),
                }),
                ..Default::default()
            }));
        }
        #[cfg(not(windows))]
        let _ = target;
        Ok(())
    }
}

impl ComputerUseSession {
    pub async fn screenshot(&mut self) -> ComputerUseResult<ComputerUseScreenshot> {
        self.screenshot_with_bounds(DEFAULT_SNAPSHOT_MAX_ELEMENTS, DEFAULT_SNAPSHOT_MAX_DEPTH)
            .await
    }

    /// Capture pixels for the exact PID/HWND without consulting accessibility.
    pub async fn screenshot_pixels_only(&mut self) -> ComputerUseResult<ComputerUseScreenshot> {
        self.screenshot_pixels_only_with_diagnostics(false).await
    }

    /// Explicit opt-in byte summaries; available only on the pixels-only route.
    pub async fn screenshot_pixels_only_with_diagnostics(
        &mut self,
        capture_diagnostics: bool,
    ) -> ComputerUseResult<ComputerUseScreenshot> {
        #[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
        let _ = capture_diagnostics;
        #[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
        return Err(ComputerUseError::new(
            ComputerUseErrorCode::BackendUnavailable,
            "pixels-only exact native window capture is unavailable on this platform",
        ));
        #[cfg(target_os = "linux")]
        if self.unix_pixels.is_some() && self.live_observation.is_some() && !capture_diagnostics {
            return self.live_observation_screenshot().await;
        }
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        return self.screenshot_unix_pixels(capture_diagnostics).await;
        #[cfg(windows)]
        self.screenshot_pixels_only_timed(capture_diagnostics, PixelObservationTimer::default())
            .await
    }

    /// Same exact-window capture path, with optional content-free phase timing.
    #[cfg(windows)]
    pub async fn screenshot_pixels_only_timed(
        &mut self,
        capture_diagnostics: bool,
        timer: PixelObservationTimer<'_>,
    ) -> ComputerUseResult<ComputerUseScreenshot> {
        self.ensure_active()?;
        self.require_capture_preparation_settled()?;
        if self.pixel_observation_route != Some(PixelObservationRoute::ExplicitPixelsOnly) {
            return Err(ComputerUseError::new(
                ComputerUseErrorCode::InvalidAction,
                "pixels-only capture requires start_pixels_only on the same exact-window session",
            ));
        }
        if self
            .live_observation
            .as_ref()
            .is_some_and(|live| live.use_for_pixel_snapshot(capture_diagnostics))
        {
            return self.live_observation_screenshot().await;
        }
        let target = timer
            .measure(
                PixelPhase::InitialTarget,
                self.require_observed_target_available(),
            )
            .await?;
        let snapshot = self
            .capture_window_pixels_with_diagnostics(
                &target,
                PixelObservationRoute::ExplicitPixelsOnly,
                capture_diagnostics,
                timer,
            )
            .await?;
        // A diagnostic or oversized physical snapshot supersedes any
        // prefetched pixels from before the one-shot capture.
        if let Some(live) = &mut self.live_observation {
            live.mark_decision_boundary();
        }
        Ok(snapshot)
    }

    /// Capture a fresh observation with bounded semantic-tree context.
    pub async fn screenshot_with_bounds(
        &mut self,
        max_elements: u32,
        max_depth: u32,
    ) -> ComputerUseResult<ComputerUseScreenshot> {
        #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
        if self.pixel_observation_route == Some(PixelObservationRoute::ExplicitPixelsOnly) {
            return self.screenshot_pixels_only().await;
        }
        self.ensure_active()?;
        self.require_capture_preparation_settled()?;
        self.refresh_upstream_session_before_observation_if_needed()
            .await?;
        if self.live_observation.is_some() {
            return self.live_observation_screenshot().await;
        }
        let target = self.require_observed_target_available().await?;
        #[cfg(windows)]
        if let Some(route) = self.pixel_observation_route {
            return self.capture_window_pixels(&target, route).await;
        }
        #[cfg(windows)]
        if matches!(
            self.upstream_session_state,
            UpstreamSessionState::VisualOnly { .. }
        ) {
            let route = PixelObservationRoute::AccessibilityTimeoutDegraded;
            self.pixel_observation_route = Some(route);
            return self.capture_window_pixels(&target, route).await;
        }
        #[cfg(windows)]
        // Successful semantic snapshots also retain a UIA context. Its
        // presence alone does not request or authorize visual fallback.
        if self.escalated && self.windows_uia.is_some() {
            return self
                .capture_window_visually(&target, max_elements, max_depth)
                .await;
        }
        let result = gated_exact_window_observation(
            interactive_desktop::require_exact_window_observation_available,
            || {
                call_driver_tool(
                    &self.driver.driver,
                    "get_window_state",
                    json!({
                        "window_id": target.window_id,
                        "pid": target.pid,
                        "include_screenshot": true,
                        "tree_format": "both",
                        "max_elements": bounded_snapshot_elements(max_elements),
                        "max_depth": bounded_snapshot_depth(max_depth),
                        "session": self.session_id,
                    })
                    .to_string(),
                    "capture CUA window state",
                )
            },
        )
        .await;
        let result = self.finish_observation_sensitive_attempt(result);
        let target = self.require_observed_target_available().await?;
        let result = match result {
            Ok(result)
                if result.is_error && pixel_route_for_uia_tool_failure(&result).is_some() =>
            {
                #[cfg(windows)]
                {
                    let route = pixel_route_for_uia_tool_failure(&result)
                        .expect("guard accepted UIA tool degradation");
                    self.pixel_observation_route = Some(route);
                    return self.capture_window_pixels(&target, route).await;
                }
                #[cfg(not(windows))]
                return self
                    .capture_window_visually(&target, max_elements, max_depth)
                    .await;
            }
            Ok(result) => self.finish_observed_tool_attempt("capture CUA window", Ok(result))?,
            Err(error) if pixel_route_for_accessibility_failure(&error).is_some() => {
                #[cfg(windows)]
                {
                    let route = pixel_route_for_accessibility_failure(&error)
                        .expect("guard accepted accessibility degradation");
                    self.pixel_observation_route = Some(route);
                    return self.capture_window_pixels(&target, route).await;
                }
                #[cfg(not(windows))]
                return self
                    .capture_window_visually(&target, max_elements, max_depth)
                    .await;
            }
            Err(error) => {
                return self.finish_observation_sensitive_attempt(Err(error));
            }
        };
        let image = require_sdk_window_image(&result)?;
        let data = base64::engine::general_purpose::STANDARD
            .decode(&image.data_base64)
            .map_err(|error| {
                ComputerUseError::new(ComputerUseErrorCode::CaptureFailed, error.to_string())
            })?;
        let (width, height) = png_dimensions(&data).ok_or_else(|| {
            ComputerUseError::new(
                ComputerUseErrorCode::CaptureFailed,
                "CUA returned a non-PNG or truncated screenshot",
            )
        })?;
        let mut accessibility = result
            .structured_json
            .as_deref()
            .and_then(|json| serde_json::from_str(json).ok())
            .unwrap_or_else(|| json!({}));
        #[cfg(windows)]
        if !crate::windows_uia_fallback::accessibility_has_closed_policy_tiers(&accessibility) {
            match self
                .windows_accessibility_snapshot(&target, max_elements, max_depth)
                .await
            {
                Ok(windows_accessibility) => accessibility = windows_accessibility,
                Err(error) if pixel_route_for_accessibility_failure(&error).is_some() => {
                    let route = pixel_route_for_accessibility_failure(&error)
                        .expect("guard accepted accessibility degradation");
                    self.pixel_observation_route = Some(route);
                    self.windows_uia = None;
                    return self.capture_window_pixels(&target, route).await;
                }
                Err(_) => self.windows_uia = None,
            }
        }
        let target = self
            .revalidate_observed_exact_publication_target(&target)
            .await?;
        let accessibility_backend = accessibility["backend"]
            .as_str()
            .unwrap_or("cua-driver-sdk");
        let accessibility_available = accessibility["elements"].as_array().is_some();
        let observation = ComputerUseObservation {
            observation_id: format!(
                "{}-{}",
                self.session_id,
                OBSERVATION_COUNTER.fetch_add(1, Ordering::Relaxed)
            ),
            window_handle: target.window_id,
            process_id: target.pid,
            window_title: target.title.clone(),
            width,
            height,
            source_rect: target.bounds,
            capture_backend: "cua-driver-sdk".into(),
            capture_provenance: json!({
                "backend": "cua-driver-sdk",
                "pixels_captured": true,
                "scope": "window",
                "accessibility_available": accessibility_available,
                "accessibility_backend": accessibility_backend,
                "process_id": target.pid,
                "window_handle": target.window_id,
            }),
            session_id: self.session_id.clone(),
        };
        crate::observation_bounds::enrich_accessibility_observation_bounds(
            &mut accessibility,
            &observation,
        );
        #[cfg(any(windows, test))]
        self.remember_element_observation_bounds(&accessibility, &observation);
        self.remember_sdk_element_tokens(&accessibility, &observation);
        self.target = Some(target);
        self.observation = Some(observation.clone());
        self.latest_target_frame_digest = Some(crate::action_effect::frame_bytes_digest(&data));
        self.latest_target_frame_png = Some((observation.observation_id.clone(), data.clone()));
        Ok(ComputerUseScreenshot {
            data,
            observation,
            accessibility,
        })
    }

    async fn live_observation_screenshot(&mut self) -> ComputerUseResult<ComputerUseScreenshot> {
        let started = Instant::now();
        #[cfg(any(windows, target_os = "linux"))]
        let physical =
            self.pixel_observation_route == Some(PixelObservationRoute::ExplicitPixelsOnly);
        #[cfg(not(any(windows, target_os = "linux")))]
        let physical = false;
        let stream_id = self
            .live_observation
            .as_ref()
            .expect("live observation was checked")
            .stream_id();
        self.require_observed_exact_window_observation_available()?;
        self.require_observed_target_available().await?;
        self.require_observed_exact_window_observation_available()?;
        self.rebaseline_live_observation_transition_fence();
        let previous_fence = self.observation.as_ref().and_then(|observation| {
            Some(LiveObservationFence::new(
                observation.capture_provenance["live_stream_id"].as_u64()?,
                observation.capture_provenance["live_frame_sequence"].as_u64()?,
            ))
        });
        let action_completion_fence = self.post_action_live_sequence_fence;
        let transition_fence = self.observation_transition_live_sequence_fence;
        let after_sequence = observation_sequence_fence(
            stream_id,
            previous_fence,
            action_completion_fence,
            transition_fence,
        );
        let previous_sequence = previous_fence.and_then(|fence| fence.sequence_for(stream_id));
        let action_completion_sequence =
            action_completion_fence.and_then(|fence| fence.sequence_for(stream_id));
        let max_dimension = self
            .live_observation
            .as_ref()
            .expect("live observation was checked")
            .max_dimension();
        let encoded_cache = self
            .live_observation
            .as_ref()
            .expect("live observation was checked")
            .encoded_cache();
        let acquiring = Instant::now();
        let publication = gated_exact_window_publication(
            interactive_desktop::require_exact_window_observation_available,
            || async {
                let source = self
                    .live_observation
                    .as_mut()
                    .expect("live observation was checked");
                if action_completion_sequence.is_some() {
                    source.latest_after_input(after_sequence).await
                } else {
                    source.latest_after(after_sequence).await
                }
            },
            |frame| {
                EncodedLiveSnapshot::encode(
                    frame,
                    max_dimension,
                    physical,
                    Arc::clone(&encoded_cache),
                )
            },
            |publication| publication,
        )
        .await;
        let snapshot = self.finish_observation_sensitive_attempt(publication)?;
        let frame = &snapshot.frame;
        let (source_width, source_height) = frame.dimensions();
        let (width, height) = snapshot.dimensions;
        let revalidation_started = Instant::now();
        let target = self.require_observed_target_available().await?;
        let target = self
            .revalidate_observed_exact_publication_target(&target)
            .await?;
        #[cfg(target_os = "linux")]
        if physical {
            // Revoke before the X11 proof check and the bounded native publish
            // await, so a rejection or cancellation never leaves stale evidence.
            self.invalidate_action_observations();
        }
        #[cfg(target_os = "linux")]
        let x11_proof = if physical {
            let (captured, proof) = frame.x11.clone().ok_or_else(|| {
                ComputerUseError::new(
                    ComputerUseErrorCode::CaptureFailed,
                    "missing native X11 proof",
                )
            })?;
            if captured != target || target.bounds[2..] != [width as i32, height as i32] {
                return Err(ComputerUseError::new(
                    ComputerUseErrorCode::StaleObservation,
                    "live X11 frame dimensions or binding changed",
                ));
            }
            let handle = self.unix_pixels.clone().ok_or_else(|| {
                ComputerUseError::new(
                    ComputerUseErrorCode::InvalidTarget,
                    "live X11 binding was released",
                )
            })?;
            Some(
                crate::runtime::unix_pixels::operate(handle, move |bound| {
                    bound.publish(captured, proof)
                })
                .await?,
            )
        } else {
            None
        };
        self.live_observation
            .as_ref()
            .expect("live observation was checked")
            .validate_frame_eligibility(frame.sequence())?;
        let exclusion_started = Instant::now();
        let publication_guard = live_snapshot::PublicationGuard::begin(
            self.execution_fence.as_ref(),
            frame,
            &target,
            stream_id,
        )?;
        let proof_started = Instant::now();
        let mut capture_provenance = json!({
            "whole_desktop_capture": false,
            "degraded": !physical,
            "observation_mode": self.pixel_observation_route.map(PixelObservationRoute::observation_mode).unwrap_or("live_observation"),
            "pixels_captured": true,
            "scope": "window",
            "process_id": target.pid,
            "window_handle": target.window_id,
            "live_stream_id": stream_id,
            "live_frame_sequence": frame.sequence(),
            "live_png_reused": snapshot.reused_png,
            "post_action_sequence_fence": action_completion_sequence,
            "post_action_stream_id": action_completion_fence.map(LiveObservationFence::stream_id),
            "transition_sequence_fence": transition_fence.and_then(|fence| fence.sequence_for(stream_id)),
            "transition_stream_id": transition_fence.map(LiveObservationFence::stream_id),
            "captured_at_ms": frame.captured_at_ms(),
            "native_frame_width": source_width,
            "native_frame_height": source_height,
            "max_dimension": max_dimension,
            "frames_skipped_since_previous_observation": previous_sequence
                .map_or(0, |sequence| frame.sequence().saturating_sub(sequence).saturating_sub(1)),
            "accessibility_available": false,
        });
        let (backend, source_rect) = match frame.provenance() {
            dcc_cua_showcase::FrameCaptureProvenance::NativeExactWindow(proof) => {
                require_actionable_native_frame(proof.capture_preparation.as_ref())?;
                if proof.stream_id != stream_id {
                    return Err(ComputerUseError::new(
                        ComputerUseErrorCode::StaleObservation,
                        "the live native frame belongs to a different stream",
                    ));
                }
                #[cfg(windows)]
                {
                    validate_exact_bgra_dimensions(
                        frame.bgra().len(),
                        source_width,
                        source_height,
                        proof.source_rect,
                    )?;
                    validate_native_live_publication(proof, &target)?
                        .attach_to(&mut capture_provenance);
                }
                capture_provenance["native_capture"] =
                    serde_json::to_value(proof).map_err(|error| {
                        ComputerUseError::new(
                            ComputerUseErrorCode::CaptureFailed,
                            error.to_string(),
                        )
                    })?;
                capture_provenance["native_instance"] = json!(proof.native_instance);
                capture_provenance["native_window_bounds"] = json!(proof.native_window_bounds);
                capture_provenance["window_dpi"] = json!(proof.window_dpi);
                capture_provenance["capture_generation"] = json!(proof.capture_generation);
                (proof.source.backend(), proof.source_rect)
            }
            dcc_cua_showcase::FrameCaptureProvenance::Portable => {
                #[cfg(all(windows, not(test)))]
                return Err(ComputerUseError::new(
                    ComputerUseErrorCode::CaptureFailed,
                    "a native live screenshot requires actual per-frame native provenance",
                ));
                #[cfg(any(not(windows), test))]
                {
                    #[cfg(target_os = "linux")]
                    if let Some(proof) = x11_proof {
                        if let Value::Object(fields) = proof {
                            capture_provenance
                                .as_object_mut()
                                .expect("live proof")
                                .extend(fields);
                        } else {
                            return Err(ComputerUseError::new(
                                ComputerUseErrorCode::CaptureFailed,
                                "invalid live X11 proof",
                            ));
                        }
                        (crate::runtime::unix_pixels::CAPTURE_BACKEND, target.bounds)
                    } else {
                        capture_provenance["native_capture"] = json!({"kind":"portable"});
                        ("cua-live-portable-latest-frame", target.bounds)
                    }
                    #[cfg(not(target_os = "linux"))]
                    {
                        capture_provenance["native_capture"] = json!({"kind": "portable"});
                        ("cua-live-portable-latest-frame", target.bounds)
                    }
                }
            }
        };
        capture_provenance["backend"] = json!(backend);
        capture_provenance["desktop_crop_bounds"] = json!(source_rect);
        capture_provenance["frame_age_ms"] = json!(frame.age_ms());
        publication_guard.validate()?;
        self.ensure_active()?;
        if self.execution_fence_interrupted() {
            return Err(ComputerUseError::new(
                ComputerUseErrorCode::UserInterrupted,
                "live observation interrupted before publication",
            ));
        }
        if let Some(error) = self.execution_fence_failure() {
            return Err(error);
        }
        self.live_observation
            .as_ref()
            .expect("live observation was checked")
            .validate_frame_eligibility(frame.sequence())?;
        capture_provenance["live_snapshot_timing_us"] = snapshot.timing(started, acquiring);
        capture_provenance["live_publication_timing_us"] = json!({
            "target_revalidation": exclusion_started.duration_since(revalidation_started).as_micros(),
            "exclusion_acquire": proof_started.duration_since(exclusion_started).as_micros(),
            "proof_and_projection": proof_started.elapsed().as_micros(),
        });
        let accessibility = json!({
            "degraded": !physical,
            "accessibility_available": false,
            "fallback": "live_observation",
            "observation_mode": capture_provenance["observation_mode"],
            "window_id": target.window_id,
            "pid": target.pid,
        });
        let observation = ComputerUseObservation {
            observation_id: format!(
                "{}-{}",
                self.session_id,
                OBSERVATION_COUNTER.fetch_add(1, Ordering::Relaxed)
            ),
            window_handle: target.window_id,
            process_id: target.pid,
            window_title: target.title.clone(),
            width,
            height,
            source_rect,
            capture_backend: backend.into(),
            capture_provenance,
            session_id: self.session_id.clone(),
        };
        self.post_action_live_sequence_fence = None;
        self.observation_transition_live_sequence_fence = None;
        self.target = Some(target);
        self.observation = Some(observation.clone());
        self.latest_target_frame_digest = Some(snapshot.frame_digest);
        self.latest_target_frame_png =
            Some((observation.observation_id.clone(), snapshot.data.clone()));
        Ok(ComputerUseScreenshot {
            data: snapshot.data,
            observation,
            accessibility,
        })
    }

    /// Start exact-window latest-frame prefetch, fencing prior action evidence
    /// whenever the capture producer must be replaced.
    pub async fn start_live_observation(
        &mut self,
        request: &ComputerUseLiveObservationStartRequest,
    ) -> ComputerUseResult<Value> {
        let outcome = self.ensure_live_observation(request).await?;
        #[cfg(windows)]
        if self.pixel_observation_route == Some(PixelObservationRoute::ExplicitPixelsOnly)
            && let Some(live) = &mut self.live_observation
        {
            live.enable_pixel_snapshots(request.max_dimension);
            return Ok(self.live_observation_state());
        }
        Ok(attach_banner_status(outcome.state, self.banner_status()))
    }

    pub(super) async fn ensure_live_observation(
        &mut self,
        request: &ComputerUseLiveObservationStartRequest,
    ) -> ComputerUseResult<LiveObservationStartOutcome> {
        #[cfg(target_os = "macos")]
        self.require_not_read_only_pixels()?;
        self.ensure_active()?;
        request.validate()?;
        self.ensure_local_cleanup_reusable()?;
        #[cfg(target_os = "linux")]
        if self.pixel_observation_route == Some(PixelObservationRoute::ExplicitPixelsOnly) {
            return self.ensure_x11_live(request).await;
        }
        #[cfg(windows)]
        let prepared_guard = self
            .capture_preparation
            .as_ref()
            .map(|handle| {
                let status = handle.state().map_err(map_capture_preparation_error)?;
                if status.cleanup_verified {
                    Ok(None)
                } else {
                    handle
                        .prepared_guard()
                        .map(Some)
                        .map_err(map_capture_preparation_error)
                }
            })
            .transpose()?
            .flatten();
        #[cfg(windows)]
        {
            let preparation_id = prepared_guard.as_ref()
                .map(dcc_cua_platform_windows::capture_preparation::PreparedEvidenceGuard::preparation_id)
                .transpose().map_err(map_capture_preparation_error)?;
            if self
                .live_observation
                .as_ref()
                .is_some_and(|observation| observation.preparation_id() != preparation_id)
            {
                self.stop_live_observation_for_replacement().await?;
            }
        }
        let existing_state = self.live_observation.as_ref().map(LiveObservation::state);
        #[cfg(windows)]
        let observation_availability =
            interactive_desktop::require_exact_window_observation_available();
        #[cfg(not(windows))]
        let observation_availability = Ok(());
        let preflight = preflight_live_observation_start(
            existing_state.as_ref(),
            observation_availability,
            || self.require_observed_target_available(),
        )
        .await;
        let (disposition, target) = self.finish_observation_sensitive_attempt(preflight)?;
        if disposition == LiveObservationStartDisposition::ReuseExisting {
            return Ok(LiveObservationStartOutcome {
                state: existing_state.expect("active observation has state"),
                disposition,
            });
        }
        if self.live_observation.is_some() {
            self.stop_live_observation_for_replacement().await?;
        }
        self.begin_live_observation_replacement();
        #[cfg(windows)]
        let observation = if let Some(guard) = prepared_guard {
            LiveObservation::start_prepared(
                self.driver.clone(),
                self.session_id.clone(),
                target.pid,
                target.window_id,
                request,
                self.execution_fence
                    .as_ref()
                    .map(SessionExecutionFence::capture_exclusion_source),
                self.recording_authorization.clone(),
                guard,
            )
            .await?
        } else {
            LiveObservation::start(
                self.driver.clone(),
                self.session_id.clone(),
                target.pid,
                target.window_id,
                request,
                self.execution_fence
                    .as_ref()
                    .map(SessionExecutionFence::capture_exclusion_source),
                self.recording_authorization.clone(),
            )
            .await?
        };
        #[cfg(not(windows))]
        let observation = LiveObservation::start(
            self.driver.clone(),
            self.session_id.clone(),
            target.pid,
            target.window_id,
            request,
            self.execution_fence
                .as_ref()
                .map(SessionExecutionFence::capture_exclusion_source),
            self.recording_authorization.clone(),
        )
        .await?;
        let state = observation.state();
        self.live_observation = Some(observation);
        Ok(LiveObservationStartOutcome { state, disposition })
    }

    pub(super) fn begin_live_observation_replacement(&mut self) {
        self.invalidate_action_observations();
    }

    pub(super) async fn stop_live_observation_for_replacement(&mut self) -> ComputerUseResult<()> {
        // stop_live_observation records session-owned pending cleanup before
        // its first await, so dropping this future cannot lose that obligation.
        self.stop_live_observation().await;
        self.ensure_local_cleanup_reusable()
    }

    /// Wait for a local visual hint. This is never a new observation or
    /// evidence that the requested action succeeded.
    pub async fn wait_for_live_change(
        &mut self,
        wait: crate::LiveChangeWait,
    ) -> ComputerUseResult<Value> {
        self.ensure_active()?;
        let live = self.live_observation.as_ref().ok_or_else(|| {
            ComputerUseError::new(
                ComputerUseErrorCode::StaleObservation,
                "no active live stream",
            )
        })?;
        let result = live.wait_for_change(wait).await;
        self.ensure_active()?;
        self.finish_observation_sensitive_attempt(result)
    }

    #[must_use]
    pub fn live_observation_state(&self) -> Value {
        let state = self
            .live_observation
            .as_ref()
            .map_or_else(|| json!({"active": false}), LiveObservation::state);
        attach_banner_status(state, self.banner_status())
    }

    pub async fn stop_live_observation(&mut self) -> Value {
        self.post_action_live_sequence_fence = None;
        self.observation_transition_live_sequence_fence = None;
        // Retain the shutdown drain in session-owned state before its first
        // await so cancelling this future cannot orphan the live stream and
        // leave source_pending set with no owner.
        let result = if let Some(observation) = self.live_observation.take() {
            let stream_id = observation.stream_id();
            self.local_cleanup.source_pending = true;
            self.local_cleanup.last_source = Some(json!({"active":false,
                "stream_id":stream_id,
                "cleanup_complete":false,"cleanup_pending":true}));
            let drain = tokio::spawn(async move { observation.stop().await });
            self.local_cleanup.live_observation_stop = Some(drain);
            self.finish_live_observation_stop().await
        } else if self.local_cleanup.live_observation_stop.is_some() {
            // A retained drain belongs to a previously canceled stop. Do not
            // block another stop on an unacknowledged native source; report
            // the pending receipt immediately and keep the handle owned so a
            // later stop can still observe its completion.
            let drain = self
                .local_cleanup
                .live_observation_stop
                .as_ref()
                .expect("live observation drain was retained");
            if drain.is_finished() {
                self.finish_live_observation_stop().await
            } else {
                let pending = self.local_cleanup.last_source.clone();
                self.local_cleanup.source_pending = true;
                pending.unwrap_or_else(|| {
                    json!({
                        "active":false,
                        "cleanup_complete":false,
                        "cleanup_pending":true,
                    })
                })
            }
        } else {
            self.local_cleanup.last_source.clone().unwrap_or_else(|| {
                json!({
                    "active":false,
                    "cleanup_complete": !self.local_cleanup.source_pending,
                    "cleanup_pending": self.local_cleanup.source_pending,
                })
            })
        };
        attach_banner_status(result, self.banner_status())
    }

    async fn finish_live_observation_stop(&mut self) -> Value {
        // Keep the JoinHandle in session-owned state across the await so
        // cancelling this future cannot detach the shutdown drain.
        let result = match self
            .local_cleanup
            .live_observation_stop
            .as_mut()
            .expect("live observation drain was retained")
            .await
        {
            Ok(result) => result,
            Err(error) => json!({
                "active":false,
                "cleanup_complete":false,
                "cleanup_pending":true,
                "cleanup_error": format!("live observation shutdown drain failed: {error}"),
            }),
        };
        self.local_cleanup.live_observation_stop = None;
        self.local_cleanup.source_pending = result["cleanup_complete"] != true;
        if self.local_cleanup.source_pending {
            self.local_cleanup.remember(
                ComputerUseCleanupPhase::LiveObservationStop,
                ComputerUseError::new(
                    ComputerUseErrorCode::CompletionUnknown,
                    result["cleanup_error"]
                        .as_str()
                        .unwrap_or("live observation shutdown has not been acknowledged"),
                ),
            );
        } else {
            self.local_cleanup
                .issues
                .retain(|issue| issue.phase != ComputerUseCleanupPhase::LiveObservationStop);
        }
        self.local_cleanup.last_source = Some(result.clone());
        result
    }

    /// Capture a native-resolution crop from the latest window observation.
    pub async fn zoom(
        &mut self,
        request: &ComputerUseZoomRequest,
    ) -> ComputerUseResult<ComputerUseToolResult> {
        self.ensure_active()?;
        let observation = self.observation.clone().ok_or_else(|| {
            ComputerUseError::new(
                ComputerUseErrorCode::StaleObservation,
                "take a screenshot before zooming an observation region",
            )
        })?;
        validate_zoom_request(request, &observation)?;
        self.require_current_upstream_session_for_evidence()?;
        let target = self.require_observed_target_available().await?;
        if target.window_id != observation.window_handle || target.pid != observation.process_id {
            return Err(ComputerUseError::new(
                ComputerUseErrorCode::StaleObservation,
                "the exact target window changed after the screenshot",
            ));
        }
        self.require_observed_exact_window_observation_available()?;
        let png_bytes = self
            .latest_target_frame_png
            .as_ref()
            .filter(|(observation_id, _)| observation_id == &observation.observation_id)
            .map(|(_, bytes)| bytes.as_slice())
            .ok_or_else(|| {
                ComputerUseError::new(
                    ComputerUseErrorCode::StaleObservation,
                    "no cached screenshot image is available for local zoom; take a fresh screenshot first",
                )
            })?;
        // Driver 0.86.0 retired the native `zoom` tool; crop locally from the
        // exact cached observation screenshot so coordinates remain bound.
        let (cropped, width, height) =
            crop_png_region(png_bytes, request.x1, request.y1, request.x2, request.y2)?;
        self.require_observed_exact_window_observation_available()?;
        self.require_observed_target_available().await?;
        Ok(ComputerUseToolResult {
            status: ComputerUseToolStatus::Succeeded,
            value: json!({
                "observation_id": observation.observation_id,
                "window_id": target.window_id,
                "pid": target.pid,
                "x1": request.x1,
                "y1": request.y1,
                "x2": request.x2,
                "y2": request.y2,
                "width": width,
                "height": height,
                "source_width": observation.width,
                "source_height": observation.height,
                "crop_source": "local_observation_png",
            }),
            text: String::new(),
            images: vec![ComputerUseImage {
                data: cropped,
                mime_type: "image/png".into(),
            }],
            degraded: false,
        })
    }

    async fn capture_window_visually(
        &mut self,
        target: &WindowTarget,
        max_elements: u32,
        max_depth: u32,
    ) -> ComputerUseResult<ComputerUseScreenshot> {
        if !self.escalated {
            return Err(ComputerUseError::new(
                ComputerUseErrorCode::BackendUnavailable,
                "UIA window snapshot timed out; call escalate_session with explicit approval before using the visual fallback",
            ));
        }
        if target.is_minimized {
            return Err(ComputerUseError::new(
                ComputerUseErrorCode::CaptureFailed,
                "UIA window snapshot timed out and the target is minimized",
            ));
        }
        // The visual fallback uses the same exact-window pixel route as an
        // explicit pixels-only session. Retain one overlay exclusion lease
        // across native evidence, capture, accessibility fallback, target
        // revalidation, and publication so neither this Host nor another
        // DCC-CUA Host can place presenter pixels above the exact HWND.
        let _capture_exclusion = self
            .execution_fence
            .as_ref()
            .map(SessionExecutionFence::begin_capture_exclusion)
            .transpose()
            .map_err(|error| {
                map_indicator_error(
                    "exclude DCC-CUA overlays from exact-window visual fallback",
                    error,
                )
            })?;
        let exact_capture = gated_exact_window_observation(
            interactive_desktop::require_exact_window_observation_available,
            || capture_exact_window(target.pid, target.window_id, FramePurpose::Validation),
        )
        .await;
        let captured = self.finish_observation_sensitive_attempt(exact_capture)?;
        let fallback = captured.fallback;
        let mut accessibility = self
            .visual_fallback_accessibility(target, max_elements, max_depth, fallback)
            .await;
        let final_target = self
            .revalidate_observed_exact_publication_target(target)
            .await?;
        let final_capture = gated_exact_window_observation(
            interactive_desktop::require_exact_window_observation_available,
            || {
                capture_exact_window(
                    final_target.pid,
                    final_target.window_id,
                    FramePurpose::Publication,
                )
            },
        )
        .await;
        let final_capture = self.finish_observation_sensitive_attempt(final_capture)?;
        #[cfg(windows)]
        {
            validate_redaction_fence(&captured.redacted_regions, &final_capture.redacted_regions)?;
            validate_native_exact_window_pixel_evidence(
                &captured.native_evidence,
                &final_capture.native_evidence,
                captured.mode,
            )?;
            validate_final_exact_window_pixel_publication(
                target,
                &final_target,
                captured.publication_fence(),
                final_capture.publication_fence(),
                final_capture.native_evidence.unobscured,
            )?;
        }
        let data = final_capture.data;
        let (width, height) = png_dimensions(&data).ok_or_else(|| {
            ComputerUseError::new(
                ComputerUseErrorCode::CaptureFailed,
                "final exact-window capture returned a non-PNG or truncated screenshot",
            )
        })?;
        let capture_backend = final_capture.backend;
        #[cfg(windows)]
        if [final_capture.source_rect[2], final_capture.source_rect[3]]
            != [width as i32, height as i32]
        {
            return Err(ComputerUseError::new(
                ComputerUseErrorCode::StaleObservation,
                "the PNG dimensions do not match the actual native physical source rectangle",
            ));
        }
        let mut capture_provenance = json!({
            "backend": capture_backend,
            "pixels_captured": true,
            "scope": "window",
            "whole_desktop_capture": false,
            "fallback": final_capture.fallback,
            "accessibility_available": accessibility["accessibility_available"] == true,
            "process_id": final_target.pid,
            "window_handle": final_target.window_id,
            "native_window_bounds": final_target.bounds,
        });
        if accessibility["accessibility_available"] == true {
            capture_provenance["accessibility_backend"] = json!("windows_uia");
        }
        #[cfg(windows)]
        {
            capture_provenance["native_source"] = json!(final_capture.source);
            attach_capture_visibility(
                &mut capture_provenance,
                final_capture.mode,
                final_capture.native_evidence,
                &final_capture.redacted_regions,
            );
            capture_provenance["capture_generation"] = json!(final_capture.generation);
            capture_provenance["window_dpi"] = json!(final_capture.dpi);
            capture_provenance["native_window_bounds"] =
                json!(final_capture.native_evidence.bounds);
            capture_provenance["native_instance"] = json!(final_capture.native_evidence.instance);
            capture_provenance["native_visible_bounds"] =
                json!(final_capture.native_evidence.visible_bounds);
            if let Some(geometry) = final_capture.wgc_geometry {
                capture_provenance["wgc_geometry"] = json!(geometry);
            }
            if final_capture.mode != ExactWindowPixelCaptureMode::WindowContent {
                capture_provenance["desktop_crop_bounds"] = json!(final_capture.source_rect);
            }
        }
        #[cfg(windows)]
        let source_rect = final_capture.source_rect;
        #[cfg(not(windows))]
        let source_rect = final_target.bounds;
        let observation = ComputerUseObservation {
            observation_id: format!(
                "{}-{}",
                self.session_id,
                OBSERVATION_COUNTER.fetch_add(1, Ordering::Relaxed)
            ),
            window_handle: final_target.window_id,
            process_id: final_target.pid,
            window_title: final_target.title.clone(),
            width,
            height,
            source_rect,
            capture_backend: capture_backend.into(),
            capture_provenance,
            session_id: self.session_id.clone(),
        };
        crate::observation_bounds::enrich_accessibility_observation_bounds(
            &mut accessibility,
            &observation,
        );
        #[cfg(any(windows, test))]
        self.remember_element_observation_bounds(&accessibility, &observation);
        self.target = Some(final_target);
        self.observation = Some(observation.clone());
        #[cfg(windows)]
        {
            self.latest_target_frame_digest = final_capture.frame_digest;
        }
        #[cfg(not(windows))]
        {
            self.latest_target_frame_digest = Some(crate::action_effect::frame_bytes_digest(&data));
        }
        self.latest_target_frame_png = Some((observation.observation_id.clone(), data.clone()));
        Ok(ComputerUseScreenshot {
            data,
            observation,
            accessibility,
        })
    }

    #[cfg(windows)]
    async fn capture_window_pixels(
        &mut self,
        target: &WindowTarget,
        route: PixelObservationRoute,
    ) -> ComputerUseResult<ComputerUseScreenshot> {
        self.capture_window_pixels_with_diagnostics(
            target,
            route,
            false,
            PixelObservationTimer::default(),
        )
        .await
    }

    #[cfg(windows)]
    async fn acquire_exact_pixel_pair(
        &mut self,
        target: &WindowTarget,
        capture_diagnostics: bool,
        strict_visible_after: Option<(dcc_cua_platform_windows::ExactWindowPixelEvidence, u64)>,
        timer: PixelObservationTimer<'_>,
    ) -> ComputerUseResult<(ExactWindowCapture, WindowTarget, ExactWindowCapture)> {
        let capture = gated_exact_window_observation(
            interactive_desktop::require_exact_window_observation_available,
            || {
                capture_exact_window_with_diagnostics(
                    target.pid,
                    target.window_id,
                    capture_diagnostics,
                    crate::capture_diagnostics::FramePurpose::Validation,
                    strict_visible_after,
                    self.snapshot_device.clone(),
                )
            },
        );
        let capture = timer.measure(PixelPhase::ValidationCapture, capture).await;
        let capture = self.finish_observation_sensitive_attempt(capture)?;
        let after = timer
            .measure(
                PixelPhase::TargetRefresh,
                self.require_observed_target_available(),
            )
            .await?;
        if target.pid != after.pid
            || target.window_id != after.window_id
            || (strict_visible_after.is_some() && !after.is_foreground)
            || target.bounds != capture.bounds
            || after.bounds != capture.bounds
        {
            return Err(ComputerUseError::new(
                ComputerUseErrorCode::StaleObservation,
                "native inventory bounds and exact pixel capture bounds do not match",
            ));
        }
        let after = timer
            .measure(
                PixelPhase::PublicationTarget,
                self.revalidate_observed_exact_publication_target(target),
            )
            .await?;
        if strict_visible_after.is_some() && !after.is_foreground {
            return Err(ComputerUseError::new(
                ComputerUseErrorCode::StaleObservation,
                "the owned window lost foreground before the final recapture",
            ));
        }
        let final_capture = gated_exact_window_observation(
            interactive_desktop::require_exact_window_observation_available,
            || {
                capture_exact_window_with_diagnostics(
                    after.pid,
                    after.window_id,
                    capture_diagnostics,
                    crate::capture_diagnostics::FramePurpose::Publication,
                    strict_visible_after.map(|_| (capture.native_evidence, capture.generation)),
                    self.snapshot_device.clone(),
                )
            },
        );
        let final_capture = timer
            .measure(PixelPhase::PublicationCapture, final_capture)
            .await;
        let final_capture = self.finish_observation_sensitive_attempt(final_capture)?;
        validate_redaction_fence(&capture.redacted_regions, &final_capture.redacted_regions)?;
        validate_native_exact_window_pixel_evidence(
            &capture.native_evidence,
            &final_capture.native_evidence,
            capture.mode,
        )?;
        Ok((capture, after, final_capture))
    }

    #[cfg(windows)]
    async fn capture_window_pixels_with_diagnostics(
        &mut self,
        target: &WindowTarget,
        route: PixelObservationRoute,
        capture_diagnostics: bool,
        timer: PixelObservationTimer<'_>,
    ) -> ComputerUseResult<ComputerUseScreenshot> {
        if capture_diagnostics && route != PixelObservationRoute::ExplicitPixelsOnly {
            return Err(ComputerUseError::new(
                ComputerUseErrorCode::InvalidAction,
                "capture diagnostics require the explicit pixels_only observation route",
            ));
        }
        let capture_operation_started = std::time::Instant::now();
        validate_exact_window_pixel_target_state(target, true)?;
        let _capture_exclusion = if let Some(fence) = &self.execution_fence {
            Some(
                timer
                    .measure(PixelPhase::CaptureExclusion, async {
                        fence.begin_capture_exclusion()
                    })
                    .await
                    .map_err(|error| {
                        map_indicator_error(
                            "exclude the execution fence from exact-window capture",
                            error,
                        )
                    })?,
            )
        } else {
            None
        };
        let exclusion_acknowledged = std::time::Instant::now();
        let (mut capture, mut after, mut final_capture) = self
            .acquire_exact_pixel_pair(target, capture_diagnostics, None, timer)
            .await?;
        // Independent WGC attempts may yield window content on one pass and
        // a verified crop on the other. Never publish a mixed pair. Only an
        // unchanged, fully visible owned target may retry once, under the
        // same exclusion lease, with two fresh strict visible proofs.
        let recapture = route == PixelObservationRoute::ExplicitPixelsOnly
            && capture.mode != final_capture.mode
            && capture.is_clear_owned_frame(target)
            && final_capture.is_clear_owned_frame(&after);
        if recapture {
            validate_exact_window_pixel_continuity(
                target,
                &after,
                capture.publication_fence(),
                final_capture.publication_fence(),
            )?;
            validate_exact_window_pixel_target_state(
                &after,
                final_capture.native_evidence.unobscured,
            )?;
            let anchor = (final_capture.native_evidence, final_capture.generation);
            drop((capture, final_capture));
            let current = timer
                .measure(
                    PixelPhase::PublicationTarget,
                    self.revalidate_observed_exact_publication_target(target),
                )
                .await?;
            if !current.is_foreground || current.bounds != target.bounds {
                return Err(ComputerUseError::new(
                    ComputerUseErrorCode::StaleObservation,
                    "the owned window moved or lost foreground before mode recapture",
                ));
            }
            (capture, after, final_capture) = self
                .acquire_exact_pixel_pair(target, capture_diagnostics, Some(anchor), timer)
                .await?;
        }
        validate_final_exact_window_pixel_publication(
            target,
            &after,
            capture.publication_fence(),
            final_capture.publication_fence(),
            final_capture.native_evidence.unobscured,
        )?;
        let (width, height) = png_dimensions(&final_capture.data).ok_or_else(|| {
            ComputerUseError::new(
                ComputerUseErrorCode::CaptureFailed,
                "final exact-window pixel capture returned a non-PNG or truncated screenshot",
            )
        })?;
        let mut provenance = exact_window_pixel_provenance(
            route,
            &after,
            final_capture.generation,
            final_capture.dpi,
            final_capture.backend,
        );
        provenance["native_source"] = json!(final_capture.source);
        attach_capture_visibility(
            &mut provenance,
            final_capture.mode,
            final_capture.native_evidence,
            &final_capture.redacted_regions,
        );
        provenance["fallback"] = json!(final_capture.fallback);
        provenance["native_window_bounds"] = json!(final_capture.native_evidence.bounds);
        provenance["native_instance"] = json!(final_capture.native_evidence.instance);
        if [final_capture.source_rect[2], final_capture.source_rect[3]]
            != [width as i32, height as i32]
        {
            return Err(ComputerUseError::new(
                ComputerUseErrorCode::StaleObservation,
                "the PNG dimensions do not match the actual native physical source rectangle",
            ));
        }
        provenance["native_visible_bounds"] = json!(final_capture.native_evidence.visible_bounds);
        if let Some(union_bounds) = final_capture.popup_union_bounds {
            provenance["popup_union_bounds"] = json!(union_bounds);
        }
        if let Some(geometry) = final_capture.wgc_geometry {
            provenance["wgc_geometry"] = json!(geometry);
        }
        if final_capture.mode != ExactWindowPixelCaptureMode::WindowContent {
            provenance["desktop_crop_bounds"] = json!(final_capture.source_rect);
        }
        if capture_diagnostics {
            provenance["capture_diagnostics"] = json!({
                "schema": "dcc-cua-exact-capture-byte-diagnostics-v1",
                "diagnostic_only": true,
                "channel_order": ["blue", "green", "red", "raw_high_byte"],
                "canonical_rgba_mapping": "R=BGRA[2],G=BGRA[1],B=BGRA[0],A=BGRA[3]; no normalization",
                "capture_count": if recapture { 4 } else { 2 },
                "capture_operation_elapsed_micros": capture_operation_started.elapsed().as_micros().min(u128::from(u64::MAX)) as u64,
                "banner_exclusion_guard_present": _capture_exclusion.is_some(),
                "banner_exclusion_held_elapsed_micros": _capture_exclusion.as_ref().map(|_| exclusion_acknowledged.elapsed().as_micros().min(u128::from(u64::MAX)) as u64),
                "compositor_animation_completion_attested": false,
                "first": {
                    "generation": capture.generation,
                    "process_id": capture.native_evidence.process_id,
                    "window_handle": capture.native_evidence.window_handle,
                    "native_instance": capture.native_evidence.instance,
                    "native_window_bounds": capture.native_evidence.bounds,
                    "native_visible_bounds": capture.native_evidence.visible_bounds,
                    "wgc_geometry": capture.wgc_geometry,
                    "source_rect": capture.source_rect,
                    "window_dpi": capture.dpi,
                    "capture_backend": capture.backend,
                    "pixels": capture.diagnostics,
                },
                "final": {
                    "generation": final_capture.generation,
                    "process_id": final_capture.native_evidence.process_id,
                    "window_handle": final_capture.native_evidence.window_handle,
                    "native_instance": final_capture.native_evidence.instance,
                    "native_window_bounds": final_capture.native_evidence.bounds,
                    "native_visible_bounds": final_capture.native_evidence.visible_bounds,
                    "wgc_geometry": final_capture.wgc_geometry,
                    "source_rect": final_capture.source_rect,
                    "window_dpi": final_capture.dpi,
                    "capture_backend": final_capture.backend,
                    "pixels": final_capture.diagnostics,
                },
            });
        }
        let accessibility = json!({
            "accessibility_available": false,
            "degraded": route.degraded(),
            "observation_mode": route.observation_mode(),
            "fallback": final_capture.fallback,
            "pid": after.pid,
            "window_id": after.window_id,
        });
        let observation = ComputerUseObservation {
            observation_id: format!(
                "{}-{}",
                self.session_id,
                OBSERVATION_COUNTER.fetch_add(1, Ordering::Relaxed)
            ),
            window_handle: after.window_id,
            process_id: after.pid,
            window_title: after.title.clone(),
            width,
            height,
            source_rect: final_capture.source_rect,
            capture_backend: final_capture.backend.into(),
            capture_provenance: provenance,
            session_id: self.session_id.clone(),
        };
        self.target = Some(after);
        self.observation = Some(observation.clone());
        self.latest_target_frame_digest = final_capture.frame_digest;
        self.latest_target_frame_png = Some((
            observation.observation_id.clone(),
            final_capture.data.clone(),
        ));
        Ok(ComputerUseScreenshot {
            data: final_capture.data,
            observation,
            accessibility,
        })
    }

    /// Read CUA's bounded semantic tree without transferring screenshot pixels.
    pub async fn accessibility_snapshot(
        &mut self,
        max_elements: u32,
        max_depth: u32,
    ) -> ComputerUseResult<Value> {
        self.accessibility_snapshot_with_options(
            max_elements,
            max_depth,
            crate::contracts::AccessibilitySnapshotOptions::default(),
        )
        .await
    }

    /// Read a scoped, optionally incremental accessibility snapshot.
    pub async fn accessibility_snapshot_with_options(
        &mut self,
        max_elements: u32,
        max_depth: u32,
        options: crate::contracts::AccessibilitySnapshotOptions,
    ) -> ComputerUseResult<Value> {
        self.ensure_active()?;
        self.refresh_upstream_session_before_observation_if_needed()
            .await?;
        let target = self.require_observed_target_available().await?;
        self.require_observed_exact_window_observation_available()?;
        #[cfg(windows)]
        let mut accessibility = self
            .windows_accessibility_snapshot_scoped(&target, max_elements, max_depth, options.scope)
            .await?;
        #[cfg(not(windows))]
        let mut accessibility = {
            let result = call_driver_tool(
                &self.driver.driver,
                "get_window_state",
                json!({
                    "window_id": target.window_id,
                    "pid": target.pid,
                    "include_screenshot": false,
                    "tree_format": "both",
                    "max_elements": bounded_snapshot_elements(max_elements),
                    "max_depth": bounded_snapshot_depth(max_depth),
                    "session": self.session_id,
                })
                .to_string(),
                "capture CUA accessibility state",
            )
            .await;
            let result =
                self.finish_observed_tool_attempt("capture CUA accessibility state", result)?;
            result
                .structured_json
                .as_deref()
                .and_then(|json| serde_json::from_str(json).ok())
                .ok_or_else(|| {
                    ComputerUseError::new(
                        ComputerUseErrorCode::CaptureFailed,
                        "CUA window state returned no structured accessibility state",
                    )
                })?
        };
        self.require_observed_exact_window_observation_available()?;
        let target = self.require_observed_target_available().await?;
        let observation = semantic_observation(&self.session_id, &target, &accessibility);
        crate::observation_bounds::enrich_accessibility_observation_bounds(
            &mut accessibility,
            &observation,
        );
        #[cfg(any(windows, test))]
        self.remember_element_observation_bounds(&accessibility, &observation);
        self.remember_sdk_element_tokens(&accessibility, &observation);
        // The diff baseline lives separately from action-authorization state,
        // so an intervening action does not collapse the next diff into a full
        // tree. A different window must never diff against the old one's tree.
        let window = (target.pid, target.window_id);
        let baseline = self
            .diff_baseline
            .as_ref()
            .filter(|(pid, hwnd, _)| (*pid, *hwnd) == window)
            .map(|(_, _, root)| root.as_ref());
        let (response, cached) =
            crate::accessibility_snapshot::apply_options(accessibility, options, baseline);
        // The two lifetimes remain independent. Invalidating action evidence
        // drops only its reference, never reauthorizing a token from the baseline.
        let cached = Arc::new(cached);
        self.diff_baseline = Some((window.0, window.1, Arc::clone(&cached)));
        self.last_accessibility_snapshot = Some(cached);
        self.latest_target_frame_png = None;
        self.observation = Some(observation);
        self.target = Some(target);
        Ok(response)
    }

    /// Verify bounded structured predicates against this exact native window.
    ///
    /// Verification is read-only and remains target-bound; the CUA driver
    /// owns predicate semantics and returns tri-state evidence.
    pub async fn verify_state(
        &mut self,
        expect: Value,
        timeout_ms: Option<u64>,
        stable_samples: Option<u64>,
        include_screenshot: bool,
    ) -> ComputerUseResult<ComputerUseVerification> {
        self.ensure_active()?;
        validate_verify_state_request(&expect, timeout_ms, stable_samples)?;
        self.require_current_upstream_session_for_evidence()?;
        let expect = expect.as_array().expect("verify state was validated");
        let target = self.require_observed_target_available().await?;
        if include_screenshot {
            self.require_observed_exact_window_observation_available()?;
        }
        let result = self
            .call_bound_tool(
                "verify_state",
                json!({
                    "pid": target.pid,
                    "window_id": target.window_id,
                    "expect": expect,
                    "timeout_ms": timeout_ms,
                    "stable_samples": stable_samples,
                    "include_screenshot": include_screenshot,
                }),
            )
            .await?;
        if include_screenshot {
            self.require_observed_exact_window_observation_available()?;
        }
        self.require_observed_target_available().await?;
        let value = serde_json::from_str(&result.raw_json).map_err(|error| {
            ComputerUseError::new(
                ComputerUseErrorCode::BackendUnavailable,
                format!("CUA verify_state returned invalid JSON: {error}"),
            )
        })?;
        let image = result.images.first().map(|image| {
            base64::engine::general_purpose::STANDARD
                .decode(&image.data_base64)
                .map(|data| ComputerUseImage {
                    data,
                    mime_type: image.mime_type.clone(),
                })
        });
        let image = image.transpose().map_err(|error| {
            ComputerUseError::new(ComputerUseErrorCode::CaptureFailed, error.to_string())
        })?;
        Ok(ComputerUseVerification { value, image })
    }
}

fn crop_png_region(
    png_bytes: &[u8],
    x1: f64,
    y1: f64,
    x2: f64,
    y2: f64,
) -> ComputerUseResult<(Vec<u8>, u32, u32)> {
    let mut decoder = png::Decoder::new(std::io::Cursor::new(png_bytes));
    decoder.set_transformations(png::Transformations::normalize_to_color8());
    let mut reader = decoder.read_info().map_err(|error| {
        ComputerUseError::new(
            ComputerUseErrorCode::CaptureFailed,
            format!("failed to decode cached screenshot PNG for zoom: {error}"),
        )
    })?;
    let mut buffer = vec![0; reader.output_buffer_size()];
    let info = reader.next_frame(&mut buffer).map_err(|error| {
        ComputerUseError::new(
            ComputerUseErrorCode::CaptureFailed,
            format!("failed to read cached screenshot PNG frame for zoom: {error}"),
        )
    })?;
    let pixels = &buffer[..info.buffer_size()];
    let left = x1.floor() as u32;
    let top = y1.floor() as u32;
    let right = (x2.ceil() as u32).min(info.width);
    let bottom = (y2.ceil() as u32).min(info.height);
    if right <= left || bottom <= top || left >= info.width || top >= info.height {
        return Err(ComputerUseError::new(
            ComputerUseErrorCode::InvalidAction,
            "zoom region must stay within the cached screenshot dimensions",
        ));
    }
    let crop_w = right - left;
    let crop_h = bottom - top;
    let bpp = info.color_type.samples();
    let src_stride = info.width as usize * bpp;
    let dst_stride = crop_w as usize * bpp;
    let mut cropped = Vec::with_capacity(dst_stride * crop_h as usize);
    for row in top..bottom {
        let start = row as usize * src_stride + left as usize * bpp;
        cropped.extend_from_slice(&pixels[start..start + dst_stride]);
    }
    let mut out = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut out, crop_w, crop_h);
        encoder.set_color(info.color_type);
        encoder.set_depth(info.bit_depth);
        let mut writer = encoder.write_header().map_err(|error| {
            ComputerUseError::new(
                ComputerUseErrorCode::CaptureFailed,
                format!("failed to initialize zoom PNG encoder: {error}"),
            )
        })?;
        writer.write_image_data(&cropped).map_err(|error| {
            ComputerUseError::new(
                ComputerUseErrorCode::CaptureFailed,
                format!("failed to encode zoomed PNG region: {error}"),
            )
        })?;
    }
    Ok((out, crop_w, crop_h))
}

#[cfg(test)]
mod tests;
