//! Process-wide human-pointer arbitration for shared foreground input.
//!
//! A meaningful physical gesture closes agent admission for the whole Host
//! process. The next agent action waits until the pointer has been quiet for
//! five seconds, then still goes through the normal fresh-observation and
//! target revalidation gates. Controller-injected pointer events are ignored.

#[cfg(windows)]
use std::sync::{Arc, Mutex, OnceLock};
#[cfg(windows)]
use std::time::Duration;

#[cfg(all(windows, feature = "companion"))]
use dcc_cua_core::human_pointer_takeover::PointerTakeoverEventKind;
#[cfg(windows)]
use dcc_cua_core::{
    HumanPointerTakeoverGuard, PointerActivityKind, PointerEventProvenance, ResumeGateEvidence,
    SharedPointerLeaseIdentity,
};

#[cfg(all(windows, feature = "companion"))]
use agent_buddy_client::BuddyClient;
#[cfg(all(windows, feature = "companion"))]
use agent_buddy_protocol::{BuddyEvent, BuddyGesture, BuddyRole, BuddyStatus};

#[cfg(windows)]
struct HumanTakeoverRuntime {
    guard: HumanPointerTakeoverGuard,
    lease: SharedPointerLeaseIdentity,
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
    if state.lease.process_id == process_id && state.lease.window_handle == window_handle {
        return Ok(());
    }
    // Advance elapsed quiet windows before deciding whether a cross-window
    // lease switch is safe. Still preserve active takeovers, held buttons,
    // latched stops, and unsupported monitoring so another session cannot
    // silently reopen input admission.
    let now = now_ms();
    state.guard.poll_idle(now);
    let status = state.guard.status();
    if status.stop_latched
        || status.held_button_bits != 0
        || matches!(
            status.state,
            dcc_cua_core::PointerTakeoverState::YieldedHumanActive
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
    let was_idle_eligible = status.state == dcc_cua_core::PointerTakeoverState::IdleEligible;
    let generation = state.lease.generation.saturating_add(1).max(1);
    state.guard.close(now);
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
    if was_idle_eligible {
        dcc_cua_interrupt::set_soft_pause(false);
        #[cfg(feature = "companion")]
        emit_human_takeover_resumed(&mut state);
    }
    Ok(())
}

#[cfg(not(windows))]
pub(crate) fn bind_lease(_process_id: u32, _window_handle: u64) -> Result<(), crate::HostError> {
    Ok(())
}

#[cfg(windows)]
pub(crate) fn observed_yield_cycle() -> u64 {
    runtime()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .guard
        .status()
        .yield_cycle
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
        dcc_cua_interrupt::set_soft_pause(true);
        #[cfg(feature = "companion")]
        if event.kind == PointerTakeoverEventKind::HumanYieldStarted {
            emit_human_takeover_started(&mut state);
        }
    }
}

#[cfg(windows)]
fn ensure_started_locked(state: &mut HumanTakeoverRuntime) -> Result<(), crate::HostError> {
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
            return Ok(());
        }
        let reason = "observer stopped or lost events";
        state.guard.mark_unsupported(reason, now_ms());
        dcc_cua_interrupt::set_soft_pause(true);
        return Err(crate::HostError::Protocol(format!(
            "human pointer takeover monitor unavailable: {reason}"
        )));
    }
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
        let lease = state.lease.clone();
        let resumed = state
            .guard
            .try_resume(
                &ResumeGateEvidence {
                    lease,
                    yield_cycle: status.yield_cycle,
                    fresh_observation_valid: true,
                    effect_reconciled: true,
                },
                now,
            )
            .is_ok();
        if resumed {
            #[cfg(feature = "companion")]
            emit_human_takeover_resumed(&mut state);
        }
        resumed
    } else {
        false
    };
    if ready {
        dcc_cua_interrupt::set_soft_pause(false);
    }
    Ok(ready)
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
