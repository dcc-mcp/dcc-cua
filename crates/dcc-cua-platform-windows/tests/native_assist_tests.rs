#![cfg(windows)]

use dcc_cua_platform_windows::{
    MAX_UIA_SNAPSHOT_DEPTH, MAX_UIA_SNAPSHOT_NODES, NativeUiElement, NativeUiSnapshot,
    clamp_uia_snapshot_limits, clear_warm_uia_session_cache, diff_ui_snapshots,
    extract_interactive_ui_elements, is_tray_main_window_candidate, validate_open_url,
};
use rstest::rstest;
use serde_json::json;

#[rstest]
#[case("微信", "Qt51514QWindowIcon", [1, 1, 1179, 771], false, false, true)]
#[case("Weixin", "Qt51514QWindowIcon", [895, 440, 131, 148], false, false, false)]
#[case("WxTrayIconMessageWindow", "Qt51514WxTrayIconMessageWindowClass", [38, 38, 1440, 769], false, false, false)]
#[case("Default IME", "IME", [0, 0, 0, 0], false, false, false)]
#[case("GDI+ Window (WeixinUpdate.exe)", "GDI+ Hook Window Class", [0, 0, 500, 400], false, false, false)]
#[case("微信", "ConfirmDialog", [335, 256, 510, 260], false, true, false)]
#[case("微信", "Qt51514QWindowIcon", [1, 1, 1179, 771], true, false, false)]
fn tray_main_window_candidate_matches_real_main_window_and_rejects_helpers(
    #[case] title: &str,
    #[case] class_name: &str,
    #[case] bounds: [i32; 4],
    #[case] is_toolwindow: bool,
    #[case] has_owner: bool,
    #[case] expected: bool,
) {
    assert_eq!(
        is_tray_main_window_candidate(title, class_name, bounds, is_toolwindow, has_owner),
        expected
    );
}

#[rstest]
#[case("https://github.com/dcc-mcp", true)]
#[case("http://127.0.0.1:8765/index.html?q=1", true)]
#[case("https://[::1]:8080/api", true)]
#[case("file:///C:/Windows/System32/cmd.exe", false)]
#[case("javascript:alert(1)", false)]
#[case("https://:443", false)]
#[case("https://user@", false)]
#[case("https://example.com:99999/", false)]
#[case("https://example.com/bad url", false)]
#[case("https://example.com/\"quote\"", false)]
#[case("", false)]
fn validate_open_url_enforces_http_https_only(#[case] raw: &str, #[case] expected_ok: bool) {
    assert_eq!(validate_open_url(raw).is_ok(), expected_ok);
}

#[rstest]
fn extract_interactive_ui_elements_filters_and_redacts_passwords() {
    let raw = json!({
        "document_title": "Search - Bing",
        "document_url": "https://www.bing.com/search?q=dcc-mcp",
        "elements": [
            {
                "role": "Edit",
                "name": "Address and search bar",
                "value": "https://www.bing.com",
                "bounds": {"x": 120, "y": 40, "width": 800, "height": 32},
                "enabled": true,
                "focused": true,
                "offscreen": false,
                "is_password": false,
                "value_pattern_available": true
            },
            {
                "role": "Edit",
                "name": "Password",
                "value": "super-secret",
                "bounds": {"x": 120, "y": 90, "width": 300, "height": 32},
                "enabled": true,
                "focused": false,
                "offscreen": false,
                "is_password": true,
                "policy_category": "credential",
                "value_pattern_available": true
            },
            {
                "role": "Button",
                "name": "Search",
                "bounds": [940, 40, 64, 32],
                "enabled": true,
                "focused": false,
                "offscreen": false,
                "is_password": false,
                "invoke_pattern_available": true
            },
            {
                "role": "Button",
                "name": "Hidden Offscreen",
                "bounds": [10, 10, 40, 20],
                "enabled": true,
                "offscreen": true,
                "is_password": false
            }
        ]
    });

    let snap = extract_interactive_ui_elements(1234, 5678, &raw, 48, 9);
    assert_eq!(snap.document_title.as_deref(), Some("Search - Bing"));
    assert_eq!(
        snap.document_url.as_deref(),
        Some("https://www.bing.com/search?q=dcc-mcp")
    );
    assert_eq!(snap.elements.len(), 2);
    assert_eq!(snap.elements[0].id, 1);
    assert_eq!(snap.elements[0].name, "Address and search bar");
    assert_eq!(snap.elements[0].center, [520, 56]);
    assert!(snap.elements[0].editable);
    assert_eq!(snap.elements[1].id, 2);
    assert_eq!(snap.elements[1].name, "Search");
    assert_eq!(snap.elements[1].center, [972, 56]);
}

#[rstest]
#[case(0, 0, 24, 2)]
#[case(24, 2, 24, 2)]
#[case(180, 12, 180, 12)]
#[case(320, 16, 320, 16)]
#[case(1000, 64, 320, 16)]
fn clamp_uia_snapshot_limits_supports_deep_electron_and_chromium_trees(
    #[case] req_nodes: u32,
    #[case] req_depth: u32,
    #[case] exp_nodes: u32,
    #[case] exp_depth: u32,
) {
    assert_eq!(MAX_UIA_SNAPSHOT_NODES, 320);
    assert_eq!(MAX_UIA_SNAPSHOT_DEPTH, 16);
    assert_eq!(
        clamp_uia_snapshot_limits(req_nodes, req_depth),
        (exp_nodes, exp_depth)
    );
}

#[rstest]
fn extract_interactive_ui_elements_accepts_up_to_320_elements() {
    let items: Vec<_> = (0..350)
        .map(|i| {
            json!({
                "role": "Button",
                "name": format!("Action {i}"),
                "bounds": [i * 10, 20, 40, 24],
                "enabled": true,
                "focused": false,
                "offscreen": false,
                "is_password": false,
                "invoke_pattern_available": true
            })
        })
        .collect();
    let snap = extract_interactive_ui_elements(42, 77, &json!({ "elements": items }), 500, 4);
    assert_eq!(snap.elements.len(), 320);
    assert_eq!(snap.elements.last().unwrap().id, 320);
}

#[rstest]
fn diff_ui_snapshots_emits_compact_added_changed_removed_deltas() {
    let prev = NativeUiSnapshot {
        pid: 10,
        window_id: 20,
        document_title: Some("App".into()),
        document_url: None,
        elapsed_ms: 12,
        elements: vec![
            NativeUiElement {
                id: 1,
                role: "Button".into(),
                name: "Save".into(),
                value: None,
                bounds: [10, 10, 80, 30],
                center: [50, 25],
                enabled: true,
                focused: false,
                editable: false,
            },
            NativeUiElement {
                id: 2,
                role: "Edit".into(),
                name: "Search".into(),
                value: Some("foo".into()),
                bounds: [100, 10, 200, 30],
                center: [200, 25],
                enabled: true,
                focused: false,
                editable: true,
            },
            NativeUiElement {
                id: 3,
                role: "Button".into(),
                name: "Cancel".into(),
                value: None,
                bounds: [320, 10, 80, 30],
                center: [360, 25],
                enabled: true,
                focused: false,
                editable: false,
            },
        ],
    };
    let curr = NativeUiSnapshot {
        pid: 10,
        window_id: 20,
        document_title: Some("App".into()),
        document_url: None,
        elapsed_ms: 8,
        elements: vec![
            NativeUiElement {
                id: 1,
                role: "Button".into(),
                name: "Save".into(),
                value: None,
                bounds: [10, 10, 80, 30],
                center: [50, 25],
                enabled: true,
                focused: false,
                editable: false,
            },
            NativeUiElement {
                id: 2,
                role: "Edit".into(),
                name: "Search".into(),
                value: Some("foobar".into()),
                bounds: [100, 10, 200, 30],
                center: [200, 25],
                enabled: true,
                focused: true,
                editable: true,
            },
            NativeUiElement {
                id: 3,
                role: "Button".into(),
                name: "Apply".into(),
                value: None,
                bounds: [320, 10, 80, 30],
                center: [360, 25],
                enabled: true,
                focused: false,
                editable: false,
            },
        ],
    };

    let diff = diff_ui_snapshots(&prev, &curr);
    assert_eq!(diff.unchanged_count, 1);
    assert_eq!(diff.added.len(), 1);
    assert_eq!(diff.added[0].name, "Apply");
    assert_eq!(diff.removed.len(), 1);
    assert_eq!(diff.removed[0].name, "Cancel");
    assert_eq!(diff.changed.len(), 1);
    assert_eq!(diff.changed[0].name, "Search");
    assert!(
        diff.changed[0]
            .changes
            .contains(&"focused=false->true".into())
    );
    assert!(
        diff.changed[0]
            .changes
            .contains(&"value=foo->foobar".into())
    );
    assert!(
        diff.compact
            .iter()
            .any(|l| l.starts_with("+#3 Button \"Apply\""))
    );
    assert!(
        diff.compact
            .iter()
            .any(|l| l.starts_with("~#2 Edit \"Search\""))
    );
    assert!(
        diff.compact
            .iter()
            .any(|l| l.starts_with("-Button \"Cancel\""))
    );

    clear_warm_uia_session_cache();
}
