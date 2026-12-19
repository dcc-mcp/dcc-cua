//! Opt-in summaries of the exact bytes entering the unchanged PNG encoder.
//!
//! The fourth BI_RGB byte is reported as a raw high byte, not interpreted as
//! premultiplied alpha. This module neither acquires pixels nor changes them.
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::time::{Duration, Instant};

use dcc_cua_protocol::frame_quality::{CaptureMode, FrameAssessment, assess_bgra};

use crate::contracts::*;
use crate::policy::{bgra_to_rgba, encode_bgra_to_png};

#[derive(Debug, Serialize)]
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) struct PixelBufferDiagnostics {
    pub width: u32,
    pub height: u32,
    pub byte_length: usize,
    pub raw_bgra_sha256: String,
    pub canonical_rgba_sha256: String,
    /// Exactly 256 bins per channel, in B/G/R/raw-high-byte order.
    pub bgra_channel_histograms: [Vec<u64>; 4],
    pub capture_to_raw_elapsed_micros: u64,
    pub summary_elapsed_micros: u64,
    pub png_encoded: bool,
    pub png_encode_elapsed_micros: u64,
}

pub(crate) use crate::contracts::FramePurpose;

#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) struct EncodedPixelFrame {
    pub data: Vec<u8>,
    #[cfg_attr(not(windows), allow(dead_code))]
    pub frame_digest: Option<u64>,
    pub diagnostics: Option<PixelBufferDiagnostics>,
}

fn micros(duration: Duration) -> u64 {
    duration.as_micros().min(u128::from(u64::MAX)) as u64
}

fn summarize_bgra(
    bgra: &[u8],
    width: u32,
    height: u32,
    capture_to_raw_elapsed: Duration,
) -> ComputerUseResult<PixelBufferDiagnostics> {
    let started = Instant::now();
    let mut rgba_hash = Sha256::new();
    let mut histograms = std::array::from_fn(|_| vec![0_u64; 256]);
    // Feed SHA-256 whole blocks instead of issuing one update per pixel.
    let mut rgba = [0_u8; 4096];
    for block in bgra.chunks(rgba.len()) {
        let canonical = &mut rgba[..block.len()];
        bgra_to_rgba(block, canonical);
        rgba_hash.update(canonical);
        for &[b, g, r, a] in block.as_chunks::<4>().0 {
            histograms[0][usize::from(b)] += 1;
            histograms[1][usize::from(g)] += 1;
            histograms[2][usize::from(r)] += 1;
            histograms[3][usize::from(a)] += 1;
        }
    }
    Ok(PixelBufferDiagnostics {
        width,
        height,
        byte_length: bgra.len(),
        raw_bgra_sha256: format!("{:x}", Sha256::digest(bgra)),
        canonical_rgba_sha256: format!("{:x}", rgba_hash.finalize()),
        bgra_channel_histograms: histograms,
        capture_to_raw_elapsed_micros: micros(capture_to_raw_elapsed),
        summary_elapsed_micros: micros(started.elapsed()),
        png_encoded: false,
        png_encode_elapsed_micros: 0,
    })
}

#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) fn assess_frame_quality(
    mode: CaptureMode,
    bgra: &[u8],
    width: u32,
    height: u32,
) -> ComputerUseResult<FrameAssessment> {
    let assessment = assess_bgra(mode, bgra, width, height).map_err(|error| {
        ComputerUseError::new(
            ComputerUseErrorCode::CaptureFailed,
            format!("exact capture requires a valid complete BGRA frame: {error}"),
        )
    })?;
    if let FrameAssessment::BlankCapture { attempted_mode, .. } = &assessment {
        let mode_label = serde_json::to_value(attempted_mode)
            .ok()
            .and_then(|v| v.as_str().map(str::to_owned))
            .unwrap_or_else(|| "unknown".into());
        return Err(ComputerUseError::new(
            ComputerUseErrorCode::BlankCapture,
            format!(
                "captured frame is uniform/blank under capture mode {mode_label}; refusing to publish an uninformative image or mint tokens"
            ),
        )
        .with_details(ComputerUseErrorDetails {
            phase: Some(ComputerUseErrorPhase::EvidenceDispatch),
            action_attempted: Some(false),
            input_sent: Some(ComputerUseInputState::NotSent),
            fresh_observation_required: Some(true),
            frame_quality: Some(assessment),
            ..Default::default()
        }));
    }
    Ok(assessment)
}

#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) fn prepare_exact_frame(
    bgra: &[u8],
    width: u32,
    height: u32,
    diagnostics_enabled: bool,
    capture_to_raw_elapsed: Duration,
    purpose: FramePurpose,
) -> ComputerUseResult<EncodedPixelFrame> {
    prepare_exact_frame_with_mode(
        CaptureMode::WindowContent,
        bgra,
        width,
        height,
        diagnostics_enabled,
        capture_to_raw_elapsed,
        purpose,
    )
}

#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) fn prepare_exact_visible_frame(
    bgra: &[u8],
    width: u32,
    height: u32,
    redacted: bool,
    diagnostics_enabled: bool,
    capture_to_raw_elapsed: Duration,
    purpose: FramePurpose,
) -> ComputerUseResult<EncodedPixelFrame> {
    prepare_exact_frame_with_mode(
        if redacted {
            CaptureMode::RedactedDesktopCrop
        } else {
            CaptureMode::VisibleDesktopCrop
        },
        bgra,
        width,
        height,
        diagnostics_enabled,
        capture_to_raw_elapsed,
        purpose,
    )
}

// The publication digest and PNG consume the same immutable, already-redacted
// bytes. Overlap the two passes on large frames without copying the buffer or
// detaching work past the observation boundary.
fn encode_publication(
    bgra: &[u8],
    width: u32,
    height: u32,
    diagnostics: Option<&mut PixelBufferDiagnostics>,
) -> ComputerUseResult<(Vec<u8>, u64)> {
    let digest = || dcc_cua_protocol::visual_servo::bgra_rgb_digest(bgra);
    std::thread::scope(|scope| {
        let worker = if bgra.len() >= 4 * 1024 * 1024 {
            std::thread::Builder::new().spawn_scoped(scope, digest).ok()
        } else {
            None
        };
        let started = Instant::now();
        let data = encode_bgra_to_png(bgra, width, height)?;
        if let Some(diagnostics) = diagnostics {
            diagnostics.png_encoded = true;
            diagnostics.png_encode_elapsed_micros = micros(started.elapsed());
        }
        let frame_digest = match worker {
            Some(worker) => worker.join().map_err(|_| {
                ComputerUseError::new(ComputerUseErrorCode::CaptureFailed, "frame digest failed")
            })?,
            None => digest(),
        };
        Ok((data, frame_digest))
    })
}

#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) fn prepare_exact_frame_with_mode(
    attempted_mode: CaptureMode,
    bgra: &[u8],
    width: u32,
    height: u32,
    diagnostics_enabled: bool,
    capture_to_raw_elapsed: Duration,
    purpose: FramePurpose,
) -> ComputerUseResult<EncodedPixelFrame> {
    let expected = u64::from(width)
        .checked_mul(u64::from(height))
        .and_then(|pixels| pixels.checked_mul(4))
        .and_then(|bytes| usize::try_from(bytes).ok());
    if width == 0 || height == 0 || expected != Some(bgra.len()) {
        return Err(ComputerUseError::new(
            ComputerUseErrorCode::CaptureFailed,
            "exact capture requires a complete, nonempty BGRA frame",
        ));
    }
    // After length validation, one differing RGB pixel proves non-uniformity.
    // Keep the protocol assessment for its size ceiling and full blank evidence.
    // BI_RGB high-byte variation alone must never pass the quality gate.
    let pixels = bgra.as_chunks::<4>().0;
    let first = pixels[0];
    if bgra.len() > dcc_cua_protocol::MAX_BINARY_FRAME_BYTES
        || !pixels.iter().any(|pixel| pixel[..3] != first[..3])
    {
        assess_frame_quality(attempted_mode, bgra, width, height)?;
    }
    let mut diagnostics = diagnostics_enabled
        .then(|| summarize_bgra(bgra, width, height, capture_to_raw_elapsed))
        .transpose()?;
    let (data, frame_digest) = match purpose {
        FramePurpose::Validation => (Vec::new(), None),
        FramePurpose::Publication => {
            let (data, digest) = encode_publication(bgra, width, height, diagnostics.as_mut())?;
            (data, Some(digest))
        }
    };
    Ok(EncodedPixelFrame {
        data,
        frame_digest,
        diagnostics,
    })
}

#[cfg(test)]
mod tests;
