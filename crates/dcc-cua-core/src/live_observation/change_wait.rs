//! On-demand wake-up for a local decision loop. This never publishes pixels,
//! issues observation IDs, authorizes input or asks the producer to refresh.

use super::*;
use crate::{LiveChangeWait, LiveObservationWakeMode};

/// One tick of the local selector. History and authorization stay with
/// the subscription. The selector cannot perform input or mint evidence.
#[derive(Debug, PartialEq, Eq)]
enum FrameDecision {
    Wait,
    Read,
    Resync,
}

fn decide_frame(
    reference: Option<&LiveObservationFrame>,
    current: &LiveObservationFrame,
    region: Option<crate::LiveChangeRegion>,
) -> FrameDecision {
    let Some(previous) = reference else {
        return FrameDecision::Resync;
    };
    if previous.dimensions() != current.dimensions() {
        return if region.is_some() {
            FrameDecision::Resync
        } else {
            FrameDecision::Read
        };
    }
    let old = previous.bgra();
    let new = current.bgra();
    let changed = if let Some(area) = region {
        if !area.valid() || (area.source_width, area.source_height) != current.dimensions() {
            return FrameDecision::Resync;
        }
        let Some(stride) = (area.source_width as usize).checked_mul(4) else {
            return FrameDecision::Resync;
        };
        if old.len() != new.len()
            || stride.checked_mul(area.source_height as usize) != Some(new.len())
        {
            return FrameDecision::Resync;
        }
        // Short-circuit on the first changed row. No crop or PNG allocation.
        (area.y..area.y + area.height).any(|row| {
            let from = row as usize * stride + area.x as usize * 4;
            let end = from + area.width as usize * 4;
            old[from..end] != new[from..end]
        })
    } else {
        old != new
    };
    if changed {
        FrameDecision::Read
    } else {
        FrameDecision::Wait
    }
}

impl LiveObservation {
    pub(crate) async fn wait_for_change(&self, wait: LiveChangeWait) -> ComputerUseResult<Value> {
        wait.validate()?;
        if self.stream_id() != wait.stream_id || !self.is_active() {
            return Err(stale_stream());
        }
        let started = Instant::now();
        let deadline = tokio::time::Instant::now() + Duration::from_millis(wait.timeout_ms);
        let mut source = self.subscribe();
        let frame_wake = wait.wake_on == LiveObservationWakeMode::Frame;
        // If the producer outran the caller, the last published decision can
        // still supply an exact baseline. Never compare across streams.
        let mut baseline = if frame_wake {
            None
        } else {
            self.encoded_cache.lock().ok().and_then(|cache| {
                cache
                    .as_ref()
                    .filter(|e| e.frame.sequence() == wait.after_sequence)
                    .map(|e| Arc::clone(&e.frame))
            })
        };
        let mut seen = wait.after_sequence;
        let mut compared = 0_u64;
        let result = loop {
            // Copy an Arc, not the frame. No lock is held while comparing
            // pixels, writing the response, or waiting for the next frame.
            let current = {
                let state = source.borrow_and_update();
                state.validate_frame_eligibility(wait.after_sequence)?;
                state.latest().ok_or_else(stale_stream)?
            };
            if wait
                .region
                .is_some_and(|area| current.dimensions() != (area.source_width, area.source_height))
            {
                break "resync";
            }
            if frame_wake && current.sequence() > wait.after_sequence {
                break "frame";
            }
            if !frame_wake && current.sequence() == wait.after_sequence {
                baseline = Some(Arc::clone(&current));
            } else if current.sequence() > seen {
                seen = current.sequence();
                let decision = decide_frame(baseline.as_deref(), &current, wait.region);
                if decision == FrameDecision::Resync {
                    break "resync";
                }
                compared += 1;
                if decision == FrameDecision::Read {
                    break "changed";
                }
            }
            if tokio::time::Instant::now() >= deadline {
                break "timeout";
            }
            match tokio::time::timeout_at(deadline, source.changed()).await {
                Ok(Ok(())) => {}
                Ok(Err(_)) => return Err(stale_stream()),
                Err(_) => break "timeout",
            }
        };
        if !self.is_active() {
            return Err(stale_stream());
        }
        let frame_hint = {
            let state = source.borrow();
            state.validate_frame_eligibility(wait.after_sequence)?;
            if result == "frame" {
                if let Some(error) = &state.last_error {
                    return Err(ComputerUseError::new(
                        ComputerUseErrorCode::CaptureFailed,
                        error.clone(),
                    ));
                }
                // Coalesce any further arrivals while the response was being
                // prepared. This is a source hint, not published pixels.
                let frame = state.latest.as_ref().ok_or_else(stale_stream)?;
                seen = frame.sequence();
                Some((frame.captured_at_ms(), frame.age_ms()))
            } else {
                None
            }
        };
        // A timeout means no observed difference. It is neither a success
        // assertion nor proof that the source was producing new pixels.
        let mut response = json!({
            "active": true,
            "stream_id": wait.stream_id,
            "after_sequence": wait.after_sequence,
            "latest_sequence": seen,
            "wait_outcome": result,
            "region_checked": wait.region.is_some() && result != "resync",
            "frames_compared": compared,
            "elapsed_ms": duration_ms(started.elapsed()),
        });
        if let Some((captured_at_ms, age_ms)) = frame_hint {
            response["frame_hint"] = json!({
                "captured_at_ms": captured_at_ms,
                "age_ms": age_ms,
                "skipped_source_sequences": seen.saturating_sub(wait.after_sequence).saturating_sub(1),
            });
        }
        Ok(response)
    }
}

fn stale_stream() -> ComputerUseError {
    ComputerUseError::new(
        ComputerUseErrorCode::StaleObservation,
        "live change wait requires the current active stream and a published sequence",
    )
}
