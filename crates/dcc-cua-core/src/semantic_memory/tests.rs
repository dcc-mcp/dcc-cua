use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;

use rstest::rstest;
use serde_json::json;
use uuid::Uuid;

use super::*;

fn temp_memory_path(label: &str) -> PathBuf {
    std::env::temp_dir()
        .join(format!("dcc_cua_sem_mem_{label}_{}", Uuid::new_v4()))
        .join("memory")
        .join("semantic_memory.json")
}

#[rstest]
fn default_path_resolution_matches_user_policy_conventions() {
    let explicit = SemanticMemoryStore::resolve_default_memory_path(
        Some("/custom/cua-home"),
        Some("/users/win"),
        Some("/home/unix"),
    );
    assert_eq!(
        explicit,
        Some(
            PathBuf::from("/custom/cua-home")
                .join("memory")
                .join("semantic_memory.json")
        )
    );

    let fallback = SemanticMemoryStore::resolve_default_memory_path(
        None,
        Some("/users/win"),
        Some("/home/unix"),
    );
    #[cfg(windows)]
    assert_eq!(
        fallback,
        Some(
            PathBuf::from("/users/win")
                .join(".dcc-cua")
                .join("memory")
                .join("semantic_memory.json")
        )
    );
    #[cfg(not(windows))]
    assert_eq!(
        fallback,
        Some(
            PathBuf::from("/home/unix")
                .join(".dcc-cua")
                .join("memory")
                .join("semantic_memory.json")
        )
    );

    assert_eq!(
        SemanticMemoryStore::resolve_default_memory_path(Some("   "), None, None),
        None
    );
}

#[rstest]
fn l1_l2_l3_crud_and_atomic_persistence_round_trip() {
    let path = temp_memory_path("round_trip");
    let now = 1_700_000_000;

    let mut store = SemanticMemoryStore::load_or_default(&path).unwrap();
    assert_eq!(store.schema(), SEMANTIC_MEMORY_SCHEMA_V1);
    assert_eq!(store.summary().workspace_count, 0);

    // L1 Workspace entry
    let mut ws = WorkspaceMemoryEntry::new("maya-lookdev", now);
    ws.app_profile = Some("maya".to_owned());
    ws.window_title_pattern = Some("Autodesk Maya".to_owned());
    ws.tab_group = Some("lookdev".to_owned());
    ws.url_origin = Some("https://shotgrid.studio.local:8443".to_owned());
    ws.last_target_hint = Some(WorkspaceTargetHint {
        app_name: Some("maya.exe".to_owned()),
        window_title: Some("Autodesk Maya 2025 - hero.ma".to_owned()),
        window_class: Some("Qt5QWindowIcon".to_owned()),
        pid: Some(4242),
        window_id: Some("0x001A0B2C".to_owned()),
    });
    store.upsert_workspace(ws.clone()).unwrap();

    // L2 Element & Quirk entry
    let mut el = ElementQuirkMemoryEntry::new("maya", "outliner", "select_hero_mesh", now);
    el.preferred_route = Some("semantic".to_owned());
    el.selector_signature = Some("role=TreeItem;name=hero_grp".to_owned());
    el.relative_bounds_ratio = Some(RelativeBoundsRatio {
        x: 0.05,
        y: 0.12,
        width: 0.18,
        height: 0.03,
    });
    el.known_quirks = vec![
        KnownTargetQuirk::QmlSetValueNoop,
        KnownTargetQuirk::NoInvokePattern,
        KnownTargetQuirk::SubtreeBoundsMismatch,
        KnownTargetQuirk::OpensExternalWindow,
        KnownTargetQuirk::Custom("qt_dock_needs_focus".to_owned()),
    ];
    store.upsert_element_hint(el.clone()).unwrap();

    // L3 Procedure entry
    let mut proc_entry = ProcedureMemoryEntry::new("publish-turntable", "maya", now);
    proc_entry.workspace_tag = Some("maya-lookdev".to_owned());
    proc_entry.description = Some("Open render settings and trigger turntable export".to_owned());
    proc_entry.expected_final_digest = Some("sha256:abcdef0123456789".to_owned());
    proc_entry.steps.push(ProcedureStepTemplate {
        step_id: "step-1".to_owned(),
        action: "invoke-menu".to_owned(),
        surface_id: Some("main_menu".to_owned()),
        semantic_intent: Some("open_render_settings".to_owned()),
        selector_signature: Some("menu=Windows>Rendering Editors>Render Settings".to_owned()),
        expected_state_digest: Some("sha256:112233445566".to_owned()),
        metadata: BTreeMap::from([("route".to_owned(), "semantic".to_owned())]),
    });
    store.upsert_procedure(proc_entry.clone()).unwrap();

    store.save().unwrap();
    assert!(path.is_file());

    // Reload and verify round-trip
    let reloaded = SemanticMemoryStore::load_or_default(&path).unwrap();
    assert_eq!(reloaded.summary().workspace_count, 1);
    assert_eq!(reloaded.summary().element_count, 1);
    assert_eq!(reloaded.summary().procedure_count, 1);

    assert_eq!(
        reloaded.query_workspace_at("maya-lookdev", now + 10),
        Some(&ws)
    );
    let recalled_el = reloaded
        .query_element_hint_at("maya", "outliner", "select_hero_mesh", now + 10)
        .unwrap();
    assert_eq!(recalled_el, &el);
    assert!(
        recalled_el
            .known_quirks
            .contains(&KnownTargetQuirk::QmlSetValueNoop)
    );
    assert!(
        recalled_el
            .known_quirks
            .contains(&KnownTargetQuirk::Custom("qt_dock_needs_focus".to_owned()))
    );

    assert_eq!(
        reloaded.query_procedure_at("publish-turntable", now + 10),
        Some(&proc_entry)
    );
    let linked = reloaded.query_procedures_for_workspace_at("maya-lookdev", now + 10);
    assert_eq!(linked.len(), 1);
    assert_eq!(linked[0].procedure_id, "publish-turntable");

    // Atomic overwrite on second save
    let mut updated = reloaded;
    updated.clear_workspace("maya-lookdev");
    updated.save().unwrap();
    let after_clear = SemanticMemoryStore::load_or_default(&path).unwrap();
    assert_eq!(after_clear.summary().workspace_count, 0);
    assert_eq!(after_clear.summary().procedure_count, 0);
    assert_eq!(after_clear.summary().element_count, 1);

    let _ = fs::remove_dir_all(path.parent().unwrap().parent().unwrap());
}

#[rstest]
fn ttl_expiration_hides_and_evicts_stale_entries() {
    let path = temp_memory_path("ttl");
    let now = 1_700_000_000;
    let mut store = SemanticMemoryStore::new(&path);

    let mut ws = WorkspaceMemoryEntry::new("short-lived", now);
    ws.ttl_secs = 60;
    store.upsert_workspace(ws).unwrap();

    let mut el = ElementQuirkMemoryEntry::new("blender", "viewport", "shade_smooth", now);
    el.ttl_secs = 120;
    store.upsert_element_hint(el).unwrap();

    let mut proc_entry = ProcedureMemoryEntry::new("quick-bake", "blender", now);
    proc_entry.ttl_secs = 180;
    store.upsert_procedure(proc_entry).unwrap();

    // Still alive at +59s
    assert!(store.query_workspace_at("short-lived", now + 59).is_some());
    // Expired at +60s
    assert!(store.query_workspace_at("short-lived", now + 60).is_none());
    assert!(
        store
            .query_element_hint_at("blender", "viewport", "shade_smooth", now + 60)
            .is_some()
    );

    // Evict at +125s -> workspace and element evicted, procedure remains
    let report = store.evict_expired(now + 125);
    assert_eq!(report.workspaces_evicted, 1);
    assert_eq!(report.elements_evicted, 1);
    assert_eq!(report.procedures_evicted, 0);
    assert_eq!(report.total(), 2);
    assert_eq!(store.summary().procedure_count, 1);
}

#[rstest]
fn cheap_verify_hit_boosts_and_repeated_misses_decay_and_evict() {
    let path = temp_memory_path("decay");
    let now = 1_700_000_000;
    let mut store = SemanticMemoryStore::new(&path);

    let mut el = ElementQuirkMemoryEntry::new("houdini", "network", "rop_fetch", now);
    el.known_quirks.push(KnownTargetQuirk::NoInvokePattern);
    store.upsert_element_hint(el).unwrap();

    let key = MemoryKey::Element {
        profile_id: "houdini".to_owned(),
        surface_id: "network".to_owned(),
        semantic_intent: "rop_fetch".to_owned(),
    };

    // Hit 1 & Hit 2 boost confidence
    let first = store.record_verify_outcome_at(&key, true, now + 5);
    let second = store.record_verify_outcome_at(&key, true, now + 10);
    let (c1, c2) = match (first, second) {
        (
            VerifyOutcomeEffect::Boosted {
                confidence: c1,
                hits: 1,
                misses: 0,
            },
            VerifyOutcomeEffect::Boosted {
                confidence: c2,
                hits: 2,
                misses: 0,
            },
        ) => (c1, c2),
        other => panic!("expected boosted outcomes, got {other:?}"),
    };
    assert!(c2 > c1);

    // Miss 1 decays confidence
    let m1 = store.record_verify_outcome_at(&key, false, now + 20);
    let decayed_1 = match m1 {
        VerifyOutcomeEffect::Decayed {
            confidence,
            consecutive_misses: 1,
            ..
        } => confidence,
        other => panic!("expected decayed outcome on first miss, got {other:?}"),
    };
    assert!(decayed_1 < c2);

    // Miss 2 decays further
    let m2 = store.record_verify_outcome_at(&key, false, now + 30);
    let decayed_2 = match m2 {
        VerifyOutcomeEffect::Decayed {
            confidence,
            consecutive_misses: 2,
            ..
        } => confidence,
        other => panic!("expected decayed outcome on second miss, got {other:?}"),
    };
    assert!(decayed_2 < decayed_1);

    // Miss 3 reaches DEFAULT_MAX_CONSECUTIVE_MISSES (3) -> evicted!
    let m3 = store.record_verify_outcome_at(&key, false, now + 40);
    assert_eq!(
        m3,
        VerifyOutcomeEffect::Evicted {
            reason: "repeated_verify_misses".to_owned()
        }
    );
    assert!(
        store
            .query_element_hint_at("houdini", "network", "rop_fetch", now + 41)
            .is_none()
    );

    // Subsequent outcome reports NotFound
    assert_eq!(
        store.record_verify_outcome_at(&key, false, now + 42),
        VerifyOutcomeEffect::NotFound
    );
}

#[rstest]
fn rank_candidates_orders_by_memory_signals_and_never_grants_authorization() {
    let path = temp_memory_path("ranking");
    let now = 1_700_000_000;
    let mut store = SemanticMemoryStore::new(&path);

    let mut ws = WorkspaceMemoryEntry::new("browser-review", now);
    ws.app_profile = Some("chrome".to_owned());
    ws.tab_group = Some("pr-review".to_owned());
    ws.url_origin = Some("https://github.com".to_owned());
    ws.window_title_pattern = Some("dcc-cua".to_owned());
    ws.hits = 4;
    store.upsert_workspace(ws).unwrap();

    let candidates = vec![
        WorkspaceCandidate {
            id: "win-unrelated".to_owned(),
            app_profile: Some("notepad".to_owned()),
            app_name: Some("notepad.exe".to_owned()),
            window_title: Some("notes.txt".to_owned()),
            tab_group: None,
            url_origin: None,
        },
        WorkspaceCandidate {
            id: "win-partial".to_owned(),
            app_profile: Some("chrome".to_owned()),
            app_name: Some("chrome.exe".to_owned()),
            window_title: Some("Inbox - Outlook".to_owned()),
            tab_group: Some("mail".to_owned()),
            url_origin: Some("https://outlook.office.com".to_owned()),
        },
        WorkspaceCandidate {
            id: "win-exact".to_owned(),
            app_profile: Some("chrome".to_owned()),
            app_name: Some("chrome.exe".to_owned()),
            window_title: Some("PR #513 · dcc-mcp/dcc-cua".to_owned()),
            tab_group: Some("pr-review".to_owned()),
            url_origin: Some("https://github.com".to_owned()),
        },
    ];

    let ranked = store.rank_candidates_at("browser-review", &candidates, now + 5);
    assert_eq!(ranked.len(), 3);
    assert_eq!(ranked[0].candidate.id, "win-exact");
    assert_eq!(ranked[1].candidate.id, "win-partial");
    assert_eq!(ranked[2].candidate.id, "win-unrelated");
    assert!(ranked[0].score > ranked[1].score);
    assert!(ranked[1].score > ranked[2].score);
    assert!(
        ranked[0]
            .matched_signals
            .contains(&"app_profile".to_owned())
    );
    assert!(ranked[0].matched_signals.contains(&"tab_group".to_owned()));
    assert!(ranked[0].matched_signals.contains(&"url_origin".to_owned()));
    assert!(
        ranked[0]
            .matched_signals
            .contains(&"window_title_pattern".to_owned())
    );

    // Strict security invariant: memory NEVER grants authorization.
    for item in &ranked {
        assert!(!item.authorization_granted);
    }

    // Unknown tag preserves original order with score 0.0 and authorization_granted=false
    let unknown = store.rank_candidates_at("missing-tag", &candidates, now + 5);
    assert_eq!(unknown[0].candidate.id, "win-unrelated");
    assert_eq!(unknown[0].score, 0.0);
    assert!(!unknown[0].authorization_granted);
}

#[rstest]
#[case("Bearer eyJhbGciOiJIUzI1NiJ9.payload.sig")]
#[case("ghp_1234567890abcdefghijklmnopqrstuv")]
#[case("sk-proj-secret-token-value")]
#[case("password=supersecret")]
#[case("data:image/png;base64,iVBORw0KGgoAAAANSUhEUg==")]
#[case("https://alice:hunter2@internal.example.com")]
fn privacy_guard_rejects_secrets_tokens_and_screenshots(#[case] forbidden_value: &str) {
    let path = temp_memory_path("privacy_value");
    let now = 1_700_000_000;
    let mut store = SemanticMemoryStore::new(&path);

    let mut ws = WorkspaceMemoryEntry::new("prod-session", now);
    ws.window_title_pattern = Some(forbidden_value.to_owned());
    let err = store.upsert_workspace(ws).unwrap_err();
    assert!(
        matches!(err, SemanticMemoryError::PrivacyViolation { .. }),
        "expected PrivacyViolation for `{forbidden_value}`, got {err:?}"
    );
    assert_eq!(scrub_sensitive_text(forbidden_value), "[REDACTED]");
}

#[rstest]
#[case("password")]
#[case("api_key")]
#[case("access_token")]
#[case("clipboard")]
#[case("screenshot")]
#[case("text")]
#[case("value")]
fn privacy_guard_rejects_sensitive_procedure_metadata_keys(#[case] key_name: &str) {
    let path = temp_memory_path("privacy_meta");
    let now = 1_700_000_000;
    let mut store = SemanticMemoryStore::new(&path);

    assert!(is_sensitive_field_name(key_name));

    let mut proc_entry = ProcedureMemoryEntry::new("login-flow", "chrome", now);
    proc_entry.steps.push(ProcedureStepTemplate {
        step_id: "s1".to_owned(),
        action: "type".to_owned(),
        surface_id: Some("form".to_owned()),
        semantic_intent: Some("enter_field".to_owned()),
        selector_signature: None,
        expected_state_digest: None,
        metadata: BTreeMap::from([(key_name.to_owned(), "harmless-looking".to_owned())]),
    });

    let err = store.upsert_procedure(proc_entry).unwrap_err();
    assert!(
        matches!(err, SemanticMemoryError::PrivacyViolation { .. }),
        "expected PrivacyViolation for metadata key `{key_name}`, got {err:?}"
    );
}

#[rstest]
fn privacy_guard_rejects_url_origin_with_query_or_path() {
    let path = temp_memory_path("origin_guard");
    let now = 1_700_000_000;
    let mut store = SemanticMemoryStore::new(&path);

    let mut ws = WorkspaceMemoryEntry::new("oauth-tab", now);
    ws.url_origin = Some("https://example.com/callback?code=12345".to_owned());
    let err = store.upsert_workspace(ws).unwrap_err();
    assert!(matches!(err, SemanticMemoryError::PrivacyViolation { .. }));
}

#[rstest]
fn store_enforces_entry_count_and_file_size_bounds() {
    let path = temp_memory_path("bounds");
    let now = 1_700_000_000;
    let limits = SemanticMemoryLimits {
        max_workspace_entries: 2,
        max_element_entries: 2,
        max_procedure_entries: 2,
        max_file_bytes: 256,
        ..SemanticMemoryLimits::default()
    };
    let mut store = SemanticMemoryStore::new(&path).with_limits(limits);

    let mut w1 = WorkspaceMemoryEntry::new("ws-low", now);
    w1.misses = 2;
    let mut w2 = WorkspaceMemoryEntry::new("ws-high", now + 1);
    w2.hits = 5;
    let mut w3 = WorkspaceMemoryEntry::new("ws-new", now + 2);
    w3.hits = 3;

    store.upsert_workspace(w1).unwrap();
    store.upsert_workspace(w2).unwrap();
    store.upsert_workspace(w3).unwrap();

    // Bounded to 2 entries; lowest-confidence `ws-low` was evicted.
    assert_eq!(store.summary().workspace_count, 2);
    assert!(store.query_workspace_at("ws-low", now + 3).is_none());
    assert!(store.query_workspace_at("ws-high", now + 3).is_some());
    assert!(store.query_workspace_at("ws-new", now + 3).is_some());

    // Saving exceeds 256-byte limit -> FileTooLarge
    let err = store.save().unwrap_err();
    assert!(matches!(err, SemanticMemoryError::FileTooLarge { .. }));
}

#[rstest]
fn cheap_verify_workspace_records_hit_and_falls_back_on_mismatch() {
    let path = temp_memory_path("cheap_verify");
    let now = 1_700_000_000;
    let mut store = SemanticMemoryStore::new(&path);

    let mut ws = WorkspaceMemoryEntry::new("maya-anim", now);
    ws.app_profile = Some("maya".to_owned());
    store.upsert_workspace(ws).unwrap();

    let matched_candidate = WorkspaceCandidate {
        id: "win-maya".to_owned(),
        app_profile: Some("maya".to_owned()),
        ..WorkspaceCandidate::default()
    };
    let unrelated = WorkspaceCandidate {
        id: "win-other".to_owned(),
        app_profile: Some("notepad".to_owned()),
        ..WorkspaceCandidate::default()
    };

    // A cheap hit boosts confidence in the stored entry.
    let verdict = store.cheap_verify_workspace_at(
        "maya-anim",
        &[unrelated.clone(), matched_candidate],
        now + 5,
    );
    assert_eq!(
        verdict,
        CheapVerifyVerdict::Matched {
            matched_candidate_index: 1
        }
    );
    let entry = store.query_workspace_at("maya-anim", now + 5).unwrap();
    assert_eq!(entry.hits, 1);
    assert_eq!(entry.consecutive_misses, 0);

    // A mismatch with no live matching target records a miss and signals fallback.
    let verdict = store.cheap_verify_workspace_at("maya-anim", &[unrelated], now + 10);
    assert_eq!(verdict, CheapVerifyVerdict::Mismatched);
    let entry = store.query_workspace_at("maya-anim", now + 10).unwrap();
    assert_eq!(entry.misses, 1);
    assert_eq!(entry.consecutive_misses, 1);
}

#[rstest]
fn cheap_verify_workspace_reports_no_entry_and_expired() {
    let path = temp_memory_path("cheap_verify_edges");
    let now = 1_700_000_000;
    let mut store = SemanticMemoryStore::new(&path);

    let candidates = [WorkspaceCandidate {
        id: "win".to_owned(),
        ..WorkspaceCandidate::default()
    }];
    assert_eq!(
        store.cheap_verify_workspace_at("missing", &candidates, now),
        CheapVerifyVerdict::NoEntry
    );

    let mut ws = WorkspaceMemoryEntry::new("expired-tag", now);
    ws.ttl_secs = 10;
    store.upsert_workspace(ws).unwrap();
    assert_eq!(
        store.cheap_verify_workspace_at("expired-tag", &candidates, now + 20),
        CheapVerifyVerdict::Expired
    );
    assert!(store.query_workspace_at("expired-tag", now + 20).is_none());
}

#[rstest]
fn document_validation_rejects_sensitive_persisted_map_keys() {
    let path = temp_memory_path("privacy_keys");
    let now = 1_700_000_000;

    // A sensitive workspace map key is rejected on load (and on save).
    let payload = json!({
        "schema": SEMANTIC_MEMORY_SCHEMA_V1,
        "workspaces": {
            "ghp_1234567890abcdefghijklmnopqrstuv": {
                "workspace_tag": "ghp_1234567890abcdefghijklmnopqrstuv",
                "updated_at": now
            }
        },
        "elements": {},
        "procedures": {}
    });
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(&path, serde_json::to_vec_pretty(&payload).unwrap()).unwrap();
    let err = SemanticMemoryStore::load_or_default(&path).unwrap_err();
    assert!(matches!(err, SemanticMemoryError::PrivacyViolation { .. }));
}

#[rstest]
fn document_validation_rejects_sensitive_metadata_key_content() {
    let path = temp_memory_path("privacy_meta_key_content");
    let now = 1_700_000_000;
    let mut store = SemanticMemoryStore::new(&path);

    let mut proc_entry = ProcedureMemoryEntry::new("flow", "chrome", now);
    proc_entry.steps.push(ProcedureStepTemplate {
        step_id: "s1".to_owned(),
        action: "type".to_owned(),
        surface_id: None,
        semantic_intent: None,
        selector_signature: None,
        expected_state_digest: None,
        metadata: BTreeMap::from([(
            "bearer ghp_1234567890abcdefghijklmnopqrstuv".to_owned(),
            "harmless".to_owned(),
        )]),
    });
    let err = store.upsert_procedure(proc_entry).unwrap_err();
    assert!(matches!(err, SemanticMemoryError::PrivacyViolation { .. }));
}
