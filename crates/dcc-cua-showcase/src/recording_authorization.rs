//! Constructor-owned admission fence shared by capture, encoder and issuer.
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

// Capture and encoding may overlap. The mutex protects the admission
// decision only, never pixel conversion, H.264 encoding or disk I/O.
#[derive(Default)]
struct Gate {
    revoked: bool,
    in_flight: usize,
}

/// Serializes revocation with new frame admission. Finalizing an already
/// admitted frame/file remains cleanup and does not require a live lease.
pub struct RecordingAuthorization {
    gate: Mutex<Gate>,
    drained: Condvar,
    expires_at_unix_ms: u64,
    clock: Arc<dyn Fn() -> u64 + Send + Sync>,
    monotonic_deadline: Option<Instant>,
    parent: Option<Arc<RecordingAuthorization>>,
}

pub struct RecordingAdmission<'a> {
    authorization: &'a RecordingAuthorization,
    parent: Option<Box<RecordingAdmission<'a>>>,
}

/// An owned admission that can be dropped on a blocking worker thread without
/// tying the lease lifetime to an async runtime poll.
pub struct OwnedRecordingAdmission {
    authorization: Arc<RecordingAuthorization>,
    parent: Option<Box<OwnedRecordingAdmission>>,
}

impl Drop for RecordingAdmission<'_> {
    fn drop(&mut self) {
        release_admission(self.authorization);
    }
}

impl Drop for OwnedRecordingAdmission {
    fn drop(&mut self) {
        release_admission(&self.authorization);
    }
}

fn release_admission(authorization: &RecordingAuthorization) {
    let mut gate = authorization.gate.lock().unwrap_or_else(|e| e.into_inner());
    gate.revoked |= std::thread::panicking();
    gate.in_flight -= 1;
    if gate.in_flight == 0 && gate.revoked {
        authorization.drained.notify_all();
    }
}

impl RecordingAdmission<'_> {
    /// Recheck the entire lease chain after bounded native preparation.
    pub fn validate_current(&self) -> Result<(), &'static str> {
        if let Some(parent) = &self.parent {
            parent.validate_current()?;
        }
        self.authorization.check_gate().map(drop)
    }
}

impl OwnedRecordingAdmission {
    /// Recheck the entire lease chain after bounded native preparation.
    pub fn validate_current(&self) -> Result<(), &'static str> {
        if let Some(parent) = &self.parent {
            parent.validate_current()?;
        }
        self.authorization.check_gate().map(drop)
    }
}

impl RecordingAuthorization {
    /// A recorder can revoke its own stream without revoking the whole task.
    /// Admission always holds both fences, so task revocation still wins.
    pub fn recording_local(parent: Arc<Self>) -> Arc<Self> {
        Arc::new(Self {
            gate: Mutex::default(),
            drained: Condvar::new(),
            expires_at_unix_ms: parent.expires_at_unix_ms,
            clock: parent.clock.clone(),
            monotonic_deadline: parent.monotonic_deadline,
            parent: Some(parent),
        })
    }
    pub fn remaining_lifetime(&self) -> Duration {
        self.remaining_lifetime_at(Instant::now())
    }

    /// Read the lease once against a caller supplied monotonic instant. Native
    /// workers use this to derive a QPC deadline from the same observation that
    /// anchors the calibration; sampling `Instant::now()` separately could
    /// shorten or extend the lease at the conversion boundary.
    pub fn remaining_lifetime_at(&self, now: Instant) -> Duration {
        let wall = Duration::from_millis(self.expires_at_unix_ms.saturating_sub((self.clock)()));
        self.monotonic_deadline.map_or(wall, |deadline| {
            wall.min(deadline.saturating_duration_since(now))
        })
    }
    #[must_use]
    pub fn new(expires_at_unix_ms: u64) -> Self {
        let mut authorization = Self::with_clock(
            expires_at_unix_ms,
            Arc::new(|| {
                SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .map_or(u64::MAX, |elapsed| {
                        u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX)
                    })
            }),
        );
        authorization.monotonic_deadline = Instant::now().checked_add(Duration::from_millis(
            expires_at_unix_ms.saturating_sub((authorization.clock)()),
        ));
        authorization
    }

    /// Preserve an earlier constructor-owned deadline across later lease issuance.
    #[must_use]
    pub fn with_monotonic_deadline(expires_at_unix_ms: u64, deadline: Instant) -> Self {
        let mut authorization = Self::new(expires_at_unix_ms);
        authorization.monotonic_deadline = Some(
            authorization
                .monotonic_deadline
                .map_or(deadline, |existing| existing.min(deadline)),
        );
        authorization
    }

    pub(crate) fn with_clock(
        expires_at_unix_ms: u64,
        clock: Arc<dyn Fn() -> u64 + Send + Sync>,
    ) -> Self {
        Self {
            gate: Mutex::default(),
            drained: Condvar::new(),
            expires_at_unix_ms,
            clock,
            monotonic_deadline: None,
            parent: None,
        }
    }

    /// On return no later admission can pass this fence. In-flight work that
    /// acquired the fence first finishes before revocation returns.
    pub fn revoke(&self) {
        let mut gate = self.gate.lock().unwrap_or_else(|e| e.into_inner());
        gate.revoked = true;
        while gate.in_flight != 0 {
            gate = self.drained.wait(gate).unwrap_or_else(|e| e.into_inner());
        }
    }

    pub fn admit(&self) -> Result<RecordingAdmission<'_>, &'static str> {
        let parent = self
            .parent
            .as_ref()
            .map(|parent| parent.admit())
            .transpose()?;
        let mut gate = self.check_gate()?;
        gate.in_flight += 1;
        Ok(RecordingAdmission {
            authorization: self,
            parent: parent.map(Box::new),
        })
    }

    /// Admit work that releases its lease on a blocking thread independent of
    /// the async runtime that issued the authorization.
    pub fn admit_owned(self: &Arc<Self>) -> Result<OwnedRecordingAdmission, &'static str> {
        let parent = self
            .parent
            .as_ref()
            .map(|parent| parent.admit_owned())
            .transpose()?;
        let mut gate = self.check_gate()?;
        gate.in_flight += 1;
        Ok(OwnedRecordingAdmission {
            authorization: Arc::clone(self),
            parent: parent.map(Box::new),
        })
    }

    fn check_gate(&self) -> Result<std::sync::MutexGuard<'_, Gate>, &'static str> {
        let mut gate = self
            .gate
            .lock()
            .map_err(|_| "recording authorization poisoned")?;
        if gate.revoked
            || (self.clock)() >= self.expires_at_unix_ms
            || self
                .monotonic_deadline
                .is_some_and(|deadline| Instant::now() >= deadline)
        {
            gate.revoked = true;
            return Err("recording task authorization expired or was revoked");
        }
        Ok(gate)
    }

    pub fn with_active<T>(&self, work: impl FnOnce() -> T) -> Result<T, &'static str> {
        let _admission = self.admit()?;
        Ok(work())
    }
}

#[cfg(test)]
mod tests;
