use super::*;
use rstest::rstest;

#[rstest]
#[case::diagonal(vec![(50, 50), (100, 100), (150, 150)], [48, 134, 20, 25])]
#[case::right_angle(vec![(50, 50), (50, 150), (150, 150)], [115, 55, 15, 20])]
#[case::negative_origin(vec![(-150, 50), (-50, 150)], [-142, 125, 30, 20])]
fn off_path_roots_do_not_block_sparse_drags(#[case] points: Vec<Point>, #[case] cover: Rect) {
    let crop = sample_bounds(&points, [-200, 0, 400, 200]).unwrap();
    assert!(rects_overlap(crop, cover));
    let samples = neighborhoods(&points, crop).unwrap();
    assert!(!touches_route(&samples, cover));
    for &(x, y) in &points {
        assert!(touches_route(&samples, [x, y, 1, 1]));
        assert!(touches_route(&samples, [x + RADIUS, y - RADIUS, 1, 1]));
        assert!(touches_route(&samples, [x - RADIUS, y + RADIUS, 1, 1]));
    }
    assert!(!touches_route(&samples, [crop[0] + crop[2], crop[1], 1, 1]));
    assert!(neighborhoods(&points, [crop[0], crop[1], crop[2] - 1, crop[3]]).is_none());
}

fn image(rect: Rect, alpha: u8) -> Vec<u8> {
    let [x, y, w, h] = rect;
    (y..y + h)
        .flat_map(|py| (x..x + w).flat_map(move |px| [px as u8, py as u8, 5, alpha]))
        .collect()
}

#[rstest]
#[case::click(vec![(-50,80)])]
#[case::drag(vec![(-94,48),(-58,53),(-52,90)])]
fn compares_every_point_without_using_desktop_alpha(#[case] points: Vec<Point>) {
    let rect = [-130, 20, 150, 100];
    let crop = sample_bounds(&points, rect).unwrap();
    let mut frame = image(rect, 255);
    let mut display = image(crop, 0);
    assert!(matches(&points, (&frame, rect), (&display, crop)));
    for &(x, y) in &points {
        let byte = (((y - crop[1]) * crop[2] + x - crop[0]) * 4) as usize;
        display[byte] ^= 1;
        assert!(!matches(&points, (&frame, rect), (&display, crop)));
        display[byte] ^= 1;
    }
    display[0] ^= 1;
    assert!(!matches(&points, (&frame, rect), (&display, crop)));
    display[0] ^= 1;
    assert!(!matches(
        &points,
        (&frame, rect),
        (&display[..display.len() - 1], crop)
    ));
    let (x, y) = points[0];
    frame[(((y - rect[1]) * rect[2] + x - rect[0]) * 4) as usize + 3] = 0;
    assert!(!matches(&points, (&frame, rect), (&display, crop)));
}

#[rstest]
fn unreadable_or_uniform_pixels_are_not_evidence() {
    let rect = [0, 0, 33, 33];
    let pixels = vec![255; 33 * 33 * 4];
    assert!(!matches(&[(16, 16)], (&pixels, rect), (&pixels, rect)));
    assert!(!matches(&[(16, 16)], (&[], rect), (&pixels, rect)));
    assert!(!matches(
        &[(16, 16)],
        (&pixels, rect),
        (&pixels, [1, 0, 33, 33])
    ));
}

#[rstest]
#[case::empty(vec![])]
#[case::outside(vec![(999,70)])]
#[case::edge(vec![(4,44)])]
#[case::min(vec![(i32::MIN,44)])]
#[case::max(vec![(i32::MAX,44)])]
#[case::long(vec![(22,44);202])]
fn rejects_incomplete_or_unbounded_neighborhoods(#[case] points: Vec<Point>) {
    assert!(sample_bounds(&points, [0, 0, 200, 100]).is_none());
    assert!(sample_bounds(&[(50, 50), (3100, 1700)], [0, 0, 3840, 2160]).is_none());
}
