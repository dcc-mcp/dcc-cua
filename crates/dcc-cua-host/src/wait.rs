//! Bounded semantic waits that share one absolute request deadline.

use std::sync::OnceLock;

use super::*;

static INTERRUPT_NOTIFY: OnceLock<tokio::sync::Notify> = OnceLock::new();

fn notify_interrupt_waiters() {
    if let Some(notify) = INTERRUPT_NOTIFY.get() {
        notify.notify_waiters();
    }
}

fn interrupt_notify() -> &'static tokio::sync::Notify {
    let notify = INTERRUPT_NOTIFY.get_or_init(tokio::sync::Notify::new);
    register_interrupt_listener(notify_interrupt_waiters);
    notify
}

pub(super) async fn wait_for_interrupt_change(observed_generation: u64) -> u64 {
    let notify = interrupt_notify();
    loop {
        let notified = notify.notified();
        tokio::pin!(notified);
        notified.as_mut().enable();
        let current = interrupt_generation();
        if interrupt_generation_changed(observed_generation, current) {
            return current;
        }
        notified.await;
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum WaitProbeOutcome<T> {
    Cancelled,
    TimedOut,
    Completed(T),
}

pub(super) async fn wait_for_probe_until<T>(
    cancellation: &CancellationHandle,
    deadline: tokio::time::Instant,
    probe: impl std::future::Future<Output = T>,
) -> WaitProbeOutcome<T> {
    tokio::select! {
        biased;
        _ = cancellation.cancelled() => WaitProbeOutcome::Cancelled,
        _ = tokio::time::sleep_until(deadline) => WaitProbeOutcome::TimedOut,
        result = probe => WaitProbeOutcome::Completed(result),
    }
}

pub(super) async fn handle_wait_for(
    host: &mut HostSession,
    cancellation: &CancellationHandle,
    session_id: &str,
    condition: &WaitCondition,
    timeout_ms: u64,
    interval_ms: u64,
) -> Result<(Value, Option<Vec<u8>>), HostError> {
    let started = Instant::now();
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_millis(timeout_ms);
    loop {
        ensure_session_not_interrupted(host).await?;
        let root = match wait_for_probe_until(cancellation, deadline, async {
            if condition.kind == "target_foreground" {
                host.session.window_state().await
            } else {
                host.session.accessibility_snapshot(5_000, 25).await
            }
        })
        .await
        {
            WaitProbeOutcome::Cancelled => {
                host.abandon_wait_probe();
                return Ok((cancelled_response(session_id, started), None));
            }
            WaitProbeOutcome::TimedOut => {
                host.abandon_wait_probe();
                return Ok((timeout_response(session_id, condition, started), None));
            }
            WaitProbeOutcome::Completed(result) => result,
        };
        let root = host.finish_observation_sensitive_attempt(root)?;
        ensure_session_not_interrupted(host).await?;
        if condition.kind == "target_foreground" {
            host.observe_target_state(&root);
        }
        if wait_condition_matches(&root, condition) {
            return Ok((
                json!({
                    "type":"wait_completed",
                    "success":true,
                    "session_id":session_id,
                    "condition":condition.kind,
                    "elapsed_ms":started.elapsed().as_millis(),
                }),
                None,
            ));
        }
        match wait_for_probe_until(
            cancellation,
            deadline,
            tokio::time::sleep(std::time::Duration::from_millis(interval_ms)),
        )
        .await
        {
            WaitProbeOutcome::Cancelled => {
                return Ok((cancelled_response(session_id, started), None));
            }
            WaitProbeOutcome::TimedOut => {
                return Ok((timeout_response(session_id, condition, started), None));
            }
            WaitProbeOutcome::Completed(()) => {}
        }
    }
}

fn cancelled_response(session_id: &str, started: Instant) -> Value {
    json!({
        "type":"wait_cancelled",
        "success":false,
        "session_id":session_id,
        "error_code":"cancelled",
        "elapsed_ms":started.elapsed().as_millis(),
    })
}

fn timeout_response(session_id: &str, condition: &WaitCondition, started: Instant) -> Value {
    json!({
        "type":"wait_completed",
        "success":false,
        "session_id":session_id,
        "condition":condition.kind,
        "error_code":"timeout",
        "elapsed_ms":started.elapsed().as_millis(),
    })
}

pub(super) fn wait_condition_matches(root: &Value, condition: &WaitCondition) -> bool {
    if condition.kind == "target_foreground" {
        return root["foreground"].as_bool() == Some(true)
            || root["is_foreground"].as_bool() == Some(true);
    }
    root["elements"].as_array().is_some_and(|elements| {
        elements.iter().any(|element| {
            if let Some(index) = condition.element_index {
                let actual = element["element_index"]
                    .as_u64()
                    .or_else(|| element["index"].as_u64());
                if actual != Some(u64::from(index)) {
                    return false;
                }
            }
            match condition.kind.as_str() {
                "element_present" => true,
                "text_contains" => condition.text.as_deref().is_some_and(|expected| {
                    ["name", "label", "title", "text", "value"]
                        .iter()
                        .filter_map(|field| element[*field].as_str())
                        .any(|actual| actual.contains(expected))
                }),
                "text_equals" => condition.text.as_deref().is_some_and(|expected| {
                    ["name", "label", "title", "text"]
                        .iter()
                        .filter_map(|field| element[*field].as_str())
                        .any(|actual| actual == expected)
                }),
                "value_equals" => condition
                    .value
                    .as_deref()
                    .is_some_and(|expected| element["value"].as_str() == Some(expected)),
                _ => false,
            }
        })
    })
}
