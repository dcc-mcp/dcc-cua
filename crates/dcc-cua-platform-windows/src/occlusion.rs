//! Physical desktop rectangles shared by redacted capture and pointer visibility.

fn valid(rect: [i32; 4]) -> bool {
    rect[2] > 0
        && rect[3] > 0
        && rect[0].checked_add(rect[2]).is_some()
        && rect[1].checked_add(rect[3]).is_some()
}

pub(crate) fn intersection(a: [i32; 4], b: [i32; 4]) -> Option<[i32; 4]> {
    if !valid(a) || !valid(b) {
        return None;
    }
    let left = a[0].max(b[0]);
    let top = a[1].max(b[1]);
    let right = (a[0] + a[2]).min(b[0] + b[2]);
    let bottom = (a[1] + a[3]).min(b[1] + b[3]);
    (right > left && bottom > top).then(|| [left, top, right - left, bottom - top])
}

pub(crate) fn subtract_rect(rect: [i32; 4], cut: [i32; 4]) -> Vec<[i32; 4]> {
    if !valid(rect) {
        return Vec::new();
    }
    let Some(overlap) = intersection(rect, cut) else {
        return vec![rect];
    };
    let rect_left = rect[0];
    let rect_top = rect[1];
    let rect_right = rect[0] + rect[2];
    let rect_bottom = rect[1] + rect[3];
    let ov_left = overlap[0];
    let ov_top = overlap[1];
    let ov_right = overlap[0] + overlap[2];
    let ov_bottom = overlap[1] + overlap[3];

    let mut strips = Vec::with_capacity(4);
    if ov_top > rect_top {
        strips.push([rect_left, rect_top, rect[2], ov_top - rect_top]);
    }
    if ov_bottom < rect_bottom {
        strips.push([rect_left, ov_bottom, rect[2], rect_bottom - ov_bottom]);
    }
    if ov_left > rect_left {
        strips.push([rect_left, ov_top, ov_left - rect_left, overlap[3]]);
    }
    if ov_right < rect_right {
        strips.push([ov_right, ov_top, rect_right - ov_right, overlap[3]]);
    }
    strips
}

pub(crate) fn subtract_rects(base: [i32; 4], cuts: &[[i32; 4]]) -> Vec<[i32; 4]> {
    if !valid(base) {
        return Vec::new();
    }
    let mut remaining = vec![base];
    for &cut in cuts {
        if !valid(cut) {
            continue;
        }
        remaining = remaining
            .into_iter()
            .flat_map(|rect| subtract_rect(rect, cut))
            .collect();
        if remaining.is_empty() {
            break;
        }
    }
    remaining
}

pub(crate) fn point_visible(point: (i32, i32), bounds: [i32; 4], redactions: &[[i32; 4]]) -> bool {
    let contains = |r: [i32; 4]| {
        valid(r)
            && point.0 >= r[0]
            && point.1 >= r[1]
            && point.0 < r[0] + r[2]
            && point.1 < r[1] + r[3]
    };
    contains(bounds) && redactions.iter().all(|r| valid(*r) && !contains(*r))
}

/// Returns whether any target pixels remain. Covered pixels are never published.
pub(crate) fn redact_bgra(
    pixels: &mut [u8],
    bounds: [i32; 4],
    redactions: &[[i32; 4]],
) -> Result<bool, &'static str> {
    if !valid(bounds) || redactions.iter().any(|r| !valid(*r)) {
        return Err("invalid redaction rectangle");
    }
    let width = bounds[2] as usize;
    let height = bounds[3] as usize;
    if width.checked_mul(height).and_then(|n| n.checked_mul(4)) != Some(pixels.len()) {
        return Err("redaction buffer does not match its physical bounds");
    }
    let mut visible = false;
    for y in 0..height {
        let physical_y = bounds[1] + y as i32;
        let mut spans: Vec<_> = redactions
            .iter()
            .filter_map(|r| intersection(bounds, *r))
            .filter(|r| physical_y >= r[1] && physical_y < r[1] + r[3])
            .map(|r| {
                (
                    (r[0] - bounds[0]) as usize,
                    (r[0] - bounds[0] + r[2]) as usize,
                )
            })
            .collect();
        spans.sort_unstable();
        let mut covered = 0;
        let mut end = 0;
        for (start, next) in spans {
            let start = start.max(end);
            if next > start {
                for pixel in pixels[(y * width + start) * 4..(y * width + next) * 4]
                    .as_chunks_mut::<4>()
                    .0
                {
                    pixel.copy_from_slice(&[0, 0, 0, 255]);
                }
                covered += next - start;
                end = next;
            }
        }
        visible |= covered < width;
    }
    Ok(visible)
}

#[cfg(test)]
mod tests;
