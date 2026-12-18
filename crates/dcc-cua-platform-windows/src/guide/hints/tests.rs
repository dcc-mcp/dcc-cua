use super::*;
mod provider;

#[test]
fn navigation_hints_never_select_among_duplicates() {
    assert_eq!(reject_count(0, false), Some(Match::Missing));
    assert_eq!(reject_count(0, true), Some(Match::Unavailable));
    assert_eq!(reject_count(1, false), None);
    assert_eq!(reject_count(2, false), Some(Match::Ambiguous));
    assert_eq!(reject_count(3, true), Some(Match::Ambiguous));
}

const WINDOW: [i32; 4] = [-1280, 30, 1200, 800];
fn node(role: UIA_CONTROLTYPE_ID, rect: [i32; 4]) -> Geometry {
    Geometry { role, rect }
}

#[test]
fn navigation_hints_require_a_narrow_left_navigation_rail() {
    let sidebar = [-1270, 32, 96, 770];
    assert!(navigation_container(
        0,
        WINDOW,
        96,
        node(UIA_ToolBarControlTypeId, sidebar),
        false
    ));
    assert!(navigation_container(
        0,
        WINDOW,
        96,
        node(UIA_TabControlTypeId, sidebar),
        false
    ));
    assert!(!navigation_container(
        0,
        WINDOW,
        96,
        node(UIA_PaneControlTypeId, sidebar),
        false
    ));
    assert!(navigation_container(
        0,
        WINDOW,
        96,
        node(UIA_PaneControlTypeId, sidebar),
        true
    ));
    for role in [
        UIA_EditControlTypeId,
        UIA_ListControlTypeId,
        UIA_DocumentControlTypeId,
        UIA_ListItemControlTypeId,
        UIA_TextControlTypeId,
    ] {
        assert!(!navigation_container(
            0,
            WINDOW,
            96,
            node(role, sidebar),
            true
        ));
    }
    for rect in [
        [-800, 32, 96, 760],
        [-1270, 32, 356, 770],
        [-1270, 32, 96, 120],
        WINDOW,
        [-1281, 30, 96, 770],
    ] {
        assert!(!navigation_container(
            0,
            WINDOW,
            96,
            node(UIA_ToolBarControlTypeId, rect),
            true
        ));
    }
}

#[test]
fn navigation_hints_refuse_chat_cards_and_unmarked_workbench_panels() {
    let panel = node(UIA_GroupControlTypeId, [-1150, 64, 940, 740]);
    assert!(!navigation_container(1, WINDOW, 96, panel, false));
    assert!(!navigation_container(1, WINDOW, 96, panel, true));
    let workbench = node(UIA_TabControlTypeId, panel.rect);
    assert!(navigation_container(1, WINDOW, 96, workbench, true));
    assert!(!navigation_container(1, WINDOW, 96, workbench, false));
    assert!(!navigation_container(
        1,
        WINDOW,
        96,
        node(UIA_GroupControlTypeId, [-800, 90, 410, 140]),
        true
    ));
    assert!(!navigation_container(
        1,
        WINDOW,
        96,
        node(UIA_DocumentControlTypeId, panel.rect),
        true
    ));
    assert!(!navigation_container(2, WINDOW, 96, panel, true));
}

#[test]
fn navigation_hints_validate_containment_and_physical_dpi() {
    assert!(!contains(WINDOW, [-90, 50, 40, 50]));
    assert!(!contains(WINDOW, [-1270, 32, i32::MAX, 44]));
    assert!(contains(WINDOW, [-1270, 32, 44, 44]));
    assert!(!item_size([0, 0, 100, 190], WINDOW, 96));
    assert!(item_size([0, 0, 100, 190], WINDOW, 144));
    assert!(!item_size(WINDOW, WINDOW, 192));
}
