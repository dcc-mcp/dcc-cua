//! Bounded audit of observed routes. Only closed enums, counters, times and
//! short digests can leave the in-memory trace. No text from a task or a UI.
use super::*;
use crate::connection_diagnostics::history::{Event, Route, Status, Traffic, session_tag};
use std::collections::VecDeque;

pub(super) use crate::connection_diagnostics::history::Hint;

pub(super) fn browser_observation(args: &Value) -> bool {
    args["method"] == "browser_snapshot"
        || (args["method"] == "browser_extension_call"
            && args.pointer("/params/method").and_then(Value::as_str) == Some("snapshot"))
}

pub(super) struct Trace {
    time: Instant,
    event: Event,
    started: bool,
    pending: bool,
    interrupted: bool,
    failed: bool,
    disconnected: bool,
}

impl Trace {
    pub(super) fn new(
        source: coordination::Source,
        input: &PrepareTaskInput,
        context: Option<&dcc_cua_host::AgentContext>,
        admission: &coordination::Admission,
    ) -> Self {
        let session = context
            .map(|c| c.session_id.clone())
            .or_else(|| std::env::var("DCC_MCP_AGENT_SESSION_ID").ok())
            .or_else(|| std::env::var("CODEX_THREAD_ID").ok());
        let mut event = Event {
            origin: source.kind().into(),
            hint: input.decision_mode,
            session: session.as_deref().map(session_tag),
            parent: context
                .and_then(|c| c.parent_session_id.as_deref())
                .map(session_tag),
            traffic: Traffic::current(),
            ..Event::default()
        };
        if let coordination::Source::Checked { steps, .. } = source {
            event.planned_steps = Some(steps as u32);
        }
        let mut trace = Self {
            time: Instant::now(),
            event,
            started: false,
            pending: false,
            interrupted: false,
            failed: false,
            disconnected: false,
        };
        trace.admitted(admission);
        trace
    }

    fn admitted(&mut self, ticket: &coordination::Admission) {
        self.event.exclusive = ticket.target.is_some();
        self.event.contended = ticket.waited;
        self.event.queue_us = ticket.micros;
    }

    pub(super) fn rebind(&mut self, ticket: &coordination::Admission) {
        self.time = Instant::now();
        self.event = Event {
            origin: self.event.origin.clone(),
            hint: self.event.hint,
            session: self.event.session.clone(),
            parent: self.event.parent.clone(),
            traffic: self.event.traffic,
            ..Default::default()
        };
        self.started = false;
        self.pending = false;
        self.interrupted = false;
        self.failed = false;
        self.disconnected = false;
        self.admitted(ticket);
    }

    pub(super) fn started(&mut self) {
        self.started = true;
    }

    pub(super) fn disconnected(&mut self) {
        self.disconnected = true;
    }

    pub(super) fn checked_outcome(&mut self, result: &Value) {
        self.event.confirmed_steps = result["steps_confirmed"]
            .as_u64()
            .and_then(|v| v.try_into().ok());
        self.failed |= result["ok"] != true;
        self.pending |= result["unconfirmed_action"] == true;
        self.interrupted |= result["reason"] == "user_interrupted";
    }

    pub(super) fn can_handoff(&self) -> bool {
        self.started && !self.interrupted && !self.disconnected && !self.failed && !self.pending
    }

    pub(super) fn action(&mut self, method: &str, reply: &Value) {
        let body = &reply["structuredContent"];
        let error = reply["isError"] == true
            || body["ok"] == false
            || body["success"] == false
            || body["type"] == "error"
            || !body.is_object();
        let mutation = coordination::mutation(method);
        self.interrupted |= ["code", "error_code", "reason", "error"]
            .iter()
            .any(|k| body[*k] == "user_interrupted")
            || body.pointer("/error/code") == Some(&json!("user_interrupted"));
        if error {
            self.event.errors = self.event.errors.saturating_add(1);
            // Never tell a parked writer that an uncertain delivery succeeded.
            self.failed |= mutation || self.pending || self.interrupted;
            return;
        }
        let observe = matches!(
            method,
            "accessibility_snapshot"
                | "guide_target"
                | "navigation_observe"
                | "workbench_region_prepare"
                | "workbench_region_locate"
                | "workbench_auto_probe"
                | "workbench_auto_observe"
                | "workbench_auto_confirm"
                | "snapshot"
                | "verify_state"
                | "browser_snapshot"
                | "get_window_state"
                | "capture_preparation_snapshot"
        );
        if observe {
            self.event.observations = self.event.observations.saturating_add(1);
            if self.pending {
                self.event.readbacks = self.event.readbacks.saturating_add(1);
            }
            self.pending = false;
        }
        if mutation {
            if self.event.actions > 0 && !self.pending && self.event.readbacks > 0 {
                self.event.continuations = self.event.continuations.saturating_add(1);
            }
            self.event.actions = self.event.actions.saturating_add(1);
            if method == "execute_batch" {
                self.event.batches = self.event.batches.saturating_add(1);
            }
            self.pending = true;
            let result = body.get("result").unwrap_or(body);
            self.failed |= body["completion_unknown"] == true
                || result["completion_unknown"] == true
                || result["success"] == false
                || result["status"] == "pending"
                || body["status"] == "pending";
            // A post-action screenshot or semantic snapshot is a read.
            // Never count an input's previous observation token as its effect.
            if body
                .pointer("/post_snapshot/observation_id")
                .and_then(Value::as_str)
                .is_some_and(|id| !id.is_empty())
                && body.pointer("/post_snapshot/success") != Some(&Value::Bool(false))
                && body["observation_required"] != true
            {
                self.event.observations = self.event.observations.saturating_add(1);
                self.event.readbacks = self.event.readbacks.saturating_add(1);
                self.pending = false;
            }
        }
    }

    fn row(&self, clean: bool) -> Event {
        let mut row = self.event.clone();
        row.ended_ms = unix_time_millis();
        row.elapsed_ms = self.time.elapsed().as_millis() as u64;
        row.status = if self.interrupted {
            Status::Interrupted
        } else if !clean {
            Status::CleanupFailed
        } else if self.disconnected {
            Status::Disconnected
        } else if !self.started {
            Status::StartFailed
        } else if self.failed {
            Status::Failed
        } else if self.pending {
            Status::NoReadback
        } else {
            Status::Closed
        };
        row.route = if row.origin == "checked_v2" {
            Route::CheckedScript
        } else if row.origin == "script_v1" {
            Route::StaticScript
        } else if row.hint.is_some_and(Hint::fallback) {
            Route::Fallback
        } else if row.hint == Some(Hint::Program) && row.continuations > 0 {
            Route::ProgramWithReadback
        } else if row.batches > 0 {
            Route::Batch
        } else if row.actions >= 2 {
            Route::UnattributedMulti
        } else if row.actions == 1 {
            Route::Single
        } else {
            Route::NoAction
        };
        row
    }
}

#[derive(Default)]
pub(super) struct Book {
    rows: VecDeque<Event>,
    discarded: u64,
}

impl Book {
    fn retain(&mut self, event: Event) {
        if self.rows.len() == 64 {
            self.rows.pop_front();
            self.discarded = self.discarded.saturating_add(1);
        }
        self.rows.push_back(event);
    }
    pub(super) fn finish(&mut self, trace: &Trace, clean: bool) {
        self.retain(trace.row(clean));
    }
}

impl TaskAuthorizationServer {
    pub(super) fn record_start_refusal(
        &mut self,
        input: &PrepareTaskInput,
        context: Option<&dcc_cua_host::AgentContext>,
        duration: std::time::Duration,
        reason: &str,
    ) {
        let admission = coordination::Admission::default();
        let mut row = Trace::new(self.source, input, context, &admission).row(false);
        row.status = match reason {
            "queue_timeout" => Status::QueueTimeout,
            "window_already_held_on_connection" => Status::SameConnection,
            "previous_owner_lost" | "previous_plan_stopped" => Status::PreviousStopped,
            _ => Status::QueueUnavailable,
        };
        row.queue_us = duration.as_micros() as u64;
        row.contended = matches!(row.status, Status::QueueTimeout);
        row.route = Route::NoAction;
        self.journal.retain(row);
        self.flush_history();
    }

    pub(super) fn flush_history(&self) {
        if self.journal.rows.is_empty() {
            return;
        }
        if let Some(diagnostics) = &self.diagnostics {
            diagnostics.save_decisions(
                &self.journal.rows,
                self.journal.discarded,
                &self.performance.report(),
            );
        }
    }
}
