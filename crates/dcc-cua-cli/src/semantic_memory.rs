//! Lightweight CLI management and inspection for the local CUA Semantic Memory Store.
//!
//! Subcommands:
//! - `dcc-cua memory list [--memory-file PATH]`
//! - `dcc-cua memory query (--tag TAG | --id PROFILE --surface SURFACE --intent INTENT | --procedure-id ID) [--memory-file PATH]`
//! - `dcc-cua memory clear [--tag TAG] [--memory-file PATH]`
//!
//! Security invariant: memory entries are hints only and never grant authorization.

pub(crate) mod plans;
use std::path::PathBuf;

use dcc_cua_core::{CheapVerifyVerdict, SemanticMemoryStore, WorkspaceCandidate};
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
        "plan-list" | "plan-query" | "plan-forget" => plans::manage(sub, rest)?,

        other => {
            return Err(format!(
                "unknown `dcc-cua memory` subcommand '{other}'; expected list, query, clear, plan-list, plan-query or plan-forget"
            )
            .into());
        }
    };
    stdoutln!("{}", serde_json::to_string_pretty(&output)?);
    Ok(())
}

/// Cheap-verify result for a `list --workspace-tag` invocation.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct FastPathVerdict {
    pub tag: String,
    pub cheap_verify: CheapVerifyVerdict,
    /// True when the cache hit: the reordered rows can be used directly. A miss
    /// means the caller must still run full observation and permission checks.
    pub cache_hit: bool,
}

/// Cheap-verify and hint-only reordering of window list rows when
/// `--workspace-tag` is supplied. Records the hit/miss in the store, persists
/// the updated confidence, and never filters out windows or grants target
/// authorization. A cache miss leaves rows in observation order so the caller
/// falls back to the full observation and permission-check path.
pub(crate) fn fast_path_windows(
    windows: Vec<Value>,
    flags: &[String],
) -> Result<(Vec<Value>, Option<FastPathVerdict>), Box<dyn std::error::Error>> {
    let Some(tag) = flag_value(flags, "--workspace-tag").filter(|v| !v.trim().is_empty()) else {
        return Ok((windows, None));
    };
    // Fail closed: an unreadable or invalid memory file disables the shortcut and
    // keeps the caller on the full observation and permission-check path.
    let Ok(path) = resolve_memory_path(flags) else {
        return Ok((windows, None));
    };
    let mut store = match SemanticMemoryStore::load_or_default(&path) {
        Ok(store) => store,
        Err(error) => {
            eprintln!("semantic_memory_fast_path disabled: {error}");
            return Ok((windows, None));
        }
    };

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

    let verdict = store.cheap_verify_workspace(&tag, &candidates);
    // Persist hit/miss confidence even when the entry was just evicted, so the
    // next invocation observes the updated store. A persistence failure is
    // non-fatal: the live inventory rows are still returned to the caller.
    if let Err(error) = store.save() {
        eprintln!("semantic_memory_fast_path could not persist verify outcome: {error}");
    }

    let cache_hit = matches!(verdict, CheapVerifyVerdict::Matched { .. });
    let reordered = if cache_hit {
        let ranked = store.rank_candidates(&tag, &candidates);
        let mut indexed_windows: Vec<Option<Value>> = windows.into_iter().map(Some).collect();
        let mut ordered = Vec::with_capacity(indexed_windows.len());
        for item in ranked {
            if let Some(row) = indexed_windows.get_mut(item.index).and_then(Option::take) {
                ordered.push(row);
            }
        }
        ordered
    } else {
        // Cache miss / no entry / expired: keep live observation order and let
        // the caller apply the full observation and permission check.
        windows
    };

    Ok((
        reordered,
        Some(FastPathVerdict {
            tag,
            cheap_verify: verdict,
            cache_hit,
        }),
    ))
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
    // An explicitly present but empty/blank --tag must not be mistaken for an
    // omitted tag, which would silently clear all three tiers.
    if let Some(tag) = flag_value(flags, "--tag").or_else(|| flag_value(flags, "--workspace-tag"))
        && tag.trim().is_empty()
    {
        return Err("memory clear --tag requires a non-empty value; use `memory clear` without --tag to clear all".into());
    }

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
