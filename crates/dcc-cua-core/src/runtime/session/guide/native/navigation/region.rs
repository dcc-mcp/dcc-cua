//! A single, human-confirmed workbench selection. No image or input reference.
use super::*;
use dcc_cua_protocol::guide::RegionSelection;
use guide::region::{Layout, Outcome};

const SELECTION_TTL: Duration = Duration::from_secs(60);

#[derive(Default)]
pub(super) enum Lease<T = Layout> {
    #[default]
    Fresh,
    Pending {
        reference: String,
        expires: Instant,
        generation: u64,
        state: ExactWindowNativeState,
        layout: T,
    },
    Consumed,
}

impl<T> Lease<T> {
    fn take(&mut self) -> Self {
        std::mem::replace(self, Self::Consumed)
    }

    fn claim(
        self,
        request: &RegionSelection,
        state: ExactWindowNativeState,
        generation: u64,
        now: Instant,
    ) -> Option<(T, Instant)> {
        match self {
            Self::Pending {
                reference,
                expires,
                state: original,
                generation: epoch,
                layout,
            } if request.user_confirmed
                && request.region_ref == reference
                && now < expires
                && state == original
                && generation == epoch =>
            {
                Some((layout, expires))
            }
            _ => None,
        }
    }
}

fn blocked(status: &'static str) -> Value {
    json!({"ok":false,"status":status,"click_allowed":false,"automatic_retry":false})
}

fn publish(outcome: Outcome) -> Value {
    match outcome {
        Outcome::Hint(bounds) => {
            json!({"ok":true,"status":"hint_only","coordinate_space":"physical_desktop_pixels",
            "bounds":bounds,"click_allowed":false,"automatic_retry":false})
        }
        Outcome::Missing => blocked("missing"),
        Outcome::Ambiguous => blocked("ambiguous"),
        Outcome::Unavailable => blocked("ocr_unavailable"),
        Outcome::Refused => blocked("region_refused"),
    }
}

impl ComputerUseSession {
    pub async fn workbench_region(
        &mut self,
        scope: &GuideScope,
        selection: Option<RegionSelection>,
        lifetime: Arc<crate::RecordingAuthorization>,
    ) -> ComputerUseResult<Value> {
        let nav = self.navigation.as_mut().ok_or_else(refused)?;
        if !nav.profile.is_region() || Some(nav.profile) != scope.profile {
            return Err(refused());
        }
        // Consume before all checks and awaits, including failed selection and cancellation.
        let prior = nav.region.take();
        let generation = interrupt_generation();
        let state = self.check_guide(scope, generation)?;
        let exclusion = self
            .execution_fence
            .as_ref()
            .ok_or_else(refused)?
            .capture_exclusion_source();
        let auth = lifetime.clone();
        let allowed = move || {
            interrupt_generation() == generation
                && auth.with_active(|| ()).is_ok()
                && interactive_desktop::require_exact_window_observation_available().is_ok()
                && interactive_desktop::require_desktop_observation_available().is_ok()
                && exclusion.validate_active().is_ok()
        };
        let guard = self
            .execution_fence
            .as_ref()
            .ok_or_else(refused)?
            .capture_exclusion_source();
        let check = |this: &mut ComputerUseSession| -> ComputerUseResult<()> {
            if this.check_guide(scope, generation)? != state || lifetime.with_active(|| ()).is_err()
            {
                return Err(refused());
            }
            Ok(())
        };
        match (prior, selection) {
            (Lease::Fresh, None) => {
                let result = bounded_worker(Duration::from_secs(3), move |live| {
                    guide::region::prepare(state, || live() && allowed())
                })
                .await
                .flatten();
                check(self)?;
                let Some(layout) = result else {
                    return Ok(blocked("region_refused"));
                };
                let reference = uuid::Uuid::new_v4().to_string();
                let mut reply = json!({"ok":true,"status":"ready","region_ref":reference,
                    "ttl_ms":SELECTION_TTL.as_millis(),"coordinate_space":"physical_desktop_pixels",
                    "safe_bounds":layout.safe_bounds,"click_allowed":false,"automatic_retry":false});
                if let Some(candidate) = layout.candidate_bounds {
                    reply["candidate_bounds"] = json!(candidate);
                }
                self.navigation.as_mut().ok_or_else(refused)?.region = Lease::Pending {
                    reference,
                    expires: Instant::now() + SELECTION_TTL,
                    generation,
                    state,
                    layout,
                };
                Ok(reply)
            }
            (prior, Some(request)) => {
                let Some((layout, expires)) =
                    prior.claim(&request, state, generation, Instant::now())
                else {
                    return Ok(blocked("region_refused"));
                };
                let outcome = bounded_worker(Duration::from_secs(6), move |live| {
                    let active = || live() && Instant::now() < expires && allowed();
                    if !active() {
                        return Outcome::Refused;
                    }
                    let Ok(_overlay) =
                        guard.begin_until(expires.min(Instant::now() + Duration::from_millis(600)))
                    else {
                        return Outcome::Refused;
                    };
                    guide::region::locate(state, layout, request.bounds, active)
                })
                .await
                .unwrap_or(Outcome::Refused);
                check(self)?;
                if Instant::now() >= expires {
                    return Ok(blocked("region_refused"));
                }
                Ok(publish(outcome))
            }
            _ => Ok(blocked("region_refused")),
        }
    }
}

#[cfg(test)]
mod tests;
