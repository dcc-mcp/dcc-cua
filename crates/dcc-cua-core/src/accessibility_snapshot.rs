//! Post-processing for accessibility snapshots: compact summary metadata,
//! line-oriented text projection, and incremental tree diffing.
//!
//! These transformations are pure JSON operations so they are testable on any
//! host and never widen the exact-window authorization scope.

use serde_json::{Map, Value, json};

use crate::contracts::AccessibilitySnapshotOptions;

/// Identity fields used to decide whether two observed nodes are the same.
/// Element tokens embed a per-snapshot id, so they cannot be used for diffing;
/// these stable UIA identity fields can.
const COMPARED_KEYS: [&str; 8] = [
    "name",
    "value",
    "enabled",
    "checked",
    "selected",
    "focused",
    "offscreen",
    "policy_tier",
];

#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct ElementKey {
    role: String,
    automation_id: String,
    class_name: String,
    name: String,
    index: usize,
}

impl ElementKey {
    fn from_element(element: &Value, index: usize) -> Self {
        Self {
            role: element["role"].as_str().unwrap_or_default().to_owned(),
            automation_id: element["automation_id"]
                .as_str()
                .unwrap_or_default()
                .to_owned(),
            class_name: element["class_name"]
                .as_str()
                .unwrap_or_default()
                .to_owned(),
            name: element["name"].as_str().unwrap_or_default().to_owned(),
            index,
        }
    }
}

/// Result of diffing one observation against the previous one.
#[derive(Clone, Debug, Default)]
pub struct SnapshotDiff {
    pub added: Vec<Value>,
    pub removed: Vec<Value>,
    pub changed: Vec<Value>,
}

impl SnapshotDiff {
    #[must_use]
    #[allow(dead_code)]
    pub fn is_empty(&self) -> bool {
        self.added.is_empty() && self.removed.is_empty() && self.changed.is_empty()
    }

    #[must_use]
    pub fn added_count(&self) -> usize {
        self.added.len()
    }
}

/// Emit the compact one-line-per-element rendering:
/// `[idx] Role "Name" value=...`.
#[must_use]
pub fn compact_lines(root: &Value) -> String {
    let Some(elements) = root["elements"].as_array() else {
        return String::new();
    };
    let mut lines = String::new();
    for element in elements {
        let index = element["element_index"].as_u64().unwrap_or(0);
        let role = element["role"].as_str().unwrap_or("Element");
        let name = element["name"].as_str().unwrap_or_default();
        lines.push_str(&format!("[{index}] {role} \"{name}\""));
        let value = element["value"].as_str().unwrap_or_default();
        if !value.is_empty() {
            lines.push_str(&format!(" value={value}"));
        }
        lines.push('\n');
    }
    lines
}

/// Compare element content ignoring per-snapshot fields (index, token, depth).
fn content_equal(left: &Value, right: &Value) -> bool {
    COMPARED_KEYS.iter().all(|key| left[key] == right[key])
}

/// Diff two flat element arrays. Unchanged nodes are omitted; changed nodes
/// keep their *new* token so the caller can act on them directly.
#[must_use]
pub fn diff_elements(previous: &Value, current: &Value) -> SnapshotDiff {
    let previous = previous["elements"].as_array().cloned().unwrap_or_default();
    let current = current["elements"].as_array().cloned().unwrap_or_default();
    let previous_keys: Vec<ElementKey> = previous
        .iter()
        .enumerate()
        .map(|(index, element)| ElementKey::from_element(element, index))
        .collect();
    let current_keys: Vec<ElementKey> = current
        .iter()
        .enumerate()
        .map(|(index, element)| ElementKey::from_element(element, index))
        .collect();

    let mut added = Vec::new();
    let mut changed = Vec::new();
    for (index, element) in current.iter().enumerate() {
        let key = &current_keys[index];
        match previous_keys.iter().find(|candidate| {
            candidate.role == key.role
                && candidate.automation_id == key.automation_id
                && candidate.class_name == key.class_name
                && candidate.name == key.name
        }) {
            None => added.push(element.clone()),
            Some(previous_key) => {
                let before = &previous[previous_key.index];
                if !content_equal(before, element) {
                    let mut node = element.clone();
                    let mut changes = Map::new();
                    for field in COMPARED_KEYS {
                        let before_value = &before[field];
                        let after_value = &element[field];
                        if before_value != after_value {
                            changes.insert(
                                (*field).to_owned(),
                                json!({"from": before_value.clone(), "to": after_value.clone()}),
                            );
                        }
                    }
                    if let Some(object) = node.as_object_mut() {
                        object.insert("changes".into(), Value::Object(changes));
                    }
                    changed.push(node);
                }
            }
        }
    }
    let mut removed = Vec::new();
    for (index, element) in previous.iter().enumerate() {
        let key = &previous_keys[index];
        if !current_keys.iter().any(|candidate| {
            candidate.role == key.role
                && candidate.automation_id == key.automation_id
                && candidate.class_name == key.class_name
                && candidate.name == key.name
        }) {
            removed.push(element.clone());
        }
    }
    SnapshotDiff {
        added,
        removed,
        changed,
    }
}

/// Derive the document header. `title`/`url` are taken from backend-provided
/// metadata when available, and fall back to browser chrome patterns.
fn document_header(root: &Value) -> Value {
    let title = root["document_title"]
        .as_str()
        .filter(|value| !value.is_empty())
        .map(str::to_owned);
    let url = root["document_url"]
        .as_str()
        .filter(|value| !value.is_empty())
        .map(str::to_owned);
    let focused = root["focused_element"].clone();
    let selected = root["selected_elements"].clone();
    json!({
        "document_title": title,
        "document_url": url,
        "focused_element": focused,
        "selected_elements": selected,
    })
}

/// Apply snapshot options and return the wire payload plus the full root that
/// should be cached as the diff baseline.
///
/// The returned `root` always contains the full element array so semantic
/// actions and policy checks continue to resolve tokens against the complete
/// observation; only the wire `response` is projected down to the delta.
pub fn apply_options(
    full_root: &Value,
    options: AccessibilitySnapshotOptions,
    previous_full: Option<&Value>,
) -> (Value, Value) {
    let mut root = full_root.clone();
    let header = document_header(&root);
    root["document_title"] = header["document_title"].clone();
    root["document_url"] = header["document_url"].clone();
    root["focused_element"] = header["focused_element"].clone();
    root["selected_elements"] = header["selected_elements"].clone();
    root["compact_text"] = json!(compact_lines(&root));
    root["snapshot_scope"] = json!(options.scope.as_wire());

    // The cached baseline always retains the complete tree so semantic actions
    // and policy checks resolve against every actionable element.
    let mut cached = root.clone();
    if let Some(object) = cached.as_object_mut() {
        object.remove("compact_text");
    }

    let mut response = root;
    if options.diff_enabled()
        && let Some(previous) = previous_full
    {
        let previous_header = document_header(previous);
        let diff = diff_elements(previous, &response);
        let mut visible = Vec::new();
        visible.extend(diff.added.iter().cloned());
        visible.extend(diff.changed.iter().cloned());
        let removed_count = diff.removed.len();
        let changed_count = diff.changed.len();
        let summary = json!({
            "added": diff.added,
            "removed": diff.removed,
            "changed": diff.changed,
            "added_count": diff.added_count(),
            "removed_count": removed_count,
            "changed_count": changed_count,
        });
        if let Some(object) = response.as_object_mut() {
            object.insert("elements".into(), json!(visible));
            object.insert("diff".into(), summary);
            object.insert("diff_from_state_id".into(), previous["snapshot_id"].clone());
            object.insert("header_changed".into(), json!(previous_header != header));
            object.insert("node_count".into(), json!(visible.len()));
            object.insert("full_node_count".into(), json!(cached["elements"].as_array().map_or(0, Vec::len)));
        }
    }
    (response, cached)
}

#[cfg(test)]
mod tests;
