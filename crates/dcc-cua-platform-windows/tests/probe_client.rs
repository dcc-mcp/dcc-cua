#![cfg(windows)]

use dcc_cua_platform_windows::probe_client::{
    InProcessProbeClient, UE_PROBE_SCHEMA, read_probe_receipt,
};
use rstest::rstest;

#[rstest]
fn rejects_non_local_pipe_paths() {
    let err = InProcessProbeClient::new(
        UE_PROBE_SCHEMA.to_string(),
        r"\\192.168.1.5\pipe\dcc-cua-ue-1".to_string(),
        "tok".to_string(),
    )
    .unwrap_err();
    assert!(err.contains("non-local pipe"));
}

#[rstest]
fn parses_valid_receipt_file() {
    let dir = std::env::temp_dir().join("dcc_cua_probe_receipt_test");
    let _ = std::fs::create_dir_all(&dir);
    let file = dir.join("ue-42.json");
    std::fs::write(
        &file,
        r#"{"schema":"dcc-cua.ue-probe.v1","pid":42,"pipe_name":"\\\\.\\pipe\\dcc-cua-ue-42","token":"abc123","engine_version":"4.18.3"}"#,
    )
    .unwrap();
    let parsed = read_probe_receipt(&file).expect("valid receipt");
    assert_eq!(parsed.pid, 42);
    assert_eq!(parsed.engine_version.as_deref(), Some("4.18.3"));
    let _ = std::fs::remove_file(&file);
}
