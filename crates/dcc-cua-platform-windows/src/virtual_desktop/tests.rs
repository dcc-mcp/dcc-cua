use rstest::rstest;

use super::*;

#[rstest]
fn background_first_prefers_semantic_and_never_steals_pointer() {
    let decision = plan_background_first_route(BackgroundRouteRequirements {
        policy: ExecutionBackgroundPolicy::BackgroundFirst,
        supports_semantic_or_in_process: true,
        requires_gpu_raw_input: true,
        isolated_virtual_session_attached: false,
    });
    assert!(decision.allowed);
    assert_eq!(
        decision.route,
        Some(BackgroundExecutionRoute::SemanticOrInProcessBackground)
    );
    let notice = decision.notice.unwrap();
    assert!(!notice.steals_user_pointer);
    assert!(notice.survives_host_screen_lock);
    assert!(notice.message_zh.contains("后台"));
}

#[rstest]
fn background_first_routes_gpu_dcc_to_isolated_virtual_session_when_attached() {
    let decision = plan_background_first_route(BackgroundRouteRequirements {
        policy: ExecutionBackgroundPolicy::BackgroundFirst,
        supports_semantic_or_in_process: false,
        requires_gpu_raw_input: true,
        isolated_virtual_session_attached: true,
    });
    assert!(decision.allowed);
    assert_eq!(
        decision.route,
        Some(BackgroundExecutionRoute::IsolatedVirtualSession)
    );
    let notice = decision.notice.unwrap();
    assert!(!notice.steals_user_pointer);
    assert!(notice.survives_host_screen_lock);
}

#[rstest]
fn background_first_refuses_silent_foreground_steal_for_gpu_dcc_without_virtual_session() {
    let decision = plan_background_first_route(BackgroundRouteRequirements {
        policy: ExecutionBackgroundPolicy::BackgroundFirst,
        supports_semantic_or_in_process: false,
        requires_gpu_raw_input: true,
        isolated_virtual_session_attached: false,
    });
    assert!(!decision.allowed);
    assert_eq!(decision.route, None);
    assert!(decision.requires_user_confirmation_for_foreground);
    assert!(
        decision
            .guidance
            .as_deref()
            .unwrap()
            .contains("CreateDesktopW")
    );
}

#[rstest]
fn foreground_explicit_is_allowed_with_clear_pointer_notice() {
    let decision = plan_background_first_route(BackgroundRouteRequirements {
        policy: ExecutionBackgroundPolicy::ForegroundExplicit,
        supports_semantic_or_in_process: false,
        requires_gpu_raw_input: true,
        isolated_virtual_session_attached: false,
    });
    assert!(decision.allowed);
    assert_eq!(
        decision.route,
        Some(BackgroundExecutionRoute::ExplicitForeground)
    );
    let notice = decision.notice.unwrap();
    assert!(notice.steals_user_pointer);
    assert!(!notice.survives_host_screen_lock);
}

#[rstest]
fn isolated_win32_desktop_creates_and_cleans_up_cleanly() {
    let desk = IsolatedWin32Desktop::create("DccCuaUnit").expect("CreateDesktopW should succeed");
    assert!(
        desk.qualified_desktop_name()
            .starts_with(r"WinSta0\DccCuaUnit_")
    );
    assert!(!desk.raw_handle().is_null());
    drop(desk);
}

#[rstest]
fn display_keep_awake_guard_acquires_and_restores() {
    let guard = DisplayKeepAwakeGuard::acquire();
    assert!(guard.is_active());
    drop(guard);
}

#[rstest]
fn host_capability_probe_reports_session_and_win32_support() {
    let caps = probe_virtual_session_capabilities();
    assert!(caps.win32_create_desktop_supported);
    assert!(caps.current_session_id.is_some());
}
