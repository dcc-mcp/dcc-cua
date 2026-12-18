use super::*;

#[test]
fn guide_reads_geometry_only_for_one_match() {
    for (n, expected) in [
        (0, Match::Missing),
        (2, Match::Ambiguous),
        (-1, Match::Unavailable),
    ] {
        assert_eq!(
            classify(n, [0, 0, 50, 50], || panic!("not unique")),
            expected
        );
    }
    let rect = RECT {
        left: -90,
        top: 5,
        right: -60,
        bottom: 10,
    };
    assert_eq!(
        classify(1, [-100, 0, 50, 50], || Some(rect)),
        Match::Unique([-90, 5, 30, 5])
    );
    for window in [
        [-100, 0, 20, 50],
        [-80, 0, 50, 50],
        [-100, 8, 50, 50],
        [-100, 0, 50, 8],
        [1, 1, i32::MAX, 50],
    ] {
        assert_eq!(classify(1, window, || Some(rect)), Match::Unavailable);
    }
    for invalid in [
        None,
        Some(RECT::default()),
        Some(RECT { right: -91, ..rect }),
    ] {
        assert_eq!(
            classify(1, [-100, 0, 50, 50], || invalid),
            Match::Unavailable
        );
    }
}
