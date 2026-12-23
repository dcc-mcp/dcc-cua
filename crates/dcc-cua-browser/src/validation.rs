//! Shared browser request validation and CDP guards.

use dcc_cua_core::{ComputerUseError, ComputerUseErrorCode, ComputerUseResult};
use dcc_cua_protocol::validate_absolute_local_path;
use serde_json::Value;
use std::path::Path;

use crate::{BrowserDialogRequest, MAX_TEXT_CHARS, MAX_UPLOAD_FILES, invalid};

pub(super) fn validate_route(route: Option<&str>) -> ComputerUseResult<&str> {
    let route = route.unwrap_or("trusted");
    if route != "trusted" && route != "dom_event" {
        return Err(invalid("input_route must be trusted or dom_event"));
    }
    Ok(route)
}

pub(super) fn validate_ref(value: &str, field: &str) -> ComputerUseResult<()> {
    if value.trim().is_empty() {
        return Err(invalid(format!("{field} must not be empty")));
    }
    Ok(())
}

pub(super) fn validate_upload_paths(paths: &[String]) -> ComputerUseResult<Vec<String>> {
    if paths.is_empty() || paths.len() > MAX_UPLOAD_FILES {
        return Err(invalid(format!(
            "browser upload requires between 1 and {MAX_UPLOAD_FILES} files"
        )));
    }
    paths
        .iter()
        .map(|raw| {
            validate_local_path(raw, "upload path")?;
            let path = Path::new(raw);
            let metadata = std::fs::symlink_metadata(path).map_err(|_| {
                invalid("browser upload paths must name existing regular files")
            })?;
            if metadata.file_type().is_symlink() || !metadata.is_file() {
                return Err(invalid(
                    "browser upload paths must name regular files directly, not links or directories",
                ));
            }
            std::fs::canonicalize(path)
                .map(|path| path.to_string_lossy().into_owned())
                .map_err(|_| invalid("browser upload path could not be canonicalized"))
        })
        .collect()
}

pub(super) fn validate_destination_root(raw: &str) -> ComputerUseResult<String> {
    validate_local_path(raw, "browser download destination_root")?;
    let path = Path::new(raw);
    let metadata = std::fs::symlink_metadata(path)
        .map_err(|_| invalid("browser download destination_root must be an existing directory"))?;
    if metadata.file_type().is_symlink() || !metadata.is_dir() {
        return Err(invalid(
            "browser download destination_root must be a direct directory, not a link",
        ));
    }
    std::fs::canonicalize(path)
        .map(|path| path.to_string_lossy().into_owned())
        .map_err(|_| invalid("browser download destination_root could not be canonicalized"))
}

/// Normalize a browser download outcome into a small, stable lifecycle
/// vocabulary that downstream consumers can branch on without parsing
/// driver-specific refusal codes.
///
/// The synchronous driver currently reports `completed` or a refusal;
/// `accepted`/`in_progress` are reserved for any future asynchronous completion
/// and are passed through verbatim. Anything else (including refusals) is
/// reported as `failed`.
pub(super) fn validate_dialog_request(request: &BrowserDialogRequest) -> ComputerUseResult<()> {
    if !matches!(request.action.as_str(), "inspect" | "accept" | "dismiss") {
        return Err(invalid(
            "browser_dialog action must be inspect, accept, or dismiss",
        ));
    }
    if request.action != "inspect" && request.dialog_id.is_none() {
        return Err(invalid("browser_dialog accept/dismiss requires dialog_id"));
    }
    if let Some(prompt_text) = request.prompt_text.as_deref() {
        if request.action != "accept" {
            return Err(invalid(
                "browser_dialog prompt_text is valid only for accept",
            ));
        }
        if prompt_text.chars().count() > MAX_TEXT_CHARS {
            return Err(invalid(
                "browser_dialog prompt_text exceeds the 4096-character limit",
            ));
        }
    }
    if let Some(delivery_mode) = request.delivery_mode.as_deref()
        && delivery_mode != "background"
        && delivery_mode != "foreground"
    {
        return Err(invalid(
            "browser_dialog delivery_mode must be background or foreground",
        ));
    }
    Ok(())
}

pub(super) fn validate_local_path(raw: &str, field: &str) -> ComputerUseResult<()> {
    validate_absolute_local_path(raw).map_err(|_| {
        invalid(format!(
            "{field} must be a bounded absolute path without NUL bytes"
        ))
    })?;
    Ok(())
}

pub(crate) fn structured_content(value: &Value) -> ComputerUseResult<&Value> {
    value["structuredContent"]
        .as_object()
        .map(|_| &value["structuredContent"])
        .ok_or_else(|| {
            ComputerUseError::new(
                ComputerUseErrorCode::BackendUnavailable,
                "CUA browser tool omitted structuredContent",
            )
        })
}
