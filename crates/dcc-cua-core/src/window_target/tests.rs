use super::*;
use rstest::rstest;
use serde_json::json;

#[rstest]
fn failed_inventory_is_unknown_even_with_partial_candidates() {
    for rows in [vec![], vec![json!({"pid":42,"window_id":7})]] {
        let count = rows.len();
        let result = finish_inventory(rows, Some("EnumWindows: access denied (os error 5)".into()));
        assert!(
            result.is_err(),
            "failure became a successful inventory: {result:?}"
        );
        let error = result.unwrap_err();
        assert!(error.message.contains("os error 5"));
        let inventory = error.details.unwrap().window_inventory.unwrap();
        assert!(!inventory.complete);
        assert_eq!(inventory.partial_candidates.len(), count);
    }
}

#[rstest]
fn completed_inventory_can_be_empty() {
    assert!(finish_inventory(vec![], None).unwrap().is_empty());
}

#[rstest]
fn metadata_failures_are_scoped_to_candidates_that_could_match_the_query() {
    let good = json!({"pid":42,"window_id":7,"title":"Figma A","app_name":"Figma.exe","is_on_screen":true,"backend":"windows-native-window-inventory","metadata_complete":true});
    let bad = json!({"pid":99,"window_id":8,"title":null,"app_name":"Other.exe","metadata_complete":false,"metadata_errors":["GetWindowTextW: os error 5"]});
    let app = crate::ComputerUseWindowQuery {
        app: Some("Figma".into()),
        ..Default::default()
    };
    assert_eq!(
        app.filter_inventory(vec![good.clone(), bad.clone()])
            .unwrap(),
        vec![good.clone()]
    );
    let pid = crate::ComputerUseWindowQuery {
        process_id: Some(42),
        ..Default::default()
    };
    assert_eq!(
        pid.filter_inventory(vec![good.clone(), bad.clone()])
            .unwrap(),
        vec![good.clone()]
    );
    let unknown_app = json!({"pid":99,"window_id":8,"app_name":null,"metadata_complete":false,"metadata_errors":["OpenProcess: os error 5"]});
    assert!(
        app.filter_inventory(vec![good.clone(), unknown_app.clone()])
            .is_err()
    );
    let exact = crate::ComputerUseWindowQuery {
        window_handle: Some(7),
        ..Default::default()
    };
    assert_eq!(
        exact
            .filter_inventory(vec![good.clone(), unknown_app])
            .unwrap(),
        vec![good]
    );
    assert!(
        crate::ComputerUseWindowQuery::default()
            .filter_inventory(vec![bad.clone()])
            .unwrap()
            .len()
            == 1
    );
    let unknown = crate::ComputerUseWindowQuery {
        process_id: Some(99),
        ..Default::default()
    }
    .filter_inventory(vec![bad])
    .unwrap_err();
    assert!(unknown.message.contains("os error 5"));
}

#[rstest]
fn metadata_failures_preserve_candidates_without_fabricating_identity_or_geometry() {
    for api in [
        "OpenProcess",
        "QueryFullProcessImageNameW",
        "GetWindowThreadProcessId",
        "GetWindowRect",
        "GetWindowTextW",
    ] {
        let row = json!({"pid":null,"window_id":7,"app_name":null,"bounds":null,"title":"private UI text"});
        let error = finish_inventory(vec![row], Some(format!("{api}: os error 5"))).unwrap_err();
        let inventory = error.details.unwrap().window_inventory.unwrap();
        assert!(inventory.reason.contains(api));
        assert!(inventory.reason.contains("os error 5"));
        assert_eq!(inventory.partial_candidates[0].process_id, None);
        assert_eq!(inventory.partial_candidates[0].window_handle, 7);
        assert!(
            !serde_json::to_string(&inventory)
                .unwrap()
                .contains("private UI text")
        );
    }
}

#[rstest]
fn windows_discovery_accepts_only_the_exact_executable_or_its_stem() {
    let row = json!({"app_name":"Figma.exe","backend":"windows-native-window-inventory","pid":42,"window_id":7});
    for app in ["Figma", "figma.EXE"] {
        let query = crate::contracts::ComputerUseWindowQuery {
            app: Some(app.into()),
            ..Default::default()
        };
        assert!(query.matches_window(&row), "{app} did not match");
    }
    for app in ["Fig", "Figma.exe.exe", "Figma.exe/other"] {
        let query = crate::contracts::ComputerUseWindowQuery {
            app: Some(app.into()),
            ..Default::default()
        };
        assert!(!query.matches_window(&row));
    }
    let query = crate::contracts::ComputerUseWindowQuery {
        app: Some("Figma".into()),
        process_id: Some(43),
        ..Default::default()
    };
    assert!(!query.matches_window(&row));
    let query = crate::contracts::ComputerUseWindowQuery {
        app: Some("Figma".into()),
        ..Default::default()
    };
    assert!(!query.matches_window(&json!({"app_name":null})));
    assert!(!query.matches_window(&json!({"app_name":"Figma.exe"})));
    assert!(!query.matches_window(
        &json!({"app_name":"Figma Helper.exe","backend":"windows-native-window-inventory"})
    ));
}

#[rstest]
#[case::ime_class_default_ime(Some("IME"), Some("Default IME"), false, false, Some((0, 0)), true)]
#[case::ime_class_visible_nonzero(Some("IME"), Some("Default IME"), true, false, Some((100, 30)), true)]
#[case::msctfime_class(Some("MSCTFIME UI"), Some("MSCTFIME UI"), false, false, Some((120, 40)), true)]
#[case::invisible_default_ime_title_without_class(None, Some("Default IME"), false, false, Some((120, 40)), true)]
#[case::invisible_msctfime_title_without_class(None, Some("MSCTFIME UI"), false, false, Some((120, 40)), true)]
#[case::zero_area_invisible(Some("Notepad"), Some("Helper"), false, false, Some((0, 0)), true)]
#[case::zero_area_visible(Some("UnrealWindow"), Some(""), true, false, Some((0, 0)), true)]
#[case::zero_width_only(Some("Chrome_WidgetWin_1"), Some(""), false, false, Some((0, 400)), true)]
#[case::zero_height_only(Some("Chrome_WidgetWin_1"), Some(""), false, false, Some((400, 0)), true)]
#[case::minimized_real_window_kept(Some("Notepad"), Some("Untitled - Notepad"), false, true, Some((160, 28)), false)]
#[case::minimized_zero_bounds_real_window_kept(Some("UnrealWindow"), Some("Unreal Editor"), false, true, Some((0, 0)), false)]
#[case::normal_visible_notepad_kept(Some("Notepad"), Some("notes.txt - Notepad"), true, false, Some((960, 720)), false)]
#[case::hidden_non_ime_nonzero_kept(Some("DccCuaPixelsOnlyFixture"), Some("blocker"), false, false, Some((320, 240)), false)]
fn ghost_ime_and_zero_area_window_predicate(
    #[case] class_name: Option<&str>,
    #[case] title: Option<&str>,
    #[case] visible: bool,
    #[case] minimized: bool,
    #[case] dimensions: Option<(i32, i32)>,
    #[case] expected_ghost: bool,
) {
    assert_eq!(
        is_ghost_window(class_name, title, visible, minimized, dimensions),
        expected_ghost
    );
}

#[rstest]
fn filter_inventory_strips_ghost_ime_and_zero_area_rows_while_keeping_real_windows() {
    let real_notepad = json!({
        "pid": 1001,
        "window_id": 10,
        "title": "notes.txt - Notepad",
        "app_name": "Notepad.exe",
        "bounds": {"x": 100, "y": 100, "width": 800, "height": 600},
        "is_on_screen": true,
        "minimized": false,
        "metadata_complete": true,
        "backend": "windows-native-window-inventory",
    });
    let minimized_ue = json!({
        "pid": 1001,
        "window_id": 11,
        "title": "Unreal Editor",
        "app_name": "Notepad.exe",
        "bounds": {"x": -32000, "y": -32000, "width": 160, "height": 28},
        "is_on_screen": false,
        "minimized": true,
        "metadata_complete": true,
        "backend": "windows-native-window-inventory",
    });
    let default_ime = json!({
        "pid": 1001,
        "window_id": 12,
        "title": "Default IME",
        "app_name": "Notepad.exe",
        "bounds": {"x": 0, "y": 0, "width": 0, "height": 0},
        "is_on_screen": false,
        "minimized": false,
        "metadata_complete": true,
        "backend": "windows-native-window-inventory",
    });
    let msctfime = json!({
        "pid": 1001,
        "window_id": 13,
        "title": "MSCTFIME UI",
        "app_name": "Notepad.exe",
        "bounds": {"x": 0, "y": 0, "width": 120, "height": 40},
        "is_on_screen": false,
        "minimized": false,
        "metadata_complete": true,
        "backend": "windows-native-window-inventory",
    });
    let zero_size_ghost = json!({
        "pid": 1001,
        "window_id": 14,
        "title": "",
        "app_name": "Notepad.exe",
        "bounds": {"x": 0, "y": 0, "width": 0, "height": 0},
        "is_on_screen": false,
        "minimized": false,
        "metadata_complete": true,
        "backend": "windows-native-window-inventory",
    });

    let query = crate::ComputerUseWindowQuery {
        process_id: Some(1001),
        ..Default::default()
    };
    let filtered = query
        .filter_inventory(vec![
            real_notepad.clone(),
            minimized_ue.clone(),
            default_ime,
            msctfime,
            zero_size_ghost,
        ])
        .unwrap();
    assert_eq!(filtered, vec![real_notepad, minimized_ue]);
}

#[cfg(windows)]
#[rstest]
fn physical_dpi_scope_switches_to_per_monitor_v2_and_restores_caller_context() {
    use windows_sys::Win32::UI::HiDpi::{
        AreDpiAwarenessContextsEqual, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
        DPI_AWARENESS_CONTEXT_UNAWARE, GetThreadDpiAwarenessContext, SetThreadDpiAwarenessContext,
    };

    let original = unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_UNAWARE) };
    assert!(!original.is_null());
    {
        let _guard = PhysicalDpiScope::enter().expect("PerMonitorV2 context available");
        let active = unsafe { GetThreadDpiAwarenessContext() };
        assert_ne!(
            unsafe {
                AreDpiAwarenessContextsEqual(active, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2)
            },
            0
        );
    }
    let after = unsafe { GetThreadDpiAwarenessContext() };
    assert_ne!(
        unsafe { AreDpiAwarenessContextsEqual(after, DPI_AWARENESS_CONTEXT_UNAWARE) },
        0
    );
    let _ = unsafe { SetThreadDpiAwarenessContext(original) };
}
