use rstest::rstest;
use serde_json::json;

use super::{
    DeliveryModeDefault, missing_expected_substrings, parse_task_script, prepare_step_arguments,
};

#[rstest]
fn parse_task_script_validates_bounds_and_unknown_fields() {
    let valid = json!({
        "version": 1,
        "steps": [
            {"tool": "dcc_cua_metrics", "arguments": {}},
            {"sleep_ms": 200}
        ]
    });
    assert!(parse_task_script(&valid.to_string()).is_ok());

    let bad_version = json!({"version": 2, "steps": [{"tool": "dcc_cua_metrics"}]});
    assert!(parse_task_script(&bad_version.to_string()).is_err());

    let unknown_field =
        json!({"version": 1, "extra": true, "steps": [{"tool": "dcc_cua_metrics"}]});
    assert!(parse_task_script(&unknown_field.to_string()).is_err());

    let empty_steps = json!({"version": 1, "steps": []});
    assert!(parse_task_script(&empty_steps.to_string()).is_err());

    let excessive_sleep = json!({"version": 1, "steps": [{"sleep_ms": 30_001}]});
    assert!(parse_task_script(&excessive_sleep.to_string()).is_err());
}

#[rstest]
fn prepare_step_arguments_substitutes_variables_and_defaults_background_delivery() {
    let prepared = prepare_step_arguments(
        "dcc_cua_task_call",
        json!({
            "task_id": "$task_id",
            "method": "execute_action",
            "params": {
                "observation_id": "$last_observation",
                "action": { "action": "click", "control_id": "ok" }
            }
        }),
        Some("task-42"),
        Some("obs-7"),
        DeliveryModeDefault::Background,
    );
    assert_eq!(prepared["task_id"], "task-42");
    assert_eq!(prepared["params"]["observation_id"], "obs-7");
    assert_eq!(prepared["params"]["action"]["delivery_mode"], "background");

    let explicit_foreground = prepare_step_arguments(
        "dcc_cua_task_call",
        json!({
            "task_id": "$task_id",
            "method": "execute_action",
            "params": {
                "observation_id": "$last_observation",
                "action": { "action": "click", "delivery_mode": "foreground" }
            }
        }),
        Some("task-42"),
        Some("obs-7"),
        DeliveryModeDefault::Background,
    );
    assert_eq!(
        explicit_foreground["params"]["action"]["delivery_mode"],
        "foreground"
    );
}

#[rstest]
fn missing_expected_substrings_checks_result_text() {
    let payload = json!({"structuredContent": {"ok": true, "status": "completed"}});
    assert!(missing_expected_substrings(&payload, &["completed".into()]).is_empty());
    assert_eq!(
        missing_expected_substrings(&payload, &["completed".into(), "missing".into()]),
        vec!["missing".to_owned()]
    );
}
