//! One pass from the bounded BGRA window to the encoder's planar 4:2:0 input.
//! Keep the existing nearest-neighbour pixel locations and OpenH264 coefficients.
use super::{ShowcaseResult, capture_error};
use openh264::formats::YUVSlices;

pub(super) struct FrameConverter {
    width: usize,
    height: usize,
    source_width: usize,
    columns: Vec<usize>,
    planes: Vec<u8>,
}

impl FrameConverter {
    /// The recorder has already bounded both even dimensions in fit_dimensions.
    pub(super) fn new(width: u32, height: u32) -> Self {
        let (width, height) = (width as usize, height as usize);
        Self {
            width,
            height,
            source_width: 0,
            columns: vec![0; width],
            planes: vec![0; width * height * 3 / 2],
        }
    }

    pub(super) fn convert(
        &mut self,
        bgra: &[u8],
        size: (u32, u32),
    ) -> ShowcaseResult<YUVSlices<'_>> {
        let (sw, sh) = (size.0 as usize, size.1 as usize);
        let (pixels, tail) = bgra.as_chunks::<4>();
        if sw == 0 || sh == 0 || sw.checked_mul(sh) != Some(pixels.len()) || !tail.is_empty() {
            return Err(capture_error("recording frame has invalid BGRA dimensions"));
        }
        let (w, h) = (self.width, self.height);
        let (luma, chroma) = self.planes.split_at_mut(w * h);
        let (u, v) = chroma.split_at_mut(w * h / 4);
        if sw == w && sh == h {
            // Unscaled 1:1 fast path: iterate contiguous 2-pixel chunks directly
            // without column-table indirection or per-pixel bounds checks.
            let chroma_row = w / 2;
            for y in (0..h).step_by(2) {
                let row0 = &pixels[y * w..(y + 1) * w];
                let row1 = &pixels[(y + 1) * w..(y + 2) * w];
                let (y0, y1) = luma[y * w..(y + 2) * w].split_at_mut(w);
                let uv_base = (y / 2) * chroma_row;
                let u_row = &mut u[uv_base..uv_base + chroma_row];
                let v_row = &mut v[uv_base..uv_base + chroma_row];
                let (r0_pairs, _) = row0.as_chunks::<2>();
                let (r1_pairs, _) = row1.as_chunks::<2>();
                let (y0_pairs, _) = y0.as_chunks_mut::<2>();
                let (y1_pairs, _) = y1.as_chunks_mut::<2>();
                for (((((&[a, b], &[c, d]), dst_y0), dst_y1), dst_u), dst_v) in r0_pairs
                    .iter()
                    .zip(r1_pairs.iter())
                    .zip(y0_pairs.iter_mut())
                    .zip(y1_pairs.iter_mut())
                    .zip(u_row.iter_mut())
                    .zip(v_row.iter_mut())
                {
                    dst_y0[0] = brightness(a);
                    dst_y0[1] = brightness(b);
                    dst_y1[0] = brightness(c);
                    dst_y1[1] = brightness(d);
                    let blue =
                        i32::from(a[0]) + i32::from(b[0]) + i32::from(c[0]) + i32::from(d[0]);
                    let green =
                        i32::from(a[1]) + i32::from(b[1]) + i32::from(c[1]) + i32::from(d[1]);
                    let red = i32::from(a[2]) + i32::from(b[2]) + i32::from(c[2]) + i32::from(d[2]);
                    *dst_u = (128 + ((112 * blue - 38 * red - 74 * green) >> 10)) as u8;
                    *dst_v = (128 + ((112 * red - 94 * green - 18 * blue) >> 10)) as u8;
                }
            }
            return Ok(YUVSlices::new((luma, u, v), (w, h), (w, w / 2, w / 2)));
        }
        if sw != self.source_width {
            for (x, column) in self.columns.iter_mut().enumerate() {
                *column = x * sw / w;
            }
            self.source_width = sw;
        }
        for y in (0..h).step_by(2) {
            let top = (y * sh / h) * sw;
            let bottom = ((y + 1) * sh / h) * sw;
            let row0 = &pixels[top..top + sw];
            let row1 = &pixels[bottom..bottom + sw];
            let (y0, y1) = luma[y * w..(y + 2) * w].split_at_mut(w);
            for (i, pair) in self.columns.as_chunks::<2>().0.iter().enumerate() {
                let a = row0[pair[0]];
                let b = row0[pair[1]];
                let c = row1[pair[0]];
                let d = row1[pair[1]];
                let x = i * 2;
                y0[x] = brightness(a);
                y0[x + 1] = brightness(b);
                y1[x] = brightness(c);
                y1[x + 1] = brightness(d);
                // Divide by four only after applying the matrix. Premature
                // rounding of the average changes fine foliage and text edges.
                let sum = |n: usize| {
                    i32::from(a[n]) + i32::from(b[n]) + i32::from(c[n]) + i32::from(d[n])
                };
                let (red, green, blue) = (sum(2), sum(1), sum(0));
                let dst = y * w / 4 + i;
                u[dst] = (128 + ((112 * blue - 38 * red - 74 * green) >> 10)) as u8;
                v[dst] = (128 + ((112 * red - 94 * green - 18 * blue) >> 10)) as u8;
            }
        }
        Ok(YUVSlices::new((luma, u, v), (w, h), (w, w / 2, w / 2)))
    }
}

fn brightness([b, g, r, _]: [u8; 4]) -> u8 {
    let y = 66 * u16::from(r) + 129 * u16::from(g) + 25 * u16::from(b);
    ((y >> 8) + 16) as u8
}
