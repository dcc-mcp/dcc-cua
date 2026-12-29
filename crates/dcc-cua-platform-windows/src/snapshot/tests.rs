use rstest::rstest;
use serde_json::json;

use super::*;

fn scoped_tree() -> Value {
    json!({
        "snapshot_scope": "all",
        "scope_anchors": [
            {"hwnd":10, "pid":100, "thread":8, "born":123, "kind":"host"},
            {"hwnd":12, "pid":110, "thread":9, "born":234, "kind":"webview"}
        ],
        "root": {"runtime_id":"top", "process_id":100, "native_window_handle":10,
            "scope_anchor":10, "control_type":"ControlType.Window", "children":[
                {"runtime_id":"web", "process_id":110, "native_window_handle":12,
                 "scope_anchor":12, "children":[
                    {"runtime_id":"leaf", "process_id":110, "native_window_handle":0,
                     "control_type":"ControlType.Document","scope_anchor":12, "children":[]}
                ]}
            ]}
    })
}

fn read_scoped(
    raw: &Value,
    scope: crate::UiaSnapshotScope,
) -> Result<(Value, SnapshotState), UiaError> {
    normalize_scoped(
        raw,
        crate::UiaTarget {
            process_id: 100,
            window_handle: 10,
        },
        scope,
        123,
        8,
    )
}

#[rstest]
fn scoped_snapshot_checks_host_and_virtual_document_before_minting_tokens() {
    use crate::UiaSnapshotScope::{All, Chrome, Document};
    let mut tree = scoped_tree();
    let (view, _) = read_scoped(&tree, All).unwrap();
    assert_eq!(view["node_count"], 3);
    assert!(!view.to_string().contains("scope_anchor"));
    assert!(read_scoped(&tree, Chrome).is_err());
    tree["snapshot_scope"] = json!("chrome");
    assert!(read_scoped(&tree, Chrome).is_err());
    tree["root"] = tree["root"]["children"][0]["children"][0].take();
    tree["snapshot_scope"] = json!("all");
    assert!(read_scoped(&tree, All).is_err());
    tree["snapshot_scope"] = json!("document");
    assert!(read_scoped(&tree, Document).is_ok());
    tree["root"]["process_id"] = json!(222);
    tree["root"]["name"] = json!("PRIVATE-FIXTURE");
    let error = read_scoped(&tree, Document).unwrap_err();
    assert!(!error.to_string().contains("PRIVATE-FIXTURE"));
}

#[rstest]
fn scoped_snapshot_rejects_mixed_instances_and_displaced_subtrees() {
    for (path, replacement) in [
        ("/root/native_window_handle", 11),
        ("/root/process_id", 200),
        ("/scope_anchors/0/born", 124),
        ("/scope_anchors/0/thread", 12),
        ("/scope_anchors/1/born", 97),
        ("/root/children/0/process_id", 210),
        ("/root/children/0/native_window_handle", 55),
        ("/root/children/0/children/0/scope_anchor", 10),
        ("/root/children/0/children/0/process_id", 210),
    ] {
        let mut tree = scoped_tree();
        *tree.pointer_mut(path).unwrap() = json!(replacement);
        assert!(
            read_scoped(&tree, crate::UiaSnapshotScope::All).is_err(),
            "{path}"
        );
    }
}

#[rstest]
fn summary_cannot_be_copied_from_an_unobserved_document_or_focus() {
    for (field, value) in [
        ("document_title", json!("PRIVATE-FIXTURE")),
        (
            "document_url",
            json!("https://example.invalid/PRIVATE-FIXTURE"),
        ),
        ("selected_elements", json!(["PRIVATE-FIXTURE"])),
        ("focused_element", json!({"name":"PRIVATE-FIXTURE"})),
        ("focus_runtime_id", json!("PRIVATE-FIXTURE")),
    ] {
        let mut raw = scoped_tree();
        raw["document_anchor"] = json!(12);
        raw["focus_anchor"] = json!(12);
        raw[field] = value;
        let err = read_scoped(&raw, crate::UiaSnapshotScope::All).unwrap_err();
        assert!(!err.to_string().contains("PRIVATE-FIXTURE"));
    }
}

#[rstest]
fn reused_runtime_id_cannot_rebind_to_another_renderer_generation() {
    let mut tree = scoped_tree();
    let (old, prior) = read_scoped(&tree, crate::UiaSnapshotScope::All).unwrap();
    tree["scope_anchors"][1]["born"] = json!(567);
    let (live, current) = read_scoped(&tree, crate::UiaSnapshotScope::All).unwrap();
    let leaf = &old["elements"][2];
    assert_ne!(
        leaf["element_identity"],
        live["elements"][2]["element_identity"]
    );
    assert!(
        resolve_index_with_history(&current, &[prior], None, leaf["element_token"].as_str())
            .is_err()
    );
}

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
