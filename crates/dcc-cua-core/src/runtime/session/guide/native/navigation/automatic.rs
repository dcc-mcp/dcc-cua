//! One local UI attempt. Every transition consumes its predecessor before awaiting.
use super::*;
use guide::automatic::{
    self as native, Candidate as Evidence, Lookup, Proposal, Reason, ResultKind,
};
use std::sync::OnceLock;

const TTL: Duration = Duration::from_secs(8);
const DISPLAY: Duration = Duration::from_millis(220);
const CONSENT_TTL: Duration = Duration::from_secs(20);

#[derive(Default)]
pub(super) enum Flow<T = Evidence> {
    #[default]
    Fresh,
    Proposed(Pending<Proposal>),
    Located(Pending<T>),
    Presented(Pending<T>, String),
    Ended,
}

pub(super) struct Pending<T> {
    reference: String,
    expires: Instant,
    generation: u64,
    state: ExactWindowNativeState,
    target: T,
    watch: Watch,
}

impl<T> Pending<T> {
    fn valid(
        &self,
        reference: &str,
        state: ExactWindowNativeState,
        generation: u64,
        now: Instant,
    ) -> bool {
        self.state == state
            && self.generation == generation
            && now < self.expires
            && self.reference == reference
            && self.watch.lost.get().is_none()
    }
}

impl<T> Flow<T> {
    fn take(&mut self) -> Self {
        std::mem::replace(self, Self::Ended)
    }
    fn receipt(
        self,
        reference: &str,
        ack: Option<&str>,
        state: ExactWindowNativeState,
        generation: u64,
        now: Instant,
    ) -> Option<Pending<T>> {
        let observed = match (self, ack) {
            (Self::Located(observed), None) => observed,
            (Self::Presented(observed, id), Some(token)) if id == token => observed,
            _ => return None,
        };
        observed
            .valid(reference, state, generation, now)
            .then_some(observed)
    }
}

// A transient foreground loss invalidates the observation even if the user
// brings the window back before the next request. No other HWND is retained.
struct Watch {
    lost: Arc<OnceLock<Reason>>,
    task: Option<tokio::task::JoinHandle<()>>,
}
impl Watch {
    fn start(
        state: ExactWindowNativeState,
        epoch: u64,
        lifetime: Arc<crate::RecordingAuthorization>,
    ) -> Self {
        let lost = Arc::new(OnceLock::new());
        let flag = lost.clone();
        let task = tokio::spawn(async move {
            let start = Instant::now();
            while start.elapsed() < CONSENT_TTL + TTL + Duration::from_secs(16) {
                let failure = if lifetime.with_active(|| ()).is_err() {
                    Some(Reason::Authorization)
                } else if interrupt_generation() != epoch {
                    Some(Reason::Interrupted)
                } else {
                    native::state_failure(state)
                };
                if let Some(reason) = failure {
                    let _ = flag.set(reason);
                    return;
                }
                tokio::time::sleep(Duration::from_millis(32)).await;
            }
            let _ = flag.set(Reason::Timeout);
        });
        Self {
            lost,
            task: Some(task),
        }
    }
}
impl Drop for Watch {
    fn drop(&mut self) {
        if let Some(task) = self.task.take() {
            task.abort()
        }
    }
}

fn fail(reason: Reason) -> Value {
    json!({"ok":false,"status":"auto_refused","reason":reason,"click_allowed":false,"automatic_retry":false})
}

impl ComputerUseSession {
    pub fn end_auto_attempt(&mut self) {
        if let Some(nav) = self.navigation.as_mut() {
            nav.auto = Flow::Ended;
        }
    }
    fn auto_flow(&mut self, scope: &GuideScope) -> ComputerUseResult<&mut Flow> {
        let nav = self.navigation.as_mut().ok_or_else(refused)?;
        if !nav.profile.is_auto() || Some(nav.profile) != scope.profile {
            return Err(refused());
        }
        Ok(&mut nav.auto)
    }

    async fn auto_lookup(
        &mut self,
        state: ExactWindowNativeState,
        generation: u64,
        lifetime: Arc<crate::RecordingAuthorization>,
        lookup: Lookup,
        watch: &Watch,
        expires: Instant,
    ) -> ResultKind {
        let Some(fence) = self.execution_fence.as_ref() else {
            return ResultKind::Refused(Reason::Interrupted);
        };
        let exclusion = fence.capture_exclusion_source();
        let lost = watch.lost.clone();
        let remaining = expires
            .saturating_duration_since(Instant::now())
            .min(Duration::from_secs(7));
        bounded_worker(remaining, move |live| {
            let active = || {
                live()
                    && Instant::now() < expires
                    && lost.get().is_none()
                    && interrupt_generation() == generation
                    && lifetime.with_active(|| ()).is_ok()
                    && interactive_desktop::require_exact_window_observation_available().is_ok()
                    && interactive_desktop::require_desktop_observation_available().is_ok()
                    && exclusion.validate_active().is_ok()
            };
            if !active() {
                return ResultKind::Refused(Reason::Interrupted);
            }
            let Ok(_guard) =
                exclusion.begin_until(expires.min(Instant::now() + Duration::from_millis(600)))
            else {
                return ResultKind::Refused(Reason::OverlayExclusion);
            };
            native::query(state, lookup, &active)
        })
        .await
        .unwrap_or(ResultKind::Refused(Reason::Timeout))
    }

    pub async fn auto_observe(
        &mut self,
        scope: &GuideScope,
        lifetime: Arc<crate::RecordingAuthorization>,
        probe: bool,
        offer: bool,
    ) -> ComputerUseResult<Value> {
        let rail = scope.profile.is_some_and(|p| p.is_rail());
        let panel = scope.profile.is_some_and(|p| p.is_panel());
        if !matches!(self.auto_flow(scope)?.take(), Flow::Fresh)
            || (!rail && !panel && probe != scope.presenter.is_none())
            || (probe && offer)
            || ((rail || panel) && (probe || offer))
        {
            return Err(refused());
        }
        let generation = interrupt_generation();
        let state = self.check_guide(scope, generation)?;
        let watch = Watch::start(state, generation, lifetime.clone());
        let lookup = if panel {
            Lookup::Panel {
                inspect_only: scope.presenter.is_none(),
            }
        } else if rail {
            Lookup::Rail {
                inspect_only: scope.presenter.is_none(),
            }
        } else if probe {
            Lookup::Probe
        } else {
            Lookup::Observe { offer }
        };
        self.locate_auto(scope, lifetime, state, generation, watch, lookup)
            .await
    }

    pub async fn auto_confirm(
        &mut self,
        scope: &GuideScope,
        id: &str,
        cue: u64,
        lifetime: Arc<crate::RecordingAuthorization>,
    ) -> ComputerUseResult<Value> {
        let Flow::Proposed(pending) = self.auto_flow(scope)?.take() else {
            return Ok(fail(Reason::Stale));
        };
        let generation = interrupt_generation();
        let state = self.check_guide(scope, generation)?;
        let owner = scope.presenter.ok_or_else(refused)?;
        if !pending.valid(id, state, generation, Instant::now()) {
            return Ok(fail(Reason::Stale));
        }
        let Pending {
            expires,
            mut target,
            watch,
            ..
        } = pending;
        let lost = watch.lost.clone();
        let lease = lifetime.clone();
        let approved = bounded_worker(
            expires.saturating_duration_since(Instant::now()),
            move |live| {
                let active = || {
                    live()
                        && Instant::now() < expires
                        && lost.get().is_none()
                        && interrupt_generation() == generation
                        && lease.with_active(|| ()).is_ok()
                        && interactive_desktop::require_exact_window_observation_available().is_ok()
                        && interactive_desktop::require_desktop_observation_available().is_ok()
                };
                target
                    .wait_for_button(state, owner, cue, &active)
                    .then_some(target)
            },
        )
        .await
        .flatten();
        if Instant::now() >= expires {
            return Ok(fail(Reason::Timeout));
        }
        if let Some(reason) = watch.lost.get() {
            return Ok(fail(*reason));
        }
        let Some(target) = approved else {
            return Ok(fail(Reason::CueUnverified));
        };
        if let Some(reason) = native::compare_state(state, self.check_guide(scope, generation)?) {
            return Ok(fail(reason));
        }
        if Instant::now() >= expires {
            return Ok(fail(Reason::Timeout));
        }
        self.locate_auto(
            scope,
            lifetime,
            state,
            generation,
            watch,
            Lookup::Confirm(Box::new(target)),
        )
        .await
    }

    async fn locate_auto(
        &mut self,
        scope: &GuideScope,
        lifetime: Arc<crate::RecordingAuthorization>,
        state: ExactWindowNativeState,
        generation: u64,
        watch: Watch,
        lookup: Lookup,
    ) -> ComputerUseResult<Value> {
        let probe = matches!(lookup, Lookup::Probe);
        let offer = matches!(lookup, Lookup::Observe { offer: true });
        let result = self
            .auto_lookup(
                state,
                generation,
                lifetime.clone(),
                lookup,
                &watch,
                Instant::now() + Duration::from_secs(7),
            )
            .await;
        if lifetime.with_active(|| ()).is_err() {
            return Ok(fail(Reason::Authorization));
        }
        let current = self.check_guide(scope, generation)?;
        if let Some(reason) = watch
            .lost
            .get()
            .copied()
            .or_else(|| native::compare_state(state, current))
        {
            return Ok(fail(reason));
        }
        match result {
            ResultKind::Offer(target) if offer => {
                let reference = uuid::Uuid::new_v4().to_string();
                let result = json!({"ok":true,"status":"confirmation_required","proposal_ref":reference,
                    "bounds":target.bounds(),"coordinate_space":"physical_desktop_pixels","click_allowed":false,
                    "ttl_ms":CONSENT_TTL.as_millis(),"automatic_retry":false});
                *self.auto_flow(scope)? = Flow::Proposed(Pending {
                    reference,
                    expires: Instant::now() + CONSENT_TTL,
                    state,
                    generation,
                    target,
                    watch,
                });
                Ok(result)
            }
            ResultKind::Probe(report, reason) if probe => {
                let mut value = json!(report);
                value["ok"] = json!(true);
                value["status"] = json!("probed");
                value["reason"] = json!(reason);
                value["click_allowed"] = json!(false);
                value["automatic_retry"] = json!(false);
                Ok(value)
            }
            ResultKind::RailReport(report, reason)
                if scope.presenter.is_none() && scope.profile.is_some_and(|p| p.is_rail()) =>
            {
                Ok(
                    json!({"ok":true, "status":"rail_checked","context":"workbench_rail",
                    "reason":reason,"checks":report,"click_allowed":false,"automatic_retry":false}),
                )
            }
            ResultKind::PanelReport(report, reason)
                if scope.presenter.is_none() && scope.profile.is_some_and(|p| p.is_panel()) =>
            {
                Ok(
                    json!({"ok":true,"status":"panel_checked","context":"workbench_panel",
                    "reason":reason,"checks":report,"click_allowed":false,"automatic_retry":false}),
                )
            }
            ResultKind::Unique(target)
                if !probe
                    && scope.presenter.is_some()
                    && target.profile() == scope.profile.ok_or_else(refused)? =>
            {
                let reference = uuid::Uuid::new_v4().to_string();
                let result = json!({"ok":true,"status":"unique","context":target.context(),"source":target.source(),
                    "bounds":target.bounds(),"coordinate_space":"physical_desktop_pixels","click_allowed":true,"ttl_ms":TTL.as_millis(),
                    "target_ref":reference,"automatic_retry":false});
                *self.auto_flow(scope)? = Flow::Located(Pending {
                    reference,
                    expires: Instant::now() + TTL,
                    state,
                    generation,
                    target,
                    watch,
                });
                Ok(result)
            }
            ResultKind::Hint(bounds) if !probe => {
                if scope.profile.is_some_and(|p| p.is_rail()) {
                    return Ok(
                        json!({"ok":true,"status":"hint_only","context":"workbench_rail",
                    "highlighted":true,"bounds":bounds,"coordinate_space":"physical_desktop_pixels",
                    "click_allowed":false,"automatic_retry":false}),
                    );
                }
                Ok(json!({"ok":true,"status":"hint_only","bounds":bounds,
                "coordinate_space":"physical_desktop_pixels","click_allowed":false,"automatic_retry":false}))
            }
            ResultKind::Refused(reason) => Ok(fail(reason)),
            _ => Err(refused()),
        }
    }

    pub async fn auto_presented(
        &mut self,
        scope: &GuideScope,
        id: &str,
        cue: u64,
        lifetime: Arc<crate::RecordingAuthorization>,
    ) -> ComputerUseResult<Value> {
        let flow = self.auto_flow(scope)?.take();
        let generation = interrupt_generation();
        let state = self.check_guide(scope, generation)?;
        let owner = scope.presenter.ok_or_else(refused)?;
        let Some(item) = flow.receipt(id, None, state, generation, Instant::now()) else {
            return Ok(fail(Reason::Stale));
        };
        for attempt in 0..=1 {
            if attempt == 1 {
                tokio::time::sleep(DISPLAY).await;
            }
            if !item.valid(id, state, generation, Instant::now())
                || !item.target.page_current()
                || self.check_guide(scope, generation)? != state
                || lifetime.with_active(|| ()).is_err()
                || !item.target.cue_visible(state, owner, cue)
            {
                return Ok(fail(Reason::CueUnverified));
            }
        }
        let ack = uuid::Uuid::new_v4().to_string();
        let reply = json!({"ok":true,"status":"presented","presentation_ref":ack,
            "ttl_ms":item.expires.saturating_duration_since(Instant::now()).as_millis(),"automatic_retry":false});
        *self.auto_flow(scope)? = Flow::Presented(item, ack);
        Ok(reply)
    }

    pub async fn auto_open(
        &mut self,
        scope: &GuideScope,
        id: &str,
        ack: &str,
        lifetime: Arc<crate::RecordingAuthorization>,
    ) -> ComputerUseResult<Value> {
        let flow = self.auto_flow(scope)?.take();
        let epoch = interrupt_generation();
        let state = self.check_guide(scope, epoch)?;
        let Some(pending) = flow.receipt(id, Some(ack), state, epoch, Instant::now()) else {
            return Ok(fail(Reason::Stale));
        };
        self.require_observed_input_available()?;
        let Pending {
            expires,
            target,
            watch,
            ..
        } = pending;
        let prior = Arc::new(target);
        let result = self
            .auto_lookup(
                state,
                epoch,
                lifetime.clone(),
                Lookup::Repeat(prior.clone()),
                &watch,
                expires,
            )
            .await;
        if let Some(reason) = watch.lost.get() {
            return Ok(fail(*reason));
        }
        if let ResultKind::Refused(r) = result {
            return Ok(fail(r));
        }
        if !matches!(result,ResultKind::Unique(ref hit) if hit==prior.as_ref())
            || self.check_guide(scope, epoch)? != state
            || Instant::now() >= expires
            || watch.lost.get().is_some()
        {
            return Ok(fail(Reason::Changed));
        }
        self.require_observed_input_available()?;
        if !prior.page_current() {
            return Ok(fail(Reason::Changed));
        }
        let point = prior.point();
        self.deliver_guide_point(state, epoch, expires, point, lifetime, move || {
            watch.lost.get().is_none() && prior.owns_point(state)
        })
        .await
    }
}

#[cfg(test)]
mod tests;
