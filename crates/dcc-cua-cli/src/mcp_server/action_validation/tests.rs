use rstest::rstest;
use serde_json::json;

use super::validate_execute_action_params;

#[rstest]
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
