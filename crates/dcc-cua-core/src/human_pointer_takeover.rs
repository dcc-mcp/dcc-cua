//! Typed human-pointer takeover and idle-eligibility state machine for shared
//! exact-window control leases.
//!
//! Reuses `dcc_cua_interrupt::QuietPeriodConfig` and never stores raw pointer
//! events, coordinates, or key contents. Idle eligibility is strictly a signal
//! to the host: actual resume still requires the same active lease/target, no
//! held human button, no latched stop, a fresh valid observation, and a
//! reconciled effect.

use dcc_cua_interrupt::{QuietChannel, QuietPeriodConfig};
use serde::{Deserialize, Serialize};

/// Exact lease identity bound to an active shared-pointer control session.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SharedPointerLeaseIdentity {
    pub lease_id: String,
    pub process_id: u32,
    pub window_handle: u64,
    pub generation: u64,
}

impl SharedPointerLeaseIdentity {
    #[must_use]
    pub fn matches(&self, other: &Self) -> bool {
        self.lease_id == other.lease_id
            && self.process_id == other.process_id
            && self.window_handle == other.window_handle
            && self.generation == other.generation
    }
}

/// High-level ownership state exposed to SDK and host consumers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PointerTakeoverState {
    Inactive,
    Active,
    YieldedHumanActive,
    IdleEligible,
    StoppedLatched,
    Unsupported,
}

/// Narrow event classification emitted without raw coordinates or payloads.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PointerTakeoverEventKind {
    LeaseActivated,
    HumanYieldStarted,
    HumanActivityObserved,
    IdleEligibilityReached,
    ResumeAuthorized,
    ExplicitStopLatched,
    MonitoringUnsupported,
    LeaseClosed,
}

/// Structured takeover event suitable for host/SDK telemetry and logging.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PointerTakeoverEvent {
    pub kind: PointerTakeoverEventKind,
    pub state: PointerTakeoverState,
    pub admission_open: bool,
    pub held_button_bits: u8,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    pub at_ms: u64,
}

/// Evidence required before an `IdleEligible` lease may resume input admission.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResumeGateEvidence {
    pub lease: SharedPointerLeaseIdentity,
    pub yield_cycle: u64,
    pub fresh_observation_valid: bool,
    pub effect_reconciled: bool,
}

/// Explicit denial reasons returned when a resume attempt does not satisfy all
/// shared-pointer safety gates.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ResumeDeniedReason {
    StopLatched,
    MonitoringUnsupported,
    NotIdleEligible,
    HumanButtonHeld,
    LeaseOrTargetChanged,
    FreshObservationRequired,
    EffectNotReconciled,
}

/// Current snapshot of the shared-pointer takeover guard.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PointerTakeoverStatus {
    pub state: PointerTakeoverState,
    pub admission_open: bool,
    pub stop_latched: bool,
    pub held_button_bits: u8,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub active_lease: Option<SharedPointerLeaseIdentity>,
    pub quiet_config: TakeoverQuietWindow,
    pub controller_events_ignored: u64,
    pub human_yield_count: u64,
    pub yield_cycle: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unsupported_reason: Option<String>,
}

/// Serializable projection of `dcc_cua_interrupt::QuietPeriodConfig`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct TakeoverQuietWindow {
    pub pointer_quiet_period_ms: u64,
    pub click_quiet_period_ms: u64,
}

impl From<QuietPeriodConfig> for TakeoverQuietWindow {
    fn from(config: QuietPeriodConfig) -> Self {
        Self {
            pointer_quiet_period_ms: config.pointer_quiet_period_ms,
            click_quiet_period_ms: config.click_quiet_period_ms,
        }
    }
}

/// Pure state machine governing human-pointer takeover and idle eligibility.
#[derive(Debug, Clone)]
pub struct HumanPointerTakeoverGuard {
    quiet_config: QuietPeriodConfig,
    state: PointerTakeoverState,
    admission_open: bool,
    stop_latched: bool,
    held_button_bits: u8,
    active_lease: Option<SharedPointerLeaseIdentity>,
    quiet_deadline_ms: Option<u64>,
    controller_events_ignored: u64,
    human_yield_count: u64,
    yield_cycle: u64,
    unsupported_reason: Option<String>,
}

impl Default for HumanPointerTakeoverGuard {
    fn default() -> Self {
        Self::new(QuietPeriodConfig::new(5_000, 5_000, 5_000))
    }
}

impl HumanPointerTakeoverGuard {
    #[must_use]
    pub const fn new(quiet_config: QuietPeriodConfig) -> Self {
        Self {
            quiet_config,
            state: PointerTakeoverState::Inactive,
            admission_open: false,
            stop_latched: false,
            held_button_bits: 0,
            active_lease: None,
            quiet_deadline_ms: None,
            controller_events_ignored: 0,
            human_yield_count: 0,
            yield_cycle: 0,
            unsupported_reason: None,
        }
    }

    /// Activate shared-pointer guarding for an exact lease.
    ///
    /// If an explicit stop/pause/revoke is latched, monitoring is unsupported,
    /// or the same lease is currently yielded/idle-eligible, activation keeps
    /// those gates intact and denies admission until explicitly resolved.
    pub fn activate(
        &mut self,
        lease: SharedPointerLeaseIdentity,
        now_ms: u64,
    ) -> PointerTakeoverEvent {
        if self.stop_latched {
            self.admission_open = false;
            self.state = PointerTakeoverState::StoppedLatched;
            return self.event(
                PointerTakeoverEventKind::ExplicitStopLatched,
                Some("stop remains latched".into()),
                now_ms,
            );
        }
        if self.state == PointerTakeoverState::Unsupported {
            self.admission_open = false;
            let reason = self
                .unsupported_reason
                .clone()
                .or_else(|| Some("monitoring remains unsupported".into()));
            return self.event(
                PointerTakeoverEventKind::MonitoringUnsupported,
                reason,
                now_ms,
            );
        }
        let same_lease = self
            .active_lease
            .as_ref()
            .is_some_and(|active| active.matches(&lease));
        if same_lease {
            match self.state {
                PointerTakeoverState::YieldedHumanActive => {
                    self.admission_open = false;
                    return self.event(
                        PointerTakeoverEventKind::HumanActivityObserved,
                        Some("yield remains active".into()),
                        now_ms,
                    );
                }
                PointerTakeoverState::IdleEligible => {
                    self.admission_open = false;
                    return self.event(
                        PointerTakeoverEventKind::IdleEligibilityReached,
                        Some("resume requires try_resume evidence".into()),
                        now_ms,
                    );
                }
                PointerTakeoverState::Active => {
                    return self.event(PointerTakeoverEventKind::LeaseActivated, None, now_ms);
                }
                PointerTakeoverState::Inactive
                | PointerTakeoverState::StoppedLatched
                | PointerTakeoverState::Unsupported => {}
            }
        }
        self.active_lease = Some(lease);
        self.held_button_bits = 0;
        self.quiet_deadline_ms = None;
        self.unsupported_reason = None;
        self.state = PointerTakeoverState::Active;
        self.admission_open = true;
        self.event(PointerTakeoverEventKind::LeaseActivated, None, now_ms)
    }

    /// Mark monitoring unsupported or unavailable; falls back to closed
    /// admission so callers use manual controls explicitly.
    pub fn mark_unsupported(
        &mut self,
        reason: impl Into<String>,
        now_ms: u64,
    ) -> PointerTakeoverEvent {
        let reason_text = reason.into();
        self.admission_open = false;
        self.state = PointerTakeoverState::Unsupported;
        self.unsupported_reason = Some(reason_text.clone());
        self.event(
            PointerTakeoverEventKind::MonitoringUnsupported,
            Some(reason_text),
            now_ms,
        )
    }

    /// Latch an explicit stop/pause/revoke. Idle ticks cannot clear this state.
    pub fn explicit_stop(&mut self, reason: Option<String>, now_ms: u64) -> PointerTakeoverEvent {
        self.stop_latched = true;
        self.admission_open = false;
        self.state = PointerTakeoverState::StoppedLatched;
        self.event(
            PointerTakeoverEventKind::ExplicitStopLatched,
            reason,
            now_ms,
        )
    }

    /// Clear a latched stop explicitly on behalf of a newly authorized host
    /// action. Does not automatically resume admission.
    pub fn clear_stop_latch(&mut self) {
        self.stop_latched = false;
        if self.state == PointerTakeoverState::StoppedLatched {
            self.state = PointerTakeoverState::Inactive;
        }
    }

    /// Return whether any recorded quiet deadline has elapsed and no human
    /// pointer button is currently held.
    #[must_use]
    pub fn is_quiet_period_elapsed(&self, now_ms: u64) -> bool {
        self.held_button_bits == 0
            && self
                .quiet_deadline_ms
                .is_none_or(|deadline_ms| now_ms >= deadline_ms)
    }

    /// Close monitoring when the lease ends.
    pub fn close(&mut self, now_ms: u64) -> PointerTakeoverEvent {
        self.admission_open = false;
        self.active_lease = None;
        self.held_button_bits = 0;
        self.quiet_deadline_ms = None;
        if !self.stop_latched {
            self.state = PointerTakeoverState::Inactive;
        }
        self.event(PointerTakeoverEventKind::LeaseClosed, None, now_ms)
    }

    /// Process a classified pointer observation.
    ///
    /// Controller-owned events are ignored so automated motion never
    /// self-triggers takeover. Any physical or unknown/remote event closes
    /// admission immediately.
    pub fn on_pointer_activity(
        &mut self,
        is_controller_owned: bool,
        meaningful: bool,
        is_button_transition: bool,
        held_button_bits: u8,
        now_ms: u64,
    ) -> Option<PointerTakeoverEvent> {
        if matches!(
            self.state,
            PointerTakeoverState::Inactive | PointerTakeoverState::Unsupported
        ) {
            return None;
        }

        if is_controller_owned {
            self.controller_events_ignored = self.controller_events_ignored.saturating_add(1);
            return None;
        }

        let is_stopped_latched = self.state == PointerTakeoverState::StoppedLatched;
        let was_yielded = self.state == PointerTakeoverState::YieldedHumanActive;
        // Always track button transitions and held bits even when motion is not
        // meaningful, so a release after holding still past the motion reset
        // window can never permanently deadlock `poll_idle` or `StoppedLatched`
        // recovery.
        self.held_button_bits = held_button_bits;
        // A physical click is an explicit human gesture even when the pointer
        // did not move far enough to pass the motion threshold.
        let meaningful = meaningful || is_button_transition;
        if !meaningful {
            if (was_yielded || is_stopped_latched) && is_button_transition {
                let candidate_deadline =
                    now_ms.saturating_add(self.quiet_config.for_channel(QuietChannel::Click));
                self.quiet_deadline_ms = Some(
                    self.quiet_deadline_ms
                        .map_or(candidate_deadline, |current| {
                            current.max(candidate_deadline)
                        }),
                );
                return Some(self.event(
                    PointerTakeoverEventKind::HumanActivityObserved,
                    None,
                    now_ms,
                ));
            }
            return None;
        }

        self.admission_open = false;
        let channel = if is_button_transition {
            QuietChannel::Click
        } else {
            QuietChannel::Pointer
        };
        let candidate_deadline = now_ms.saturating_add(self.quiet_config.for_channel(channel));
        self.quiet_deadline_ms = Some(
            self.quiet_deadline_ms
                .map_or(candidate_deadline, |current| {
                    current.max(candidate_deadline)
                }),
        );

        if is_stopped_latched {
            // Keep the stop latch intact while refreshing the quiet deadline
            // and signaling callers to invalidate stale observation evidence.
            return Some(self.event(
                PointerTakeoverEventKind::HumanActivityObserved,
                None,
                now_ms,
            ));
        }

        self.state = PointerTakeoverState::YieldedHumanActive;
        let kind = if was_yielded {
            PointerTakeoverEventKind::HumanActivityObserved
        } else {
            self.human_yield_count = self.human_yield_count.saturating_add(1);
            self.yield_cycle = self.yield_cycle.saturating_add(1);
            PointerTakeoverEventKind::HumanYieldStarted
        };
        Some(self.event(kind, None, now_ms))
    }

    /// Evaluate whether a yielded session has become idle-eligible.
    ///
    /// Never re-opens admission and never leaves `StoppedLatched` or
    /// `YieldedHumanActive` while any human pointer button remains held.
    pub fn poll_idle(&mut self, now_ms: u64) -> Option<PointerTakeoverEvent> {
        if self.state != PointerTakeoverState::YieldedHumanActive || self.stop_latched {
            return None;
        }
        if self.held_button_bits != 0 {
            return None;
        }
        let deadline_ms = self.quiet_deadline_ms?;
        if now_ms < deadline_ms {
            return None;
        }
        self.state = PointerTakeoverState::IdleEligible;
        Some(self.event(
            PointerTakeoverEventKind::IdleEligibilityReached,
            None,
            now_ms,
        ))
    }

    /// Attempt to resume admission after idle eligibility.
    ///
    /// Enforces every safety invariant: no latched stop, idle-eligible state,
    /// no held human button, exact same active lease/target, matching yield
    /// cycle, fresh valid observation, and reconciled effect.
    pub fn try_resume(
        &mut self,
        evidence: &ResumeGateEvidence,
        now_ms: u64,
    ) -> Result<PointerTakeoverEvent, ResumeDeniedReason> {
        if self.stop_latched {
            return Err(ResumeDeniedReason::StopLatched);
        }
        if self.state == PointerTakeoverState::Unsupported {
            return Err(ResumeDeniedReason::MonitoringUnsupported);
        }
        if self.state != PointerTakeoverState::IdleEligible {
            return Err(ResumeDeniedReason::NotIdleEligible);
        }
        if self.held_button_bits != 0 {
            return Err(ResumeDeniedReason::HumanButtonHeld);
        }
        let Some(active) = self.active_lease.as_ref() else {
            return Err(ResumeDeniedReason::LeaseOrTargetChanged);
        };
        if !active.matches(&evidence.lease) {
            return Err(ResumeDeniedReason::LeaseOrTargetChanged);
        }
        if evidence.yield_cycle != self.yield_cycle || !evidence.fresh_observation_valid {
            return Err(ResumeDeniedReason::FreshObservationRequired);
        }
        if !evidence.effect_reconciled {
            return Err(ResumeDeniedReason::EffectNotReconciled);
        }
        self.state = PointerTakeoverState::Active;
        self.admission_open = true;
        Ok(self.event(PointerTakeoverEventKind::ResumeAuthorized, None, now_ms))
    }

    #[must_use]
    pub const fn can_admit_input(&self) -> bool {
        self.admission_open
            && !self.stop_latched
            && matches!(self.state, PointerTakeoverState::Active)
    }

    #[must_use]
    pub fn status(&self) -> PointerTakeoverStatus {
        PointerTakeoverStatus {
            state: self.state,
            admission_open: self.admission_open,
            stop_latched: self.stop_latched,
            held_button_bits: self.held_button_bits,
            active_lease: self.active_lease.clone(),
            quiet_config: self.quiet_config.into(),
            controller_events_ignored: self.controller_events_ignored,
            human_yield_count: self.human_yield_count,
            yield_cycle: self.yield_cycle,
            unsupported_reason: self.unsupported_reason.clone(),
        }
    }

    fn event(
        &self,
        kind: PointerTakeoverEventKind,
        reason: Option<String>,
        at_ms: u64,
    ) -> PointerTakeoverEvent {
        PointerTakeoverEvent {
            kind,
            state: self.state,
            admission_open: self.admission_open,
            held_button_bits: self.held_button_bits,
            reason,
            at_ms,
        }
    }
}

#[cfg(test)]
mod tests;
