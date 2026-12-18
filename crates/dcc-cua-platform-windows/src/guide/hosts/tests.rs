use super::*;
use serde_json::json;

#[test]
fn navigation_host_diagnostics_only_report_two_presence_flags() {
    let mut result = HostDiagnostics::default();
    assert!(!result.record(0, 13));
    assert!(!result.record(13, 0));
    assert_eq!(
        json!(result),
        json!({"has_same_process_child":false,"has_other_process_child":false})
    );
    assert!(result.record(13, 13));
    assert_eq!(
        json!(result),
        json!({"has_same_process_child":true,"has_other_process_child":false})
    );
    assert!(result.record(13, 17));
    assert!(result.record(13, 21));
    assert_eq!(
        json!(result),
        json!({"has_same_process_child":true,"has_other_process_child":true})
    );
}
