//! Single-pass BGRA-to-NV12 converter for hardware H.264 / HEVC video encoders
//! (Windows Media Foundation NVENC / QuickSync / AMF).
//!
//! Produces a contiguous semi-planar 4:2:0 buffer (`Y` plane followed by
//! interleaved `UV` pairs) with zero per-frame heap allocations after
//! initialization and selectable BT.601 / BT.709 color matrices.

use super::{ShowcaseResult, capture_error};

/// Color matrix used for RGB-to-YCbCr conversion.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Nv12ColorMatrix {
    /// Rec.601 studio range (matches OpenH264 software defaults).
    #[default]
    Bt601,
    /// Rec.709 studio range (standard for 720p/1080p HD hardware encoders).
    Bt709,
}

/// Borrowed view of a converted NV12 frame (`Y` + interleaved `UV`).
#[derive(Debug, Clone, Copy)]
pub struct Nv12FrameView<'a> {
    pub width: usize,
    pub height: usize,
    pub y_stride: usize,
    pub uv_stride: usize,
    pub y_plane: &'a [u8],
    pub uv_plane: &'a [u8],
    pub raw: &'a [u8],
}

/// Reusable BGRA-to-NV12 frame converter with nearest-neighbor scaling.
pub struct Nv12FrameConverter {
    width: usize,
    height: usize,
    source_width: usize,
    matrix: Nv12ColorMatrix,
    columns: Vec<usize>,
    buffer: Vec<u8>,
}

impl Nv12FrameConverter {
    /// Create a reusable NV12 converter for even output dimensions `(width, height)`.
    pub fn new(width: u32, height: u32, matrix: Nv12ColorMatrix) -> ShowcaseResult<Self> {
        let (width, height) = (width as usize, height as usize);
        if width == 0 || height == 0 || !width.is_multiple_of(2) || !height.is_multiple_of(2) {
            return Err(capture_error(
                "NV12 converter requires non-zero even width and height",
            ));
        }
        let total = width
            .checked_mul(height)
            .and_then(|y| y.checked_add(y / 2))
            .ok_or_else(|| capture_error("NV12 output dimensions overflow"))?;
        Ok(Self {
            width,
            height,
            source_width: 0,
            matrix,
            columns: vec![0; width],
            buffer: vec![0; total],
        })
    }

    #[must_use]
    pub const fn dimensions(&self) -> (usize, usize) {
        (self.width, self.height)
    }

    #[must_use]
    pub const fn matrix(&self) -> Nv12ColorMatrix {
        self.matrix
    }

    /// Convert tightly packed BGRA pixels of `size` into the internal NV12 buffer
    /// in a single 2x2-block pass.
    pub fn convert(&mut self, bgra: &[u8], size: (u32, u32)) -> ShowcaseResult<Nv12FrameView<'_>> {
        let (sw, sh) = (size.0 as usize, size.1 as usize);
        let (pixels, tail) = bgra.as_chunks::<4>();
        if sw == 0 || sh == 0 || sw.checked_mul(sh) != Some(pixels.len()) || !tail.is_empty() {
            return Err(capture_error(
                "NV12 conversion frame has invalid BGRA dimensions",
            ));
        }
        let (w, h) = (self.width, self.height);
        if sw != self.source_width {
            for (x, column) in self.columns.iter_mut().enumerate() {
                *column = x * sw / w;
            }
            self.source_width = sw;
        }

        let y_len = w * h;
        let (luma, uv) = self.buffer.split_at_mut(y_len);
        let matrix = self.matrix;
        let workers = if w.saturating_mul(h) >= 512_000 && h >= 8 {
            std::thread::available_parallelism().map_or(1, |n| n.get().clamp(1, 4))
        } else {
            1
        };
        if sw == w && sh == h {
            if workers > 1 {
                convert_unscaled_parallel(pixels, luma, uv, w, h, workers, matrix);
            } else {
                convert_unscaled_band(pixels, luma, uv, w, h / 2, matrix);
            }
        } else {
            if sw != self.source_width {
                for (x, column) in self.columns.iter_mut().enumerate() {
                    *column = x * sw / w;
                }
                self.source_width = sw;
            }
            if workers > 1 {
                convert_scaled_parallel(
                    pixels,
                    luma,
                    uv,
                    &self.columns,
                    sw,
                    sh,
                    w,
                    h,
                    workers,
                    matrix,
                );
            } else {
                convert_scaled_band(
                    pixels,
                    luma,
                    uv,
                    &self.columns,
                    sw,
                    sh,
                    w,
                    h,
                    0,
                    h / 2,
                    matrix,
                );
            }
        }

        let (y_plane, uv_plane) = self.buffer.split_at(y_len);
        Ok(Nv12FrameView {
            width: w,
            height: h,
            y_stride: w,
            uv_stride: w,
            y_plane,
            uv_plane,
            raw: &self.buffer,
        })
    }
}

#[allow(clippy::too_many_arguments)]
fn convert_scaled_parallel(
    pixels: &[[u8; 4]],
    luma: &mut [u8],
    uv: &mut [u8],
    columns: &[usize],
    sw: usize,
    sh: usize,
    w: usize,
    h: usize,
    workers: usize,
    matrix: Nv12ColorMatrix,
) {
    let total_pairs = h / 2;
    let pairs_per_worker = total_pairs.div_ceil(workers).max(1);
    std::thread::scope(|scope| {
        let mut rem_luma = luma;
        let mut rem_uv = uv;
        let mut pair_start = 0usize;
        let mut rem_pairs = total_pairs;
        while rem_pairs > 0 {
            let take_pairs = pairs_per_worker.min(rem_pairs);
            let px_count = take_pairs * 2 * w;
            let uv_count = take_pairs * w;
            let (luma_band, next_luma) = rem_luma.split_at_mut(px_count);
            let (uv_band, next_uv) = rem_uv.split_at_mut(uv_count);
            rem_luma = next_luma;
            rem_uv = next_uv;
            let start = pair_start;
            pair_start += take_pairs;
            rem_pairs -= take_pairs;
            if rem_pairs == 0 {
                convert_scaled_band(
                    pixels, luma_band, uv_band, columns, sw, sh, w, h, start, take_pairs, matrix,
                );
            } else {
                scope.spawn(move || {
                    convert_scaled_band(
                        pixels, luma_band, uv_band, columns, sw, sh, w, h, start, take_pairs,
                        matrix,
                    );
                });
            }
        }
    });
}

#[allow(clippy::too_many_arguments)]
fn convert_scaled_band(
    pixels: &[[u8; 4]],
    luma: &mut [u8],
    uv: &mut [u8],
    columns: &[usize],
    sw: usize,
    sh: usize,
    w: usize,
    h: usize,
    pair_start: usize,
    row_pairs: usize,
    matrix: Nv12ColorMatrix,
) {
    let col_pairs = columns.as_chunks::<2>().0;
    for local_pair in 0..row_pairs {
        let y = (pair_start + local_pair) * 2;
        let top = (y * sh / h) * sw;
        let bottom = ((y + 1) * sh / h) * sw;
        let row0 = &pixels[top..top + sw];
        let row1 = &pixels[bottom..bottom + sw];
        let (y0, y1) = luma[local_pair * 2 * w..(local_pair + 1) * 2 * w].split_at_mut(w);
        let uv_row = &mut uv[local_pair * w..(local_pair + 1) * w];
        for (i, pair) in col_pairs.iter().enumerate() {
            let a = row0[pair[0]];
            let b = row0[pair[1]];
            let c = row1[pair[0]];
            let d = row1[pair[1]];
            let x = i * 2;
            y0[x] = luma_of(a, matrix);
            y0[x + 1] = luma_of(b, matrix);
            y1[x] = luma_of(c, matrix);
            y1[x + 1] = luma_of(d, matrix);

            let red = i32::from(a[2]) + i32::from(b[2]) + i32::from(c[2]) + i32::from(d[2]);
            let green = i32::from(a[1]) + i32::from(b[1]) + i32::from(c[1]) + i32::from(d[1]);
            let blue = i32::from(a[0]) + i32::from(b[0]) + i32::from(c[0]) + i32::from(d[0]);
            let (u, v) = chroma_of_sum4(red, green, blue, matrix);
            uv_row[x] = u;
            uv_row[x + 1] = v;
        }
    }
}

fn convert_unscaled_parallel(
    pixels: &[[u8; 4]],
    luma: &mut [u8],
    uv: &mut [u8],
    w: usize,
    h: usize,
    workers: usize,
    matrix: Nv12ColorMatrix,
) {
    let total_pairs = h / 2;
    let pairs_per_worker = total_pairs.div_ceil(workers).max(1);
    std::thread::scope(|scope| {
        let mut rem_pixels = pixels;
        let mut rem_luma = luma;
        let mut rem_uv = uv;
        let mut rem_pairs = total_pairs;
        while rem_pairs > 0 {
            let take_pairs = pairs_per_worker.min(rem_pairs);
            let px_count = take_pairs * 2 * w;
            let uv_count = take_pairs * w;
            let (px_band, next_px) = rem_pixels.split_at(px_count);
            let (luma_band, next_luma) = rem_luma.split_at_mut(px_count);
            let (uv_band, next_uv) = rem_uv.split_at_mut(uv_count);
            rem_pixels = next_px;
            rem_luma = next_luma;
            rem_uv = next_uv;
            rem_pairs -= take_pairs;
            if rem_pairs == 0 {
                convert_unscaled_band(px_band, luma_band, uv_band, w, take_pairs, matrix);
            } else {
                scope.spawn(move || {
                    convert_unscaled_band(px_band, luma_band, uv_band, w, take_pairs, matrix);
                });
            }
        }
    });
}

fn convert_unscaled_band(
    pixels: &[[u8; 4]],
    luma: &mut [u8],
    uv: &mut [u8],
    w: usize,
    row_pairs: usize,
    matrix: Nv12ColorMatrix,
) {
    for pair_idx in 0..row_pairs {
        let y = pair_idx * 2;
        let row0 = &pixels[y * w..(y + 1) * w];
        let row1 = &pixels[(y + 1) * w..(y + 2) * w];
        let (y0, y1) = luma[y * w..(y + 2) * w].split_at_mut(w);
        let uv_row = &mut uv[pair_idx * w..(pair_idx + 1) * w];
        let (r0_pairs, _) = row0.as_chunks::<2>();
        let (r1_pairs, _) = row1.as_chunks::<2>();
        let (y0_pairs, _) = y0.as_chunks_mut::<2>();
        let (y1_pairs, _) = y1.as_chunks_mut::<2>();
        let (uv_pairs, _) = uv_row.as_chunks_mut::<2>();
        for ((((&[a, b], &[c, d]), dst_y0), dst_y1), dst_uv) in r0_pairs
            .iter()
            .zip(r1_pairs.iter())
            .zip(y0_pairs.iter_mut())
            .zip(y1_pairs.iter_mut())
            .zip(uv_pairs.iter_mut())
        {
            dst_y0[0] = luma_of(a, matrix);
            dst_y0[1] = luma_of(b, matrix);
            dst_y1[0] = luma_of(c, matrix);
            dst_y1[1] = luma_of(d, matrix);
            let red = i32::from(a[2]) + i32::from(b[2]) + i32::from(c[2]) + i32::from(d[2]);
            let green = i32::from(a[1]) + i32::from(b[1]) + i32::from(c[1]) + i32::from(d[1]);
            let blue = i32::from(a[0]) + i32::from(b[0]) + i32::from(c[0]) + i32::from(d[0]);
            let (u, v) = chroma_of_sum4(red, green, blue, matrix);
            dst_uv[0] = u;
            dst_uv[1] = v;
        }
    }
}

#[inline]
fn luma_of([b, g, r, _]: [u8; 4], matrix: Nv12ColorMatrix) -> u8 {
    let y = match matrix {
        Nv12ColorMatrix::Bt601 => 66 * i32::from(r) + 129 * i32::from(g) + 25 * i32::from(b),
        Nv12ColorMatrix::Bt709 => 47 * i32::from(r) + 157 * i32::from(g) + 16 * i32::from(b),
    };
    (((y + 128) >> 8) + 16).clamp(16, 235) as u8
}

#[inline]
fn chroma_of_sum4(red: i32, green: i32, blue: i32, matrix: Nv12ColorMatrix) -> (u8, u8) {
    let (u, v) = match matrix {
        Nv12ColorMatrix::Bt601 => (
            128 + ((112 * blue - 38 * red - 74 * green + 512) >> 10),
            128 + ((112 * red - 94 * green - 18 * blue + 512) >> 10),
        ),
        Nv12ColorMatrix::Bt709 => (
            128 + ((112 * blue - 26 * red - 86 * green + 512) >> 10),
            128 + ((112 * red - 102 * green - 10 * blue + 512) >> 10),
        ),
    };
    (u.clamp(16, 240) as u8, v.clamp(16, 240) as u8)
}

#[cfg(test)]
mod tests;
