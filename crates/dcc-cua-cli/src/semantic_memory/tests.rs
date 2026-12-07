use std::fs;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use dcc_cua_core::{
    CheapVerifyVerdict, ElementQuirkMemoryEntry, KnownTargetQuirk, ProcedureMemoryEntry,
    SemanticMemoryStore, WorkspaceMemoryEntry,
};
use rstest::rstest;
use serde_json::json;

use super::*;

fn strings(items: &[&str]) -> Vec<String> {
    items.iter().map(|s| (*s).to_owned()).collect()
}

fn now_unix() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(1_700_000_000)
}

fn temp_file(label: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    std::env::temp_dir()
        .join(format!(
            "dcc_cua_cli_mem_{label}_{}_{nanos}",
            std::process::id()
        ))
        .join("semantic_memory.json")
}

#[rstest]
fn memory_list_query_and_clear_round_trip() {
    let path = temp_file("cli_roundtrip");
    let now = now_unix();
    let mut store = SemanticMemoryStore::new(&path);

    let mut ws = WorkspaceMemoryEntry::new("maya-anim", now);
    ws.app_profile = Some("maya".to_owned());
    ws.window_title_pattern = Some("Maya".to_owned());
    store.upsert_workspace(ws).unwrap();

    let mut el = ElementQuirkMemoryEntry::new("maya", "timeline", "play_button", now);
    el.known_quirks.push(KnownTargetQuirk::NoInvokePattern);
    store.upsert_element_hint(el).unwrap();

    let mut proc_entry = ProcedureMemoryEntry::new("playblast", "maya", now);
    proc_entry.workspace_tag = Some("maya-anim".to_owned());
    store.upsert_procedure(proc_entry).unwrap();
    store.save().unwrap();

    let path_str = path.to_string_lossy().into_owned();

    // list
    let list = list_report(&strings(&["--memory-file", &path_str])).unwrap();
    assert_eq!(list["authorization_granted"], json!(false));
    assert_eq!(list["summary"]["workspace_count"], json!(1));
    assert_eq!(list["summary"]["element_count"], json!(1));
    assert_eq!(list["summary"]["procedure_count"], json!(1));

    // query workspace tag
    let q_ws = query_report(&strings(&[
        "--tag",
        "maya-anim",
        "--memory-file",
        &path_str,
    ]))
    .unwrap();
    assert_eq!(q_ws["found"], json!(true));
    assert_eq!(q_ws["authorization_granted"], json!(false));
    assert_eq!(q_ws["workspace"]["app_profile"], json!("maya"));
    assert_eq!(q_ws["procedures"].as_array().unwrap().len(), 1);

    // query element hint
    let q_el = query_report(&strings(&[
        "--id",
        "maya",
        "--surface",
        "timeline",
        "--intent",
        "play_button",
        "--memory-file",
        &path_str,
    ]))
    .unwrap();
    assert_eq!(q_el["found"], json!(true));
    assert_eq!(
        q_el["element"]["known_quirks"][0],
        json!("no_invoke_pattern")
    );

    // query procedure
    let q_proc = query_report(&strings(&[
        "--procedure-id",
        "playblast",
        "--memory-file",
        &path_str,
    ]))
    .unwrap();
    assert_eq!(q_proc["found"], json!(true));

    // clear single workspace tag
    let cleared_ws = clear_report(&strings(&[
        "--tag",
        "maya-anim",
        "--memory-file",
        &path_str,
    ]))
    .unwrap();
    assert_eq!(cleared_ws["ok"], json!(true));
    assert_eq!(cleared_ws["cleared"], json!(true));
    assert_eq!(cleared_ws["summary"]["workspace_count"], json!(0));
    assert_eq!(cleared_ws["summary"]["element_count"], json!(1));

    // clear all
    let cleared_all = clear_report(&strings(&["--memory-file", &path_str])).unwrap();
    assert_eq!(cleared_all["ok"], json!(true));
    assert_eq!(cleared_all["summary"]["element_count"], json!(0));

    let _ = fs::remove_dir_all(path.parent().unwrap());
}

#[rstest]
fn fast_path_windows_promotes_matching_window_and_records_hit() {
    let path = temp_file("cli_rank");
    let now = now_unix();
    let mut store = SemanticMemoryStore::new(&path);

    let mut ws = WorkspaceMemoryEntry::new("dcc-docs", now);
    ws.window_title_pattern = Some("dcc-cua".to_owned());
    ws.hits = 3;
    store.upsert_workspace(ws).unwrap();
    store.save().unwrap();

    let path_str = path.to_string_lossy().into_owned();
    let windows = vec![
        json!({"window_id": "1", "app": "notepad.exe", "title": "scratch.txt"}),
        json!({"window_id": "2", "app": "chrome.exe", "title": "dcc-cua PR #513"}),
    ];

    let (ranked, verdict) = fast_path_windows(
        windows,
        &strings(&["--workspace-tag", "dcc-docs", "--memory-file", &path_str]),
    )
    .unwrap();
    assert_eq!(ranked.len(), 2);
    assert_eq!(ranked[0]["window_id"], json!("2"));
    assert_eq!(ranked[1]["window_id"], json!("1"));
    let verdict = verdict.unwrap();
    assert!(verdict.cache_hit);
    assert!(matches!(
        verdict.cheap_verify,
        CheapVerifyVerdict::Matched { .. }
    ));

    // The hit was persisted: reloading shows an increased hit count (seeded 3 + 1).
    let reloaded = SemanticMemoryStore::load_or_default(&path).unwrap();
    assert_eq!(reloaded.query_workspace("dcc-docs").unwrap().hits, 4);

    let _ = fs::remove_dir_all(path.parent().unwrap());
}

#[rstest]
fn fast_path_windows_cache_miss_keeps_observation_order() {
    let path = temp_file("cli_miss");
    let now = now_unix();
    let mut store = SemanticMemoryStore::new(&path);
    let mut ws = WorkspaceMemoryEntry::new("maya", now);
    ws.app_profile = Some("maya".to_owned());
    store.upsert_workspace(ws).unwrap();
    store.save().unwrap();

    let path_str = path.to_string_lossy().into_owned();
    let windows = vec![
        json!({"window_id": "1", "app": "notepad.exe"}),
        json!({"window_id": "2", "app": "chrome.exe"}),
    ];
    let (ranked, verdict) = fast_path_windows(
        windows,
        &strings(&["--workspace-tag", "maya", "--memory-file", &path_str]),
    )
    .unwrap();
    assert_eq!(ranked[0]["window_id"], json!("1"));
    let verdict = verdict.unwrap();
    assert!(!verdict.cache_hit);
    assert_eq!(verdict.cheap_verify, CheapVerifyVerdict::Mismatched);

    let reloaded = SemanticMemoryStore::load_or_default(&path).unwrap();
    assert_eq!(reloaded.query_workspace("maya").unwrap().misses, 1);

    let _ = fs::remove_dir_all(path.parent().unwrap());
}

#[rstest]
fn clear_rejects_empty_or_blank_tag_without_touching_store() {
    let path = temp_file("cli_clear_empty");
    let now = now_unix();
    let mut store = SemanticMemoryStore::new(&path);
    let ws = WorkspaceMemoryEntry::new("keep-me", now);
    store.upsert_workspace(ws).unwrap();
    store.save().unwrap();

    let path_str = path.to_string_lossy().into_owned();
    for tag in ["", "   "] {
        let err = clear_report(&strings(&["--tag", tag, "--memory-file", &path_str])).unwrap_err();
        assert!(err.to_string().contains("non-empty"), "{err}");
    }

    // Store is untouched: the workspace entry remains on disk.
    let reloaded = SemanticMemoryStore::load_or_default(&path).unwrap();
    assert!(reloaded.query_workspace("keep-me").is_some());

    let _ = fs::remove_dir_all(path.parent().unwrap());
}
