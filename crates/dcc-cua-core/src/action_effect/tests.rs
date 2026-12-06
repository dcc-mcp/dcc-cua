use rstest::rstest;
use serde_json::json;

use super::*;

fn window(
    pid: u32,
    hwnd: u64,
    title: &str,
    app_name: &str,
    is_foreground: bool,
) -> TopLevelWindowSnapshot {
    TopLevelWindowSnapshot {
        pid,
        hwnd,
        title: title.into(),
        app_name: app_name.into(),
        is_foreground,
    }
}

fn click_result(effect: &str, status: ComputerUseToolStatus) -> ComputerUseToolResult {
    ComputerUseToolResult {
        status,
        value: json!({
            "success": status == ComputerUseToolStatus::Succeeded,
            "cua": {
                "success": status == ComputerUseToolStatus::Succeeded,
                "route": "windows_scoped_fast_input",
                "delivery": {
                    "mode": "foreground",
                    "backend_id": "windows.send_input.foreground_click.v1",
                    "api_accepted": status == ComputerUseToolStatus::Succeeded,
                    "consumer_effect_confirmed": false,
                    "completion_known": true,
                    "confirmed": status == ComputerUseToolStatus::Succeeded,
                    "input_sent": status == ComputerUseToolStatus::Succeeded,
                },
                "effect": effect,
            }
        }),
        text: "Windows accepted the complete scoped click at (100, 200); verify the target effect before continuing.".into(),
        images: Vec::new(),
        degraded: false,
    }
}

#[rstest]
fn diff_detects_new_browser_window_from_other_process() {
    let target_hwnd = 0x1001;
    let before = vec![window(100, target_hwnd, "Catalog App", "catalog.exe", true)];
    let after = vec![
        window(100, target_hwnd, "Catalog App", "catalog.exe", false),
        window(200, 0x2002, "Item Detail - Chrome", "chrome.exe", true),
    ];

    let changes = diff_window_snapshots(&before, &after, target_hwnd);
    assert_eq!(
        changes,
        vec![
            WindowChange {
                kind: WindowChangeKind::Appeared,
                pid: 200,
                hwnd: 0x2002,
                title: "Item Detail - Chrome".into(),
                previous_title: None,
                app_name: "chrome.exe".into(),
                is_foreground: true,
                is_target_window: false,
            },
            WindowChange {
                kind: WindowChangeKind::ForegroundChanged,
                pid: 100,
                hwnd: target_hwnd,
                title: "Catalog App".into(),
                previous_title: None,
                app_name: "catalog.exe".into(),
                is_foreground: false,
                is_target_window: true,
            },
        ]
    );
}

#[rstest]
fn diff_detects_existing_browser_tab_title_and_foreground_changes() {
    let target_hwnd = 0x1001;
    let before = vec![
        window(100, target_hwnd, "Catalog App", "catalog.exe", true),
        window(200, 0x2002, "Home - Chrome", "chrome.exe", false),
    ];
    let after = vec![
        window(100, target_hwnd, "Catalog App", "catalog.exe", false),
        window(200, 0x2002, "Item Detail - Chrome", "chrome.exe", true),
    ];

    let changes = diff_window_snapshots(&before, &after, target_hwnd);
    assert_eq!(
        changes,
        vec![
            WindowChange {
                kind: WindowChangeKind::TitleChanged,
                pid: 200,
                hwnd: 0x2002,
                title: "Item Detail - Chrome".into(),
                previous_title: Some("Home - Chrome".into()),
                app_name: "chrome.exe".into(),
                is_foreground: true,
                is_target_window: false,
            },
            WindowChange {
                kind: WindowChangeKind::ForegroundChanged,
                pid: 100,
                hwnd: target_hwnd,
                title: "Catalog App".into(),
                previous_title: None,
                app_name: "catalog.exe".into(),
                is_foreground: false,
                is_target_window: true,
            },
            WindowChange {
                kind: WindowChangeKind::ForegroundChanged,
                pid: 200,
                hwnd: 0x2002,
                title: "Item Detail - Chrome".into(),
                previous_title: None,
                app_name: "chrome.exe".into(),
                is_foreground: true,
                is_target_window: false,
            },
        ]
    );
}

#[rstest]
fn diff_detects_disappeared_window_and_empty_when_unchanged() {
    let target_hwnd = 0x1001;
    let before = vec![
        window(100, target_hwnd, "Editor", "editor.exe", true),
        window(300, 0x3003, "Preview", "preview.exe", false),
    ];
    let unchanged = diff_window_snapshots(&before, &before, target_hwnd);
    assert!(unchanged.is_empty());

    let after = vec![window(100, target_hwnd, "Editor", "editor.exe", true)];
    let changes = diff_window_snapshots(&before, &after, target_hwnd);
    assert_eq!(
        changes,
        vec![WindowChange {
            kind: WindowChangeKind::Disappeared,
            pid: 300,
            hwnd: 0x3003,
            title: "Preview".into(),
            previous_title: None,
            app_name: "preview.exe".into(),
            is_foreground: false,
            is_target_window: false,
        }]
    );
}

#[rstest]
#[case::target_pixels_changed_no_window_changes(
    Some(true),
    vec![],
    Some(ActionEffectStatus::TargetChanged),
)]
#[case::target_pixels_changed_with_new_window(
    Some(true),
    vec![WindowChange {
        kind: WindowChangeKind::Appeared,
        pid: 200,
        hwnd: 0x2002,
        title: "Detail - Chrome".into(),
        previous_title: None,
        app_name: "chrome.exe".into(),
        is_foreground: true,
        is_target_window: false,
    }],
    Some(ActionEffectStatus::TargetChanged),
)]
#[case::target_unchanged_and_new_window_appeared(
    Some(false),
    vec![WindowChange {
        kind: WindowChangeKind::Appeared,
        pid: 200,
        hwnd: 0x2002,
        title: "Detail - Chrome".into(),
        previous_title: None,
        app_name: "chrome.exe".into(),
        is_foreground: true,
        is_target_window: false,
    }],
    Some(ActionEffectStatus::EffectElsewhere),
)]
#[case::target_unchanged_and_other_window_title_changed(
    Some(false),
    vec![WindowChange {
        kind: WindowChangeKind::TitleChanged,
        pid: 200,
        hwnd: 0x2002,
        title: "Detail - Chrome".into(),
        previous_title: Some("Home - Chrome".into()),
        app_name: "chrome.exe".into(),
        is_foreground: false,
        is_target_window: false,
    }],
    Some(ActionEffectStatus::EffectElsewhere),
)]
#[case::target_unchanged_and_other_window_gained_foreground(
    Some(false),
    vec![WindowChange {
        kind: WindowChangeKind::ForegroundChanged,
        pid: 200,
        hwnd: 0x2002,
        title: "Chrome".into(),
        previous_title: None,
        app_name: "chrome.exe".into(),
        is_foreground: true,
        is_target_window: false,
    }],
    Some(ActionEffectStatus::EffectElsewhere),
)]
#[case::target_unchanged_and_other_window_disappeared(
    Some(false),
    vec![WindowChange {
        kind: WindowChangeKind::Disappeared,
        pid: 300,
        hwnd: 0x3003,
        title: "Preview".into(),
        previous_title: None,
        app_name: "preview.exe".into(),
        is_foreground: false,
        is_target_window: false,
    }],
    Some(ActionEffectStatus::EffectElsewhere),
)]
#[case::target_unchanged_and_other_window_merely_lost_foreground(
    Some(false),
    vec![
        WindowChange {
            kind: WindowChangeKind::ForegroundChanged,
            pid: 999,
            hwnd: 0x9999,
            title: "Terminal".into(),
            previous_title: None,
            app_name: "wt.exe".into(),
            is_foreground: false,
            is_target_window: false,
        },
        WindowChange {
            kind: WindowChangeKind::ForegroundChanged,
            pid: 100,
            hwnd: 0x1001,
            title: "Catalog".into(),
            previous_title: None,
            app_name: "catalog.exe".into(),
            is_foreground: true,
            is_target_window: true,
        },
    ],
    Some(ActionEffectStatus::NoVisibleChange),
)]
#[case::target_unchanged_and_no_window_changes(
    Some(false),
    vec![],
    Some(ActionEffectStatus::NoVisibleChange),
)]
#[case::target_digest_unavailable_but_new_window_appeared(
    None,
    vec![WindowChange {
        kind: WindowChangeKind::Appeared,
        pid: 200,
        hwnd: 0x2002,
        title: "Detail - Chrome".into(),
        previous_title: None,
        app_name: "chrome.exe".into(),
        is_foreground: true,
        is_target_window: false,
    }],
    Some(ActionEffectStatus::EffectElsewhere),
)]
#[case::target_digest_unavailable_and_no_window_changes(None, vec![], None)]
fn derive_effect_status_covers_three_way_matrix(
    #[case] target_frame_changed: Option<bool>,
    #[case] window_changes: Vec<WindowChange>,
    #[case] expected: Option<ActionEffectStatus>,
) {
    assert_eq!(
        derive_action_effect_status(target_frame_changed, &window_changes),
        expected
    );
}

#[rstest]
fn apply_report_reports_effect_elsewhere_without_breaking_delivery_fields() {
    let target_hwnd = 0x1001;
    let before = vec![window(100, target_hwnd, "Catalog App", "catalog.exe", true)];
    let after = vec![
        window(100, target_hwnd, "Catalog App", "catalog.exe", false),
        window(200, 0x2002, "Detail Page - Chrome", "chrome.exe", true),
    ];
    let digest = 0x1234_5678_9abc_def0;
    let report = build_action_effect_report(
        target_hwnd,
        Some(digest),
        Some(digest),
        Some(&before),
        Some(&after),
    );
    let mut result = click_result("unverifiable", ComputerUseToolStatus::Succeeded);

    apply_action_effect_report(&mut result, &report);

    assert_eq!(result.value["effect_status"], "effect_elsewhere");
    assert_eq!(result.value["cua"]["effect"], "effect_elsewhere");
    assert_eq!(result.value["target_frame_digest"]["changed"], false);
    assert_eq!(
        result.value["target_frame_digest"]["before"],
        "123456789abcdef0"
    );
    assert_eq!(
        result.value["target_frame_digest"]["after"],
        "123456789abcdef0"
    );
    assert_eq!(result.value["window_changes"][0]["kind"], "appeared");
    assert_eq!(result.value["window_changes"][0]["pid"], 200);
    assert_eq!(result.value["window_changes"][0]["hwnd"], 0x2002);
    assert_eq!(
        result.value["window_changes"][0]["title"],
        "Detail Page - Chrome"
    );
    // Existing delivery fields remain backward-compatible.
    assert_eq!(result.value["cua"]["delivery"]["confirmed"], true);
    assert_eq!(result.value["cua"]["delivery"]["input_sent"], true);
    assert_eq!(
        result.value["cua"]["delivery"]["consumer_effect_confirmed"],
        false
    );
    assert!(result.text.contains("window_changes"));
}

#[rstest]
fn apply_report_reports_no_visible_change_when_nothing_changed() {
    let target_hwnd = 0x1001;
    let windows = vec![window(100, target_hwnd, "Catalog App", "catalog.exe", true)];
    let report = build_action_effect_report(
        target_hwnd,
        Some(0xaaaa),
        Some(0xaaaa),
        Some(&windows),
        Some(&windows),
    );
    let mut result = click_result("unverifiable", ComputerUseToolStatus::Succeeded);

    apply_action_effect_report(&mut result, &report);

    assert_eq!(result.value["effect_status"], "no_visible_change");
    assert_eq!(result.value["cua"]["effect"], "no_visible_change");
    assert_eq!(result.value["target_frame_digest"]["changed"], false);
    assert_eq!(result.value["window_changes"], json!([]));
    assert_eq!(result.value["cua"]["delivery"]["confirmed"], true);
    assert_eq!(result.value["cua"]["delivery"]["input_sent"], true);
}

#[rstest]
fn apply_report_preserves_not_attempted_and_confirmed_effects() {
    let report = build_action_effect_report(0x1001, Some(1), Some(1), Some(&[]), Some(&[]));

    let mut rejected = click_result("not_attempted", ComputerUseToolStatus::Rejected);
    apply_action_effect_report(&mut rejected, &report);
    assert_eq!(rejected.value["cua"]["effect"], "not_attempted");

    let mut confirmed = click_result("confirmed", ComputerUseToolStatus::Succeeded);
    apply_action_effect_report(&mut confirmed, &report);
    assert_eq!(confirmed.value["cua"]["effect"], "confirmed");
}

#[rstest]
fn inventory_conversion_filters_ghost_windows_and_keeps_partial_metadata_rows() {
    let rows = vec![
        json!({
            "pid": 100,
            "window_id": 0x1001,
            "title": "Default IME",
            "class_name": "IME",
            "is_on_screen": false,
            "minimized": false,
            "metadata_complete": true,
        }),
        json!({
            "pid": 200,
            "window_id": 0x2002,
            "title": "Elevated Browser",
            "app_name": null,
            "is_on_screen": true,
            "is_foreground": true,
            "metadata_complete": false,
        }),
    ];

    let snapshots = top_level_window_snapshots_from_inventory(&rows);
    assert_eq!(
        snapshots,
        vec![TopLevelWindowSnapshot {
            pid: 200,
            hwnd: 0x2002,
            title: "Elevated Browser".into(),
            app_name: String::new(),
            is_foreground: true,
        }]
    );
}
