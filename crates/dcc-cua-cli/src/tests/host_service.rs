use crate::host_service::{
    LINUX_SYSTEMD_UNIT, MACOS_LAUNCH_AGENT_LABEL, WINDOWS_TASK_NAME, WindowsRegistration,
    build_linux_systemd_unit, build_macos_launch_agent_plist, is_ignorable_teardown_error,
};
use rstest::rstest;
use std::path::PathBuf;

fn installed_exe() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("Program Files")
        .join("dcc-cua.exe")
}

#[rstest]
#[case(vec![], true)]
#[case(vec!["--no-start".into()], false)]
fn windows_resolves_the_default_pipe_at_logon(#[case] flags: Vec<String>, #[case] start_now: bool) {
    let exe = installed_exe();
    let task = WindowsRegistration::from_install_flags(&exe, &flags).unwrap();
    assert_eq!(
        task.run_args(),
        start_now.then_some(["/Run", "/TN", WINDOWS_TASK_NAME])
    );
    let action = format!("\"{}\" host --keep-awake", exe.display());
    assert_eq!(
        task.create_args(),
        [
            "/Create",
            "/SC",
            "ONLOGON",
            "/TN",
            WINDOWS_TASK_NAME,
            "/TR",
            &action,
            "/F"
        ]
    );
}

#[rstest]
#[case(r"\\.\pipe\dcc-cua-v1-session-11", false)]
#[case(r"\\.\pipe\my custom pipe", true)]
fn windows_keeps_explicit_overrides(#[case] endpoint: &str, #[case] inline: bool) {
    let exe = installed_exe();
    let flags = if inline {
        vec![format!("--endpoint={endpoint}"), "--no-start".into()]
    } else {
        vec!["--endpoint".into(), endpoint.into()]
    };
    let task = WindowsRegistration::from_install_flags(&exe, &flags).unwrap();
    assert_eq!(task.run_args().is_some(), !inline);
    assert_eq!(
        task.create_args()[6],
        format!(
            "\"{}\" host --keep-awake --endpoint \"{endpoint}\"",
            exe.display()
        )
    );
}

#[rstest]
#[case(installed_exe().with_file_name("dcc-cua-next.exe"))]
#[case(installed_exe().with_file_name("dcc-cua-0.11.1.exe"))]
#[case(PathBuf::from("dcc-cua.exe"))]
fn windows_refuses_temporary_or_relative_entry_points(#[case] exe: PathBuf) {
    assert!(WindowsRegistration::from_install_flags(&exe, &[]).is_err());
}

#[rstest]
#[case(vec!["--endpoint", "--no-start"])]
#[case(vec!["--endpoint="])]
#[case(vec!["--endpoint=a", "--endpoint=b"])]
#[case(vec!["--endpoint=a\" --stdio"])]
fn windows_rejects_ambiguous_endpoint_flags(#[case] flags: Vec<&str>) {
    let flags = flags.into_iter().map(String::from).collect::<Vec<_>>();
    assert!(WindowsRegistration::from_install_flags(&installed_exe(), &flags).is_err());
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
