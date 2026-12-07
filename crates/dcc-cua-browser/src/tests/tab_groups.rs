use rstest::rstest;

use crate::tab_groups::{
    AssignTabToGroupRequest, BROWSER_EXTENSION_PROTOCOL_SCHEMA, BridgePairingContext,
    EnsureTabGroupRequest, ResolveTabInGroupRequest, SemanticTabGroup, TabCandidate, TabGroupColor,
    TabGroupMatchKind, TabGroupTrack, frame_assign_tab_to_group_request,
    frame_ensure_tab_group_request, frame_list_tab_groups_request,
    frame_resolve_tab_in_group_request, normalize_group_key, resolve_candidate_in_group,
    validate_http_url_hint,
};

fn sample_pairing() -> BridgePairingContext {
    BridgePairingContext {
        session_nonce: "nonce-1".to_string(),
        tab_id: 42,
    }
}

fn sample_group(track: TabGroupTrack) -> SemanticTabGroup {
    SemanticTabGroup {
        group_key: "orange-ci".to_string(),
        title: "Orange CI".to_string(),
        color: TabGroupColor::Orange,
        track,
        native_group_id: (track == TabGroupTrack::Native).then_some(101),
        window_id: (track == TabGroupTrack::Native).then_some(7),
        collapsed: false,
        origin_patterns: vec!["https://ci.example.test".to_string()],
        paired_tab_ids: vec![42],
        tab_ids: vec![42, 43],
        updated_at: 1_765_000_000_000,
    }
}

#[rstest]
#[case("Orange CI", "orange-ci")]
#[case("  LB-549  Markdown  ", "lb-549-markdown")]
#[case("PyPI Release", "pypi-release")]
fn normalize_group_key_produces_deterministic_slugs(#[case] raw: &str, #[case] expected: &str) {
    assert_eq!(normalize_group_key(raw).unwrap(), expected);
}

#[rstest]
#[case("")]
#[case("   ")]
#[case("bad\nname")]
fn normalize_group_key_rejects_invalid_names(#[case] raw: &str) {
    assert!(normalize_group_key(raw).is_err());
}

#[rstest]
#[case("https://ci.example.test/runs", true)]
#[case("http://localhost:8080/status", true)]
#[case("file:///etc/passwd", false)]
#[case("javascript:alert(1)", false)]
#[case("https://user:pass@ci.example.test/runs", false)]
fn validate_http_url_hint_is_fail_closed(#[case] raw: &str, #[case] ok: bool) {
    assert_eq!(validate_http_url_hint(raw).is_ok(), ok);
}

#[rstest]
#[case(TabGroupTrack::Native)]
#[case(TabGroupTrack::Virtual)]
fn resolve_candidate_follows_group_first_priority_and_pairing_boundary(
    #[case] track: TabGroupTrack,
) {
    let group = sample_group(track);
    let candidates = vec![
        TabCandidate {
            tab_id: 42,
            url: Some("https://ci.example.test/overview".to_string()),
            title: Some("Orange CI Overview".to_string()),
            active: false,
        },
        TabCandidate {
            tab_id: 43,
            url: Some("https://ci.example.test/runs/99".to_string()),
            title: Some("Orange CI Run 99".to_string()),
            active: true,
        },
        TabCandidate {
            tab_id: 99,
            url: Some("https://other.example.test/".to_string()),
            title: Some("Other Tab".to_string()),
            active: false,
        },
    ];

    // 1. Paired tab in matching group wins with requires_explicit_pairing = false.
    let paired = resolve_candidate_in_group(
        &group,
        &candidates,
        Some(42),
        Some("https://ci.example.test/runs/99"),
        None,
    )
    .unwrap();
    assert_eq!(paired.matched_by, TabGroupMatchKind::PairedTab);
    assert_eq!(paired.tab_id, Some(42));
    assert!(!paired.requires_explicit_pairing);

    // 2. When paired tab is outside the group, origin_hint selects tab 43 and requires pairing.
    let origin = resolve_candidate_in_group(
        &group,
        &candidates,
        Some(99),
        Some("https://ci.example.test/runs/99"),
        None,
    )
    .unwrap();
    assert_eq!(origin.matched_by, TabGroupMatchKind::OriginHint);
    assert_eq!(origin.tab_id, Some(43));
    assert!(origin.requires_explicit_pairing);

    // 3. Title hint selects tab 42 when paired tab is outside the group.
    let title =
        resolve_candidate_in_group(&group, &candidates, Some(99), None, Some("overview")).unwrap();
    assert_eq!(title.matched_by, TabGroupMatchKind::TitleHint);
    assert_eq!(title.tab_id, Some(42));
    assert!(title.requires_explicit_pairing);

    // 4. No hint picks active tab in group.
    let fallback = resolve_candidate_in_group(&group, &candidates, Some(99), None, None).unwrap();
    assert_eq!(fallback.matched_by, TabGroupMatchKind::GroupTab);
    assert_eq!(fallback.tab_id, Some(43));
    assert!(fallback.requires_explicit_pairing);

    // 5. Unmatched URL hint returns None rather than escaping the group.
    let miss = resolve_candidate_in_group(
        &group,
        &candidates,
        Some(99),
        Some("https://pypi.org/project/dcc-cua/"),
        None,
    )
    .unwrap();
    assert_eq!(miss.matched_by, TabGroupMatchKind::None);
    assert_eq!(miss.tab_id, None);
    assert!(miss.requires_explicit_pairing);
}

#[rstest]
fn bridge_request_framing_emits_protocol_v1_envelopes_and_rejects_invalid_inputs() {
    let pairing = sample_pairing();

    let list_frame = frame_list_tab_groups_request("req-list", &pairing).unwrap();
    assert_eq!(list_frame["schema"], BROWSER_EXTENSION_PROTOCOL_SCHEMA);
    assert_eq!(list_frame["method"], "list_tab_groups");
    assert_eq!(list_frame["session_nonce"], "nonce-1");
    assert_eq!(list_frame["tab_id"], 42);

    let ensure_frame = frame_ensure_tab_group_request(
        "req-ensure",
        &pairing,
        &EnsureTabGroupRequest {
            title: "Orange CI".to_string(),
            color: Some(TabGroupColor::Orange),
            origin_patterns: vec!["https://ci.example.test".to_string()],
        },
    )
    .unwrap();
    assert_eq!(ensure_frame["method"], "ensure_tab_group");
    assert_eq!(ensure_frame["color"], "orange");

    let assign_frame = frame_assign_tab_to_group_request(
        "req-assign",
        &pairing,
        &AssignTabToGroupRequest {
            group: "Orange CI".to_string(),
            target_tab_id: Some(42),
            color: Some(TabGroupColor::Orange),
            origin_pattern: Some("https://ci.example.test".to_string()),
        },
    )
    .unwrap();
    assert_eq!(assign_frame["method"], "assign_tab_to_group");
    assert_eq!(assign_frame["target_tab_id"], 42);

    let resolve_frame = frame_resolve_tab_in_group_request(
        "req-resolve",
        &pairing,
        &ResolveTabInGroupRequest {
            group: "Orange CI".to_string(),
            url_hint: Some("https://ci.example.test/runs".to_string()),
            title_hint: Some("Orange CI".to_string()),
            create_if_missing: false,
            color: Some(TabGroupColor::Orange),
        },
    )
    .unwrap();
    assert_eq!(resolve_frame["method"], "resolve_tab_in_group");
    assert_eq!(resolve_frame["create_if_missing"], false);

    // Fail-closed on zero tab_id or unsafe url_hint.
    let bad_pairing = BridgePairingContext {
        session_nonce: "nonce-1".to_string(),
        tab_id: 0,
    };
    assert!(frame_list_tab_groups_request("req-bad", &bad_pairing).is_err());
    assert!(
        frame_resolve_tab_in_group_request(
            "req-bad-url",
            &pairing,
            &ResolveTabInGroupRequest {
                group: "Orange CI".to_string(),
                url_hint: Some("file:///etc/passwd".to_string()),
                title_hint: None,
                create_if_missing: false,
                color: None,
            },
        )
        .is_err()
    );

    // Fail-closed on raw strings exceeding protocol limits (even when trimmed fits).
    let padded_over_limit = format!("{}A", " ".repeat(128));
    assert!(
        frame_ensure_tab_group_request(
            "req-padded-title",
            &pairing,
            &EnsureTabGroupRequest {
                title: padded_over_limit.clone(),
                color: None,
                origin_patterns: vec![],
            },
        )
        .is_err()
    );
    assert!(
        frame_assign_tab_to_group_request(
            "req-padded-group",
            &pairing,
            &AssignTabToGroupRequest {
                group: padded_over_limit.clone(),
                target_tab_id: None,
                color: None,
                origin_pattern: None,
            },
        )
        .is_err()
    );
    assert!(
        frame_resolve_tab_in_group_request(
            "req-padded-resolve",
            &pairing,
            &ResolveTabInGroupRequest {
                group: padded_over_limit,
                url_hint: None,
                title_hint: None,
                create_if_missing: false,
                color: None,
            },
        )
        .is_err()
    );

    // Fail-closed on credential-bearing origin patterns.
    assert!(
        frame_ensure_tab_group_request(
            "req-cred-pattern",
            &pairing,
            &EnsureTabGroupRequest {
                title: "Orange CI".to_string(),
                color: None,
                origin_patterns: vec!["https://user:secret@ci.example.test".to_string()],
            },
        )
        .is_err()
    );
}

#[rstest]
fn resolve_candidate_does_not_resolve_paired_tab_from_empty_candidates() {
    let group = sample_group(TabGroupTrack::Native);
    let empty_res = resolve_candidate_in_group(&group, &[], Some(42), None, None).unwrap();
    assert_eq!(empty_res.matched_by, TabGroupMatchKind::None);
    assert_eq!(empty_res.tab_id, None);
    assert!(empty_res.requires_explicit_pairing);
    assert_eq!(empty_res.metadata_unavailable, None);
}

#[rstest]
fn round_2_regressions_metadata_unavailable_serialized_url_and_path_segment_boundary() {
    // 1. Serialized percent-encoded URL exceeding 2048 chars must be rejected.
    let long_cjk_url = format!("https://ci.example.test/{}", "中".repeat(300));
    assert!(validate_http_url_hint(&long_cjk_url).is_err());

    // 2. Path matching enforces segment boundary (/runs matches /runs/42 over active /runs2).
    let group = sample_group(TabGroupTrack::Native);
    let candidates = vec![
        TabCandidate {
            tab_id: 42,
            url: Some("https://ci.example.test/runs2".to_string()),
            title: Some("Runs 2".to_string()),
            active: true,
        },
        TabCandidate {
            tab_id: 43,
            url: Some("https://ci.example.test/runs/42".to_string()),
            title: Some("Run 42".to_string()),
            active: false,
        },
    ];
    let res = resolve_candidate_in_group(
        &group,
        &candidates,
        Some(99),
        Some("https://ci.example.test/runs"),
        None,
    )
    .unwrap();
    assert_eq!(res.matched_by, TabGroupMatchKind::OriginHint);
    assert_eq!(res.tab_id, Some(43));

    // 3. TabGroupResolution deserialization preserves metadata_unavailable when sent by extension.
    let mut json_val = serde_json::to_value(&res).unwrap();
    assert!(json_val.get("metadata_unavailable").is_none());
    json_val["metadata_unavailable"] = serde_json::json!(true);
    let parsed: crate::tab_groups::TabGroupResolution = serde_json::from_value(json_val).unwrap();
    assert_eq!(parsed.metadata_unavailable, Some(true));
}

/// The extension counts JavaScript `.length` (UTF-16 code units), not Unicode
/// scalar values. Rust framing must use identical semantics so a name that
/// passes Rust is not later rejected by the extension (or vice versa).
#[rstest]
fn wire_string_validation_uses_utf16_length_matching_javascript() {
    // 65 emoji: 65 scalar chars but 130 UTF-16 units -> above the 128 limit.
    let emoji_65 = "😀".repeat(65);
    assert!(normalize_group_key(&emoji_65).is_err());
    assert!(
        frame_ensure_tab_group_request(
            "req-emoji",
            &sample_pairing(),
            &EnsureTabGroupRequest {
                title: emoji_65,
                color: None,
                origin_patterns: vec![],
            },
        )
        .is_err()
    );

    // 64 emoji: 64 scalar chars and 128 UTF-16 units -> exactly at the limit.
    let emoji_64 = "😀".repeat(64);
    assert!(normalize_group_key(&emoji_64).is_ok());
    let framed = frame_ensure_tab_group_request(
        "req-emoji-ok",
        &sample_pairing(),
        &EnsureTabGroupRequest {
            title: emoji_64.clone(),
            color: None,
            origin_patterns: vec![],
        },
    )
    .unwrap();
    assert_eq!(framed["title"], emoji_64);

    // 128 CJK chars: 128 UTF-16 units -> accepted.
    let cjk_128 = "中".repeat(128);
    assert!(normalize_group_key(&cjk_128).is_ok());
    // 129 CJK chars -> above the limit.
    assert!(normalize_group_key(&"中".repeat(129)).is_err());

    // The same UTF-16 bound applies to the raw title/group string in every
    // framing helper, so Rust never emits a name the extension would reject.
    let emoji_65 = "😀".repeat(65);
    assert!(
        frame_assign_tab_to_group_request(
            "req-emoji-assign",
            &sample_pairing(),
            &AssignTabToGroupRequest {
                group: emoji_65.clone(),
                target_tab_id: None,
                color: None,
                origin_pattern: None,
            },
        )
        .is_err()
    );
    assert!(
        frame_resolve_tab_in_group_request(
            "req-emoji-resolve",
            &sample_pairing(),
            &ResolveTabInGroupRequest {
                group: emoji_65,
                url_hint: None,
                title_hint: None,
                create_if_missing: false,
                color: None,
            },
        )
        .is_err()
    );
}
