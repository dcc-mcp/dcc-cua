//! Local-only recognition of a manually confirmed application-list patch.
//! The caller never receives a framebuffer, text or actionable evidence.
use super::*;
use crate::{
    occlusion, visible_capture,
    workbench_ocr::{self, RecognitionError},
};
use dcc_cua_protocol::guide::RegionBounds as Bounds;
use windows_sys::Win32::{
    Foundation::{POINT, RECT as WinRect},
    Graphics::Gdi::ClientToScreen,
    UI::WindowsAndMessaging::*,
};
pub(super) mod capture;
pub(super) mod protection;

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Layout {
    client: Bounds,
    pub safe_bounds: Bounds,
    pub candidate_bounds: Option<Bounds>,
}

#[derive(PartialEq, Eq, Debug)]
pub enum Outcome {
    Hint(Bounds),
    Missing,
    Ambiguous,
    Unavailable,
    Refused,
}

pub(super) fn rect(b: Bounds) -> [i32; 4] {
    [b.x, b.y, b.width, b.height]
}
pub(super) fn bounds([x, y, width, height]: [i32; 4]) -> Bounds {
    Bounds {
        x,
        y,
        width,
        height,
    }
}
fn valid(b: Bounds) -> bool {
    b.width > 0
        && b.height > 0
        && b.x.checked_add(b.width).is_some()
        && b.y.checked_add(b.height).is_some()
}
/// Only the fixed interior of the navigation column in the signed layout.
/// Exclude the avatar, window chrome, bottom command bar and conversation pane.
pub(super) fn rail_interior(client: Bounds, dpi: u32) -> Option<Bounds> {
    if !valid(client) || !(96..=384).contains(&dpi) {
        return None;
    }
    let px = |v: i32| (v * dpi as i32 + 95) / 96;
    if client.width < px(740) || client.height < px(560) {
        return None;
    }
    let start = px(104);
    let end = (client.height - px(132)).min(px(720));
    let b = Bounds {
        x: client.x.checked_add(px(6))?,
        y: client.y.checked_add(start)?,
        width: (96 * dpi as i32 / 96) - px(6),
        height: end - start,
    };
    (valid(b) && b.height >= px(280) && hints::contains(rect(client), rect(b))).then_some(b)
}

pub(super) fn inset(client: Bounds, dpi: u32) -> Option<Bounds> {
    if !valid(client) || !(72..=480).contains(&dpi) {
        return None;
    }
    let dip = |units: i32| (units * dpi as i32 + 95) / 96;
    // Outer eligibility envelope only. Never use as the selection itself.
    let left = dip(180).max(client.width / 5);
    let top = dip(128).max(client.height / 6);
    let safe = Bounds {
        x: client.x.checked_add(left)?,
        y: client.y.checked_add(top)?,
        width: client.width - left - dip(16),
        height: client.height - top - dip(48),
    };
    (safe.width >= 64 && safe.height >= 36).then_some(safe)
}

impl Layout {
    fn allows(self, b: Bounds) -> bool {
        valid(b)
            && (32..=4096).contains(&b.width)
            && (12..=4096).contains(&b.height)
            && b.width * b.height <= 1_500_000
            && b != self.safe_bounds
            && hints::contains(rect(self.safe_bounds), rect(b))
            && self
                .candidate_bounds
                .is_none_or(|area| hints::contains(rect(area), rect(b)))
    }
}

pub(super) fn client(state: ExactWindowNativeState) -> Option<Bounds> {
    let hwnd = usize::try_from(state.window_handle).ok()? as windows_sys::Win32::Foundation::HWND;
    if hwnd.is_null()
        || state.process_id == 0
        || state.instance.owner_window_handle != 0
        || !state.foreground
        || !state.visible
        || state.minimized
    {
        return None;
    }
    let mut r = WinRect::default();
    let mut origin = POINT::default();
    // SAFETY: all coordinates are physical and from the bound client only.
    unsafe {
        if GetClientRect(hwnd, &mut r) == 0 || ClientToScreen(hwnd, &mut origin) == 0 {
            return None;
        }
    }
    let b = Bounds {
        x: origin.x,
        y: origin.y,
        width: r.right,
        height: r.bottom,
    };
    if !valid(b) || !hints::contains(state.bounds?, rect(b)) {
        return None;
    }
    Some(b)
}

pub(super) fn same(state: ExactWindowNativeState, active: &dyn Fn() -> bool) -> bool {
    active()
        && state.process_id != 0
        && state.window_handle != 0
        && exact_window_native_state(state.process_id, state.window_handle).ok() == Some(state)
}

pub fn prepare(state: ExactWindowNativeState, active: impl Fn() -> bool) -> Option<Layout> {
    let _dpi = ThreadDpiAwarenessGuard::per_monitor_v2().ok()?;
    if !same(state, &active) {
        return None;
    }
    let client = client(state)?;
    let safe_bounds = inset(client, state.dpi)?;
    let candidate_bounds = protection::inspect(state, safe_bounds, None, &active).ok()?;
    same(state, &active).then_some(Layout {
        client,
        safe_bounds,
        candidate_bounds,
    })
}

pub(crate) fn project(
    selection: Bounds,
    result: Result<Option<[i32; 4]>, RecognitionError>,
) -> Outcome {
    match result {
        Ok(Some([x, y, w, h]))
            if hints::contains([0, 0, selection.width, selection.height], [x, y, w, h])
                && valid(selection) =>
        {
            Outcome::Hint(Bounds {
                x: selection.x + x,
                y: selection.y + y,
                width: w,
                height: h,
            })
        }
        Ok(None) => Outcome::Missing,
        Err(RecognitionError::Ambiguous) => Outcome::Ambiguous,
        Err(RecognitionError::Unavailable) => Outcome::Unavailable,
        _ => Outcome::Refused,
    }
}

pub fn locate(
    state: ExactWindowNativeState,
    prepared: Layout,
    selection: Bounds,
    active: impl Fn() -> bool,
) -> Outcome {
    if !prepared.allows(selection) {
        return Outcome::Refused;
    }
    let Ok(_dpi) = ThreadDpiAwarenessGuard::per_monitor_v2() else {
        return Outcome::Refused;
    };
    let current = || {
        same(state, &active)
            && client(state) == Some(prepared.client)
            && protection::clear(state, selection)
    };
    if !current()
        || protection::inspect(state, prepared.safe_bounds, Some(selection), &active)
            != Ok(prepared.candidate_bounds)
        || !current()
    {
        return Outcome::Refused;
    }
    let Some(memory) = capture::read(state, prepared.client, selection, &current) else {
        return Outcome::Refused;
    };
    if !current()
        || protection::inspect(state, prepared.safe_bounds, Some(selection), &active)
            != Ok(prepared.candidate_bounds)
        || !current()
    {
        return Outcome::Refused;
    }
    let result =
        workbench_ocr::recognize_bot(&memory, selection.width as u32, selection.height as u32);
    drop(memory);
    if !current() {
        return Outcome::Refused;
    }
    project(selection, result)
}

#[cfg(test)]
mod tests;
