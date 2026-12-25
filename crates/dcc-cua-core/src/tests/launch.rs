use std::time::Duration;

use rstest::rstest;

use crate::contracts::ComputerUseLaunchRequest;
use crate::runtime::application::{launch_arguments, validate_launch_request};
use crate::runtime::driver_call_timeout;

#[rstest]
fn application_launch_has_a_separate_bounded_driver_deadline() {
    let launch_timeout = driver_call_timeout("launch_app");
    let ordinary_timeout = driver_call_timeout("list_apps");

    assert_eq!(ordinary_timeout, Duration::from_secs(15));
    assert_eq!(launch_timeout, Duration::from_secs(35));
    assert!(launch_timeout > ordinary_timeout);
}

#[rstest]
fn launch_requires_one_safe_application_selector() {
    assert!(validate_launch_request(&ComputerUseLaunchRequest::default()).is_err());
    assert!(
        validate_launch_request(&ComputerUseLaunchRequest {
            name: Some("Calculator".into()),
            ..Default::default()
        })
        .is_ok()
    );
    assert!(
        validate_launch_request(&ComputerUseLaunchRequest {
            name: Some("Calculator".into()),
            bundle_id: Some("com.example.Calculator".into()),
            ..Default::default()
        })
        .is_err()
    );
    assert!(
        validate_launch_request(&ComputerUseLaunchRequest {
            urls: vec!["com.epicgames.launcher://fab/plugins/egl".into()],
            ..Default::default()
        })
        .is_ok()
    );
    assert!(
        validate_launch_request(&ComputerUseLaunchRequest {
            urls: vec!["file:///C:/Windows/System32/cmd.exe".into()],
            ..Default::default()
        })
        .is_err()
    );
    assert!(
        validate_launch_request(&ComputerUseLaunchRequest {
            launch_path: Some("powershell.exe".into()),
            ..Default::default()
        })
        .is_err()
    );
    let json = serde_json::to_value(ComputerUseLaunchRequest {
        name: Some("Calculator".into()),
        ..Default::default()
    })
    .expect("launch request should serialize");
    assert!(json.get("bundle_id").is_none());
    let scoped = launch_arguments(
        &ComputerUseLaunchRequest {
            name: Some("Calculator".into()),
            ..Default::default()
        },
        Some("private-runtime-session"),
    )
    .expect("session-scoped launch arguments");
    assert_eq!(scoped["session"], "private-runtime-session");
}

#[rstest]
#[case("consent.exe")]
#[case("wt.exe")]
#[case("wsl.exe")]
#[case("conhost.exe")]
fn launch_denies_sensitive_executable_identities(#[case] executable: &str) {
    let error = validate_launch_request(&ComputerUseLaunchRequest {
        launch_path: Some(executable.into()),
        ..Default::default()
    })
    .expect_err("sensitive executable identities must be denied");

    assert_eq!(
        error.code,
        crate::contracts::ComputerUseErrorCode::InvalidTarget
    );
}

#[rstest]
fn launch_denies_command_interpreters_with_arguments() {
    let error = validate_launch_request(&ComputerUseLaunchRequest {
        launch_path: Some("C:\\Python313\\python.exe".into()),
        additional_arguments: vec!["-c".into(), "print('unsafe')".into()],
        ..Default::default()
    })
    .expect_err("command interpreters must not be launched through arbitrary arguments");

    assert_eq!(
        error.code,
        crate::contracts::ComputerUseErrorCode::InvalidTarget
    );
}

/// Validate real SDK wire shapes without launching a process.
#[rstest]
#[tokio::test]
async fn launch_mapping_matches_the_actual_native_sdk_schema() {
    let inventory = super::sdk_action_contract::native_sdk_inventory().await;
    let schema = super::tool_schema_from_inventory(&inventory, "launch_app").unwrap();
    let properties = schema["properties"].as_object().unwrap();
    for selector in ["name", "bundle_id", "aumid", "path", "launch_path"] {
        if !properties.contains_key(selector) {
            continue;
        }
        let mut value = serde_json::json!({
            "urls":["https://example.com"],
            "additional_arguments":["--test"],
            "creates_new_application_instance":cfg!(any(windows, target_os = "macos")),
            "start_minimized":cfg!(windows),
        });
        value[selector] = serde_json::json!("FixtureApp");
        let request = serde_json::from_value(value).unwrap();
        for session in [None, Some("launch-schema-session")] {
            let arguments = launch_arguments(&request, session).unwrap();
            for key in arguments
                .as_object()
                .unwrap()
                .keys()
                .filter(|key| *key != "session")
            {
                assert!(
                    properties.contains_key(key),
                    "unknown native launch argument: {key}"
                );
            }
            assert_eq!(
                arguments.get("session").and_then(serde_json::Value::as_str),
                session
            );
            assert_eq!(arguments[selector], "FixtureApp");
            assert_eq!(
                arguments["additional_arguments"],
                serde_json::json!(["--test"])
            );
            assert_eq!(
                arguments["urls"],
                serde_json::json!(["https://example.com"])
            );
        }
    }
}

#[rstest]
#[case(r"C:\fixtures\plain.ma")]
#[case(r"C:\multi component folder\scene alpha.ma")]
fn launch_arguments_preserve_typed_document_boundaries(#[case] scene: &str) {
    let request = ComputerUseLaunchRequest {
        path: Some(r"C:\fixtures\CuaTestHarness.Wpf.exe".into()),
        additional_arguments: vec!["--file".into(), scene.into()],
        ..Default::default()
    };

    let arguments = launch_arguments(&request, None).expect("launch arguments");

    assert_eq!(
        arguments["additional_arguments"],
        serde_json::json!(["--file", scene])
    );
}

#[rstest]
#[case("creates_new_application_instance", cfg!(any(windows, target_os = "macos")))]
#[case("start_minimized", cfg!(windows))]
fn launch_never_discards_an_explicit_unsupported_option(
    #[case] key: &str,
    #[case] supported: bool,
) {
    let mut value = serde_json::json!({"name":"FixtureApp"});
    value[key] = serde_json::json!(true);
    let request = serde_json::from_value(value).unwrap();
    let result = launch_arguments(&request, None);
    if supported {
        assert_eq!(result.unwrap()[key], true);
    } else {
        let error = result.unwrap_err();
        assert_eq!(
            error.code,
            crate::contracts::ComputerUseErrorCode::InvalidAction
        );
        assert!(error.message.contains(key));
    }
}

#[rstest]
fn launch_request_validation_carries_a_closed_diagnostic_category() {
    let error = validate_launch_request(&ComputerUseLaunchRequest::default())
        .expect_err("an empty launch request must be rejected");

    assert_eq!(
        error
            .details
            .as_ref()
            .and_then(|details| details.launch)
            .map(|diagnostic| diagnostic.category),
        Some(crate::ComputerUseLaunchFailureCategory::RequestInvalid)
    );
}

fn failed_tool_result(code: Option<&str>) -> cua_driver_sdk::ToolResult {
    cua_driver_sdk::ToolResult {
        is_error: true,
        error_code: code.map(str::to_owned),
        raw_json: "{}".into(),
        text: "private backend text".into(),
        structured_json: None,
        images: Vec::new(),
        degraded: false,
        action: None,
        verification: None,
    }
}

#[rstest]
#[case(
    "invalid_arguments",
    crate::ComputerUseLaunchFailureCategory::RequestInvalid
)]
#[case(
    "app_not_found",
    crate::ComputerUseLaunchFailureCategory::ApplicationResolutionFailed
)]
#[case(
    "target_unavailable",
    crate::ComputerUseLaunchFailureCategory::ApplicationResolutionFailed
)]
#[case(
    "interactive_desktop_unavailable",
    crate::ComputerUseLaunchFailureCategory::NonInteractiveDesktop
)]
#[case(
    "input_failed",
    crate::ComputerUseLaunchFailureCategory::ProcessStartFailed
)]
#[case(
    "backend_unavailable",
    crate::ComputerUseLaunchFailureCategory::ProcessStartFailed
)]
fn launch_tool_errors_have_diagnostics_only_for_launch(
    #[case] code: &str,
    #[case] expected: crate::ComputerUseLaunchFailureCategory,
) {
    let result = failed_tool_result(Some(code));
    for tool in ["launch_app", "list_apps", "relaunch_app"] {
        let context = format!("call CUA {tool}");
        let tool_error = crate::policy::ensure_tool_ok(&context, &result).unwrap_err();
        let driver_error = crate::policy::map_driver_error(
            &context,
            cua_driver_sdk::DriverError::Tool {
                tool: tool.into(),
                message: result.text.clone(),
                error_code: code.into(),
            },
        );
        for error in [tool_error, driver_error] {
            assert_eq!(
                error
                    .details
                    .as_ref()
                    .and_then(|details| details.launch)
                    .map(|diagnostic| diagnostic.category),
                (tool == "launch_app").then_some(expected)
            );
        }
    }
}

#[rstest]
#[case(
    "APP_NOT_INSTALLED",
    crate::ComputerUseLaunchFailureCategory::ApplicationResolutionFailed
)]
#[case(
    "APP_NAME_AMBIGUOUS",
    crate::ComputerUseLaunchFailureCategory::ApplicationResolutionFailed
)]
#[case(
    "APP_URL_INVALID",
    crate::ComputerUseLaunchFailureCategory::RequestInvalid
)]
#[case(
    "PROTECTED_HOST_ENTRYPOINT",
    crate::ComputerUseLaunchFailureCategory::RequestInvalid
)]
fn macos_launch_refusals_use_structured_codes_only_when_the_sdk_code_is_absent(
    #[case] code: &str,
    #[case] expected: crate::ComputerUseLaunchFailureCategory,
) {
    let mut result = failed_tool_result(None);
    result.structured_json = Some(
        serde_json::json!({
            "error": code, "name": "PRIVATE_APP", "suggestions": ["PRIVATE_SUGGESTION"]
        })
        .to_string(),
    );
    let error = crate::policy::ensure_tool_ok("call CUA launch_app", &result).unwrap_err();
    let error = crate::runtime::application::diagnose_launch_error(
        error,
        &serde_json::json!({"input_ready": false}),
    );
    let details = error.details.unwrap();
    assert_eq!(details.launch.unwrap().category, expected);
    assert!(
        !serde_json::to_string(&details)
            .unwrap()
            .contains("PRIVATE_")
    );

    result.error_code = Some("user_interrupted".into());
    let interrupted = crate::policy::ensure_tool_ok("call CUA launch_app", &result).unwrap_err();
    assert_eq!(
        interrupted.code,
        crate::ComputerUseErrorCode::UserInterrupted
    );
    assert!(interrupted.details.is_none());
}

#[rstest]
fn launch_never_classifies_backend_text_as_a_lookup_code() {
    let mut result = failed_tool_result(None);
    result.text = "APP_NOT_INSTALLED".into();
    result.structured_json = Some(r#"{"message":"APP_NAME_AMBIGUOUS"}"#.into());
    let error = crate::policy::ensure_tool_ok("call CUA launch_app", &result).unwrap_err();
    assert_eq!(
        error.details.unwrap().launch.unwrap().category,
        crate::ComputerUseLaunchFailureCategory::ProcessStartFailed
    );
}

#[rstest]
#[case(
    crate::ComputerUseErrorCode::InvalidAction,
    crate::ComputerUseLaunchFailureCategory::RequestInvalid
)]
#[case(
    crate::ComputerUseErrorCode::InvalidTarget,
    crate::ComputerUseLaunchFailureCategory::ApplicationResolutionFailed
)]
#[case(
    crate::ComputerUseErrorCode::TargetUnavailable,
    crate::ComputerUseLaunchFailureCategory::ApplicationResolutionFailed
)]
fn launch_classification_falls_back_to_the_mapped_error(
    #[case] code: crate::ComputerUseErrorCode,
    #[case] category: crate::ComputerUseLaunchFailureCategory,
) {
    assert_eq!(crate::policy::launch_failure_category("", code), category);
}

#[rstest]
#[case(crate::ComputerUseErrorCode::InputFailed)]
#[case(crate::ComputerUseErrorCode::BackendUnavailable)]
fn launch_session_and_timeout_errors_use_desktop_readiness(
    #[case] code: crate::ComputerUseErrorCode,
) {
    for input_ready in [true, false] {
        let error = crate::ComputerUseError::new(code, "start_session or launch timeout")
            .with_details(crate::ComputerUseErrorDetails {
                timed_out: Some(true),
                ..Default::default()
            });
        let error = crate::runtime::application::diagnose_launch_error(
            error,
            &serde_json::json!({"input_ready": input_ready}),
        );
        let details = error.details.unwrap();
        assert_eq!(details.timed_out, Some(true));
        assert_eq!(
            details.launch.unwrap().category,
            if input_ready {
                crate::ComputerUseLaunchFailureCategory::ProcessStartFailed
            } else {
                crate::ComputerUseLaunchFailureCategory::NonInteractiveDesktop
            }
        );
    }
}

#[rstest]
fn unsupported_about_url_is_a_launch_request_error() {
    let error = validate_launch_request(&ComputerUseLaunchRequest {
        name: Some("Microsoft Edge".into()),
        urls: vec!["about:blank".into()],
        ..Default::default()
    })
    .unwrap_err();
    let error = crate::runtime::application::diagnose_launch_error(
        error,
        &serde_json::json!({"input_ready": false}),
    );
    assert_eq!(
        error.details.unwrap().launch.unwrap().category,
        crate::ComputerUseLaunchFailureCategory::RequestInvalid
    );
}

#[rstest]
fn launch_sdk_configuration_and_argument_errors_remain_request_errors() {
    for driver_error in [
        cua_driver_sdk::DriverError::Configuration {
            reason: "invalid configuration".into(),
        },
        cua_driver_sdk::DriverError::InvalidArguments {
            tool: "launch_app".into(),
            reason: "invalid arguments".into(),
        },
    ] {
        let error = crate::policy::map_driver_error("call CUA launch_app", driver_error);
        let error = crate::runtime::application::diagnose_launch_error(
            error,
            &serde_json::json!({"input_ready": false}),
        );
        assert_eq!(error.code, crate::ComputerUseErrorCode::InvalidAction);
        assert_eq!(
            error.details.unwrap().launch.unwrap().category,
            crate::ComputerUseLaunchFailureCategory::RequestInvalid
        );
    }
}

#[rstest]
#[tokio::test]
async fn launch_timeout_diagnostic_preserves_the_timeout_fact() {
    let error = crate::runtime::await_input_call(
        std::future::pending::<()>(),
        Duration::from_millis(1),
        "launch_app",
    )
    .await
    .unwrap_err();
    let error = crate::runtime::application::diagnose_launch_error(
        error,
        &serde_json::json!({"input_ready": false}),
    );
    let details = error.details.unwrap();
    assert_eq!(details.timed_out, Some(true));
    assert_eq!(
        details.launch.unwrap().category,
        crate::ComputerUseLaunchFailureCategory::NonInteractiveDesktop
    );
}

#[rstest]
#[case("completion_unknown", crate::ComputerUseErrorCode::CompletionUnknown)]
#[case("stale_observation", crate::ComputerUseErrorCode::StaleObservation)]
#[case(
    "fresh_observation_required",
    crate::ComputerUseErrorCode::FreshObservationRequired
)]
#[case("user_interrupted", crate::ComputerUseErrorCode::UserInterrupted)]
fn launch_lifecycle_errors_keep_their_original_contract(
    #[case] marker: &str,
    #[case] expected: crate::ComputerUseErrorCode,
) {
    let result = failed_tool_result(Some(marker));
    let tool_error = crate::policy::ensure_tool_ok("call CUA launch_app", &result).unwrap_err();
    let driver_error = crate::policy::map_driver_error(
        "call CUA launch_app",
        cua_driver_sdk::DriverError::Tool {
            tool: "launch_app".into(),
            message: result.text.clone(),
            error_code: marker.into(),
        },
    );
    for error in [tool_error, driver_error] {
        assert_eq!(error.code, expected);
        assert!(
            error
                .details
                .as_ref()
                .and_then(|details| details.launch)
                .is_none()
        );
        let error = error.with_details(crate::ComputerUseErrorDetails {
            timed_out: Some(true),
            action_attempted: Some(true),
            ..Default::default()
        });
        let error = crate::runtime::application::diagnose_launch_error(
            error,
            &serde_json::json!({"input_ready": false}),
        );
        assert_eq!(error.code, expected);
        let details = error.details.unwrap();
        assert!(details.launch.is_none());
        assert_eq!(details.timed_out, Some(true));
        assert_eq!(details.action_attempted, Some(true));
    }
}

#[rstest]
fn interrupted_launch_with_unknown_completion_has_no_launch_diagnostic() {
    let error = crate::policy::map_driver_error(
        "call CUA launch_app",
        cua_driver_sdk::DriverError::ActionInterrupted {
            completion: cua_driver_sdk::worker::ActionCompletion::Unknown,
            reason: "private interruption".into(),
        },
    );
    let error = crate::runtime::application::diagnose_launch_error(
        error,
        &serde_json::json!({"input_ready": false}),
    );
    assert_eq!(error.code, crate::ComputerUseErrorCode::CompletionUnknown);
    assert!(
        error
            .details
            .as_ref()
            .and_then(|details| details.launch)
            .is_none()
    );
}
