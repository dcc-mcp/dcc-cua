//! Pure helpers for native `#32770` file-dialog discovery and typed upload.
//!
//! Chromium and Edge host the common "Open" file picker in a utility child
//! process, so its PID differs from the bound browser window. Discovery must
//! therefore rely on the owner HWND chain and on the dialog class, not on an
//! exact process-id match. These helpers keep that policy platform independent
//! and unit-testable; Windows enumeration and UIA wiring call into them.

use serde_json::{Value, json};

/// Win32 class name of the common item dialog.
pub const FILE_DIALOG_CLASS: &str = "#32770";
/// Automation id of the filename `Edit` control inside the common dialog.
pub const FILE_NAME_EDIT_AUTOMATION_ID: &str = "1148";
/// Automation id of the confirm `Button` inside the common dialog.
pub const FILE_OPEN_BUTTON_AUTOMATION_ID: &str = "1";
/// Automation id of the active file-type filter label inside the common dialog.
pub const FILE_FILTER_AUTOMATION_ID: &str = "1136";

const MAX_DIALOG_OWNER_DEPTH: usize = 16;
const MAX_FILTER_LABEL_CHARS: usize = 512;

/// Find a `#32770` dialog row that belongs to the bound browser window.
///
/// `owner_chain` lists HWNDs from the candidate's immediate owner up to the
/// desktop root. A candidate qualifies when the chain contains the exact
/// bound HWND; its own process may differ (utility child process).
pub fn dialog_belongs_to_owner(
    candidate: &Value,
    bound_window_id: u64,
    owner_chain: &[u64],
) -> bool {
    if candidate["class_name"].as_str() != Some(FILE_DIALOG_CLASS) {
        return false;
    }
    if bound_window_id == 0 {
        return false;
    }
    owner_chain
        .iter()
        .take(MAX_DIALOG_OWNER_DEPTH)
        .any(|owner| *owner != 0 && *owner == bound_window_id)
}

/// Extract the active file-filter label of a discovered dialog from its UIA
/// metadata. `filter_element` is the snapshot node whose automation id is
/// `1136`; its name/value carry the visible filter string.
pub fn dialog_filter_label(filter_element: Option<&Value>) -> Option<String> {
    let element = filter_element?;
    for key in ["name", "label", "value"] {
        if let Some(text) = element.get(key).and_then(Value::as_str) {
            let trimmed = text.trim();
            if trimmed.is_empty() || trimmed.chars().count() > MAX_FILTER_LABEL_CHARS {
                continue;
            }
            // A bare "File name" / "文件名" is the ComboBox label, not the
            // active filter string. Prefer values that describe extensions.
            if trimmed.contains(".")
                || trimmed.contains('*')
                || key == "value"
                || trimmed.eq_ignore_ascii_case("All files")
            {
                return Some(trimmed.to_owned());
            }
        }
    }
    None
}

/// Find the active filter label for a flattened snapshot tree.
///
/// The `#32770` filter control (automation id `1136`) can be a `ComboBox`
/// whose own name is just "File name"; the visible filter string lives in a
/// descendant `Edit`/`Text` node. This helper accepts the first readable
/// descendant value when the control itself has no useful label.
pub fn snapshot_filter_label(snapshot: &Value) -> Option<String> {
    let elements = snapshot["elements"].as_array()?;
    let NodePosition { index, depth } =
        elements.iter().enumerate().find_map(|(index, element)| {
            (element["automation_id"].as_str() == Some(FILE_FILTER_AUTOMATION_ID)).then(|| {
                NodePosition {
                    index,
                    depth: element["depth"].as_u64().unwrap_or(0),
                }
            })
        })?;
    if let Some(label) = dialog_filter_label(Some(&elements[index])) {
        return Some(label);
    }
    elements
        .iter()
        .skip(index + 1)
        .take_while(|element| element["depth"].as_u64().unwrap_or(0) > depth)
        .find_map(|element| dialog_filter_label(Some(element)))
}

struct NodePosition {
    index: usize,
    depth: u64,
}

/// Validate that the dialog filter admits the requested file path.
///
/// Returns the lowercase file extension (without dot) on success. An empty or
/// unreadable filter label is rejected: an upload must never proceed when the
/// active filter cannot be verified. `*.*` denotes an all-files filter and
/// admits every extension. Every other label is parsed into exact `*.ext`
/// tokens so `*.jpeg2000` cannot be mistaken for acceptance of `.jpeg`.
pub fn filter_admits_path(filter_label: Option<&str>, path: &str) -> Result<String, String> {
    let extension = path
        .rsplit_once('.')
        .map(|(_, value)| value)
        .filter(|value| !value.is_empty() && value.chars().all(|c| c.is_ascii_alphanumeric()))
        .map(|value| value.to_ascii_lowercase())
        .ok_or_else(|| "file path has no usable extension for filter verification".to_owned())?;
    let Some(label) = filter_label
        .map(str::trim)
        .filter(|label| !label.is_empty())
    else {
        return Err(
            "dialog filter label is unreadable; refusing upload without filter verification"
                .to_owned(),
        );
    };
    let lower = label.to_ascii_lowercase();
    let is_all_files =
        lower.contains("*.*") || matches!(lower.as_str(), "all files" | "所有文件" | "所有档案");
    if is_all_files {
        return Ok(extension);
    }
    let admitted = filter_extensions(&lower)
        .iter()
        .any(|candidate| candidate == &extension);
    if admitted {
        Ok(extension)
    } else {
        Err(format!(
            "dialog filter '{label}' does not accept .{extension} files"
        ))
    }
}

/// Extract exact extension tokens following `*.` in a filter label.
///
/// Only the characters after a wildcard-dot pair are collected, so a label
/// such as `Images (*.jpeg2000)` yields exactly `jpeg2000` and never the
/// prefix `jpeg`. Labels with no recognizable extension yield no tokens and
/// therefore fail closed in [`filter_admits_path`].
fn filter_extensions(label: &str) -> Vec<String> {
    let bytes = label.as_bytes();
    let mut extensions = Vec::new();
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] != b'*' {
            index += 1;
            continue;
        }
        let mut cursor = index + 1;
        if cursor < bytes.len() && bytes[cursor] == b'.' {
            cursor += 1;
            let start = cursor;
            while cursor < bytes.len() && bytes[cursor].is_ascii_alphanumeric() {
                cursor += 1;
            }
            if cursor > start {
                extensions.push(label[start..cursor].to_ascii_lowercase());
            }
        }
        index = cursor.max(index + 1);
    }
    extensions
}

/// Verify the typed path against a single snapshot and return the confirm
/// button token from that same observation.
///
/// The readback, the active filter and the confirm button are all read from
/// one snapshot. This closes the gap where the filename could change between
/// a readback snapshot and a later confirmation snapshot that supplies the
/// button token: if either check fails, no token is returned and the caller
/// must not click.
pub fn verified_confirmation_token(snapshot: &Value, path: &str) -> Result<String, String> {
    let edit = dialog_control(snapshot, FILE_NAME_EDIT_AUTOMATION_ID, Some("Edit"));
    if !path_readback_matches(edit, path) {
        let observed = edit
            .and_then(|element| element["value"].as_str())
            .unwrap_or("<unreadable>");
        return Err(format!(
            "file path readback did not match; refusing to confirm. requested='{path}' observed='{observed}'"
        ));
    }
    filter_admits_path(snapshot_filter_label(snapshot).as_deref(), path)?;
    let button = dialog_control(snapshot, FILE_OPEN_BUTTON_AUTOMATION_ID, Some("Button"))
        .ok_or_else(|| "file-dialog confirm Button (automation_id 1) was not found".to_owned())?;
    button["element_token"]
        .as_str()
        .map(str::to_owned)
        .ok_or_else(|| "confirm Button control has no fresh element token".to_owned())
}

/// Select a control from an accessibility snapshot by automation id and,
/// optionally, class name. Returns the element and its mutable token.
pub fn dialog_control<'a>(
    snapshot: &'a Value,
    automation_id: &str,
    class_name: Option<&str>,
) -> Option<&'a Value> {
    snapshot["elements"].as_array()?.iter().find(|element| {
        element["automation_id"].as_str() == Some(automation_id)
            && class_name.is_none_or(|class| {
                element["class_name"]
                    .as_str()
                    .is_some_and(|actual| actual.eq_ignore_ascii_case(class))
            })
    })
}

/// Verify the filename edit readback after a `set_text` action.
///
/// Common dialogs sometimes append a trailing newline in TextPattern values;
/// one trailing newline is tolerated, matching the UIA readback contract.
pub fn path_readback_matches(element: Option<&Value>, expected_path: &str) -> bool {
    let Some(element) = element else {
        return false;
    };
    ["value", "name"]
        .into_iter()
        .filter_map(|key| element.get(key).and_then(Value::as_str))
        .any(|observed| {
            if observed == expected_path {
                return true;
            }
            let trimmed = observed
                .strip_suffix("\r\n")
                .or_else(|| observed.strip_suffix('\n'));
            trimmed == Some(expected_path)
        })
}

/// Build the metadata attached to a discovered dialog for callers to inspect
/// before they write a path.
pub fn dialog_metadata(dialog: &Value, filter_label: Option<&str>) -> Value {
    json!({
        "class_name": FILE_DIALOG_CLASS,
        "window_id": dialog["window_id"],
        "pid": dialog["pid"],
        "title": dialog["title"],
        "filter_automation_id": FILE_FILTER_AUTOMATION_ID,
        "filter_label": filter_label,
    })
}

#[cfg(test)]
mod tests;
