use super::*;

#[test]
fn manual_region_never_authorizes_a_full_frame_or_reserved_chrome() {
    let client = bounds([-1600, 20, 1200, 840]);
    let safe = inset(client, 144).unwrap();
    let layout = Layout {
        client,
        safe_bounds: safe,
        candidate_bounds: None,
    };
    assert!(layout.allows(bounds([-1100, 275, 400, 250])));
    for b in [
        client,
        safe,
        bounds([-1590, 270, 200, 150]),
        bounds([-1100, 32, 400, 60]),
        bounds([-1100, 220, 500, 780]),
        bounds([i32::MAX, 250, 100, 100]),
        bounds([-1100, 270, 1, 10]),
    ] {
        assert!(!layout.allows(b));
    }
    let narrower = Layout {
        candidate_bounds: Some(bounds([-1010, 280, 230, 200])),
        ..layout
    };
    assert!(!narrower.allows(bounds([-1100, 275, 400, 250])));
    assert!(narrower.allows(bounds([-996, 290, 180, 160])));
    assert!(inset(client, 0).is_none());
    assert!(inset(bounds([0, 0, 200, 180]), 96).is_none());
}

#[test]
fn region_projection_requires_local_containment_and_exact_uniqueness() {
    let selection = bounds([-950, 300, 420, 290]);
    assert_eq!(
        project(selection, Ok(Some([42, 38, 100, 20]))),
        Outcome::Hint(bounds([-908, 338, 100, 20]))
    );
    for b in [
        [-1, 1, 90, 23],
        [1, 0, 0, 12],
        [409, 1, 88, 23],
        [1, 290, 88, 17],
        [i32::MAX, 0, 100, 50],
    ] {
        assert_eq!(project(selection, Ok(Some(b))), Outcome::Refused);
    }
    assert_eq!(
        project(selection, Err(RecognitionError::Ambiguous)),
        Outcome::Ambiguous
    );
    assert_eq!(
        project(selection, Err(RecognitionError::Invalid)),
        Outcome::Refused
    );
    assert_eq!(project(selection, Ok(None)), Outcome::Missing);
}
