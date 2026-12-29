use super::*;
use rstest::rstest;
use windows::Win32::Graphics::Gdi::SIMPLEREGION;

const TOOL: u32 = WS_EX_TOPMOST.0 | WS_EX_TOOLWINDOW.0;
const TARGET: u64 = 77;
const HELPER: u64 = 91;
const PIXEL: RECT = RECT {
    left: -1,
    top: 0,
    right: 0,
    bottom: 1,
};

#[rstest]
#[case("Qt51517QWindowToolSaveBits", TOOL, true)]
#[case("Qt6QWindowToolSaveBits", TOOL, true)]
#[case("OtherSaveBits", TOOL, false)]
#[case("OtherQt6QWindowToolSaveBits", TOOL, false)]
#[case("QtQWindowToolSaveBits", TOOL, false)]
#[case("Qt6xQWindowToolSaveBits", TOOL, false)]
#[case("Qt6QWindowToolSaveBitsExtra", TOOL, false)]
#[case("Qt6QWindowToolSaveBits", WS_EX_TOOLWINDOW.0, false)]
#[case("Qt6QWindowToolSaveBits", WS_EX_TOPMOST.0, false)]
fn requires_the_complete_qt_tool_signature(
    #[case] class: &str,
    #[case] style: u32,
    #[case] matches: bool,
) {
    assert_eq!(is_qt_tool(class, style), matches);
}

#[rstest]
fn a_tool_style_or_missing_region_does_not_prove_empty_pixels() {
    let no_layer = || panic!("ordinary tools have no layer evidence");
    assert_eq!(empty_surface(GDI_REGION_TYPE(0), TOOL, no_layer), None);
    assert_eq!(empty_surface(SIMPLEREGION, TOOL, no_layer), None);
    assert_eq!(
        empty_surface(NULLREGION, TOOL, no_layer),
        Some(EmptySurface::EmptyRegion)
    );
    let layered = |data| empty_surface(SIMPLEREGION, TOOL | WS_EX_LAYERED.0, || data);
    assert_eq!(
        layered(Some((LWA_ALPHA.0, 0, 0))),
        Some(EmptySurface::ZeroAlpha)
    );
    for unproven in [
        None,
        Some((0, 0, 0)),
        Some((1, 0, 0)),
        Some((LWA_ALPHA.0, 1, 0)),
        Some((LWA_ALPHA.0, 0, 0x11)),
    ] {
        assert_eq!(layered(unproven), None);
    }
}

fn sample() -> Sample {
    let target = ExactWindowPixelInstanceEvidence {
        process_creation_time_100ns: 7,
        window_thread_id: 8,
        window_class_hash: 9,
        owner_window_handle: 0,
    };
    Sample {
        target_pid: 42,
        target,
        root: RootGeometrySample {
            process_id: 42,
            instance: ExactWindowPixelInstanceEvidence {
                window_class_hash: 10,
                owner_window_handle: TARGET,
                ..target
            },
            visible: true,
            cloaked: 0,
            dwm_edges: rect_edges(PIXEL),
            win32_edges: rect_edges(PIXEL),
        },
        style: TOOL,
        surface: EmptySurface::EmptyRegion,
    }
}

#[rstest]
fn never_samples_the_target_or_other_geometry() {
    let no_read = || panic!("not a helper candidate");
    for (handle, target) in [(TARGET, TARGET), (0, TARGET), (HELPER, 0)] {
        assert!(!stable_empty(handle, target, PIXEL, no_read));
    }
    for (left, right, bottom) in [
        (0, 4, 2),
        (0, 2, 1),
        (0, 1, 0),
        (1, 0, 1),
        (i32::MIN, i32::MAX, 1),
    ] {
        let rect = RECT {
            left,
            right,
            bottom,
            ..PIXEL
        };
        assert!(!stable_empty(HELPER, TARGET, rect, no_read));
    }
}

#[rstest]
#[case("foreign")]
#[case("unknown_pid")]
#[case("creation")]
#[case("thread")]
#[case("unowned")]
#[case("other_owner")]
#[case("hidden")]
#[case("cloaked")]
#[case("dwm")]
#[case("win32")]
fn even_consistent_evidence_must_bind_to_the_exact_target(#[case] invalid: &str) {
    let mut value = sample();
    match invalid {
        "foreign" => value.root.process_id += 1,
        "unknown_pid" => {
            value.root.process_id = 0;
            value.target_pid = 0;
        }
        "creation" => value.root.instance.process_creation_time_100ns += 1,
        "thread" => value.root.instance.window_thread_id += 1,
        "unowned" => value.root.instance.owner_window_handle = 0,
        "other_owner" => value.root.instance.owner_window_handle += 1,
        "hidden" => value.root.visible = false,
        "cloaked" => value.root.cloaked = 1,
        "dwm" => value.root.dwm_edges = [0, 0, 1, 1],
        "win32" => value.root.win32_edges = [0, 0, 1, 1],
        _ => unreachable!(),
    }
    assert!(!stable_empty(HELPER, TARGET, PIXEL, || Some(value)));
}

#[rstest]
fn requires_two_matching_complete_samples() {
    let first = sample();
    let verify = |a, b| {
        let mut samples = [a, b].into_iter();
        stable_empty(HELPER, TARGET, PIXEL, || samples.next().unwrap())
    };
    assert!(verify(Some(first), Some(first)));
    assert!(!verify(None, Some(first)));
    assert!(!verify(Some(first), None));
    let mut changed = first;
    changed.target.window_class_hash += 1;
    assert!(!verify(Some(first), Some(changed)));
    changed = first;
    changed.root.instance.window_class_hash += 1;
    assert!(!verify(Some(first), Some(changed)));
    changed = first;
    changed.style |= WS_EX_LAYERED.0;
    changed.surface = EmptySurface::ZeroAlpha;
    assert!(!verify(Some(first), Some(changed)));
}

#[rstest]
fn excluding_the_verified_helper_preserves_a_real_one_pixel_blocker() {
    use super::super::{RootPurpose, VisibleWindowCaptureReason, root_z_order_proof};
    let bounds = [-60, -30, 100, 100];
    let target = (TARGET, bounds, true);
    let pixel = physical_root_bounds(PIXEL).unwrap();
    let measure = |handle, value| {
        RootPurpose::Coverage.measured_entry((handle, pixel, true), None, || {
            stable_empty(handle, TARGET, PIXEL, || Some(value))
        })
    };
    let helper = measure(HELPER, sample());
    assert!(root_z_order_proof(TARGET, bounds, &[helper, target]).is_ok());
    let mut other = sample();
    other.root.process_id += 1;
    let foreign = measure(92, other);
    for roots in [[helper, foreign, target], [foreign, helper, target]] {
        let error = root_z_order_proof(TARGET, bounds, &roots).unwrap_err();
        assert_eq!(
            error.diagnostic.reason,
            VisibleWindowCaptureReason::RootOverlap
        );
        assert_eq!(error.diagnostic.blocker_window_handle, Some(92));
        assert_eq!(error.diagnostic.blocker_bounds, Some(pixel));
    }
}

#[rstest]
fn popup_inventory_keeps_the_helper_without_using_it_as_pixel_coverage() {
    use super::super::{RootPurpose, occlusion_regions_with_helpers};
    let bounds = [-60, -30, 100, 100];
    let pixel = physical_root_bounds(PIXEL).unwrap();
    let entry = (HELPER, pixel, true);
    let helper = RootPurpose::Inventory.measured_entry(entry, None, || panic!("inventory only"));
    assert_eq!(helper, entry);
    let target = (TARGET, bounds, true);
    let regions = |roots: &[_]| {
        occlusion_regions_with_helpers(
            TARGET,
            bounds,
            [-60, -30, 101, 100],
            roots,
            &[HELPER],
            |_, _| true,
        )
        .unwrap()
    };
    assert!(regions(&[helper, target]).is_empty());
    assert_eq!(regions(&[helper, (92, pixel, true), target]), [pixel]);
    let outside = [40, 0, 1, 1];
    assert_eq!(regions(&[(HELPER, outside, true), target]), [outside]);
}

#[rstest]
fn one_pixel_popup_without_empty_surface_proof_covers_lower_roots() {
    use super::super::occlusion_regions_with_helpers;
    let bounds = [-60, -30, 100, 100];
    let capture = [-60, -30, 101, 100];
    for pixel in [physical_root_bounds(PIXEL).unwrap(), [40, 0, 1, 1]] {
        let roots = [
            (HELPER, pixel, true),
            (92, pixel, true),
            (TARGET, bounds, true),
        ];
        let regions = occlusion_regions_with_helpers(
            TARGET,
            bounds,
            capture,
            &roots,
            &[HELPER],
            |handle, rect| {
                assert_eq!((handle, rect), (HELPER, pixel));
                false
            },
        )
        .unwrap();
        assert!(regions.is_empty());
    }
}

#[rstest]
fn helper_visibility_change_discards_readback_without_extra_work_for_normal_windows() {
    use super::super::{VisibleWindowCapture, root_z_order_proof, verify_helper_exclusion};
    let bounds = [-60, -30, 100, 100];
    let capture = || VisibleWindowCapture {
        bounds,
        bgra: vec![0; 100 * 100 * 4],
        width: 100,
        height: 100,
        redacted_regions: vec![],
    };
    let pixel = physical_root_bounds(PIXEL).unwrap();
    assert!(verify_helper_exclusion(capture(), false, || panic!("unnecessary rescan")).is_ok());
    for changed in [pixel, [pixel[0], pixel[1], 2, 1]] {
        let result = verify_helper_exclusion(capture(), true, || {
            root_z_order_proof(
                TARGET,
                bounds,
                &[(HELPER, changed, true), (TARGET, bounds, true)],
            )
        });
        assert!(result.is_err());
    }
    assert!(verify_helper_exclusion(capture(), true, || Ok(())).is_ok());
}
