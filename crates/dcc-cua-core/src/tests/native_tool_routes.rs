use super::*;
use rstest::rstest;

#[rstest]
fn unscoped_driver_tools_return_actionable_task_bridge_guidance() {
    for (name, hint) in [
        (
            "get_guide",
            "driver tool discovery is not a Host IPC method",
        ),
        ("guide", "driver tool discovery is not a Host IPC method"),
        ("start_session", "sessions belong to one Host connection"),
        ("open_session", "sessions belong to one Host connection"),
        ("browser_prepare", "surface=browser"),
        ("unknown_tool", "start_task"),
    ] {
        let error = validate_unscoped_native_tool_route(name).unwrap_err();
        assert_eq!(error.code, ComputerUseErrorCode::InvalidAction);
        assert!(
            error.message.contains(hint),
            "error for {name} must point to the task bridge"
        );
        assert!(
            error.message.contains("dcc_cua_task_call"),
            "error for {name} must name the persistent task call"
        );
    }
}

#[rstest]
#[case(
    "browser_prepare",
    ComputerUseNativeToolRouteCategory::TaskBound,
    ComputerUseNativeToolRouteReason::BrowserRequiresTaskBoundSession
)]
#[case(
    "launch_app",
    ComputerUseNativeToolRouteCategory::DedicatedCommand,
    ComputerUseNativeToolRouteReason::LaunchRequiresDedicatedCommand
)]
fn unscoped_route_rejections_include_closed_route_diagnostics(
    #[case] name: &str,
    #[case] category: ComputerUseNativeToolRouteCategory,
    #[case] reason: ComputerUseNativeToolRouteReason,
) {
    let error = validate_unscoped_native_tool_route(name).unwrap_err();
    let route = error
        .details
        .as_deref()
        .and_then(|details| details.native_tool_route)
        .expect("dedicated routes must carry typed diagnostics");
    assert_eq!(route.category, category);
    assert_eq!(route.reason, reason);
}
