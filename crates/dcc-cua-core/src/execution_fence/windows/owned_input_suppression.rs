//! A private request channel to one renderer. No HWNDs or peer enumeration
//! cross this boundary: only its window-owning thread changes presentation.
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::PostThreadMessageW;

use super::{FenceError, WM_SUPPRESSION_WAKE};

const ACK_TIMEOUT: Duration = Duration::from_secs(1);

#[derive(Default)]
struct Requests {
    stopped: bool,
    holders: usize,
    hidden: bool,
}

#[derive(Default)]
pub(super) struct RendererSuppression {
    requests: Mutex<Requests>,
    changed: Condvar,
    fence_thread_id: AtomicU32,
    pub(super) execution_frame: Mutex<Option<super::execution_frame::Exposure>>,
}

impl RendererSuppression {
    pub(super) fn bind_thread(&self, thread_id: u32) {
        self.fence_thread_id.store(thread_id, Ordering::Release);
    }

    pub(super) fn wake_fence_thread(&self) {
        let tid = self.fence_thread_id.load(Ordering::Acquire);
        if tid != 0 {
            let _ = unsafe { PostThreadMessageW(tid, WM_SUPPRESSION_WAKE, WPARAM(0), LPARAM(0)) };
        }
    }

    pub(super) fn acquire(self: &Arc<Self>, valid: impl Fn() -> bool) -> Result<Guard, FenceError> {
        self.acquire_until(valid, Instant::now() + ACK_TIMEOUT)
    }

    fn acquire_until(
        self: &Arc<Self>,
        valid: impl Fn() -> bool,
        deadline: Instant,
    ) -> Result<Guard, FenceError> {
        let mut requests = self.requests.lock().map_err(|_| unavailable())?;
        if requests.stopped || !valid() {
            return Err(unavailable());
        }
        requests.holders = requests.holders.checked_add(1).ok_or_else(unavailable)?;
        self.wake_fence_thread();
        let guard = Guard(Arc::clone(self));
        loop {
            if requests.stopped || !valid() {
                drop(requests);
                return Err(unavailable());
            }
            if requests.hidden {
                return Ok(guard);
            }
            if Instant::now() >= deadline {
                drop(requests);
                return Err(FenceError::Backend(
                    "owned execution fence input suppression was not acknowledged".into(),
                ));
            }
            // Recheck the owning session/interrupt even when a presenter stops
            // without acknowledging. The renderer itself keeps servicing Win32.
            let remaining = deadline.saturating_duration_since(Instant::now());
            requests = self
                .changed
                .wait_timeout(requests, remaining.min(Duration::from_millis(10)))
                .map_err(|_| unavailable())?
                .0;
        }
    }

    /// Called only by the exact owner thread with its locally owned windows.
    /// Keep normal presentation disabled for as long as any worker owns a lease.
    pub(super) fn hide_if_requested(
        &self,
        hide_and_confirm: impl FnOnce() -> bool,
    ) -> Result<bool, FenceError> {
        let mut requests = self.requests.lock().map_err(|_| unavailable())?;
        if requests.stopped {
            return Err(unavailable());
        }
        if requests.holders == 0 {
            return Ok(false);
        }
        if !hide_and_confirm() {
            return Err(FenceError::Backend(
                "the owned execution fence surfaces could not be physically hidden".into(),
            ));
        }
        requests.hidden = true;
        self.changed.notify_all();
        Ok(true)
    }

    pub(super) fn stop(&self) {
        self.fence_thread_id.store(0, Ordering::Release);
        if let Ok(mut frame) = self.execution_frame.lock() {
            *frame = None;
        }
        if let Ok(mut requests) = self.requests.lock() {
            requests.stopped = true;
            requests.hidden = false;
        }
        self.changed.notify_all();
    }
}

fn unavailable() -> FenceError {
    FenceError::Backend("the owning execution fence renderer is unavailable for input".into())
}

/// Releasing a lease never calls ShowWindow. A live owner may present its own
/// surfaces on its next frame; a stopped owner destroys them and cannot revive.
pub(crate) struct Guard(Arc<RendererSuppression>);

impl Drop for Guard {
    fn drop(&mut self) {
        if let Ok(mut requests) = self.0.requests.lock() {
            requests.holders -= 1;
            if requests.holders == 0 {
                requests.hidden = false;
            }
        }
        self.0.changed.notify_all();
    }
}

#[cfg(test)]
mod tests;
