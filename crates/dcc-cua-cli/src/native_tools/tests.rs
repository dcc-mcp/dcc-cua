use super::annotate_cli_routes;
use rstest::rstest;
use serde_json::json;

#[rstest]
fn tool_inventory_describes_unscoped_compatibility() {
    let mut inventory = json!({"tools": [
        {"name": "browser_prepare"},
        {"name": "launch_app"},
        {"name": "health_report"}
    ]});
    annotate_cli_routes(&mut inventory);
    assert_eq!(inventory["tools"][0]["cli_route"]["unscoped_call"], false);
    assert_eq!(
        inventory["tools"][0]["cli_route"]["recommended_entrypoint"],
        "mcp-server start_task + dcc_cua_task_call"
    );
    assert_eq!(
        inventory["tools"][1]["cli_route"]["recommended_entrypoint"],
        "launch"
    );
    assert_eq!(inventory["tools"][2]["cli_route"]["unscoped_call"], true);
    let mut restricted = json!({"tools": [{"name": "start_session"}]});
    annotate_cli_routes(&mut restricted);
    assert_eq!(restricted["tools"][0]["cli_route"]["unscoped_call"], false);
}

#[rstest]
#[tokio::test]
async fn native_tool_route_inventory_matches_core_policy() {
    let driver = dcc_cua_core::ComputerUseDriver::create().unwrap();
    let mut inventory = driver.list_tools().await.unwrap();
    annotate_cli_routes(&mut inventory);
    let tools = inventory["tools"].as_array().unwrap();
    assert!(!tools.is_empty());
    for tool in tools {
        let name = tool["name"].as_str().unwrap();
        let route = dcc_cua_core::native_tool_route(name);
        assert_eq!(
            tool["cli_route"]["unscoped_call"],
            route.is_none(),
            "{name}"
        );
        if let Some(route) = route {
            let expected = match route.recommended_entrypoint {
                dcc_cua_core::ComputerUseNativeToolRouteEntrypoint::CallGlobalTool => "call --tool",
                dcc_cua_core::ComputerUseNativeToolRouteEntrypoint::LaunchSubcommand => "launch",
                dcc_cua_core::ComputerUseNativeToolRouteEntrypoint::McpServerStartTask =>
                    "mcp-server start_task + dcc_cua_task_call",
                dcc_cua_core::ComputerUseNativeToolRouteEntrypoint::McpServerStartTaskOrHostSession =>
                    "mcp-server start_task + dcc_cua_task_call or authorized Host session",
            };
            assert_eq!(
                tool["cli_route"]["recommended_entrypoint"], expected,
                "{name}"
            );
        } else {
            assert_eq!(
                tool["cli_route"]["recommended_entrypoint"], "call --tool",
                "{name}"
            );
        }
    }
}

#[rstest]
#[tokio::test]
async fn native_tool_route_call_failures_reach_terminal_output() {
    use crate::failure_output::fatal_error_value;
    use dcc_cua_core::{ComputerUseDriver, ComputerUseTargetScope};

    let driver = ComputerUseDriver::create().unwrap();
    // Rejected routes must not start a native session or touch this target.
    let mut session = driver
        .session(
            ComputerUseTargetScope {
                process_id: Some(42),
                window_handle: Some(7),
                ..Default::default()
            },
            "Route test",
            "route-test",
        )
        .unwrap();
    for name in [
        "browser_prepare",
        "browser_navigate",
        "browser_click",
        "browser_type",
        "browser_dialog",
        "browser_set_input_files",
        "browser_download",
        "browser_pointer",
        "get_browser_state",
        "page",
        "launch_app",
        "start_session",
    ] {
        for error in [
            driver.call_global_tool(name, json!({})).await.unwrap_err(),
            session.call_tool(name, json!({})).await.unwrap_err(),
        ] {
            let value = fatal_error_value(&error);
            assert_eq!(
                value["error"]["code"], "native_tool_route_rejected",
                "{name}"
            );
            assert_eq!(
                value["error"]["details"]["route"],
                serde_json::to_value(dcc_cua_core::native_tool_route(name).unwrap()).unwrap(),
                "{name}"
            );
            assert!(
                !value.to_string().contains(name),
                "tool names stay out of public errors"
            );
        }
    }
    let error = driver
        .call_global_tool("unknown_tool", json!({}))
        .await
        .unwrap_err();
    let value = fatal_error_value(&error);
    assert_eq!(value["error"]["code"], "native_tool_route_rejected");
    assert!(
        !value["error"]["message"]
            .as_str()
            .unwrap()
            .contains("listed")
    );
}

#[rstest]
#[tokio::test]
async fn native_tool_route_window_rejection_preserves_global_accessibility_entrypoint() {
    let driver = dcc_cua_core::ComputerUseDriver::create().unwrap();
    let mut session = driver
        .session(
            dcc_cua_core::ComputerUseTargetScope {
                process_id: Some(42),
                window_handle: Some(7),
                ..Default::default()
            },
            "Route test",
            "global-route-test",
        )
        .unwrap();
    let error = session
        .call_tool("get_accessibility_tree", json!({}))
        .await
        .unwrap_err();
    assert!(
        error
            .message
            .contains("call --tool without a window target")
    );
    assert!(error.message.contains("call_global_tool"));
    assert!(error.message.contains("accessibility command"));
    let value = crate::failure_output::fatal_error_value(&error);
    assert_eq!(value["error"]["code"], "native_tool_route_rejected");
    assert_eq!(
        value["error"]["details"]["route"],
        json!({
            "category": "global_call",
            "reason": "global_tool_requires_unscoped_call",
            "recommended_entrypoint": "call_global_tool",
        })
    );
    let mut inventory = json!({"tools": [{"name": "get_accessibility_tree"}]});
    annotate_cli_routes(&mut inventory);
    assert_eq!(
        inventory["tools"][0]["cli_route"],
        json!({
            "unscoped_call": true,
            "recommended_entrypoint": "call --tool",
        })
    );
    assert!(dcc_cua_core::native_tool_route("get_accessibility_tree").is_none());
}
