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
pub fn dialog_belongs_to_owner(candidate: &Value, bound_window_id: u64, owner_chain: &[u64]) -> bool {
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
    let NodePosition { index, depth } = elements
        .iter()
        .enumerate()
        .find_map(|(index, element)| {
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
/// Returns the lowercase file extension (without dot) on success. An empty
/// filter label means "unknown" and is accepted conservatively; a concrete
/// filter that lists extensions must contain the requested one.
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
        return Ok(extension);
    };
    let lower = label.to_ascii_lowercase();
    // Match a `.ext` token anywhere in the label; labels like
    // "Image Files (*.png;*.jpg)" and "压缩文件 (*.zip)" both work.
    let admitted = lower.contains(&format!(".{extension}"));
    if admitted {
        Ok(extension)
    } else {
        Err(format!(
            "dialog filter '{label}' does not accept .{extension} files"
        ))
    }
}

/// Select a control from an accessibility snapshot by automation id and,
/// optionally, class name. Returns the element and its mutable token.
pub fn dialog_control<'a>(
    snapshot: &'a Value,
    automation_id: &str,
    class_name: Option<&str>,
) -> Option<&'a Value> {
    snapshot["elements"]
        .as_array()?
        .iter()
        .find(|element| {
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
            let trimmed = observed.strip_suffix("\r\n").or_else(|| observed.strip_suffix('\n'));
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
mod tests {
    use super::*;

    fn dialog(class: &str) -> Value {
        json!({
            "class_name": class,
            "window_id": 9000,
            "pid": 4242,
            "title": "Open",
        })
    }

    #[test]
    fn discovers_32770_owned_by_bound_window_under_different_pid() {
        let candidate = dialog(FILE_DIALOG_CLASS);
        assert!(dialog_belongs_to_owner(
            &candidate,
            100,
            &[9001, 100, 1]
        ));
    }

    #[test]
    fn rejects_other_classes_and_unrelated_owners() {
        let candidate = dialog("Chrome_WidgetWin_1");
        assert!(!dialog_belongs_to_owner(&candidate, 100, &[100]));
        let candidate = dialog(FILE_DIALOG_CLASS);
        assert!(!dialog_belongs_to_owner(&candidate, 100, &[200]));
        assert!(!dialog_belongs_to_owner(&candidate, 0, &[100]));
    }

    #[test]
    fn bounds_owner_walk() {
        let candidate = dialog(FILE_DIALOG_CLASS);
        let mut chain = vec![7_u64; MAX_DIALOG_OWNER_DEPTH + 4];
        chain.push(100);
        assert!(!dialog_belongs_to_owner(&candidate, 100, &chain));
    }

    #[test]
    fn filter_label_reads_name_label_or_value() {
        assert_eq!(
            dialog_filter_label(Some(&json!({"name": "Image Files (*.png)"}))).as_deref(),
            Some("Image Files (*.png)")
        );
        assert_eq!(
            dialog_filter_label(Some(&json!({"value": "*.zip"}))).as_deref(),
            Some("*.zip")
        );
        assert_eq!(dialog_filter_label(Some(&json!({"name": "  "}))), None);
        assert_eq!(dialog_filter_label(None), None);
    }

    #[test]
    fn snapshot_filter_label_reads_descendant_value() {
        let snapshot = json!({"elements": [
            {"automation_id": "1136", "class_name": "ComboBox", "name": "File name:", "depth": 2},
            {"class_name": "Edit", "value": "Image Files (*.png;*.jpg)", "depth": 3},
            {"class_name": "Button", "name": "Open", "depth": 2},
        ]});
        assert_eq!(
            snapshot_filter_label(&snapshot).as_deref(),
            Some("Image Files (*.png;*.jpg)")
        );
    }

    #[test]
    fn filter_verification_accepts_matching_extension() {
        assert_eq!(
            filter_admits_path(Some("Image Files (*.png;*.jpg)"), "C:/pic.PNG").unwrap(),
            "png"
        );
        assert_eq!(
            filter_admits_path(Some("压缩文件 (*.zip)"), "C:/bundle.zip").unwrap(),
            "zip"
        );
    }

    #[test]
    fn filter_verification_rejects_mismatch_and_missing_extension() {
        assert!(filter_admits_path(Some("Images (*.png)"), "C:/doc.pdf").is_err());
        assert!(filter_admits_path(None, "C:/noextension").is_err());
    }

    #[test]
    fn unknown_filter_is_accepted_conservatively() {
        assert_eq!(
            filter_admits_path(None, "C:/doc.pdf").unwrap(),
            "pdf"
        );
        assert_eq!(filter_admits_path(Some("  "), "C:/doc.pdf").unwrap(), "pdf");
    }

    #[test]
    fn finds_control_by_automation_id_and_class() {
        let snapshot = json!({"elements": [
            {"automation_id": "1148", "class_name": "Edit", "element_token": "t1"},
            {"automation_id": "1", "class_name": "Button", "element_token": "t2"},
            {"automation_id": "1136", "class_name": "ComboBox", "element_token": "t3"},
        ]});
        assert_eq!(
            dialog_control(&snapshot, "1148", Some("edit"))
                .and_then(|e| e["element_token"].as_str()),
            Some("t1")
        );
        assert_eq!(
            dialog_control(&snapshot, "1", Some("Button"))
                .and_then(|e| e["element_token"].as_str()),
            Some("t2")
        );
        assert!(dialog_control(&snapshot, "1148", Some("Button")).is_none());
    }

    #[test]
    fn verifies_path_readback_with_optional_newline() {
        let path = "C:/pictures/photo.png";
        assert!(path_readback_matches(
            Some(&json!({"value": path, "name": "File name:"})),
            path
        ));
        assert!(path_readback_matches(Some(&json!({"value": "photo.png\r\n"})), "photo.png"));
        assert!(!path_readback_matches(Some(&json!({"value": "other.png"})), path));
        assert!(!path_readback_matches(None, path));
    }

    #[test]
    fn metadata_exposes_filter_and_identity() {
        let candidate = dialog(FILE_DIALOG_CLASS);
        let meta = dialog_metadata(&candidate, Some("Images (*.png)"));
        assert_eq!(meta["class_name"], FILE_DIALOG_CLASS);
        assert_eq!(meta["window_id"], 9000);
        assert_eq!(meta["filter_automation_id"], FILE_FILTER_AUTOMATION_ID);
        assert_eq!(meta["filter_label"], "Images (*.png)");
    }
}
