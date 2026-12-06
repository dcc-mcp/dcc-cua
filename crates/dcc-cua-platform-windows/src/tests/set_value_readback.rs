use rstest::rstest;
use serde_json::json;

use crate::snapshot::ElementFence;
use crate::windows::{
    UiaWorker, completed_action_result_with_evidence, fence_requires_value_redaction,
    redact_set_value_noop_result,
};

use super::{evaluate_policy_fixture, policy_fixture_test_guard};

#[rstest]
#[case::value_pattern_matches("hello", true, Some("hello"), false, None, false, true)]
#[case::empty_clear_matches("", true, Some(""), false, None, false, true)]
#[case::qml_silent_noop("hello", true, Some(""), false, None, false, false)]
#[case::partial_value_mismatch("hello", true, Some("old"), false, None, false, false)]
#[case::case_mismatch("Hello", true, Some("hello"), false, None, false, false)]
#[case::text_pattern_exact_fallback("hello", true, Some(""), true, Some("hello"), false, true)]
#[case::text_pattern_trailing_crlf_fallback(
    "hello",
    false,
    None,
    true,
    Some("hello\r\n"),
    false,
    true
)]
#[case::text_pattern_trailing_cr_fallback("hello", false, None, true, Some("hello\r"), false, true)]
#[case::text_pattern_double_newline_mismatch(
    "hello",
    false,
    None,
    true,
    Some("hello\r\n\r\n"),
    false,
    false
)]
#[case::text_pattern_only_mismatch("hello", false, None, true, Some(""), false, false)]
#[case::unreadable_readback_keeps_ok("hello", false, None, false, None, false, true)]
fn set_text_readback_policy_classifies_match_and_qml_noop(
    #[case] requested: &str,
    #[case] value_pattern_available: bool,
    #[case] value_pattern_value: Option<&str>,
    #[case] text_pattern_available: bool,
    #[case] text_pattern_value: Option<&str>,
    #[case] redact_value: bool,
    #[case] expected_ok: bool,
) {
    let _guard = policy_fixture_test_guard();
    let mut worker = UiaWorker::start().expect("start set_text readback fixture worker");
    let response = evaluate_policy_fixture(
        &mut worker,
        json!({
            "operation": "evaluate_set_text_readback",
            "facts": {
                "requested_value": requested,
                "value_pattern_available": value_pattern_available,
                "value_pattern_value": value_pattern_value,
                "text_pattern_available": text_pattern_available,
                "text_pattern_value": text_pattern_value,
                "redact_value": redact_value,
            }
        }),
    )
    .expect("readback fixture response");
    assert_eq!(response["ok"], true);
    let result = &response["result"];
    assert_eq!(result["ok"], expected_ok, "{result}");
    if expected_ok {
        assert_eq!(result["message"], "set text");
        assert!(result.get("error").is_none());
        assert!(result.get("suggested_fallback").is_none());
    } else {
        assert_eq!(result["error"], "set_value_noop");
        assert_eq!(result["requested_value"], requested);
        let expected_observed = value_pattern_value.or(text_pattern_value).unwrap_or("");
        assert_eq!(result["observed_value"], expected_observed);
        assert_eq!(result["suggested_fallback"], "type --focused");
    }
}

#[rstest]
fn set_text_readback_policy_redacts_password_and_secret_values() {
    let _guard = policy_fixture_test_guard();
    let mut worker = UiaWorker::start().expect("start set_text redaction fixture worker");
    let response = evaluate_policy_fixture(
        &mut worker,
        json!({
            "operation": "evaluate_set_text_readback",
            "facts": {
                "requested_value": "super-secret-pass",
                "value_pattern_available": true,
                "value_pattern_value": "existing-secret-val",
                "text_pattern_available": false,
                "text_pattern_value": null,
                "redact_value": true,
            }
        }),
    )
    .expect("redacted readback fixture response");
    let result = &response["result"];
    assert_eq!(result["ok"], false);
    assert_eq!(result["error"], "set_value_noop");
    assert_eq!(result["requested_value"], "[REDACTED]");
    assert_eq!(result["observed_value"], "[REDACTED]");
    assert_eq!(result["suggested_fallback"], "type --focused");
    let serialized = result.to_string();
    assert!(!serialized.contains("super-secret-pass"));
    assert!(!serialized.contains("existing-secret-val"));
}

#[rstest]
fn completed_action_result_preserves_normal_ok_and_structures_set_value_noop() {
    let ok_result = completed_action_result_with_evidence(
        &json!({
            "ok": true,
            "message": "set text",
            "control": {
                "name": "Search",
                "value": "hello",
                "is_password": false,
                "policy_category": "ordinary",
            }
        }),
        "background",
        0,
        None,
    )
    .expect("normal ok result");
    assert_eq!(ok_result["success"], true);
    assert_eq!(ok_result["message"], "set text");
    assert!(ok_result.get("error").is_none());
    assert!(ok_result.get("suggested_fallback").is_none());

    let noop_result = completed_action_result_with_evidence(
        &json!({
            "ok": false,
            "error": "set_value_noop",
            "message": "ValuePattern.SetValue succeeded but the control value did not match the requested text",
            "requested_value": "hello",
            "observed_value": "",
            "suggested_fallback": "type --focused",
            "control": {
                "name": "Search",
                "value": "",
                "is_password": false,
                "policy_category": "ordinary",
            }
        }),
        "background",
        0,
        None,
    )
    .expect("structured set_value_noop result");
    assert_eq!(noop_result["success"], false);
    assert_eq!(noop_result["error"], "set_value_noop");
    assert_eq!(noop_result["action_executed"], true);
    assert_eq!(noop_result["requested_value"], "hello");
    assert_eq!(noop_result["observed_value"], "");
    assert_eq!(noop_result["suggested_fallback"], "type --focused");
}

#[rstest]
#[case::is_password(true, "ordinary")]
#[case::credential_category(false, "credential")]
fn completed_action_result_enforces_redaction_on_sensitive_controls(
    #[case] is_password: bool,
    #[case] policy_category: &str,
) {
    let mut result = completed_action_result_with_evidence(
        &json!({
            "ok": false,
            "error": "set_value_noop",
            "message": "ValuePattern.SetValue succeeded but the control value did not match the requested text",
            "requested_value": "leaked-req",
            "observed_value": "leaked-obs",
            "suggested_fallback": "type --focused",
            "control": {
                "name": "Password",
                "value": "leaked-ctrl",
                "is_password": is_password,
                "policy_category": policy_category,
            }
        }),
        "background",
        0,
        None,
    )
    .expect("redacted set_value_noop result");
    assert_eq!(result["requested_value"], "[REDACTED]");
    assert_eq!(result["observed_value"], "[REDACTED]");
    assert_eq!(result["control"]["value"], serde_json::Value::Null);
    let serialized = result.to_string();
    assert!(!serialized.contains("leaked-req"));
    assert!(!serialized.contains("leaked-obs"));
    assert!(!serialized.contains("leaked-ctrl"));

    let fence = ElementFence {
        control_id: "uia:1".into(),
        identity: "1".into(),
        is_password,
        name: "Password".into(),
        automation_id: "pwd".into(),
        class_name: "Edit".into(),
        policy_tier: "action_confirmation".into(),
        policy_category: policy_category.into(),
        process_id: 42,
        native_window_handle: 77,
    };
    assert!(fence_requires_value_redaction(&fence));
    result["requested_value"] = json!("leaked-again");
    redact_set_value_noop_result(&mut result);
    assert_eq!(result["requested_value"], "[REDACTED]");
    assert_eq!(result["observed_value"], "[REDACTED]");
}
