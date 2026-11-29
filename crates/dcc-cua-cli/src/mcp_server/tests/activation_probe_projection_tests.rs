use super::*;
use rstest::rstest;

#[rstest]
fn task_remote_error_projection_preserves_closed_activation_probe_in_both_fields() {
    let probe = json!({"role":"foreground","phase":"before_input_attachment",
        "elapsed_micros":999999,"timeout_ms":1000,"os_error":1460});
    let error = HostClientError::Remote {
        code: "input_failed".into(),
        message: "native probe refused".into(),
        response: json!({"details":{"activation_probe":probe}}),
    };
    let projected = project_task_remote_error(&error, "change_window_state").unwrap();
    let value = serde_json::to_value(projected).unwrap();
    assert_eq!(value["details"]["activation_probe"], probe);
    assert_eq!(value["diagnostic"]["activation_probe"], probe);
    assert_eq!(value["code"], "input_failed");
    let recovered: TaskRemoteErrorProjection = serde_json::from_value(value.clone()).unwrap();
    assert_eq!(serde_json::to_value(recovered).unwrap(), value);
}
