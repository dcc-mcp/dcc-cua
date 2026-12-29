use super::*;
use crate::contracts::{AccessibilitySnapshotOptions, AccessibilitySnapshotScope};
use rstest::rstest;
use serde_json::json;

fn element(index: u64, name: &str, role: &str, value: &str) -> Value {
    json!({
        "element_index": index,
        "element_token": format!("snapshot:{index}"),
        // Stable backend identity so structural matches can publish a rebind.
        "element_identity": format!("stable:{name}"),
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
fn unchanged_labels_cannot_rebind_across_a_native_owner_change() {
    let mut before = element(0, "Sample", "Button", "");
    before["process_id"] = json!(40);
    before["native_window_handle"] = json!(80);
    for (field, next) in [
        ("process_id", json!(41)),
        ("native_window_handle", json!(81)),
        ("element_identity", json!("recreated")),
    ] {
        let mut after = before.clone();
        after["element_token"] = json!("new:0");
        after[field] = next;
        let diff = diff_elements(&root(vec![before.clone()]), &root(vec![after]));
        assert!(diff.token_rebind.is_empty(), "{field}");
        assert_eq!(diff.changed.len(), 1);
    }
}

#[rstest]
fn header_maps_document_metadata_and_focus() {
    let (response, _) = apply_options(
        root(vec![element(0, "Email", "Edit", "")]),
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
        root(vec![element(0, "Email", "Edit", "a@b.test")]),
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
    // "Go" stays identical, "Email" changes value, and "New" replaces "Old"
    // with a different automation id (a genuine remove + add).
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
    let (response, cached) = apply_options(after, options, Some(&before));

    assert_eq!(response["diff"]["added_count"], 1);
    assert_eq!(response["diff"]["removed_count"], 1);
    assert_eq!(response["diff"]["changed_count"], 1);
    assert_eq!(response["diff"]["added"][0]["name"], "New");
    assert_eq!(response["diff"]["removed"][0]["name"], "Old");
    assert_eq!(response["diff"]["changed"][0]["name"], "Email");
    assert_eq!(
        response["diff"]["changed"][0]["changes"]["value"]["to"],
        "changed@example.test"
    );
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
    let (response, _) = apply_options(after, options, Some(&before));
    assert!(response.get("diff").is_none());
}

#[rstest]
fn scope_is_propagated_to_wire() {
    let options = AccessibilitySnapshotOptions {
        scope: AccessibilitySnapshotScope::Document,
        ..Default::default()
    };
    let (response, _) = apply_options(root(vec![]), options, None);
    assert_eq!(response["snapshot_scope"], "document");
}

#[rstest]
fn repeated_identities_are_matched_positionally_and_decrease_reports_removal() {
    // Two nodes share all identity fields; they must pair one-to-one instead of
    // collapsing onto the first match. A reduced count must surface a removal.
    let before = root(vec![
        element(0, "Row", "ListItem", ""),
        element(1, "Row", "ListItem", ""),
    ]);
    let after = root(vec![element(0, "Row", "ListItem", "")]);
    let diff = diff_elements(&before, &after);
    assert_eq!(diff.added.len(), 0);
    assert_eq!(diff.changed.len(), 0);
    assert_eq!(diff.removed.len(), 1);
}

#[rstest]
fn rename_is_reported_as_a_change_not_a_remove_and_add() {
    // A rename keeps the structural identity (role / automation id / class)
    // and changes only the name. The helper ties automation_id to name, so
    // build these two nodes explicitly to model a genuine rename.
    let before_node = json!({
        "element_index": 0, "element_token": "snapshot:0",
        "role": "Button", "name": "Old name",
        "automation_id": "stable-id", "class_name": "Control",
        "value": "", "enabled": true, "checked": null, "selected": null,
        "focused": false, "offscreen": false, "policy_tier": "task_grant",
    });
    let after_node = json!({
        "element_index": 0, "element_token": "snapshot:2:0",
        "role": "Button", "name": "New name",
        "automation_id": "stable-id", "class_name": "Control",
        "value": "", "enabled": true, "checked": null, "selected": null,
        "focused": false, "offscreen": false, "policy_tier": "task_grant",
    });
    let diff = diff_elements(&root(vec![before_node]), &root(vec![after_node]));
    assert_eq!(diff.added.len(), 0);
    assert_eq!(diff.removed.len(), 0);
    assert_eq!(diff.changed.len(), 1);
    assert_eq!(diff.changed[0]["changes"]["name"]["from"], "Old name");
    assert_eq!(diff.changed[0]["changes"]["name"]["to"], "New name");
}

#[rstest]
fn empty_diff_projected_text_is_empty_and_all_tokens_can_rebind() {
    let before = root(vec![element(0, "Email", "Edit", "")]);
    let mut after = before.clone();
    after["snapshot_id"] = json!("snapshot-2");
    after["elements"][0]["element_token"] = json!("snapshot:2:0");

    let options = AccessibilitySnapshotOptions {
        diff: true,
        ..Default::default()
    };
    let (response, cached) = apply_options(after, options, Some(&before));

    assert_eq!(response["elements"].as_array().unwrap().len(), 0);
    assert_eq!(response["node_count"], 0);
    assert_eq!(response["full_node_count"], 1);
    // No tree dump in the compact projection for an empty diff.
    assert_eq!(response["compact_text"], "");
    // The unchanged element's stale token has a published fresh token.
    assert_eq!(
        response["diff"]["token_rebind"]["snapshot:0"],
        "snapshot:2:0"
    );
    // The full actionable tree is still cached as the next baseline.
    assert_eq!(cached["elements"].as_array().unwrap().len(), 1);
}

#[rstest]
fn token_rebind_requires_unique_stable_identity_not_structural_heuristics() {
    // Two controls share a structural key (role/automation/class). Their names
    // are swapped between snapshots. The heuristic pairer may match them, but
    // because their stable backend identities are distinct, no executable
    // rebind may be published: otherwise old-A-token could map to new B.
    let node = |identity: &str, name: &str, token: &str| {
        json!({
            "element_index": 0,
            "element_token": token,
            "element_identity": identity,
            "role": "Button",
            "name": name,
            "automation_id": "shared-id",
            "class_name": "Control",
            "value": "", "enabled": true, "checked": null, "selected": null,
            "focused": false, "offscreen": false, "policy_tier": "task_grant",
        })
    };
    let before = root(vec![
        node("id-A", "First", "old:A"),
        node("id-B", "Second", "old:B"),
    ]);
    let after = root(vec![
        node("id-B", "First", "new:B"),
        node("id-A", "Second", "new:A"),
    ]);
    let diff = diff_elements(&before, &after);

    // The structural pairer matched by name, pairing old:A with new:B and
    // old:B with new:A. Their stable identities differ, so NO executable
    // rebind may be published: a caller must not be handed a token that
    // resolves to a different control through a legitimately-current fence.
    assert!(diff.token_rebind.is_empty());

    // When the same stable identity keeps the same structural key and name,
    // the rebind is published as before.
    let stable_before = root(vec![node("id-A", "First", "old:A")]);
    let stable_after = root(vec![node("id-A", "First", "new:A")]);
    let stable_diff = diff_elements(&stable_before, &stable_after);
    assert_eq!(stable_diff.token_rebind.get("old:A"), Some(&json!("new:A")));
}

#[rstest]
fn token_rebind_refuses_ambiguous_or_positional_identity() {
    // Same structural key and the SAME stable identity appearing twice means
    // the pairing cannot prove which element is which, so no rebind is safe.
    let node = |identity: &str, token: &str| {
        json!({
            "element_index": 0,
            "element_token": token,
            "element_identity": identity,
            "role": "ListItem", "name": "Row",
            "automation_id": "row", "class_name": "Control",
            "value": "", "enabled": true, "checked": null, "selected": null,
            "focused": false, "offscreen": false, "policy_tier": "task_grant",
        })
    };
    let before = root(vec![node("row", "old:0"), node("row", "old:1")]);
    let after = root(vec![node("row", "new:0"), node("row", "new:1")]);
    let diff = diff_elements(&before, &after);
    assert!(diff.token_rebind.is_empty());

    // No stable identity at all (e.g. positional fallback): never rebind.
    let positional_before = root(vec![element_without_identity("old:p")]);
    let positional_after = root(vec![element_without_identity("new:p")]);
    let diff = diff_elements(&positional_before, &positional_after);
    assert!(diff.token_rebind.is_empty());
}

fn element_without_identity(token: &str) -> Value {
    json!({
        "element_index": 0,
        "element_token": token,
        "role": "Button", "name": "Go",
        "automation_id": "go", "class_name": "Control",
        "value": "", "enabled": true, "checked": null, "selected": null,
        "focused": false, "offscreen": false, "policy_tier": "task_grant",
    })
}

#[rstest]
fn compact_text_of_full_snapshot_lists_every_element() {
    let (response, _) = apply_options(
        root(vec![
            element(0, "Email", "Edit", "a@b.test"),
            element(1, "Go", "Button", ""),
        ]),
        AccessibilitySnapshotOptions::default(),
        None,
    );
    assert_eq!(
        response["compact_text"],
        "[0] Edit \"Email\" value=a@b.test\n[1] Button \"Go\"\n"
    );
}
