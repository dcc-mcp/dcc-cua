use super::*;
use rstest::rstest;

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
