//! Process-local cooperative interruption shared by Host runtime components.
//!
//! The generation counter is deliberately independent from any UI indicator:
//! producers and consumers can participate without depending on presentation.

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

static INTERRUPT_GENERATION: AtomicU64 = AtomicU64::new(0);
static INTERRUPT_LISTENERS: Mutex<Vec<fn()>> = Mutex::new(Vec::new());

static SOFT_PAUSE_ACTIVE: AtomicBool = AtomicBool::new(false);
static SOFT_PAUSE_GENERATION: AtomicU64 = AtomicU64::new(0);

/// Broadcast a cooperative stop to every control session in this Host process.
///
/// Advances the global generation counter before notifying registered listeners
/// without holding the listener lock, preventing deadlocks and missed wakeups.
pub fn broadcast_interrupt() -> u64 {
    let generation = INTERRUPT_GENERATION
        .fetch_add(1, Ordering::AcqRel)
        .wrapping_add(1);
    let listeners = {
        let guard = INTERRUPT_LISTENERS
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard.clone()
    };
    for listener in listeners {
        listener();
    }
    generation
}

/// Register a lock-free wakeup callback invoked after `broadcast_interrupt()`.
///
/// Duplicate registrations of the same function pointer are ignored. Listeners
/// must be non-blocking (for example, `tokio::sync::Notify::notify_waiters`).
pub fn register_interrupt_listener(listener: fn()) {
    let mut guard = INTERRUPT_LISTENERS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let addr = listener as usize;
    if !guard.iter().any(|existing| (*existing as usize) == addr) {
        guard.push(listener);
    }
}

/// Return the current Host-process stop generation.
#[must_use]
pub fn interrupt_generation() -> u64 {
    INTERRUPT_GENERATION.load(Ordering::Acquire)
}

/// Return whether a session has observed a newer cooperative stop generation.
#[must_use]
pub const fn interrupt_generation_changed(started: u64, current: u64) -> bool {
    started != current
}

/// Soft-pause / user-yield signal, kept strictly separate from hard-stop
/// `broadcast_interrupt()` so callers can pause between actions without
/// tearing down an active control session.
pub fn set_soft_pause(paused: bool) -> u64 {
    let previous = SOFT_PAUSE_ACTIVE.swap(paused, Ordering::AcqRel);
    if previous != paused {
        SOFT_PAUSE_GENERATION
            .fetch_add(1, Ordering::AcqRel)
            .wrapping_add(1)
    } else {
        SOFT_PAUSE_GENERATION.load(Ordering::Acquire)
    }
}

/// Return whether cooperative soft-pause is currently requested.
#[must_use]
pub fn is_soft_paused() -> bool {
    SOFT_PAUSE_ACTIVE.load(Ordering::Acquire)
}

/// Return the monotonic soft-pause transition counter.
#[must_use]
pub fn soft_pause_generation() -> u64 {
    SOFT_PAUSE_GENERATION.load(Ordering::Acquire)
}

/// Orthogonal user-input channel used to select a quiet-period threshold.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QuietChannel {
    Pointer,
    Keyboard,
    Click,
}

/// Three orthogonal quiet-period durations (milliseconds) modeled after
/// Skydive's independent pointer / keyboard / click settle windows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct QuietPeriodConfig {
    pub pointer_quiet_period_ms: u64,
    pub keyboard_quiet_period_ms: u64,
    pub click_quiet_period_ms: u64,
}

impl QuietPeriodConfig {
    #[must_use]
    pub const fn new(
        pointer_quiet_period_ms: u64,
        keyboard_quiet_period_ms: u64,
        click_quiet_period_ms: u64,
    ) -> Self {
        Self {
            pointer_quiet_period_ms,
            keyboard_quiet_period_ms,
            click_quiet_period_ms,
        }
    }

    #[must_use]
    pub const fn for_channel(self, channel: QuietChannel) -> u64 {
        match channel {
            QuietChannel::Pointer => self.pointer_quiet_period_ms,
            QuietChannel::Keyboard => self.keyboard_quiet_period_ms,
            QuietChannel::Click => self.click_quiet_period_ms,
        }
    }

    /// Return whether `elapsed_ms` satisfies the quiet period for `channel`.
    #[must_use]
    pub const fn is_quiet(self, channel: QuietChannel, elapsed_ms: u64) -> bool {
        elapsed_ms >= self.for_channel(channel)
    }
}

impl Default for QuietPeriodConfig {
    fn default() -> Self {
        Self {
            pointer_quiet_period_ms: 120,
            keyboard_quiet_period_ms: 200,
            click_quiet_period_ms: 160,
        }
    }
}

#[cfg(test)]
mod tests;
