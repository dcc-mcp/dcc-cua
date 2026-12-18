use super::*;
use std::path::Path;

#[test]
fn workbench_auto_old_target_classifier_never_accepts_outer_shell() {
    let visible = [8, 0, 1264, 792];
    let outer = RECT {
        left: 0,
        top: 0,
        right: 1280,
        bottom: 800,
    };
    // Even a stable, native outer frame must remain ineligible as a target.
    assert_eq!(classify(1, visible, || Some(outer)), Match::Unavailable);
    assert_eq!(
        classify(1, visible, || Some(RECT {
            left: 7,
            top: 0,
            right: 86,
            bottom: 24
        })),
        Match::Unavailable
    );
}

const VIEW: [i32; 4] = [-1200, 90, 1000, 720];
const PANEL: [i32; 4] = [-1120, 186, 760, 520];

#[test]
fn workbench_auto_rejects_partial_grids_and_ambiguous_cards() {
    let row = [
        [-1080, 201, 140, 90],
        [-920, 201, 140, 90],
        [-1080, 305, 140, 90],
    ];
    assert_eq!(
        verify_grid(VIEW, PANEL, &row, 144),
        Ok([-1080, 201, 300, 194])
    );
    assert_eq!(
        verify_grid(VIEW, PANEL, &[row[0], row[0]], 96),
        Err(Reason::Ambiguous)
    );
    for other in [
        [-1220, 201, 140, 90],
        [-920, 201, 12, 90],
        [-920, 201, 140, 12],
        [-1080, 305, 140, 90],
        [-350, 201, 140, 90],
    ] {
        assert!(verify_grid(VIEW, PANEL, &[row[0], other], 96).is_err());
    }
    assert!(verify_grid(VIEW, PANEL, &row[..1], 96).is_err());
    assert!(verify_grid(VIEW, PANEL, &[row[0]; 49], 96).is_err());
}

#[test]
fn workbench_auto_cue_must_be_adjacent_inside_and_clear() {
    let target = [-1080, 201, 140, 90];
    assert!(host::cue_geometry(VIEW, target, [-926, 185, 288, 152], 96));
    for cue in [
        [-1000, 201, 288, 152],
        [-940, 90, 10, 12],
        [-400, 92, 288, 152],
        [-940, 517, 288, 152],
    ] {
        assert!(!host::cue_geometry(VIEW, target, cue, 96));
    }
}

#[test]
fn workbench_auto_outline_and_button_stay_outside_but_an_overlapping_tooltip_blocks() {
    use crate::{occlusion::intersection, visible_capture::root_occlusion_regions};
    let frame = [8, 0, 1264, 792];
    let area = [270, 196, 948, 520];
    let button = [534, 129, 420, 56];
    assert!(host::cue_geometry(frame, area, button, 96));
    let mut roots = vec![
        (10, button, true),
        (11, [267, 193, 954, 3], true),
        (12, [267, 716, 954, 3], true),
        (13, [267, 196, 3, 520], true),
        (14, [1218, 196, 3, 520], true),
        (1, frame, true),
    ];
    let clear = |roots: &[_]| {
        root_occlusion_regions(1, frame, roots)
            .unwrap()
            .iter()
            .all(|r| intersection(*r, area).is_none())
    };
    assert!(clear(&roots));
    roots.insert(0, (15, [320, 160, 80, 36], true));
    assert!(clear(&roots));
    roots[0].1[3] += 1;
    assert!(!clear(&roots));
}

#[test]
fn workbench_auto_child_path_requires_exact_install_version() {
    use trust::{Kind, relative_kind};
    let root = Path::new("fixture/WXWork");
    for (name, kind) in [
        ("compatible_web", Kind::Compatible),
        ("updated_web", Kind::Updated),
    ] {
        let image = root.join("5.0.16.6019").join(name).join("WXWorkWeb.exe");
        assert_eq!(relative_kind(root, "5.0.16.6019", &image), Some(kind));
        assert_eq!(relative_kind(root, "other", &image), None);
        assert_eq!(
            relative_kind(Path::new("other"), "5.0.16.6019", &image),
            None
        );
    }
    assert_eq!(
        relative_kind(root, "5.0.16.6019", &root.join("WXWorkWeb.exe")),
        None
    );
}

#[test]
fn workbench_auto_probe_has_only_fixed_boolean_metadata() {
    let value = serde_json::to_value(Probe::default()).unwrap();
    assert!(value.as_object().unwrap().values().all(|v| v.is_boolean()));
    for key in [
        "target_ref",
        "bounds",
        "text",
        "hwnd",
        "pid",
        "image",
        "region_ref",
    ] {
        assert!(value.get(key).is_none());
    }
}

#[test]
fn workbench_auto_child_evidence_cannot_be_spliced() {
    let mut p = Probe::default();
    p.record_child(&Probe {
        foreign_creation_verified: true,
        foreign_flutter: true,
        ..Probe::default()
    });
    p.record_child(&Probe {
        foreign_creation_verified: true,
        foreign_wxworkweb: true,
        foreign_install_verified: true,
        ..Probe::default()
    });
    assert!(
        p.foreign_wxworkweb
            && p.foreign_install_verified
            && !p.foreign_flutter
            && !p.foreign_signature_verified
    );
    p.record_child(&Probe {
        foreign_creation_verified: true,
        foreign_flutter: true,
        ..Probe::default()
    });
    assert!(!p.foreign_flutter);
}

#[test]
fn workbench_auto_probe_distinguishes_hidden_hosts_from_untrusted_images() {
    let mut p = Probe {
        has_other_process_child: true,
        uia_available: true,
        ..Probe::default()
    };
    assert_eq!(p.failure(), Reason::NoVisibleForeign);
    p.visible_foreign = true;
    assert_eq!(p.failure(), Reason::ForeignOutsideArea);
    p.foreign_intersects = true;
    assert_eq!(p.failure(), Reason::ForeignTooSmall);
    p.foreign_sized = true;
    assert_eq!(p.failure(), Reason::ForeignHierarchy);
    p.foreign_parent_is_root_process = true;
    assert_eq!(p.failure(), Reason::ForeignIdentity);
    p.foreign_creation_verified = true;
    assert_eq!(p.failure(), Reason::ForeignImage);
    p.foreign_wxworkweb = true;
    assert_eq!(p.failure(), Reason::ForeignPath);
    p.foreign_install_verified = true;
    assert_eq!(p.failure(), Reason::ForeignSignature);
    p.foreign_signature_verified = true;
    assert_eq!(p.failure(), Reason::ForeignParentChain);
    p.foreign_parent_chain_verified = true;
    assert_eq!(p.failure(), Reason::ForeignLineage);
    p.foreign_lineage_verified = true;
    assert_eq!(p.failure(), Reason::CrossProcessUnverified);
    p.updated_web = true;
    assert_eq!(p.failure(), Reason::WorkbenchUnverified);
}
