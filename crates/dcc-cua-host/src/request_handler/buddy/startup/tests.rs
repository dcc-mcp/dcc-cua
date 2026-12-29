use super::*;
use rstest::rstest;

#[rstest]
#[case(false, None, None, CompanionMode::Native)]
#[case(false, None, Some("   "), CompanionMode::Native)]
#[case(false, Some("unknown"), Some("pinned"), CompanionMode::Native)]
#[case(false, Some("native"), Some("pinned"), CompanionMode::Native)]
#[case(false, None, Some("pinned"), CompanionMode::Attach)]
#[case(false, Some("buddy"), None, CompanionMode::Managed)]
#[case(false, Some("buddy"), Some("pinned"), CompanionMode::Managed)]
#[case(true, Some("buddy"), Some("pinned"), CompanionMode::Native)]
fn companion_startup_requires_explicit_selection(
    #[case] disabled: bool,
    #[case] cursor: Option<&str>,
    #[case] endpoint: Option<&str>,
    #[case] expected: CompanionMode,
) {
    assert_eq!(select_mode(disabled, cursor, endpoint), expected);
}

#[rstest]
fn installed_cli_prefers_agent_name_and_ignores_relative_paths() {
    let root = tempfile::tempdir().unwrap();
    assert!(installed_cli([PathBuf::from("."), root.path().into()]).is_none());
    let executable = env::current_exe().unwrap();
    for name in ["dcc-buddy", "agent-buddy"] {
        let file = root
            .path()
            .join(format!("{name}{}", env::consts::EXE_SUFFIX));
        std::fs::File::create(&file).unwrap();
        std::fs::set_permissions(&file, executable.metadata().unwrap().permissions()).unwrap();
        assert_eq!(installed_cli([root.path().into()]), Some(file));
    }
}

#[rstest]
fn adoption_requires_a_live_local_owner_and_respects_an_explicit_endpoint() {
    #[cfg(windows)]
    let endpoint = r"\\.\pipe\buddy-owner";
    #[cfg(not(windows))]
    let endpoint = "/tmp/buddy-owner.sock";
    let receipt =
        serde_json::to_vec(&serde_json::json!({"running":true,"endpoint":endpoint,"pid":12}))
            .unwrap();
    assert_eq!(reported_owner(&receipt, None), Some((endpoint.into(), 12)));
    assert!(reported_owner(&receipt, Some("other-endpoint")).is_none());
    for bad in [
        r#"{"running":false,"endpoint":"elsewhere","pid":12}"#,
        r#"{"running":true,"endpoint":"https://example.invalid","pid":12}"#,
        "{}",
    ] {
        assert!(reported_owner(bad.as_bytes(), None).is_none());
    }
}

#[rstest]
fn upgrade_policy_compares_installed_cli_against_running_daemon() {
    assert_eq!(parse_cli_version("agent-buddy 0.4.0\n"), Some((0, 4, 0)));
    assert_eq!(parse_cli_version("invalid"), None);

    assert!(should_upgrade_running_daemon(Some("0.4.0"), "0.3.0", false));
    assert!(!should_upgrade_running_daemon(
        Some("0.3.0"),
        "0.3.0",
        false
    ));
    assert!(!should_upgrade_running_daemon(
        Some("0.2.0"),
        "0.3.0",
        false
    ));
    assert!(!should_upgrade_running_daemon(None, "0.3.0", false));
    assert!(should_upgrade_running_daemon(Some("0.3.0"), "0.3.0", true));
}
