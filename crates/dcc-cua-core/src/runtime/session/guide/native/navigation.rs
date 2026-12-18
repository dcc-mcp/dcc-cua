//! Purpose-bound observation and at most one native delivery per recipe step.
use super::*;
mod automatic;
mod region;
use crate::runtime::windows_pixel_input::{pixel_presentation_error, run_owned_pixel_worker};
use dcc_cua_platform_windows::{
    UiaTarget, WindowsPhysicalInputFence, WindowsPointerButton, send_guarded_click,
};
use guide::NavigationHit;

const TTL: Duration = Duration::from_secs(3);
pub(in crate::runtime) struct NavigationState<T = NavigationHit> {
    auto: automatic::Flow,
    region: region::Lease,
    profile: NavigationProfile,
    next: u8,
    latest: Option<Observation<T>>,
}

struct Observation<T> {
    id: String,
    expires: Instant,
    generation: u64,
    state: ExactWindowNativeState,
    hit: T,
}

impl<T> NavigationState<T> {
    pub(super) fn new(profile: NavigationProfile) -> Self {
        Self {
            auto: automatic::Flow::default(),
            region: region::Lease::default(),
            profile,
            next: profile.first_index(),
            latest: None,
        }
    }
    fn observe(&mut self, profile: NavigationProfile, index: u8) -> ComputerUseResult<()> {
        self.latest = None;
        if self.profile != profile || index != self.next || !profile.permits_index(index) {
            return Err(refused());
        }
        Ok(())
    }
    fn consume(
        &mut self,
        profile: NavigationProfile,
        index: u8,
        id: &str,
        now: Instant,
    ) -> ComputerUseResult<Observation<T>> {
        let current = self.latest.take().ok_or_else(refused)?;
        if self.profile != profile
            || index != self.next
            || !profile.permits_index(index)
            || current.id != id
            || now >= current.expires
        {
            return Err(refused());
        }
        // A cancelled, failed or uncertain attempt cannot be repeated on this task.
        self.next = 2;
        Ok(current)
    }
}

async fn lookup(
    state: ExactWindowNativeState,
    profile: NavigationProfile,
    index: u8,
    generation: u64,
    lifetime: Arc<crate::RecordingAuthorization>,
) -> Match {
    bounded_query(Duration::from_millis(1800), move |active| {
        guide::locate_navigation(state, profile, index, || {
            active()
                && interrupt_generation() == generation
                && lifetime.with_active(|| ()).is_ok()
                && interactive_desktop::require_exact_window_observation_available().is_ok()
        })
    })
    .await
}

impl ComputerUseSession {
    /// Read-only tasks have no action sequence. A person may navigate between
    /// requests. Never issue a reference, even when the provider supports input.
    pub async fn navigation_hint(
        &mut self,
        scope: &GuideScope,
        index: u8,
        lifetime: Arc<crate::RecordingAuthorization>,
        host_diagnostics: bool,
    ) -> ComputerUseResult<Value> {
        let profile = scope.profile.ok_or_else(refused)?;
        let nav = self.navigation.as_mut().ok_or_else(refused)?;
        nav.latest = None;
        if nav.profile != profile || !profile.permits_index(index) {
            return Err(refused());
        }
        let generation = interrupt_generation();
        let state = self.check_guide(scope, generation)?;
        let result = lookup(state, profile, index, generation, lifetime.clone()).await;
        if self.check_guide(scope, generation)? != state || lifetime.with_active(|| ()).is_err() {
            return Err(refused());
        }
        let mut value = response(match result {
            Match::Navigable(hit) => Match::Hint(hit.bounds),
            Match::Unique(_) => Match::Unavailable,
            other => other,
        });
        if host_diagnostics {
            let diagnostic = guide::host_diagnostics(state, || {
                interrupt_generation() == generation && lifetime.with_active(|| ()).is_ok()
            })
            .ok_or_else(refused)?;
            if self.check_guide(scope, generation)? != state || lifetime.with_active(|| ()).is_err()
            {
                return Err(refused());
            }
            value["host_diagnostics"] = json!(diagnostic);
        }
        Ok(value)
    }

    pub async fn navigation_observe(
        &mut self,
        scope: &GuideScope,
        index: u8,
        lifetime: Arc<crate::RecordingAuthorization>,
    ) -> ComputerUseResult<Value> {
        let profile = scope.profile.ok_or_else(refused)?;
        self.navigation
            .as_mut()
            .ok_or_else(refused)?
            .observe(profile, index)?;
        let generation = interrupt_generation();
        let state = self.check_guide(scope, generation)?;
        // The second entry must appear only after navigating. Never reuse an
        // already visible match from another context, e.g. a conversation list.
        if index == 0
            && lookup(state, profile, 1, generation, lifetime.clone()).await != Match::Missing
        {
            return Err(refused());
        }
        if self.check_guide(scope, generation)? != state {
            return Err(refused());
        }
        let result = lookup(state, profile, index, generation, lifetime.clone()).await;
        if self.check_guide(scope, generation)? != state || lifetime.with_active(|| ()).is_err() {
            return Err(refused());
        }
        let Match::Navigable(hit) = result else {
            return Ok(response(result));
        };
        let [x, y, width, height] = hit.bounds;
        let id = uuid::Uuid::new_v4().to_string();
        self.navigation.as_mut().ok_or_else(refused)?.latest = Some(Observation {
            id: id.clone(),
            expires: Instant::now() + TTL,
            state,
            generation,
            hit,
        });
        Ok(
            json!({"ok":true,"status":"unique","click_allowed":true,"coordinate_space":"physical_desktop_pixels",
            "bounds":{"x":x,"y":y,"width":width,"height":height},"target_ref":id,"ttl_ms":TTL.as_millis()}),
        )
    }

    pub async fn navigation_click(
        &mut self,
        scope: &GuideScope,
        index: u8,
        id: &str,
        lifetime: Arc<crate::RecordingAuthorization>,
    ) -> ComputerUseResult<Value> {
        let profile = scope.profile.ok_or_else(refused)?;
        let pending = self.navigation.as_mut().ok_or_else(refused)?.consume(
            profile,
            index,
            id,
            Instant::now(),
        )?;
        let Observation {
            generation,
            state,
            expires,
            hit,
            ..
        } = pending;
        self.require_observed_input_available()?;
        if self.check_guide(scope, generation)? != state {
            return Err(refused());
        }
        let fresh = lookup(state, profile, index, generation, lifetime.clone()).await;
        if !matches!(fresh,Match::Navigable(ref now) if now==&hit)
            || self.check_guide(scope, generation)? != state
            || Instant::now() >= expires
        {
            return Err(refused());
        }
        self.require_observed_input_available()?;
        let value = self
            .deliver_guide_point(state, generation, expires, hit.point, lifetime, || true)
            .await?;
        self.navigation.as_mut().ok_or_else(refused)?.next = index + 1;
        Ok(value)
    }

    async fn deliver_guide_point(
        &mut self,
        state: ExactWindowNativeState,
        generation: u64,
        expires: Instant,
        point: (i32, i32),
        lifetime: Arc<crate::RecordingAuthorization>,
        valid: impl Fn() -> bool + Send + 'static,
    ) -> ComputerUseResult<Value> {
        let fence = WindowsPhysicalInputFence {
            target: UiaTarget {
                process_id: state.process_id,
                window_handle: state.window_handle,
            },
            native_instance: state.instance,
            native_window_bounds: state.bounds.ok_or_else(refused)?,
            native_visible_bounds: state.visible_bounds.ok_or_else(refused)?,
            window_dpi: state.dpi,
        };
        let presentation = self
            .execution_fence
            .as_ref()
            .ok_or_else(refused)?
            .input_suppression_source();
        let input = presentation.clone();
        self.invalidate_action_observations();
        let result = run_owned_pixel_worker(
            move || {
                presentation
                    .begin_with_capture(state.process_id, state.window_handle)
                    .map_err(pixel_presentation_error)
            },
            move || {
                let cancelled = || {
                    Instant::now() >= expires
                        || interrupt_generation() != generation
                        || lifetime.with_active(|| ()).is_err()
                        || input.validate_active().is_err()
                        || !valid()
                };
                let outcome = send_guarded_click(
                    fence,
                    point,
                    1,
                    WindowsPointerButton::Left,
                    &[],
                    || windows_platform_input_gate("scoped_navigation"),
                    cancelled,
                );
                match outcome {
                    Ok(done) if done.delivery_completed && done.post_dispatch_validated => Ok(true),
                    Err(failure) if !failure.outcome.mutation_attempted => Ok(false),
                    _ => Err(ComputerUseError::new(
                        ComputerUseErrorCode::CompletionUnknown,
                        "navigation delivery uncertain",
                    )),
                }
            },
        )
        .await?;
        if !result {
            return Err(refused());
        }
        Ok(json!({"ok":true,"status":"dispatched","verified":false,"automatic_retry":false}))
    }
}

#[cfg(test)]
mod tests;
