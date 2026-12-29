use super::*;
use rstest::rstest;
use serde_json::json;

fn tree(path: &Path) -> Value {
    let dir = path.parent().unwrap().display();
    let body = format!(
        "警告: 正在尝试从不受信任的位置加载插件 dcc_mcp_maya_plugin.py。\n\n关于此插件:\n名称: dcc_mcp_maya_plugin.py\n位置: {dir}\n\n您要执行什么操作？\n\n选择“允许”将加载插件。\n选择“拒绝”将阻止加载插件。"
    );
    let mut nodes = json!([
        {"role":"Window","class_name":"QDialog","depth":0,"name":TITLE,"native_window_handle":22},
        {"role":"Text","class_name":"QmayaLabel","name":body},
        {"role":"CheckBox","class_name":"QmayaCheckBox","name":"应用于此位置中的所有插件","checked":false,"offscreen":false},
        {"role":"Button","class_name":"QPushButton","name":"允许","element_token":"native-ref","enabled":true,"offscreen":false,"policy_category":"plugin_trust","policy_tier":"action_confirmation","invoke_pattern_available":true}
    ]);
    for node in nodes.as_array_mut().unwrap() {
        node["process_id"] = json!(11);
    }
    json!({"backend":"windows_uia","accessibility_available":true,"degraded":false,"elements":nodes})
}
#[rstest]
fn accepts_only_bound_warning_for_one_file() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(PLUGIN);
    let root = tree(&path);
    assert!(proof(&root, 11, 22, &path).is_some());
    assert!(proof(&root, 11, 23, &path).is_none());
    assert!(proof(&root, 12, 22, &path).is_none());
    assert!(proof(&root, 11, 22, &dir.path().join("different").join(PLUGIN)).is_none());
    for (index, key, bad) in [
        (0, "name", json!("Maya")),
        (2, "checked", Value::Null),
        (2, "checked", json!(true)),
        (3, "offscreen", json!(true)),
        (3, "invoke_pattern_available", json!(false)),
        (3, "policy_tier", json!("task_grant")),
        (3, "policy_category", json!("ordinary")),
    ] {
        let mut changed = root.clone();
        changed["elements"][index][key] = bad;
        assert!(proof(&changed, 11, 22, &path).is_none());
    }
    let mut ambiguous = root.clone();
    ambiguous["elements"]
        .as_array_mut()
        .unwrap()
        .push(root["elements"][3].clone());
    assert!(proof(&ambiguous, 11, 22, &path).is_none());
}

#[rstest]
fn lock_retains_approved_digest_and_executable_until_delivery() {
    let dir = tempfile::tempdir().unwrap();
    let exe = dir.path().join("maya.exe");
    let file = dir.path().join(PLUGIN);
    std::fs::write(&exe, b"host").unwrap();
    std::fs::write(&file, b"approved").unwrap();
    let (pin, held) = open_verified(&exe, &file).unwrap();
    assert!(pin.valid());
    assert!(pin.matches(&open_verified(&exe, &file).unwrap().0));
    #[cfg(windows)]
    assert!(std::fs::write(&file, b"changed").is_err());
    drop(held);
    std::fs::write(&file, b"changed").unwrap();
    assert!(!pin.matches(&open_verified(&exe, &file).unwrap().0));
    assert!(open_verified(&file, &exe).is_err());
    assert!(open_verified(&exe, &exe).is_err());
    assert!(open_verified(&exe, &dir.path().join("x").join("..").join(PLUGIN)).is_err());
}

#[rstest]
fn only_a_single_background_invoke_with_a_token_can_use_the_choice() {
    let valid = json!({"action":"click","intent":"trust one plug-in","input_kind":"semantic","element_token":"verified-token","delivery_mode":"background"});
    assert!(require_click(&serde_json::from_value(valid.clone()).unwrap()).is_ok());
    for (key, value) in [
        ("action", json!("toggle")),
        ("input_kind", json!("raw_input")),
        ("element_token", Value::Null),
        ("delivery_mode", json!("foreground")),
        ("keys", json!(["ENTER"])),
        ("text", json!("ignored")),
        ("input_backend_id", json!("windows_uia")),
        ("x", json!(0)),
    ] {
        let mut action = valid.clone();
        action[key] = value;
        assert!(
            require_click(&serde_json::from_value(action).unwrap()).is_err(),
            "{key}"
        );
    }
}

#[rstest]
fn only_semantic_plugin_clicks_can_be_requested() {
    let scope = json!({"action":"click","input_kind":"semantic","authorization_category":"plugin_trust","secret_input":false});
    let parse = |value| {
        serde_json::from_value::<crate::TrustedTaskActionScope>(value)
            .unwrap()
            .validate()
    };
    assert!(parse(scope.clone()));
    for (key, value) in [
        ("action", json!("toggle")),
        ("input_kind", json!("raw_input")),
        ("browser_origin", json!("https://example.test")),
        ("secret_input", json!(true)),
    ] {
        let mut other = scope.clone();
        other[key] = value;
        assert!(!parse(other));
    }
}
