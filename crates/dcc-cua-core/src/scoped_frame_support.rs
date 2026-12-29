//! Runtime helpers for stable target-instance generations and PNG-backed
//! presentation frame composition.

use std::collections::HashMap;
use std::io::Cursor;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};

use dcc_cua_protocol::scoped_frame::{
    ComposeScopedFrameInput, LayerInclusionStatus, ScopedCaptureCapabilities, ScopedFrameError,
    ScopedFrameMetadata, ScopedFrameSnapshotRequest, ScopedFrameSource, ScopedTargetSnapshot,
    compose_scoped_frame,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct TargetGenerationEntry {
    bounds: [i32; 4],
    dpi: u32,
    generation: u64,
}

static NEXT_TARGET_GENERATION: AtomicU64 = AtomicU64::new(1);
static TARGET_GENERATIONS: OnceLock<Mutex<HashMap<(u32, u64), TargetGenerationEntry>>> =
    OnceLock::new();

fn target_generation_registry() -> &'static Mutex<HashMap<(u32, u64), TargetGenerationEntry>> {
    TARGET_GENERATIONS.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Return a stable target-instance generation for `(process_id, window_handle)`
/// while its physical bounds and DPI remain unchanged.
///
/// Unlike per-capture `capture_generation` tokens (which advance on every frame
/// read for pre-publication validation), `target_generation` stays constant
/// across consecutive frames of the same unchanged window so a single guide
/// authorization can cover animated frames. Any change to bounds or DPI
/// allocates a fresh monotonic non-zero generation so stale authorizations are
/// invalidated even if the window later returns to its previous geometry.
#[must_use]
pub fn stable_target_generation(
    process_id: u32,
    window_handle: u64,
    bounds: [i32; 4],
    dpi: u32,
) -> u64 {
    if process_id == 0 || window_handle == 0 || bounds[2] <= 0 || bounds[3] <= 0 || dpi == 0 {
        return 0;
    }
    let mut registry = target_generation_registry()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let key = (process_id, window_handle);
    if let Some(entry) = registry.get(&key)
        && entry.bounds == bounds
        && entry.dpi == dpi
    {
        return entry.generation;
    }
    let generation = NEXT_TARGET_GENERATION.fetch_add(1, Ordering::Relaxed);
    registry.insert(
        key,
        TargetGenerationEntry {
            bounds,
            dpi,
            generation,
        },
    );
    generation
}

/// Decode a clean target-only PNG, evaluate/composite an optional authorized
/// guide layer for a presentation snapshot, and re-encode to PNG only when at
/// least one visible guide pixel was composited.
pub fn compose_scoped_presentation_png(
    clean_png: &[u8],
    source: ScopedFrameSource,
    timestamp_unix_ms: u64,
    sequence: u64,
    target: &ScopedTargetSnapshot,
    capabilities: &ScopedCaptureCapabilities,
    request: &ScopedFrameSnapshotRequest,
) -> Result<(Vec<u8>, ScopedFrameMetadata), ScopedFrameError> {
    let (clean_bgra, frame_width, frame_height) = decode_png_bgra(clean_png)?;
    let revoked = request.revoked;
    let is_revoked = move || revoked;
    let composed = compose_scoped_frame(ComposeScopedFrameInput {
        source,
        purpose: request.purpose,
        timestamp_unix_ms,
        sequence,
        target,
        capabilities,
        clean_bgra: &clean_bgra,
        frame_width,
        frame_height,
        authorization: request.authorization.as_ref(),
        guide_layer: request.guide_layer.as_ref(),
        private_control_rects: &request.private_control_rects,
        is_revoked: &is_revoked,
    })?;
    if composed.metadata.layers.status == LayerInclusionStatus::Included {
        let png = encode_bgra_png(composed.bgra, frame_width, frame_height)?;
        Ok((png, composed.metadata))
    } else {
        Ok((clean_png.to_vec(), composed.metadata))
    }
}

fn decode_png_bgra(data: &[u8]) -> Result<(Vec<u8>, u32, u32), ScopedFrameError> {
    let mut decoder = png::Decoder::new(Cursor::new(data));
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = decoder
        .read_info()
        .map_err(|_| ScopedFrameError::InvalidBufferLength)?;
    let mut decoded = vec![0; reader.output_buffer_size()];
    let info = reader
        .next_frame(&mut decoded)
        .map_err(|_| ScopedFrameError::InvalidBufferLength)?;
    if info.width == 0 || info.height == 0 {
        return Err(ScopedFrameError::InvalidFrameDimensions);
    }
    decoded.truncate(info.buffer_size());
    if info.color_type == png::ColorType::Rgba {
        swap_red_blue(&mut decoded)?;
        return Ok((decoded, info.width, info.height));
    }
    let pixels = decoded.as_slice();
    let pixel_count = (info.width as usize)
        .checked_mul(info.height as usize)
        .ok_or(ScopedFrameError::InvalidBufferLength)?;
    let mut bgra = Vec::with_capacity(
        pixel_count
            .checked_mul(4)
            .ok_or(ScopedFrameError::InvalidBufferLength)?,
    );
    match info.color_type {
        png::ColorType::Rgb => {
            for pixel in pixels.as_chunks::<3>().0 {
                bgra.extend_from_slice(&[pixel[2], pixel[1], pixel[0], 255]);
            }
        }
        png::ColorType::Grayscale => {
            for value in pixels {
                bgra.extend_from_slice(&[*value, *value, *value, 255]);
            }
        }
        png::ColorType::GrayscaleAlpha => {
            for pixel in pixels.as_chunks::<2>().0 {
                bgra.extend_from_slice(&[pixel[0], pixel[0], pixel[0], pixel[1]]);
            }
        }
        png::ColorType::Indexed | png::ColorType::Rgba => {
            return Err(ScopedFrameError::InvalidBufferLength);
        }
    }
    Ok((bgra, info.width, info.height))
}

fn swap_red_blue(bytes: &mut [u8]) -> Result<(), ScopedFrameError> {
    let (pixels, tail) = bytes.as_chunks_mut::<4>();
    if !tail.is_empty() {
        return Err(ScopedFrameError::InvalidBufferLength);
    }
    for pixel in pixels {
        pixel.swap(0, 2);
    }
    Ok(())
}

fn encode_bgra_png(
    mut rgba: Vec<u8>,
    width: u32,
    height: u32,
) -> Result<Vec<u8>, ScopedFrameError> {
    swap_red_blue(&mut rgba)?;
    let mut out = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut out, width, height);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder
            .write_header()
            .map_err(|_| ScopedFrameError::InvalidBufferLength)?;
        writer
            .write_image_data(&rgba)
            .map_err(|_| ScopedFrameError::InvalidBufferLength)?;
    }
    Ok(out)
}

#[cfg(test)]
mod tests;
