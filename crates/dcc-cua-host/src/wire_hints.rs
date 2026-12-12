//! Concise payload hints attached to `invalid_request` wire errors.

use serde_json::{Value, json};

/// Return a compact example payload for common Host methods when request parsing fails.
pub(super) fn expected_example_for_method(method: Option<&str>) -> Option<Value> {
    match method? {
        "find" => Some(json!({
            "method": "find",
            "params": {
                "session_id": "<session_id>",
                "task_grant_id": "<task_grant_id>",
                "window_capability": "<window_capability>",
                "query": {
                    "text": "Save",
                    "role": "Button",
                    "max_results": 10
                }
            }
        })),
        "execute_action" => Some(json!({
            "method": "execute_action",
            "params": {
                "session_id": "<session_id>",
                "task_grant_id": "<task_grant_id>",
                "window_capability": "<window_capability>",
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
            "method": "execute_batch",
            "params": {
                "session_id": "<session_id>",
                "task_grant_id": "<task_grant_id>",
                "window_capability": "<window_capability>",
                "observation_id": "<latest_observation_id>",
                "actions": [
                    {
                        "action": "set_text",
                        "input_kind": "semantic",
                        "intent": "ordinary_edit",
                        "element_token": "<element_token>",
                        "text": "value"
                    },
                    {
                        "action": "click",
                        "input_kind": "semantic",
                        "intent": "ordinary_edit",
                        "element_token": "<submit_token>"
                    }
                ],
                "settle_ms": 150,
                "post_snapshot": {
                    "diff": true
                }
            }
        })),
        _ => None,
    }
}
