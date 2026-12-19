//! Visual-servoing utilities: fast dirty-frame digest and reversible logical
//! coordinate scaling for high-frequency `live_observation` loops.

use serde::{Deserialize, Serialize};

pub const MIN_LOGICAL_DIMENSION: u32 = 256;
pub const MAX_LOGICAL_DIMENSION: u32 = 4096;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum VisualServoError {
    #[error("physical dimensions must be non-zero")]
    EmptyPhysicalDimensions,
    #[error("logical dimensions must be within 1..={MAX_LOGICAL_DIMENSION}")]
    InvalidLogicalDimensions,
    #[error("max_dimension must be within {MIN_LOGICAL_DIMENSION}..={MAX_LOGICAL_DIMENSION}")]
    InvalidMaxDimension,
    #[error("logical coordinate ({x}, {y}) is non-finite or outside observation bounds")]
    CoordinateOutOfBounds { x: String, y: String },
    #[error("zoom region must satisfy 0 <= x1 < x2 <= width and 0 <= y1 < y2 <= height")]
    InvalidZoomRegion,
}

/// Swap red and blue four pixels at a time, including on unaligned odd-width rows.
/// Little-endian loads keep each green and raw high byte in its original lane.
///
/// # Panics
/// The buffers must contain the same whole number of four-byte pixels.
pub fn bgra_to_rgba(bgra: &[u8], rgba: &mut [u8]) {
    assert_eq!(bgra.len(), rgba.len());
    assert_eq!(bgra.len() % 4, 0);
    let (input, tail) = bgra.as_chunks::<16>();
    let (output, rest) = rgba.as_chunks_mut::<16>();
    const BLUE: u128 = 0x000000ff_000000ff_000000ff_000000ff;
    const RED: u128 = BLUE << 16;
    for (&src, dst) in input.iter().zip(output) {
        let pixels = u128::from_le_bytes(src);
        *dst = ((pixels & !(BLUE | RED)) | ((pixels & BLUE) << 16) | ((pixels & RED) >> 16))
            .to_le_bytes();
    }
    let remainder = tail.as_chunks::<4>().0;
    for (&[b, g, r, a], dst) in remainder.iter().zip(rest.as_chunks_mut::<4>().0) {
        *dst = [r, g, b, a];
    }
}

/// Fast 64-bit FNV-1a digest over RGB channels of a tightly packed BGRA frame.
///
/// Used by `live_observation` / visual-servoing loops to detect unchanged frames
/// and skip redundant PNG/JPEG encoding and VLM transmission. Ignores the 4th
/// byte (high/alpha byte) to stay consistent with `frame_quality::assess_bgra`.
pub fn bgra_rgb_digest(bgra: &[u8]) -> u64 {
    bgra_rgb_digest_pixels(bgra.as_chunks::<4>().0)
}

/// Digest sampled pixels in display order without allocating an intermediate image.
pub fn bgra_rgb_digest_pixels<'a>(pixels: impl IntoIterator<Item = &'a [u8; 4]>) -> u64 {
    const FNV_OFFSET_BASIS: u64 = 0xcbf2_9ce4_8422_2325;
    const FNV_PRIME: u64 = 0x0100_0000_01b3;
    let mut hash = FNV_OFFSET_BASIS;
    for pixel in pixels {
        // Feed R, G, B in order, skipping pixel[3].
        hash ^= u64::from(pixel[2]);
        hash = hash.wrapping_mul(FNV_PRIME);
        hash ^= u64::from(pixel[1]);
        hash = hash.wrapping_mul(FNV_PRIME);
        hash ^= u64::from(pixel[0]);
        hash = hash.wrapping_mul(FNV_PRIME);
    }
    hash
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ZoomRegion {
    pub x1: u32,
    pub y1: u32,
    pub x2: u32,
    pub y2: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LogicalCoordinateMapper {
    pub physical_width: u32,
    pub physical_height: u32,
    pub logical_width: u32,
    pub logical_height: u32,
}

impl LogicalCoordinateMapper {
    pub fn new(
        physical_width: u32,
        physical_height: u32,
        logical_width: u32,
        logical_height: u32,
    ) -> Result<Self, VisualServoError> {
        if physical_width == 0 || physical_height == 0 {
            return Err(VisualServoError::EmptyPhysicalDimensions);
        }
        if logical_width == 0
            || logical_height == 0
            || logical_width > MAX_LOGICAL_DIMENSION
            || logical_height > MAX_LOGICAL_DIMENSION
        {
            return Err(VisualServoError::InvalidLogicalDimensions);
        }
        Ok(Self {
            physical_width,
            physical_height,
            logical_width,
            logical_height,
        })
    }

    /// Compute an aspect-preserving logical observation size bounded by `max_dimension`
    /// without upscaling small windows.
    pub fn for_max_dimension(
        physical_width: u32,
        physical_height: u32,
        max_dimension: u32,
    ) -> Result<Self, VisualServoError> {
        if physical_width == 0 || physical_height == 0 {
            return Err(VisualServoError::EmptyPhysicalDimensions);
        }
        if !(MIN_LOGICAL_DIMENSION..=MAX_LOGICAL_DIMENSION).contains(&max_dimension) {
            return Err(VisualServoError::InvalidMaxDimension);
        }
        let longest = physical_width.max(physical_height);
        if longest <= max_dimension {
            return Self::new(
                physical_width,
                physical_height,
                physical_width,
                physical_height,
            );
        }
        let scale = f64::from(max_dimension) / f64::from(longest);
        let logical_width = ((f64::from(physical_width) * scale).round() as u32).max(1);
        let logical_height = ((f64::from(physical_height) * scale).round() as u32).max(1);
        Self::new(
            physical_width,
            physical_height,
            logical_width,
            logical_height,
        )
    }

    /// Map a logical observation point `(x, y)` back to exact physical window pixels.
    pub fn logical_to_physical(&self, x: f64, y: f64) -> Result<(f64, f64), VisualServoError> {
        let lw = f64::from(self.logical_width);
        let lh = f64::from(self.logical_height);
        if !x.is_finite() || !y.is_finite() || x < 0.0 || y < 0.0 || x > lw || y > lh {
            return Err(VisualServoError::CoordinateOutOfBounds {
                x: x.to_string(),
                y: y.to_string(),
            });
        }
        let px =
            (x * f64::from(self.physical_width) / lw).clamp(0.0, f64::from(self.physical_width));
        let py =
            (y * f64::from(self.physical_height) / lh).clamp(0.0, f64::from(self.physical_height));
        Ok((px, py))
    }

    /// Project a logical zoom rectangle to exact physical crop bounds.
    pub fn logical_zoom_to_physical(
        &self,
        region: ZoomRegion,
    ) -> Result<ZoomRegion, VisualServoError> {
        if region.x1 >= region.x2
            || region.y1 >= region.y2
            || region.x2 > self.logical_width
            || region.y2 > self.logical_height
        {
            return Err(VisualServoError::InvalidZoomRegion);
        }
        let (px1, py1) = self.logical_to_physical(f64::from(region.x1), f64::from(region.y1))?;
        let (px2, py2) = self.logical_to_physical(f64::from(region.x2), f64::from(region.y2))?;
        let x1 = px1.floor() as u32;
        let y1 = py1.floor() as u32;
        let x2 = (px2.ceil() as u32).min(self.physical_width).max(x1 + 1);
        let y2 = (py2.ceil() as u32).min(self.physical_height).max(y1 + 1);
        Ok(ZoomRegion { x1, y1, x2, y2 })
    }
}
