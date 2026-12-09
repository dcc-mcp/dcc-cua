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
        // An all-files filter admits even extensionless names, but still
        // return a normalized extension suffix when one is present.
        return Ok(path_extension(path).unwrap_or_default());
    }
    let extension = path_extension(path)
        .ok_or_else(|| "file path has no usable extension for filter verification".to_owned())?;
    let admitted = filter_patterns(&lower)
        .iter()
        .any(|pattern| pattern_matches_path(pattern, path, &extension));
    if admitted {
        Ok(extension)
    } else {
        Err(format!("dialog filter '{label}' does not accept '{path}'"))
    }
}

/// Return the final alphanumeric extension of a path, lowercased.
fn path_extension(path: &str) -> Option<String> {
    path.rsplit_once('.')
        .map(|(_, value)| value)
        .filter(|value| !value.is_empty() && value.chars().all(|c| c.is_ascii_alphanumeric()))
        .map(|value| value.to_ascii_lowercase())
}

/// Extract wildcard patterns from a filter label, e.g. `*.tar.gz`, `*.rs`,
/// `image.*`. Each pattern is lowercased and kept verbatim so compound
/// extensions are matched in full: `Archives (*.tar.gz)` accepts only
/// `.tar.gz` files, never bare `.tar`.
fn filter_patterns(label: &str) -> Vec<String> {
    let bytes = label.as_bytes();
    let mut patterns = Vec::new();
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] != b'*' {
            index += 1;
            continue;
        }
        let start = index;
        let mut cursor = index + 1;
        while cursor < bytes.len()
            && (bytes[cursor].is_ascii_alphanumeric()
                || bytes[cursor] == b'.'
                || bytes[cursor] == b'*'
                || bytes[cursor] == b'?')
        {
            cursor += 1;
        }
        if cursor > start + 1 {
            patterns.push(label[start..cursor].to_ascii_lowercase());
        }
        index = cursor.max(index + 1);
    }
    patterns
}

/// Match a single wildcard filter pattern against a path.
///
/// The pattern is anchored to the end of the path so `*.gz` also accepts
/// `archive.tar.gz`, while `*.tar.gz` requires the full compound suffix.
/// `?` matches one alphanumeric character; `*` already consumed the leading
/// wildcard segment. Matching is case-insensitive and never reduces a
/// compound extension to its first segment.
fn pattern_matches_path(pattern: &str, path: &str, extension: &str) -> bool {
    let path_lower = path.to_ascii_lowercase();
    if pattern == "*.*" {
        return true;
    }
    if let Some(suffix) = pattern.strip_prefix('*') {
        // Handle a leading `*.<ext>` token as an extension suffix match.
        if let Some(ext) = suffix.strip_prefix('.') {
            return ext.split('.').all(|part| !part.is_empty())
                && path_lower.ends_with(&format!(".{ext}"));
        }
        // Patterns such as `image.*` match the final path component.
        if suffix.starts_with('.') {
            let file_name = path_lower.rsplit(['/', '\\']).next().unwrap_or(&path_lower);
            return glob_match(suffix, file_name);
        }
    }
    glob_match(pattern, &path_lower) || glob_match(pattern, extension)
}

/// Minimal wildcard matcher: `*` matches any byte sequence, `?` one byte.
fn glob_match(pattern: &str, text: &str) -> bool {
    fn inner(pattern: &[u8], text: &[u8]) -> bool {
        if pattern.is_empty() {
            return text.is_empty();
        }
        match pattern[0] {
            b'*' => inner(&pattern[1..], text) || (!text.is_empty() && inner(pattern, &text[1..])),
            b'?' => !text.is_empty() && inner(&pattern[1..], &text[1..]),
            byte => !text.is_empty() && byte == text[0] && inner(&pattern[1..], &text[1..]),
        }
    }
    inner(pattern.as_bytes(), text.as_bytes())
}

/// Verify the typed path against a single snapshot and return the confirm
/// button token from that same observation.
///
/// The readback, the active filter and the confirm button are all read from
/// one snapshot. This closes the gap where the filename could change between
/// a readback snapshot and a later confirmation snapshot that supplies the
/// button token: if either check fails, no token is returned and the caller
/// must not click.
pub fn verified_confirmation_token(
    snapshot: &Value,
    path: &str,
    expected_filter: Option<&str>,
) -> Result<String, String> {
    let edit = dialog_control(snapshot, FILE_NAME_EDIT_AUTOMATION_ID, Some("Edit"));
    if !path_readback_matches(edit, path) {
        let observed = edit
            .and_then(|element| element["value"].as_str())
            .unwrap_or("<unreadable>");
        return Err(format!(
            "file path readback did not match; refusing to confirm. requested='{path}' observed='{observed}'"
        ));
    }
    let filter_label = snapshot_filter_label(snapshot);
    check_expected_filter(filter_label.as_deref(), expected_filter)?;
    filter_admits_path(filter_label.as_deref(), path)?;
    let button = dialog_control(snapshot, FILE_OPEN_BUTTON_AUTOMATION_ID, Some("Button"))
        .ok_or_else(|| "file-dialog confirm Button (automation_id 1) was not found".to_owned())?;
    button["element_token"]
        .as_str()
        .map(str::to_owned)
        .ok_or_else(|| "confirm Button control has no fresh element token".to_owned())
}

/// Verify the observed filter still contains the caller's `--expect-filter`
/// substring. Used both on the initial snapshot and on the verification
/// snapshot immediately before confirmation so a filter change cannot slip
/// between the two observations.
pub fn check_expected_filter(observed: Option<&str>, expected: Option<&str>) -> Result<(), String> {
    let Some(expected) = expected else {
        return Ok(());
    };
    let admits = observed.is_some_and(|actual| {
        actual
            .to_ascii_lowercase()
            .contains(&expected.to_ascii_lowercase())
    });
    if admits {
        Ok(())
    } else {
        Err(format!(
            "file-dialog filter '{}' does not contain expected '{}'",
            observed.unwrap_or("<unknown>"),
            expected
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
