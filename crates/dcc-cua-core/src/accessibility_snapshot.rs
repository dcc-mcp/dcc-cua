//! Post-processing for accessibility snapshots: compact summary metadata,
//! line-oriented text projection, and incremental tree diffing.
//!
//! These transformations are pure JSON operations so they are testable on any
//! host and never widen the exact-window authorization scope.

use std::collections::HashMap;

use serde_json::{Map, Value, json};

use crate::contracts::AccessibilitySnapshotOptions;

/// Content fields compared to decide whether a matched node changed. Element
/// tokens embed a per-snapshot id, so they cannot be used for diffing; these
/// stable UIA fields can.
const COMPARED_KEYS: [&str; 11] = [
    "element_identity",
    "process_id",
    "native_window_handle",
    "name",
    "value",
    "enabled",
    "checked",
    "selected",
    "focused",
    "offscreen",
    "policy_tier",
];

/// Stable structural identity of a node. `name` is deliberately excluded so a
/// rename keeps its identity and is reported as a content change rather than an
/// unrelated removal plus addition.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
struct ElementKey {
    role: String,
    automation_id: String,
    class_name: String,
}

impl ElementKey {
    fn from_element(element: &Value) -> Self {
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
        }
    }
}

/// Stable backend identity emitted by the Windows UIA normalizer. Empty for
/// positional or unknown identities: structural heuristics (role / automation
/// id / class / name) are suitable for presenting a diff but are not proof of
/// element continuity and must never authorize an executable token rebind.
fn stable_identity(element: &Value) -> &str {
    element["element_identity"]
        .as_str()
        .filter(|value| !value.is_empty())
        .unwrap_or_default()
}

/// Count how often each stable backend identity occurs in a flat element
/// array. A rebind is only trustworthy when the identity is unique on both
/// sides, so an ambiguous match can never silently retarget an action.
fn identity_counts(elements: &[Value]) -> HashMap<&str, usize> {
    let mut counts: HashMap<&str, usize> = HashMap::new();
    for element in elements {
        let identity = stable_identity(element);
        if !identity.is_empty() {
            *counts.entry(identity).or_insert(0) += 1;
        }
    }
    counts
}

/// Result of diffing one observation against the previous one.
#[derive(Clone, Debug, Default)]
pub struct SnapshotDiff {
    pub added: Vec<Value>,
    pub removed: Vec<Value>,
    pub changed: Vec<Value>,
    /// Maps a token seen in the previous snapshot to the token of the same
    /// element in this snapshot. Element tokens embed the backend's per-snapshot
    /// id, so an unchanged element omitted from the projected delta cannot
    /// otherwise tell the caller its new token. The caller uses this map to
    /// rebind tokens before the next semantic action; the action path keeps
    /// its current-window, observation, and fence checks unchanged.
    pub token_rebind: Map<String, Value>,
}

impl SnapshotDiff {
    #[must_use]
    #[allow(dead_code)]
    pub fn is_empty(&self) -> bool {
        self.added.is_empty()
            && self.removed.is_empty()
            && self.changed.is_empty()
            && self.token_rebind.is_empty()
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
///
/// Nodes are matched by structural identity (role / automation id / class),
/// consuming one previous node per current node so duplicate identities are
/// handled positionally. A node with no remaining match is an addition; a
/// previous node that was never consumed is a removal. This makes a decreased
/// count visible as removals and a rename visible as a change rather than an
/// unrelated remove plus add.
#[must_use]
pub fn diff_elements(previous: &Value, current: &Value) -> SnapshotDiff {
    let previous = previous["elements"].as_array().cloned().unwrap_or_default();
    let current = current["elements"].as_array().cloned().unwrap_or_default();

    let mut by_key: HashMap<ElementKey, Vec<usize>> = HashMap::new();
    for (index, element) in previous.iter().enumerate() {
        by_key
            .entry(ElementKey::from_element(element))
            .or_default()
            .push(index);
    }
    // Executable token rebinds require a stable backend identity that is
    // unique on both sides. Structural key matches remain valid for diff
    // presentation only.
    let previous_identity_counts = identity_counts(&previous);
    let current_identity_counts = identity_counts(&current);
    // Previous nodes claimed by a current node (matched or changed).
    let mut consumed = vec![false; previous.len()];

    let mut added = Vec::new();
    let mut changed = Vec::new();
    let mut token_rebind = Map::new();
    for element in &current {
        let key = ElementKey::from_element(element);
        let match_index = by_key.get(&key).and_then(|candidates| {
            // Pair duplicate identities deterministically: an unconsumed node
            // with identical content first, then one with the same name, then
            // any remaining unconsumed node. Name/content are preferences only
            // for disambiguation, never identity gates, so a rename still
            // matches by its stable structural identity and is reported changed.
            let choose = |predicate: &dyn Fn(&usize) -> bool| {
                candidates
                    .iter()
                    .position(|index| !consumed[*index] && predicate(index))
                    .map(|position| candidates[position])
            };
            choose(&|index| content_equal(&previous[*index], element))
                .or_else(|| choose(&|index| previous[*index]["name"] == element["name"]))
                .or_else(|| choose(&|_| true))
        });

        match match_index {
            None => added.push(element.clone()),
            Some(index) => {
                consumed[index] = true;
                let before = &previous[index];
                // Publish an executable old -> new token mapping only when a
                // stable backend identity proves this is the same element:
                // present and unique in both snapshots. Role/automation/class
                // heuristics can pair two different controls that merely share
                // a structural key, and a fence built from the replacement
                // (or a positional path) cannot recover the original identity.
                // Such matches still appear in the diff for display, but never
                // in this executable rebind map.
                let identity = stable_identity(before);
                let same_stable_identity = !identity.is_empty()
                    && identity == stable_identity(element)
                    && before["process_id"] == element["process_id"]
                    && before["native_window_handle"] == element["native_window_handle"]
                    && previous_identity_counts.get(identity) == Some(&1)
                    && current_identity_counts.get(identity) == Some(&1);
                if same_stable_identity
                    && let (Some(old), Some(new)) = (
                        before["element_token"].as_str(),
                        element["element_token"].as_str(),
                    )
                    && old != new
                {
                    token_rebind.insert(old.to_owned(), json!(new));
                }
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
    let removed = previous
        .iter()
        .enumerate()
        .filter(|(index, _)| !consumed[*index])
        .map(|(_, element)| element.clone())
        .collect();
    SnapshotDiff {
        added,
        removed,
        changed,
        token_rebind,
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
        "document_url_sha256": root["document_url_sha256"],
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
    mut root: Value,
    options: AccessibilitySnapshotOptions,
    previous_full: Option<&Value>,
) -> (Value, Value) {
    let header = document_header(&root);
    root["document_title"] = header["document_title"].clone();
    root["document_url"] = header["document_url"].clone();
    root["focused_element"] = header["focused_element"].clone();
    root["selected_elements"] = header["selected_elements"].clone();
    root["snapshot_scope"] = json!(options.scope.as_wire());

    // The cached baseline always retains the complete tree so semantic actions
    // and policy checks resolve against every actionable element. It never
    // carries the projected text payload.
    let cached = root;
    let mut response = if let Some(previous) = previous_full.filter(|_| options.diff_enabled()) {
        let previous_header = document_header(previous);
        let diff = diff_elements(previous, &cached);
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
            "token_rebind": diff.token_rebind,
        });
        // Do not clone a complete element array just to replace it with a delta.
        let mut object: Map<_, _> = cached
            .as_object()
            .into_iter()
            .flatten()
            .filter(|(key, _)| key.as_str() != "elements")
            .map(|(key, value)| (key.clone(), value.clone()))
            .collect();
        object.insert("node_count".into(), json!(visible.len()));
        object.insert("elements".into(), Value::Array(visible));
        object.insert("diff".into(), summary);
        object.insert("diff_from_state_id".into(), previous["snapshot_id"].clone());
        object.insert("header_changed".into(), json!(previous_header != header));
        object.insert(
            "full_node_count".into(),
            json!(cached["elements"].as_array().map_or(0, Vec::len)),
        );
        Value::Object(object)
    } else {
        cached.clone()
    };
    // Generate the line-oriented text from the *projected* element set so an
    // incremental response transmits only the delta, not the entire tree.
    // An empty diff therefore carries an empty compact_text instead of a full
    // tree dump.
    response["compact_text"] = json!(compact_lines(&response));
    (response, cached)
}

#[cfg(test)]
mod tests;
