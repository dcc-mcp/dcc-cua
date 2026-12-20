use super::*;
use crate::visible_capture::{ExactWindowPixelInstanceEvidence, proof_error};
use rstest::rstest;

const BOUNDS: [i32; 4] = [-300, 90, 8, 6];
const TARGET: u64 = 77;

fn evidence() -> ExactWindowPixelEvidence {
    ExactWindowPixelEvidence {
        process_id: 42,
        window_handle: TARGET,
        visible_bounds: BOUNDS,
        bounds: [-301, 89, 10, 8],
        dpi: 192,
        visible: true,
        minimized: false,
        unobscured: false,
        visibility_failure: Some(
            *proof_error(VisibleWindowCaptureReason::RootOverlap, "overlap").diagnostic,
        ),
        instance: ExactWindowPixelInstanceEvidence {
            process_creation_time_100ns: 123,
            window_thread_id: 12,
            window_class_hash: 34,
            owner_window_handle: 0,
        },
    }
}

#[rstest]
fn only_transparent_roots_reduce_the_mask_on_an_exact_physical_frame() {
    let target = evidence();
    let panel = [-297, 92, 1, 2];
    let roots = [
        (10, BOUNDS, true),
        (11, panel, true),
        (12, [-304, 91, 6, 2], true),
        (13, BOUNDS, true),
        (14, BOUNDS, false),
        (TARGET, BOUNDS, true),
        (15, BOUNDS, true),
    ];
    let proof = || {
        WgcOverlayMask::from_roots(&target, &roots, |id| match id {
            10 | 13 => Some((6, 9)),
            11 | 12 => None,
            _ => panic!("irrelevant root"),
        })
        .unwrap()
    };
    for source in [BOUNDS, target.bounds] {
        let mut pixels = vec![127; (source[2] * source[3] * 4) as usize];
        let masks = proof().apply(Some(proof()), source, &mut pixels).unwrap();
        assert!(masks.contains(&panel));
        assert!(masks.contains(&[-300, 91, 2, 2]));
        for (i, pixel) in pixels.as_chunks::<4>().0.iter().enumerate() {
            let x = source[0] + i as i32 % source[2];
            let y = source[1] + i as i32 / source[2];
            let masked = !(-300..-292).contains(&x)
                || !(90..96).contains(&y)
                || (x == -297 && (92..94).contains(&y))
                || (x < -298 && (91..93).contains(&y));
            assert_eq!(*pixel, if masked { [0, 0, 0, 255] } else { [127; 4] });
        }
    }
    // The same roots must still hide all desktop pixels.
    assert!(
        root_occlusion_regions(TARGET, BOUNDS, &roots)
            .unwrap()
            .contains(&BOUNDS)
    );
}

#[rstest]
fn incomplete_or_unproven_stacks_never_request_a_new_source() {
    let top = (10, BOUNDS, true);
    for roots in [
        vec![top],
        vec![top, (TARGET, BOUNDS, false)],
        vec![top, (TARGET, [-301, 90, 8, 6], true)],
        vec![(10, [-292, 90, 1, 1], true), (TARGET, BOUNDS, true)],
    ] {
        assert!(WgcOverlayMask::from_roots(&evidence(), &roots, |_| Some((6, 9))).is_none());
    }
    let roots = [top, (TARGET, BOUNDS, true)];
    assert!(WgcOverlayMask::from_roots(&evidence(), &roots, |_| None).is_none());
}

#[rstest]
fn transparent_frame_requires_unchanged_identity_dpi_coverage_and_owner() {
    let roots = [(10, BOUNDS, true), (TARGET, BOUNDS, true)];
    let proof = || WgcOverlayMask::from_roots(&evidence(), &roots, |_| Some((6, 9))).unwrap();
    let mut pixels = vec![127; 8 * 6 * 4];
    assert!(
        proof()
            .apply(Some(proof()), BOUNDS, &mut pixels)
            .unwrap()
            .is_empty()
    );
    assert!(proof().apply(None, BOUNDS, &mut pixels).is_err());
    for change in 0..6 {
        let mut after = proof();
        match change {
            0 => after.target.dpi = 144,
            1 => after.target.instance.window_thread_id += 1,
            2 => after.covers[0].handle += 1,
            3 => after.covers[0].bounds[0] += 1,
            4 => after.covers[0].passive_owner = None,
            _ => after.covers[0].passive_owner = Some((6, 10)),
        }
        assert!(proof().apply(Some(after), BOUNDS, &mut pixels).is_err());
    }
    assert!(
        proof()
            .apply(Some(proof()), [-299, 90, 8, 6], &mut pixels)
            .is_err()
    );
}

#[rstest]
fn identical_bounds_do_not_hide_a_second_opaque_root() {
    let roots = [
        (10, BOUNDS, true),
        (11, BOUNDS, true),
        (TARGET, BOUNDS, true),
    ];
    let proof = || {
        WgcOverlayMask::from_roots(&evidence(), &roots, |id| (id == 10).then_some((6, 9))).unwrap()
    };
    let mut pixels = vec![127; 8 * 6 * 4];
    assert!(proof().apply(Some(proof()), BOUNDS, &mut pixels).is_err());
    assert!(
        pixels
            .as_chunks::<4>()
            .0
            .iter()
            .all(|pixel| pixel == &[0, 0, 0, 255])
    );
}
