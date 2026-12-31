use super::*;
use rstest::rstest;

#[rstest]
fn critically_damped_ease_matches_endpoints_and_is_monotone() {
    assert_eq!(critically_damped_ease(-0.1), 0.0);
    assert_eq!(critically_damped_ease(0.0), 0.0);
    assert_eq!(critically_damped_ease(1.0), 1.0);
    assert_eq!(critically_damped_ease(1.5), 1.0);

    let mut prev = 0.0;
    for i in 1..=100 {
        let v = critically_damped_ease(i as f64 / 100.0);
        assert!(v >= prev && v <= 1.0, "non-monotone at {i}: {v} < {prev}");
        prev = v;
    }
    // Fast start: at u = 0.3, already > 60% of the way.
    assert!(critically_damped_ease(0.3) > 0.60);
}

#[rstest]
fn flight_duration_scales_logarithmically_by_preset() {
    assert_eq!(flight_duration_ms(400.0, PointerPacing::Instant), 0);
    let fast = flight_duration_ms(400.0, PointerPacing::Fast);
    let bal = flight_duration_ms(400.0, PointerPacing::Balanced);
    let delib = flight_duration_ms(400.0, PointerPacing::Deliberate);
    assert!((20..=55).contains(&fast), "fast={fast}");
    assert!(bal > fast && bal <= 175, "bal={bal}");
    assert!(delib > bal && delib <= 340, "delib={delib}");
}

#[rstest]
fn approach_flight_reaches_exact_target() {
    let pts = sample_approach_flight((100, 100), (600, 350), PointerPacing::Balanced, 120);
    assert!(pts.len() >= 5);
    assert_eq!((pts.last().unwrap().x, pts.last().unwrap().y), (600, 350));
    // Timestamps strictly non-decreasing
    for w in pts.windows(2) {
        assert!(w[1].offset_ms >= w[0].offset_ms);
    }
}

#[rstest]
fn hermite_stroke_subdivides_smooth_arc_without_overshoot() {
    let ctrl = [(100, 300), (220, 360), (360, 350), (480, 280)];
    let pts = interpolate_stroke_hermite(&ctrl, 420, 120);
    assert!(pts.len() >= 25 && pts.len() <= 160, "len={}", pts.len());
    assert_eq!((pts.first().unwrap().x, pts.first().unwrap().y), (100, 300));
    assert_eq!((pts.last().unwrap().x, pts.last().unwrap().y), (480, 280));
    assert_eq!(pts.last().unwrap().offset_ms, 420);
    // No wild Y overshoot beyond generous curve envelope
    for p in &pts {
        assert!(p.y >= 240 && p.y <= 400, "unexpected overshoot: {p:?}");
    }
}

#[rstest]
#[case(60)]
#[case(120)]
#[case(250)]
fn hermite_stroke_handles_large_control_point_counts_without_panic(#[case] count: usize) {
    let ctrl: Vec<(i32, i32)> = (0..count)
        .map(|i| (100 + i as i32 * 3, 200 + ((i % 20) as i32) * 2))
        .collect();
    let pts = interpolate_stroke_hermite(&ctrl, 500, 120);
    assert!(pts.len() >= 2 && pts.len() <= 200, "len={}", pts.len());
    assert_eq!((pts.first().unwrap().x, pts.first().unwrap().y), ctrl[0]);
    assert_eq!(
        (pts.last().unwrap().x, pts.last().unwrap().y),
        *ctrl.last().unwrap()
    );
    assert_eq!(pts.last().unwrap().offset_ms, 500);
}

#[rstest]
fn hermite_stroke_preserves_interior_turn_within_budget() {
    let mut ctrl: Vec<(i32, i32)> = (0..61).map(|i| (i * 2, 20)).collect();
    ctrl[30] = (60, 100);
    let pts = interpolate_stroke_hermite(&ctrl, 500, 120);
    assert!(pts.iter().any(|p| p.x == 60 && p.y == 100));
}
