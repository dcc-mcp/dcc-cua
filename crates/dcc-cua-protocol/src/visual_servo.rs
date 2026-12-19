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

/// Incremental 4-lane RGB digest hasher over BGRA pixels.
///
/// Processes pixels with four independent accumulators to break the serial
/// multiply dependency chain of byte-by-byte FNV-1a while remaining 100%
/// deterministic across endianness and ignoring the alpha byte (`pixel[3]`).
#[derive(Debug, Clone)]
pub struct RgbDigestHasher {
    lanes: [u64; 4],
    lane_index: usize,
    pixel_count: u64,
}

impl RgbDigestHasher {
    const LANE_SEEDS: [u64; 4] = [
        0xcbf2_9ce4_8422_2325,
        0x9e37_79b9_7f4a_7c15,
        0xd6e8_feb8_6659_fd93,
        0xa5a3_564e_27f8_86a1,
    ];
    const MIX_PRIME: u64 = 0x0100_0000_01b3;
    const FINAL_MIX: u64 = 0xff51_afd7_ed55_8ccd;

    #[must_use]
    pub const fn new() -> Self {
        Self {
            lanes: Self::LANE_SEEDS,
            lane_index: 0,
            pixel_count: 0,
        }
    }

    #[inline]
    pub fn push_pixel(&mut self, pixel: [u8; 4]) {
        // Pack R, G, B deterministically while discarding alpha (pixel[3]).
        let rgb = (u64::from(pixel[2]) << 16) | (u64::from(pixel[1]) << 8) | u64::from(pixel[0]);
        let lane = &mut self.lanes[self.lane_index & 3];
        *lane = (*lane ^ rgb).wrapping_mul(Self::MIX_PRIME);
        self.lane_index = self.lane_index.wrapping_add(1);
        self.pixel_count = self.pixel_count.wrapping_add(1);
    }

    /// Hash a contiguous slice of BGRA pixels using unrolled 4-pixel stripes.
    #[inline]
    pub fn push_pixels(&mut self, pixels: &[[u8; 4]]) {
        let mut idx = 0;
        // Align to lane 0 so chunked and single-pixel streaming produce the exact same digest.
        while idx < pixels.len() && (self.lane_index & 3) != 0 {
            self.push_pixel(pixels[idx]);
            idx += 1;
        }
        let mut l0 = self.lanes[0];
        let mut l1 = self.lanes[1];
        let mut l2 = self.lanes[2];
        let mut l3 = self.lanes[3];
        let (chunks, remainder) = pixels[idx..].as_chunks::<4>();
        for chunk in chunks {
            let p0 = (u64::from(chunk[0][2]) << 16)
                | (u64::from(chunk[0][1]) << 8)
                | u64::from(chunk[0][0]);
            let p1 = (u64::from(chunk[1][2]) << 16)
                | (u64::from(chunk[1][1]) << 8)
                | u64::from(chunk[1][0]);
            let p2 = (u64::from(chunk[2][2]) << 16)
                | (u64::from(chunk[2][1]) << 8)
                | u64::from(chunk[2][0]);
            let p3 = (u64::from(chunk[3][2]) << 16)
                | (u64::from(chunk[3][1]) << 8)
                | u64::from(chunk[3][0]);
            l0 = (l0 ^ p0).wrapping_mul(Self::MIX_PRIME);
            l1 = (l1 ^ p1).wrapping_mul(Self::MIX_PRIME);
            l2 = (l2 ^ p2).wrapping_mul(Self::MIX_PRIME);
            l3 = (l3 ^ p3).wrapping_mul(Self::MIX_PRIME);
        }
        self.lanes = [l0, l1, l2, l3];
        let consumed = chunks.len() * 4;
        self.lane_index = self.lane_index.wrapping_add(consumed);
        self.pixel_count = self.pixel_count.wrapping_add(consumed as u64);
        for &pixel in remainder {
            self.push_pixel(pixel);
        }
    }

    #[must_use]
    pub fn finish(self) -> u64 {
        let mut hash = self.lanes[0]
            ^ self.lanes[1].rotate_left(17)
            ^ self.lanes[2].rotate_left(31)
            ^ self.lanes[3].rotate_left(47)
            ^ self.pixel_count;
        hash ^= hash >> 33;
        hash = hash.wrapping_mul(Self::FINAL_MIX);
        hash ^= hash >> 33;
        hash
    }
}

impl Default for RgbDigestHasher {
    fn default() -> Self {
        Self::new()
    }
}

/// Fast 64-bit 4-lane RGB digest over RGB channels of a tightly packed BGRA frame.
///
/// Used by `live_observation` / visual-servoing loops to detect unchanged frames
/// and skip redundant PNG/JPEG encoding and VLM transmission. Ignores the 4th
/// byte (high/alpha byte) to stay consistent with `frame_quality::assess_bgra`.
pub fn bgra_rgb_digest(bgra: &[u8]) -> u64 {
    let mut hasher = RgbDigestHasher::new();
    hasher.push_pixels(bgra.as_chunks::<4>().0);
    hasher.finish()
}

/// Digest sampled pixels in display order without allocating an intermediate image.
pub fn bgra_rgb_digest_pixels<'a>(pixels: impl IntoIterator<Item = &'a [u8; 4]>) -> u64 {
    let mut hasher = RgbDigestHasher::new();
    for &pixel in pixels {
        hasher.push_pixel(pixel);
    }
    hasher.finish()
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
