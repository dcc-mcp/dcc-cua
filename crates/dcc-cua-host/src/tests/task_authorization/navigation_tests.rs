use super::*;

#[test]
fn workbench_auto_panel_rejects_rail_actions_and_unbound_inputs() {
    let panel = NavigationProfile::WecomWorkbenchPanel;
    let rail = NavigationProfile::WecomWorkbenchRail;
    let methods = dcc_cua_protocol::guide::AUTO_METHODS.map(String::from);
    let mut a = navigation_action();
    a.action = "workbench_panel_open".into();
    let actions = std::slice::from_ref(&a);
    assert!(crate::valid_profile_scope(panel, &methods, actions));
    assert!(!crate::valid_profile_scope(rail, &methods, actions));
    assert!(!crate::valid_profile_scope(panel, &methods, &[]));
    assert!(!panel.permits_index(0) && !panel.permits_index(1));
    assert!(!crate::valid_profile_scope(
        panel,
        &dcc_cua_protocol::guide::CONSENT_METHODS.map(String::from),
        actions
    ));
}

#[test]
fn workbench_auto_rail_cannot_use_the_app_open_or_confirmation_grant() {
    let rail = NavigationProfile::WecomWorkbenchRail;
    let app = NavigationProfile::WecomWorkbenchRobotAuto;
    let methods = dcc_cua_protocol::guide::AUTO_METHODS.map(String::from);
    let confirm = dcc_cua_protocol::guide::CONSENT_METHODS.map(String::from);
    let inspect = ["workbench_auto_observe".into()];
    let mut permit = navigation_action();
    permit.action = "workbench_rail_open".into();
    let actions = std::slice::from_ref(&permit);
    assert!(crate::valid_profile_scope(rail, &inspect, &[]));
    assert!(!crate::valid_profile_scope(rail, &inspect, actions));
    assert!(crate::valid_profile_scope(rail, &methods, actions));
    assert!(!crate::valid_profile_scope(rail, &confirm, actions));
    assert!(!crate::valid_profile_scope(rail, &methods, &[]));
    assert!(!crate::valid_profile_scope(app, &methods, actions));
    assert!(!crate::valid_profile_scope(app, &inspect, &[]));
    permit.action = "workbench_auto_open".into();
    assert!(!crate::valid_profile_scope(rail, &methods, &[permit]));
    assert!(!rail.permits_index(0) && !rail.permits_index(1));
    assert_eq!(rail.targets().len(), 1);
    assert_eq!(rail.targets()[0].name, "工作台");
}

#[test]
fn workbench_auto_permissions_are_not_interchangeable() {
    let profile = NavigationProfile::WecomWorkbenchRobotAuto;
    let methods = dcc_cua_protocol::guide::AUTO_METHODS.map(String::from);
    let consent = dcc_cua_protocol::guide::CONSENT_METHODS.map(String::from);
    let probe = ["workbench_auto_probe".to_string()];
    let mut open = navigation_action();
    open.action = "workbench_auto_open".into();
    assert!(!profile.permits_index(0) && !profile.permits_index(1));
    assert!(crate::valid_profile_scope(
        profile,
        &methods,
        &[open.clone()]
    ));
    assert!(crate::valid_profile_scope(
        profile,
        &consent,
        &[open.clone()]
    ));
    assert!(!crate::valid_profile_scope(profile, &consent, &[]));
    assert!(!crate::valid_profile_scope(
        profile,
        &consent[1..],
        &[open.clone()]
    ));
    assert!(crate::valid_profile_scope(profile, &probe, &[]));
    assert!(!crate::valid_profile_scope(
        profile,
        &probe,
        &[open.clone()]
    ));
    assert!(!crate::valid_profile_scope(profile, &methods, &[]));
    assert!(!crate::valid_profile_scope(
        profile,
        &methods,
        &[navigation_action()]
    ));
    assert!(!crate::task_authorization::valid_scoped_methods(
        &methods,
        &[open.clone()],
        None
    ));
    assert!(!crate::task_authorization::valid_scoped_methods(
        &probe,
        &[],
        None
    ));
    for grant in [
        NavigationProfile::WecomWorkbenchRobot,
        NavigationProfile::WecomWorkbenchRobotOnly,
        NavigationProfile::WecomWorkbenchRobotRegion,
    ] {
        assert!(!crate::valid_profile_scope(
            grant,
            &methods,
            &[open.clone()]
        ));
        assert!(!crate::valid_profile_scope(grant, &probe, &[]));
    }
    let (issuer, _) = trusted_task_authorization_broker();
    let mut reg = browser_credential_registration(unix_time_millis() + 60_000);
    reg.allowed_browser_origins.clear();
    reg.allowed_host_methods = methods.to_vec();
    reg.allowed_actions = vec![open];
    assert!(issuer.register(reg.clone()).is_err());
    assert!(issuer.register_navigation(reg, profile).is_err());
    for method in consent.iter().chain(&probe) {
        let mut args = json!({"method":method,"params":{"session_id":"s","task_grant_id":"g","window_capability":"c"}});
        if method == "workbench_auto_confirm" {
            args["params"]["proposal_ref"] = json!("one-use");
            args["params"]["cue_hwnd"] = json!(14);
        }
        if method == "workbench_auto_presented" || method == "workbench_auto_open" {
            args["params"]["target_ref"] = json!("opaque");
            if method == "workbench_auto_presented" {
                args["params"]["cue_hwnd"] = json!(42);
            } else {
                args["params"]["presentation_ref"] = json!("opaque2");
            }
        }
        let request: Request = serde_json::from_value(args.clone()).unwrap();
        assert_eq!(request.window_method_scope().unwrap().3, method);
        // Mutations observe Esc through the guarded worker and retain their
        // completion outcome even if the transport is cancelled.
        assert_eq!(
            is_interruptible_connection_request(&request),
            method != "workbench_auto_open"
        );
        assert!(!is_parallel_request(&request));
        args["params"]["x"] = json!(123);
        assert!(serde_json::from_value::<Request>(args).is_err());
    }
}

#[test]
fn workbench_region_is_never_an_input_capability() {
    let profile = NavigationProfile::WecomWorkbenchRobotRegion;
    assert!(!profile.permits_index(0) && !profile.permits_index(1));
    assert!(profile.action().is_none());
    let methods = vec![
        "workbench_region_prepare".into(),
        "workbench_region_locate".into(),
    ];
    assert!(crate::valid_profile_scope(profile, &methods, &[]));
    assert!(!crate::valid_profile_scope(
        profile,
        &methods,
        &[navigation_action()]
    ));
    assert!(!crate::task_authorization::valid_scoped_methods(
        &methods,
        &[],
        None
    ));
    assert!(!crate::valid_profile_scope(
        NavigationProfile::WecomWorkbenchRobotOnly,
        &methods,
        &[]
    ));
    let (issuer, _) = trusted_task_authorization_broker();
    let mut reg = browser_credential_registration(unix_time_millis() + 60_000);
    reg.allowed_browser_origins.clear();
    reg.allowed_host_methods = methods;
    reg.allowed_actions.clear();
    assert!(issuer.register(reg).is_err());
    for method in ["workbench_region_prepare", "workbench_region_locate"] {
        let mut args = json!({"method":method,"params":{"session_id":"session","task_grant_id":"task","window_capability":"cap"}});
        if method == "workbench_region_locate" {
            args["params"]["bounds"] = json!({"x":-480,"y":250,"width":320,"height":180});
            args["params"]["region_ref"] = json!("opaque");
            args["params"]["user_confirmed"] = json!(true);
        }
        let r: Request = serde_json::from_value(args.clone()).unwrap();
        assert_eq!(r.window_method_scope().unwrap().3, method);
        assert!(is_interruptible_connection_request(&r));
        assert!(!is_parallel_request(&r));
        args["params"]["input"] = json!(true);
        assert!(serde_json::from_value::<Request>(args).is_err());
    }
}

#[test]
fn navigation_bot_action_is_not_interchangeable_with_two_step_authority() {
    let bot = NavigationProfile::WecomWorkbenchRobotOnly;
    let both = NavigationProfile::WecomWorkbenchRobot;
    let methods = vec![
        "navigation_observe".to_owned(),
        "navigation_click".to_owned(),
    ];
    let mut click = navigation_action();
    assert!(!crate::valid_profile_scope(bot, &methods, &[click.clone()]));
    click.action = "navigation_click_bot".into();
    assert!(crate::valid_profile_scope(bot, &methods, &[click.clone()]));
    assert!(!crate::valid_profile_scope(
        both,
        &methods,
        &[click.clone()]
    ));
    assert!(!crate::task_authorization::valid_scoped_methods(
        &methods,
        &[click.clone()],
        None
    ));
    click.secret_input = true;
    assert!(!crate::valid_profile_scope(bot, &methods, &[click]));
}

#[test]
fn navigation_hint_scope_is_a_closed_read_only_pair() {
    let read = vec!["navigation_observe".to_owned()];
    let both = vec![
        "navigation_observe".to_owned(),
        "navigation_click".to_owned(),
    ];
    assert!(crate::valid_navigation_scope(&read, &[]));
    assert!(!crate::valid_navigation_scope(
        &read,
        &[navigation_action()]
    ));
    assert!(!crate::valid_navigation_scope(&both, &[]));
    assert!(crate::valid_navigation_scope(&both, &[navigation_action()]));
    assert!(!crate::task_authorization::valid_scoped_methods(
        &read,
        &[],
        None
    ));
    let (issuer, _) = trusted_task_authorization_broker();
    let mut reg = browser_credential_registration(unix_time_millis() + 60_000);
    reg.allowed_browser_origins.clear();
    reg.allowed_host_methods = read;
    reg.allowed_actions.clear();
    assert!(issuer.register(reg).is_err());
}
use dcc_cua_protocol::guide::NavigationProfile;

fn navigation_action() -> TrustedTaskActionScope {
    serde_json::from_value(json!({"action":"navigation_click","input_kind":"navigation","authorization_category":"navigation","secret_input":false})).unwrap()
}

#[test]
fn navigation_cannot_be_minted_by_generic_broker_or_raw_grant() {
    let (issuer, _) = trusted_task_authorization_broker();
    let mut reg = browser_credential_registration(unix_time_millis() + 60_000);
    reg.allowed_browser_origins.clear();
    reg.allowed_host_methods = vec!["navigation_observe".into(), "navigation_click".into()];
    reg.allowed_actions = vec![navigation_action()];
    reg.validate().unwrap();
    assert!(issuer.register(reg.clone()).is_err());
    reg.allowed_actions.clear();
    assert!(
        issuer
            .register_navigation(reg.clone(), NavigationProfile::WecomWorkbenchRobot)
            .is_err()
    );
    reg.allowed_actions = vec![navigation_action()];
    reg.allowed_host_methods.push("execute_action".into());
    assert!(
        issuer
            .register_navigation(reg, NavigationProfile::WecomWorkbenchRobot)
            .is_err()
    );
}

#[tokio::test]
async fn navigation_action_is_refused_on_existing_lease_before_dispatch() {
    let (_issuer, authority, lease) = observation_only_lease().await;
    let (driver, calls) = observation_only_test_driver();
    let mut host = cached_host_session(&driver);
    host.capability = lease.window_capability.clone();
    host.task_authorization_host = Some(authority);
    host.task_authorization = Some(lease.clone());
    let mut sessions = ConnectionSessions {
        connection_id: "connection-test".into(),
        ..Default::default()
    };
    sessions.windows.insert("session-1".into(), host);
    for method in ["navigation_observe", "navigation_click"] {
        let mut req = json!({"method":method,"params":{"session_id":"session-1","task_grant_id":"grant-1",
            "window_capability":lease.window_capability,"index":0}});
        if method == "navigation_click" {
            req["params"]["target_ref"] = json!(Uuid::new_v4().to_string());
        }
        let request: Request = serde_json::from_value(req.clone()).unwrap();
        assert_eq!(request.window_method_scope().unwrap().3, method);
        assert!(!is_parallel_request(&request));
        assert_eq!(
            is_interruptible_connection_request(&request),
            method == "navigation_observe"
        );
        assert!(
            task_authorization_scope::enforce_task_authorized_method(&mut sessions, &request)
                .is_err()
        );
        req["params"]["x"] = json!(1);
        assert!(serde_json::from_value::<Request>(req).is_err());
    }
    assert_eq!(calls.load(std::sync::atomic::Ordering::Relaxed), 0);
}
