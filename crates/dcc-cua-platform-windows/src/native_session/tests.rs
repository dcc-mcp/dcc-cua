use super::*;
use rstest::rstest;

#[rstest]
fn resolve_point_handles_all_coordinate_spaces() {
    let bounds = [100, 200, 1000, 500];
    assert_eq!(
        resolve_point(50, 25, CoordinateSpace::Window, bounds).unwrap(),
        (150, 225)
    );
    assert_eq!(
        resolve_point(500, 500, CoordinateSpace::Normalized1000, bounds).unwrap(),
        (600, 450)
    );
    assert_eq!(
        resolve_point(42, 84, CoordinateSpace::Screen, bounds).unwrap(),
        (42, 84)
    );
}

#[rstest]
fn list_visible_windows_returns_fast_without_panicking() {
    let started = Instant::now();
    let wins = list_visible_windows(None, None);
    assert!(started.elapsed() < Duration::from_secs(2));
    // On a live desktop there are usually windows; at minimum bounds must be valid.
    for w in wins {
        assert_ne!(w.pid, 0);
        assert_ne!(w.window_id, 0);
    }
}
