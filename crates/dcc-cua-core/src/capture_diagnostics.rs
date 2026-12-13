//! Opt-in summaries of the exact bytes entering the unchanged PNG encoder.
//!
//! The fourth BI_RGB byte is reported as a raw high byte, not interpreted as
//! premultiplied alpha. This module neither acquires pixels nor changes them.
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::time::{Duration, Instant};

use dcc_cua_protocol::frame_quality::{CaptureMode, FrameAssessment, assess_bgra};

use crate::contracts::*;
use crate::policy::encode_bgra_to_png;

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
    pub frame_digest: u64,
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
    for pixel in bgra.as_chunks::<4>().0 {
        rgba_hash.update([pixel[2], pixel[1], pixel[0], pixel[3]]);
        for (channel, value) in pixel.iter().enumerate() {
            histograms[channel][usize::from(*value)] += 1;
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
    assess_frame_quality(attempted_mode, bgra, width, height)?;
    let frame_digest = dcc_cua_protocol::visual_servo::bgra_rgb_digest(bgra);
    let mut diagnostics = diagnostics_enabled
        .then(|| summarize_bgra(bgra, width, height, capture_to_raw_elapsed))
        .transpose()?;
    let encode_started = Instant::now();
    let data = if purpose == FramePurpose::Publication {
        let data = encode_bgra_to_png(bgra, width, height)?;
        if let Some(diagnostics) = &mut diagnostics {
            diagnostics.png_encoded = true;
            diagnostics.png_encode_elapsed_micros = micros(encode_started.elapsed());
        }
        data
    } else {
        Vec::new()
    };
    Ok(EncodedPixelFrame {
        data,
        frame_digest,
        diagnostics,
    })
}

#[cfg(test)]
mod tests;
