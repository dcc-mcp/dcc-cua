//! Lightweight CLI management and inspection for the local CUA Semantic Memory Store.
//!
//! Subcommands:
//! - `dcc-cua memory list [--memory-file PATH]`
//! - `dcc-cua memory query (--tag TAG | --id PROFILE --surface SURFACE --intent INTENT | --procedure-id ID) [--memory-file PATH]`
//! - `dcc-cua memory clear [--tag TAG] [--memory-file PATH]`
//!
//! Security invariant: memory entries are hints only and never grant authorization.

use std::path::PathBuf;

use dcc_cua_core::{SemanticMemoryStore, WorkspaceCandidate};
use serde_json::{Value, json};

use crate::cli_args::flag_value;

pub(crate) fn run(flags: &[String]) -> Result<(), Box<dyn std::error::Error>> {
    let sub = flags
        .first()
        .filter(|arg| !arg.starts_with('-'))
        .map(String::as_str)
        .unwrap_or("list");
    let rest = if flags.first().is_some_and(|arg| !arg.starts_with('-')) {
        &flags[1..]
    } else {
        flags
    };

    let output = match sub {
        "list" => list_report(rest)?,
        "query" => query_report(rest)?,
        "clear" => clear_report(rest)?,
        other => {
            return Err(format!(
                "unknown `dcc-cua memory` subcommand '{other}'; expected one of: list, query, clear"
            )
            .into());
        }
    };
    stdoutln!("{}", serde_json::to_string_pretty(&output)?);
    Ok(())
}

/// Hint-only reordering of window list rows when `--workspace-tag` is supplied.
/// Never filters out windows and never grants target authorization.
pub(crate) fn rank_windows_by_workspace_tag(windows: Vec<Value>, flags: &[String]) -> Vec<Value> {
    let Some(tag) = flag_value(flags, "--workspace-tag").filter(|v| !v.trim().is_empty()) else {
        return windows;
    };
    let Ok(path) = resolve_memory_path(flags) else {
        return windows;
    };
    let Ok(store) = SemanticMemoryStore::load_or_default(&path) else {
        return windows;
    };
    if store.query_workspace(&tag).is_none() {
        return windows;
    }

    let candidates: Vec<WorkspaceCandidate> = windows
        .iter()
        .enumerate()
        .map(|(index, row)| WorkspaceCandidate {
            id: row
                .get("window_id")
                .and_then(Value::as_str)
                .map(str::to_owned)
                .unwrap_or_else(|| format!("row-{index}")),
            app_profile: row
                .get("app_profile")
                .and_then(Value::as_str)
                .map(str::to_owned),
            app_name: row
                .get("app")
                .or_else(|| row.get("application"))
                .or_else(|| row.get("process_name"))
                .and_then(Value::as_str)
                .map(str::to_owned),
            window_title: row
                .get("title")
                .or_else(|| row.get("window_title"))
                .and_then(Value::as_str)
                .map(str::to_owned),
            tab_group: row
                .get("tab_group")
                .and_then(Value::as_str)
                .map(str::to_owned),
            url_origin: row
                .get("url_origin")
                .and_then(Value::as_str)
                .map(str::to_owned),
        })
        .collect();

    let ranked = store.rank_candidates(&tag, &candidates);
    let mut indexed_windows: Vec<Option<Value>> = windows.into_iter().map(Some).collect();
    let mut ordered = Vec::with_capacity(indexed_windows.len());
    for item in ranked {
        if let Some(row) = indexed_windows.get_mut(item.index).and_then(Option::take) {
            ordered.push(row);
        }
    }
    ordered
}

pub(crate) fn resolve_memory_path(flags: &[String]) -> Result<PathBuf, Box<dyn std::error::Error>> {
    if let Some(explicit) = flag_value(flags, "--memory-file").filter(|v| !v.trim().is_empty()) {
        return Ok(PathBuf::from(explicit));
    }
    SemanticMemoryStore::default_memory_path()
        .ok_or_else(|| "cannot resolve DCC_CUA_HOME semantic memory path".into())
}

pub(crate) fn list_report(flags: &[String]) -> Result<Value, Box<dyn std::error::Error>> {
    let path = resolve_memory_path(flags)?;
    let store = SemanticMemoryStore::load_or_default(&path)?;
    Ok(json!({
        "schema": store.schema(),
        "path": store.path(),
        "authorization_granted": false,
        "summary": store.summary(),
        "workspaces": store.workspaces(),
        "elements": store.elements(),
        "procedures": store.procedures(),
    }))
}

pub(crate) fn query_report(flags: &[String]) -> Result<Value, Box<dyn std::error::Error>> {
    let path = resolve_memory_path(flags)?;
    let store = SemanticMemoryStore::load_or_default(&path)?;

    if let Some(tag) = flag_value(flags, "--tag")
        .or_else(|| flag_value(flags, "--workspace-tag"))
        .filter(|v| !v.trim().is_empty())
    {
        let workspace = store.query_workspace(&tag);
        let procedures = store.query_procedures_for_workspace(&tag);
        return Ok(json!({
            "tier": "workspace",
            "tag": tag,
            "found": workspace.is_some(),
            "authorization_granted": false,
            "workspace": workspace,
            "procedures": procedures,
        }));
    }

    if let Some(procedure_id) = flag_value(flags, "--procedure-id").filter(|v| !v.trim().is_empty())
    {
        let procedure = store.query_procedure(&procedure_id);
        return Ok(json!({
            "tier": "procedure",
            "procedure_id": procedure_id,
            "found": procedure.is_some(),
            "authorization_granted": false,
            "procedure": procedure,
        }));
    }

    let profile_id = flag_value(flags, "--id").filter(|v| !v.trim().is_empty());
    let surface_id = flag_value(flags, "--surface").filter(|v| !v.trim().is_empty());
    let intent = flag_value(flags, "--intent").filter(|v| !v.trim().is_empty());
    if let (Some(profile_id), Some(surface_id), Some(intent)) = (profile_id, surface_id, intent) {
        let element = store.query_element_hint(&profile_id, &surface_id, &intent);
        return Ok(json!({
            "tier": "element",
            "profile_id": profile_id,
            "surface_id": surface_id,
            "semantic_intent": intent,
            "found": element.is_some(),
            "authorization_granted": false,
            "element": element,
        }));
    }

    Err("memory query requires --tag TAG, --procedure-id ID, or --id PROFILE --surface SURFACE --intent INTENT".into())
}

pub(crate) fn clear_report(flags: &[String]) -> Result<Value, Box<dyn std::error::Error>> {
    let path = resolve_memory_path(flags)?;
    let mut store = SemanticMemoryStore::load_or_default(&path)?;

    let (scope, cleared) = if let Some(tag) = flag_value(flags, "--tag")
        .or_else(|| flag_value(flags, "--workspace-tag"))
        .filter(|v| !v.trim().is_empty())
    {
        let removed = store.clear_workspace(&tag);
        (format!("workspace:{tag}"), removed)
    } else {
        let had_any = {
            let s = store.summary();
            s.workspace_count + s.element_count + s.procedure_count > 0
        };
        store.clear();
        ("all".to_owned(), had_any)
    };

    store.save()?;
    Ok(json!({
        "ok": true,
        "scope": scope,
        "cleared": cleared,
        "path": store.path(),
        "summary": store.summary(),
    }))
}

#[cfg(test)]
mod tests;
