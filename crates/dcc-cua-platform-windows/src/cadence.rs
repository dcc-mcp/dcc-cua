//! Scope a small scheduling preference to a synchronous Windows worker.
//! Do not alter process priority, real-time scheduling or processor affinity.
use windows_sys::Win32::System::Threading::{
    GetCurrentThread, GetThreadPriority, SetThreadPriority, THREAD_PRIORITY_ABOVE_NORMAL,
    THREAD_PRIORITY_NORMAL,
};

// Synchronous on purpose: no await, migration or cross-thread handle lifetime.
// Never change an explicit application priority or a failed priority query.
pub fn with_capture_priority<T>(work: impl FnOnce() -> T) -> T {
    scoped_priority(
        || unsafe { GetThreadPriority(GetCurrentThread()) },
        |level| unsafe { SetThreadPriority(GetCurrentThread(), level) != 0 },
        work,
    )
}

fn scoped_priority<T>(
    read: impl FnOnce() -> i32,
    set: impl Fn(i32) -> bool,
    work: impl FnOnce() -> T,
) -> T {
    struct Restore<F: Fn(i32) -> bool>(F);
    impl<F: Fn(i32) -> bool> Drop for Restore<F> {
        fn drop(&mut self) {
            (self.0)(THREAD_PRIORITY_NORMAL);
        }
    }
    let _restore = (read() == THREAD_PRIORITY_NORMAL && set(THREAD_PRIORITY_ABOVE_NORMAL))
        .then(|| Restore(set));
    work()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    #[test]
    fn worker_priority_restores_on_success_denial_and_unwind() {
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
}
