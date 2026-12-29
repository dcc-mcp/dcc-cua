use super::*;

pub(super) trait Transport {
    async fn send(&mut self, tool: &str, arguments: Value) -> Result<Value, String>;
}

impl Transport for ScriptServerSession {
    async fn send(&mut self, tool: &str, arguments: Value) -> Result<Value, String> {
        self.call_tool(tool, arguments).await
    }
}

type Outcome<T> = Result<T, &'static str>;

pub(super) fn verify_document_url(
    expected: Option<&str>,
    pinned: Option<&str>,
    observed: Option<&str>,
    identity: Option<&Value>,
) -> Outcome<()> {
    if expected.is_some() && observed.is_none() {
        return Err("missing_document");
    }
    let matches = match (expected, pinned, identity) {
        (Some(url), Some(digest), Some(actual)) => {
            observed == Some(url) && actual.as_str() == Some(digest)
        }
        // Legacy plans have a full URL. Compare it to the original document,
        // even when the provider redacts the query and fragment for display.
        (Some(url), None, Some(actual)) => {
            let digest = format!("{:x}", Sha256::digest(url.as_bytes()));
            actual.as_str() == Some(digest.as_str())
        }
        (_, None, None) => expected == observed,
        _ => false,
    };
    if matches {
        Ok(())
    } else {
        Err("document_changed")
    }
}

#[derive(Default)]
struct Counters {
    reads: usize,
    submitted: usize,
    confirmed: usize,
    setup_us: u128,
    initial_read_us: u128,
    index: usize,
    steps: Vec<Value>,
}

struct View {
    observation: String,
    state: String,
    elements: Vec<Value>,
}

impl View {
    fn matches(&self, tests: &[Condition]) -> Outcome<bool> {
        let mut valid = true;
        for test in tests {
            valid &= test.locate(&self.elements)?.is_some();
        }
        Ok(valid)
    }

    fn action(&self, step: &Click) -> Outcome<Value> {
        if !self.matches(&step.before)? {
            return Err("precondition_missing");
        }
        if self.matches(&step.after)? {
            return Err("effect_already_present");
        }
        let element = step
            .control
            .locate(&self.elements)?
            .ok_or("control_missing")?;
        if element["enabled"] != true
            || element["is_password"] == true
            || element["policy_tier"] != "task_grant"
            || element["backend"] != "windows_uia"
            || element["element_token"].as_str().is_none_or(str::is_empty)
            || element["element_index"].as_u64().is_none()
        {
            return Err("control_not_actionable");
        }
        Ok(json!({
            "action":{
                "action":"click","input_kind":"semantic","intent":"navigate","delivery_mode":"background",
                "element_index":element["element_index"],"element_token":element["element_token"]
            },
            "observation_id":self.observation,"accessibility_state_id":self.state,"capture_after":false
        }))
    }
}

fn failure(body: &Value) -> &'static str {
    // Mixed Host versions may use different envelopes. Never let a generic
    // outer code hide an interruption or a permission refusal.
    let codes = [
        body["code"].as_str(),
        body["error_code"].as_str(),
        body["error"]["code"].as_str(),
    ];
    for reason in [
        "user_interrupted",
        "permission_denied",
        "target_unavailable",
        "invalid_target",
        "stale_observation",
        "task_expired",
        "task_stopped",
        "task_not_found",
        "startup_timeout",
    ] {
        if codes.contains(&Some(reason)) {
            return if reason == "invalid_target" {
                "target_unavailable"
            } else {
                reason
            };
        }
    }
    // Old MCP servers return a text-only startup failure. Project a fixed
    // category without copying the Host message or changing retry behavior.
    for message in [body["error"].as_str(), body["message"].as_str()]
        .into_iter()
        .flatten()
    {
        if message.starts_with("DCC-CUA task startup timed out during ") {
            return "startup_timeout";
        }
        if message.starts_with("DCC-CUA task startup failed during ") {
            return "startup_failed";
        }
    }
    "host_refused"
}

async fn call(t: &mut impl Transport, name: &str, args: Value) -> Outcome<Value> {
    let mut response = t.send(name, args).await.map_err(|_| "transport_failure")?;
    let body = response["structuredContent"].take();
    if !body.is_object()
        || response["isError"] == true
        || body["ok"] == false
        || body["success"] == false
        || body["type"] == "error"
    {
        return Err(failure(&body));
    }
    Ok(body)
}

struct Bound<'a, T> {
    plan: &'a Plan,
    transport: &'a mut T,
    task: String,
}

impl<T: Transport> Bound<'_, T> {
    async fn checked(&mut self, args: Value) -> Outcome<Value> {
        let reply = call(self.transport, "dcc_cua_task_call", args).await?;
        let context = &reply["task_context"];
        if !self.plan.verify_target(context) || context["task_id"] != self.task {
            return Err("binding_changed");
        }
        Ok(reply)
    }

    async fn read(&mut self, index: usize, counters: &mut Counters) -> Outcome<View> {
        counters.reads += 1;
        let mut reply=self.checked(json!({
            "method":"accessibility_snapshot","task_id":self.task,
            "params":{"scope":"all","max_nodes":self.plan.max_nodes,"max_depth":self.plan.max_depth},
            "compact_text":true,"control_names":self.plan.names(index)
        })).await?;
        let root = &reply["root"];
        if reply["type"] != "accessibility_snapshot"
            || root["projection"] != "control_names"
            || root["accessibility_available"] != true
            || root["degraded"] == true
            // A checked click requires Windows UIA. Older Hosts did not
            // report missing subtrees before filtering by control name.
            || root["truncated"] != false
            || root.get("diff").is_some()
            || root["full_node_count"]
                .as_u64()
                .is_none_or(|n| n == 0 || n >= self.plan.max_nodes as u64)
        {
            return Err("incomplete_observation");
        }
        let observed_url = reply
            .get("document_url")
            .and_then(Value::as_str)
            .or_else(|| root.get("document_url").and_then(Value::as_str))
            .filter(|url| !url.is_empty());
        verify_document_url(
            self.plan.target.document_url.as_deref(),
            self.plan.target.document_url_sha256.as_deref(),
            observed_url,
            root.get("document_url_sha256"),
        )?;
        let id = |key: &str| {
            reply[key]
                .as_str()
                .filter(|v| !v.is_empty())
                .map(str::to_owned)
                .ok_or("incomplete_observation")
        };
        let observation = id("observation_id")?;
        let state = id("accessibility_state_id")?;
        let Value::Array(elements) = reply["root"]["elements"].take() else {
            return Err("incomplete_observation");
        };
        if self.plan.anchor.locate(&elements)?.is_none() {
            return Err("anchor_missing");
        }
        Ok(View {
            observation,
            state,
            elements,
        })
    }

    async fn advance(
        &mut self,
        index: usize,
        step: &Click,
        view: View,
        counters: &mut Counters,
    ) -> Outcome<View> {
        let action = view.action(step)?;
        let when = Instant::now();
        counters.submitted += 1;
        let result = self
            .checked(json!({"method":"execute_action","task_id":self.task,"params":action}))
            .await?;
        if result["success"] != true
            || result["status"] == "pending"
            || result["completion_unknown"] == true
            || result["action_attempted"] == false
            || result["input_sent"] == "not_sent"
        {
            return Err("delivery_uncertain");
        }
        let dispatch_us = when.elapsed().as_micros();
        let until = Instant::now() + Duration::from_millis(step.wait_ms);
        let mut previous = view.observation;
        let mut probes = 0;
        loop {
            let read_start = Instant::now();
            let next = self.read(index + 1, counters).await?;
            if next.observation == previous {
                return Err("stale_observation");
            }
            if next.matches(&step.after)? {
                counters.confirmed += 1;
                counters
                    .steps
                    .push(json!({"step":index+1,"dispatch_us":dispatch_us,
                        "verified_us":when.elapsed().as_micros(),"additional_reads":probes}));
                return Ok(next);
            }
            // A failed receipt permits bounded passive reads only. Account
            // for slow UIA providers before scheduling another observation.
            let cost = read_start.elapsed();
            let delay = next_delay(
                probes,
                cost,
                until.saturating_duration_since(Instant::now()),
            )
            .ok_or("effect_unverified")?;
            previous = next.observation;
            probes += 1;
            tokio::time::sleep(delay).await;
            if Instant::now() >= until {
                return Err("effect_unverified");
            }
        }
    }
}

pub(super) fn next_delay(probes: usize, cost: Duration, remaining: Duration) -> Option<Duration> {
    if probes >= 12 {
        return None;
    }
    let floor = [15, 30, 60].get(probes).copied().unwrap_or(100);
    let pause = Duration::from_millis(floor).max(cost.min(Duration::from_millis(100)));
    (pause.saturating_add(cost) <= remaining).then_some(pause)
}

async fn execute(plan: &Plan, t: &mut impl Transport, counts: &mut Counters) -> Outcome<()> {
    let begin = Instant::now();
    let start = call(t, "start_task", plan.grant()).await?;
    if !plan.verify_target(&start) || start["status"] != "started" {
        return Err("invalid_start");
    }
    let task = start["task_id"]
        .as_str()
        .filter(|id| !id.is_empty())
        .ok_or("no_task")?
        .to_owned();
    eprintln!(
        "provider=dcc-cua runtime={} pid={} hwnd={}",
        plan.target.runtime, plan.target.process_id, plan.target.window_handle
    );
    let setup = call(t, "prepare_workspace", json!({"task_id":task})).await?;
    if setup["ok"] != true || setup["actions"].as_array().is_none_or(|a| !a.is_empty()) {
        return Err("workspace_changed");
    }
    counts.setup_us = begin.elapsed().as_micros();
    let mut session = Bound {
        plan,
        transport: t,
        task,
    };
    let first = Instant::now();
    let mut state = match session.read(0, counts).await {
        Err("missing_document") => session.read(0, counts).await?,
        other => other?,
    };
    counts.initial_read_us = first.elapsed().as_micros();
    for (index, step) in plan.steps.iter().enumerate() {
        counts.index = index;
        state = session.advance(index, step, state, counts).await?;
    }
    Ok(())
}

pub(super) async fn drive(plan: &Plan, t: &mut impl Transport) -> Value {
    let mut stats = Counters::default();
    let result = execute(plan, t, &mut stats).await;
    json!({
        "schema":"dcc-cua.checked-plan.v2","ok":result.is_ok(),"reason":result.err(),
        "failed_step":result.err().map(|_|stats.index+1),
        "steps_total":plan.len(),"steps_confirmed":stats.confirmed,"actions_requested":stats.submitted,
        "reads":stats.reads,"setup_us":stats.setup_us,"initial_read_us":stats.initial_read_us,
        "steps":stats.steps,"unconfirmed_action":stats.submitted>stats.confirmed,
        "model_calls_by_executor":0
    })
}
