//! Validate action and batch payloads before they reach the task host.

use dcc_cua_host::TrustedTaskActionScope;
use serde_json::Value;

fn validate_action_object(
    action: &serde_json::Map<String, Value>,
    prefix: &str,
) -> Result<(), String> {
    if action
        .get("action")
        .and_then(Value::as_str)
        .is_none_or(|value| !TrustedTaskActionScope::NATIVE_ACTIONS.contains(&value))
    {
        return Err(format!(
            "{prefix}.action must be one of: {}",
            TrustedTaskActionScope::NATIVE_ACTIONS.join(", ")
        ));
    }
    if !matches!(
        action.get("input_kind").and_then(Value::as_str),
        Some("semantic" | "raw_input")
    ) {
        return Err(format!("{prefix}.input_kind must be semantic or raw_input"));
    }
    if action
        .get("intent")
        .and_then(Value::as_str)
        .is_none_or(str::is_empty)
    {
        return Err(format!("{prefix}.intent is required"));
    }
    Ok(())
}

fn validate_optional_accessibility_state_id(
    object: &serde_json::Map<String, Value>,
    method: &str,
) -> Result<(), String> {
    if let Some(value) = object.get("accessibility_state_id")
        && !value.is_null()
        && value.as_str().is_none_or(str::is_empty)
    {
        return Err(format!(
            "{method}.accessibility_state_id must be a non-empty string when provided"
        ));
    }
    Ok(())
}

pub(super) fn validate_execute_action_params(params: &Value) -> Result<(), String> {
    let object = params
        .as_object()
        .ok_or_else(|| "execute_action params must be an object".to_owned())?;
    if object
        .get("observation_id")
        .and_then(Value::as_str)
        .is_none_or(str::is_empty)
    {
        return Err("execute_action requires the latest observation_id".into());
    }
    let action = object
        .get("action")
        .and_then(Value::as_object)
        .ok_or_else(|| {
            "execute_action requires params.action with action, input_kind, and intent".to_owned()
        })?;
    validate_action_object(action, "execute_action.action")?;
    if action.get("input_kind").and_then(Value::as_str) == Some("semantic") {
        validate_optional_accessibility_state_id(object, "execute_action")?;
    }
    Ok(())
}

pub(super) fn validate_execute_batch_params(params: &Value) -> Result<(), String> {
    let object = params
        .as_object()
        .ok_or_else(|| "execute_batch params must be an object".to_owned())?;
    if object
        .get("observation_id")
        .and_then(Value::as_str)
        .is_none_or(str::is_empty)
    {
        return Err("execute_batch requires the latest observation_id".into());
    }
    let actions = object
        .get("actions")
        .and_then(Value::as_array)
        .ok_or_else(|| "execute_batch requires params.actions array".to_owned())?;
    let max_steps = dcc_cua_protocol::action_chunk::MAX_ACTION_SEQUENCE_STEPS;
    if actions.is_empty() || actions.len() > max_steps {
        return Err(format!("execute_batch requires 1..={max_steps} actions"));
    }
    let mut has_semantic = false;
    for (index, item) in actions.iter().enumerate() {
        let action = item
            .as_object()
            .ok_or_else(|| format!("execute_batch.actions[{index}] must be an action object"))?;
        validate_action_object(action, &format!("execute_batch.actions[{index}]"))?;
        if action.get("input_kind").and_then(Value::as_str) == Some("semantic") {
            has_semantic = true;
        }
    }
    if has_semantic {
        validate_optional_accessibility_state_id(object, "execute_batch")?;
    }
    if let Some(settle_ms) = object.get("settle_ms")
        && settle_ms.as_u64().is_none_or(|ms| ms > 2_000)
    {
        return Err("execute_batch.settle_ms must be an integer between 0 and 2000".into());
    }
    if let Some(post_snapshot) = object.get("post_snapshot") {
        let ps = post_snapshot
            .as_object()
            .ok_or_else(|| "execute_batch.post_snapshot must be an object".to_owned())?;
        let allowed = [
            "mode",
            "scope",
            "diff",
            "disable_diff",
            "max_nodes",
            "max_depth",
        ];
        if !ps.keys().all(|key| allowed.contains(&key.as_str())) {
            return Err("execute_batch.post_snapshot contains unsupported fields".into());
        }
        let mode = ps.get("mode").and_then(Value::as_str);
        if ps.get("mode").is_some()
            && !mode.is_some_and(|value| matches!(value, "auto" | "semantic" | "full"))
        {
            return Err("execute_batch.post_snapshot.mode must be auto, semantic, or full".into());
        }
        let scope = ps.get("scope").and_then(Value::as_str);
        if ps.get("scope").is_some()
            && !scope.is_some_and(|value| matches!(value, "all" | "document" | "chrome"))
        {
            return Err(
                "execute_batch.post_snapshot.scope must be all, document, or chrome".into(),
            );
        }
        for key in ["diff", "disable_diff"] {
            if ps.get(key).is_some_and(|value| !value.is_boolean()) {
                return Err(format!("execute_batch.post_snapshot.{key} must be boolean"));
            }
        }
        if mode == Some("full")
            && (scope.is_some_and(|value| value != "all")
                || ps.get("diff").and_then(Value::as_bool) == Some(true)
                || ps.get("disable_diff").and_then(Value::as_bool) == Some(true))
        {
            return Err(
                "execute_batch.post_snapshot.mode=full does not support document/chrome scope or incremental diff options"
                    .into(),
            );
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn invalid_action_scope_lists_supported_values() {
        let error = validate_execute_action_params(&json!({
            "observation_id": "obs-1",
            "action": {
                "action": "unsupported",
                "input_kind": "semantic",
                "intent": "inspect"
            }
        }))
        .unwrap_err();

        assert!(error.contains("one of:"));
        assert!(error.contains("click"));
    }
}
