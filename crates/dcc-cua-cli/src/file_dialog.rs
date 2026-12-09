//! `dcc-cua file-dialog` — discover and fill native `#32770` file pickers.
//!
//! A Chromium/Edge file chooser runs in a utility child process whose PID
//! differs from the bound browser window. This command discovers the dialog
//! by owner HWND, checks the active file filter, writes the absolute path into
//! the filename `Edit` control (automation id 1148), verifies the readback,
//! and only then clicks the confirm `Button` (automation id 1).

use super::*;
use dcc_cua_core::file_dialog as dialog;

pub(crate) async fn execute(
    driver: &ComputerUseDriver,
    flags: &[String],
) -> Result<(), Box<dyn std::error::Error>> {
    let discover_only = has_flag(flags, "--discover");
    let file_path = flag_value(flags, "--file-path");
    if !discover_only && file_path.is_none() {
        return Err("file-dialog requires --file-path (or --discover for read-only discovery)".into());
    }
    if let Some(path) = file_path.as_deref() {
        validate_absolute_path(path)?;
    }
    let expected_filter = flag_value(flags, "--expect-filter");

    // Resolve the bound browser window exactly as other window commands do.
    let query = window_selector_query_from_flags(flags)?;
    query.validate()?;
    let selector = if query.app.is_some() {
        select_scope(driver, flags).await?
    } else {
        ComputerUseTargetScope {
            process_id: query.process_id,
            window_handle: query.window_handle,
            window_title: query.window_title.clone(),
        }
    };
    let bound_window = selector.window_handle.ok_or(
        "file-dialog requires an exact --window-id (discover it with `dcc-cua list --app ...`)",
    )?;

    #[cfg(windows)]
    let discovered = dcc_cua_core::windows_file_dialogs_for_owner(bound_window)?;
    #[cfg(not(windows))]
    let discovered: Vec<serde_json::Value> = Vec::new();

    if discovered.is_empty() {
        return Err(
            "no native #32770 file dialog owned by the bound window is open; open the picker first"
                .into(),
        );
    }
    if discovered.len() > 1 {
        return Err(format!(
            "found {} file dialogs owned by the bound window; bind an exact --window-id for the picker",
            discovered.len()
        )
        .into());
    }
    let dialog_window = discovered[0]["window_id"]
        .as_u64()
        .ok_or("discovered dialog has no window id")?;
    let dialog_pid = discovered[0]["pid"]
        .as_u64()
        .and_then(|value| u32::try_from(value).ok())
        .ok_or("discovered dialog has no process id")?;

    // Take a scoped UIA snapshot of the dialog itself by binding its exact
    // PID/HWND — the dialog is its own top-level window even though its PID
    // belongs to a utility child process.
    let dialog_scope = ComputerUseTargetScope {
        process_id: Some(dialog_pid),
        window_handle: Some(dialog_window),
        window_title: None,
    };
    let app = application_label(flags);
    let session_id = flag_value(flags, "--session")
        .unwrap_or_else(|| "dcc-cua-file-dialog-cli".into());
    let mut session = driver.session(dialog_scope, app.clone(), session_id.clone())?;
    session.start().await?;
    let max_elements = bounded_u32(flags, "--max-elements", 2_000, 5_000)?;
    let max_depth = bounded_u32(flags, "--max-depth", 32, 64)?;
    let snapshot_result = session.accessibility_snapshot(max_elements, max_depth).await;
    let snapshot = match snapshot_result {
        Ok(snapshot) => snapshot,
        Err(error) => {
            let _ = session.stop().await;
            return Err(format!("file-dialog accessibility snapshot failed: {error}").into());
        }
    };

    let filter_label = dialog::snapshot_filter_label(&snapshot);
    if let Some(expected) = expected_filter.as_deref()
        && !filter_label.as_deref().is_some_and(|actual| {
            actual.to_ascii_lowercase().contains(&expected.to_ascii_lowercase())
        })
    {
        let _ = session.stop().await;
        return Err(format!(
            "file-dialog filter '{}' does not contain expected '{}'",
            filter_label.as_deref().unwrap_or("<unknown>"),
            expected
        )
        .into());
    }

    let metadata = dialog::dialog_metadata(&discovered[0], filter_label.as_deref());
    if discover_only {
        let _ = session.stop().await;
        stdoutln!("{}", serde_json::to_string_pretty(&metadata)?);
        return Ok(());
    }

    let path = file_path.as_deref().expect("validated above");
    if let Some(label) = filter_label.as_deref()
        && let Err(error) = dialog::filter_admits_path(Some(label), path)
    {
        let _ = session.stop().await;
        return Err(error.into());
    }

    let edit = dialog::dialog_control(
        &snapshot,
        dialog::FILE_NAME_EDIT_AUTOMATION_ID,
        Some("Edit"),
    )
    .ok_or("file-dialog filename Edit control (automation_id 1148) was not found")?;
    let edit_token = edit["element_token"]
        .as_str()
        .ok_or("filename Edit control has no fresh element token")?
        .to_owned();

    // Actions must carry the observation id of the snapshot their element
    // token came from; UIA semantic actions use the same observation fence.
    let set_observation_id = session
        .latest_observation_id()
        .ok_or("dialog snapshot returned no observation id")?
        .to_owned();
    let set_action = ComputerUseAction {
        action: "set_text".into(),
        text: Some(path.to_owned()),
        element_token: Some(edit_token),
        observation_id: Some(set_observation_id),
        ..ComputerUseAction::default()
    };
    let set_result = session.perform_action(&set_action).await;
    if let Err(error) = set_result {
        let _ = session.stop().await;
        return Err(format!("failed to write file path into dialog: {error}").into());
    }
    let verification = session.accessibility_snapshot(max_elements, max_depth).await;
    let verification = match verification {
        Ok(value) => value,
        Err(error) => {
            let _ = session.stop().await;
            return Err(format!("post-write dialog snapshot failed: {error}").into());
        }
    };
    let verified_edit = dialog::dialog_control(
        &verification,
        dialog::FILE_NAME_EDIT_AUTOMATION_ID,
        Some("Edit"),
    );
    if !dialog::path_readback_matches(verified_edit, path) {
        let _ = session.stop().await;
        let observed = verified_edit
            .and_then(|element| element["value"].as_str())
            .unwrap_or("<unreadable>");
        return Err(format!(
            "file path readback did not match; refusing to confirm. requested='{path}' observed='{observed}'"
        )
        .into());
    }

    let confirmation = session.accessibility_snapshot(max_elements, max_depth).await;
    let confirmation = match confirmation {
        Ok(value) => value,
        Err(error) => {
            let _ = session.stop().await;
            return Err(format!("pre-confirm dialog snapshot failed: {error}").into());
        }
    };
    let button = dialog::dialog_control(
        &confirmation,
        dialog::FILE_OPEN_BUTTON_AUTOMATION_ID,
        Some("Button"),
    )
    .ok_or("file-dialog confirm Button (automation_id 1) was not found")?;
    let button_token = button["element_token"]
        .as_str()
        .ok_or("confirm Button control has no fresh element token")?
        .to_owned();
    let confirm_observation_id = session
        .latest_observation_id()
        .ok_or("confirmation snapshot returned no observation id")?
        .to_owned();
    let click_action = ComputerUseAction {
        action: "click".into(),
        element_token: Some(button_token),
        observation_id: Some(confirm_observation_id),
        ..ComputerUseAction::default()
    };
    let click_result = session.perform_action(&click_action).await;
    let stop_result = session.stop().await;
    let click_result = click_result?;
    stop_result?;

    stdoutln!(
        "{}",
        serde_json::to_string_pretty(&json!({
            "success": click_result.status == dcc_cua_core::ComputerUseToolStatus::Succeeded,
            "dialog": metadata,
            "file_path": path,
            "path_readback_verified": true,
            "action": action_result_value(click_result),
        }))?
    );
    Ok(())
}

fn validate_absolute_path(path: &str) -> Result<(), Box<dyn std::error::Error>> {
    let candidate = std::path::Path::new(path);
    if !candidate.is_absolute() {
        return Err("file-dialog requires an absolute --file-path".into());
    }
    if path.contains('\n') || path.contains('\r') {
        return Err("--file-path cannot contain line breaks".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn requires_absolute_clean_path() {
        assert!(validate_absolute_path("C:/pictures/photo.png").is_ok());
        #[cfg(not(windows))]
        assert!(validate_absolute_path("/tmp/photo.png").is_ok());
        assert!(validate_absolute_path("relative/photo.png").is_err());
        assert!(validate_absolute_path("C:/a\nC:/b").is_err());
    }
}
