//! Deterministic declarative macro runner (`task-script`) over `TaskAuthorizationServer`.

use crate::cli_args::{
    HostRouteConfig, diagnostics_directory, flag_value, parse_host_route_config,
};
use crate::mcp_server::ScriptServerSession;
mod checked_plan;
use serde::Deserialize;
use serde_json::{Value, json};
use std::error::Error;
use std::fs;
use std::io::Read;
use std::time::Duration;

#[derive(Debug, thiserror::Error)]
#[error("task script failed after emitting its receipt")]
pub(crate) struct ReportedFailure;

const MAX_SCRIPT_BYTES: usize = 512 * 1024;
const MAX_SCRIPT_STEPS: usize = 64;
const MAX_STEP_SLEEP_MS: u64 = 30_000;
const MAX_RETRY_ATTEMPTS: usize = 5;
const MAX_RETRY_DELAY_MS: u64 = 5_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum DeliveryModeDefault {
    #[default]
    Auto,
    Background,
    Foreground,
}

impl DeliveryModeDefault {
    fn resolve(self, action: &serde_json::Map<String, Value>) -> &'static str {
        let raw = action.get("input_kind").and_then(Value::as_str) == Some("raw_input");
        let kind = action.get("action").and_then(Value::as_str);
        // Select a physical route only for a request that requires it. Pointer
        // input needs foreground delivery on every platform: the pixels_only
        // route rejects background clicks on Linux and macOS as well as Windows.
        // An explicit mode always wins, including a background-only request.
        let physical = matches!(
            kind,
            Some(
                "type"
                    | "type_chars"
                    | "keypress"
                    | "press"
                    | "press_key"
                    | "keyboard_shortcut"
                    | "hotkey"
                    | "key_sequence"
                    | "click"
                    | "double_click"
                    | "right_click"
                    | "toggle"
                    | "move"
                    | "drag"
            )
        );
        match self {
            Self::Auto if raw && physical => "foreground",
            Self::Auto | Self::Background => "background",
            Self::Foreground => "foreground",
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct RetryPolicy {
    pub(crate) max_attempts: usize,
    #[serde(default)]
    pub(crate) delay_ms: u64,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ScriptStep {
    #[serde(default)]
    pub(crate) id: Option<String>,
    /// Concise AutoHotkey-style operation sugar: `snapshot`, `activate`,
    /// `click`, `right_click`, `type` (expands to `dcc_cua_task_call`).
    #[serde(default)]
    pub(crate) op: Option<String>,
    #[serde(default)]
    pub(crate) tool: Option<String>,
    #[serde(default = "default_object")]
    pub(crate) arguments: Value,
    #[serde(default)]
    pub(crate) x: Option<f64>,
    #[serde(default)]
    pub(crate) y: Option<f64>,
    #[serde(default)]
    pub(crate) observation_width: Option<u32>,
    #[serde(default)]
    pub(crate) observation_height: Option<u32>,
    #[serde(default)]
    pub(crate) element_token: Option<String>,
    #[serde(default)]
    pub(crate) accessibility_state_id: Option<String>,
    #[serde(default)]
    pub(crate) text: Option<String>,
    #[serde(default)]
    pub(crate) delay_ms: Option<u64>,
    #[serde(default)]
    pub(crate) intent: Option<String>,
    #[serde(default)]
    pub(crate) delivery_mode: Option<String>,
    #[serde(default)]
    pub(crate) sleep_ms: Option<u64>,
    #[serde(default)]
    pub(crate) retry: Option<RetryPolicy>,
    #[serde(default)]
    pub(crate) expect_contains: Vec<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct TaskScript {
    pub(crate) version: u32,
    #[serde(default)]
    pub(crate) default_delivery_mode: DeliveryModeDefault,
    #[serde(default = "default_true")]
    pub(crate) stop_on_error: bool,
    pub(crate) steps: Vec<ScriptStep>,
}

fn default_object() -> Value {
    json!({})
}

fn default_true() -> bool {
    true
}

pub(crate) fn parse_task_script(raw: &str) -> Result<TaskScript, String> {
    if raw.len() > MAX_SCRIPT_BYTES {
        return Err(format!("task script exceeds {MAX_SCRIPT_BYTES} byte limit"));
    }
    let script: TaskScript =
        serde_json::from_str(raw).map_err(|error| format!("invalid task script: {error}"))?;
    if script.version != 1 {
        return Err(format!(
            "unsupported task script version: {}",
            script.version
        ));
    }
    if script.steps.is_empty() || script.steps.len() > MAX_SCRIPT_STEPS {
        return Err(format!(
            "task script must contain between 1 and {MAX_SCRIPT_STEPS} steps"
        ));
    }
    for (index, step) in script.steps.iter().enumerate() {
        let has_tool = step
            .tool
            .as_deref()
            .is_some_and(|name| !name.trim().is_empty());
        let has_op = step
            .op
            .as_deref()
            .is_some_and(|name| !name.trim().is_empty());
        if has_tool && has_op {
            return Err(format!("step {index} cannot specify both tool and op"));
        }
        if !has_tool && !has_op && step.sleep_ms.is_none() {
            return Err(format!(
                "step {index} must specify either tool, op, or sleep_ms"
            ));
        }
        if let Some(op) = step.op.as_deref()
            && !matches!(
                op,
                "snapshot" | "activate" | "click" | "right_click" | "type" | "set_text"
            )
        {
            return Err(format!(
                "step {index} has unsupported op `{op}` (expected snapshot, activate, click, right_click, type, or set_text)"
            ));
        }
        if step.op.as_deref() == Some("type") && step.element_token.is_some() {
            return Err(format!(
                "step {index} use set_text for an element, or omit the token for physical typing"
            ));
        }
        if step.op.as_deref() == Some("set_text")
            && (step
                .element_token
                .as_deref()
                .is_none_or(|s| s.trim().is_empty())
                || step.text.is_none()
                || step.delay_ms.is_some())
        {
            return Err(format!(
                "step {index} set_text needs an element token and text without a typing delay"
            ));
        }
        if let Some(sleep_ms) = step.sleep_ms
            && sleep_ms > MAX_STEP_SLEEP_MS
        {
            return Err(format!(
                "step {index} sleep_ms exceeds {MAX_STEP_SLEEP_MS} ms limit"
            ));
        }
        if let Some(retry) = &step.retry {
            if retry.max_attempts == 0 || retry.max_attempts > MAX_RETRY_ATTEMPTS {
                return Err(format!(
                    "step {index} retry.max_attempts must be 1..={MAX_RETRY_ATTEMPTS}"
                ));
            }
            if retry.delay_ms > MAX_RETRY_DELAY_MS {
                return Err(format!(
                    "step {index} retry.delay_ms exceeds {MAX_RETRY_DELAY_MS} ms limit"
                ));
            }
        }
        if !step.arguments.is_object() {
            return Err(format!("step {index} arguments must be a JSON object"));
        }
    }
    Ok(script)
}

pub(crate) fn expand_step_tool_and_arguments(step: &ScriptStep) -> (String, Value) {
    if let Some(op) = step.op.as_deref() {
        let params = match op {
            "snapshot" => json!({}),
            "activate" => json!({"operation": "activate"}),
            "click" | "right_click" => {
                let mut action = serde_json::Map::new();
                action.insert("action".into(), json!(op));
                if let Some(tok) = &step.element_token {
                    action.insert("input_kind".into(), json!("semantic"));
                    action.insert("element_token".into(), json!(tok));
                } else {
                    action.insert("input_kind".into(), json!("raw_input"));
                    if let Some(x) = step.x {
                        action.insert("x".into(), json!(x));
                    }
                    if let Some(y) = step.y {
                        action.insert("y".into(), json!(y));
                    }
                    if let Some(w) = step.observation_width {
                        action.insert("observation_width".into(), json!(w));
                    }
                    if let Some(h) = step.observation_height {
                        action.insert("observation_height".into(), json!(h));
                    }
                }
                action.insert(
                    "intent".into(),
                    json!(step.intent.as_deref().unwrap_or("navigate")),
                );
                if let Some(mode) = &step.delivery_mode {
                    action.insert("delivery_mode".into(), json!(mode));
                }
                let mut params = serde_json::Map::new();
                params.insert("observation_id".into(), json!("$last_observation"));
                if step.element_token.is_some() {
                    params.insert(
                        "accessibility_state_id".into(),
                        json!(
                            step.accessibility_state_id
                                .as_deref()
                                .unwrap_or("$last_accessibility_state")
                        ),
                    );
                }
                params.insert("action".into(), Value::Object(action));
                Value::Object(params)
            }
            "set_text" => {
                let mut action = json!({
                    "action":"set_text", "input_kind":"semantic",
                    "element_token":step.element_token, "text":step.text,
                    "intent":step.intent.as_deref().unwrap_or("ordinary_edit")
                });
                if let Some(mode) = &step.delivery_mode {
                    action["delivery_mode"] = json!(mode);
                }
                json!({
                    "observation_id":"$last_observation",
                    "accessibility_state_id":step.accessibility_state_id.as_deref().unwrap_or("$last_accessibility_state"),
                    "action":action
                })
            }
            "type" => {
                let mut action = serde_json::Map::new();
                action.insert("action".into(), json!("type_chars"));
                action.insert("type_chars_only".into(), json!(true));
                action.insert("input_kind".into(), json!("raw_input"));
                if let Some(mode) = &step.delivery_mode {
                    action.insert("delivery_mode".into(), json!(mode));
                }
                action.insert(
                    "intent".into(),
                    json!(step.intent.as_deref().unwrap_or("ordinary_edit")),
                );
                if let Some(text) = &step.text {
                    action.insert("text".into(), json!(text));
                }
                if let Some(delay) = step.delay_ms {
                    action.insert("delay_ms".into(), json!(delay));
                }
                let mut params = serde_json::Map::new();
                params.insert("observation_id".into(), json!("$last_observation"));
                params.insert("action".into(), Value::Object(action));
                Value::Object(params)
            }
            _ => unreachable!("validated op"),
        };
        let method = match op {
            "snapshot" => "snapshot",
            "activate" => "change_window_state",
            _ => "execute_action",
        };
        return (
            "dcc_cua_task_call".to_string(),
            json!({
                "task_id": "$task_id",
                "method": method,
                "params": params,
            }),
        );
    }
    (
        step.tool.clone().expect("validated tool step"),
        step.arguments.clone(),
    )
}

pub(crate) fn prepare_step_arguments(
    tool: &str,
    mut arguments: Value,
    task_id: Option<&str>,
    last_observation: Option<&str>,
    last_accessibility_state: Option<&str>,
    default_delivery_mode: DeliveryModeDefault,
) -> Value {
    substitute_placeholders(
        &mut arguments,
        task_id,
        last_observation,
        last_accessibility_state,
    );
    if tool == "dcc_cua_task_call"
        && arguments.get("method").and_then(Value::as_str) == Some("execute_action")
        && let Some(action) = arguments
            .get_mut("params")
            .and_then(|params| params.get_mut("action"))
            .and_then(Value::as_object_mut)
    {
        let mode = default_delivery_mode.resolve(action);
        action.entry("delivery_mode").or_insert_with(|| json!(mode));
    }
    arguments
}

fn retryable_probe(tool: &str, arguments: &Value) -> bool {
    tool == "dcc_cua_task_call"
        && arguments.pointer("/params/activate_before") != Some(&Value::Bool(true))
        && matches!(
            arguments["method"].as_str(),
            Some(
                "get_window_state"
                    | "snapshot"
                    | "accessibility_snapshot"
                    | "browser_snapshot"
                    | "get_session_state"
                    | "get_input_state"
                    | "session_health"
                    | "find"
                    | "wait_for"
            )
        )
}

fn substitute_placeholders(
    value: &mut Value,
    task_id: Option<&str>,
    last_observation: Option<&str>,
    last_accessibility_state: Option<&str>,
) {
    match value {
        Value::String(text) => {
            if text == "$task_id" {
                if let Some(id) = task_id {
                    *text = id.to_owned();
                }
            } else if text == "$last_observation" {
                if let Some(obs) = last_observation {
                    *text = obs.to_owned();
                }
            } else if text == "$last_accessibility_state"
                && let Some(state_id) = last_accessibility_state
            {
                *text = state_id.to_owned();
            }
        }
        Value::Array(items) => {
            for item in items {
                substitute_placeholders(item, task_id, last_observation, last_accessibility_state);
            }
        }
        Value::Object(map) => {
            for child in map.values_mut() {
                substitute_placeholders(child, task_id, last_observation, last_accessibility_state);
            }
        }
        _ => {}
    }
}

fn extract_task_and_observation(
    tool: &str,
    result: &Value,
    task_id: &mut Option<String>,
    last_observation: &mut Option<String>,
    last_accessibility_state: &mut Option<String>,
) {
    let structured = result.get("structuredContent").unwrap_or(result);
    if tool == "start_task"
        && let Some(id) = structured
            .get("task_id")
            .and_then(Value::as_str)
            .filter(|id| !id.is_empty())
    {
        *task_id = Some(id.to_owned());
    }
    for container in [
        Some(structured),
        structured.get("post_snapshot"),
        structured.get("snapshot"),
        structured.get("observation"),
    ]
    .into_iter()
    .flatten()
    {
        for key in ["observation_id", "snapshot_id"] {
            if let Some(obs) = container
                .get(key)
                .and_then(Value::as_str)
                .filter(|obs| !obs.is_empty())
            {
                *last_observation = Some(obs.to_owned());
                break;
            }
        }
        if let Some(state_id) = container
            .get("accessibility_state_id")
            .and_then(Value::as_str)
            .or_else(|| {
                container
                    .get("accessibility")
                    .and_then(|acc| acc.get("state_id"))
                    .and_then(Value::as_str)
            })
            .filter(|id| !id.is_empty())
        {
            *last_accessibility_state = Some(state_id.to_owned());
        }
    }
}

pub(crate) fn missing_expected_substrings(result: &Value, expected: &[String]) -> Vec<String> {
    if expected.is_empty() {
        return Vec::new();
    }
    let haystack = result.to_string();
    expected
        .iter()
        .filter(|needle| !haystack.contains(needle.as_str()))
        .cloned()
        .collect()
}

pub(crate) async fn execute(flags: &[String]) -> Result<(), Box<dyn Error>> {
    let route_config = parse_host_route_config(flags)?;
    let diagnostics_dir = diagnostics_directory(flags)?;
    let input = flag_value(flags, "--json-file");
    let inline = flag_value(flags, "--json");
    let raw = match (input, inline) {
        (Some(path), None) => {
            let mut source: Box<dyn Read> = if path == "-" {
                Box::new(std::io::stdin().lock())
            } else {
                let file = fs::File::open(&path)?;
                if !file.metadata()?.is_file() {
                    return Err("task script requires a regular file or stdin".into());
                }
                Box::new(file)
            };
            let mut text = String::new();
            (&mut source)
                .take(MAX_SCRIPT_BYTES as u64 + 1)
                .read_to_string(&mut text)?;
            text
        }
        (None, Some(json)) => json,
        _ => return Err("task-script requires exactly one --json or --json-file".into()),
    };
    if raw.len() > MAX_SCRIPT_BYTES {
        return Err("task script exceeds byte limit".into());
    }
    #[derive(Deserialize)]
    struct Header {
        version: u32,
    }
    let header: Header = serde_json::from_str(&raw).map_err(|_| "invalid task script header")?;
    let check_only = crate::cli_args::has_flag(flags, "--check");
    let outcome = if header.version == 2 {
        let plan = checked_plan::parse(&raw)?;
        if check_only {
            json!({"ok":true,"check_only":true,"version":2,"steps_total":plan.len()})
        } else {
            checked_plan::run(plan, flags, diagnostics_dir, route_config).await?
        }
    } else {
        let script = parse_task_script(&raw)?;
        if check_only {
            json!({"ok":true,"check_only":true,"version":1,"steps_total":script.steps.len()})
        } else {
            run_script(script, diagnostics_dir, route_config).await?
        }
    };
    stdoutln!("{}", serde_json::to_string_pretty(&outcome)?);
    if outcome["ok"] != true {
        return Err(ReportedFailure.into());
    }
    Ok(())
}

async fn run_script(
    script: TaskScript,
    diagnostics_dir: Option<std::path::PathBuf>,
    route_config: HostRouteConfig,
) -> Result<Value, Box<dyn Error>> {
    let mut session = ScriptServerSession::new(diagnostics_dir, route_config)?;
    let mut task_id: Option<String> = None;
    let mut last_observation: Option<String> = None;
    let mut last_accessibility_state: Option<String> = None;
    let mut results = Vec::with_capacity(script.steps.len());
    let mut all_ok = true;

    for (index, step) in script.steps.iter().enumerate() {
        let step_label = step
            .id
            .clone()
            .unwrap_or_else(|| format!("step-{}", index + 1));
        if let Some(sleep_ms) = step.sleep_ms
            && step.tool.is_none()
            && step.op.is_none()
        {
            tokio::time::sleep(Duration::from_millis(sleep_ms)).await;
            results.push(json!({
                "index": index,
                "id": step_label,
                "kind": "sleep",
                "sleep_ms": sleep_ms,
                "ok": true,
            }));
            continue;
        }
        let (tool_owned, raw_arguments) = expand_step_tool_and_arguments(step);
        let tool = tool_owned.as_str();
        // Missing readback or a transport error does not prove that a click
        // or edit failed. Only retry passive probes against the same session.
        let max_attempts = if retryable_probe(tool, &raw_arguments) {
            step.retry.as_ref().map_or(1, |retry| retry.max_attempts)
        } else {
            1
        };
        let delay_ms = step.retry.as_ref().map_or(0, |retry| retry.delay_ms);
        let mut last_outcome = json!({});
        let mut step_ok = false;

        for attempt in 1..=max_attempts {
            let prepared = prepare_step_arguments(
                tool,
                raw_arguments.clone(),
                task_id.as_deref(),
                last_observation.as_deref(),
                last_accessibility_state.as_deref(),
                script.default_delivery_mode,
            );
            match session.call_tool(tool, prepared).await {
                Ok(tool_result) => {
                    extract_task_and_observation(
                        tool,
                        &tool_result,
                        &mut task_id,
                        &mut last_observation,
                        &mut last_accessibility_state,
                    );
                    let is_tool_error = tool_result.get("isError") == Some(&json!(true));
                    let missing = missing_expected_substrings(&tool_result, &step.expect_contains);
                    step_ok = !is_tool_error && missing.is_empty();
                    last_outcome = json!({
                        "index": index,
                        "id": step_label,
                        "tool": tool,
                        "attempt": attempt,
                        "ok": step_ok,
                        "missing_expected": missing,
                        "result": tool_result.get("structuredContent").unwrap_or(&tool_result),
                    });
                }
                Err(error) => {
                    step_ok = false;
                    last_outcome = json!({
                        "index": index,
                        "id": step_label,
                        "tool": tool,
                        "attempt": attempt,
                        "ok": false,
                        "error": error,
                    });
                }
            }
            if step_ok {
                break;
            }
            if attempt < max_attempts && delay_ms > 0 {
                tokio::time::sleep(Duration::from_millis(delay_ms)).await;
            }
        }

        if step_ok
            && let Some(sleep_ms) = step.sleep_ms
            && sleep_ms > 0
        {
            tokio::time::sleep(Duration::from_millis(sleep_ms)).await;
        }

        results.push(last_outcome);
        if !step_ok {
            all_ok = false;
            if script.stop_on_error {
                break;
            }
        }
    }

    let cleanup_failures = session.shutdown().await;
    if !cleanup_failures.is_empty() {
        all_ok = false;
    }

    Ok(json!({
        "ok": all_ok,
        "task_id": task_id,
        "last_observation": last_observation,
        "steps_total": script.steps.len(),
        "steps_completed": results.len(),
        "cleanup_failures": cleanup_failures,
        "results": results,
    }))
}

#[cfg(test)]
mod tests;
