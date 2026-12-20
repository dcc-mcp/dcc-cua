//! Scope a small scheduling preference to a synchronous Windows worker, plus
//! a local high-resolution waitable timer for exact sub-15ms input pacing.
//! Do not alter process priority, global timer period, real-time scheduling,
//! or processor affinity.
use std::time::Duration;
use windows_sys::Win32::{
    Foundation::{CloseHandle, HANDLE},
    System::Threading::{
        CREATE_WAITABLE_TIMER_HIGH_RESOLUTION, CreateWaitableTimerExW, GetCurrentThread,
        GetThreadPriority, INFINITE, SetThreadPriority, SetWaitableTimer,
        THREAD_PRIORITY_ABOVE_NORMAL, THREAD_PRIORITY_NORMAL, WaitForSingleObject,
    },
};

const TIMER_MODIFY_STATE_AND_SYNCHRONIZE: u32 = 0x0010_0002;

/// Reusable per-transaction Windows high-resolution waitable timer.
/// Avoids default 15.6 ms `std::thread::sleep` quantization on Windows without
/// mutating global system power state via `timeBeginPeriod`.
pub(crate) struct HighResTimer {
    handle: HANDLE,
}

impl HighResTimer {
    pub(crate) fn new() -> Self {
        let handle = unsafe {
            CreateWaitableTimerExW(
                std::ptr::null(),
                std::ptr::null(),
                CREATE_WAITABLE_TIMER_HIGH_RESOLUTION,
                TIMER_MODIFY_STATE_AND_SYNCHRONIZE,
            )
        };
        Self { handle }
    }

    pub(crate) fn sleep_ms(&self, milliseconds: u64) {
        if milliseconds == 0 {
            return;
        }
        if !self.handle.is_null() {
            // Negative relative interval in 100-nanosecond ticks.
            let due_time = -(milliseconds.saturating_mul(10_000).min(i64::MAX as u64) as i64);
            let armed = unsafe {
                SetWaitableTimer(self.handle, &due_time, 0, None, std::ptr::null(), 0) != 0
            };
            if armed && unsafe { WaitForSingleObject(self.handle, INFINITE) } == 0 {
                return;
            }
        }
        std::thread::sleep(Duration::from_millis(milliseconds));
    }
}

impl Drop for HighResTimer {
    fn drop(&mut self) {
        if !self.handle.is_null() {
            unsafe {
                CloseHandle(self.handle);
            }
            self.handle = std::ptr::null_mut();
        }
    }
}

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
