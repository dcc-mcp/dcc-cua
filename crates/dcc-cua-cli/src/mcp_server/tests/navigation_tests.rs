use super::*;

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
