use crate::host_service::{
    LINUX_SYSTEMD_UNIT, MACOS_LAUNCH_AGENT_LABEL, WINDOWS_TASK_NAME, build_linux_systemd_unit,
    build_macos_launch_agent_plist, build_windows_schtasks_create_args,
    is_ignorable_teardown_error,
};
use rstest::rstest;
use std::path::PathBuf;

#[rstest]
fn windows_schtasks_args_include_onlogon_and_keep_awake() {
    let exe = PathBuf::from(r"C:\Program Files\dcc-cua\dcc-cua.exe");
    let args = build_windows_schtasks_create_args(&exe, None);
    assert!(args.contains(&"ONLOGON".to_string()));
    assert!(args.contains(&WINDOWS_TASK_NAME.to_string()));
    let tr = args.iter().find(|arg| arg.contains("host --keep-awake"));
    assert!(tr.is_some());
}

#[rstest]
fn macos_plist_and_linux_unit_contain_keep_awake_and_endpoint() {
    let exe = PathBuf::from("/usr/local/bin/dcc-cua");
    let plist = build_macos_launch_agent_plist(&exe, Some("/tmp/cua.sock"));
    assert!(plist.contains(MACOS_LAUNCH_AGENT_LABEL));
    assert!(plist.contains("--keep-awake"));
    assert!(plist.contains("/tmp/cua.sock"));

    let unit = build_linux_systemd_unit(&exe, Some("/tmp/cua.sock"));
    assert!(unit.contains(
        "ExecStart=\"/usr/local/bin/dcc-cua\" host --keep-awake --endpoint \"/tmp/cua.sock\""
    ));
    assert!(unit.contains("Restart=on-failure"));
    assert!(!LINUX_SYSTEMD_UNIT.is_empty());
}

#[rstest]
fn teardown_error_classifier_distinguishes_absent_services_from_failures() {
    assert!(is_ignorable_teardown_error(
        "",
        "Unit dcc-cua-host.service not loaded."
    ));
    assert!(is_ignorable_teardown_error(
        "ERROR: The system cannot find the file specified.",
        ""
    ));
    assert!(is_ignorable_teardown_error(
        "",
        "Could not find specified service"
    ));
    assert!(!is_ignorable_teardown_error(
        "",
        "Failed to connect to bus: No medium found"
    ));
    assert!(!is_ignorable_teardown_error("", "Access is denied."));
}
