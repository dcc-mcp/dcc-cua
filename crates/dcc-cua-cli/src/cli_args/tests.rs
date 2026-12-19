use rstest::rstest;

fn strings(arguments: &[&str]) -> Vec<String> {
    arguments
        .iter()
        .map(|argument| (*argument).into())
        .collect()
}

#[rstest]
fn diagnostics_only_requires_one_bare_local_doctor_option() {
    assert_eq!(
        super::diagnostics_only_requested("doctor", &strings(&["--diagnostics-only"])),
        Ok(true)
    );
    for arguments in [
        &["doctor"][..],
        &["doctor", "--route", "visual"][..],
        &["host", "--stdio"][..],
    ] {
        assert_eq!(
            super::diagnostics_only_requested(arguments[0], &strings(&arguments[1..])),
            Ok(false)
        );
    }
}

#[rstest]
#[case(&["doctor", "--diagnostics-only", "--diagnostics-only"])]
#[case(&["doctor", "--diagnostics-only=true"])]
#[case(&["doctor", "--diagnostics-only="])]
#[case(&["doctor", "--diagnostics-only", "true"])]
#[case(&["doctor", "--diagnostics-only", "--endpoint", "endpoint"])]
#[case(&["doctor", "--diagnostics-only", "--spawn", "host"])]
#[case(&["doctor", "--diagnostics-only", "--route", "visual"])]
#[case(&["doctor", "--diagnostics-only", "--help"])]
#[case(&["doctor", "--diagnostics-only", "unexpected"])]
#[case(&["host", "--diagnostics-only"])]
#[case(&["version", "--diagnostics-only"])]
#[case(&["--diagnostics-only"])]
#[case(&["--diagnostics-only=true"])]
#[case(&["__capture-preparation-supervisor-v1", "--diagnostics-only"])]
fn diagnostics_only_rejects_arguments_before_platform_or_runtime_start(#[case] arguments: &[&str]) {
    let result = crate::run_with_arguments(strings(arguments), |_| {
        panic!("invalid diagnostics-only arguments reached platform or SDK startup")
    });

    assert!(result.is_err());
}

#[rstest]
fn diagnostics_only_finishes_with_no_platform_or_sdk_constructor_available() {
    crate::run_with_arguments(strings(&["doctor", "--diagnostics-only"]), |_| {
        panic!("diagnostics-only reached platform or SDK startup")
    })
    .unwrap();
}

#[rstest]
fn every_friendly_action_provides_structured_action_help() {
    let actions = [
        "click",
        "double-click",
        "right-click",
        "toggle",
        "drag",
        "type",
        "set-text",
        "set-value",
        "press",
        "hotkey",
        "scroll",
        "move",
    ];
    for action in actions {
        assert!(crate::actions::is_friendly_action(action));
        for request in [
            super::help_text_for(action, &strings(&["--help"])),
            super::help_text_for(action, &strings(&["-h"])),
            super::help_text_for("help", &strings(&[action])),
        ] {
            assert!(
                request.starts_with(&format!("dcc-cua {action}\n")),
                "{action} help should start with action header"
            );
            assert!(request.contains("Target selectors:"));
            assert!(request.contains("--app APP | --pid PID --window-id ID | --title TITLE"));
            assert!(request.contains("Coordinate space rules:"));
            assert!(request.contains("Delivery modes:"));
            assert!(request.contains("--delivery-mode background|foreground"));
            assert!(request.contains("Example:"));
            assert!(request.contains(&format!("dcc-cua {action}")));
            assert!(!request.contains("version | --version | -V"));
        }
    }
}

#[rstest]
fn click_help_lists_click_flags_selectors_and_coordinate_rules() {
    let help = super::help_text_for("click", &strings(&["--help"]));
    for expected in [
        "--x X --y Y",
        "--element-index N",
        "--element-token TOKEN",
        "--observation-width W",
        "--observation-height H",
        "snapshot.coordinate_space",
        "--button left|middle|right",
        "--duration-ms N",
        "--delivery-mode background|foreground",
        "--activate",
    ] {
        assert!(help.contains(expected), "click help missing `{expected}`");
    }
}

#[rstest]
#[case("set-value", "--value VALUE")]
#[case("set-text", "--text TEXT")]
fn semantic_only_action_help_explains_element_requirement_and_no_coordinates(
    #[case] action: &str,
    #[case] value_flag: &str,
) {
    let help = super::help_text_for(action, &strings(&["--help"]));
    assert!(help.contains(value_flag));
    assert!(help.contains("--element-index N | --element-token TOKEN"));
    assert!(help.contains("Semantic-only action"));
}

#[rstest]
fn type_hotkey_and_drag_help_list_action_specific_flags() {
    let type_help = super::help_text_for("type", &strings(&["--help"]));
    assert!(type_help.contains("--text TEXT"));
    assert!(type_help.contains("--focused"));
    assert!(type_help.contains("--delay-ms N"));

    let hotkey_help = super::help_text_for("hotkey", &strings(&["--help"]));
    assert!(hotkey_help.contains("--key K"));
    assert!(hotkey_help.contains("at least twice"));

    let drag_help = super::help_text_for("drag", &strings(&["--help"]));
    for flag in [
        "--from-x",
        "--from-y",
        "--to-x",
        "--to-y",
        "--button",
        "--modifier",
        "--duration-ms",
        "--steps",
    ] {
        assert!(drag_help.contains(flag), "drag help missing `{flag}`");
    }
}

#[rstest]
#[case("--help", &[])]
#[case("-h", &[])]
#[case("help", &[])]
#[case("host-jsonl", &["--help"])]
#[case("profile", &["-h"])]
fn global_and_non_action_help_requests_return_global_overview_and_action_link(
    #[case] command: &str,
    #[case] flags: &[&str],
) {
    let flags = strings(flags);
    let help = super::help_text_for(command, &flags);
    assert!(help.contains("version | --version | -V"));
    assert!(help.contains("Friendly window actions accept --delivery-mode background|foreground."));
    assert!(help.contains("dcc-cua <action> --help"));
}

#[rstest]
fn global_help_explains_native_tool_route_compatibility() {
    let help = super::help_text_for("tools", &strings(&["--help"]));
    assert!(help.contains("unscoped CLI call compatibility"));
    assert!(help.contains("mcp-server start_task"));
}

#[rstest]
#[tokio::test]
async fn dispatch_handles_action_help_without_driver_startup() {
    crate::dispatch(strings(&["click", "--help"]))
        .await
        .unwrap();
    crate::dispatch(strings(&["--help"])).await.unwrap();
}

#[rstest]
fn global_help_documents_coordinate_spaces_and_bounds_observation_fields() {
    let help = super::help_text_for("--help", &[]);
    for expected in [
        "physical_desktop_pixels",
        "exact_window_image_pixels",
        "bounds_observation",
        "center_observation",
        "bounds_coordinate_mismatch",
        "bounds_confidence=low",
    ] {
        assert!(help.contains(expected), "global help missing `{expected}`");
    }
}

#[rstest]
fn file_dialog_flags_are_accepted_and_help_lists_command() {
    let flags = strings(&[
        "--window-id",
        "12345",
        "--file-path",
        "C:/pictures/photo.png",
        "--expect-filter",
        "Images",
        "--discover",
    ]);
    assert_eq!(super::reject_unknown_flags("file-dialog", &flags), Ok(()));
    let help = super::global_help_text();
    assert!(help.contains("file-dialog --window-id BROWSER_ID"));
    assert!(help.contains("--expect-filter TEXT"));
}

#[rstest]
fn expect_filter_rejects_missing_or_empty_value() {
    let missing = strings(&["--window-id", "12345", "--expect-filter"]);
    assert!(super::checked_flag_values(&missing, "--expect-filter").is_err());
    let empty = strings(&["--expect-filter=", "--window-id", "12345"]);
    assert!(super::checked_flag_values(&empty, "--expect-filter").is_err());
    let valid = strings(&["--expect-filter", "Images (*.png)"]);
    assert_eq!(
        super::checked_flag_values(&valid, "--expect-filter").unwrap(),
        vec!["Images (*.png)".to_owned()]
    );
}
