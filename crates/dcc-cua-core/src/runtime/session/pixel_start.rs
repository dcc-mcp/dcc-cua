use super::*;

impl ComputerUseSession {
    /// Semantic providers must stay bound to the instance accepted at start.
    /// Explicit pixel capture uses its own evidence and never rebinds UIA.
    #[cfg(windows)]
    pub(in crate::runtime) async fn bind_initial_window_instance(
        &mut self,
        target: &WindowTarget,
    ) -> ComputerUseResult<()> {
        self.initial_window_instance = None;
        match dcc_cua_platform_windows::exact_window_native_state(target.pid, target.window_id) {
            Ok(state) => self.initial_window_instance = Some(state.instance),
            Err(_)
                if matches!(
                    self.pixel_observation_route,
                    Some(PixelObservationRoute::ExplicitPixelsOnly)
                ) => {}
            Err(error) => {
                cleanup_started_session(&self.driver, &self.session_id).await;
                return Err(map_windows_window_mutation_error(
                    "bind the initial Windows instance",
                    error,
                ));
            }
        }
        Ok(())
    }

    /// Start an exact-window observation session without initializing an
    /// accessibility provider. Observation is read-only by default; callers
    /// may explicitly activate this same exact target through the existing
    /// native activation gates. The PID/HWND binding is never widened.
    pub async fn start_pixels_only(&mut self) -> ComputerUseResult<Value> {
        self.ensure_local_cleanup_reusable()?;
        self.require_capture_preparation_settled()?;
        #[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
        return Err(ComputerUseError::new(
            ComputerUseErrorCode::BackendUnavailable,
            "pixels-only exact native window capture is unavailable on this platform",
        ));
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        return self.start_unix_pixels().await;
        #[cfg(windows)]
        {
            if self.active {
                return Err(ComputerUseError::new(
                    ComputerUseErrorCode::InvalidAction,
                    "window session is already active",
                ));
            }
            let request = ComputerUseSessionStartRequest::default();
            request
                .validate_for_scope(&self.scope)
                .map_err(|error| self.confirm_pre_session_error(error))?;
            let target = self
                .resolve_target()
                .await
                .map_err(|error| self.confirm_pre_session_error(error))?;
            self.upstream_session_state = UpstreamSessionState::VisualOnly {
                reason: "explicit pixels-only observation; accessibility provider was not started"
                    .into(),
            };
            self.last_upstream_session_refresh = None;
            self.pixel_observation_route = Some(PixelObservationRoute::ExplicitPixelsOnly);
            self.finish_started_session(target, &request, None).await
        }
    }
}
