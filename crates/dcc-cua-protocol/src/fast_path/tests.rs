use rstest::rstest;

use super::*;

#[rstest]
fn resolves_universal_and_blender_fast_paths_without_screenshots() {
    let scroll = resolve_fast_path("Scroll down", FastPathAppContext::Generic).unwrap();
    assert_eq!(scroll.command_id, "scroll_down");
    assert!(!scroll.requires_screenshot);
    assert_eq!(
        scroll.actions,
        vec![FastPathAction::Scroll { dx: 0, dy: 3 }]
    );

    let wire = resolve_fast_path("线框模式", FastPathAppContext::Blender).unwrap();
    assert_eq!(wire.command_id, "blender_wireframe");
    assert_eq!(
        wire.actions,
        vec![FastPathAction::KeySequence {
            keys: vec!["Z".into(), "4".into()],
            delay_ms: 0
        }]
    );
}

#[rstest]
fn browser_shortcuts_do_not_fire_inside_dcc_apps() {
    assert!(resolve_fast_path("reload", FastPathAppContext::Browser).is_some());
    assert!(resolve_fast_path("reload", FastPathAppContext::Blender).is_none());
    assert!(resolve_fast_path("wireframe", FastPathAppContext::Browser).is_none());
}

#[rstest]
fn refuses_multi_step_and_destructive_requests() {
    assert!(
        resolve_fast_path("scroll down and click submit", FastPathAppContext::Browser).is_none()
    );
    assert!(resolve_fast_path("delete the selected mesh", FastPathAppContext::Blender).is_none());
    assert!(resolve_fast_path("撤销然后删除物体", FastPathAppContext::Blender).is_none());
}
