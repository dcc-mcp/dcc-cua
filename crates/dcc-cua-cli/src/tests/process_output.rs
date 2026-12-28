use rstest::rstest;
use serde_json::json;

use crate::failure_output::{OVERLAY_EXCLUSION_MESSAGE, PUBLIC_FAILURE_MESSAGE, fatal_error_value};

#[rstest]
fn incomplete_window_discovery_has_a_structured_non_absence_failure() {
    let error = dcc_cua_core::ComputerUseError::new(
        dcc_cua_core::ComputerUseErrorCode::TargetUnavailable,
        "private arbitrary error",
    )
    .with_details(dcc_cua_core::ComputerUseErrorDetails {
        window_inventory: Some(dcc_cua_core::ComputerUseWindowInventoryDiagnostic {
            complete: false,
            reason: "EnumWindows: os error 5".into(),
            partial_candidates: vec![dcc_cua_core::ComputerUseWindowInventoryCandidate {
                process_id: Some(42),
                window_handle: 7,
            }],
        }),
        ..Default::default()
    });
    let value = fatal_error_value(&error);
    assert_eq!(value["error"]["code"], "window_discovery_unknown");
    assert_eq!(
        value["error"]["details"]["window_inventory"]["complete"],
        false
    );
    assert_eq!(
        value["error"]["details"]["window_inventory"]["partial_candidates"][0]["process_id"],
        42
    );
    assert_eq!(value["error"]["details"]["automatic_relaunch"], false);
    assert!(!value.to_string().contains("private arbitrary error"));
}

#[rstest]
#[case(
    "browser_prepare",
    dcc_cua_core::ComputerUseNativeToolRouteCategory::TaskBound,
    dcc_cua_core::ComputerUseNativeToolRouteReason::BrowserRequiresTaskBoundSession,
    dcc_cua_core::ComputerUseNativeToolRouteEntrypoint::McpServerStartTask
)]
#[case(
    "launch_app",
    dcc_cua_core::ComputerUseNativeToolRouteCategory::DedicatedCommand,
    dcc_cua_core::ComputerUseNativeToolRouteReason::LaunchRequiresDedicatedCommand,
    dcc_cua_core::ComputerUseNativeToolRouteEntrypoint::LaunchSubcommand
)]
fn native_tool_route_rejections_project_closed_diagnostics(
    #[case] tool: &str,
    #[case] category: dcc_cua_core::ComputerUseNativeToolRouteCategory,
    #[case] reason: dcc_cua_core::ComputerUseNativeToolRouteReason,
    #[case] recommended_entrypoint: dcc_cua_core::ComputerUseNativeToolRouteEntrypoint,
) {
    let error = dcc_cua_core::ComputerUseError::new(
        dcc_cua_core::ComputerUseErrorCode::InvalidAction,
        format!("private details for {tool}"),
    )
    .with_details(dcc_cua_core::ComputerUseErrorDetails {
        native_tool_route: Some(dcc_cua_core::ComputerUseNativeToolRouteDiagnostic {
            category,
            reason,
            recommended_entrypoint,
        }),
        ..Default::default()
    });
    let value = fatal_error_value(&error);
    assert_eq!(value["error"]["code"], "native_tool_route_rejected");
    assert_eq!(
        value["error"]["details"]["route"]["category"],
        serde_json::json!(category)
    );
    assert_eq!(
        value["error"]["details"]["route"]["reason"],
        serde_json::json!(reason)
    );
    assert_eq!(
        value["error"]["details"]["route"]["recommended_entrypoint"],
        serde_json::json!(recommended_entrypoint)
    );
    assert!(!value.to_string().contains("private details"));
}

#[rstest]
fn ordinary_invalid_action_still_uses_the_public_failure_message() {
    let error = dcc_cua_core::ComputerUseError::new(
        dcc_cua_core::ComputerUseErrorCode::InvalidAction,
        "private arbitrary error",
    );
    let value = fatal_error_value(&error);
    assert_eq!(value["error"]["message"], PUBLIC_FAILURE_MESSAGE);
    assert!(!value.to_string().contains("private arbitrary error"));
}

#[rstest]
#[case(
    dcc_cua_core::ComputerUseLaunchFailureCategory::RequestInvalid,
    "launch_request_invalid",
    "supported application selector"
)]
#[case(
    dcc_cua_core::ComputerUseLaunchFailureCategory::ApplicationResolutionFailed,
    "launch_application_not_found",
    "dcc-cua apps"
)]
#[case(
    dcc_cua_core::ComputerUseLaunchFailureCategory::ProcessStartFailed,
    "launch_process_start_failed",
    "permissions"
)]
#[case(
    dcc_cua_core::ComputerUseLaunchFailureCategory::NonInteractiveDesktop,
    "launch_non_interactive_desktop",
    "owned-browser"
)]
fn launch_failures_project_safe_classification_and_recovery_hint(
    #[case] category: dcc_cua_core::ComputerUseLaunchFailureCategory,
    #[case] expected_code: &str,
    #[case] expected_hint: &str,
) {
    let error = dcc_cua_core::ComputerUseError::new(
        dcc_cua_core::ComputerUseErrorCode::InvalidAction,
        "PRIVATE_LAUNCH_BACKEND_MESSAGE",
    )
    .with_details(dcc_cua_core::ComputerUseErrorDetails {
        launch: Some(dcc_cua_core::ComputerUseLaunchDiagnostic { category }),
        ..Default::default()
    });
    let value = fatal_error_value(&error);

    assert_eq!(value["error"]["code"], expected_code);
    assert!(
        value["error"]["details"]["recovery_hint"]
            .as_str()
            .unwrap()
            .contains(expected_hint)
    );
    assert!(!value.to_string().contains("PRIVATE_LAUNCH_BACKEND_MESSAGE"));
}

#[rstest]
fn host_launch_route_failures_have_actionable_guidance() {
    let error = HostClientError::Remote {
        code: "app_launch_not_granted".into(),
        message: "PRIVATE_HOST_MESSAGE".into(),
        response: json!({"code":"app_launch_not_granted","details":{"private":"value"}}),
    };
    let value = fatal_error_value(&error);

    assert_eq!(value["error"]["code"], "launch_host_route_failed");
    assert!(
        value["error"]["details"]["recovery_hint"]
            .as_str()
            .unwrap()
            .contains("authorized Host")
    );
    assert!(!value.to_string().contains("PRIVATE_HOST_MESSAGE"));
}

use super::*;

#[rstest]
#[case(std::io::ErrorKind::NotFound, true)]
#[case(std::io::ErrorKind::ConnectionRefused, true)]
#[case(std::io::ErrorKind::PermissionDenied, false)]
#[case(std::io::ErrorKind::TimedOut, false)]
#[case(std::io::ErrorKind::WouldBlock, false)]
#[case(std::io::ErrorKind::ConnectionReset, false)]
#[case(std::io::ErrorKind::BrokenPipe, false)]
#[case(std::io::ErrorKind::InvalidInput, false)]
#[case(std::io::ErrorKind::Other, false)]
fn missing_host_guidance_requires_an_absent_listener_at_connect_time(
    #[case] kind: std::io::ErrorKind,
    #[case] absent: bool,
) {
    for connecting in [false, true] {
        let io = std::io::Error::new(kind, "REVIEW_PRIVATE_ENDPOINT_AND_OS_MESSAGE");
        let error = if connecting {
            HostClientError::Connect(io)
        } else {
            HostClientError::Io(io)
        };
        let value = fatal_error_value(&error);
        if connecting && absent {
            assert_eq!(value["error"]["code"], "host_not_running");
            assert_eq!(value["error"]["hint"], "dcc-cua host-ensure");
        } else {
            assert_eq!(value["error"]["code"], "host_transport_failed");
            assert_eq!(value["error"]["message"], PUBLIC_FAILURE_MESSAGE);
            assert!(value["error"].get("hint").is_none());
        }
        assert!(!value.to_string().contains("REVIEW_PRIVATE_"));
    }
}

#[rstest]
fn doctor_failures_preserve_the_diagnostics_native_stdout_boundary() {
    assert!(
        terminal_error_output(&[OsString::from("doctor")]) == TerminalErrorOutput::ProtocolNative
    );
}

#[rstest]
fn profile_state_watch_failures_preserve_the_streaming_stdout_boundary() {
    assert!(
        terminal_error_output(&[
            OsString::from("profile-state"),
            OsString::from("--profile-file"),
            OsString::from("fixture.json"),
            OsString::from("--watch"),
        ]) == TerminalErrorOutput::ProtocolNative
    );
}

#[rstest]
fn profile_state_single_read_failures_keep_the_one_shot_envelope() {
    assert!(
        terminal_error_output(&[
            OsString::from("profile-state"),
            OsString::from("--profile-file"),
            OsString::from("fixture.json"),
        ]) == TerminalErrorOutput::OneShotEnvelope
    );
}

#[rstest]
fn typed_one_shot_failures_keep_only_allowlisted_identity() {
    let error = ComputerUseError::new(
        ComputerUseErrorCode::StaleObservation,
        "REVIEW_PRIVATE_MESSAGE_41c9a0",
    )
    .with_details(dcc_cua_core::ComputerUseErrorDetails {
        suggested_delivery_mode: Some("REVIEW_PRIVATE_DETAIL_7a321e".into()),
        ..Default::default()
    });
    let line = fatal_error_line(&error);
    let value: serde_json::Value = serde_json::from_str(&line).expect("valid JSON error line");

    assert!(!line.contains('\n'));
    assert_eq!(value["success"], false);
    assert_eq!(value["error"]["code"], "stale_observation");
    let guidance = value["error"]["message"].as_str().unwrap();
    assert!(guidance.contains("persistent MCP task"));
    assert!(guidance.contains("same live task"));
    assert!(guidance.contains("one-shot CLI"));
    assert!(guidance.contains("without reusing the old opaque token"));
    assert!(guidance.contains("separate snapshot invocation cannot renew it"));
    assert!(value["error"]["details"].is_null());
    assert!(!line.contains("REVIEW_PRIVATE_"));
}

#[rstest]
fn fresh_observation_required_one_shot_failure_has_fixed_recovery_guidance() {
    let error = ComputerUseError::new(
        ComputerUseErrorCode::FreshObservationRequired,
        "REVIEW_PRIVATE_LEASE_MESSAGE",
    );
    let line = fatal_error_line(&error);
    let value: serde_json::Value = serde_json::from_str(&line).expect("valid JSON error line");
    assert_eq!(value["success"], false);
    assert_eq!(value["error"]["code"], "fresh_observation_required");
    let guidance = value["error"]["message"].as_str().unwrap();
    assert!(guidance.contains("No input was sent"));
    assert!(guidance.contains("explicitly rebind"));
    assert!(!line.contains("REVIEW_PRIVATE_"));
}

#[rstest]
fn missing_provider_failure_publishes_only_fixed_fallback_guidance() {
    let error = ComputerUseError::new(
        ComputerUseErrorCode::NoAccessibilityProvider,
        "REVIEW_PRIVATE_PROVIDER_DETAIL_42f97a",
    );
    let value = fatal_error_value(&error);

    assert_eq!(value["error"]["code"], "no_accessibility_provider");
    assert_eq!(
        value["error"]["message"],
        "The exact window has no usable accessibility provider."
    );
    assert_eq!(value["error"]["details"]["retryable"], false);
    assert_eq!(
        value["error"]["details"]["permanent_for_window_class"],
        true
    );
    assert_eq!(
        value["error"]["details"]["fallback_command"],
        "snapshot --pixels-only"
    );
    assert_eq!(
        value["error"]["details"]["fallback_requires"],
        "ocr_or_another_perception_layer"
    );
    assert!(!value.to_string().contains("REVIEW_PRIVATE_"));
}

#[rstest]
fn overlay_exclusion_failure_publishes_stable_retry_guidance() {
    let error = ComputerUseError::new(
        ComputerUseErrorCode::OverlayExclusionUnavailable,
        "REVIEW_PRIVATE_OVERLAY_OWNER_92af10",
    );
    let value = fatal_error_value(&error);

    assert_eq!(value["error"]["code"], "overlay_exclusion_unavailable");
    assert_eq!(
        value["error"]["message"],
        "Another DCC-CUA cursor overlay did not acknowledge capture exclusion."
    );
    assert_eq!(value["error"]["details"]["retryable"], true);
    assert_eq!(value["error"]["details"]["scope_preserved"], "exact_window");
    assert_eq!(value["error"]["details"]["whole_desktop_fallback"], false);
    assert!(!value.to_string().contains("REVIEW_PRIVATE_"));
}

#[rstest]
fn remote_overlay_exclusion_failure_keeps_the_same_allowlisted_identity() {
    let error = HostClientError::Remote {
        code: "overlay_exclusion_unavailable".into(),
        message: "REVIEW_PRIVATE_REMOTE_OVERLAY_3c64b1".into(),
        response: json!({"private": "REVIEW_PRIVATE_REMOTE_RESPONSE_a72c8f"}),
    };
    let value = fatal_error_value(&error);

    assert_eq!(value["error"]["code"], "overlay_exclusion_unavailable");
    assert_eq!(value["error"]["message"], OVERLAY_EXCLUSION_MESSAGE);
    assert!(!value.to_string().contains("REVIEW_PRIVATE_"));
}

#[rstest]
fn panic_boundary_returns_a_fixed_safe_machine_envelope() {
    let failure = run_command_boundary(|| panic!("private panic payload"))
        .expect_err("panic should fail closed");
    let CommandFailure::Panic(line) = failure else {
        panic!("panic should retain its terminal failure category");
    };
    let value: serde_json::Value = serde_json::from_str(&line).expect("valid JSON error line");

    assert_eq!(value["success"], false);
    assert_eq!(value["error"]["code"], "internal_failure");
    assert!(!line.contains("private panic payload"));
}

#[rstest]
fn generic_error_boundary_does_not_publish_private_error_text() {
    let failure =
        run_command_boundary(|| Err(std::io::Error::other("REVIEW_PRIVATE_ERROR_74c291").into()))
            .expect_err("ordinary error should fail closed");
    let CommandFailure::Command(line) = failure else {
        panic!("ordinary errors should retain their terminal failure category");
    };
    let value: serde_json::Value = serde_json::from_str(&line).expect("valid JSON error line");

    assert_eq!(value["error"]["code"], "command_failed");
    assert_eq!(
        value["error"]["message"],
        "dcc-cua could not complete the command"
    );
    assert!(
        !line.contains("REVIEW_PRIVATE_ERROR_74c291"),
        "generic internal error text leaked into the machine envelope: {line}"
    );
}

#[rstest]
fn pixels_only_escalation_conflict_publishes_safe_typed_guidance() {
    let value = fatal_error_value(&CliUsageError::PixelsOnlyConflictsWithEscalation);

    assert_eq!(value["error"]["code"], "invalid_argument_combination");
    assert_eq!(
        value["error"]["message"],
        "snapshot --pixels-only skips accessibility and cannot be combined with --escalate"
    );
    assert_eq!(
        value["error"]["details"]["incompatible_options"],
        json!(["--escalate"])
    );
}

#[rstest]
fn native_capture_failure_preserves_only_typed_content_free_proof() {
    use dcc_cua_core::{
        ComputerUseCaptureDiagnostic, ComputerUseCaptureReason, ComputerUseCaptureStage,
    };
    let error = ComputerUseError::new(
        ComputerUseErrorCode::InvalidTarget,
        "PRIVATE_FOREIGN_TITLE_AND_BACKEND_MESSAGE",
    )
    .with_details(dcc_cua_core::ComputerUseErrorDetails {
        capture: Some(ComputerUseCaptureDiagnostic {
            stage: ComputerUseCaptureStage::VisibleDesktopProof,
            reason: ComputerUseCaptureReason::RootOverlap,
            target_process_id: 42,
            target_window_handle: 77,
            target_bounds: Some([0, 0, 100, 100]),
            blocker_process_id: Some(91),
            blocker_window_handle: Some(92),
            blocker_bounds: Some([1, 1, 1, 1]),
            cloaked: Some(0),
            os_error: None,
            root_bounds_failure: None,
            desktop_target_failure: None,
        }),
        suggested_delivery_mode: Some("PRIVATE_SECRET_DETAIL".into()),
        ..Default::default()
    });
    let value = fatal_error_value(&error);
    let capture = &value["error"]["details"]["capture"];
    assert_eq!(
        value["error"]["message"],
        crate::failure_output::CAPTURE_PROOF_MESSAGE
    );
    assert_eq!(capture["stage"], "visible_desktop_proof");
    assert_eq!(capture["reason"], "root_overlap");
    assert_eq!(capture["target_process_id"], 42);
    assert_eq!(capture["target_window_handle"], 77);
    assert_eq!(capture["blocker_window_handle"], 92);
    assert_eq!(capture["blocker_bounds"], json!([1, 1, 1, 1]));
    assert_eq!(value["error"]["details"]["whole_desktop_fallback"], false);
    assert!(!value.to_string().contains("PRIVATE_"));
    assert!(capture.get("title").is_none());
    assert!(capture.get("os_error").is_none());
}

#[rstest]
fn blank_capture_with_capture_proof_preserves_frame_quality_and_redacts_message() {
    use dcc_cua_core::{
        ComputerUseCaptureDiagnostic, ComputerUseCaptureReason, ComputerUseCaptureStage,
        ComputerUseError, ComputerUseErrorCode, ComputerUseErrorDetails,
    };
    use dcc_cua_protocol::frame_quality::{CaptureMode, FrameAssessment, FrameStatistics};

    let error = ComputerUseError::new(
        ComputerUseErrorCode::BlankCapture,
        "PRIVATE_WINDOW_TITLE_secret",
    )
    .with_details(ComputerUseErrorDetails {
        capture: Some(ComputerUseCaptureDiagnostic {
            stage: ComputerUseCaptureStage::VisibleDesktopProof,
            reason: ComputerUseCaptureReason::RootOverlap,
            target_process_id: 42,
            target_window_handle: 77,
            target_bounds: Some([0, 0, 100, 100]),
            blocker_process_id: None,
            blocker_window_handle: None,
            blocker_bounds: None,
            cloaked: Some(0),
            os_error: None,
            root_bounds_failure: None,
            desktop_target_failure: None,
        }),
        frame_quality: Some(FrameAssessment::BlankCapture {
            attempted_mode: CaptureMode::VisibleDesktopCrop,
            statistics: FrameStatistics {
                width: 100,
                height: 100,
                pixel_count: 10_000,
                mean_rgb_milli: [0, 0, 0],
                stddev_rgb_milli: [0, 0, 0],
                entropy_rgb_millibits: [0, 0, 0],
                uniform_rgb: true,
            },
        }),
        ..Default::default()
    });
    let value = fatal_error_value(&error);
    assert_eq!(value["error"]["code"], "blank_capture");
    assert_eq!(
        value["error"]["details"]["frame_quality"]["attempted_mode"],
        "visible_desktop_crop"
    );
    assert_eq!(
        value["error"]["details"]["capture"]["stage"],
        "visible_desktop_proof"
    );
    assert_eq!(value["error"]["details"]["whole_desktop_fallback"], false);
    assert!(!value.to_string().contains("PRIVATE_WINDOW_TITLE"));
}

#[rstest]
fn broken_stdout_is_reported_without_panicking_or_retrying_the_envelope() {
    struct BrokenStdout;

    impl std::io::Write for BrokenStdout {
        fn write(&mut self, _buffer: &[u8]) -> std::io::Result<usize> {
            Err(std::io::Error::new(
                std::io::ErrorKind::BrokenPipe,
                "closed pipe",
            ))
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    let error = write_error_line(&mut BrokenStdout, &internal_failure_line())
        .expect_err("closed stdout should be surfaced");
    assert_eq!(error.kind(), std::io::ErrorKind::BrokenPipe);
}

#[rstest]
fn remote_host_failure_uses_a_local_allowlisted_identity() {
    let error = HostClientError::Remote {
        code: "REVIEW_PRIVATE_CODE_aa4904".into(),
        message: "REVIEW_PRIVATE_MESSAGE_950b33".into(),
        response: json!({"type": "error", "private": "REVIEW_PRIVATE_RESPONSE_b327ca"}),
    };
    let value = fatal_error_value(&error);

    assert_eq!(value["error"]["code"], "host_remote_failed");
    assert_eq!(value["error"]["message"], PUBLIC_FAILURE_MESSAGE);
    assert!(value["error"].get("response").is_none());
    assert!(!value.to_string().contains("REVIEW_PRIVATE_"));
}

#[rstest]
#[case("request_invalid", "launch_request_invalid")]
#[case("application_resolution_failed", "launch_application_not_found")]
#[case("process_start_failed", "launch_process_start_failed")]
#[case("non_interactive_desktop", "launch_non_interactive_desktop")]
fn remote_launch_diagnostics_publish_only_closed_facts(
    #[case] category: &str,
    #[case] expected: &str,
) {
    let error = HostClientError::Remote {
        code: "input_failed".into(),
        message: "PRIVATE_REMOTE_MESSAGE".into(),
        response: json!({"details": {"launch": {"category": category, "private": "PRIVATE_REMOTE_TOKEN"}, "token": "PRIVATE_REMOTE_TOKEN"}}),
    };
    let value = fatal_error_value(&error);
    assert_eq!(value["error"]["code"], expected);
    assert!(!value.to_string().contains("PRIVATE_"));
}

#[rstest]
#[case("input_failed", json!({"category": "PRIVATE_CATEGORY"}))]
#[case("input_failed", json!(["process_start_failed"]))]
#[case("PRIVATE_CODE", json!({"category": "process_start_failed"}))]
fn unknown_remote_launch_diagnostics_are_not_projected(
    #[case] code: &str,
    #[case] launch: serde_json::Value,
) {
    let error = HostClientError::Remote {
        code: code.into(),
        message: "PRIVATE_MESSAGE".into(),
        response: json!({"details": {"launch": launch}}),
    };
    let value = fatal_error_value(&error);
    assert_eq!(value["error"]["code"], "host_remote_failed");
    assert!(!value.to_string().contains("PRIVATE_"));
}

#[rstest]
fn host_invalid_request_with_launch_details_retains_the_launch_diagnostic() {
    let error = HostClientError::Remote {
        code: "invalid_request".into(),
        message: "PRIVATE_MESSAGE".into(),
        response: json!({"details": {"launch": {"category": "request_invalid"}}}),
    };
    let value = fatal_error_value(&error);
    assert_eq!(value["error"]["code"], "launch_request_invalid");
    assert_eq!(value["error"]["details"]["launch_error"], "invalid_action");
    assert!(!value.to_string().contains("PRIVATE_"));
}

#[rstest]
#[case("completion_unknown", "Do not blindly retry input")]
#[case("stale_observation", "same live task")]
#[case("session_not_found", "Host connection")]
#[case("invalid_request", "start_session is not a Host IPC method")]
#[case("task_authorization_required", "host-ensure only starts")]
#[case("task_authorization_denied", "outside its task authorization")]
#[case("task_authorization_expired", "expired")]
#[case("task_authorization_revoked", "revoked")]
fn remote_lifetime_failures_publish_only_fixed_local_guidance(
    #[case] code: &str,
    #[case] guidance: &str,
) {
    let mut response = json!({"code":code,"details":{"token":"PRIVATE_REMOTE_TOKEN"}});
    if code.starts_with("task_authorization_") {
        response["details"]["launch"] = json!({"category":"process_start_failed"});
    }
    let error = HostClientError::Remote {
        code: code.into(),
        message: "PRIVATE_REMOTE_MESSAGE".into(),
        response,
    };
    let value = fatal_error_value(&error);
    assert_eq!(value["success"], false);
    assert_eq!(value["error"]["code"], code);
    assert!(
        value["error"]["message"]
            .as_str()
            .unwrap()
            .contains(guidance)
    );
    assert!(!value.to_string().contains("PRIVATE_"));
    assert!(value["error"].get("response").is_none());
    assert!(value["error"].get("details").is_none());
}

#[rstest]
#[case(dcc_cua_core::ComputerUseInputState::NotSent, "not_sent")]
#[case(dcc_cua_core::ComputerUseInputState::Sent, "sent")]
#[case(dcc_cua_core::ComputerUseInputState::Unknown, "unknown")]
fn completion_unknown_preserves_only_closed_typed_facts(
    #[case] input: dcc_cua_core::ComputerUseInputState,
    #[case] serialized: &str,
) {
    use dcc_cua_core::{
        ComputerUseCompletionState, ComputerUseErrorDetails, ComputerUseErrorPhase,
    };
    let error = ComputerUseError::new(
        ComputerUseErrorCode::CompletionUnknown,
        "PRIVATE_COMPLETION_MESSAGE\nPRIVATE_SECOND_LINE",
    )
    .with_details(ComputerUseErrorDetails {
        phase: Some(ComputerUseErrorPhase::ActionDispatch),
        launch: Some(dcc_cua_core::ComputerUseLaunchDiagnostic {
            category: dcc_cua_core::ComputerUseLaunchFailureCategory::ProcessStartFailed,
        }),
        action_attempted: Some(true),
        focus_mutation_attempted: Some(false),
        input_sent: Some(input),
        completion: Some(ComputerUseCompletionState::Unknown),
        effect_unknown: Some(true),
        suggested_delivery_mode: Some("PRIVATE_COMPLETION_DETAIL".into()),
        session_remains_active: Some(true),
        ..Default::default()
    });
    let failure = run_command_boundary(|| Err(error.into())).unwrap_err();
    let CommandFailure::Command(line) = failure else {
        panic!("expected command failure")
    };
    let mut output = Vec::new();
    write_error_line(&mut output, &line).unwrap();
    assert_eq!(output.iter().filter(|byte| **byte == b'\n').count(), 1);
    let value: serde_json::Value = serde_json::from_slice(&output).unwrap();
    assert_completion_unknown_guidance(&value);
    assert_eq!(
        value["error"]["details"],
        json!({
            "phase":"action_dispatch", "action_attempted":true,
            "focus_mutation_attempted":false, "input_sent":serialized,
            "completion":"unknown", "effect_unknown":true
        })
    );
    assert!(!line.contains("PRIVATE_"));
}

fn assert_completion_unknown_guidance(value: &serde_json::Value) {
    assert_eq!(value["success"], false);
    assert_eq!(value["error"]["code"], "completion_unknown");
    let guidance = value["error"]["message"].as_str().unwrap();
    for required in [
        "Do not blindly retry input",
        "fresh observation",
        "same exact",
        "actual result",
        "authorized",
        "stale observations",
        "timeout alone",
    ] {
        assert!(
            guidance.contains(required),
            "missing recovery guidance: {required}"
        );
    }
}

#[rstest]
fn completion_unknown_without_facts_matches_remote_guidance_without_invented_state() {
    let typed = ComputerUseError::new(ComputerUseErrorCode::CompletionUnknown, "PRIVATE_TYPED");
    let remote = HostClientError::Remote {
        code: "completion_unknown".into(),
        message: "PRIVATE_REMOTE".into(),
        response: json!({"success":true, "message":"PRIVATE_RESPONSE", "details":{
            "input_sent":"not_sent", "completion":"known", "blind_retry":true,
            "session_remains_active":true, "private":"PRIVATE_DETAIL"
        }}),
    };
    let value = fatal_error_value(&typed);
    assert_completion_unknown_guidance(&value);
    assert_eq!(value, fatal_error_value(&remote));
    assert_eq!(value.as_object().unwrap().len(), 2);
    assert_eq!(value["error"].as_object().unwrap().len(), 2);
    assert!(value["error"].get("details").is_none());
    assert!(!value.to_string().contains("PRIVATE_"));
}

#[rstest]
#[case(ComputerUseErrorCode::CompletionUnknown, "completion_unknown")]
#[case(ComputerUseErrorCode::StaleObservation, "stale_observation")]
#[case(
    ComputerUseErrorCode::FreshObservationRequired,
    "fresh_observation_required"
)]
fn launch_metadata_cannot_override_local_or_remote_lifecycle_guidance(
    #[case] code: ComputerUseErrorCode,
    #[case] wire_code: &str,
) {
    let local = ComputerUseError::new(code, "PRIVATE_LOCAL").with_details(
        dcc_cua_core::ComputerUseErrorDetails {
            launch: Some(dcc_cua_core::ComputerUseLaunchDiagnostic {
                category: dcc_cua_core::ComputerUseLaunchFailureCategory::ProcessStartFailed,
            }),
            ..Default::default()
        },
    );
    let remote = HostClientError::Remote {
        code: wire_code.into(),
        message: "PRIVATE_REMOTE".into(),
        response: json!({"details":{"launch":{"category":"process_start_failed"}}}),
    };
    let value = fatal_error_value(&local);
    assert_eq!(value["error"]["code"], wire_code);
    assert_eq!(value, fatal_error_value(&remote));
    assert!(value["error"].get("details").is_none());
    assert!(!value.to_string().contains("PRIVATE_"));
}

#[rstest]
fn interrupted_launch_never_advises_retrying_the_process_start() {
    let local = ComputerUseError::new(ComputerUseErrorCode::UserInterrupted, "PRIVATE_LOCAL")
        .with_details(dcc_cua_core::ComputerUseErrorDetails {
            launch: Some(dcc_cua_core::ComputerUseLaunchDiagnostic {
                category: dcc_cua_core::ComputerUseLaunchFailureCategory::ProcessStartFailed,
            }),
            ..Default::default()
        });
    let remote = HostClientError::Remote {
        code: "user_interrupted".into(),
        message: "PRIVATE_REMOTE".into(),
        response: json!({"details":{"launch":{"category":"process_start_failed"}}}),
    };
    let local_value = fatal_error_value(&local);
    assert_eq!(local_value["error"]["code"], "user_interrupted");
    for value in [local_value, fatal_error_value(&remote)] {
        assert_eq!(value["error"]["message"], PUBLIC_FAILURE_MESSAGE);
        assert!(value["error"].get("details").is_none());
        assert!(!value.to_string().contains("PRIVATE_"));
    }
}

#[rstest]
fn completion_unknown_ignores_unrelated_typed_details_without_filling_missing_facts() {
    let error = ComputerUseError::new(ComputerUseErrorCode::CompletionUnknown, "PRIVATE_TYPED")
        .with_details(dcc_cua_core::ComputerUseErrorDetails {
            suggested_delivery_mode: Some("PRIVATE_DETAIL".into()),
            timed_out: Some(true),
            session_remains_active: Some(false),
            ..Default::default()
        });
    let value = fatal_error_value(&error);
    assert_completion_unknown_guidance(&value);
    assert!(value["error"].get("details").is_none());
    assert!(!value.to_string().contains("PRIVATE_"));
}

#[rstest]
#[case("CompletionUnknown")]
#[case("completion_unknown.extra")]
#[case("completion_unknown\nPRIVATE_CODE")]
fn near_match_completion_codes_remain_generic_remote_failures(#[case] code: &str) {
    let error = HostClientError::Remote {
        code: code.into(),
        message: "PRIVATE_MESSAGE".into(),
        response: json!({"code":"completion_unknown","details":"PRIVATE_DETAIL"}),
    };
    let value = fatal_error_value(&error);
    assert_eq!(
        value,
        json!({"success":false,"error":{"code":"host_remote_failed","message":PUBLIC_FAILURE_MESSAGE}})
    );
}

#[rstest]
fn transport_timeout_and_known_input_failure_are_not_completion_unknown() {
    let remote = HostClientError::Timeout { timeout_ms: 1 };
    assert_eq!(fatal_error_value(&remote)["error"]["code"], "host_timeout");
    let typed = ComputerUseError::new(ComputerUseErrorCode::InputFailed, "PRIVATE_MESSAGE")
        .with_details(dcc_cua_core::ComputerUseErrorDetails {
            phase: Some(dcc_cua_core::ComputerUseErrorPhase::PreDispatch),
            input_sent: Some(dcc_cua_core::ComputerUseInputState::NotSent),
            timed_out: Some(true),
            ..Default::default()
        });
    assert_eq!(
        fatal_error_value(&typed),
        json!({"success":false,"error":{"code":"input_failed","message":PUBLIC_FAILURE_MESSAGE}})
    );
}

#[rstest]
#[case("mcp-server")]
#[case("host-jsonl")]
#[case("host")]
fn completion_guidance_does_not_change_persistent_protocol_output_boundaries(
    #[case] command: &str,
) {
    assert!(
        terminal_error_output(&[OsString::from(command)]) == TerminalErrorOutput::ProtocolNative
    );
}

#[rstest]
fn completion_unknown_guidance_precedes_unrelated_capture_proof() {
    use dcc_cua_core::{
        ComputerUseCaptureDiagnostic, ComputerUseCaptureReason, ComputerUseCaptureStage,
        ComputerUseCompletionState, ComputerUseErrorDetails, ComputerUseErrorPhase,
        ComputerUseInputState,
    };
    let error = ComputerUseError::new(ComputerUseErrorCode::CompletionUnknown, "PRIVATE_MESSAGE")
        .with_details(ComputerUseErrorDetails {
            phase: Some(ComputerUseErrorPhase::ActivationDispatch),
            action_attempted: Some(false),
            focus_mutation_attempted: Some(true),
            input_sent: Some(ComputerUseInputState::NotSent),
            completion: Some(ComputerUseCompletionState::Unknown),
            effect_unknown: Some(true),
            capture: Some(ComputerUseCaptureDiagnostic {
                stage: ComputerUseCaptureStage::VisibleDesktopProof,
                reason: ComputerUseCaptureReason::RootOverlap,
                target_process_id: 42,
                target_window_handle: 77,
                target_bounds: None,
                blocker_process_id: None,
                blocker_window_handle: None,
                blocker_bounds: None,
                cloaked: None,
                os_error: None,
                root_bounds_failure: None,
                desktop_target_failure: None,
            }),
            suggested_delivery_mode: Some("PRIVATE_DETAIL".into()),
            ..Default::default()
        });
    let value = fatal_error_value(&error);
    assert_completion_unknown_guidance(&value);
    assert_eq!(
        value["error"]["details"],
        json!({
            "phase":"activation_dispatch", "action_attempted":false,
            "focus_mutation_attempted":true, "input_sent":"not_sent",
            "completion":"unknown", "effect_unknown":true
        })
    );
    assert!(!value.to_string().contains("PRIVATE_"));
}

#[rstest]
fn unsupported_action_high_confidence_projects_observation_center_and_pixel_click_fallback() {
    use dcc_cua_core::{
        BoundsConfidence, ComputerUseErrorDetails, ObservationPoint, ObservationRect,
    };
    let error = ComputerUseError::new(
        ComputerUseErrorCode::UnsupportedAction,
        "PRIVATE_ELEMENT_TEXT click requires InvokePattern",
    )
    .with_details(ComputerUseErrorDetails {
        bounds_observation: Some(ObservationRect {
            x: 100.0,
            y: 200.0,
            width: 160.0,
            height: 40.0,
        }),
        center_observation: Some(ObservationPoint { x: 180.0, y: 220.0 }),
        observation_width: Some(1280),
        observation_height: Some(720),
        bounds_confidence: Some(BoundsConfidence::High),
        bounds_coordinate_mismatch: Some(false),
        suggested_fallback: Some("pixel_click".into()),
        ..Default::default()
    });

    let value = fatal_error_value(&error);

    assert_eq!(value["success"], false);
    assert_eq!(value["error"]["code"], "unsupported_action");
    assert_eq!(
        value["error"]["details"],
        json!({
            "bounds_observation": {"x": 100.0, "y": 200.0, "width": 160.0, "height": 40.0},
            "center_observation": {"x": 180.0, "y": 220.0},
            "observation_width": 1280,
            "observation_height": 720,
            "bounds_confidence": "high",
            "bounds_coordinate_mismatch": false,
            "suggested_fallback": "pixel_click",
        })
    );
    assert!(!value.to_string().contains("PRIVATE_"));
}

#[rstest]
fn unsupported_action_low_confidence_omits_pixel_click_fallback_even_if_set() {
    use dcc_cua_core::{
        BoundsConfidence, ComputerUseErrorDetails, ObservationPoint, ObservationRect,
    };
    let error = ComputerUseError::new(
        ComputerUseErrorCode::UnsupportedAction,
        "PRIVATE_ELEMENT_TEXT click requires InvokePattern",
    )
    .with_details(ComputerUseErrorDetails {
        bounds_observation: Some(ObservationRect {
            x: 300.0,
            y: 400.0,
            width: 200.0,
            height: 60.0,
        }),
        center_observation: Some(ObservationPoint { x: 400.0, y: 430.0 }),
        observation_width: Some(1000),
        observation_height: Some(800),
        bounds_confidence: Some(BoundsConfidence::Low),
        bounds_coordinate_mismatch: Some(true),
        bounds_estimated_scale: Some(1.5),
        // Even if a caller somehow sets suggested_fallback, low confidence must drop it.
        suggested_fallback: Some("pixel_click".into()),
        ..Default::default()
    });

    let value = fatal_error_value(&error);

    assert_eq!(value["success"], false);
    assert_eq!(value["error"]["code"], "unsupported_action");
    assert_eq!(value["error"]["details"]["bounds_confidence"], "low");
    assert_eq!(
        value["error"]["details"]["bounds_coordinate_mismatch"],
        true
    );
    assert_eq!(value["error"]["details"]["bounds_estimated_scale"], 1.5);
    assert_eq!(
        value["error"]["details"]["center_observation"],
        json!({"x": 400.0, "y": 430.0})
    );
    assert!(
        value["error"]["details"]
            .get("suggested_fallback")
            .is_none()
    );
    assert!(!value.to_string().contains("PRIVATE_"));
}

#[rstest]
fn unsupported_action_preserves_fresh_observation_flag_and_message_guidance() {
    use dcc_cua_core::{
        BoundsConfidence, ComputerUseErrorDetails, ObservationPoint, ObservationRect,
    };
    let error = ComputerUseError::new(
        ComputerUseErrorCode::UnsupportedAction,
        "PRIVATE_ELEMENT_TEXT",
    )
    .with_details(ComputerUseErrorDetails {
        bounds_observation: Some(ObservationRect {
            x: 100.0,
            y: 200.0,
            width: 160.0,
            height: 40.0,
        }),
        center_observation: Some(ObservationPoint { x: 180.0, y: 220.0 }),
        observation_width: Some(1280),
        observation_height: Some(720),
        bounds_confidence: Some(BoundsConfidence::High),
        bounds_coordinate_mismatch: Some(false),
        suggested_fallback: Some("pixel_click".into()),
        fresh_observation_required: Some(true),
        ..Default::default()
    });

    let value = fatal_error_value(&error);
    assert_eq!(
        value["error"]["details"]["fresh_observation_required"],
        json!(true)
    );
    let message = value["error"]["message"].as_str().unwrap();
    assert!(message.contains("fresh snapshot"));
    assert!(message.contains("recheck"));
    assert!(!message.contains("PRIVATE_"));
}

#[rstest]
fn unsupported_action_drops_stale_pixel_click_suggestion_for_out_of_image_center() {
    use dcc_cua_core::{
        BoundsConfidence, ComputerUseErrorDetails, ObservationPoint, ObservationRect,
    };
    let error = ComputerUseError::new(
        ComputerUseErrorCode::UnsupportedAction,
        "PRIVATE_ELEMENT_TEXT",
    )
    .with_details(ComputerUseErrorDetails {
        bounds_observation: Some(ObservationRect {
            x: -15.0,
            y: 200.0,
            width: 20.0,
            height: 60.0,
        }),
        center_observation: Some(ObservationPoint { x: -5.0, y: 230.0 }),
        observation_width: Some(1000),
        observation_height: Some(800),
        bounds_confidence: Some(BoundsConfidence::High),
        bounds_coordinate_mismatch: Some(false),
        suggested_fallback: Some("pixel_click".into()),
        ..Default::default()
    });

    let value = fatal_error_value(&error);
    assert_eq!(
        value["error"]["details"]["center_observation"],
        json!({"x": -5.0, "y": 230.0}),
        "raw center stays for diagnosis"
    );
    assert_eq!(
        value["error"]["details"]["bounds_observation"],
        json!({"x": -15.0, "y": 200.0, "width": 20.0, "height": 60.0})
    );
    assert!(
        value["error"]["details"]
            .get("suggested_fallback")
            .is_none()
    );
}

#[rstest]
fn termination_failures_distinguish_all_four_categories_without_widening_scope() {
    use dcc_cua_core::ComputerUseTerminationFailureCategory;

    let cases = [
        (
            ComputerUseErrorCode::ForeignProcessTerminationDenied,
            ComputerUseTerminationFailureCategory::OwnershipDenied,
            None,
            "foreign_process_termination_denied",
            "ownership_denied",
        ),
        (
            ComputerUseErrorCode::AmbiguousWindowSelector,
            ComputerUseTerminationFailureCategory::SelectorAmbiguous,
            Some(2),
            "ambiguous_window_selector",
            "selector_ambiguous",
        ),
        (
            ComputerUseErrorCode::MissingWindow,
            ComputerUseTerminationFailureCategory::TargetDisappeared,
            None,
            "missing_window",
            "target_disappeared",
        ),
        (
            ComputerUseErrorCode::InputFailed,
            ComputerUseTerminationFailureCategory::TerminationFailed,
            None,
            "input_failed",
            "termination_failed",
        ),
    ];

    for (code, category, matched_count, expected_code, expected_category) in cases {
        let error = ComputerUseError::new(code, "PRIVATE_PATH_MUST_NOT_LEAK")
            .with_termination_diagnostic(category, matched_count);
        let value = fatal_error_value(&error);
        assert_eq!(value["success"], false);
        assert_eq!(value["error"]["code"], expected_code);
        assert_eq!(value["error"]["details"]["category"], expected_category);
        assert_eq!(value["error"]["details"]["widen_scope_recommended"], false);
        assert!(
            value["error"]["details"]["recheck_required"]
                .as_array()
                .is_some_and(|items| !items.is_empty()),
            "must report conditions to re-verify: {value}"
        );
        let hint = value["error"]["details"]["recovery_hint"]
            .as_str()
            .expect("recovery hint string");
        assert!(hint.contains("do not widen") || hint.contains("Do not widen"));
        assert!(!value.to_string().contains("PRIVATE_PATH_MUST_NOT_LEAK"));
        if let Some(count) = matched_count {
            assert_eq!(value["error"]["details"]["matched_window_count"], count);
        }
    }

    // Bare codes without attached details still classify clearly.
    let bare_ownership = fatal_error_value(&ComputerUseError::new(
        ComputerUseErrorCode::ForeignProcessTerminationDenied,
        "denied",
    ));
    assert_eq!(
        bare_ownership["error"]["code"],
        "foreign_process_termination_denied"
    );
    assert_eq!(
        bare_ownership["error"]["details"]["category"],
        "ownership_denied"
    );

    let bare_ambiguous = fatal_error_value(&ComputerUseError::new(
        ComputerUseErrorCode::AmbiguousWindowSelector,
        "ambiguous",
    ));
    assert_eq!(bare_ambiguous["error"]["code"], "ambiguous_window_selector");
    assert_eq!(
        bare_ambiguous["error"]["details"]["category"],
        "selector_ambiguous"
    );
}
