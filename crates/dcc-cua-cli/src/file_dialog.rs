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
        return Err(
            "file-dialog requires --file-path (or --discover for read-only discovery)".into(),
        );
    }
    if let Some(path) = file_path.as_deref() {
        validate_absolute_path(path)?;
    }
    let expected_filter_values = checked_flag_values(flags, "--expect-filter")?;
    if expected_filter_values.len() > 1 {
        return Err("--expect-filter must be supplied at most once".into());
    }
    let expected_filter = expected_filter_values.into_iter().next();
    let max_elements = bounded_u32(flags, "--max-elements", 2_000, 5_000)?;
    let max_depth = bounded_u32(flags, "--max-depth", 32, 64)?;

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
    // Native #32770 discovery is Windows-only. Keep the exact-window
    // validation identical on every platform, but mark the handle consumed
    // where the discovery call is compiled out so `-D warnings` stays green.
    #[cfg(not(windows))]
    let _ = bound_window;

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
            "found {} file dialogs owned by the bound window; bind the picker's exact --window-id (discover it with `dcc-cua list --app ...`)",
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
    let session_id =
        flag_value(flags, "--session").unwrap_or_else(|| "dcc-cua-file-dialog-cli".into());
    let mut session = driver.session(dialog_scope, app.clone(), session_id.clone())?;
    session.start().await?;
    let snapshot_result = session
        .accessibility_snapshot(max_elements, max_depth)
        .await;
    let snapshot = match snapshot_result {
        Ok(snapshot) => snapshot,
        Err(error) => {
            let _ = session.stop().await;
            return Err(format!("file-dialog accessibility snapshot failed: {error}").into());
        }
    };

    let filter_label = dialog::snapshot_filter_label(&snapshot);
    if let Err(error) =
        dialog::check_expected_filter(filter_label.as_deref(), expected_filter.as_deref())
    {
        let _ = session.stop().await;
        return Err(error.into());
    }

    let metadata = dialog::dialog_metadata(&discovered[0], filter_label.as_deref());
    if discover_only {
        let _ = session.stop().await;
        stdoutln!("{}", serde_json::to_string_pretty(&metadata)?);
        return Ok(());
    }

    let path = file_path.as_deref().expect("validated above");
    // Fail closed before writing anything: an unreadable filter must not
    // silently bypass the upload verification path.
    if let Err(error) = dialog::filter_admits_path(filter_label.as_deref(), path) {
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
    let verification = session
        .accessibility_snapshot(max_elements, max_depth)
        .await;
    let verification = match verification {
        Ok(value) => value,
        Err(error) => {
            let _ = session.stop().await;
            return Err(format!("post-write dialog snapshot failed: {error}").into());
        }
    };
    // Re-verify the path AND re-check the expected filter in the verification
    // snapshot. If the filename or filter changed since the earlier snapshot,
    // verification fails here and no click is issued.
    if let Err(error) =
        dialog::verified_confirmation_token(&verification, path, expected_filter.as_deref())
    {
        let _ = session.stop().await;
        return Err(format!("{error}; refusing to confirm").into());
    }
    // Re-check the live filename and filter one final time immediately before
    // dispatch. The button token is re-read from this same observation so the
    // click target and the asserted file state are guaranteed to be the ones
    // the backend actually sees at dispatch time.
    let dispatch_snapshot = session
        .accessibility_snapshot(max_elements, max_depth)
        .await;
    let dispatch_snapshot = match dispatch_snapshot {
        Ok(value) => value,
        Err(error) => {
            let _ = session.stop().await;
            return Err(format!("pre-dispatch dialog snapshot failed: {error}").into());
        }
    };
    let button_token = match dialog::verified_confirmation_token(
        &dispatch_snapshot,
        path,
        expected_filter.as_deref(),
    ) {
        Ok(token) => token,
        Err(error) => {
            let _ = session.stop().await;
            return Err(format!("{error}; refusing to confirm").into());
        }
    };
    let confirm_observation_id = session
        .latest_observation_id()
        .ok_or("verification snapshot returned no observation id")?
        .to_owned();
    // The backend re-reads these values from the live dialog at dispatch and
    // refuses to invoke the button if either changed since this snapshot.
    // The optional CLI substring was checked above. Bind the full admitted
    // label to the click even when --expect-filter was omitted.
    let dispatch_filter = dialog::snapshot_filter_label(&dispatch_snapshot)
        .ok_or("verified file-dialog filter is missing; refusing to confirm")?;
    let click_action = ComputerUseAction {
        action: "click".into(),
        element_token: Some(button_token),
        observation_id: Some(confirm_observation_id),
        expected_file_path: Some(path.to_owned()),
        expected_filter: Some(dispatch_filter),
        ..ComputerUseAction::default()
    };
    let click_result = session.perform_action(&click_action).await;
    let stop_result = session.stop().await;
    if let Err(error) = &click_result {
        // Preserve the failing verification stage without exposing file names
        // or the contents of the selected input in CLI diagnostics.
        let message = error.to_string();
        let stage = if message.contains("file name changed") {
            "file_name"
        } else if message.contains("filter changed") {
            "file_filter"
        } else if message.contains("action-time UI Automation target") {
            "element_identity"
        } else {
            "action_dispatch"
        };
        eprintln!("Native picker verification failed at {stage}");
    }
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
mod tests;
