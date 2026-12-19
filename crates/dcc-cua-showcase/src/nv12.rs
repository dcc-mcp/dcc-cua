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
        for y in (0..h).step_by(2) {
            let top = (y * sh / h) * sw;
            let bottom = ((y + 1) * sh / h) * sw;
            let row0 = &pixels[top..top + sw];
            let row1 = &pixels[bottom..bottom + sw];
            let (y0, y1) = luma[y * w..(y + 2) * w].split_at_mut(w);
            let uv_row = &mut uv[(y / 2) * w..(y / 2 + 1) * w];
            for (i, pair) in self.columns.as_chunks::<2>().0.iter().enumerate() {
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
