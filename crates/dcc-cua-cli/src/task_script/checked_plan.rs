//! A model may select steps. The caller binds the exact target and scope.
//! Only the Host issues action evidence, which never leaves this interpreter.
use std::{
    collections::BTreeSet,
    time::{Duration, Instant},
};

use crate::semantic_memory::plans;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use super::MAX_SCRIPT_STEPS;
use crate::{cli_args::HostRouteConfig, mcp_server::ScriptServerSession};

mod execute;
#[cfg(test)]
mod tests;

#[cfg(windows)]
use crate::window_turn as turn;

const MAX_NAMES_PER_CHECK: usize = 6;
const MAX_NODES: u32 = 4096;
const MAX_WAIT_MS: u64 = 10_000;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Window {
    process_id: u32,
    window_handle: u64,
    application_label: String,
    runtime: String,
    #[serde(default)]
    document_url: Option<String>,
    #[serde(default)]
    document_url_sha256: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct Condition {
    name: String,
    role: String,
    #[serde(default)]
    automation_id: Option<String>,
    #[serde(default)]
    class_name: Option<String>,
    #[serde(default)]
    checked: Option<bool>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Click {
    control: Condition,
    before: Vec<Condition>,
    after: Vec<Condition>,
    #[serde(default)]
    wait_ms: u64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Plan {
    version: u32,
    target: Window,
    anchor: Condition,
    max_nodes: u32,
    max_depth: u32,
    steps: Vec<Click>,
    #[serde(default)]
    memory: Option<plans::Hint>,
}

fn valid_text(value: &str, max: usize) -> bool {
    !value.is_empty()
        && value.trim() == value
        && value.chars().count() <= max
        && !value.chars().any(char::is_control)
}

impl Condition {
    fn valid(&self) -> bool {
        valid_text(&self.name, 256)
            && valid_text(&self.role, 80)
            && self
                .automation_id
                .as_deref()
                .is_none_or(|id| valid_text(id, 256))
            && self
                .class_name
                .as_deref()
                .is_none_or(|name| valid_text(name, 256))
    }

    fn matches_role(&self, element: &Value) -> bool {
        if element["role"].as_str() == Some(self.role.as_str()) {
            return true;
        }
        // Some WinForms providers expose these native controls as Pane.
        // Match only a known class family, never any generic container.
        if element["role"] != "Pane" || element["backend"] != "windows_uia" {
            return false;
        }
        let class = element["class_name"].as_str().unwrap_or_default();
        match self.role.as_str() {
            "Button" => {
                class.starts_with("WindowsForms10.BUTTON.app.") && element["checked"].is_null()
            }
            "Text" => class.starts_with("WindowsForms10.STATIC.app."),
            _ => false,
        }
    }

    fn locate<'a>(&self, elements: &'a [Value]) -> Result<Option<&'a Value>, &'static str> {
        let mut matching = elements.iter().filter(|v| {
            v["name"].as_str() == Some(self.name.as_str())
                && self.matches_role(v)
                && self
                    .automation_id
                    .as_deref()
                    .is_none_or(|id| v["automation_id"].as_str() == Some(id))
                && self
                    .class_name
                    .as_deref()
                    .is_none_or(|class| v["class_name"].as_str() == Some(class))
        });
        let Some(item) = matching.next() else {
            return Ok(None);
        };
        if matching.next().is_some() {
            return Err("ambiguous_control");
        }
        if item["offscreen"] != false || item["is_password"] == true {
            return Err("unavailable_control");
        }
        Ok(self
            .checked
            .is_none_or(|b| item["checked"] == b)
            .then_some(item))
    }
}

fn validate_checks(conditions: &[Condition]) -> bool {
    let mut keys = BTreeSet::new();
    (1..=MAX_NAMES_PER_CHECK).contains(&conditions.len())
        && conditions
            .iter()
            .all(|c| c.valid() && keys.insert((&c.name, &c.role, &c.automation_id, &c.class_name)))
}

pub(super) fn parse(raw: &str) -> Result<Plan, String> {
    // Do not echo model or screen text in diagnostics.
    let plan: Plan = serde_json::from_str(raw).map_err(|e| {
        format!(
            "invalid control plan at line {} column {}",
            e.line(),
            e.column()
        )
    })?;
    let t = &plan.target;
    if plan.version != 2
        || plan.memory.as_ref().is_some_and(|entry| !entry.valid())
        || !(1..=MAX_SCRIPT_STEPS).contains(&plan.steps.len())
        || t.runtime != env!("CARGO_PKG_VERSION")
        || t.process_id == 0
        || t.window_handle == 0
        || !valid_text(
            &t.application_label,
            dcc_cua_host::MAX_APPLICATION_LABEL_CHARS,
        )
        || t.document_url
            .as_ref()
            .is_some_and(|s| !valid_text(s, 4096))
        || t.document_url_sha256.as_ref().is_some_and(|digest| {
            t.document_url.is_none()
                || digest.len() != 64
                || !digest
                    .bytes()
                    .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        })
        || !plan.anchor.valid()
        || !(1..=MAX_NODES).contains(&plan.max_nodes)
        || !(1..=64).contains(&plan.max_depth)
    {
        return Err("invalid runtime, window, anchor or control plan limits".into());
    }
    for (i, step) in plan.steps.iter().enumerate() {
        if !step.control.valid()
            || !matches!(
                step.control.role.as_str(),
                "Button" | "CheckBox" | "RadioButton" | "TabItem"
            )
            || !validate_checks(&step.before)
            || !validate_checks(&step.after)
            || step.before == step.after
            || step.wait_ms > MAX_WAIT_MS
        {
            return Err(format!("invalid control or transition at step {}", i + 1));
        }
    }
    Ok(plan)
}

impl Plan {
    fn fingerprint(&self) -> Result<String, serde_json::Error> {
        // Ignore volatile native handles. Include the static selectors and
        // expectations so an edited recipe never inherits an earlier match.
        let data = serde_json::to_vec(&(
            self.version,
            &self.target.runtime,
            &self.target.application_label,
            &self.target.document_url,
            &self.anchor,
            self.max_nodes,
            self.max_depth,
            &self.steps,
        ))?;
        let mut hash = Sha256::new_with_prefix(data);
        if let Some(identity) = &self.target.document_url_sha256 {
            hash.update(identity.as_bytes());
        }
        Ok(format!("{:x}", hash.finalize()))
    }

    pub(super) fn len(&self) -> usize {
        self.steps.len()
    }

    fn names(&self, index: usize) -> Vec<&str> {
        let mut names = BTreeSet::from([self.anchor.name.as_str()]);
        // One fresh tree supplies both the current postcondition and the
        // next decision. A late response must not become a cached click.
        if let Some(previous) = index.checked_sub(1).and_then(|i| self.steps.get(i)) {
            names.extend(previous.after.iter().map(|s| s.name.as_str()));
        }
        if let Some(current) = self.steps.get(index) {
            names.insert(current.control.name.as_str());
            names.extend(
                current
                    .before
                    .iter()
                    .chain(&current.after)
                    .map(|s| s.name.as_str()),
            );
        }
        names.into_iter().collect()
    }

    fn grant(&self) -> Value {
        json!({
            "application_label": self.target.application_label,
            "surface":"window","observation_mode":"semantic",
            "target_process_id":self.target.process_id,
            "target_window_handle":self.target.window_handle,
            "allowed_methods":["accessibility_snapshot","execute_action"],
            "allowed_actions":[{"action":"click","input_kind":"semantic","authorization_category":"task_grant","secret_input":false}]
        })
    }

    fn verify_target(&self, context: &Value) -> bool {
        context["provider"] == "dcc-cua"
            && context["runtime_version"] == self.target.runtime
            && context["target"]["process_id"] == self.target.process_id
            && context["target"]["window_handle"] == self.target.window_handle
    }
}

fn before_input_stop(plan: &Plan, reason: &str, elapsed: Duration) -> Value {
    json!({
        "schema":"dcc-cua.checked-plan.v2","ok":false,"reason":reason,
        "cleanup_complete":true,"reads":0,"steps_confirmed":0,"steps_total":plan.len(),
        "actions_requested":0,"unconfirmed_action":false,"queue_us":elapsed.as_micros(),
        "model_calls_by_executor":0
    })
}

pub(super) async fn run(
    plan: Plan,
    flags: &[String],
    directory: Option<std::path::PathBuf>,
    route: HostRouteConfig,
) -> Result<Value, Box<dyn std::error::Error>> {
    let start = Instant::now();
    #[cfg(windows)]
    let mut turn = match turn::WindowTurn::acquire(
        plan.target.process_id,
        plan.target.window_handle,
        15_000,
    ) {
        Ok(turn) => turn,
        Err(reason) => return Ok(before_input_stop(&plan, reason, start.elapsed())),
    };
    let queued = start.elapsed();
    let queue_us = queued.as_micros();
    let memory = if let Some(hint) = &plan.memory {
        let fingerprint = plan.fingerprint()?;
        let file = match plans::path(flags).and_then(|file| {
            hint.preflight(&file, &fingerprint)?;
            Ok(file)
        }) {
            Ok(file) => file,
            Err(reason) => return Ok(before_input_stop(&plan, reason, queued)),
        };
        Some((hint, file, fingerprint))
    } else {
        None
    };
    let mut session = ScriptServerSession::new(directory, route)?;
    session.checked_window(
        plan.target.process_id,
        plan.target.window_handle,
        plan.len(),
        queue_us as u64,
        {
            #[cfg(windows)]
            {
                turn.contended()
            }
            #[cfg(not(windows))]
            {
                false
            }
        },
    );
    let mut outcome = execute::drive(&plan, &mut session).await;
    session.checked_outcome(&outcome);
    let cleanup = session.shutdown().await;
    if !cleanup.is_empty() {
        outcome["ok"] = json!(false);
    }
    outcome["cleanup_complete"] = json!(cleanup.is_empty());
    #[cfg(windows)]
    if outcome["ok"] == true && outcome["unconfirmed_action"] == false && cleanup.is_empty() {
        turn.commit();
    }
    outcome["queue_us"] = json!(queue_us);
    if let Some((hint, file, proof)) = memory {
        // Diagnostics must not turn completed input into a retryable failure.
        let status = hint
            .finish(&file, &proof, &outcome)
            .unwrap_or_else(|reason| reason);
        outcome["memory"] = json!(status);
    }
    outcome["total_us"] = json!(start.elapsed().as_micros());
    Ok(outcome)
}
