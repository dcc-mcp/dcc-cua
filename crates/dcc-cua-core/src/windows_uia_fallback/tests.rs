use rstest::rstest;
use serde_json::json;

use crate::window_target::WindowTarget;
use crate::{ComputerUseAction, ComputerUseMarker, ComputerUseToolStatus};

use super::{windows_uia_tool_result, wrap_windows_uia_action_result};

#[rstest]
fn native_edit_readback_requires_platform_dispatch_proof() {
    let mut action = ComputerUseAction {
        action: "set_text".into(),
        text: Some("fixture".into()),
        delivery_mode: Some("background".into()),
        ..Default::default()
    };
    let mut result = windows_uia_tool_result(json!({"success":true}));
    assert!(!super::can_retain_readback(&action, &result));
    result.value["windows_uia"] = json!({"native_edit_dispatched":true});
    assert!(super::can_retain_readback(&action, &result));
    result.value["status"] = json!("pending");
    assert!(!super::can_retain_readback(&action, &result));
    result.value["status"] = json!("succeeded");
    action.expected_file_path = Some("fixture.txt".into());
    assert!(!super::can_retain_readback(&action, &result));
    action.expected_file_path = None;
    action.delivery_mode = Some("foreground".into());
    assert!(!super::can_retain_readback(&action, &result));
    action.delivery_mode = Some("background".into());
    result.value["success"] = json!(false);
    assert!(!super::can_retain_readback(&action, &result));
}

fn sample_target() -> WindowTarget {
    WindowTarget {
        window_id: 77,
        pid: 42,
        app_name: "QtApp".into(),
        title: "Search".into(),
        bounds: [0, 0, 800, 600],
        is_on_screen: true,
        is_foreground: true,
        is_minimized: false,
        z_index: Some(0),
    }
}

fn sample_marker() -> ComputerUseMarker {
    ComputerUseMarker {
        visible: false,
        label: "DCC-CUA".into(),
        backend: "cua-driver-sdk",
    }
}

#[rstest]
fn windows_uia_matching_set_value_remains_succeeded_and_unchanged() {
    let mut result = windows_uia_tool_result(json!({
        "backend": "windows_uia",
        "success": true,
        "action_executed": true,
        "message": "set text",
    }));
    assert_eq!(result.status, ComputerUseToolStatus::Succeeded);
    assert!(!result.degraded);

    let action = ComputerUseAction {
        action: "set_value".into(),
        element_index: Some(3),
        text: Some("hello".into()),
        ..Default::default()
    };
    wrap_windows_uia_action_result(
        &mut result,
        &action,
        &sample_target(),
        &sample_marker(),
        &json!({"accessibility_backend": "windows_uia"}),
    );
    assert_eq!(result.value["success"], true);
    assert!(result.value.get("error").is_none());
    assert!(result.value.get("suggested_fallback").is_none());
    assert_eq!(result.value["action"]["text"], "hello");
}

#[rstest]
fn windows_uia_set_value_noop_maps_to_rejected_result_with_fallback_hint() {
    let mut result = windows_uia_tool_result(json!({
        "backend": "windows_uia",
        "success": false,
        "error": "set_value_noop",
        "action_executed": true,
        "message": "ValuePattern.SetValue succeeded but the control value did not match the requested text",
        "requested_value": "hello",
        "observed_value": "",
        "suggested_fallback": "type --focused",
    }));
    assert_eq!(result.status, ComputerUseToolStatus::Rejected);
    assert!(result.degraded);

    let action = ComputerUseAction {
        action: "set_value".into(),
        element_index: Some(3),
        text: Some("hello".into()),
        ..Default::default()
    };
    wrap_windows_uia_action_result(
        &mut result,
        &action,
        &sample_target(),
        &sample_marker(),
        &json!({"accessibility_backend": "windows_uia"}),
    );
    assert_eq!(result.value["success"], false);
    assert_eq!(result.value["error"], "set_value_noop");
    assert_eq!(result.value["requested_value"], "hello");
    assert_eq!(result.value["observed_value"], "");
    assert_eq!(result.value["suggested_fallback"], "type --focused");
    assert_eq!(result.value["windows_uia"]["error"], "set_value_noop");
}

#[rstest]
fn windows_uia_redacted_set_value_noop_sanitizes_wrapped_action_text() {
    let mut result = windows_uia_tool_result(json!({
        "backend": "windows_uia",
        "success": false,
        "error": "set_value_noop",
        "action_executed": true,
        "message": "ValuePattern.SetValue succeeded but the control value did not match the requested text",
        "requested_value": "[REDACTED]",
        "observed_value": "[REDACTED]",
        "suggested_fallback": "type --focused",
    }));
    let action = ComputerUseAction {
        action: "set_text".into(),
        element_index: Some(4),
        text: Some("top-secret-password".into()),
        ..Default::default()
    };
    wrap_windows_uia_action_result(
        &mut result,
        &action,
        &sample_target(),
        &sample_marker(),
        &json!({"accessibility_backend": "windows_uia"}),
    );
    assert_eq!(result.value["requested_value"], "[REDACTED]");
    assert_eq!(result.value["observed_value"], "[REDACTED]");
    assert_eq!(result.value["action"]["text"], "[REDACTED]");
    assert!(!result.value.to_string().contains("top-secret-password"));
}

#[cfg(windows)]
#[rstest]
fn windows_uia_completion_unknown_maps_with_action_attempted_details() {
    let error = super::map_error(dcc_cua_platform_windows::UiaError::CompletionUnknown(
        "UIA request timed out after 15 seconds".into(),
    ));
    assert_eq!(error.code, crate::ComputerUseErrorCode::CompletionUnknown);
    let details = error
        .details
        .expect("completion_unknown should include dispatch details");
    assert_eq!(
        details.phase,
        Some(crate::ComputerUseErrorPhase::ActionDispatch)
    );
    assert_eq!(details.action_attempted, Some(true));
    assert_eq!(
        details.input_sent,
        Some(crate::ComputerUseInputState::Unknown)
    );
    assert_eq!(
        details.completion,
        Some(crate::ComputerUseCompletionState::Unknown)
    );
    assert_eq!(details.session_remains_active, Some(true));
    assert_eq!(details.automatic_input, Some(false));
    assert_eq!(details.blind_retry, Some(false));
    assert_eq!(details.fresh_observation_required, Some(true));

    let unavailable = super::map_error(dcc_cua_platform_windows::UiaError::BackendUnavailable(
        "startup failed".into(),
    ));
    assert_eq!(
        unavailable.code,
        crate::ComputerUseErrorCode::BackendUnavailable
    );
    assert!(unavailable.details.is_none());

    let desktop_unavailable = super::map_error(
        dcc_cua_platform_windows::UiaError::InteractiveDesktopUnavailable {
            stage: "native_edit".into(),
            reason: "secure desktop".into(),
            recovery: Some(
                dcc_cua_platform_windows::InteractiveDesktopRecoveryDetails {
                    phase: Some(
                        dcc_cua_platform_windows::InteractiveDesktopErrorPhase::PreDispatch,
                    ),
                    action_attempted: Some(false),
                    input_sent: Some(
                        dcc_cua_platform_windows::InteractiveDesktopInputState::NotSent,
                    ),
                    completion: Some(
                        dcc_cua_platform_windows::InteractiveDesktopCompletionState::Known,
                    ),
                    automatic_input: Some(false),
                    blind_retry: Some(false),
                    fresh_observation_required: Some(true),
                    ..Default::default()
                },
            ),
        },
    );
    assert_eq!(
        desktop_unavailable.code,
        crate::ComputerUseErrorCode::InteractiveDesktopUnavailable
    );
    let desktop_details = desktop_unavailable
        .details
        .expect("UIA fallback must preserve desktop recovery details");
    assert_eq!(
        desktop_details.phase,
        Some(crate::ComputerUseErrorPhase::PreDispatch)
    );
    assert_eq!(
        desktop_details.input_sent,
        Some(crate::ComputerUseInputState::NotSent)
    );
    assert_eq!(desktop_details.blind_retry, Some(false));
    assert_eq!(desktop_details.fresh_observation_required, Some(true));
}

#[rstest]
fn windows_uia_pending_pattern_timeout_hoists_pending_and_requires_observation() {
    let mut result = windows_uia_tool_result(json!({
        "backend": "windows_uia",
        "success": true,
        "action_executed": true,
        "status": "pending",
        "modal_may_have_opened": true,
        "via": "ui-automation",
        "timeout_ms": 2500,
        "message": "UIA InvokePattern timed out; a modal dialog may have opened. Take a fresh snapshot.",
    }));
    assert_eq!(result.status, ComputerUseToolStatus::Succeeded);
    assert!(!result.degraded);

    let action = ComputerUseAction {
        action: "click".into(),
        element_index: Some(1),
        ..Default::default()
    };
    wrap_windows_uia_action_result(
        &mut result,
        &action,
        &sample_target(),
        &sample_marker(),
        &json!({"accessibility_backend": "windows_uia"}),
    );
    assert_eq!(result.value["success"], true);
    assert_eq!(result.value["status"], "pending");
    assert_eq!(result.value["modal_may_have_opened"], true);
    assert_eq!(result.value["via"], "ui-automation");
    assert_eq!(result.value["observation_required"], true);
}
