//! Actionable validation hints for MCP `start_task` and `dcc_cua_task_call` errors.

use serde_json::{Value, json};

pub(super) fn expected_example_for_tool(tool_name: &str, arguments: &Value) -> Option<Value> {
    if tool_name == "start_task" {
        if arguments.get("surface").and_then(Value::as_str) == Some("browser")
            || arguments.get("owned_browser_launch").is_some()
        {
            return Some(json!({
                "application_label": "ExampleBrowser",
                "owned_browser_launch": {
                    "browser": "chromium",
                    "profile": "isolated_new"
                },
                "surface": "browser",
                "observation_mode": "semantic",
                "allowed_methods": ["browser_snapshot", "browser_navigate"],
                "allowed_actions": [],
                "allowed_browser_origins": ["https://example.com"]
            }));
        }
        return Some(json!({
            "application_label": "ExampleApp",
            "target_process_id": 1234,
            "target_window_handle": 5678,
            "surface": "window",
            "observation_mode": "semantic",
            "allowed_methods": ["accessibility_snapshot", "find", "execute_action", "execute_batch"],
            "allowed_actions": [{
                "action": "click",
                "input_kind": "semantic",
                "secret_input": false,
                "authorization_category": "content_change",
                "browser_origin": null
            }]
        }));
    }
    if tool_name != "dcc_cua_task_call" {
        return None;
    }
    match arguments.get("method").and_then(Value::as_str)? {
        "find" => Some(json!({
            "task_id": "<task_id>",
            "method": "find",
            "params": {
                "query": {
                    "text": "Save",
                    "role": "Button",
                    "max_results": 10
                }
            }
        })),
        "execute_action" => Some(json!({
            "task_id": "<task_id>",
            "method": "execute_action",
            "params": {
                "observation_id": "<latest_observation_id>",
                "action": {
                    "action": "click",
                    "input_kind": "semantic",
                    "intent": "ordinary_edit",
                    "element_token": "<element_token>"
                }
            }
        })),
        "execute_batch" => Some(json!({
            "task_id": "<task_id>",
            "method": "execute_batch",
            "params": {
                "observation_id": "<latest_observation_id>",
                "actions": [
                    {
                        "action": "set_text",
                        "input_kind": "semantic",
                        "intent": "ordinary_edit",
                        "element_token": "<input_token>",
                        "text": "value"
                    },
                    {
                        "action": "click",
                        "input_kind": "semantic",
                        "intent": "ordinary_edit",
                        "element_token": "<save_token>"
                    }
                ],
                "settle_ms": 150,
                "post_snapshot": {"diff": true}
            }
        })),
        "browser_snapshot" => Some(json!({
            "task_id": "<task_id>",
            "method": "browser_snapshot",
            "params": {"request": {}}
        })),
        "browser_navigate" => Some(json!({
            "task_id": "<task_id>",
            "method": "browser_navigate",
            "params": {
                "request": {"url": "https://example.com"}
            }
        })),
        _ => None,
    }
}

pub(super) fn attach_validation_hint(payload: &mut Value, tool_name: &str, arguments: &Value) {
    if let Some(example) = expected_example_for_tool(tool_name, arguments) {
        payload["expected_example"] = example;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn browser_start_example_is_self_contained() {
        let example = expected_example_for_tool(
            "start_task",
            &json!({"surface": "browser", "owned_browser_launch": {}}),
        )
        .unwrap();

        assert_eq!(example["surface"], "browser");
        assert_eq!(
            example["allowed_browser_origins"],
            json!(["https://example.com"])
        );
        assert_eq!(
            example["allowed_methods"],
            json!(["browser_snapshot", "browser_navigate"])
        );
        assert!(example["owned_browser_launch"].is_object());
    }

    #[test]
    fn browser_task_call_examples_use_the_request_envelope() {
        for method in ["browser_snapshot", "browser_navigate"] {
            let example =
                expected_example_for_tool("dcc_cua_task_call", &json!({"method": method})).unwrap();
            assert!(example.pointer("/params/request").is_some());
        }
    }
}
