use super::*;
use rstest::rstest;

const WS_POPUP_BIT: u32 = 0x8000_0000;

fn candidate(
    handle: u64,
    owner: u64,
    pid: u32,
    style: u32,
    class_name: &str,
    bounds: [i32; 4],
) -> RelatedPopupCandidate {
    RelatedPopupCandidate {
        window_handle: handle,
        owner_window_handle: owner,
        process_id: pid,
        resolved_process_id: pid,
        style,
        class_name: class_name.to_owned(),
        bounds,
        visible: true,
        minimized: false,
        cloaked: false,
    }
}

#[rstest]
#[case("Shell_TrayWnd", true)]
#[case("Progman", true)]
#[case("WorkerW", true)]
#[case("Shell_SecondaryTrayWnd", true)]
#[case("NotifyIconOverflowWindow", true)]
#[case("#32768", false)]
#[case("#32770", false)]
fn excludes_os_shell_classes(#[case] class_name: &str, #[case] excluded: bool) {
    assert_eq!(is_excluded_shell_class(class_name), excluded);
}

#[rstest]
fn includes_owned_dialog_menu_and_overlapping_same_pid_popup() {
    let target_hwnd = 100;
    let target_pid = 4200;
    let target_bounds = [100, 100, 800, 600];

    // Owned non-child dialog (even if partially outside target bounds).
    let owned_dialog = candidate(
        201,
        target_hwnd,
        target_pid,
        WS_POPUP_BIT,
        "#32770",
        [850, 500, 300, 250],
    );
    assert!(is_related_popup(
        target_hwnd,
        target_pid,
        target_bounds,
        &owned_dialog
    ));

    // Standard #32768 menu owned by target window.
    let menu = candidate(
        202,
        target_hwnd,
        target_pid,
        WS_POPUP_BIT,
        "#32768",
        [200, 150, 220, 320],
    );
    assert!(is_related_popup(
        target_hwnd,
        target_pid,
        target_bounds,
        &menu
    ));

    // Unowned overlapping #32768 menu from same real PID.
    let menu_unowned = candidate(
        203,
        0,
        target_pid,
        WS_POPUP_BIT,
        "#32768",
        [500, 650, 200, 180],
    );
    assert!(is_related_popup(
        target_hwnd,
        target_pid,
        target_bounds,
        &menu_unowned
    ));

    // Resolved ApplicationFrameHost -> CoreWindow PID match for owned popup.
    let mut uwp_popup = candidate(
        204,
        target_hwnd,
        9999,
        WS_POPUP_BIT,
        "PopupHost",
        [300, 300, 200, 150],
    );
    uwp_popup.resolved_process_id = target_pid;
    assert!(is_related_popup(
        target_hwnd,
        target_pid,
        target_bounds,
        &uwp_popup
    ));
}

#[rstest]
fn excludes_foreign_non_overlapping_child_shell_and_hidden_windows() {
    let target_hwnd = 100;
    let target_pid = 4200;
    let target_bounds = [100, 100, 800, 600];

    // Unrelated PID overlapping target.
    let foreign = candidate(
        301,
        0,
        7777,
        WS_POPUP_BIT,
        "CustomPopup",
        [200, 200, 200, 200],
    );
    assert!(!is_related_popup(
        target_hwnd,
        target_pid,
        target_bounds,
        &foreign
    ));

    // Foreign PID even if GW_OWNER points at target_hwnd (strict process ownership).
    let foreign_owned = candidate(
        302,
        target_hwnd,
        7777,
        WS_POPUP_BIT,
        "#32770",
        [200, 200, 200, 200],
    );
    assert!(!is_related_popup(
        target_hwnd,
        target_pid,
        target_bounds,
        &foreign_owned
    ));

    // Non-overlapping unowned WS_POPUP from shared host process.
    let disjoint = candidate(
        303,
        0,
        target_pid,
        WS_POPUP_BIT,
        "ToastWindow",
        [1200, 800, 200, 100],
    );
    assert!(!is_related_popup(
        target_hwnd,
        target_pid,
        target_bounds,
        &disjoint
    ));

    // WS_CHILD inside target is never a top-level popup.
    let child = candidate(
        304,
        target_hwnd,
        target_pid,
        WS_CHILD_BIT | WS_POPUP_BIT,
        "Button",
        [150, 150, 80, 30],
    );
    assert!(!is_related_popup(
        target_hwnd,
        target_pid,
        target_bounds,
        &child
    ));

    // OS shell class excluded even if same PID.
    let shell = candidate(
        305,
        target_hwnd,
        target_pid,
        WS_POPUP_BIT,
        "Shell_TrayWnd",
        [100, 650, 800, 48],
    );
    assert!(!is_related_popup(
        target_hwnd,
        target_pid,
        target_bounds,
        &shell
    ));

    // Unowned overlapping non-menu WS_POPUP from same PID must NOT be absorbed
    // (preserves separate occluders/sibling roots such as DccCuaPixelsOnlyFixture).
    let unowned_sibling = candidate(
        306,
        0,
        target_pid,
        WS_POPUP_BIT,
        "DccCuaPixelsOnlyFixture",
        [100, 100, 280, 220],
    );
    assert!(!is_related_popup(
        target_hwnd,
        target_pid,
        target_bounds,
        &unowned_sibling
    ));
}

#[rstest]
fn computes_union_bounds_clamped_to_virtual_desktop() {
    let target_bounds = [100, 100, 800, 600];
    let popups = vec![
        candidate(201, 100, 4200, WS_POPUP_BIT, "#32768", [800, 650, 250, 200]),
        candidate(202, 100, 4200, WS_POPUP_BIT, "#32770", [-50, 50, 200, 100]),
    ];
    let desktop = [0, 0, 1000, 800];
    // Raw union is [-50, 50]..[1050, 850] -> clamped to [0, 50, 1000, 750].
    let union = compute_clamped_union_bounds(target_bounds, &popups, desktop);
    assert_eq!(union, [0, 50, 1000, 750]);
}

#[rstest]
fn masks_uncovered_gap_pixels_between_target_and_popup() {
    let target_bounds = [0, 0, 100, 100];
    let popups = vec![candidate(
        201,
        100,
        4200,
        WS_POPUP_BIT,
        "#32768",
        [200, 0, 100, 100],
    )];
    let union_bounds = compute_clamped_union_bounds(target_bounds, &popups, [0, 0, 500, 500]);
    assert_eq!(union_bounds, [0, 0, 300, 100]);
    let gaps = uncovered_union_regions(target_bounds, union_bounds, &popups);
    assert_eq!(gaps, vec![[100, 0, 100, 100]]);

    // Contained popup creates no uncovered gap.
    let inside = vec![candidate(
        202,
        100,
        4200,
        WS_POPUP_BIT,
        "#32768",
        [10, 10, 40, 40],
    )];
    let inside_union = compute_clamped_union_bounds(target_bounds, &inside, [0, 0, 500, 500]);
    assert!(uncovered_union_regions(target_bounds, inside_union, &inside).is_empty());
}

#[cfg(windows)]
#[rstest]
fn revalidates_included_popups_in_root_z_order() {
    let target = 100_u64;
    let target_bounds = [0, 0, 100, 100];
    let popup = candidate(201, target, 4200, WS_POPUP_BIT, "#32768", [50, 50, 80, 60]);

    let ok_roots = [(201, [50, 50, 80, 60], true), (target, target_bounds, true)];
    assert!(
        validate_included_popups_in_z_order(target, std::slice::from_ref(&popup), &ok_roots)
            .is_ok()
    );

    let closed_roots = [(target, target_bounds, true)];
    assert!(
        validate_included_popups_in_z_order(target, std::slice::from_ref(&popup), &closed_roots)
            .is_err()
    );

    let hidden_roots = [
        (201, [50, 50, 80, 60], false),
        (target, target_bounds, true),
    ];
    assert!(
        validate_included_popups_in_z_order(target, std::slice::from_ref(&popup), &hidden_roots)
            .is_err()
    );

    let resized_roots = [(201, [50, 50, 90, 60], true), (target, target_bounds, true)];
    assert!(
        validate_included_popups_in_z_order(target, std::slice::from_ref(&popup), &resized_roots)
            .is_err()
    );
}

#[rstest]
fn helper_scripts_exclude_cloaked_popups_and_guard_popup_refresh() {
    let helpers = include_str!("../../assets/windows_uia_helpers.ps1");
    assert!(helpers.contains("DwmwaCloaked"));
    assert!(helpers.contains("IsWindowCloaked(hwnd)"));

    let backend = include_str!("../../assets/windows_uia_backend.ps1");
    let popup_section = backend
        .split_once("for ($pIdx = 0; $pIdx -lt $relatedPopupRoots.Count; $pIdx++)")
        .expect("popup loop present")
        .1;
    assert!(popup_section.contains("GetUpdatedCache($SnapshotCacheRequest)"));
    assert!(popup_section.contains("catch {") && popup_section.contains("continue"));
}
