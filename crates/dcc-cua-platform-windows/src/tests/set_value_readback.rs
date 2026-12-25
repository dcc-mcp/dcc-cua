use rstest::rstest;
use serde_json::json;

use crate::snapshot::ElementFence;
use crate::windows::{
    BackgroundForegroundState, ForegroundRestoreOutcome, UiaWorker,
    completed_action_result_with_evidence, fence_requires_value_redaction,
    foreground_restore_required, redact_set_value_noop_result,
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
#[case::trailing_single_crlf("hello", "hello\r\n", true)]
#[case::trailing_single_lf("hello", "hello\n", true)]
#[case::trailing_double_crlf_is_not_one_newline("hello", "hello\r\n\r\n", false)]
#[case::trailing_double_lf_is_not_one_newline("hello", "hello\n\n", false)]
fn set_text_readback_strips_exactly_one_complete_newline(
    #[case] requested: &str,
    #[case] observed: &str,
    #[case] expected_ok: bool,
) {
    let _guard = policy_fixture_test_guard();
    let mut worker = UiaWorker::start().expect("start newline readback fixture worker");
    let response = evaluate_policy_fixture(
        &mut worker,
        json!({
            "operation": "evaluate_set_text_readback",
            "facts": {
                "requested_value": requested,
                "value_pattern_available": false,
                "value_pattern_value": null,
                "text_pattern_available": true,
                "text_pattern_value": observed,
                "redact_value": false,
            }
        }),
    )
    .expect("newline readback fixture response");
    assert_eq!(response["ok"], true);
    assert_eq!(
        response["result"]["ok"], expected_ok,
        "{}",
        response["result"]
    );
}

#[rstest]
fn set_text_readback_uses_ordinal_comparison_for_unicode() {
    // "e" + combining acute (U+0301) and precomposed "é" (U+00E9) are
    // canonically equivalent but not ordinal-equal. PowerShell's -ceq treats
    // them as equal, which would hide a genuine QML no-op.
    let requested = "cafe\u{301}";
    let observed = "caf\u{e9}";
    let _guard = policy_fixture_test_guard();
    let mut worker = UiaWorker::start().expect("start unicode readback fixture worker");
    let response = evaluate_policy_fixture(
        &mut worker,
        json!({
            "operation": "evaluate_set_text_readback",
            "facts": {
                "requested_value": requested,
                "value_pattern_available": true,
                "value_pattern_value": observed,
                "text_pattern_available": false,
                "text_pattern_value": null,
                "redact_value": false,
            }
        }),
    )
    .expect("unicode readback fixture response");
    assert_eq!(response["ok"], true);
    let result = &response["result"];
    assert_eq!(
        result["ok"], false,
        "canonically equivalent text must not match ordinally: {result}"
    );
    assert_eq!(result["error"], "set_value_noop");
    assert_eq!(result["observed_value"], observed);
}

#[rstest]
#[case::mismatch_then_unreadable(true, Some("old"), false, None, false, Some("old"))]
#[case::unreadable_then_match(false, None, true, Some("hello"), true, None)]
#[case::all_unreadable(false, None, false, None, true, None)]
#[case::mismatch_then_new_mismatch(true, Some("old"), true, Some("new"), false, Some("new"))]
fn set_text_readback_poll_preserves_last_readable_mismatch(
    #[case] first_available: bool,
    #[case] first_value: Option<&str>,
    #[case] second_available: bool,
    #[case] second_value: Option<&str>,
    #[case] expected_ok: bool,
    #[case] expected_observed: Option<&str>,
) {
    let _guard = policy_fixture_test_guard();
    let mut worker = UiaWorker::start().expect("start readback poll fixture worker");
    let samples = [
        json!({
            "requested_value": "hello",
            "value_pattern_available": first_available,
            "value_pattern_value": first_value,
            "text_pattern_available": false,
            "text_pattern_value": null,
            "redact_value": false,
            "readable": first_available,
        }),
        json!({
            "requested_value": "hello",
            "value_pattern_available": second_available,
            "value_pattern_value": second_value,
            "text_pattern_available": false,
            "text_pattern_value": null,
            "redact_value": false,
            "readable": second_available,
        }),
    ];
    let response = evaluate_policy_fixture(
        &mut worker,
        json!({
            "operation": "resolve_set_text_readback_poll",
            "samples": samples,
        }),
    )
    .expect("readback poll fixture response");
    assert_eq!(response["ok"], true);
    let result = &response["result"];
    assert_eq!(result["ok"], expected_ok, "{result}");
    match expected_observed {
        Some(value) => {
            assert_eq!(result["error"], "set_value_noop");
            assert_eq!(result["observed_value"], value);
        }
        None => assert!(result.get("error").is_none()),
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

#[rstest]
fn parallel_background_foreground_state_preserves_original_guard_across_overlap() {
    let mut state = BackgroundForegroundState::default();
    let guard = 66_084;
    let first_target = 524_642;

    assert_eq!(state.begin_with_live(guard, 1_000, 10_148), guard);
    // Second worker enters after the first target temporarily stole foreground.
    assert_eq!(state.begin_with_live(first_target, 10_148, 2_116), guard);
    // Adding the same PID twice must not duplicate it.
    assert_eq!(state.begin_with_live(first_target, 10_148, 2_116), guard);

    // First two completions defer restoration until the last worker exits.
    assert_eq!(state.end(), None);
    assert_eq!(state.end(), None);
    let (expected, controlled_pids) = state.end().expect("last worker owns restoration");
    assert_eq!(expected, guard);
    assert_eq!(controlled_pids, vec![10_148, 2_116]);

    // A later independent burst captures a new baseline.
    assert_eq!(state.begin_with_live(99_001, 4_000, 3_333), 99_001);
    assert_eq!(state.end(), Some((99_001, vec![3_333])));
}

#[rstest]
fn parallel_background_foreground_state_adopts_unrelated_user_window_on_join() {
    let mut state = BackgroundForegroundState::default();
    let guard = 66_084;
    let user_window = 77_777;

    assert_eq!(state.begin_with_live(guard, 1_000, 10_148), guard);
    // User switches to an unrelated window before the second lease joins.
    assert_eq!(
        state.begin_with_live(user_window, 9_999, 2_116),
        user_window
    );
    // Controlled PID taking foreground later must not overwrite the adopted user window.
    assert_eq!(state.begin_with_live(524_642, 2_116, 3_333), user_window);
    assert_eq!(state.end(), None);
    assert_eq!(state.end(), None);
    assert_eq!(state.end(), Some((user_window, vec![10_148, 2_116, 3_333])));
}

#[rstest]
fn deferred_foreground_restore_reports_deferred_without_claiming_success() {
    let result = completed_action_result_with_evidence(
        &json!({"ok": true, "message": "updated"}),
        "background",
        111,
        Some((111, ForegroundRestoreOutcome::Deferred)),
    )
    .expect("deferred restore should not fail action");

    assert_eq!(result["action_executed"], true);
    assert_eq!(result["foreground_restore_attempted"], false);
    assert_eq!(result["foreground_restore"]["requested"], true);
    assert_eq!(result["foreground_restore"]["deferred"], true);
    assert_eq!(result["foreground_restore"]["status"], "deferred");
    assert!(result["foreground_restore"].get("success").is_none());
}

#[cfg(windows)]
pub(super) fn completed_action_result(
    raw: &serde_json::Value,
    foreground_restore: Option<Result<(), crate::UiaError>>,
) -> Result<serde_json::Value, crate::UiaError> {
    let foreground =
        unsafe { windows_sys::Win32::UI::WindowsAndMessaging::GetForegroundWindow() } as usize;
    completed_action_result_with_evidence(
        raw,
        "background",
        foreground,
        foreground_restore.map(|result| {
            (
                foreground,
                ForegroundRestoreOutcome::Completed {
                    attempted: false,
                    result,
                },
            )
        }),
    )
}

#[rstest]
#[case(66_084, 66_084, 1, false)]
#[case(66_084, 524_642, 10_148, true)]
#[case(66_084, 786_770, 2_116, true)]
#[case(66_084, 0, 0, true)]
#[case(66_084, 999_999, 9_999, false)]
fn background_restore_matches_any_controlled_pid_in_overlapping_burst(
    #[case] expected: usize,
    #[case] current: usize,
    #[case] current_pid: u32,
    #[case] required: bool,
) {
    assert_eq!(
        foreground_restore_required(expected, current, current_pid, &[10_148, 2_116]),
        required
    );
}
