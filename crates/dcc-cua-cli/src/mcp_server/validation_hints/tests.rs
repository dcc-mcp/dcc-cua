use rstest::rstest;

use super::*;

#[rstest]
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
        json!(["browser_snapshot", "browser_cdp"])
    );
    assert!(example["owned_browser_launch"].is_object());
    let input = serde_json::from_value::<super::super::PrepareTaskInput>(example).unwrap();
    super::super::start_contract::validate_task_start(&input, false).unwrap();
}

#[rstest]
fn browser_task_call_examples_use_the_request_envelope() {
    for method in ["browser_snapshot", "browser_navigate", "browser_cdp"] {
        let example =
            expected_example_for_tool("dcc_cua_task_call", &json!({"method": method})).unwrap();
        assert!(example.pointer("/params/request").is_some());
        super::super::validate_browser_task_method_params(method, &example["params"]).unwrap();
    }
}
