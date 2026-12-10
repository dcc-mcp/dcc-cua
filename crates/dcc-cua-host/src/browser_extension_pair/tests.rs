use rstest::rstest;
use serde_json::json;

use super::{
    DEFAULT_EXTENSION_NAME, build_pixel_click, find_extension_toolbar_button,
    find_extensions_menu_button, find_extensions_menu_item, find_omnibox_value,
    map_uia_bounds_center_to_snapshot_px, omnibox_matches_expected_origin,
};

#[rstest]
#[case(
    "studio.youtube.com/channel/UC3shygkeiqIzW_ALbfNGBiQ",
    "https://studio.youtube.com",
    true
)]
#[case(
    "https://studio.youtube.com/channel/UC3shygkeiqIzW_ALbfNGBiQ",
    "https://studio.youtube.com",
    true
)]
#[case(
    "https://STUDIO.YOUTUBE.COM:443/upload",
    "https://studio.youtube.com",
    true
)]
#[case("http://localhost:8080/upload?x=1", "http://localhost:8080", true)]
#[case("localhost:8080/upload", "http://localhost:8080", false)]
#[case(
    "http://studio.youtube.com/channel/UC",
    "https://studio.youtube.com",
    false
)]
#[case(
    "pypi.org/manage/project/auroraview/settings/publishing/",
    "https://studio.youtube.com",
    false
)]
#[case(
    "https://studio.youtube.com@evil.example/phish",
    "https://studio.youtube.com",
    false
)]
#[case(
    "studio.youtube.com.evil.example/upload",
    "https://studio.youtube.com",
    false
)]
#[case("chrome://extensions/", "https://studio.youtube.com", false)]
#[case("studio.youtube.com tutorial", "https://studio.youtube.com", false)]
#[case("", "https://studio.youtube.com", false)]
fn omnibox_origin_gate_is_fail_closed(
    #[case] omnibox: &str,
    #[case] expected: &str,
    #[case] should_pass: bool,
) {
    let result = omnibox_matches_expected_origin(omnibox, expected);
    assert_eq!(
        result.is_ok(),
        should_pass,
        "omnibox={omnibox:?} expected={expected:?} got={result:?}"
    );
}

#[rstest]
fn uia_matchers_locate_omnibox_pinned_button_and_extensions_menu() {
    let tree = json!({
        "elements": [
            {
                "role": "Edit",
                "class_name": "OmniboxViewViews",
                "name": "地址和搜索栏",
                "value": "studio.youtube.com/channel/UC3shygkeiqIzW_ALbfNGBiQ",
                "enabled": true,
                "offscreen": false,
                "element_token": "tok-omnibox",
                "element_index": 95
            },
            {
                "role": "Button",
                "class_name": "ToolbarActionView",
                "name": "DCC-CUA Browser Provider\n想要访问此网站",
                "enabled": true,
                "offscreen": false,
                "element_token": "tok-ext",
                "element_index": 127
            },
            {
                "role": "Button",
                "class_name": "ExtensionsToolbarButton",
                "name": "扩展程序",
                "enabled": true,
                "offscreen": false,
                "element_token": "tok-menu",
                "element_index": 130
            }
        ]
    });

    assert_eq!(
        find_omnibox_value(&tree).as_deref(),
        Some("studio.youtube.com/channel/UC3shygkeiqIzW_ALbfNGBiQ")
    );
    let btn = find_extension_toolbar_button(&tree, DEFAULT_EXTENSION_NAME).unwrap();
    assert_eq!(btn.element_token, "tok-ext");
    assert_eq!(btn.element_index, Some(127));

    let menu = find_extensions_menu_button(&tree).unwrap();
    assert_eq!(menu.element_token, "tok-menu");

    let popup_tree = json!({
        "elements": [
            {
                "role": "Button",
                "name": "Pin DCC-CUA Browser Provider",
                "enabled": true,
                "offscreen": false,
                "element_token": "tok-pin"
            },
            {
                "role": "Button",
                "name": "DCC-CUA Browser Provider",
                "enabled": true,
                "offscreen": false,
                "element_token": "tok-item"
            }
        ]
    });
    let item = find_extensions_menu_item(&popup_tree, DEFAULT_EXTENSION_NAME).unwrap();
    assert_eq!(item.element_token, "tok-item");
}

#[rstest]
fn unpinned_toolbar_action_with_null_bounds_is_skipped_for_extensions_menu() {
    let tree = json!({
        "elements": [
            {
                "role": "Button",
                "class_name": "ToolbarActionView",
                "name": "DCC-CUA Browser Provider\n想要访问此网站",
                "enabled": true,
                "offscreen": false,
                "bounds": null,
                "element_token": "tok-unpinned"
            },
            {
                "role": "Button",
                "class_name": "ExtensionsToolbarButton",
                "name": "扩展程序",
                "enabled": true,
                "offscreen": false,
                "bounds": { "x": 1703, "y": 353, "width": 52, "height": 52 },
                "element_token": "tok-menu"
            }
        ]
    });

    assert!(
        find_extension_toolbar_button(&tree, DEFAULT_EXTENSION_NAME).is_none(),
        "unpinned ToolbarActionView with null bounds must not be clicked directly"
    );
    let menu = find_extensions_menu_button(&tree).unwrap();
    assert_eq!(menu.element_token, "tok-menu");
    assert_eq!(menu.bounds, Some([1703.0, 353.0, 52.0, 52.0]));

    // Dynamic post-setTitle Chromium tooltip ("DCC-CUA: unpaired — ...") is matched too!
    let dynamic_tree = json!({
        "elements": [
            {
                "role": "Button",
                "class_name": "ToolbarActionView",
                "name": "DCC-CUA: unpaired — Select the exact tab and click to pair.\n想要访问此网站",
                "enabled": true,
                "offscreen": false,
                "bounds": { "x": -777, "y": 332, "width": 51, "height": 52 },
                "element_token": "tok-dynamic"
            }
        ]
    });
    let dyn_btn = find_extension_toolbar_button(&dynamic_tree, DEFAULT_EXTENSION_NAME).unwrap();
    assert_eq!(dyn_btn.element_token, "tok-dynamic");
    let snap = json!({
        "coordinate_space": {
            "width": 1568,
            "height": 941,
            "source_rect": [-2046, 262, 1787, 1071]
        }
    });
    let (px, py) = map_uia_bounds_center_to_snapshot_px(dyn_btn.bounds.unwrap(), &snap).unwrap();
    assert!((px - 1135.9).abs() < 0.5 && (py - 84.3).abs() < 0.5);
}

#[rstest]
fn pixel_fallback_click_action_binds_exact_observation_and_foreground_coords() {
    let action = build_pixel_click("obs-px-42".into(), 1716.0, 124.0).unwrap();
    assert_eq!(action.action, "click");
    assert_eq!(action.observation_id.as_deref(), Some("obs-px-42"));
    assert_eq!(action.delivery_mode.as_deref(), Some("foreground"));
    assert_eq!(action.x, Some(1716.0));
    assert_eq!(action.y, Some(124.0));
    assert!(action.element_token.is_none());
    assert!(action.element_index.is_none());
}

#[rstest]
fn pairing_requires_the_resolved_tab_even_when_origins_match() {
    use super::provider_matches_tab;

    let provider = json!({"pairing":{"origin":"https://ci.example.test","tab_id":7}});
    assert!(provider_matches_tab(
        &provider,
        "https://ci.example.test",
        None
    ));
    assert!(provider_matches_tab(
        &provider,
        "https://ci.example.test",
        Some(7)
    ));
    assert!(!provider_matches_tab(
        &provider,
        "https://ci.example.test",
        Some(8)
    ));
    assert!(!provider_matches_tab(
        &provider,
        "https://other.example.test",
        Some(7)
    ));
}
