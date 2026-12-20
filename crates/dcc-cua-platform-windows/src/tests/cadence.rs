#[cfg(windows)]
use rstest::rstest;

#[cfg(windows)]
#[rstest]
fn worker_priority_restores_on_success_denial_and_unwind() {
    use crate::cadence::scoped_priority;
    use std::cell::RefCell;
    for level in [-1, 0, 1, 2, i32::MAX] {
        for allowed in [false, true] {
            let calls = RefCell::new(Vec::new());
            let answer = scoped_priority(
                || level,
                |p| {
                    calls.borrow_mut().push(p);
                    allowed
                },
                || 42,
            );
            assert_eq!(answer, 42);
            let expected: &[i32] = match (level, allowed) {
                (0, true) => &[1, 0],
                (0, false) => &[1],
                _ => &[],
            };
            assert_eq!(calls.into_inner(), expected);
        }
    }
    let calls = RefCell::new(Vec::new());
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        scoped_priority(
            || 0,
            |p| {
                calls.borrow_mut().push(p);
                true
            },
            || panic!("worker failed"),
        );
    }));
    assert!(result.is_err());
    assert_eq!(calls.into_inner(), [1, 0]);
}

#[cfg(windows)]
#[rstest]
fn high_res_timer_sleeps_accurately_and_handles_zero() {
    use crate::cadence::HighResTimer;
    use std::time::Duration;
    let timer = HighResTimer::new();
    timer.sleep_ms(0);
    let started = std::time::Instant::now();
    timer.sleep_ms(4);
    let elapsed = started.elapsed();
    assert!(elapsed >= Duration::from_millis(3));
    assert!(elapsed < Duration::from_millis(60));
}
