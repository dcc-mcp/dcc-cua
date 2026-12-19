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
            // without column-table indirection or per-pixel bounds checks. Split
            // large frames into disjoint even-aligned row bands across scoped
            // threads so high-DPI showcase capture stays ahead of 30 fps.
            let workers = if w.saturating_mul(h) >= 512_000 && h >= 8 {
                std::thread::available_parallelism().map_or(1, |n| n.get().clamp(1, 4))
            } else {
                1
            };
            if workers > 1 {
                convert_unscaled_parallel(pixels, luma, u, v, w, h, workers);
            } else {
                convert_unscaled_band(pixels, luma, u, v, w, h / 2);
            }
            return Ok(YUVSlices::new((luma, u, v), (w, h), (w, w / 2, w / 2)));
        }
        if sw != self.source_width {
            for (x, column) in self.columns.iter_mut().enumerate() {
                *column = x * sw / w;
            }
            self.source_width = sw;
        }
        let workers = if w.saturating_mul(h) >= 512_000 && h >= 8 {
            std::thread::available_parallelism().map_or(1, |n| n.get().clamp(1, 4))
        } else {
            1
        };
        if workers > 1 {
            convert_scaled_parallel(pixels, luma, u, v, &self.columns, sw, sh, w, h, workers);
        } else {
            convert_scaled_band(pixels, luma, u, v, &self.columns, sw, sh, w, h, 0, h / 2);
        }
        Ok(YUVSlices::new((luma, u, v), (w, h), (w, w / 2, w / 2)))
    }
}

#[allow(clippy::too_many_arguments)]
fn convert_scaled_parallel(
    pixels: &[[u8; 4]],
    luma: &mut [u8],
    u: &mut [u8],
    v: &mut [u8],
    columns: &[usize],
    sw: usize,
    sh: usize,
    w: usize,
    h: usize,
    workers: usize,
) {
    let total_pairs = h / 2;
    let pairs_per_worker = total_pairs.div_ceil(workers).max(1);
    let chroma_row = w / 2;
    std::thread::scope(|scope| {
        let mut rem_luma = luma;
        let mut rem_u = u;
        let mut rem_v = v;
        let mut pair_start = 0usize;
        let mut rem_pairs = total_pairs;
        while rem_pairs > 0 {
            let take_pairs = pairs_per_worker.min(rem_pairs);
            let px_count = take_pairs * 2 * w;
            let uv_count = take_pairs * chroma_row;
            let (luma_band, next_luma) = rem_luma.split_at_mut(px_count);
            let (u_band, next_u) = rem_u.split_at_mut(uv_count);
            let (v_band, next_v) = rem_v.split_at_mut(uv_count);
            rem_luma = next_luma;
            rem_u = next_u;
            rem_v = next_v;
            let start = pair_start;
            pair_start += take_pairs;
            rem_pairs -= take_pairs;
            if rem_pairs == 0 {
                convert_scaled_band(
                    pixels, luma_band, u_band, v_band, columns, sw, sh, w, h, start, take_pairs,
                );
            } else {
                scope.spawn(move || {
                    convert_scaled_band(
                        pixels, luma_band, u_band, v_band, columns, sw, sh, w, h, start, take_pairs,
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
    u: &mut [u8],
    v: &mut [u8],
    columns: &[usize],
    sw: usize,
    sh: usize,
    w: usize,
    h: usize,
    pair_start: usize,
    row_pairs: usize,
) {
    let chroma_row = w / 2;
    let col_pairs = columns.as_chunks::<2>().0;
    for local_pair in 0..row_pairs {
        let y = (pair_start + local_pair) * 2;
        let top = (y * sh / h) * sw;
        let bottom = ((y + 1) * sh / h) * sw;
        let row0 = &pixels[top..top + sw];
        let row1 = &pixels[bottom..bottom + sw];
        let (y0, y1) = luma[local_pair * 2 * w..(local_pair + 1) * 2 * w].split_at_mut(w);
        let uv_base = local_pair * chroma_row;
        let u_row = &mut u[uv_base..uv_base + chroma_row];
        let v_row = &mut v[uv_base..uv_base + chroma_row];
        for (i, pair) in col_pairs.iter().enumerate() {
            let a = row0[pair[0]];
            let b = row0[pair[1]];
            let c = row1[pair[0]];
            let d = row1[pair[1]];
            let x = i * 2;
            y0[x] = brightness(a);
            y0[x + 1] = brightness(b);
            y1[x] = brightness(c);
            y1[x + 1] = brightness(d);
            let sum =
                |n: usize| i32::from(a[n]) + i32::from(b[n]) + i32::from(c[n]) + i32::from(d[n]);
            let (red, green, blue) = (sum(2), sum(1), sum(0));
            u_row[i] = (128 + ((112 * blue - 38 * red - 74 * green) >> 10)) as u8;
            v_row[i] = (128 + ((112 * red - 94 * green - 18 * blue) >> 10)) as u8;
        }
    }
}

fn convert_unscaled_parallel(
    pixels: &[[u8; 4]],
    luma: &mut [u8],
    u: &mut [u8],
    v: &mut [u8],
    w: usize,
    h: usize,
    workers: usize,
) {
    let total_pairs = h / 2;
    let pairs_per_worker = total_pairs.div_ceil(workers).max(1);
    let chroma_row = w / 2;
    std::thread::scope(|scope| {
        let mut rem_pixels = pixels;
        let mut rem_luma = luma;
        let mut rem_u = u;
        let mut rem_v = v;
        let mut rem_pairs = total_pairs;
        while rem_pairs > 0 {
            let take_pairs = pairs_per_worker.min(rem_pairs);
            let px_count = take_pairs * 2 * w;
            let uv_count = take_pairs * chroma_row;
            let (px_band, next_px) = rem_pixels.split_at(px_count);
            let (luma_band, next_luma) = rem_luma.split_at_mut(px_count);
            let (u_band, next_u) = rem_u.split_at_mut(uv_count);
            let (v_band, next_v) = rem_v.split_at_mut(uv_count);
            rem_pixels = next_px;
            rem_luma = next_luma;
            rem_u = next_u;
            rem_v = next_v;
            rem_pairs -= take_pairs;
            if rem_pairs == 0 {
                // Run final band on the calling thread to avoid spawning an extra worker.
                convert_unscaled_band(px_band, luma_band, u_band, v_band, w, take_pairs);
            } else {
                scope.spawn(move || {
                    convert_unscaled_band(px_band, luma_band, u_band, v_band, w, take_pairs);
                });
            }
        }
    });
}

fn convert_unscaled_band(
    pixels: &[[u8; 4]],
    luma: &mut [u8],
    u: &mut [u8],
    v: &mut [u8],
    w: usize,
    row_pairs: usize,
) {
    let chroma_row = w / 2;
    for pair_idx in 0..row_pairs {
        let y = pair_idx * 2;
        let row0 = &pixels[y * w..(y + 1) * w];
        let row1 = &pixels[(y + 1) * w..(y + 2) * w];
        let (y0, y1) = luma[y * w..(y + 2) * w].split_at_mut(w);
        let uv_base = pair_idx * chroma_row;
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
            let blue = i32::from(a[0]) + i32::from(b[0]) + i32::from(c[0]) + i32::from(d[0]);
            let green = i32::from(a[1]) + i32::from(b[1]) + i32::from(c[1]) + i32::from(d[1]);
            let red = i32::from(a[2]) + i32::from(b[2]) + i32::from(c[2]) + i32::from(d[2]);
            *dst_u = (128 + ((112 * blue - 38 * red - 74 * green) >> 10)) as u8;
            *dst_v = (128 + ((112 * red - 94 * green - 18 * blue) >> 10)) as u8;
        }
    }
}

fn brightness([b, g, r, _]: [u8; 4]) -> u8 {
    let y = 66 * u16::from(r) + 129 * u16::from(g) + 25 * u16::from(b);
    ((y >> 8) + 16) as u8
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parallel_unscaled_conversion_matches_single_band_byte_for_byte() {
        // Odd number of chroma row-pairs (735 pairs = 1470 rows) ensures
        // uneven band division across 4 workers stays exact.
        let (w, h) = (1024, 514);
        let mut bgra = Vec::with_capacity(w * h * 4);
        for y in 0..h {
            for x in 0..w {
                bgra.push(((x * 3 + y * 5) & 0xff) as u8);
                bgra.push(((x * 7 + y * 11) & 0xff) as u8);
                bgra.push(((x * 13 + y * 17) & 0xff) as u8);
                bgra.push(255);
            }
        }
        let (pixels, tail) = bgra.as_chunks::<4>();
        assert!(tail.is_empty());

        let mut seq_luma = vec![0u8; w * h];
        let mut seq_u = vec![0u8; w * h / 4];
        let mut seq_v = vec![0u8; w * h / 4];
        convert_unscaled_band(pixels, &mut seq_luma, &mut seq_u, &mut seq_v, w, h / 2);

        let mut par_luma = vec![0u8; w * h];
        let mut par_u = vec![0u8; w * h / 4];
        let mut par_v = vec![0u8; w * h / 4];
        convert_unscaled_parallel(pixels, &mut par_luma, &mut par_u, &mut par_v, w, h, 4);

        assert_eq!(par_luma, seq_luma);
        assert_eq!(par_u, seq_u);
        assert_eq!(par_v, seq_v);
    }
}
