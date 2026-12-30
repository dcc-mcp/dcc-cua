//! Cross-process admission for one window. Never reuses a grant or a view.
use super::*;

#[derive(Clone, Copy, Default)]
pub(super) enum Source {
    #[default]
    Mcp,
    Jsonl,
    Script,
    // Only the in-process checked interpreter may install this value.
    Checked {
        pid: u32,
        hwnd: u64,
        steps: usize,
        elapsed_us: u64,
        waited: bool,
    },
}

impl Source {
    pub(super) fn kind(self) -> &'static str {
        match self {
            Self::Mcp => "mcp",
            Self::Jsonl => "task_jsonl",
            Self::Script => "script_v1",
            Self::Checked { .. } => "checked_v2",
        }
    }
}

#[derive(Default)]
pub(super) struct Admission {
    pub(super) target: Option<(u32, u64)>,
    pub(super) waited: bool,
    pub(super) micros: u64,
    #[cfg(windows)]
    turn: Option<crate::window_turn::AsyncWindowTurn>,
}

/// A window turn acquired before the shared-session lock is taken. Holding
/// the lock during `AsyncWindowTurn::acquire` (which can wait up to 30s for a
/// writer held by another client) stalls every other sessionless request on
/// that shared session, including `stop_task`. Pre-acquiring here keeps the
/// wait outside the lock; the turn is then handed to `admit_writer`.
#[cfg(windows)]
pub(super) struct PreAcquiredTurn {
    pub(super) pid: u32,
    pub(super) hwnd: u64,
    guard: crate::window_turn::AsyncWindowTurn,
    micros: u64,
}

/// Detect a `tools/call` `start_task` request whose arguments require an
/// exclusive writer window turn. Used by the HTTP transport to acquire the
/// turn before taking the shared-session lock.
#[cfg(windows)]
pub(super) fn writer_turn_target(message: &Value) -> Option<(u32, u64)> {
    if message.get("method").and_then(Value::as_str) != Some("tools/call") {
        return None;
    }
    let params = message.get("params")?;
    if params.get("name").and_then(Value::as_str) != Some("start_task") {
        return None;
    }
    let arguments = params.get("arguments")?;
    let input: PrepareTaskInput = serde_json::from_value(arguments.clone()).ok()?;
    let pid = input.target_process_id?;
    let hwnd = input.target_window_handle?;
    writer(&input).then_some((pid, hwnd))
}

/// Every writer target in a single (possibly batched) request. The HTTP
/// transport pre-acquires a turn for each so a later writer in the batch can
/// never wait on the shared-session lock it is itself holding.
#[cfg(windows)]
pub(super) fn writer_turn_targets(decoded: &Value) -> Vec<(u32, u64)> {
    let mut seen = std::collections::HashSet::new();
    let raw: Vec<(u32, u64)> = match decoded {
        Value::Array(batch) => batch.iter().filter_map(writer_turn_target).collect(),
        msg => writer_turn_target(msg).into_iter().collect(),
    };
    raw.into_iter()
        .filter(|target| seen.insert(*target))
        .collect()
}

impl TaskAuthorizationServer {
    /// Pre-acquire a writer window turn without holding the server lock. Only
    /// used by the HTTP transport for the shared sessionless session. The
    /// `checked` in-process source path needs no pre-acquisition.
    #[cfg(windows)]
    pub(super) async fn pre_acquire_writer_turn(
        pid: u32,
        hwnd: u64,
    ) -> Result<PreAcquiredTurn, String> {
        let started = Instant::now();
        // HTTP sessions are created via `automatic()` with no owner-exit
        // signal, so the wait is not cancellable by an owner; it times out on
        // its own after 30s. Acquire it here, outside the shared lock.
        let guard = crate::window_turn::AsyncWindowTurn::acquire(pid, hwnd, 30_000)
            .await
            .map_err(str::to_owned)?;
        Ok(PreAcquiredTurn {
            pid,
            hwnd,
            guard,
            micros: started.elapsed().as_micros() as u64,
        })
    }
}

pub(super) fn mutation(method: &str) -> bool {
    matches!(
        method,
        "execute_action"
            | "execute_batch"
            | "change_window_state"
            | "minimize_window"
            | "set_window_frame"
            | "invoke_menu"
            | "capture_preparation_begin"
            | "capture_preparation_stop"
            | "browser_extension_call"
            | "browser_extension_pair"
            | "browser_prepare"
            | "browser_cdp"
            | "browser_navigate"
            | "browser_activate_tab"
            | "browser_click"
            | "browser_type"
            | "browser_pointer"
            | "browser_set_input_files"
            | "browser_download"
            | "browser_dialog"
    )
}

pub(super) fn refusal(reason: &str) -> Option<Value> {
    let next = match reason {
        "window_already_held_on_connection" => "finish_existing_task",
        "previous_plan_stopped" | "previous_owner_lost" => "review_current_state",
        "queue_timeout" | "queue_unavailable" | "target_exited" | "target_unavailable"
        | "queue_cancelled" => "stop",
        _ => return None,
    };
    // Queue outcomes are not invalid arguments. Never suggest resubmitting
    // the original input or attach the generic start_task example.
    Some(json!({"ok":false,"code":reason,"error":reason,"next":next,
       "action_attempted":false,"authorization_granted":false,"automatic_retry":false}))
}

pub(super) fn writer(input: &PrepareTaskInput) -> bool {
    !input.allowed_actions.is_empty()
        || input.allow_capture_preparation
        || input.allowed_methods.iter().any(|m| mutation(m))
}

impl Admission {
    pub(super) fn report(&self) -> Value {
        json!({"mode": if self.target.is_some() {"exclusive_window"}else{"independent"},
            "waited":self.waited,"acquire_us":self.micros})
    }

    pub(super) async fn release(&mut self, _confirmed: bool) {
        #[cfg(windows)]
        if let Some(turn) = self.turn.take() {
            turn.finish(_confirmed).await;
        }
        self.target = None;
    }
}

impl TaskAuthorizationServer {
    pub(super) async fn admit_writer(&mut self, pid: u32, hwnd: u64) -> Result<Admission, String> {
        // Consume a turn pre-acquired by the HTTP transport outside the lock,
        // but only for the exact target it was acquired for. A batch may have
        // several turns; each writer consumes its matching one. Unused turns
        // are released by clear_request_state after dispatch.
        #[cfg(windows)]
        let pre_acquired = self
            .pre_acquired_turns
            .iter()
            .position(|turn| turn.pid == pid && turn.hwnd == hwnd)
            .map(|idx| self.pre_acquired_turns.remove(idx));
        #[cfg(not(windows))]
        let pre_acquired = None;
        self.admit_writer_with_turn(pid, hwnd, pre_acquired).await
    }

    /// Admit a writer, optionally using a window turn acquired before the
    /// caller took the server lock (so a 30s cross-client wait cannot stall
    /// other requests on the shared session).
    #[cfg_attr(not(windows), allow(unused_variables))]
    async fn admit_writer_with_turn(
        &mut self,
        pid: u32,
        hwnd: u64,
        #[cfg(windows)] pre_acquired: Option<PreAcquiredTurn>,
        #[cfg(not(windows))] pre_acquired: Option<()>,
    ) -> Result<Admission, String> {
        if let Source::Checked {
            pid: expected_pid,
            hwnd: expected_hwnd,
            elapsed_us,
            waited,
            ..
        } = self.source
        {
            if (pid, hwnd) != (expected_pid, expected_hwnd) {
                return Err("checked_window_changed".into());
            }
            return Ok(Admission {
                target: cfg!(windows).then_some((pid, hwnd)),
                waited,
                micros: elapsed_us,
                #[cfg(windows)]
                turn: None,
            });
        }
        #[cfg(not(windows))]
        {
            Ok(Admission::default())
        }
        #[cfg(windows)]
        {
            // This connection serves requests in order. Parking here behind
            // its own task would prevent its stop_task from ever running.
            if self
                .proposals
                .values()
                .any(|q| q.admission.target == Some((pid, hwnd)))
            {
                return Err("window_already_held_on_connection".into());
            }
            let (waited, micros, guard) = if let Some(pre) = pre_acquired {
                (pre.guard.waited, pre.micros, pre.guard)
            } else {
                let started = Instant::now();
                let admission = crate::window_turn::AsyncWindowTurn::acquire(pid, hwnd, 30_000);
                // A parked request owns neither an authorization nor an active
                // native call. Cancel only this wait on owner exit. Once admitted
                // the normal RPC drain retains ownership until cleanup completes.
                let guard = if let Some(signal) = &self.owner_exit {
                    tokio::select! {
                        biased;
                        _ = signal.wait()=>Err("queue_cancelled"),
                        outcome = admission=>outcome,
                    }
                } else {
                    admission.await
                }
                .map_err(str::to_owned)?;
                (guard.waited, started.elapsed().as_micros() as u64, guard)
            };
            Ok(Admission {
                target: Some((pid, hwnd)),
                waited,
                micros,
                turn: Some(guard),
            })
        }
    }

    pub(super) async fn prepare_queued_task(
        &mut self,
        arguments: Value,
        owned_workflow: Option<&str>,
        context: Option<dcc_cua_host::AgentContext>,
    ) -> Result<Value, String> {
        let input: PrepareTaskInput =
            serde_json::from_value(arguments).map_err(|e| format!("invalid task request: {e}"))?;
        // Reject invalid declarations without joining the queue. Validate
        // again on admission, before registering any runtime authorization.
        start_contract::validate_task_start(&input, false)?;
        self.ensure_task_capacity()?;
        let admission = match (input.target_process_id, input.target_window_handle) {
            (Some(pid), Some(hwnd)) if writer(&input) => {
                let begin = Instant::now();
                match self.admit_writer(pid, hwnd).await {
                    Ok(ticket) => ticket,
                    Err(reason) => {
                        self.record_start_refusal(
                            &input,
                            context.as_ref(),
                            begin.elapsed(),
                            &reason,
                        );
                        return Err(reason);
                    }
                }
            }
            _ => Admission::default(),
        };
        self.register_scoped_task(input, owned_workflow, context, admission)
    }

    pub(super) fn mark_outcome(&mut self, task_id: &str, method: &str, reply: &Value) {
        if let Some(proposal) = self.proposals.get_mut(task_id).filter(|q| !q.revoked) {
            proposal.trace.action(method, reply);
        }
    }
}
