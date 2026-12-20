use rstest::rstest;
use serde_json::json;

use super::*;

#[rstest]
fn native_dialog_pane_controls_get_role_from_class() {
    assert_eq!(
        role(&json!({"control_type": "ControlType.Pane", "class_name": "Edit"})),
        "Edit"
    );
    assert_eq!(
        role(&json!({"control_type": "ControlType.Pane", "class_name": "Button"})),
        "Button"
    );
    assert_eq!(
        role(&json!({"control_type": "ControlType.Pane", "class_name": "ComboBox"})),
        "ComboBox"
    );
}

#[rstest]
fn role_falls_back_to_automation_id_when_class_missing() {
    assert_eq!(
        role(&json!({"control_type": "ControlType.Pane", "automation_id": "1148"})),
        "Edit"
    );
    assert_eq!(
        role(&json!({"control_type": "ControlType.Pane", "automation_id": "1"})),
        "Button"
    );
}

#[rstest]
fn role_keeps_unrecognized_class_authoritative_over_automation_id() {
    // A reported but unrecognized class is authoritative: the file-dialog
    // automation ids must not override it and misreport the role.
    assert_eq!(
        role(
            &json!({"control_type": "ControlType.Pane", "class_name": "DirectUIHWND", "automation_id": "1148"})
        ),
        "Pane"
    );
}

#[rstest]
fn role_preserves_normal_control_types() {
    assert_eq!(
        role(&json!({"control_type": "ControlType.Window"})),
        "Window"
    );
    assert_eq!(role(&json!({"control_type": "Edit"})), "Edit");
    assert_eq!(
        role(&json!({"control_type": "ControlType.Pane", "class_name": "Static"})),
        "Pane"
    );
}

#[rstest]
fn normalize_exposes_roles_and_native_edit_value() {
    let raw = json!({"root": {
        "runtime_id": "1",
        "control_type": "ControlType.Pane",
        "class_name": "Edit",
        "automation_id": "1148",
        "name": "File name:",
        "value": "C:/pic.png"
    }});
    let (snapshot, _) = normalize(&raw).unwrap();
    let element = &snapshot["elements"][0];
    assert_eq!(element["role"], "Edit");
    assert_eq!(element["value"], "C:/pic.png");
}

#[rstest]
#[case(json!("System.Collections.Specialized.OrderedDictionary"))]
#[case(json!({"children": "truncated"}))]
fn normalize_rejects_malformed_tree_nodes(#[case] root: serde_json::Value) {
    assert!(normalize(&json!({"root": root})).is_err());
}
