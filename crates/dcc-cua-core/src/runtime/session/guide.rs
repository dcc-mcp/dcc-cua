//! Bounded guide-only attachment and publication. No title, SDK observation or input token.
#[cfg(windows)]
use super::*;
use dcc_cua_protocol::guide::{GuideTarget, validate_targets};

#[derive(Clone, PartialEq, Eq)]
pub struct GuideScope {
    pid: u32,
    hwnd: u64,
    #[cfg(windows)]
    instance: dcc_cua_platform_windows::ExactWindowPixelInstanceEvidence,
    targets: Vec<GuideTarget>,
}

impl std::fmt::Debug for GuideScope {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GuideScope").finish_non_exhaustive()
    }
}

impl GuideScope {
    pub fn bind(pid: u32, hwnd: u64, targets: Vec<GuideTarget>) -> Result<Self, &'static str> {
        validate_targets(&targets)?;
        if pid == 0 || hwnd == 0 {
            return Err("guide requires an exact window");
        }
        #[cfg(not(windows))]
        return Err("guide requires Windows");
        #[cfg(windows)]
        {
            let state = dcc_cua_platform_windows::exact_window_native_state(pid, hwnd)
                .map_err(|_| "guide window identity unavailable")?;
            if state.instance.process_creation_time_100ns == 0
                || state.instance.window_thread_id == 0
            {
                return Err("guide requires a verified process and window lifetime");
            }
            Ok(Self {
                pid,
                hwnd,
                instance: state.instance,
                targets,
            })
        }
    }

    pub fn matches(&self, pid: u32, hwnd: u64) -> bool {
        (self.pid, self.hwnd) == (pid, hwnd)
    }
}

#[cfg(windows)]
mod native {
    use super::*;
    use dcc_cua_interrupt::interrupt_generation;
    use dcc_cua_platform_windows::{
        ExactWindowNativeState, exact_window_native_state,
        guide::{self, Match},
    };
    use std::sync::atomic::AtomicBool;

    fn refused() -> ComputerUseError {
        ComputerUseError::new(
            ComputerUseErrorCode::InvalidTarget,
            "guide target unavailable or changed",
        )
    }

    impl ComputerUseSession {
        fn guide_window(
            &self,
            scope: &GuideScope,
        ) -> ComputerUseResult<(WindowTarget, ExactWindowNativeState)> {
            if self.scope.process_id != Some(scope.pid)
                || self.scope.window_handle != Some(scope.hwnd)
                || self.scope.window_title.is_some()
                || self.native_task_authorization.is_some()
            {
                return Err(refused());
            }
            let state = exact_window_native_state(scope.pid, scope.hwnd).map_err(|_| refused())?;
            if state.instance != scope.instance {
                return Err(refused());
            }
            let target = WindowTarget {
                pid: scope.pid,
                window_id: scope.hwnd,
                title: String::new(),
                app_name: crate::window_target::process_name(scope.pid).map_err(|_| refused())?,
                bounds: state.bounds.ok_or_else(refused)?,
                is_on_screen: state.visible,
                is_minimized: state.minimized,
                is_foreground: state.foreground,
                z_index: None,
            };
            self.validate_target_policy(&target)?;
            Ok((target, state))
        }

        pub async fn start_guide(&mut self, scope: &GuideScope) -> ComputerUseResult<Value> {
            self.ensure_local_cleanup_reusable()?;
            self.require_capture_preparation_settled()?;
            if self.active || self.target.is_some() {
                return Err(refused());
            }
            let request = ComputerUseSessionStartRequest::default();
            request.validate_for_scope(&self.scope)?;
            let (target, _) = self.guide_window(scope)?;
            self.finish_started_session(target, &request, None).await
        }

        fn check_guide(
            &mut self,
            scope: &GuideScope,
            generation: u64,
        ) -> ComputerUseResult<ExactWindowNativeState> {
            self.ensure_active()?;
            self.require_capture_preparation_settled()?;
            if self.execution_fence.is_none()
                || self.execution_fence_interrupted()
                || interrupt_generation() != generation
            {
                return Err(ComputerUseError::new(
                    ComputerUseErrorCode::UserInterrupted,
                    "guide interrupted",
                ));
            }
            if let Some(error) = self.execution_fence_failure() {
                return Err(error);
            }
            self.require_observed_exact_window_observation_available()?;
            let (target, state) = self.guide_window(scope)?;
            self.ensure_observed_target_available(&target)?;
            if !state.foreground
                || self
                    .target
                    .as_ref()
                    .is_none_or(|t| !scope.matches(t.pid, t.window_id))
            {
                return Err(refused());
            }
            Ok(state)
        }

        pub async fn guide_target(
            &mut self,
            scope: &GuideScope,
            index: u8,
            lifetime: Arc<crate::RecordingAuthorization>,
        ) -> ComputerUseResult<Value> {
            let target = scope
                .targets
                .get(usize::from(index))
                .ok_or_else(refused)?
                .clone();
            let generation = interrupt_generation();
            let before = self.check_guide(scope, generation)?;
            let result = run_query(before, target, generation, lifetime).await;
            if self.check_guide(scope, generation)? != before {
                return Err(refused());
            }
            Ok(response(result))
        }
    }

    fn response(result: Match) -> Value {
        let status = match result {
            Match::Unique([x, y, width, height]) => {
                return json!({"ok":true, "status":"unique",
                "coordinate_space":"physical_desktop_pixels", "bounds":{ "x":x,"y":y,"width":width,"height":height }});
            }
            Match::Missing => "missing",
            Match::Ambiguous => "ambiguous",
            Match::Unavailable => "unavailable",
        };
        json!({"ok":false,"status":status})
    }

    // Cap outstanding providers even if a third-party COM server ignores its timeout.
    // A detached thread owns only the immutable predicate. A late reply is discarded.
    static BUSY: AtomicBool = AtomicBool::new(false);
    struct Slot;
    impl Drop for Slot {
        fn drop(&mut self) {
            BUSY.store(false, Ordering::Release);
        }
    }
    async fn run_query(
        state: ExactWindowNativeState,
        target: GuideTarget,
        generation: u64,
        lifetime: Arc<crate::RecordingAuthorization>,
    ) -> Match {
        bounded_query(Duration::from_millis(1800), move |active| {
            guide::locate(state, &target, || {
                active()
                    && interrupt_generation() == generation
                    && lifetime.with_active(|| ()).is_ok()
                    && interactive_desktop::require_exact_window_observation_available().is_ok()
            })
        })
        .await
    }

    async fn bounded_query(
        timeout: Duration,
        query: impl FnOnce(&dyn Fn() -> bool) -> Match + Send + 'static,
    ) -> Match {
        if BUSY.swap(true, Ordering::AcqRel) {
            return Match::Unavailable;
        }
        let slot = Slot;
        let (tx, rx) = tokio::sync::oneshot::channel();
        let deadline = Instant::now() + timeout;
        let worker = std::thread::Builder::new()
            .name("uia-guide".into())
            .spawn(move || {
                let _slot = slot;
                let result = query(&|| !tx.is_closed() && Instant::now() < deadline);
                let _ = tx.send(result);
            });
        if worker.is_err() {
            return Match::Unavailable;
        }
        match tokio::time::timeout_at(deadline.into(), rx).await {
            Ok(Ok(result)) if Instant::now() < deadline => result,
            _ => Match::Unavailable,
        }
    }

    #[cfg(test)]
    mod tests;
}
