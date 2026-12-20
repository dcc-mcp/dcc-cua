//! Continuous event-driven frame arrival signal and `AcquireNextFrame`-style
//! waiting loop for WGC capture sessions.
//!
//! Coalesces high-frequency `FrameArrived` bursts into a monotonic generation
//! counter + latest callback QPC without channel backpressure, while allowing
//! external callers (demand refresh, cancellation) to wake a sleeping capture
//! owner immediately via `FrameWakeHandle`.

use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use super::{ArrivalBackoff, Wake, WgcCaptureError, frame_timeout, invalid_target};

#[derive(Debug, Default)]
struct FrameSignalInner {
    frame_generation: AtomicU64,
    wake_generation: AtomicU64,
    latest_callback_qpc: AtomicI64,
    closed: AtomicBool,
    lock: Mutex<()>,
    condvar: Condvar,
}

/// Thread-safe wakeup handle shared between the WGC `FrameArrived` callback,
/// demand-refresh callers, and the capture owner.
#[derive(Clone, Debug)]
pub struct FrameWakeHandle {
    inner: Arc<FrameSignalInner>,
}

impl FrameWakeHandle {
    /// Record a new WGC `FrameArrived` notification and wake the capture owner.
    pub fn notify_frame(&self, callback_qpc_100ns: Option<i64>) {
        if let Some(qpc) = callback_qpc_100ns {
            self.inner
                .latest_callback_qpc
                .fetch_max(qpc, Ordering::Relaxed);
        }
        self.inner.frame_generation.fetch_add(1, Ordering::Release);
        let _guard = self
            .inner
            .lock
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        self.inner.condvar.notify_one();
    }

    /// Interrupt an idle wait immediately (e.g., demand refresh or cancellation)
    /// without forging a compositor arrival timestamp.
    pub fn notify_wake(&self) {
        self.inner.wake_generation.fetch_add(1, Ordering::Release);
        let _guard = self
            .inner
            .lock
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        self.inner.condvar.notify_one();
    }

    /// Mark the underlying capture subscription closed and wake any waiter.
    pub fn close(&self) {
        self.inner.closed.store(true, Ordering::Release);
        let _guard = self
            .inner
            .lock
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        self.inner.condvar.notify_all();
    }

    /// Return the latest observed callback QPC (100ns), if any.
    #[must_use]
    pub fn latest_callback_qpc(&self) -> Option<i64> {
        let value = self.inner.latest_callback_qpc.load(Ordering::Relaxed);
        (value > 0).then_some(value)
    }
}

/// Owner-side continuous wait handle paired with `FrameWakeHandle`.
#[derive(Debug)]
pub(super) struct FrameSignal {
    inner: Arc<FrameSignalInner>,
    observed_frame_gen: u64,
    observed_wake_gen: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum SignalWait {
    FrameArrived(Option<i64>),
    ControlWake,
    TimedOut,
    Closed,
}

impl FrameSignal {
    pub(super) fn new() -> (FrameWakeHandle, Self) {
        let inner = Arc::new(FrameSignalInner::default());
        let handle = FrameWakeHandle {
            inner: Arc::clone(&inner),
        };
        let signal = Self {
            inner,
            observed_frame_gen: 0,
            observed_wake_gen: 0,
        };
        (handle, signal)
    }

    pub(super) fn wake_handle(&self) -> FrameWakeHandle {
        FrameWakeHandle {
            inner: Arc::clone(&self.inner),
        }
    }

    pub(super) fn latest_callback_qpc(&self) -> Option<i64> {
        let value = self.inner.latest_callback_qpc.load(Ordering::Relaxed);
        (value > 0).then_some(value)
    }

    /// Wait up to `timeout` for either a new `FrameArrived` pulse, an explicit
    /// control wake, or subscription closure.
    pub(super) fn wait_timeout(&mut self, timeout: Duration) -> SignalWait {
        if let Some(ready) = self.poll_ready() {
            return ready;
        }
        let guard = self
            .inner
            .lock
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let (guard, _) = self
            .inner
            .condvar
            .wait_timeout_while(guard, timeout, |_| {
                !self.inner.closed.load(Ordering::Acquire)
                    && self.inner.frame_generation.load(Ordering::Acquire)
                        == self.observed_frame_gen
                    && self.inner.wake_generation.load(Ordering::Acquire) == self.observed_wake_gen
            })
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        drop(guard);
        self.poll_ready().unwrap_or(SignalWait::TimedOut)
    }

    fn poll_ready(&mut self) -> Option<SignalWait> {
        let frame_gen = self.inner.frame_generation.load(Ordering::Acquire);
        if frame_gen != self.observed_frame_gen {
            self.observed_frame_gen = frame_gen;
            self.observed_wake_gen = self.inner.wake_generation.load(Ordering::Acquire);
            return Some(SignalWait::FrameArrived(self.latest_callback_qpc()));
        }
        let wake_gen = self.inner.wake_generation.load(Ordering::Acquire);
        if wake_gen != self.observed_wake_gen {
            self.observed_wake_gen = wake_gen;
            return Some(SignalWait::ControlWake);
        }
        if self.inner.closed.load(Ordering::Acquire) {
            return Some(SignalWait::Closed);
        }
        None
    }
}

/// Continuous `AcquireNextFrame`-style wait loop combining `FrameSignal` wakeups,
/// `ArrivalBackoff` missed-callback probing, and cooperative yield checks.
pub(super) fn acquire_next_frame<T>(
    signal: &mut FrameSignal,
    timeout: Duration,
    mut try_acquire: impl FnMut(Wake) -> Option<T>,
    mut yield_requested: impl FnMut() -> bool,
) -> Result<Option<T>, WgcCaptureError> {
    let started = Instant::now();
    let mut wake = Wake::Initial;
    let mut backoff = ArrivalBackoff::default();
    loop {
        if yield_requested() {
            return Ok(None);
        }
        if let Some(frame) = try_acquire(wake) {
            return Ok(Some(frame));
        }
        let remaining = timeout.saturating_sub(started.elapsed());
        if remaining.is_zero() {
            return Err(frame_timeout(timeout));
        }
        wake = match signal.wait_timeout(remaining.min(backoff.interval())) {
            SignalWait::FrameArrived(qpc) => Wake::Notified(qpc),
            SignalWait::ControlWake => Wake::Control,
            SignalWait::TimedOut if backoff.on_timeout() => Wake::Probe,
            SignalWait::TimedOut => Wake::Control,
            SignalWait::Closed => {
                return Err(invalid_target("WGC frame arrival subscription closed"));
            }
        };
    }
}

#[cfg(test)]
mod tests;
