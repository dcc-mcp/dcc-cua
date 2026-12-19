//! Same-fence capture may borrow the exact input leases without changing peers.
use std::sync::atomic::AtomicBool;
use std::time::Instant;

use super::capture_exclusion::{self, CrossProcessGate};
use crate::execution_fence::{FenceError, input_capture};

pub(crate) enum ExclusionResources {
    // Cursor restoration and its global gate precede renderer restoration.
    Input {
        _cursor: super::PlatformInputCursorGuard,
        _presentation: super::PlatformInputSuppressionGuard,
    },
    Capture {
        _guard: capture_exclusion::Guard,
    },
}

pub(super) type Pool = input_capture::Pool<ExclusionResources>;
pub(crate) type OwnedEpoch = input_capture::Owner<ExclusionResources>;

pub(crate) enum CaptureGuard {
    Exclusive {
        _guard: OwnedEpoch,
    },
    Borrowed {
        _guard: input_capture::Borrow<ExclusionResources>,
    },
}

pub(super) fn begin_input(
    pool: &Pool,
    active: &AtomicBool,
    presentation: super::PlatformInputSuppressionGuard,
    recording: bool,
) -> Result<OwnedEpoch, FenceError> {
    let cursor = capture_exclusion::begin_input_cursor(active, recording)?;
    pool.publish(ExclusionResources::Input {
        _cursor: cursor,
        _presentation: presentation,
    })
}

pub(super) fn begin_capture(
    pool: &Pool,
    active: &AtomicBool,
    allow_input_borrow: bool,
    limit: Option<Instant>,
) -> Result<CaptureGuard, FenceError> {
    begin_capture_with(
        pool,
        active,
        allow_input_borrow,
        limit,
        CrossProcessGate::try_acquire,
    )
}

fn begin_capture_with(
    pool: &Pool,
    active: &AtomicBool,
    allow_input_borrow: bool,
    limit: Option<Instant>,
    mut try_gate: impl FnMut() -> std::io::Result<CrossProcessGate>,
) -> Result<CaptureGuard, FenceError> {
    let deadline = capture_exclusion::stage_deadline(
        capture_exclusion::CROSS_PROCESS_GATE_ACQUIRE_TIMEOUT,
        limit,
    );
    loop {
        capture_exclusion::check_publication_deadline(limit)?;
        if !active.load(std::sync::atomic::Ordering::Acquire) {
            return Err(FenceError::CaptureExclusion(
                "owning capture session stopped".into(),
            ));
        }
        if let Some(guard) = pool.borrow()?
            && (allow_input_borrow
                || matches!(guard.resources(), ExclusionResources::Capture { .. }))
        {
            capture_exclusion::confirm_overlays_hidden()?;
            capture_exclusion::check_publication_deadline(limit)?;
            return Ok(CaptureGuard::Borrowed { _guard: guard });
        }
        // Borrowing may have waited on the local pool. Do not open the
        // cross-process gate after a publication or frame has expired.
        capture_exclusion::check_publication_deadline(limit)?;
        match try_gate() {
            Ok(gate) => {
                let guard = capture_exclusion::begin_with_gate(active, gate, limit)?;
                let owner = pool.publish(ExclusionResources::Capture { _guard: guard })?;
                return Ok(CaptureGuard::Exclusive { _guard: owner });
            }
            Err(error)
                if !capture_exclusion::is_retryable_gate_open_error(&error)
                    || Instant::now() >= deadline =>
            {
                return Err(FenceError::CaptureExclusion(format!(
                    "unable to acquire cross-process DCC-CUA cursor capture exclusion ({:?}, os={:?})",
                    error.kind(),
                    error.raw_os_error(),
                )));
            }
            Err(_) => capture_exclusion::wait_for_retry(deadline),
        }
    }
}

#[cfg(test)]
mod tests;
