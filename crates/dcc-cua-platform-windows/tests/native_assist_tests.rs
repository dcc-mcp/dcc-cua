#![cfg(windows)]

use dcc_cua_platform_windows::{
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
#[case("file:///C:/Windows/System32/cmd.exe", false)]
#[case("javascript:alert(1)", false)]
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
