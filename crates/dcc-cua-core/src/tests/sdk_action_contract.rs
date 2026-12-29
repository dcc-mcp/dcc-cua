use super::*;
use rstest::rstest;

/// Keep schema checks bound to the real SDK inventory. On Windows, inspect
/// metadata without requiring an interactive desktop or starting an overlay.
/// Other platforms retain the normal DCC runtime: Linux registry inspection
/// itself configures process-global cursor state and must not disable it here.
pub(super) async fn native_sdk_inventory() -> Value {
    #[cfg(windows)]
    {
        cua_driver_sdk::CuaDriver::inspect_host_tools(cua_driver_sdk::DriverHostOptions {
            cursor: cursor_overlay::CursorConfig {
                enabled: false,
                ..Default::default()
            },
            host_owns_permission_ux: true,
            host_bundle_id: None,
            prepare_desktop_environment: false,
            register_host_tools: None,
            authorization_host: None,
            activity_observer: None,
        })
    }
    #[cfg(not(windows))]
    {
        let driver = ComputerUseDriver::create().unwrap();
        driver.list_tools().await.unwrap()
    }
}

/// Read the real embedded SDK registry. No native input is dispatched.
#[rstest]
#[tokio::test]
async fn mapped_actions_use_only_actual_native_sdk_arguments() {
    let inventory = native_sdk_inventory().await;
    let target = test_window_target();
    let mut failures = Vec::new();
    for action_name in [
        "move",
        "click",
        "double_click",
        "right_click",
        "drag",
        "scroll",
        "type",
        "type_chars",
        "set_value",
        "keypress",
        "keyboard_shortcut",
    ] {
        let action = ComputerUseAction {
            action: action_name.into(),
            x: (action_name != "type_chars").then_some(20.0),
            y: (action_name != "type_chars").then_some(30.0),
            type_chars_only: action_name == "type_chars",
            text: Some("test".into()),
            keys: vec!["a".into()],
            scroll_y: (action_name == "scroll").then_some(1),
            element_token: (action_name == "set_value").then(|| "s00000001:1".into()),
            ..Default::default()
        };
        validate_action(&action).unwrap();
        let mut commands = vec![action_arguments(&action, "session", &target).unwrap()];
        if action_name == "set_value" {
            assert!(desktop_action_arguments(&action, "session").is_err());
        } else {
            commands.push(desktop_action_arguments(&action, "session").unwrap());
        }
        for command in commands {
            let schema = tool_schema_from_inventory(&inventory, command.tool).unwrap();
            let properties = schema["properties"].as_object().unwrap();
            for key in command.arguments.as_object().unwrap().keys() {
                if !properties.contains_key(key) {
                    failures.push(format!("{}: unsupported {key}", command.tool));
                }
            }
            for required in schema["required"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
            {
                if !command
                    .arguments
                    .as_object()
                    .unwrap()
                    .contains_key(required)
                {
                    failures.push(format!("{}: missing {required}", command.tool));
                }
            }
        }
    }
    assert!(failures.is_empty(), "{failures:#?}");
}

#[rstest]
#[case("move")]
#[case("drag")]
fn coordinate_only_sdk_actions_refuse_semantic_selectors(#[case] action_name: &str) {
    let action = ComputerUseAction {
        action: action_name.into(),
        element_token: Some("snapshot:1".into()),
        ..Default::default()
    };
    assert_eq!(
        action_arguments(&action, "session", &test_window_target())
            .unwrap_err()
            .code,
        ComputerUseErrorCode::InvalidAction
    );
}

#[rstest]
fn unresolved_sdk_index_is_never_emitted_as_a_bare_row_token() {
    let action = ComputerUseAction {
        action: "click".into(),
        element_index: Some(1),
        ..Default::default()
    };
    assert_eq!(
        action_arguments(&action, "session", &test_window_target())
            .unwrap_err()
            .code,
        ComputerUseErrorCode::StaleObservation
    );
}

#[cfg(target_os = "linux")]
#[rstest]
fn unsupported_linux_character_delay_is_explicitly_refused() {
    let action = ComputerUseAction {
        action: "type_chars".into(),
        text: Some("hello".into()),
        type_chars_only: true,
        delay_ms: Some(20),
        ..Default::default()
    };
    validate_action(&action).unwrap();
    for result in [
        action_arguments(&action, "session", &test_window_target()),
        desktop_action_arguments(&action, "session"),
    ] {
        let error = result.unwrap_err();
        assert_eq!(error.code, ComputerUseErrorCode::InvalidAction);
        assert!(
            error
                .message
                .contains("does not support type_chars delay_ms")
        );
    }
}

/// Driver 0.85.0 removed the deprecated `capture_scope` argument from
/// `start_session`; Host-managed sessions must only send schema-backed fields.
#[rstest]
#[tokio::test]
async fn native_sdk_start_session_rejects_deprecated_capture_scope() {
    let inventory = native_sdk_inventory().await;
    let schema = tool_schema_from_inventory(&inventory, "start_session").unwrap();
    let properties = schema["properties"].as_object().unwrap();
    assert!(!properties.contains_key("capture_scope"));
    for retired in ["cursor_theme", "cursor_motion"] {
        assert!(!properties.contains_key(retired));
    }
    for key in ["session", "cursor_badge"] {
        assert!(properties.contains_key(key), "missing start_session.{key}");
    }
}

/// Driver 0.85.0 replaced the packed browser engine with an event-driven
/// BrowserState and a single policy-filtered raw CDP tool. Public browser
/// methods remain stable through the thin DCC bridge over these three tools.
#[rstest]
#[tokio::test]
async fn sdk_exposes_exact_browser_binding_and_raw_cdp() {
    let inventory = native_sdk_inventory().await;
    for (tool, fields) in [
        (
            "get_browser_state",
            &["pid", "window_id", "refresh_target_id"][..],
        ),
        (
            "browser_prepare",
            &["pid", "window_id", "strategy", "delivery_mode"][..],
        ),
        (
            "browser_cdp",
            &["target_id", "tab_id", "method", "params", "delivery_mode"][..],
        ),
    ] {
        let schema = tool_schema_from_inventory(&inventory, tool).unwrap();
        for field in fields {
            assert!(schema["properties"].get(*field).is_some(), "{tool}.{field}");
        }
    }
    for removed in ["browser_navigate", "browser_activate_tab", "browser_click"] {
        assert!(tool_schema_from_inventory(&inventory, removed).is_err());
    }
}

#[rstest]
#[tokio::test]
async fn native_sdk_advertises_bounded_full_observation_shape() {
    let inventory = native_sdk_inventory().await;
    let schema = tool_schema_from_inventory(&inventory, "get_window_state").unwrap();
    assert!(
        schema["properties"]["tree_format"]["enum"]
            .as_array()
            .unwrap()
            .contains(&json!("both"))
    );
    for bound in [
        "pid",
        "window_id",
        "include_screenshot",
        "max_elements",
        "max_depth",
    ] {
        assert!(schema["properties"].get(bound).is_some());
    }
}

/// Driver 0.86.0 (contract 0.10.0) consolidated desktop tools, replacing
/// `hotkey`, `move_cursor`, `zoom`, `get_screen_size`, `get_cursor_position`,
/// and the split cursor setters.
#[rstest]
#[tokio::test]
async fn sdk_exposes_088_consolidated_tools_and_retires_legacy_ones() {
    let inventory = native_sdk_inventory().await;
    for (tool, fields) in [
        ("set_agent_cursor", &["session", "enabled", "badge"][..]),
        ("get_desktop_state", &["metadata_only"][..]),
        ("press_key", &["key", "modifiers"][..]),
        ("click", &["button", "count"][..]),
        ("hover", &["x", "y"][..]),
    ] {
        let schema = tool_schema_from_inventory(&inventory, tool).unwrap();
        for field in fields {
            assert!(schema["properties"].get(*field).is_some(), "{tool}.{field}");
        }
    }
    let metadata_enum =
        tool_schema_from_inventory(&inventory, "get_desktop_state").unwrap()["properties"]
            ["metadata_only"]["enum"]
            .clone();
    for mode in ["display", "pointer"] {
        assert!(
            metadata_enum
                .as_array()
                .is_some_and(|values| values.contains(&json!(mode))),
            "missing get_desktop_state.metadata_only={mode}: {metadata_enum}"
        );
    }
    for retired in [
        "hotkey",
        "move_cursor",
        "zoom",
        "get_screen_size",
        "get_cursor_position",
        "set_agent_cursor_enabled",
        "set_agent_cursor_motion",
        "set_agent_cursor_theme",
    ] {
        assert!(
            tool_schema_from_inventory(&inventory, retired).is_err(),
            "retired tool {retired} unexpectedly present in 0.88.0 inventory"
        );
    }
}

/// Adjacent native menu calls keep the public owner/path shape. The trusted
/// `_session_id` is injected separately by the embedded SDK, not its public schema.
#[rstest]
#[tokio::test]
async fn native_sdk_accepts_exact_menu_request_shape() {
    let inventory = native_sdk_inventory().await;
    let schema = tool_schema_from_inventory(&inventory, "invoke_menu").unwrap();
    let properties = schema["properties"].as_object().unwrap();
    for key in ["pid", "window_id", "path"] {
        assert!(
            properties.contains_key(key),
            "unsupported menu argument: {key}"
        );
    }
    for required in schema["required"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
    {
        assert!(
            ["pid", "window_id", "path"].contains(&required),
            "unmapped menu requirement: {required}"
        );
    }
}

// The 0.88 refusal envelope carries the Linux probe owner in the diagnostic
// instead of a separate field. Recognize only the exact headless refusal in
// this test. Runtime admission never parses message text.
fn headless_linux_hover_refusal(payload: &Value) -> bool {
    let refusal = &payload["refusal"];
    payload["effect"] == "refused"
        && payload["status"] == "refused"
        && payload["code"] == "security_prompt_protected"
        && refusal["code"] == "security_prompt_protected"
        && refusal["message"]
            == concat!(
                "security_prompt_protected: a system prompt of linux_security_prompt_enumeration_unavailable ",
                "asks the user for access, so only the user may answer it. Nothing was done."
            )
}

#[rstest]
fn headless_hover_diagnostic_cannot_match_a_real_prompt_or_uncertain_effect() {
    let mut payload = json!({
        "code": "security_prompt_protected", "effect": "refused", "status": "refused",
        "refusal": {
            "code": "security_prompt_protected",
            "message": "security_prompt_protected: a system prompt of linux_security_prompt_enumeration_unavailable asks the user for access, so only the user may answer it. Nothing was done."
        }
    });
    assert!(headless_linux_hover_refusal(&payload));
    payload["effect"] = json!("uncertain");
    assert!(!headless_linux_hover_refusal(&payload));
    payload["effect"] = json!("refused");
    payload["refusal"]["message"] = json!(
        "security_prompt_protected: a system prompt of polkit asks the user for access, so only the user may answer it. Nothing was done."
    );
    assert!(!headless_linux_hover_refusal(&payload));
}

/// Real embedded SDK regression check for Driver 0.88.0 hover semantics:
/// window-bound `hover(pid, window_id)` enters window target
/// resolution and SnapshotStore screenshot validation, whereas windowless
/// overlay hover (`hover(scope="window", x, y)`) bypasses both.
#[rstest]
#[tokio::test]
async fn embedded_sdk_hover_overlay_bypasses_window_and_screenshot_gates() {
    let driver =
        cua_driver_sdk::CuaDriver::try_create_for_host(cua_driver_sdk::DriverHostOptions {
            cursor: cursor_overlay::CursorConfig {
                enabled: true,
                ..Default::default()
            },
            host_owns_permission_ux: true,
            host_bundle_id: None,
            prepare_desktop_environment: false,
            register_host_tools: None,
            authorization_host: None,
            activity_observer: None,
        })
        .expect("embedded sdk driver");

    let window_bound = driver
        .call_tool(
            "hover".into(),
            json!({
                "session": "hover-contract-test",
                "pid": 42,
                "window_id": 77,
                "x": 64.0,
                "y": 48.0,
                "delivery_mode": "background",
            })
            .to_string(),
        )
        .await
        .expect("window-bound hover call returns structured refusal");
    assert!(
        window_bound.is_error,
        "window-bound hover without an SDK screenshot/window must fail in 0.88.0: {window_bound:?}"
    );
    let window_bound_structured = window_bound
        .structured_json
        .as_deref()
        .and_then(|raw| serde_json::from_str::<Value>(raw).ok())
        .unwrap_or(Value::Null);
    let window_bound_code = window_bound_structured["code"]
        .as_str()
        .or_else(|| window_bound_structured["refusal"]["code"].as_str());
    #[cfg(target_os = "linux")]
    if headless_linux_hover_refusal(&window_bound_structured) {
        // Headless Linux CI has no display server for upstream's window
        // enumeration guard, so every `hover` call fails closed before
        // reaching window binding or SnapshotStore.
        let overlay = driver
            .call_tool(
                "hover".into(),
                json!({
                    "session": "hover-contract-test",
                    "scope": "window",
                    "x": 164.0,
                    "y": 248.0,
                })
                .to_string(),
            )
            .await
            .expect("windowless overlay hover call returns structured refusal");
        assert!(overlay.is_error, "{overlay:?}");
        let overlay_structured = overlay
            .structured_json
            .as_deref()
            .and_then(|raw| serde_json::from_str::<Value>(raw).ok())
            .unwrap_or(Value::Null);
        assert!(
            headless_linux_hover_refusal(&overlay_structured),
            "unexpected headless Linux refusal payload: {overlay:?}"
        );
        return;
    }
    assert!(
        matches!(
            window_bound_code,
            Some("screenshot_context_missing" | "window_not_found" | "window_target_not_found")
        ),
        "unexpected refusal payload: {window_bound:?}"
    );
    if window_bound_code == Some("window_not_found") {
        assert_eq!(window_bound_structured["effect"], "refused");
        assert_eq!(window_bound_structured["pid"], 42);
        assert_eq!(window_bound_structured["window_id"], 77);
    }

    let overlay = driver
        .call_tool(
            "hover".into(),
            json!({
                "session": "hover-contract-test",
                "scope": "window",
                "x": 164.0,
                "y": 248.0,
            })
            .to_string(),
        )
        .await
        .expect("windowless overlay hover call returns result");
    let overlay_structured = overlay
        .structured_json
        .as_deref()
        .and_then(|raw| serde_json::from_str::<Value>(raw).ok())
        .unwrap_or(Value::Null);
    let code = overlay_structured["code"]
        .as_str()
        .or_else(|| overlay_structured["refusal"]["code"].as_str());
    assert!(
        !matches!(
            code,
            Some("window_target_not_found" | "window_not_found" | "screenshot_context_missing")
        ),
        "windowless overlay hover must not require window binding: {overlay:?}"
    );
    #[cfg(not(target_os = "macos"))]
    assert!(
        !overlay.is_error,
        "windowless overlay hover must succeed without a screenshot: {overlay:?}"
    );
}
