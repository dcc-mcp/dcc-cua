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
        resolve_point(142, 284, CoordinateSpace::Screen, bounds).unwrap(),
        (142, 284)
    );
    // Out-of-bounds and overflow inputs must fail closed.
    assert!(resolve_point(-1, 10, CoordinateSpace::Window, bounds).is_err());
    assert!(resolve_point(1000, 10, CoordinateSpace::Window, bounds).is_err());
    assert!(resolve_point(i32::MAX, 10, CoordinateSpace::Window, bounds).is_err());
    assert!(resolve_point(42, 84, CoordinateSpace::Screen, bounds).is_err());
    assert!(resolve_point(1000, 500, CoordinateSpace::Normalized1000, bounds).is_err());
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
