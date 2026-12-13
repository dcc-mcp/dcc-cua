use rstest::rstest;
use serde_json::json;

use super::{
    DeliveryModeDefault, expand_step_tool_and_arguments, missing_expected_substrings,
    parse_task_script, prepare_step_arguments,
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
                "accessibility_state_id": "$last_accessibility_state",
                "action": { "action": "click", "control_id": "ok" }
            }
        }),
        Some("task-42"),
        Some("obs-7"),
        Some("acc-9"),
        DeliveryModeDefault::Background,
    );
    assert_eq!(prepared["task_id"], "task-42");
    assert_eq!(prepared["params"]["observation_id"], "obs-7");
    assert_eq!(prepared["params"]["accessibility_state_id"], "acc-9");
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
        Some("acc-9"),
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

#[rstest]
fn parse_task_script_accepts_op_steps_and_rejects_invalid_combinations() {
    let valid = json!({
        "version": 1,
        "steps": [
            {"op": "snapshot"},
            {"op": "activate"},
            {"op": "click", "x": 10, "y": 20},
            {"op": "right_click", "x": 10, "y": 20},
            {"op": "type", "text": "hello", "delay_ms": 20},
            {"sleep_ms": 100}
        ]
    });
    let script = parse_task_script(&valid.to_string()).expect("op steps are valid");
    assert_eq!(script.steps.len(), 6);

    let both = json!({
        "version": 1,
        "steps": [{"op": "click", "tool": "dcc_cua_metrics"}]
    });
    assert!(parse_task_script(&both.to_string()).is_err());

    let unsupported = json!({"version": 1, "steps": [{"op": "teleport"}]});
    assert!(parse_task_script(&unsupported.to_string()).is_err());

    let empty = json!({"version": 1, "steps": [{}]});
    assert!(parse_task_script(&empty.to_string()).is_err());
}

#[rstest]
fn op_sugar_expands_to_task_call_with_correct_method_and_action() {
    let cases = [
        (json!({"op": "snapshot"}), "snapshot"),
        (json!({"op": "activate"}), "change_window_state"),
        (json!({"op": "click", "x": 1.0, "y": 2.0}), "execute_action"),
        (
            json!({"op": "right_click", "x": 3.0, "y": 4.0}),
            "execute_action",
        ),
        (json!({"op": "type", "text": "hi"}), "execute_action"),
    ];
    for (step_json, expected_method) in cases {
        let step: super::ScriptStep = serde_json::from_value(step_json).unwrap();
        let (tool, arguments) = expand_step_tool_and_arguments(&step);
        assert_eq!(tool, "dcc_cua_task_call");
        assert_eq!(arguments["task_id"], "$task_id");
        assert_eq!(arguments["method"], expected_method);
    }
}

#[rstest]
fn op_click_uses_raw_coordinates_or_semantic_element_token() {
    let step: super::ScriptStep = serde_json::from_value(json!({
        "op": "click", "x": 12.0, "y": 34.0,
        "observation_width": 800, "observation_height": 600,
        "intent": "ordinary_edit", "delivery_mode": "foreground"
    }))
    .unwrap();
    let (_, arguments) = expand_step_tool_and_arguments(&step);
    let action = &arguments["params"]["action"];
    assert_eq!(action["action"], "click");
    assert_eq!(action["input_kind"], "raw_input");
    assert_eq!(action["x"], 12.0);
    assert_eq!(action["y"], 34.0);
    assert_eq!(action["observation_width"], 800);
    assert_eq!(action["observation_height"], 600);
    assert_eq!(action["intent"], "ordinary_edit");
    assert_eq!(action["delivery_mode"], "foreground");
    assert_eq!(arguments["params"]["observation_id"], "$last_observation");

    let semantic: super::ScriptStep = serde_json::from_value(json!({
        "op": "right_click", "element_token": "tok-7"
    }))
    .unwrap();
    let (_, arguments) = expand_step_tool_and_arguments(&semantic);
    let action = &arguments["params"]["action"];
    assert_eq!(action["action"], "right_click");
    assert_eq!(action["input_kind"], "semantic");
    assert_eq!(action["element_token"], "tok-7");
    assert_eq!(
        arguments["params"]["accessibility_state_id"],
        "$last_accessibility_state"
    );
    assert!(action.get("x").is_none());

    let explicit_state: super::ScriptStep = serde_json::from_value(json!({
        "op": "click",
        "element_token": "tok-8",
        "accessibility_state_id": "acc-explicit-1"
    }))
    .unwrap();
    let (_, arguments) = expand_step_tool_and_arguments(&explicit_state);
    assert_eq!(
        arguments["params"]["accessibility_state_id"],
        "acc-explicit-1"
    );
    assert!(arguments["params"].get("observation_id").is_some());
}

#[rstest]
fn physical_typing_is_selected_only_when_background_is_not_required() {
    let step: super::ScriptStep = serde_json::from_value(json!({
        "op": "type", "text": "Hello\nWorld", "delay_ms": 25
    }))
    .unwrap();
    let (tool, arguments) = expand_step_tool_and_arguments(&step);
    assert_eq!(tool, "dcc_cua_task_call");
    assert_eq!(arguments["method"], "execute_action");
    let background = prepare_step_arguments(
        &tool,
        arguments.clone(),
        None,
        None,
        None,
        DeliveryModeDefault::Background,
    );
    assert_eq!(
        background["params"]["action"]["delivery_mode"],
        "background"
    );
    let arguments = prepare_step_arguments(
        &tool,
        arguments,
        None,
        None,
        None,
        DeliveryModeDefault::default(),
    );
    let action = &arguments["params"]["action"];
    assert_eq!(action["action"], "type_chars");
    assert_eq!(action["type_chars_only"], true);
    assert_eq!(action["text"], "Hello\nWorld");
    assert_eq!(action["delay_ms"], 25);
    assert_eq!(action["input_kind"], "raw_input");
    assert_eq!(action["delivery_mode"], "foreground");
    assert_eq!(action["intent"], "ordinary_edit");
}

#[rstest]
fn semantic_setter_prefers_background_and_keeps_observation_fences() {
    let raw =
        json!({"version":1,"steps":[{"op":"set_text","element_token":"field","text":"demo"}]});
    let script = parse_task_script(&raw.to_string()).unwrap();
    let (tool, args) = expand_step_tool_and_arguments(&script.steps[0]);
    let prepared = prepare_step_arguments(
        &tool,
        args,
        Some("t"),
        Some("o"),
        Some("a"),
        script.default_delivery_mode,
    );
    let params = &prepared["params"];
    assert_eq!(params["action"]["delivery_mode"], "background");
    assert_eq!(params["action"]["input_kind"], "semantic");
    assert_eq!(params["action"]["action"], "set_text");
    assert_eq!(params["action"]["element_token"], "field");
    assert_eq!(params["observation_id"], "o");
    assert_eq!(params["accessibility_state_id"], "a");
    assert!(!super::retryable_probe(&tool, &prepared));
    let raw = json!({"version":1,"steps":[{"op":"set_text","text":"demo"}]});
    assert!(parse_task_script(&raw.to_string()).is_err());
}

#[rstest]
fn retry_requires_a_passive_probe() {
    let probe = |method: &str, activate: bool| {
        super::retryable_probe(
            "dcc_cua_task_call",
            &json!({"method":method,"params":{"activate_before":activate}}),
        )
    };
    assert!(probe("snapshot", false));
    assert!(!probe("snapshot", true));
    assert!(!probe("browser_click", false));
    assert!(!probe("execute_action", false));
}

#[rstest]
#[case("semantic", "click", "background")]
#[case("semantic", "set_value", "background")]
#[case("raw_input", "scroll", "background")]
#[case("raw_input", "keypress", "foreground")]
#[case("raw_input", "keyboard_shortcut", "foreground")]
#[case("raw_input", "click", "foreground")]
#[case("raw_input", "double_click", "foreground")]
#[case("raw_input", "right_click", "foreground")]
#[case("raw_input", "toggle", "foreground")]
#[case("raw_input", "move", "foreground")]
#[case("raw_input", "drag", "foreground")]
fn auto_selects_background_unless_the_requested_action_needs_focus(
    #[case] kind: &str,
    #[case] action: &str,
    #[case] expected: &str,
) {
    let args =
        json!({"method":"execute_action","params":{"action":{"action":action,"input_kind":kind}}});
    let prepared = prepare_step_arguments(
        "dcc_cua_task_call",
        args,
        None,
        None,
        None,
        DeliveryModeDefault::default(),
    );
    assert_eq!(prepared["params"]["action"]["delivery_mode"], expected);
}

#[rstest]
fn explicit_background_mode_overrides_the_physical_pointer_route() {
    let args = json!({"method":"execute_action","params":{"action":{
        "action":"click","input_kind":"raw_input","delivery_mode":"background"
    }}});
    let prepared = prepare_step_arguments(
        "dcc_cua_task_call",
        args,
        None,
        None,
        None,
        DeliveryModeDefault::default(),
    );
    assert_eq!(prepared["params"]["action"]["delivery_mode"], "background");
}

#[rstest]
fn physical_typing_rejects_a_semantic_token_instead_of_ignoring_it() {
    let script =
        json!({"version":1,"steps":[{"op":"type","text":"example","element_token":"field"}]});
    assert!(parse_task_script(&script.to_string()).is_err());
}
