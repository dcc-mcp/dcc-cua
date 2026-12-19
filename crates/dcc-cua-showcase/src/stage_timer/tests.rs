use rstest::rstest;

use super::*;

#[rstest]
fn no_samples_are_unknown_and_overflow_is_not_clipped() {
    let mut timer = StageTimer::default();
    assert!(timer.report()["p50_upper_us"].is_null());
    for us in [0, 251, 1000000, 1500000] {
        timer.push(Duration::from_micros(us));
    }
    let report = timer.report();
    assert_eq!(report["p50_upper_us"], 500);
    assert!(report["p95_upper_us"].is_null());
    assert_eq!(report["max_us"], 1500000);
    assert_eq!(report["over_one_second"], 1);
}
