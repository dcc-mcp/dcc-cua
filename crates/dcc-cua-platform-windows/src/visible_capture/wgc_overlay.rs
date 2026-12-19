//! A mask for a fresh, independently attributed HWND frame only. No desktop
//! crop, keyboard proof or input fence may consume this as visibility evidence.
use super::{
    ExactWindowPixelEvidence, HWND, ThreadDpiAwarenessGuard, VisibleWindowCaptureReason,
    enumerate_target_roots, physical_root_bounds, physical_window_rect, pointer_route,
    root_occlusion_regions, validate_exact_window_owner,
};
use crate::occlusion::{intersection, redact_bgra, subtract_rect};

#[derive(Debug, PartialEq, Eq)]
struct Cover {
    handle: u64,
    bounds: [i32; 4],
    // PID and thread for a proven passive root. None always requires masking.
    passive_owner: Option<(u32, u32)>,
}

/// One bounded Z-order sample. Compare the complete stack across the WGC read,
/// including duplicate bounds and transparent layers over smaller real panels.
#[derive(Debug, PartialEq, Eq)]
pub struct WgcOverlayMask {
    target: ExactWindowPixelEvidence,
    covers: Vec<Cover>,
}

impl WgcOverlayMask {
    pub fn sample(target: &ExactWindowPixelEvidence) -> Option<Self> {
        if !target
            .visibility_failure
            .is_some_and(|failure| failure.reason == VisibleWindowCaptureReason::RootOverlap)
        {
            return None;
        }
        let _dpi = ThreadDpiAwarenessGuard::per_monitor_v2().ok()?;
        validate_exact_window_owner(target.process_id, target.window_handle).ok()?;
        let hwnd = HWND(target.window_handle as usize as *mut _);
        let rect = physical_window_rect(hwnd).ok()?;
        if physical_root_bounds(rect)? != target.visible_bounds {
            return None;
        }
        let (roots, _) = unsafe { enumerate_target_roots(hwnd, rect, false) };
        Self::from_roots(target, &roots.ok()?, |handle| {
            pointer_route::passive_root(handle, target.process_id).ok()
        })
    }

    fn from_roots(
        target: &ExactWindowPixelEvidence,
        roots: &[(u64, [i32; 4], bool)],
        mut inspect: impl FnMut(u64) -> Option<(u32, u32)>,
    ) -> Option<Self> {
        // Require the original complete traversal and exact physical geometry.
        let bounds = target.visible_bounds;
        root_occlusion_regions(target.window_handle, bounds, roots).ok()?;
        let mut covers = Vec::new();
        for &(handle, rect, visible) in roots {
            if handle == target.window_handle {
                break;
            }
            if visible && intersection(bounds, rect).is_some() {
                covers.push(Cover {
                    handle,
                    bounds: rect,
                    passive_owner: inspect(handle),
                });
            }
        }
        covers
            .iter()
            .any(|c| c.passive_owner.is_some())
            .then_some(Self {
                target: *target,
                covers,
            })
    }

    /// Use only after validating this frame's native identity, DPI and WGC
    /// source rectangle. Discard the frame if the proof or coverage changes.
    pub fn finish(
        self,
        after: &ExactWindowPixelEvidence,
        source: [i32; 4],
        pixels: &mut [u8],
    ) -> Result<Vec<[i32; 4]>, &'static str> {
        self.apply(Self::sample(after), source, pixels)
    }

    fn apply(
        self,
        current: Option<Self>,
        source: [i32; 4],
        pixels: &mut [u8],
    ) -> Result<Vec<[i32; 4]>, &'static str> {
        if current.as_ref() != Some(&self) {
            return Err("the overlapping window stack or transparency changed during WGC capture");
        }
        let visible = self.target.visible_bounds;
        if intersection(source, visible) != Some(visible) {
            return Err("the HWND frame does not contain the proven physical target bounds");
        }
        // A Win32-sized WGC frame can extend beyond the DWM visible bounds.
        let mut masks = subtract_rect(source, visible);
        for cover in self.covers {
            if cover.passive_owner.is_none() {
                masks.push(intersection(visible, cover.bounds).ok_or("invalid overlay bounds")?);
            }
        }
        masks.sort_unstable();
        masks.dedup();
        if !masks.is_empty() && !redact_bgra(pixels, source, &masks)? {
            return Err("the remaining overlapping roots cover the entire target");
        }
        Ok(masks)
    }
}

#[cfg(test)]
mod tests;
