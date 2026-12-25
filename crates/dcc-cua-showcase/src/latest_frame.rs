//! Optional pacing for the existing authorized software recorder. The source
//! watch owns the pending pixels. Only sequence numbers cross the return path.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use tokio::sync::Notify;

use super::{
    FrameCaptureProvenance, LiveObservationFrame, LiveObservationStatus, NativeFrameInstance,
    NativeFrameSource, ShowcaseResult, capture_error,
};

pub(super) fn requested(
    policy: Option<&str>,
    authorized: bool,
    audio: bool,
) -> ShowcaseResult<bool> {
    match policy {
        None | Some("buffered") => Ok(false),
        Some("latest") if authorized && !audio => Ok(true),
        Some("latest") => Err(capture_error(
            "latest frame delivery requires an authorized silent window recording",
        )),
        Some(_) => Err(capture_error("invalid DCC_CUA_RECORDING_FRAME_POLICY")),
    }
}

#[derive(Default)]
pub(super) struct EncoderProgress {
    completed: AtomicU64,
    ready: Notify,
    replaced: AtomicU64,
}

impl EncoderProgress {
    pub(super) fn complete(&self, sequence: u64) {
        self.completed.store(sequence, Ordering::Release);
        self.ready.notify_one();
    }

    pub(super) fn replaced(&self) -> u64 {
        self.replaced.load(Ordering::Relaxed)
    }
}

#[derive(PartialEq, Eq)]
struct Source {
    process_id: u32,
    window_handle: u64,
    instance: NativeFrameInstance,
    stream_id: u64,
    backend: NativeFrameSource,
}

#[derive(Default)]
pub(super) struct LatestFrame {
    pub(super) encoder: Arc<EncoderProgress>,
    source: Option<Source>,
    sequence: u64,
    generation: u64,
    pending: Option<u64>,
}

impl LatestFrame {
    pub(super) fn observe_status(
        &mut self,
        status: &LiveObservationStatus,
        new_pause_fence: bool,
        starting: bool,
    ) -> ShowcaseResult<()> {
        if new_pause_fence || status.pause_reason.is_some() {
            self.pending = None;
        }
        if starting
            && (status.pause_reason.is_some()
                || status.pause_sequence_fence.is_some_and(|fence| {
                    status
                        .latest
                        .as_ref()
                        .is_none_or(|frame| frame.sequence() <= fence)
                }))
        {
            return Err(capture_error(
                "latest delivery needs a fresh first frame after pause",
            ));
        }
        if let Some(frame) = &status.latest {
            self.observe(frame)?;
        }
        Ok(())
    }

    /// Capture generations advance per native frame, independently of the
    /// stream-local sequence. Re-reading the same watch value is legal.
    fn observe(&mut self, frame: &LiveObservationFrame) -> ShowcaseResult<()> {
        let FrameCaptureProvenance::NativeExactWindow(proof) = frame.provenance() else {
            return Err(capture_error(
                "latest delivery requires exact-window evidence",
            ));
        };
        let source = Source {
            process_id: proof.process_id,
            window_handle: proof.window_handle,
            instance: proof.native_instance,
            stream_id: proof.stream_id,
            backend: proof.source,
        };
        if source.process_id == 0
            || source.window_handle == 0
            || source.instance.process_creation_time_100ns == 0
            || source.instance.window_thread_id == 0
            || source.stream_id == 0
            || frame.sequence() == 0
            || proof.capture_generation == 0
            || self.source.as_ref().is_some_and(|bound| *bound != source)
            || frame.sequence() < self.sequence
            || frame.sequence().cmp(&self.sequence)
                != proof.capture_generation.cmp(&self.generation)
        {
            return Err(capture_error(
                "stale or changed latest-frame recording source",
            ));
        }
        self.source = Some(source);
        self.sequence = frame.sequence();
        self.generation = proof.capture_generation;
        Ok(())
    }

    /// Count only distinct offers actually seen by this producer. Gaps that
    /// already occurred upstream are reported separately in the manifest.
    pub(super) fn defer(&mut self, forwarded: Option<u64>, flush: bool) -> bool {
        if self
            .pending
            .take()
            .is_some_and(|pending| pending < self.sequence)
        {
            self.encoder.replaced.fetch_add(1, Ordering::Relaxed);
        }
        if !flush
            && forwarded.is_some_and(|sent| {
                sent < self.sequence && self.encoder.completed.load(Ordering::Acquire) < sent
            })
        {
            self.pending = Some(self.sequence);
            return true;
        }
        false
    }

    pub(super) async fn wait_for_demand(latest: Option<&Self>) {
        match latest {
            Some(input) if input.pending.is_some() => input.encoder.ready.notified().await,
            _ => std::future::pending().await,
        }
    }
}

#[cfg(test)]
mod tests;
