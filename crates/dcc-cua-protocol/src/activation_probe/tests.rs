use super::*;
use rstest::rstest;
use serde_json::json;

#[rstest]
#[case("target", "before_input_attachment")]
#[case("foreground", "before_input_attachment")]
#[case("target", "final_synchronization")]
fn closed_probe_diagnostic_roundtrips(#[case] role: &str, #[case] phase: &str) {
    let value = json!({"role":role,"phase":phase,"elapsed_micros":1001234,
        "timeout_ms":1000,"os_error":1460});
    let diagnostic: ActivationProbeDiagnostic = serde_json::from_value(value.clone()).unwrap();
    assert_eq!(serde_json::to_value(diagnostic).unwrap(), value);
}

#[rstest]
#[case("role", json!("PRIVATE_ROLE"))]
#[case("phase", json!("PRIVATE_PHASE"))]
#[case("elapsed_micros", json!(-1))]
#[case("timeout_ms", json!(4294967296u64))]
#[case("os_error", json!("PRIVATE_ERROR"))]
#[case("window_handle", json!(77))]
#[case("window_title", json!("PRIVATE_TITLE"))]
#[case("authorizes_input", json!(true))]
fn rejects_open_or_malformed_diagnostics(#[case] field: &str, #[case] invalid: serde_json::Value) {
    let mut value = json!({"role":"target","phase":"final_synchronization",
        "elapsed_micros":1000,"timeout_ms":1000,"os_error":0});
    value[field] = invalid;
    assert!(serde_json::from_value::<ActivationProbeDiagnostic>(value).is_err());
}
