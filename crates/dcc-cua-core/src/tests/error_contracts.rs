use std::future::pending;
use std::time::Duration;

use rstest::rstest;
use serde_json::json;

use super::test_window_target;
use crate::policy::{ensure_tool_ok, map_driver_error};
#[cfg(windows)]
use crate::runtime::map_windows_window_mutation_error;
use crate::runtime::{
    action_dispatch_completion_unknown, activation_completion_unknown, await_input_call,
    input_backend_rejection_result,
};
use crate::{
    ComputerUseCompletionState, ComputerUseError, ComputerUseErrorCode, ComputerUseInputState,
    ComputerUseToolStatus,
};

fn foreground_activation_core_fixture() -> crate::ComputerUseForegroundActivationDiagnostic {
    serde_json::from_value(json!({
        "caller_process_id":101,"caller_thread_id":102,
        "target":{"process_id":42,"window_handle":77},
        "target_thread_id":43,"target_root_window_handle":77,"target_owner_window_handle":0,
        "initial_foreground":{"process_id":99,"window_handle":100},
        "final_foreground":{"process_id":99,"window_handle":100},
        "attempts":[{"phase":"restore_window","api_return":1},
            {"phase":"initial_foreground_request","api_return":0},
            {"phase":"non_topmost_raise","api_return":0,"os_error":5},
            {"phase":"detach_target_input","api_return":0,"related_thread_id":43,"os_error":87},
            {"phase":"detach_foreground_input","api_return":1,"related_thread_id":103},
            {"phase":"restore_target_frame","api_return":0,"os_error":5}],
        "foreground_poll_count":20
    }))
    .unwrap()
}

#[rstest]
fn foreground_activation_core_details_roundtrip_and_legacy_none_omission() {
    let diagnostic = foreground_activation_core_fixture();
    let details = crate::ComputerUseErrorDetails {
        foreground_activation: Some(diagnostic.clone()),
        ..Default::default()
    };
    let value = serde_json::to_value(details).unwrap();
    let recovered: crate::ComputerUseErrorDetails = serde_json::from_value(value.clone()).unwrap();
    assert_eq!(recovered.foreground_activation, Some(diagnostic));
    assert_eq!(
        value["foreground_activation"]["attempts"][4].get("os_error"),
        None
    );
    assert_eq!(
        value["foreground_activation"]["attempts"][0]["phase"],
        "restore_window"
    );
    assert_eq!(
        value["foreground_activation"]["attempts"][5]["phase"],
        "restore_target_frame"
    );
    let legacy: crate::ComputerUseErrorDetails = serde_json::from_value(json!({})).unwrap();
    assert!(legacy.foreground_activation.is_none());
    assert!(
        serde_json::to_value(legacy)
            .unwrap()
            .get("foreground_activation")
            .is_none()
    );
}

#[rstest]
#[case("too_many_attempts")]
#[case("too_many_polls")]
#[case("unknown_phase")]
#[case("foreign_content")]
fn foreground_activation_core_contract_refuses_unbounded_or_open_metadata(#[case] variant: &str) {
    let mut value = serde_json::to_value(foreground_activation_core_fixture()).unwrap();
    match variant {
        "too_many_attempts" => value["attempts"] = json!(vec![value["attempts"][0].clone(); 17]),
        "too_many_polls" => value["foreground_poll_count"] = json!(21),
        "unknown_phase" => value["attempts"][0]["phase"] = json!("PRIVATE_BACKEND_MESSAGE"),
        "foreign_content" => value["window_title"] = json!("PRIVATE_TITLE"),
        _ => unreachable!(),
    }
    assert!(
        serde_json::from_value::<crate::ComputerUseForegroundActivationDiagnostic>(value).is_err()
    );
}

#[cfg(windows)]
#[rstest]
fn interactive_desktop_recovery_details_survive_windows_gate_mapping() {
    use dcc_cua_platform_windows::{
        InteractiveDesktopCompletionState, InteractiveDesktopErrorPhase,
        InteractiveDesktopInputState, InteractiveDesktopRecoveryDetails, UiaError,
    };

    let pre_dispatch = map_windows_window_mutation_error(
        "validate drag target",
        UiaError::InteractiveDesktopUnavailable {
            stage: "foreground_drag_after_cursor_glide".into(),
            reason: "secure desktop".into(),
            recovery: Some(InteractiveDesktopRecoveryDetails {
                phase: Some(InteractiveDesktopErrorPhase::PreDispatch),
                action_attempted: Some(false),
                input_sent: Some(InteractiveDesktopInputState::NotSent),
                completion: Some(InteractiveDesktopCompletionState::Known),
                local_session_invalidated: None,
                session_remains_active: None,
                automatic_input: Some(false),
                blind_retry: Some(false),
                fresh_observation_required: Some(true),
                ..Default::default()
            }),
        },
    );
    let details = pre_dispatch
        .details
        .expect("pre-dispatch recovery details must survive mapping");
    assert_eq!(
        details.phase,
        Some(crate::ComputerUseErrorPhase::PreDispatch)
    );
    assert_eq!(details.action_attempted, Some(false));
    assert_eq!(details.input_sent, Some(ComputerUseInputState::NotSent));
    assert_eq!(details.completion, Some(ComputerUseCompletionState::Known));
    assert_eq!(details.local_session_invalidated, None);
    assert_eq!(details.session_remains_active, None);
    assert_eq!(details.automatic_input, Some(false));
    assert_eq!(details.blind_retry, Some(false));
    assert_eq!(details.fresh_observation_required, Some(true));

    let without_recovery = map_windows_window_mutation_error(
        "validate drag target",
        UiaError::InteractiveDesktopUnavailable {
            stage: "foreground_drag_after_cursor_glide".into(),
            reason: "secure desktop".into(),
            recovery: None,
        },
    );
    assert!(
        without_recovery.details.is_none(),
        "reverse mapper must not fabricate recovery details when none were carried"
    );

    let post_alt_tap = crate::runtime::map_windows_foreground_click_error(
        dcc_cua_platform_windows::WindowsForegroundClickError::Activation {
            attempts: 1,
            foreground: None,
            source: UiaError::InteractiveDesktopUnavailable {
                stage: "foreground_click_after_cursor_glide".into(),
                reason: "secure desktop".into(),
                recovery: Some(InteractiveDesktopRecoveryDetails {
                    phase: Some(InteractiveDesktopErrorPhase::ActivationDispatch),
                    action_attempted: Some(false),
                    focus_mutation_attempted: Some(true),
                    input_sent: Some(InteractiveDesktopInputState::Sent),
                    completion: Some(InteractiveDesktopCompletionState::Unknown),
                    effect_unknown: Some(true),
                    automatic_input: Some(false),
                    blind_retry: Some(false),
                    fresh_observation_required: Some(true),
                    ..Default::default()
                }),
            },
        },
    );
    let post_details = post_alt_tap
        .details
        .expect("post-alt-tap click error must preserve details");
    assert_eq!(
        post_details.phase,
        Some(crate::ComputerUseErrorPhase::ActivationDispatch)
    );
    assert_eq!(post_details.input_sent, Some(ComputerUseInputState::Sent));
    assert_eq!(
        post_details.completion,
        Some(ComputerUseCompletionState::Unknown)
    );
    assert_eq!(post_details.effect_unknown, Some(true));
    assert_eq!(post_details.blind_retry, Some(false));
    assert_eq!(post_details.fresh_observation_required, Some(true));

    let carried_drag = crate::runtime::map_windows_gate_error_with_prior_input(
        "validate the exact Windows target before drag input",
        UiaError::InteractiveDesktopUnavailable {
            stage: "foreground_drag_after_cursor_glide".into(),
            reason: "secure desktop".into(),
            recovery: Some(InteractiveDesktopRecoveryDetails {
                phase: Some(InteractiveDesktopErrorPhase::PreDispatch),
                action_attempted: Some(false),
                input_sent: Some(InteractiveDesktopInputState::NotSent),
                completion: Some(InteractiveDesktopCompletionState::Known),
                automatic_input: Some(false),
                blind_retry: Some(false),
                fresh_observation_required: Some(true),
                ..Default::default()
            }),
        },
        true,
    );
    let carried_details = carried_drag
        .details
        .expect("drag gate after prior Alt-tap must preserve details");
    assert_eq!(
        carried_details.phase,
        Some(crate::ComputerUseErrorPhase::ActivationDispatch)
    );
    assert_eq!(carried_details.action_attempted, Some(false));
    assert_eq!(carried_details.focus_mutation_attempted, Some(true));
    assert_eq!(
        carried_details.input_sent,
        Some(ComputerUseInputState::Sent)
    );
    assert_eq!(
        carried_details.completion,
        Some(ComputerUseCompletionState::Unknown)
    );
    assert_eq!(carried_details.effect_unknown, Some(true));
    assert_eq!(carried_details.blind_retry, Some(false));
    assert_eq!(carried_details.fresh_observation_required, Some(true));

    let post_input_refusal = map_windows_window_mutation_error(
        "activate exact target",
        dcc_cua_platform_windows::mark_post_input_desktop_unavailable(
            UiaError::ForegroundActivationRefused {
                reason: "target lost focus after alt tap".into(),
                background_delivery_viable: true,
                suggested_delivery_mode: Some("background".into()),
                diagnostic: None,
            },
        ),
    );
    assert_eq!(
        post_input_refusal.code,
        ComputerUseErrorCode::ForegroundActivationRefused
    );
    let refusal_details = post_input_refusal
        .details
        .as_ref()
        .expect("post-input refusal must preserve details");
    assert_eq!(
        refusal_details.phase,
        Some(crate::ComputerUseErrorPhase::ActivationDispatch)
    );
    assert_eq!(
        refusal_details.input_sent,
        Some(ComputerUseInputState::Sent)
    );
    assert_eq!(
        refusal_details.completion,
        Some(ComputerUseCompletionState::Unknown)
    );
    assert_eq!(refusal_details.effect_unknown, Some(true));
    assert_eq!(refusal_details.background_delivery_viable, Some(true));
    assert_eq!(
        refusal_details.suggested_delivery_mode.as_deref(),
        Some("background")
    );

    let post_dispatch_move = crate::interactive_desktop::mark_post_dispatch_known_error(
        ComputerUseError::new(
            ComputerUseErrorCode::InteractiveDesktopUnavailable,
            "desktop disconnected after cursor move",
        )
        .with_details(crate::ComputerUseErrorDetails {
            phase: Some(crate::ComputerUseErrorPhase::PreDispatch),
            action_attempted: Some(false),
            input_sent: Some(ComputerUseInputState::NotSent),
            completion: Some(ComputerUseCompletionState::Known),
            local_session_invalidated: Some(false),
            session_remains_active: Some(true),
            automatic_input: Some(false),
            blind_retry: Some(false),
            fresh_observation_required: Some(true),
            ..Default::default()
        }),
    );
    let move_details = post_dispatch_move
        .details
        .expect("post-dispatch move_cursor details");
    assert_eq!(
        move_details.phase,
        Some(crate::ComputerUseErrorPhase::ActionDispatch)
    );
    assert_eq!(move_details.action_attempted, Some(true));
    assert_eq!(move_details.input_sent, Some(ComputerUseInputState::Sent));
    assert_eq!(
        move_details.completion,
        Some(ComputerUseCompletionState::Known)
    );
    assert_eq!(move_details.session_remains_active, Some(true));
    assert_eq!(move_details.local_session_invalidated, Some(false));
    assert_eq!(move_details.blind_retry, Some(false));
    assert_eq!(move_details.fresh_observation_required, Some(true));

    assert!(matches!(
        crate::interactive_desktop::mark_post_input_interrupt(&Ok(true)),
        UiaError::PostInput(source) if matches!(*source, UiaError::UserInterrupted)
    ));
    assert!(matches!(
        crate::interactive_desktop::mark_post_input_interrupt(&Err(
            UiaError::PostInput(Box::new(UiaError::TargetMinimized("minimized".into())))
        )),
        UiaError::PostInput(source) if matches!(*source, UiaError::UserInterrupted)
    ));
    assert!(matches!(
        crate::interactive_desktop::mark_post_input_interrupt(&Err(
            UiaError::InteractiveDesktopUnavailable {
                stage: "explicit_activation".into(),
                reason: "locked".into(),
                recovery: Some(InteractiveDesktopRecoveryDetails {
                    input_sent: Some(InteractiveDesktopInputState::Sent),
                    ..Default::default()
                }),
            }
        )),
        UiaError::PostInput(source) if matches!(*source, UiaError::UserInterrupted)
    ));
    assert!(matches!(
        crate::interactive_desktop::mark_post_input_interrupt(&Ok(false)),
        UiaError::UserInterrupted
    ));

    let post_semantic = crate::interactive_desktop::mark_error_after_input(
        crate::semantic_root_activation::with_semantic_root_activation_diagnostic(
            post_input_refusal,
            foreground_activation_core_fixture(),
        ),
    );
    let semantic_details = post_semantic
        .details
        .expect("semantic-root recovery failure must keep details");
    assert!(semantic_details.foreground_activation.is_some());
    assert_eq!(
        semantic_details.input_sent,
        Some(ComputerUseInputState::Sent)
    );
    assert_eq!(
        semantic_details.completion,
        Some(ComputerUseCompletionState::Unknown)
    );
    assert_eq!(semantic_details.effect_unknown, Some(true));
}

#[cfg(windows)]
#[rstest]
fn native_activation_probe_failure_remains_input_failed_without_granting_input() {
    let value = json!({
        "role":"foreground","phase":"before_input_attachment",
        "elapsed_micros":1000234,"timeout_ms":1000,"os_error":1460
    });
    let native: dcc_cua_protocol::activation_probe::ActivationProbeDiagnostic =
        serde_json::from_value(value.clone()).unwrap();
    let mapped = map_windows_window_mutation_error(
        "activate exact target",
        dcc_cua_platform_windows::UiaError::ActivationProbeFailed(native),
    );
    assert_eq!(mapped.code, ComputerUseErrorCode::InputFailed);
    assert!(
        mapped
            .message
            .contains("did not answer the bounded activation responsiveness probe")
    );
    let details = mapped
        .details
        .expect("typed refusal must carry measurements");
    assert_eq!(
        serde_json::to_value(details.activation_probe.unwrap()).unwrap(),
        value
    );
    assert_eq!(details.action_attempted, None);
    assert_eq!(details.input_sent, None);
    assert_eq!(details.foreground_activation, None);
    assert_eq!(details.background_delivery_viable, None);
}

#[rstest]
fn activation_probe_details_roundtrip_and_legacy_none_omission() {
    let value = json!({
        "role":"target","phase":"final_synchronization",
        "elapsed_micros":999999,"timeout_ms":1000,"os_error":0
    });
    let diagnostic: dcc_cua_protocol::activation_probe::ActivationProbeDiagnostic =
        serde_json::from_value(value.clone()).unwrap();
    let details = crate::ComputerUseErrorDetails {
        activation_probe: Some(diagnostic),
        ..Default::default()
    };
    let encoded = serde_json::to_value(details).unwrap();
    assert_eq!(encoded["activation_probe"], value);
    assert_eq!(encoded.as_object().unwrap().len(), 1);
    assert!(
        crate::ComputerUseErrorDetails::default()
            .activation_probe
            .is_none()
    );
}

#[cfg(windows)]
#[rstest]
fn foreground_activation_native_error_mapping_preserves_exact_numeric_diagnostic() {
    let expected = serde_json::to_value(foreground_activation_core_fixture()).unwrap();
    let native = serde_json::from_value::<
        dcc_cua_platform_windows::WindowsForegroundActivationDiagnostic,
    >(expected.clone())
    .unwrap();
    let error = map_windows_window_mutation_error(
        "activate exact target",
        dcc_cua_platform_windows::UiaError::ForegroundActivationRefused {
            reason: "actual foreground refusal".into(),
            background_delivery_viable: true,
            suggested_delivery_mode: Some("background".into()),
            diagnostic: Some(Box::new(native)),
        },
    );
    assert_eq!(
        error.code,
        ComputerUseErrorCode::ForegroundActivationRefused
    );
    let details = error.details.unwrap();
    assert_eq!(
        serde_json::to_value(details.foreground_activation.unwrap()).unwrap(),
        expected
    );
    assert_eq!(details.background_delivery_viable, Some(true));
}

#[cfg(windows)]
#[rstest]
fn queued_foreground_activation_phase_survives_native_mapping_and_core_roundtrip() {
    let mut expected = serde_json::to_value(foreground_activation_core_fixture()).unwrap();
    expected["attempts"].as_array_mut().unwrap().push(json!({
        "phase": "queued_show_window_request", "api_return": 1
    }));
    let native = serde_json::from_value::<
        dcc_cua_platform_windows::WindowsForegroundActivationDiagnostic,
    >(expected.clone())
    .expect("the native contract must admit the bounded queued activation phase");
    let error = map_windows_window_mutation_error(
        "activate exact target",
        dcc_cua_platform_windows::UiaError::ForegroundActivationRefused {
            reason: "queued request did not make the exact target foreground".into(),
            background_delivery_viable: true,
            suggested_delivery_mode: Some("background".into()),
            diagnostic: Some(Box::new(native)),
        },
    );
    let mapped = error.details.unwrap().foreground_activation.unwrap();
    let encoded = serde_json::to_value(&mapped).unwrap();
    assert_eq!(encoded, expected);
    assert_eq!(
        serde_json::from_value::<crate::ComputerUseForegroundActivationDiagnostic>(encoded)
            .unwrap(),
        mapped
    );
}

#[cfg(windows)]
#[rstest]
#[case("unavailable_context")]
#[case("stale_context")]
#[case("prerequisite_rejected")]
#[case("not_focusable")]
#[case("provider_rejected")]
#[case("dispatch_unknown")]
#[case("foreground_refused")]
#[case("postcondition_failed")]
#[case("activated")]
fn semantic_root_activation_diagnostic_is_lossless_without_a_fabricated_native_bool(
    #[case] status: &str,
) {
    let mut expected = serde_json::to_value(foreground_activation_core_fixture()).unwrap();
    let api_attempts = expected["attempts"].clone();
    expected["semantic_root_focus"] = json!({
        "status":status,"focus_attempted":true,"provider_completed":false,
        "foreground_observed":null
    });
    let native = serde_json::from_value::<
        dcc_cua_platform_windows::WindowsForegroundActivationDiagnostic,
    >(expected.clone())
    .unwrap();
    let error = map_windows_window_mutation_error(
        "activate exact target",
        dcc_cua_platform_windows::UiaError::ForegroundActivationRefused {
            reason: "original native refusal".into(),
            background_delivery_viable: true,
            suggested_delivery_mode: Some("background".into()),
            diagnostic: Some(Box::new(native)),
        },
    );
    let mapped = error.details.unwrap().foreground_activation.unwrap();
    let value = serde_json::to_value(&mapped).unwrap();
    assert_eq!(value, expected);
    assert_eq!(value["attempts"], api_attempts);
    assert_eq!(value["semantic_root_focus"].get("api_return"), None);
    assert_eq!(
        serde_json::from_value::<crate::ComputerUseForegroundActivationDiagnostic>(value).unwrap(),
        mapped
    );
}

#[cfg(windows)]
#[rstest]
#[case(0_u64, Some(0_u32))]
#[case(0_u64, Some(87_u32))]
#[case(0x8000_0001_u64, None)]
fn native_attached_focus_raw_hwnd_survives_mapping_without_a_bool(
    #[case] previous: u64,
    #[case] last_error: Option<u32>,
) {
    let mut expected = serde_json::to_value(foreground_activation_core_fixture()).unwrap();
    let attempts = expected["attempts"].clone();
    expected["attached_focus"] = json!({
        "previous_focus_window_handle":previous,"last_error_on_null":last_error,
        "foreground_observed":false
    });
    let native = serde_json::from_value::<
        dcc_cua_platform_windows::WindowsForegroundActivationDiagnostic,
    >(expected.clone())
    .expect("native attached-focus HWND contract must be represented");
    let error = map_windows_window_mutation_error(
        "activate exact target",
        dcc_cua_platform_windows::UiaError::ForegroundActivationRefused {
            reason: "actual foreground refusal".into(),
            background_delivery_viable: true,
            suggested_delivery_mode: Some("background".into()),
            diagnostic: Some(Box::new(native)),
        },
    );
    assert_eq!(
        error.code,
        ComputerUseErrorCode::ForegroundActivationRefused
    );
    let diagnostic = error.details.unwrap().foreground_activation.unwrap();
    let encoded = serde_json::to_value(&diagnostic).unwrap();
    assert_eq!(encoded, expected);
    assert_eq!(encoded["attempts"], attempts);
    assert!(encoded["attached_focus"].get("api_return").is_none());
    assert!(encoded["attached_focus"].get("success").is_none());
    assert_eq!(
        serde_json::from_value::<crate::ComputerUseForegroundActivationDiagnostic>(encoded)
            .unwrap(),
        diagnostic
    );
}

#[cfg(windows)]
#[rstest]
fn native_attached_focus_stop_gate_preserves_typed_stop_without_dispatch() {
    for variant in ["ready", "stopped_before", "stopped_during"] {
        let generation = std::cell::Cell::new(if variant == "stopped_before" { 8 } else { 7 });
        let calls = std::cell::Cell::new(0);
        let result = crate::runtime::windows_activation_stop_gate(
            7,
            || generation.get(),
            || {
                calls.set(calls.get() + 1);
                if variant == "stopped_during" {
                    generation.set(8);
                }
                Ok(())
            },
        );
        assert_eq!(calls.get(), if variant == "stopped_before" { 0 } else { 1 });
        if variant == "ready" {
            assert!(result.is_ok());
        } else {
            let error = map_windows_window_mutation_error("activation gate", result.unwrap_err());
            assert_eq!(error.code, ComputerUseErrorCode::UserInterrupted);
        }
    }
}

#[rstest]
fn capture_diagnostic_contract_rejects_arbitrary_reason_and_stage_strings() {
    let mut value = json!({
        "stage": "visible_desktop_proof",
        "reason": "root_overlap",
        "target_process_id": 42,
        "target_window_handle": 77,
        "blocker_window_handle": 91,
    });
    let diagnostic: crate::ComputerUseCaptureDiagnostic =
        serde_json::from_value(value.clone()).expect("closed metadata contract");
    assert_eq!(
        diagnostic.reason,
        crate::ComputerUseCaptureReason::RootOverlap
    );
    value["reason"] = json!("PRIVATE_FOREIGN_WINDOW_TEXT");
    assert!(serde_json::from_value::<crate::ComputerUseCaptureDiagnostic>(value.clone()).is_err());
    value["reason"] = json!("root_overlap");
    value["stage"] = json!("PRIVATE_BACKEND_ERROR");
    assert!(serde_json::from_value::<crate::ComputerUseCaptureDiagnostic>(value).is_err());
}

#[cfg(windows)]
#[rstest]
#[case(dcc_cua_platform_windows::RootBoundsClass::Positive, "positive")]
#[case(dcc_cua_platform_windows::RootBoundsClass::ZeroArea, "zero_area")]
#[case(dcc_cua_platform_windows::RootBoundsClass::Inverted, "inverted")]
#[case(dcc_cua_platform_windows::RootBoundsClass::Overflow, "overflow")]
fn root_bounds_failure_native_to_public_mapping_is_lossless(
    #[case] classification: dcc_cua_platform_windows::RootBoundsClass,
    #[case] name: &str,
) {
    use dcc_cua_platform_windows::{RootBoundsFailureDiagnostic, RootBoundsRole};
    let native = RootBoundsFailureDiagnostic {
        root_role: RootBoundsRole::AboveTargetRoot,
        proof_target_root_window_handle: 77,
        dwm_raw_rect_edges: [10, 20, 10, 30],
        dwm_classification: classification,
        visible: true,
        cloaked: Some(0),
        win32_read_after_dwm_rejection: true,
        win32_raw_rect_edges: Some([10, 20, 30, 40]),
        win32_classification: Some(classification),
        win32_os_error: None,
        zero_area_status_mismatch: Some(true),
    };
    let public = crate::runtime::map_root_bounds_failure(native);
    let encoded = serde_json::to_value(public).unwrap();
    assert_eq!(encoded, serde_json::to_value(native).unwrap());
    assert_eq!(encoded["dwm_classification"], name);
    assert_eq!(
        serde_json::from_value::<crate::ComputerUseRootBoundsFailureDiagnostic>(encoded).unwrap(),
        public
    );
}

#[rstest]
#[case("root_role", json!("PRIVATE_TITLE"))]
#[case("dwm_classification", json!("PRIVATE_ERROR"))]
#[case("win32_classification", json!("PRIVATE_ERROR"))]
#[case("dwm_raw_rect_edges", json!([0, 0, 1]))]
#[case("win32_raw_rect_edges", json!([0, 0, 1, 2, 3]))]
#[case("visible", json!("true"))]
fn root_bounds_failure_contract_has_only_closed_types(
    #[case] field: &str,
    #[case] invalid: serde_json::Value,
) {
    let mut value = json!({
        "root_role":"target_root", "proof_target_root_window_handle":77,
        "dwm_raw_rect_edges":[0,0,0,1], "dwm_classification":"zero_area",
        "visible":true, "cloaked":0, "win32_read_after_dwm_rejection":true,
        "win32_raw_rect_edges":null, "win32_classification":null,
        "win32_os_error":-5, "zero_area_status_mismatch":null
    });
    assert!(
        serde_json::from_value::<crate::ComputerUseRootBoundsFailureDiagnostic>(value.clone())
            .is_ok()
    );
    value[field] = invalid;
    assert!(
        serde_json::from_value::<crate::ComputerUseRootBoundsFailureDiagnostic>(value).is_err()
    );
}

#[cfg(windows)]
#[rstest]
fn desktop_target_failure_native_to_public_mapping_is_lossless_and_fail_closed() {
    use dcc_cua_platform_windows::{
        DesktopHitClass, DesktopRootOcclusionCheck, DesktopTargetFailureDiagnostic,
        DesktopTargetVerificationPhase, NativeDpiContext,
    };
    let native = DesktopTargetFailureDiagnostic {
        phase: DesktopTargetVerificationPhase::AfterReadback,
        target_visible: true,
        target_minimized: false,
        target_cloaked: Some(0),
        target_is_foreground: false,
        foreground_same_process: Some(false),
        root_occlusion_check: DesktopRootOcclusionCheck::RedactedRegionsPresent,
        redacted_region_count: 2,
        thread_dpi_context: NativeDpiContext::PerMonitorAwareV2,
        target_dpi: 192,
        virtual_desktop: [0, 0, 3840, 2160],
        target_bounds: [0, 0, 1920, 1080],
        target_inside_virtual_desktop: true,
        probe_points_tested: 9,
        target_or_child_hits: 0,
        null_hits: 1,
        same_process_other_window_hits: 2,
        foreign_process_window_hits: 5,
        owner_unavailable_hits: 1,
        sample_point: [960, 540],
        sample_hit_class: DesktopHitClass::OwnerUnavailable,
        // Even if a caller passed true, mapping must force fail-closed false.
        authorizes_capture_or_input: true,
        readback_hit_test_required: true,
    };
    let public = crate::runtime::map_desktop_target_failure(native);
    assert!(!public.authorizes_capture_or_input);
    let encoded = serde_json::to_value(public).unwrap();
    assert_eq!(encoded["phase"], "after_readback");
    assert_eq!(encoded["root_occlusion_check"], "redacted_regions_present");
    assert_eq!(encoded["redacted_region_count"], 2);
    assert_eq!(encoded["thread_dpi_context"], "per_monitor_aware_v2");
    assert_eq!(encoded["target_dpi"], 192);
    assert_eq!(encoded["owner_unavailable_hits"], 1);
    assert_eq!(encoded["sample_hit_class"], "owner_unavailable");
    assert_eq!(encoded["authorizes_capture_or_input"], false);
    assert_eq!(encoded["readback_hit_test_required"], true);
    assert_eq!(
        serde_json::from_value::<crate::ComputerUseDesktopTargetFailureDiagnostic>(encoded)
            .unwrap(),
        public
    );
}

#[rstest]
#[case("phase", json!("PRIVATE_PHASE"))]
#[case("root_occlusion_check", json!("PRIVATE_OCCLUSION"))]
#[case("thread_dpi_context", json!("PRIVATE_DPI"))]
#[case("sample_hit_class", json!("PRIVATE_TITLE"))]
#[case("virtual_desktop", json!([0, 0, 1920]))]
#[case("sample_point", json!([960]))]
#[case("authorizes_capture_or_input", json!("false"))]
fn desktop_target_failure_contract_has_only_closed_types(
    #[case] field: &str,
    #[case] invalid: serde_json::Value,
) {
    let mut value = json!({
        "phase": "before_readback",
        "target_visible": true,
        "target_minimized": false,
        "target_cloaked": 0,
        "target_is_foreground": true,
        "foreground_same_process": true,
        "root_occlusion_check": "unobscured",
        "redacted_region_count": 0,
        "thread_dpi_context": "per_monitor_aware_v2",
        "target_dpi": 192,
        "virtual_desktop": [0, 0, 3840, 2160],
        "target_bounds": [0, 0, 1920, 1080],
        "target_inside_virtual_desktop": true,
        "probe_points_tested": 9,
        "target_or_child_hits": 0,
        "null_hits": 0,
        "same_process_other_window_hits": 3,
        "foreign_process_window_hits": 5,
        "owner_unavailable_hits": 1,
        "sample_point": [960, 540],
        "sample_hit_class": "foreign_process_window",
        "authorizes_capture_or_input": false,
        "readback_hit_test_required": true
    });
    assert!(
        serde_json::from_value::<crate::ComputerUseDesktopTargetFailureDiagnostic>(value.clone())
            .is_ok()
    );
    value[field] = invalid;
    assert!(
        serde_json::from_value::<crate::ComputerUseDesktopTargetFailureDiagnostic>(value).is_err()
    );
}

#[rstest]
fn fresh_observation_required_driver_code_maps_cleanly() {
    assert_eq!(
        crate::policy::classify_driver_failure(
            "fresh_observation_required",
            ComputerUseErrorCode::InputFailed
        ),
        ComputerUseErrorCode::FreshObservationRequired
    );
}

#[rstest]
#[tokio::test]
async fn input_calls_have_a_hard_timeout() {
    let error = await_input_call(
        pending::<()>(),
        Duration::from_millis(1),
        "window activation",
    )
    .await
    .unwrap_err();
    assert_eq!(error.code, ComputerUseErrorCode::InputFailed);
    assert_eq!(
        error.details.as_ref().and_then(|details| details.timed_out),
        Some(true)
    );
    assert!(error.message.contains("window activation timed out"));
}

#[rstest]
fn activation_timeout_is_typed_completion_unknown_without_blind_retry() {
    let error = activation_completion_unknown(ComputerUseError::new(
        ComputerUseErrorCode::InputFailed,
        "window activation timed out",
    ));

    assert_eq!(error.code, ComputerUseErrorCode::CompletionUnknown);
    let details = error.details.expect("activation failure details");
    assert_eq!(
        details.completion,
        Some(ComputerUseCompletionState::Unknown)
    );
    assert_eq!(details.automatic_input, Some(false));
    assert_eq!(details.blind_retry, Some(false));
}

#[rstest]
fn action_dispatch_timeout_reports_attempted_input_and_real_session_invalidation() {
    let error = action_dispatch_completion_unknown(ComputerUseError::new(
        ComputerUseErrorCode::InputFailed,
        "CUA action timed out after 15000 ms",
    ));

    assert_eq!(error.code, ComputerUseErrorCode::CompletionUnknown);
    let details = error.details.expect("dispatch failure details");
    assert_eq!(details.action_attempted, Some(true));
    assert_eq!(details.input_sent, Some(ComputerUseInputState::Unknown));
    assert_eq!(
        details.completion,
        Some(ComputerUseCompletionState::Unknown)
    );
    assert_eq!(details.local_session_invalidated, Some(true));
    assert_eq!(details.blind_retry, Some(false));
}

#[cfg(windows)]
#[rstest]
fn foreground_activation_refusal_is_typed_and_suggests_safe_background_delivery() {
    let error = map_windows_window_mutation_error(
        "activate exact target",
        dcc_cua_platform_windows::UiaError::ForegroundActivationRefused {
            reason: "Windows rejected foreground activation".into(),
            background_delivery_viable: true,
            suggested_delivery_mode: Some("background".into()),
            diagnostic: None,
        },
    );

    assert_eq!(
        error.code,
        ComputerUseErrorCode::ForegroundActivationRefused
    );
    let details = error
        .details
        .expect("foreground refusal must carry actionable structured details");
    assert_eq!(details.background_delivery_viable, Some(true));
    assert_eq!(
        details.suggested_delivery_mode.as_deref(),
        Some("background")
    );
    assert!(!error.message.contains("suggested_delivery_mode="));
}

#[rstest]
fn native_provider_timeout_is_backend_unavailable() {
    let error = map_driver_error(
        "capture CUA window state",
        cua_driver_sdk::DriverError::Tool {
            tool: "get_window_state".into(),
            message: "provider unavailable".into(),
            error_code: "backend_unavailable".into(),
        },
    );
    assert_eq!(error.code, ComputerUseErrorCode::BackendUnavailable);
}

#[rstest]
fn missing_provider_has_a_distinct_non_retryable_error_code() {
    let error = map_driver_error(
        "capture CUA window state",
        cua_driver_sdk::DriverError::Tool {
            tool: "get_window_state".into(),
            message: "the exact window exposes no semantic provider".into(),
            error_code: "no_accessibility_provider".into(),
        },
    );

    assert_eq!(error.code, ComputerUseErrorCode::NoAccessibilityProvider);
}

#[rstest]
fn tool_provider_timeout_is_backend_unavailable() {
    let result = cua_driver_sdk::ToolResult {
        is_error: true,
        error_code: Some("backend_unavailable".into()),
        raw_json: "{}".into(),
        text: "get_window_state timed out: UIA provider unresponsive".into(),
        structured_json: None,
        images: Vec::new(),
        degraded: false,
        action: None,
    };
    assert_eq!(
        ensure_tool_ok("capture CUA window", &result)
            .unwrap_err()
            .code,
        ComputerUseErrorCode::BackendUnavailable
    );
}

#[rstest]
#[case("window_not_found", ComputerUseErrorCode::TargetUnavailable)]
#[case("window_target_not_found", ComputerUseErrorCode::TargetUnavailable)]
#[case("window_minimized", ComputerUseErrorCode::TargetMinimized)]
#[case("window_pid_mismatch", ComputerUseErrorCode::InvalidTarget)]
#[case(
    "screenshot_context_missing",
    ComputerUseErrorCode::FreshObservationRequired
)]
fn driver_window_refusals_preserve_recovery_category(
    #[case] code: &str,
    #[case] expected: ComputerUseErrorCode,
) {
    assert_eq!(
        crate::policy::classify_driver_failure(code, ComputerUseErrorCode::InputFailed),
        expected,
    );
}

#[rstest]
fn driver_failure_classification_uses_only_the_typed_error_code() {
    let result = cua_driver_sdk::ToolResult {
        is_error: true,
        error_code: Some("input_failed".into()),
        raw_json: "{}".into(),
        text: "window title: Browser recording clipboard settings".into(),
        structured_json: None,
        images: Vec::new(),
        degraded: false,
        action: None,
    };

    assert_eq!(
        ensure_tool_ok("perform input", &result).unwrap_err().code,
        ComputerUseErrorCode::InputFailed
    );
}

#[rstest]
fn unsupported_input_backend_is_a_structured_non_fallback_result() {
    let result = input_backend_rejection_result(
        "windows.unknown.v1",
        "unsupported input backend",
        &test_window_target(),
    );
    assert_eq!(result.status, ComputerUseToolStatus::Rejected);
    assert_eq!(result.value["success"], false);
    assert_eq!(result.value["route"], "input_backend_selection");
    assert_eq!(
        result.value["delivery"],
        json!({
            "mode": "foreground",
            "backend_id": "windows.unknown.v1",
            "api_accepted": false,
            "consumer_effect_confirmed": false,
            "completion_known": false,
            "verification_required": true,
            "retry_safe": false,
            "fallback_attempted": false,
            "rejection_reason": "unsupported input backend",
            "target_fence": {
                "process_id": 42,
                "window_handle": 7,
                "exact_window": true,
                "foreground_required": true,
                "foreground_verified": true
            }
        })
    );
    assert_eq!(result.value["effect"], "not_attempted");
    assert!(result.degraded);
}

#[rstest]
#[case("target_minimized", ComputerUseErrorCode::TargetMinimized)]
#[case("target_unavailable", ComputerUseErrorCode::TargetUnavailable)]
#[case("missing_window", ComputerUseErrorCode::TargetUnavailable)]
#[case(
    "foreign_process_termination_denied",
    ComputerUseErrorCode::ForeignProcessTerminationDenied
)]
#[case(
    "interactive_desktop_unavailable",
    ComputerUseErrorCode::InteractiveDesktopUnavailable
)]
#[case(
    "input_gate_stage=foreground_dispatch",
    ComputerUseErrorCode::InteractiveDesktopUnavailable
)]
fn exact_status_driver_markers_override_browser_and_uia_classification(
    #[case] marker: &str,
    #[case] expected: ComputerUseErrorCode,
) {
    let result = cua_driver_sdk::ToolResult {
        is_error: true,
        error_code: Some(marker.into()),
        raw_json: "{}".into(),
        text: "browser UIA operation rejected the exact target".into(),
        structured_json: None,
        images: Vec::new(),
        degraded: false,
        action: None,
    };
    assert_eq!(
        ensure_tool_ok("perform browser operation", &result)
            .unwrap_err()
            .code,
        expected
    );
    assert_eq!(
        map_driver_error(
            "perform browser operation",
            cua_driver_sdk::DriverError::Tool {
                tool: "test".into(),
                message: "browser UIA operation rejected the exact target".into(),
                error_code: marker.into(),
            }
        )
        .code,
        expected
    );
}
