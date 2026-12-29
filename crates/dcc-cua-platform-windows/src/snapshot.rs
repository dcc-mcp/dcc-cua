use serde_json::{Map, Value, json};
use uuid::Uuid;

use crate::UiaError;

mod ownership;
pub(crate) use ownership::normalize_scoped;

pub(crate) const TOKEN_PREFIX: &str = "dcc-wuia";

/// A control id backed by a UIA runtime id is a stable backend identity.
/// `uia:path:...` ids are positional fallbacks: the element at that position
/// may be replaced by an unrelated control, so they must never be used to
/// prove token continuity.
pub(crate) fn is_stable_control_id(control_id: &str) -> bool {
    control_id.starts_with("uia:") && !control_id.starts_with("uia:path:")
}

/// Well-known automation ids of the native `#32770` common file dialog.
mod file_dialog_ids {
    pub(crate) const FILE_NAME_EDIT_AUTOMATION_ID: &str = "1148";
    pub(crate) const FILE_OPEN_BUTTON_AUTOMATION_ID: &str = "1";
}

#[derive(Debug, Clone)]
pub(crate) struct ElementFence {
    pub control_id: String,
    pub identity: String,
    pub is_password: bool,
    pub name: String,
    pub automation_id: String,
    pub class_name: String,
    pub policy_tier: String,
    pub policy_category: String,
    pub process_id: i64,
    pub native_window_handle: i64,
}

#[derive(Debug, Clone)]
pub(crate) struct SnapshotState {
    pub id: String,
    pub fences: Vec<ElementFence>,
    pub owners: Vec<Option<ownership::Anchor>>,
    pub scope: Option<crate::UiaSnapshotScope>,
    pub filtered: bool,
    #[cfg_attr(not(windows), allow(dead_code))]
    pub batch_mutated: bool,
}

pub(crate) fn normalize(raw: &Value) -> Result<(Value, SnapshotState), UiaError> {
    let root = raw
        .get("root")
        .ok_or_else(|| UiaError::OperationFailed("snapshot returned no scoped root".into()))?;
    let snapshot_id = Uuid::new_v4().simple().to_string();
    let mut elements = Vec::new();
    let mut fences = Vec::new();
    flatten(root, 0, &snapshot_id, &mut elements, &mut fences)?;
    let node_count = elements.len();
    let mut value = json!({
        "accessibility_available": true,
        "backend": "windows_uia",
        "degraded": false,
        "element_bounds_coordinate_space": "virtual_desktop",
        "elements": elements,
        "focus_runtime_id": raw.get("focus_runtime_id").cloned().unwrap_or(Value::Null),
        "node_count": node_count,
        "snapshot_id": snapshot_id,
    });
    for key in [
        "truncated",
        "document_title",
        "document_url",
        "document_url_sha256",
        "focused_element",
        "selected_elements",
    ] {
        if let Some(metadata) = raw.get(key) {
            value[key] = metadata.clone();
        }
    }
    Ok((
        value,
        SnapshotState {
            id: snapshot_id,
            fences,
            owners: Vec::new(),
            scope: None,
            filtered: false,
            batch_mutated: false,
        },
    ))
}

fn flatten(
    node: &Value,
    depth: u32,
    snapshot_id: &str,
    elements: &mut Vec<Value>,
    fences: &mut Vec<ElementFence>,
) -> Result<(), UiaError> {
    if !node.is_object() {
        return Err(UiaError::OperationFailed(
            "snapshot contains a non-object UIA node".into(),
        ));
    }
    let index = elements.len() as u32;
    let runtime_id = string(node, "runtime_id");
    let fallback_path = string(node, "fallback_path");
    let stable_identity = if runtime_id.is_empty() {
        String::new()
    } else {
        runtime_id.clone()
    };
    let (control_id, identity) = if runtime_id.is_empty() {
        (format!("uia:path:{fallback_path}"), fallback_path)
    } else {
        (format!("uia:{runtime_id}"), runtime_id)
    };
    let name = string(node, "name");
    let automation_id = string(node, "automation_id");
    let class_name = string(node, "class_name");
    let policy_tier = string(node, "policy_tier");
    let policy_category = string(node, "policy_category");
    let process_id = node["process_id"].as_i64().unwrap_or(0);
    let native_window_handle = node["native_window_handle"].as_i64().unwrap_or(0);
    fences.push(ElementFence {
        control_id,
        identity,
        is_password: node["is_password"].as_bool().unwrap_or(false),
        name: name.clone(),
        automation_id: automation_id.clone(),
        class_name: class_name.clone(),
        policy_tier: policy_tier.clone(),
        policy_category: policy_category.clone(),
        process_id,
        native_window_handle,
    });

    let mut element = Map::new();
    element.insert("element_index".into(), json!(index));
    element.insert(
        "element_token".into(),
        json!(format!("{TOKEN_PREFIX}:{snapshot_id}:{index}")),
    );
    // Stable backend identity, used by downstream diffing to decide whether a
    // stale token may be rebound to a new token. A positional (`uia:path:`)
    // control has no stable identity here, so this stays empty and any rebind
    // is refused rather than guessing by role/name heuristics.
    element.insert("element_identity".into(), json!(stable_identity));
    element.insert("role".into(), json!(role(node)));
    element.insert("name".into(), json!(name));
    element.insert("label".into(), json!(string(node, "name")));
    let value = if node["is_password"].as_bool().unwrap_or(false) || policy_category == "credential"
    {
        Value::Null
    } else {
        node["value"].clone()
    };
    element.insert("value".into(), value);
    element.insert(
        "value_pattern_available".into(),
        node["value_pattern_available"].clone(),
    );
    element.insert("enabled".into(), node["enabled"].clone());
    element.insert("checked".into(), node["checked"].clone());
    element.insert(
        "invoke_pattern_available".into(),
        node["invoke_pattern_available"].clone(),
    );
    element.insert(
        "range_value_pattern_available".into(),
        node["range_value_pattern_available"].clone(),
    );
    element.insert("bounds".into(), node["bounds"].clone());
    element.insert("depth".into(), json!(depth));
    element.insert("automation_id".into(), json!(automation_id));
    element.insert("class_name".into(), json!(class_name));
    element.insert("process_id".into(), json!(process_id));
    element.insert("native_window_handle".into(), json!(native_window_handle));
    element.insert("is_password".into(), node["is_password"].clone());
    element.insert("offscreen".into(), node["offscreen"].clone());
    element.insert("focused".into(), node["focused"].clone());
    element.insert("selected".into(), node["selected"].clone());
    element.insert("policy_tier".into(), json!(policy_tier));
    element.insert("policy_category".into(), json!(policy_category));
    element.insert("backend".into(), json!("windows_uia"));
    elements.push(Value::Object(element));

    if let Some(children_value) = node.get("children") {
        let children = children_value.as_array().ok_or_else(|| {
            UiaError::OperationFailed("snapshot node children must be an array".into())
        })?;
        for child in children {
            flatten(
                child,
                depth.saturating_add(1),
                snapshot_id,
                elements,
                fences,
            )?;
        }
    }
    Ok(())
}

/// Resolve an element token to an index in `state` (the current snapshot).
///
/// A token minted by a recent snapshot (`history`, newest first) is relocated
/// to the current tree by its stable UIA runtime-id `control_id`. This lets an
/// unchanged element stay actionable across an incremental snapshot that
/// omitted it from the projected delta. Positional `uia:path:` control ids are
/// deliberately *not* rebinding identities: a control replaced at the same
/// position would otherwise inherit the old token even though it is a
/// different element, and the current fence would still validate because the
/// fence follows the relocated element. Only a stable runtime id can prove
/// continuity. Crucially, the returned index always addresses the *current*
/// state, so the fence sent with the action and the backend's `expected_fence`
/// check continue to validate the element as it exists now. Tokens whose
/// element no longer exists, or whose identity is ambiguous in the current
/// tree, remain rejected.
pub(crate) fn resolve_index_with_history(
    state: &SnapshotState,
    history: &[SnapshotState],
    _element_index: Option<u32>,
    element_token: Option<&str>,
) -> Result<usize, UiaError> {
    let Some(token) = element_token else {
        return Err(UiaError::InvalidAction(
            "a current element token is required for mutation".into(),
        ));
    };
    let mut parts = token.split(':');
    let valid_prefix = parts.next() == Some(TOKEN_PREFIX);
    let snapshot_id = parts.next();
    let index = parts.next().and_then(|value| value.parse::<usize>().ok());
    if !valid_prefix || parts.next().is_some() {
        return Err(UiaError::StaleSnapshot(
            "element token has an invalid format".into(),
        ));
    }
    let index =
        index.ok_or_else(|| UiaError::StaleSnapshot("element token index is invalid".into()))?;

    if snapshot_id == Some(state.id.as_str()) {
        return if index < state.fences.len() {
            Ok(index)
        } else {
            Err(UiaError::StaleSnapshot(
                "element token index is invalid".into(),
            ))
        };
    }

    // Locate the fence this token originally identified in a recent snapshot.
    let previous = history
        .iter()
        .find(|prior| snapshot_id == Some(prior.id.as_str()));
    let origin = previous.and_then(|prior| prior.fences.get(index));
    let Some(origin) = origin else {
        return Err(UiaError::StaleSnapshot(
            "element token does not belong to the current snapshot".into(),
        ));
    };

    // Rebind only when the origin carries a stable backend identity. A path
    // fallback identifies a position, not an element: if a different control
    // takes that slot the fence follows the new control and cannot detect the
    // swap, so the old token must stay rejected.
    if !is_stable_control_id(&origin.control_id) {
        return Err(UiaError::StaleSnapshot(
            "tokens minted from a positional control id cannot be rebound after a new snapshot"
                .into(),
        ));
    }

    // Relocate by stable identity in the current tree. Require exactly one
    // match so a token can never be silently retargeted to a different element.
    let mut matches = state
        .fences
        .iter()
        .enumerate()
        .filter(|(_, fence)| fence.control_id == origin.control_id);
    let relocated = matches.next();
    if relocated.is_none() || matches.next().is_some() {
        return Err(UiaError::StaleSnapshot(
            "the element identified by this token is no longer present in the current snapshot"
                .into(),
        ));
    }
    let (current, live) = relocated.ok_or_else(|| {
        UiaError::StaleSnapshot("element token could not be rebound to the current snapshot".into())
    })?;
    if previous.is_some_and(|prior| prior.filtered || state.filtered || prior.scope != state.scope)
        || origin.process_id != live.process_id
        || origin.native_window_handle != live.native_window_handle
        || previous.and_then(|prior| prior.owners.get(index)) != state.owners.get(current)
    {
        return Err(UiaError::StaleSnapshot(
            "the original UIA owner changed".into(),
        ));
    }
    Ok(current)
}

fn role(node: &Value) -> String {
    let control_type = string(node, "control_type");
    let stripped = control_type
        .strip_prefix("ControlType.")
        .unwrap_or(&control_type);
    // Native Win32 common dialogs report `ControlType.Pane` (or no control
    // type at all) for their Edit/Button/ComboBox children, which breaks
    // role-based matching. Fall back to the class name first, then to the
    // well-known `#32770` automation ids when no class name is reported.
    if stripped.is_empty() || stripped == "Pane" {
        let class_name = string(node, "class_name");
        if class_name.eq_ignore_ascii_case("Edit") {
            return "Edit".to_owned();
        }
        if class_name.eq_ignore_ascii_case("Button") {
            return "Button".to_owned();
        }
        if class_name.eq_ignore_ascii_case("ComboBox")
            || class_name.eq_ignore_ascii_case("ComboBoxEx32")
        {
            return "ComboBox".to_owned();
        }
        // A reported but unrecognized class is authoritative (e.g.
        // DirectUIHWND); the automation ids must not override it.
        if class_name.is_empty() {
            let automation_id = string(node, "automation_id");
            if automation_id == file_dialog_ids::FILE_NAME_EDIT_AUTOMATION_ID {
                return "Edit".to_owned();
            }
            if automation_id == file_dialog_ids::FILE_OPEN_BUTTON_AUTOMATION_ID {
                return "Button".to_owned();
            }
        }
    }
    stripped.to_owned()
}

fn string(value: &Value, key: &str) -> String {
    value
        .get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned()
}

#[cfg(test)]
mod tests;
