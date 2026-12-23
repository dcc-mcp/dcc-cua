use rstest::rstest;

use super::*;

#[rstest]
#[case::input_only(Proof::InputRoute, WS_DISABLED, TOPMOST_PASS_THROUGH, Some((0, 0)), Some(WDA_NONE), true)]
#[case::never_unmask(Proof::WindowPixels, WS_DISABLED, TOPMOST_PASS_THROUGH, Some((0, 0)), Some(WDA_NONE), false)]
#[case::enabled(Proof::InputRoute, 0, PASS_THROUGH, Some((0, 0)), Some(WDA_NONE), false)]
#[case::interactive(Proof::InputRoute, WS_DISABLED, TOPMOST_PASS_THROUGH & !WS_EX_TRANSPARENT, Some((0, 0)), Some(WDA_NONE), false)]
#[case::not_layered(Proof::InputRoute, WS_DISABLED, TOPMOST_PASS_THROUGH & !WS_EX_LAYERED, Some((0, 0)), Some(WDA_NONE), false)]
#[case::not_topmost(Proof::InputRoute, WS_DISABLED, TOPMOST_PASS_THROUGH & !WS_EX_TOPMOST, Some((0, 0)), Some(WDA_NONE), false)]
#[case::tinted(Proof::InputRoute, WS_DISABLED, TOPMOST_PASS_THROUGH, Some((LWA_ALPHA, 1)), Some(WDA_NONE), false)]
#[case::opaque(Proof::InputRoute, WS_DISABLED, TOPMOST_PASS_THROUGH, Some((LWA_ALPHA, 255)), Some(WDA_NONE), false)]
#[case::unknown_affinity(Proof::InputRoute, WS_DISABLED, TOPMOST_PASS_THROUGH, Some((0, 0)), None, false)]
#[case::excluded(Proof::InputRoute, WS_DISABLED, TOPMOST_PASS_THROUGH, Some((0, 0)), Some(0x11), false)]
#[case::failed_read(
    Proof::InputRoute,
    WS_DISABLED,
    TOPMOST_PASS_THROUGH,
    None,
    Some(WDA_NONE),
    false
)]
#[case::nonzero(Proof::InputRoute, WS_DISABLED, TOPMOST_PASS_THROUGH, Some((0, 1)), Some(WDA_NONE), false)]
#[case::color_key(Proof::InputRoute, WS_DISABLED, TOPMOST_PASS_THROUGH, Some((1, 0)), Some(WDA_NONE), false)]
fn disabled_overlay_proof_is_scoped_to_physical_input(
    #[case] proof: Proof,
    #[case] style: u32,
    #[case] extended: u32,
    #[case] attributes: Option<(u32, u8)>,
    #[case] affinity: Option<u32>,
    #[case] allowed: bool,
) {
    assert_eq!(
        require_layer(proof, style | 0x10000000, extended, attributes, affinity).is_ok(),
        allowed
    );
}

#[rstest]
#[case::transparent(Some((LWA_ALPHA, 0)), Some(WDA_NONE), true)]
#[case::barely_visible(Some((LWA_ALPHA, 1)), Some(WDA_NONE), false)]
#[case::tinted(Some((LWA_ALPHA, 56)), Some(WDA_NONE), false)]
#[case::opaque(Some((LWA_ALPHA, 255)), Some(WDA_NONE), false)]
#[case::color_key_only(Some((1, 0)), Some(WDA_NONE), false)]
#[case::unknown_flags(Some((0, 0)), Some(WDA_NONE), false)]
#[case::unknown_alpha(None, Some(WDA_NONE), false)]
#[case::unknown_affinity(Some((LWA_ALPHA, 0)), None, false)]
#[case::protected(Some((LWA_ALPHA, 0)), Some(0x11), false)]
fn pass_through_style_requires_separate_visual_and_privacy_proof(
    #[case] attributes: Option<(u32, u8)>,
    #[case] affinity: Option<u32>,
    #[case] accepted: bool,
) {
    assert_eq!(
        require_transparent_layer(attributes, affinity).is_ok(),
        accepted
    );
}

#[rstest]
#[case::over_panel((-1, 20), false)]
#[case::past_right_edge((0, 20), true)]
#[case::past_bottom_edge((-1, 21), true)]
fn passive_overlay_cannot_hide_a_one_pixel_interactive_root(
    #[case] point: (i32, i32),
    #[case] pass_through: bool,
) {
    let bounds = [-100, 0, 200, 100];
    let roots = vec![
        (11, bounds, true),
        (12, [-1, 20, 1, 1], true),
        (33, bounds, true),
    ];
    let passive = all_pass_through(33, point, &roots, |id| id == 11);
    assert_eq!(passive, pass_through);

    // Pointer transparency never makes the underlying pixels publishable.
    let regions = crate::visible_capture::root_occlusion_regions(33, bounds, &roots).unwrap();
    assert!(!crate::occlusion::point_visible(point, bounds, &regions));
}

#[rstest]
fn rejects_incomplete_or_interactive_covering_stacks() {
    let r = [-100, 20, 300, 200];
    let roots = vec![(11, r, true), (12, r, true), (33, r, true)];
    assert!(all_pass_through(33, (3, 88), &roots, |_| true));
    assert!(!all_pass_through(33, (3, 88), &roots, |id| id == 11));
    assert!(!all_pass_through(44, (3, 88), &roots, |_| true));
    assert!(!all_pass_through(33, (201, 88), &roots, |_| true));
    assert!(!all_pass_through(33, (3, 88), &vec![(33, r, true)], |_| {
        true
    }));
    assert!(all_overlapping_pass_through(33, r, &roots, |_| true));
    assert!(!all_overlapping_pass_through(33, r, &roots, |id| id == 11));
    let disjoint = [500, 20, 100, 100];
    let mixed = vec![(11, disjoint, true), (12, r, true), (33, r, true)];
    assert!(all_overlapping_pass_through(33, r, &mixed, |id| id == 12));
}

#[rstest]
fn style_and_actual_recipient_are_independent_requirements() {
    let visible = 0x10000000;
    assert!(passive_style(visible, PASS_THROUGH));
    for flag in [WS_EX_LAYERED, WS_EX_TRANSPARENT, WS_EX_NOACTIVATE] {
        assert!(!passive_style(visible, PASS_THROUGH & !flag));
    }
    assert!(!passive_style(visible | WS_DISABLED, PASS_THROUGH));
    assert!(passive_style(visible | WS_DISABLED, TOPMOST_PASS_THROUGH));
    assert!(!passive_style(visible, TOPMOST_PASS_THROUGH));
    for flag in [WS_EX_LAYERED, WS_EX_TRANSPARENT, WS_EX_TOPMOST] {
        assert!(!passive_style(
            visible | WS_DISABLED,
            TOPMOST_PASS_THROUGH & !flag
        ));
    }
    assert!(!passive_style(0, PASS_THROUGH));
    // Disabled topmost click-through overlay (NVIDIA Overlay) is allowed,
    // while enabled topmost overlays lacking WS_EX_NOACTIVATE stay rejected.
    assert!(passive_style(0x9C00_0000, 0x0008_00A8));
    assert!(!passive_style(0x0400_0000, 0x0028_00A8));
    assert!(!passive_style(0x14CB_0000, 0x000C_0138));
    // Interactive topmost overlay lacking WS_EX_TRANSPARENT MUST be rejected:
    assert!(!passive_style(
        visible,
        WS_EX_TOPMOST | WS_EX_LAYERED | WS_EX_NOACTIVATE
    ));
    assert!(!passive_style(visible, 0x0004_0118));
    assert!(recipient_is_bound_window(
        5,
        7,
        Some(9),
        Some(5),
        Some(7),
        true
    ));
    for (hit, pid, root, child) in [
        (None, Some(5), Some(7), true),
        (Some(9), Some(6), Some(7), true),
        (Some(9), Some(5), Some(11), true),
        (Some(9), Some(5), Some(7), false),
    ] {
        assert!(!recipient_is_bound_window(5, 7, hit, pid, root, child));
    }
}
