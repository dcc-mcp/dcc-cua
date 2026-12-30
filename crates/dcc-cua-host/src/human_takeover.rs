//! Process-wide human-pointer arbitration for shared foreground input.
//!
//! A meaningful physical gesture closes agent admission for the whole Host
//! process. The next agent action waits until the pointer has been quiet for
//! five seconds, then still goes through the normal fresh-observation and
//! target revalidation gates. Controller-injected pointer events are ignored.

#[cfg(windows)]
use std::sync::Arc;
#[cfg(windows)]
use std::sync::{Mutex, OnceLock};
#[cfg(windows)]
use std::time::Duration;

#[cfg(all(windows, feature = "companion"))]
use dcc_cua_core::human_pointer_takeover::PointerTakeoverEventKind;
#[cfg(windows)]
use dcc_cua_core::{HumanPointerTakeoverGuard, ResumeGateEvidence, SharedPointerLeaseIdentity};
#[cfg(windows)]
use dcc_cua_core::{PointerActivityKind, PointerEventProvenance};

#[cfg(all(windows, feature = "companion"))]
use agent_buddy_client::BuddyClient;
#[cfg(all(windows, feature = "companion"))]
use agent_buddy_protocol::{BuddyEvent, BuddyGesture};
#[cfg(all(windows, feature = "companion"))]
use agent_buddy_protocol::{BuddyRole, BuddyStatus};

#[cfg(windows)]
struct HumanTakeoverRuntime {
    guard: HumanPointerTakeoverGuard,
    lease: SharedPointerLeaseIdentity,
    // A quiet pointer is only one half of a safe handoff.  These markers are
    // published by a completed native observation and are invalidated as soon
    // as the human moves or clicks again.  Keeping them beside the guard makes
    // it impossible for the wait loop to manufacture resume evidence.
    fresh_observation_cycle: Option<u64>,
    effect_reconciled_cycle: Option<u64>,
    fresh_observation_process_id: Option<u32>,
    fresh_observation_window_handle: Option<u64>,
    fresh_observation_id: Option<String>,
    fresh_observation_session_id: Option<String>,
    // Incremented on every non-controller human gesture that keeps admission
    // closed, including repeated gestures while already in YieldedHumanActive
    // where `yield_cycle` itself does not advance.
    activity_revision: u64,
    observer: Option<dcc_cua_core::WindowsPointerObserver>,
    #[cfg(feature = "companion")]
    buddy: Option<HumanTakeoverBuddyFeedback>,
}

#[cfg(all(windows, feature = "companion"))]
struct HumanTakeoverBuddyFeedback {
    client: BuddyClient,
    session_started: bool,
}

#[cfg(windows)]
static RUNTIME: OnceLock<Mutex<HumanTakeoverRuntime>> = OnceLock::new();

#[cfg(windows)]
fn runtime() -> &'static Mutex<HumanTakeoverRuntime> {
    RUNTIME.get_or_init(|| {
        Mutex::new(HumanTakeoverRuntime {
            guard: HumanPointerTakeoverGuard::default(),
            lease: SharedPointerLeaseIdentity {
                lease_id: "dcc-cua-host-process".into(),
                process_id: 0,
                window_handle: 0,
                generation: 1,
            },
            fresh_observation_cycle: None,
            effect_reconciled_cycle: None,
            fresh_observation_process_id: None,
            fresh_observation_window_handle: None,
            fresh_observation_id: None,
            fresh_observation_session_id: None,
            activity_revision: 0,
            observer: None,
            #[cfg(feature = "companion")]
            buddy: None,
        })
    })
}

#[cfg(windows)]
pub(crate) fn bind_lease(process_id: u32, window_handle: u64) -> Result<(), crate::HostError> {
    if process_id == 0 || window_handle == 0 {
        return Err(crate::HostError::Protocol(
            "human pointer takeover requires a nonzero PID/HWND lease".into(),
        ));
    }
    let mut state = runtime()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if state.lease.process_id == process_id
        && state.lease.window_handle == window_handle
        && state.guard.status().state != dcc_cua_core::PointerTakeoverState::Inactive
    {
        return Ok(());
    }
    // Advance elapsed quiet windows before deciding whether a cross-window
    // lease switch is safe. A quiet period still does not constitute operator
    // approval, so preserve idle-eligible takeovers until resume_session has
    // explicitly reopened the exact lease.
    let now = now_ms();
    state.guard.poll_idle(now);
    let status = state.guard.status();
    let released_paused_lease = state.lease.process_id == 0
        && state.lease.window_handle == 0
        && status.state == dcc_cua_core::PointerTakeoverState::StoppedLatched;
    if released_paused_lease {
        // Claim ownership of a paused lease released by an ended session while
        // keeping explicit stop latched and input admission closed until a
        // quiet window, fresh exact-target observation, and explicit
        // resume_session confirmation complete.
        let generation = state.lease.generation.saturating_add(1).max(1);
        state.fresh_observation_cycle = None;
        state.effect_reconciled_cycle = None;
        state.fresh_observation_process_id = None;
        state.fresh_observation_window_handle = None;
        state.fresh_observation_id = None;
        state.fresh_observation_session_id = None;
        state.lease = SharedPointerLeaseIdentity {
            lease_id: format!("dcc-cua-window-{process_id}-{window_handle}"),
            process_id,
            window_handle,
            generation,
        };
        return Ok(());
    }
    if status.stop_latched
        || status.held_button_bits != 0
        || matches!(
            status.state,
            dcc_cua_core::PointerTakeoverState::YieldedHumanActive
                | dcc_cua_core::PointerTakeoverState::IdleEligible
                | dcc_cua_core::PointerTakeoverState::StoppedLatched
                | dcc_cua_core::PointerTakeoverState::Unsupported
        )
    {
        return Err(crate::HostError::ComputerUse(
            dcc_cua_core::ComputerUseError::new(
                dcc_cua_core::ComputerUseErrorCode::UserInterrupted,
                "human pointer takeover is active; refresh observation before retrying",
            ),
        ));
    }
    let generation = state.lease.generation.saturating_add(1).max(1);
    state.guard.close(now);
    state.fresh_observation_cycle = None;
    state.effect_reconciled_cycle = None;
    state.fresh_observation_process_id = None;
    state.fresh_observation_window_handle = None;
    state.fresh_observation_id = None;
    state.fresh_observation_session_id = None;
    state.lease = SharedPointerLeaseIdentity {
        lease_id: format!("dcc-cua-window-{process_id}-{window_handle}"),
        process_id,
        window_handle,
        generation,
    };
    if state
        .observer
        .as_ref()
        .is_some_and(|observer| observer.is_running())
    {
        let lease = state.lease.clone();
        state.guard.activate(lease, now);
    }
    Ok(())
}

#[cfg(not(windows))]
pub(crate) fn bind_lease(_process_id: u32, _window_handle: u64) -> Result<(), crate::HostError> {
    Ok(())
}

#[cfg(windows)]
fn observed_revision_locked(state: &HumanTakeoverRuntime) -> u64 {
    state
        .guard
        .status()
        .yield_cycle
        .saturating_add(state.activity_revision)
}

#[cfg(windows)]
pub(crate) fn observed_yield_cycle() -> u64 {
    let state = runtime()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    observed_revision_locked(&state)
}

#[cfg(windows)]
fn human_takeover_disabled(value: Option<&str>) -> bool {
    value == Some("1")
}

#[cfg(not(windows))]
pub(crate) fn observed_yield_cycle() -> u64 {
    0
}

#[cfg(windows)]
fn now_ms() -> u64 {
    static START: OnceLock<std::time::Instant> = OnceLock::new();
    START
        .get_or_init(std::time::Instant::now)
        .elapsed()
        .as_millis()
        .try_into()
        .unwrap_or(u64::MAX)
}

#[cfg(all(windows, feature = "companion"))]
const HUMAN_TAKEOVER_SESSION: &str = "cua-human-takeover";

#[cfg(all(windows, feature = "companion"))]
fn emit_human_takeover_started(state: &mut HumanTakeoverRuntime) {
    if !crate::request_handler::buddy::connection_feedback_enabled() {
        return;
    }
    let feedback = state
        .buddy
        .get_or_insert_with(|| HumanTakeoverBuddyFeedback {
            client: BuddyClient::try_connect(),
            session_started: false,
        });
    if !feedback.client.is_connected() {
        return;
    }
    if !feedback.session_started {
        let _ = feedback.client.emit(BuddyEvent::SessionStart {
            session: HUMAN_TAKEOVER_SESSION.into(),
            role: BuddyRole::Lead,
            parent: None,
            label: "Human control".into(),
            dcc_type: Some("dcc-cua".into()),
            target: None,
        });
        feedback.session_started = true;
    }
    let _ = feedback.client.emit(BuddyEvent::Status {
        session: HUMAN_TAKEOVER_SESSION.into(),
        status: BuddyStatus::Waiting,
        detail: Some("Waiting for your input".into()),
        progress: None,
        target: None,
    });
    let _ = feedback.client.emit(BuddyEvent::Express {
        session: HUMAN_TAKEOVER_SESSION.into(),
        gesture: BuddyGesture::Takeover,
        text: Some("You have control".into()),
        ttl_ms: Some(2_400),
        target: None,
    });
}

#[cfg(all(windows, feature = "companion"))]
fn emit_human_takeover_resumed(state: &mut HumanTakeoverRuntime) {
    let Some(feedback) = state.buddy.as_mut() else {
        return;
    };
    if !feedback.client.is_connected() {
        feedback.session_started = false;
        return;
    }
    if feedback.session_started {
        let _ = feedback.client.emit(BuddyEvent::SessionEnd {
            session: HUMAN_TAKEOVER_SESSION.into(),
        });
        feedback.session_started = false;
    }
    // Keep the resume cue presentation-only. The real CUA session remains the
    // authority for active work and target binding.
    let _ = feedback.client.emit(BuddyEvent::Express {
        session: "cua-human-resume".into(),
        gesture: BuddyGesture::Resume,
        text: Some("Agent resumed".into()),
        ttl_ms: Some(1_600),
        target: None,
    });
}

#[cfg(windows)]
fn dispatch(activity: dcc_cua_core::ObservedPointerActivity) {
    let mut state = runtime()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let is_button = matches!(
        activity.kind,
        PointerActivityKind::ButtonDown(_) | PointerActivityKind::ButtonUp(_)
    );
    let is_controller = activity.provenance == PointerEventProvenance::ControllerInjected;
    if let Some(event) = state.guard.on_pointer_activity(
        is_controller,
        activity.meaningful,
        is_button,
        activity.held_buttons.bits(),
        now_ms(),
    ) && !event.admission_open
    {
        // Any new human gesture invalidates the observation that previously
        // reconciled the scene.  A later quiet period must wait for another
        // successful observation before admitting agent input.
        state.activity_revision = state.activity_revision.saturating_add(1);
        state.fresh_observation_cycle = None;
        state.effect_reconciled_cycle = None;
        state.fresh_observation_process_id = None;
        state.fresh_observation_window_handle = None;
        state.fresh_observation_id = None;
        state.fresh_observation_session_id = None;
        dcc_cua_interrupt::set_soft_pause(true);
        #[cfg(feature = "companion")]
        if event.kind == PointerTakeoverEventKind::HumanYieldStarted {
            emit_human_takeover_started(&mut state);
        }
    }
}

#[cfg(windows)]
fn ensure_started_locked(state: &mut HumanTakeoverRuntime) -> Result<(), crate::HostError> {
    // Disposable CI fixtures generate their own pointer events and have no
    // human operator. They opt out explicitly so the real observer does
    // not mistake unrelated runner activity for a takeover. The default
    // remains enabled for every interactive desktop.
    if human_takeover_disabled(
        std::env::var("DCC_CUA_DISABLE_HUMAN_POINTER_TAKEOVER")
            .ok()
            .as_deref(),
    ) {
        if state.guard.status().state == dcc_cua_core::PointerTakeoverState::Inactive {
            let lease = state.lease.clone();
            state.guard.activate(lease, now_ms());
        }
        return Ok(());
    }

    if state.guard.status().state == dcc_cua_core::PointerTakeoverState::Unsupported {
        return Err(crate::HostError::Protocol(format!(
            "human pointer takeover monitor unavailable: {}",
            state
                .guard
                .status()
                .unsupported_reason
                .as_deref()
                .unwrap_or("observer stopped or lost events")
        )));
    }
    if let Some(observer) = state.observer.as_ref() {
        if observer.is_running() {
            if state.guard.status().state == dcc_cua_core::PointerTakeoverState::Inactive {
                let lease = state.lease.clone();
                state.guard.activate(lease, now_ms());
            }
            return Ok(());
        }
        let reason = "observer stopped or lost events";
        state.guard.mark_unsupported(reason, now_ms());
        dcc_cua_interrupt::set_soft_pause(true);
        Err(crate::HostError::Protocol(format!(
            "human pointer takeover monitor unavailable: {reason}"
        )))
    } else {
        let lease = state.lease.clone();
        state.guard.activate(lease, now_ms());
        match dcc_cua_core::WindowsPointerObserver::start(Arc::new(dispatch)) {
            Ok(observer) => {
                state.observer = Some(observer);
                Ok(())
            }
            Err(error) => {
                state
                    .guard
                    .mark_unsupported(format!("observer start failed: {error}"), now_ms());
                dcc_cua_interrupt::set_soft_pause(true);
                Err(crate::HostError::Protocol(format!(
                    "human pointer takeover monitor unavailable: {error}"
                )))
            }
        }
    }
}

#[cfg(windows)]
pub(crate) fn is_human_quiet_ready() -> Result<bool, crate::HostError> {
    let mut state = runtime()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    ensure_started_locked(&mut state)?;
    let now = now_ms();
    state.guard.poll_idle(now);
    let status = state.guard.status();
    let ready = if status.admission_open {
        true
    } else if status.state == dcc_cua_core::PointerTakeoverState::IdleEligible {
        let cycle = status.yield_cycle;
        let evidence_ready = state.fresh_observation_cycle == Some(cycle)
            && state.effect_reconciled_cycle == Some(cycle)
            && state.fresh_observation_process_id == Some(state.lease.process_id)
            && state.fresh_observation_window_handle == Some(state.lease.window_handle);
        if !evidence_ready {
            return Err(crate::HostError::ComputerUse(
                dcc_cua_core::ComputerUseError::new(
                    dcc_cua_core::ComputerUseErrorCode::UserInterrupted,
                    "human pointer takeover ended; refresh the exact target observation before retrying",
                ),
            ));
        }
        // Quiet time never clears the pause. The caller must explicitly invoke
        // resume_session after presenting this fresh observation to the user.
        return Err(crate::HostError::ComputerUse(
            dcc_cua_core::ComputerUseError::new(
                dcc_cua_core::ComputerUseErrorCode::UserInterrupted,
                "human pointer takeover is idle; explicit resume_session confirmation is required",
            ),
        ));
    } else if status.state == dcc_cua_core::PointerTakeoverState::StoppedLatched {
        return Err(crate::HostError::ComputerUse(
            dcc_cua_core::ComputerUseError::new(
                dcc_cua_core::ComputerUseErrorCode::UserInterrupted,
                "human pointer takeover stop is latched; refresh the exact target observation and confirm resume_session before retrying",
            ),
        ));
    } else {
        false
    };
    if ready {
        dcc_cua_interrupt::set_soft_pause(false);
    }
    Ok(ready)
}

/// Record that a complete native observation has reconciled the target after
/// the current human takeover cycle.  The caller must invoke this only after
/// the observation and its target identity have been validated, passing the
/// takeover cycle sampled before capture began.
#[cfg(windows)]
pub(crate) fn note_fresh_observation(
    process_id: u32,
    window_handle: u64,
    observation_id: &str,
    session_id: &str,
    expected_cycle: u64,
) {
    let mut state = runtime()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let revision = observed_revision_locked(&state);
    // Reject observations that raced with any new human pointer gesture,
    // including repeated gestures while already yielded.
    if revision != expected_cycle {
        return;
    }
    let cycle = state.guard.status().yield_cycle;
    state.fresh_observation_cycle = Some(cycle);
    state.effect_reconciled_cycle = Some(cycle);
    state.fresh_observation_process_id = Some(process_id);
    state.fresh_observation_window_handle = Some(window_handle);
    state.fresh_observation_id = Some(observation_id.to_owned());
    state.fresh_observation_session_id = Some(session_id.to_owned());
}

#[cfg(not(windows))]
pub(crate) fn note_fresh_observation(
    _process_id: u32,
    _window_handle: u64,
    _observation_id: &str,
    _session_id: &str,
    _expected_cycle: u64,
) {
}

/// Release the takeover lease owned by a stopped session so a closed or stale
/// target window cannot permanently block rebinding the same or a new window.
///
/// Ownership release never clears an active human pause: if takeover is still
/// yielded, idle-eligible, has held buttons, or soft pause is latched, the
/// guard latches an explicit stop and leaves soft pause set so stopping and
/// restarting a session cannot bypass explicit human-to-agent resume approval.
#[cfg(windows)]
pub(crate) fn release_lease_for_target(process_id: u32, window_handle: u64) {
    let mut state = runtime()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if state.lease.process_id != process_id || state.lease.window_handle != window_handle {
        return;
    }
    let now = now_ms();
    let status = state.guard.status();
    let preserve_pause = dcc_cua_interrupt::is_soft_paused()
        || status.held_button_bits != 0
        || status.stop_latched
        || matches!(
            status.state,
            dcc_cua_core::PointerTakeoverState::YieldedHumanActive
                | dcc_cua_core::PointerTakeoverState::IdleEligible
                | dcc_cua_core::PointerTakeoverState::StoppedLatched
        );
    state.fresh_observation_cycle = None;
    state.effect_reconciled_cycle = None;
    state.fresh_observation_process_id = None;
    state.fresh_observation_window_handle = None;
    state.fresh_observation_id = None;
    state.fresh_observation_session_id = None;
    let next_generation = state.lease.generation.saturating_add(1).max(1);
    state.lease = SharedPointerLeaseIdentity {
        lease_id: "dcc-cua-host-process".into(),
        process_id: 0,
        window_handle: 0,
        generation: next_generation,
    };
    if preserve_pause {
        // Keep admission closed and preserve the human pause separately from
        // releasing stale session ownership.
        state.guard.explicit_stop(
            Some("session ended while human pointer takeover was active".into()),
            now,
        );
    } else {
        state.guard.close(now);
    }
}

#[cfg(not(windows))]
pub(crate) fn release_lease_for_target(_process_id: u32, _window_handle: u64) {}

/// Return whether a human takeover pause is currently active for the given
/// target so inactive-session resume can restore observation capability
/// without prematurely opening input admission.
#[cfg(windows)]
pub(crate) fn is_paused_for_target(process_id: u32, window_handle: u64) -> bool {
    let mut state = runtime()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    state.guard.poll_idle(now_ms());
    let status = state.guard.status();
    state.lease.process_id == process_id
        && state.lease.window_handle == window_handle
        && (dcc_cua_interrupt::is_soft_paused()
            || status.held_button_bits != 0
            || status.stop_latched
            || matches!(
                status.state,
                dcc_cua_core::PointerTakeoverState::YieldedHumanActive
                    | dcc_cua_core::PointerTakeoverState::IdleEligible
                    | dcc_cua_core::PointerTakeoverState::StoppedLatched
            ))
}

#[cfg(not(windows))]
pub(crate) fn is_paused_for_target(_process_id: u32, _window_handle: u64) -> bool {
    false
}

/// Explicitly approve a human-to-agent handoff for the exact session target.
/// Quiet time and a fresh observation are necessary but never sufficient on
/// their own. The caller must keep the same target binding and observation ID.
///
/// Returns `Ok(true)` when a human-takeover pause was resumed on an active
/// lease, or `Ok(false)` when no takeover guard is active.
#[cfg(windows)]
pub(crate) fn approve_human_resume(
    process_id: u32,
    window_handle: u64,
    observation_id: Option<&str>,
    session_id: &str,
) -> Result<bool, crate::HostError> {
    let mut state = runtime()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let now = now_ms();
    state.guard.poll_idle(now);
    let status = state.guard.status();
    if status.state == dcc_cua_core::PointerTakeoverState::Inactive {
        return Ok(false);
    }
    if state.lease.process_id != process_id || state.lease.window_handle != window_handle {
        return Err(crate::HostError::ComputerUse(
            dcc_cua_core::ComputerUseError::new(
                dcc_cua_core::ComputerUseErrorCode::UserInterrupted,
                "human pointer takeover belongs to a different PID/HWND lease",
            ),
        ));
    }
    if status.state == dcc_cua_core::PointerTakeoverState::Active {
        let was_paused = dcc_cua_interrupt::is_soft_paused();
        dcc_cua_interrupt::set_soft_pause(false);
        return Ok(was_paused);
    }
    if status.state == dcc_cua_core::PointerTakeoverState::StoppedLatched {
        if !state.guard.is_quiet_period_elapsed(now) {
            return Err(crate::HostError::ComputerUse(
                dcc_cua_core::ComputerUseError::new(
                    dcc_cua_core::ComputerUseErrorCode::UserInterrupted,
                    "human pointer takeover is still active; wait for the pointer to become quiet",
                ),
            ));
        }
        let cycle = status.yield_cycle;
        let evidence_ready = state.fresh_observation_cycle == Some(cycle)
            && state.effect_reconciled_cycle == Some(cycle)
            && state.fresh_observation_process_id == Some(process_id)
            && state.fresh_observation_window_handle == Some(window_handle)
            && observation_id.is_some_and(|id| state.fresh_observation_id.as_deref() == Some(id))
            && state.fresh_observation_session_id.as_deref() == Some(session_id);
        if !evidence_ready {
            return Err(crate::HostError::ComputerUse(
                dcc_cua_core::ComputerUseError::new(
                    dcc_cua_core::ComputerUseErrorCode::FreshObservationRequired,
                    "resume confirmation requires the latest exact-target observation",
                ),
            ));
        }
        let lease = state.lease.clone();
        state.guard.clear_stop_latch();
        state.guard.activate(lease, now);
        dcc_cua_interrupt::set_soft_pause(false);
        #[cfg(feature = "companion")]
        emit_human_takeover_resumed(&mut state);
        return Ok(true);
    }
    if status.state != dcc_cua_core::PointerTakeoverState::IdleEligible {
        return Err(crate::HostError::ComputerUse(
            dcc_cua_core::ComputerUseError::new(
                dcc_cua_core::ComputerUseErrorCode::UserInterrupted,
                "human pointer takeover is still active; wait for the pointer to become quiet",
            ),
        ));
    }
    let cycle = status.yield_cycle;
    let evidence_ready = state.fresh_observation_cycle == Some(cycle)
        && state.effect_reconciled_cycle == Some(cycle)
        && state.fresh_observation_process_id == Some(process_id)
        && state.fresh_observation_window_handle == Some(window_handle)
        && observation_id.is_some_and(|id| state.fresh_observation_id.as_deref() == Some(id))
        && state.fresh_observation_session_id.as_deref() == Some(session_id);
    if !evidence_ready {
        return Err(crate::HostError::ComputerUse(
            dcc_cua_core::ComputerUseError::new(
                dcc_cua_core::ComputerUseErrorCode::FreshObservationRequired,
                "resume confirmation requires the latest exact-target observation",
            ),
        ));
    }
    let lease = state.lease.clone();
    state
        .guard
        .try_resume(
            &ResumeGateEvidence {
                lease,
                yield_cycle: cycle,
                fresh_observation_valid: true,
                effect_reconciled: true,
            },
            now,
        )
        .map_err(|reason| {
            crate::HostError::ComputerUse(dcc_cua_core::ComputerUseError::new(
                dcc_cua_core::ComputerUseErrorCode::UserInterrupted,
                format!("human pointer takeover could not resume: {reason:?}"),
            ))
        })?;
    dcc_cua_interrupt::set_soft_pause(false);
    #[cfg(feature = "companion")]
    emit_human_takeover_resumed(&mut state);
    Ok(true)
}

#[cfg(not(windows))]
pub(crate) fn approve_human_resume(
    _process_id: u32,
    _window_handle: u64,
    _observation_id: Option<&str>,
    _session_id: &str,
) -> Result<bool, crate::HostError> {
    Ok(false)
}

pub(crate) async fn wait_for_human_quiet(enabled: bool) -> Result<(), crate::HostError> {
    if !enabled {
        return Ok(());
    }

    #[cfg(not(windows))]
    {
        Ok(())
    }

    #[cfg(windows)]
    {
        loop {
            if is_human_quiet_ready()? {
                return Ok(());
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }
}

#[cfg(all(windows, test))]
pub(crate) fn enter_test_takeover_pause() -> Result<HumanPointerTakeoverGuard, crate::HostError> {
    let mut state = runtime()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    ensure_started_locked(&mut state)?;
    let lease = state.lease.clone();
    let previous = std::mem::take(&mut state.guard);
    state.guard.activate(lease, now_ms());
    state
        .guard
        .on_pointer_activity(false, true, false, 0, now_ms());
    dcc_cua_interrupt::set_soft_pause(true);
    Ok(previous)
}

#[cfg(all(windows, test))]
pub(crate) fn restore_test_takeover_guard(previous: HumanPointerTakeoverGuard) {
    let mut state = runtime()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    state.guard = previous;
    dcc_cua_interrupt::set_soft_pause(false);
}

#[cfg(all(windows, test))]
mod tests;
