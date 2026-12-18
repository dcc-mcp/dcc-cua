use super::*;

#[test]
fn workbench_auto_panel_requires_its_own_action_and_rejects_one_step_reuse() {
    let mut q = task();
    q["navigation_profile"] = json!("wecom_workbench_panel");
    q["allowed_methods"] = json!(dcc_cua_protocol::guide::AUTO_METHODS);
    q["allowed_actions"][0]["action"] = json!("workbench_panel_open");
    assert_eq!(valid(q.clone()), cfg!(windows));
    for wrong in [
        "workbench_rail_open",
        "workbench_auto_open",
        "navigation_click_bot",
    ] {
        let mut bad = q.clone();
        bad["allowed_actions"][0]["action"] = json!(wrong);
        assert!(!valid(bad));
    }
    q["allowed_methods"] = json!(["workbench_auto_observe"]);
    assert!(!valid(q.clone()));
    q["allowed_actions"] = json!([]);
    assert_eq!(valid(q.clone()), cfg!(windows));
    q["allowed_methods"] = json!(["workbench_auto_probe"]);
    assert!(!valid(q));
}

#[test]
fn workbench_auto_rail_observation_never_borrows_an_app_grant() {
    let mut request = task();
    request["navigation_profile"] = json!("wecom_workbench_rail");
    request["allowed_methods"] = json!(dcc_cua_protocol::guide::AUTO_METHODS);
    request["allowed_actions"][0]["action"] = json!("workbench_rail_open");
    assert_eq!(valid(request.clone()), cfg!(windows));
    for (field, value) in [
        ("navigation_profile", json!("wecom_workbench_robot_auto")),
        (
            "allowed_methods",
            json!(dcc_cua_protocol::guide::CONSENT_METHODS),
        ),
        ("allowed_methods", json!(["workbench_auto_observe"])),
        ("allowed_actions", json!([])),
        ("allow_recording", json!(true)),
        ("observation_mode", json!("pixels_only")),
    ] {
        let mut bad = request.clone();
        bad[field] = value;
        assert!(!valid(bad));
    }
    request["allowed_methods"] = json!(["workbench_auto_observe"]);
    request["allowed_actions"] = json!([]);
    assert_eq!(valid(request.clone()), cfg!(windows));
    request["allowed_methods"] = json!(["workbench_auto_probe"]);
    assert!(!valid(request));
}

#[test]
fn workbench_auto_requires_separate_local_profile_and_closed_parameters() {
    let mut auto = task();
    auto["navigation_profile"] = json!("wecom_workbench_robot_auto");
    auto["allowed_methods"] = json!(dcc_cua_protocol::guide::AUTO_METHODS);
    auto["allowed_actions"][0]["action"] = json!("workbench_auto_open");
    let mut probe = auto.clone();
    probe["allowed_methods"] = json!(["workbench_auto_probe"]);
    probe["allowed_actions"] = json!([]);
    let mut consent = auto.clone();
    consent["allowed_methods"] = json!(dcc_cua_protocol::guide::CONSENT_METHODS);
    for sample in [&auto, &probe, &consent] {
        assert_eq!(valid(sample.clone()), cfg!(windows));
        for (field, value) in [
            ("navigation_profile", json!("wecom_workbench_robot_only")),
            ("navigation_profile", json!("wecom_workbench_robot_region")),
            ("allowed_methods", json!(["workbench_auto_open"])),
            (
                "allowed_methods",
                json!(["workbench_auto_probe", "workbench_auto_open"]),
            ),
            ("allowed_actions", task()["allowed_actions"].clone()),
            ("allow_recording", json!(true)),
            ("observation_mode", json!("pixels_only")),
            ("surface", json!("browser")),
        ] {
            let mut bad = sample.clone();
            bad[field] = value;
            assert!(!valid(bad), "{field}");
        }
    }
    let id = uuid::Uuid::new_v4().to_string();
    let ack = uuid::Uuid::new_v4().to_string();
    for (method, params) in [
        ("workbench_auto_probe", json!({})),
        ("workbench_auto_observe", json!({})),
        (
            "workbench_auto_confirm",
            json!({"proposal_ref":id,"cue_hwnd":42}),
        ),
        (
            "workbench_auto_presented",
            json!({"target_ref":id,"cue_hwnd":42}),
        ),
        (
            "workbench_auto_open",
            json!({"target_ref":id,"presentation_ref":ack}),
        ),
    ] {
        validate_task_method_params(method, &params).unwrap();
        for field in [
            "bounds",
            "pixels",
            "user_confirmed",
            "shown",
            "input",
            "label",
            "index",
            "presenter_pid",
        ] {
            let mut bad = params.clone();
            bad[field] = json!(true);
            assert!(validate_task_method_params(method, &bad).is_err());
        }
    }
    assert!(
        validate_task_method_params(
            "workbench_auto_presented",
            &json!({"target_ref":id,"cue_hwnd":0})
        )
        .is_err()
    );
    assert!(
        validate_task_method_params(
            "workbench_auto_open",
            &json!({"target_ref":id,"presentation_ref":""})
        )
        .is_err()
    );
    assert!(coordination::mutation("workbench_auto_open"));
}

#[test]
fn workbench_auto_remote_errors_are_closed_categories() {
    for (raw, reason) in [
        ("invalid_target", "target"),
        ("foreground_activation_refused", "focus_lost"),
        ("task_authorization_denied", "authorization"),
        ("user_interrupted", "interrupted"),
        ("timeout", "timeout"),
        ("overlay_exclusion_unavailable", "overlay_exclusion"),
        ("unknown_session", "session"),
        ("private fixture text", "host"),
    ] {
        assert_eq!(start_contract::automatic_failure_reason(raw), reason);
    }
}

#[test]
fn workbench_region_is_a_separate_local_observation_grant() {
    let mut r = task();
    r["navigation_profile"] = json!("wecom_workbench_robot_region");
    r["allowed_actions"] = json!([]);
    r["allowed_methods"] = json!(["workbench_region_prepare", "workbench_region_locate"]);
    assert_eq!(valid(r.clone()), cfg!(windows));
    let mut server = test_server();
    server.host_route = Default::default();
    assert!(server.prepare_task(r.clone()).is_err());
    for (key, value) in [
        ("navigation_profile", json!("wecom_workbench_robot_only")),
        ("navigation_profile", Value::Null),
        ("allowed_methods", json!(["workbench_region_locate"])),
        ("allowed_methods", json!(["navigation_observe"])),
        (
            "allowed_methods",
            json!([
                "workbench_region_prepare",
                "workbench_region_locate",
                "snapshot"
            ]),
        ),
        ("allowed_actions", task()["allowed_actions"].clone()),
        ("allow_recording", json!(true)),
        ("surface", json!("browser")),
        ("observation_mode", json!("pixels_only")),
    ] {
        let mut bad = r.clone();
        bad[key] = value;
        assert!(!valid(bad));
    }
    let good = json!({"region_ref":"once","user_confirmed":true,"bounds":{"x":-810,"y":305,"width":310,"height":140}});
    validate_task_method_params("workbench_region_locate", &good).unwrap();
    assert!(validate_task_method_params("workbench_region_prepare", &good).is_err());
    for extra in [
        "text",
        "query",
        "profile",
        "screenshot",
        "image",
        "capture_after",
        "click",
        "pid",
        "action",
    ] {
        let mut bad = good.clone();
        bad[extra] = json!(true);
        assert!(validate_task_method_params("workbench_region_locate", &bad).is_err());
    }
}

#[test]
fn navigation_bot_contract_is_independent_and_read_only_by_default() {
    let manifest = crate::manifest::document_for_platform(cfg!(windows));
    for capability in [
        "scoped_navigation_bot_v1",
        "scoped_navigation_host_diagnostics_v1",
    ] {
        assert_eq!(
            manifest["host"]["capabilities"]
                .as_array()
                .unwrap()
                .iter()
                .any(|c| c == capability),
            cfg!(windows)
        );
    }
    let mut bot = task();
    bot["navigation_profile"] = json!("wecom_workbench_robot_only");
    assert!(!valid(bot.clone()));
    bot["allowed_actions"][0]["action"] = json!("navigation_click_bot");
    assert_eq!(valid(bot.clone()), cfg!(windows));
    let mut wrong = bot.clone();
    wrong["navigation_profile"] = json!("wecom_workbench_robot");
    assert!(!valid(wrong));
    bot["allowed_actions"] = json!([]);
    assert!(!valid(bot.clone()));
    bot["allowed_methods"] = json!(["navigation_observe"]);
    assert_eq!(valid(bot), cfg!(windows));
    validate_task_method_params(
        "navigation_observe",
        &json!({"index":1,"host_diagnostics":true}),
    )
    .unwrap();
    for method in ["guide_target", "navigation_click"] {
        assert!(
            validate_task_method_params(method, &json!({"index":1,"host_diagnostics":true}))
                .is_err()
        );
    }
    assert!(
        validate_task_method_params(
            "navigation_observe",
            &json!({"index":1,"host_diagnostics":"true"})
        )
        .is_err()
    );
}

#[test]
fn navigation_start_errors_use_only_static_stages() {
    for (code, expected) in [
        ("task_authorization_denied", "authorization"),
        ("task_authorization_revoked", "authorization"),
        ("missing_window", "target_unavailable"),
        ("invalid_target", "target_unavailable"),
        ("user_interrupted", "interrupted"),
        ("timeout", "timeout"),
        ("private-detail", "host_startup"),
    ] {
        let error = HostClientError::Remote {
            code: code.into(),
            message: "private-detail".into(),
            response: json!({"window_title":"private-detail","window_handle":999}),
        };
        let reason = start_contract::navigation_open_failure(&error);
        let actual = tool_error_with_hint(
            "start_task",
            &task(),
            format!("{reason}; startup cleanup: private-detail"),
        );
        assert_eq!(
            actual,
            tool_result(
                json!({"ok":false,"status":"navigation_refused","automatic_retry":false,"refusal_stage":expected})
            )
        );
        assert!(!actual.to_string().contains("private-detail"));
    }
    for (message, expected) in [
        (startup_timeout("Host open_session", 1), "timeout"),
        (
            dcc_cua_host::TrustedTaskAuthorizationBrokerError::InvalidRegistration {
                reason: "guide window identity unavailable".into(),
            }
            .to_string(),
            "target_unavailable",
        ),
        (
            dcc_cua_host::TrustedTaskAuthorizationBrokerError::InvalidRegistration {
                reason: "navigation profile does not cover the target executable".into(),
            }
            .to_string(),
            "profile_mismatch",
        ),
        (
            "invalid task request: private-detail timeout".into(),
            "unavailable",
        ),
    ] {
        assert_eq!(start_contract::navigation_refusal_stage(&message), expected);
    }
}

#[cfg(windows)]
#[tokio::test]
async fn navigation_start_local_route_and_scope_are_distinct_without_window_access() {
    let mut server = test_server();
    server.host_route = Default::default();
    let mut hints = task();
    hints["allowed_methods"] = json!(["navigation_observe"]);
    for expected in ["scope", "local_route"] {
        let result = server
            .call_tool(json!({"name":"start_task","arguments":hints}))
            .await
            .unwrap();
        assert_eq!(
            result["structuredContent"],
            json!({"ok":false,"status":"navigation_refused","automatic_retry":false,"refusal_stage":expected})
        );
        hints["allowed_actions"] = json!([]);
        assert!(server.proposals.is_empty());
    }
}

#[test]
fn navigation_hints_have_no_action_or_selectors() {
    let mut hints = task();
    hints["allowed_methods"] = json!(["navigation_observe"]);
    assert!(!valid(hints.clone()));
    hints["allowed_actions"] = json!([]);
    assert_eq!(valid(hints.clone()), cfg!(windows));
    let manifest = crate::manifest::document_for_platform(cfg!(windows));
    assert_eq!(
        manifest["host"]["capabilities"]
            .as_array()
            .unwrap()
            .iter()
            .any(|cap| cap == "scoped_navigation_hints_v1"),
        cfg!(windows)
    );
    for (key, value) in [
        (
            "allowed_methods",
            json!(["navigation_observe", "execute_action"]),
        ),
        (
            "allowed_methods",
            json!(["navigation_observe", "navigation_click"]),
        ),
        (
            "guide_targets",
            json!([{"name":"Other","roles":["button"]}]),
        ),
        ("navigation_profile", Value::Null),
        ("observation_mode", json!("pixels_only")),
    ] {
        let mut changed = hints.clone();
        changed[key] = value;
        assert!(!valid(changed));
    }
    let mut server = test_server();
    server.host_route = Default::default();
    assert!(server.prepare_task(hints).is_err());
    assert!(server.proposals.is_empty());
}

fn task() -> Value {
    json!({"application_label":"fixture","surface":"window","target_process_id":42,"target_window_handle":7,
        "observation_mode":"semantic","navigation_profile":"wecom_workbench_robot",
        "allowed_methods":["navigation_observe","navigation_click"],
        "allowed_actions":[{"action":"navigation_click","input_kind":"navigation","authorization_category":"navigation","secret_input":false}]})
}

fn valid(value: Value) -> bool {
    serde_json::from_value::<PrepareTaskInput>(value)
        .is_ok_and(|input| start_contract::validate_task_start(&input, false).is_ok())
}

#[test]
fn navigation_capability_requires_exclusive_profile_and_action() {
    let manifest = crate::manifest::document_for_platform(cfg!(windows));
    assert_eq!(
        manifest["host"]["capabilities"]
            .as_array()
            .unwrap()
            .iter()
            .any(|v| v == "scoped_navigation_v1"),
        cfg!(windows)
    );
    assert_eq!(valid(task()), cfg!(windows));
    assert!(coordination::mutation("navigation_click"));
    assert!(!coordination::mutation("navigation_observe"));
    for (key, value) in [
        ("navigation_profile", Value::Null),
        ("navigation_profile", json!("other")),
        ("surface", json!("browser")),
        ("observation_mode", json!("pixels_only")),
        ("allowed_actions", json!([])),
        ("target_process_id", json!(0)),
        ("target_window_handle", json!(0)),
        (
            "guide_targets",
            json!([{"name":"Create","roles":["button"]}]),
        ),
        ("allowed_methods", json!(["guide_target"])),
        (
            "allowed_methods",
            json!(["navigation_observe", "navigation_click", "execute_action"]),
        ),
        (
            "allowed_methods",
            json!(["navigation_observe", "navigation_click", "snapshot"]),
        ),
        ("allow_recording", json!(true)),
    ] {
        let mut bad = task();
        bad[key] = value;
        assert!(!valid(bad), "{key}");
    }
    let mut bad = task();
    bad["allowed_actions"][0]["secret_input"] = json!(true);
    assert!(!valid(bad));
    let mut old = task();
    old.as_object_mut().unwrap().remove("navigation_profile");
    old["allowed_methods"] = json!(["guide_target"]);
    old["guide_targets"] = json!([{"name":"fixture","roles":["button"]}]);
    assert!(!valid(old));
}

#[test]
fn navigation_params_cannot_supply_selector_coordinate_or_secondary_action() {
    let good = json!({"index":0,"target_ref":Uuid::new_v4().to_string()});
    validate_task_method_params("navigation_click", &good).unwrap();
    validate_task_method_params("navigation_observe", &json!({"index":1})).unwrap();
    assert!(validate_task_method_params("navigation_observe", &good).is_err());
    for (field, value) in [
        ("target_ref", json!("invalid")),
        ("index", json!(2)),
        ("name", json!("Create")),
        ("roles", json!(["edit"])),
        ("x", json!(10)),
        ("capture_after", json!(true)),
        ("action", json!("send")),
    ] {
        let mut bad = good.clone();
        bad[field] = value;
        assert!(validate_task_method_params("navigation_click", &bad).is_err());
    }
}

#[test]
fn navigation_profile_owns_only_two_labels_and_expected_executable() {
    let p = dcc_cua_protocol::guide::NavigationProfile::WecomWorkbenchRobot;
    assert!(p.permits_executable("WXWork.exe"));
    assert!(!p.permits_executable("OtherWXWork.exe"));
    assert_eq!(
        p.targets()
            .iter()
            .map(|t| t.name.as_str())
            .collect::<Vec<_>>(),
        ["工作台", "智能机器人"]
    );
    assert!(!method_allowed(TaskSurface::Browser, "navigation_click"));
    let mut server = test_server();
    server.host_route = Default::default();
    assert!(server.prepare_task(task()).is_err());
    assert!(server.proposals.is_empty());
}
