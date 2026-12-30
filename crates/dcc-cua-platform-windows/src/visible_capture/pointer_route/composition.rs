//! Local comparison for input only. A nonredirected visual tree may have
//! WS_EX_TRANSPARENT and still paint over the control. Never publish the
//! desktop sample or relax a redaction because a comparison succeeded.
use super::super::{
    CompositedRoots, ExactWindowPixelEvidence, RootPurpose, bitblt_desktop_region_sync,
    capture_error, enumerate_roots, exact_window_instance_evidence, exact_window_pixel_evidence,
    physical_window_rect, run_bounded_visible_capture,
};
use super::{Layer, Proof, Root, inspect_root, rects_overlap};
use crate::{NativeWindowGeometry, SnapshotDevice, resolve_exact_wgc_geometry};
use std::time::Duration;
use windows::Win32::Foundation::{HWND, RECT};
use zeroize::Zeroizing;

const RADIUS: i32 = 16;
const COLD_DEVICE_BUDGET: Duration = Duration::from_millis(1800);
const WARM_DEVICE_BUDGET: Duration = Duration::from_millis(450);
const REFUSAL: &str = "The visual content at the pointer could not be verified under an overlay.";
type Rect = [i32; 4];
type Point = (i32, i32);

fn sample_bounds(points: &[Point], target: Rect) -> Option<Rect> {
    if !(1..=201).contains(&points.len()) {
        return None;
    }
    let mut min = (i32::MAX, i32::MAX);
    let mut max = (i32::MIN, i32::MIN);
    for &(x, y) in points {
        min = (min.0.min(x), min.1.min(y));
        max = (max.0.max(x), max.1.max(y));
    }
    // A small neighborhood must be completely inside the authorized window.
    // Bound the single scratch bitmap even for a widely spaced drag path.
    let x = min.0.checked_sub(RADIUS)?;
    let y = min.1.checked_sub(RADIUS)?;
    let w = max.0.checked_add(RADIUS + 1)?.checked_sub(x)?;
    let h = max.1.checked_add(RADIUS + 1)?.checked_sub(y)?;
    let crop = [x, y, w, h];
    (i64::from(w) * i64::from(h) <= 2_097_152
        && crate::occlusion::intersection(target, crop) == Some(crop))
    .then_some(crop)
}

fn row(pixels: &[u8], rect: Rect, x: i32, y: i32, width: usize) -> Option<&[u8]> {
    let [left, top, w, h] = rect;
    let dx = x.checked_sub(left)?;
    let dy = y.checked_sub(top)?;
    if !(0..w).contains(&dx) || !(0..h).contains(&dy) || width > (w - dx) as usize {
        return None;
    }
    let offset = usize::try_from(i64::from(dy) * i64::from(w) + i64::from(dx))
        .ok()?
        .checked_mul(4)?;
    pixels.get(offset..offset.checked_add(width.checked_mul(4)?)?)
}

fn matches(points: &[Point], target: (&[u8], Rect), desktop: (&[u8], Rect)) -> bool {
    let Some(expected) = sample_bounds(points, target.1) else {
        return false;
    };
    if expected != desktop.1 {
        return false;
    }
    let width = (RADIUS * 2 + 1) as usize;
    points.iter().all(|&(x, y)| {
        let mut first = None;
        let mut has_detail = false;
        for py in y - RADIUS..=y + RADIUS {
            let Some(a) = row(target.0, target.1, x - RADIUS, py, width) else {
                return false;
            };
            let Some(b) = row(desktop.0, desktop.1, x - RADIUS, py, width) else {
                return false;
            };
            for (local, screen) in a.as_chunks::<4>().0.iter().zip(b.as_chunks::<4>().0) {
                // GDI's fourth byte is undefined. WGC must supply opaque,
                // non-uniform target content, including the exact hit pixel.
                if local[3] != 255 || local[..3] != screen[..3] {
                    return false;
                }
                let reference = *first.get_or_insert(&local[..3]);
                has_detail |= reference != &local[..3];
            }
        }
        has_detail
    })
}

#[derive(Debug, PartialEq, Eq)]
struct Cover {
    handle: u64,
    rect: Rect,
    root: Root,
    instance: crate::visible_capture::ExactWindowPixelInstanceEvidence,
}

fn neighborhoods(points: &[Point], crop: Rect) -> Option<Vec<Rect>> {
    let side = RADIUS * 2 + 1;
    points
        .iter()
        .map(|&(x, y)| {
            let region = [x.checked_sub(RADIUS)?, y.checked_sub(RADIUS)?, side, side];
            (crate::occlusion::intersection(crop, region) == Some(region)).then_some(region)
        })
        .collect()
}

fn touches_route(samples: &[Rect], rect: Rect) -> bool {
    samples.iter().any(|&sample| rects_overlap(sample, rect))
}

fn stack(
    target: &ExactWindowPixelEvidence,
    samples: &[Rect],
    roots: &CompositedRoots,
) -> Option<Vec<Cover>> {
    let mut covers = Vec::new();
    for &(handle, rect, visible) in roots {
        if handle == target.window_handle {
            return (visible
                && rect == target.visible_bounds
                && covers
                    .iter()
                    .any(|c: &Cover| c.root.layer == Layer::NeedsPixelComparison))
            .then_some(covers);
        }
        if visible && touches_route(samples, rect) {
            let root = inspect_root(handle, target.process_id, Proof::Pointer).ok()?;
            let instance = exact_window_instance_evidence(root.pid, handle).ok()?;
            if root.thread != instance.window_thread_id {
                return None;
            }
            covers.push(Cover {
                handle,
                rect,
                root,
                instance,
            });
        }
    }
    None
}

fn geometry(target: &ExactWindowPixelEvidence) -> NativeWindowGeometry {
    NativeWindowGeometry {
        win32_bounds: target.bounds,
        dwm_bounds: Some(target.visible_bounds),
        dpi: target.dpi,
    }
}

pub(super) fn verify(
    target: &ExactWindowPixelEvidence,
    roots: &CompositedRoots,
    points: &[Point],
    device: &mut Option<SnapshotDevice>,
) -> Result<(), &'static str> {
    let crop = sample_bounds(points, target.visible_bounds).ok_or(REFUSAL)?;
    let samples = neighborhoods(points, crop).ok_or(REFUSAL)?;
    let before = stack(target, &samples, roots).ok_or(REFUSAL)?;
    let target = *target;
    // Cold GPU creation can exceed the normal mutation deadline. Reuse only
    // the graphics device within one transaction. A fresh frame is mandatory.
    let budget = if device.is_none() {
        COLD_DEVICE_BUDGET
    } else {
        WARM_DEVICE_BUDGET
    };
    let device = device.get_or_insert_default().clone();
    let points = points.to_vec();
    // Only a boolean crosses this bounded worker. Never return pixels through
    // capture, diagnostics, traces or an observation token.
    run_bounded_visible_capture(budget, move || {
        let fail = || capture_error(REFUSAL);
        let (pid, window) = (target.process_id, target.window_handle);
        let frame = device
            .capture(pid, window, Duration::from_millis(250))
            .map_err(|_| fail())?;
        let pixels = Zeroizing::new(frame.bgra);
        let [left, top, width, height] = crop;
        let rect = RECT {
            left,
            top,
            right: left + width,
            bottom: top + height,
        };
        let display = bitblt_desktop_region_sync(pid, window, rect, Vec::new(), Some(&samples))?;
        let screen = Zeroizing::new(display.bgra);
        let after = exact_window_pixel_evidence(pid, window)?;
        if after != target || display.bounds != crop {
            return Err(fail());
        }
        let source = resolve_exact_wgc_geometry(
            geometry(&target),
            geometry(&after),
            frame.geometry,
            pixels.len(),
        )
        .map_err(|_| fail())?
        .source_rect;
        if !matches(&points, (&pixels, source), (&screen, crop)) {
            return Err(fail());
        }
        let hwnd = HWND(window as usize as *mut _);
        let bounds = physical_window_rect(hwnd)?;
        // SAFETY: this is a read-only traversal with the same coverage policy
        // and physical DPI context as the preflight sample.
        let fresh = unsafe { enumerate_roots(hwnd, bounds, false, RootPurpose::Coverage) }.result?;
        if stack(&after, &samples, &fresh).as_ref() != Some(&before) {
            return Err(fail());
        }
        Ok(())
    })
    .map_err(|_| REFUSAL)
}

#[cfg(test)]
mod tests;
