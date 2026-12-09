use super::*;
use crate::contracts::{AccessibilitySnapshotOptions, AccessibilitySnapshotScope};
use rstest::rstest;
use serde_json::json;

fn element(index: u64, name: &str, role: &str, value: &str) -> Value {
    json!({
        "element_index": index,
        "element_token": format!("snapshot:{index}"),
        "role": role,
        "name": name,
        "automation_id": format!("id-{name}"),
        "class_name": "Control",
        "value": value,
        "enabled": true,
        "checked": null,
        "selected": null,
        "focused": false,
        "offscreen": false,
        "policy_tier": "task_grant",
    })
}

fn root(elements: Vec<Value>) -> Value {
    json!({
        "backend": "windows_uia",
        "snapshot_id": "snapshot-1",
        "document_title": "Example",
        "document_url": "https://example.test/",
        "focused_element": {"name": "Email", "role": "Edit"},
        "selected_elements": ["Option A"],
        "elements": elements,
    })
}

#[rstest]
fn header_maps_document_metadata_and_focus() {
    let (response, _) = apply_options(
        &root(vec![element(0, "Email", "Edit", "")]),
        AccessibilitySnapshotOptions::default(),
        None,
    );
    assert_eq!(response["document_title"], "Example");
    assert_eq!(response["document_url"], "https://example.test/");
    assert_eq!(response["focused_element"]["name"], "Email");
    assert_eq!(response["selected_elements"][0], "Option A");
    assert_eq!(response["snapshot_scope"], "all");
}

#[rstest]
fn compact_lines_render_index_role_name_and_value() {
    let (response, _) = apply_options(
        &root(vec![element(0, "Email", "Edit", "a@b.test")]),
        AccessibilitySnapshotOptions::default(),
        None,
    );
    assert_eq!(
        response["compact_text"],
        "[0] Edit \"Email\" value=a@b.test\n"
    );
}

#[rstest]
fn identical_trees_produce_empty_diff() {
    let before = root(vec![element(0, "Email", "Edit", "")]);
    let after = before.clone();
    let diff = diff_elements(&before, &after);
    assert!(diff.is_empty());
}

#[rstest]
fn diff_returns_only_added_removed_and_changed_nodes() {
    let before = root(vec![
        element(0, "Email", "Edit", ""),
        element(1, "Go", "Button", ""),
        element(2, "Old", "Text", ""),
    ]);
    let after = json!({
        "backend": "windows_uia",
        "snapshot_id": "snapshot-2",
        "document_title": "Example",
        "document_url": "https://example.test/",
        "elements": [
            element(0, "Email", "Edit", "changed@example.test"),
            element(1, "Go", "Button", ""),
            element(2, "New", "Text", ""),
        ],
    });

    let options = AccessibilitySnapshotOptions {
        diff: true,
        ..Default::default()
    };
    let (response, cached) = apply_options(&after, options, Some(&before));

    assert_eq!(response["diff"]["added_count"], 1);
    assert_eq!(response["diff"]["removed_count"], 1);
    assert_eq!(response["diff"]["changed_count"], 1);
    assert_eq!(response["diff"]["added"][0]["name"], "New");
    assert_eq!(response["diff"]["removed"][0]["name"], "Old");
    assert_eq!(response["diff"]["changed"][0]["name"], "Email");
    assert_eq!(response["diff"]["changed"][0]["changes"]["value"]["to"], "changed@example.test");
    assert_eq!(response["diff_from_state_id"], "snapshot-1");
    // Only changed and added nodes are transmitted in the projected response.
    assert_eq!(response["elements"].as_array().unwrap().len(), 2);
    assert_eq!(response["node_count"], 2);
    assert_eq!(response["full_node_count"], 3);
    // The full actionable tree is retained for semantic follow-up actions.
    assert_eq!(cached["elements"].as_array().unwrap().len(), 3);
}

#[rstest]
fn disable_diff_forces_full_tree() {
    let before = root(vec![element(0, "Email", "Edit", "")]);
    let after = root(vec![element(0, "Email", "Edit", "changed")]);
    let options = AccessibilitySnapshotOptions {
        diff: true,
        disable_diff: true,
        ..Default::default()
    };
    let (response, _) = apply_options(&after, options, Some(&before));
    assert!(response.get("diff").is_none());
}

#[rstest]
fn scope_is_propagated_to_wire() {
    let options = AccessibilitySnapshotOptions {
        scope: AccessibilitySnapshotScope::Document,
        ..Default::default()
    };
    let (response, _) = apply_options(&root(vec![]), options, None);
    assert_eq!(response["snapshot_scope"], "document");
}
