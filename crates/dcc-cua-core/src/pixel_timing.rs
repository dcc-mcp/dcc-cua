//! Optional, per-observation timing. Independent of pixel byte diagnostics.

use std::future::Future;
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PixelObservationPhase {
    InitialTarget,
    CaptureExclusion,
    ValidationCapture,
    TargetRefresh,
    PublicationTarget,
    PublicationCapture,
}

/// A borrowed sink for completed phases only. It receives no session data.
/// The sink must be nonblocking and must not panic.
#[derive(Clone, Copy, Default)]
pub struct PixelObservationTimer<'a> {
    record: Option<&'a (dyn Fn(PixelObservationPhase, Duration) + Sync)>,
}

impl<'a> PixelObservationTimer<'a> {
    pub fn new(record: &'a (dyn Fn(PixelObservationPhase, Duration) + Sync)) -> Self {
        Self {
            record: Some(record),
        }
    }

    pub(crate) async fn measure<F: Future>(
        self,
        phase: PixelObservationPhase,
        work: F,
    ) -> F::Output {
        let Some(record) = self.record else {
            return work.await;
        };
        let started = Instant::now();
        let result = work.await;
        record(phase, started.elapsed());
        result
    }
}
