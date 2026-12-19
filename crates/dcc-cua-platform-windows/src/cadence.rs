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

pub(crate) fn scoped_priority<T>(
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

