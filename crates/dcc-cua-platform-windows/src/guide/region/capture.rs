//! Copy a prevalidated client-relative rectangle directly into a same-sized DIB.
use super::*;
use std::{ops::Deref, ptr::null_mut};
use windows_sys::Win32::{Foundation::HWND, Graphics::Gdi::*};
use zeroize::Zeroize;

pub(in crate::guide) struct Crop {
    hwnd: HWND,
    source: HDC,
    dest: HDC,
    bitmap: HBITMAP,
    bits: *mut u8,
    len: usize,
}

impl Deref for Crop {
    type Target = [u8];
    fn deref(&self) -> &Self::Target {
        // SAFETY: only a fully initialized, deselected and flushed DIB is returned.
        unsafe { std::slice::from_raw_parts(self.bits, self.len) }
    }
}

impl Drop for Crop {
    fn drop(&mut self) {
        // SAFETY: all resources are owned by this worker on the creating thread.
        unsafe {
            if !self.dest.is_null() {
                GdiFlush();
                DeleteDC(self.dest);
            }
            if !self.bitmap.is_null() {
                if !self.bits.is_null() {
                    std::slice::from_raw_parts_mut(self.bits, self.len).zeroize();
                }
                DeleteObject(self.bitmap);
            }
            if !self.source.is_null() {
                ReleaseDC(self.hwnd, self.source);
            }
        }
    }
}

pub(in crate::guide) fn read(
    state: ExactWindowNativeState,
    client: Bounds,
    b: Bounds,
    current: &dyn Fn() -> bool,
) -> Option<Crop> {
    let hwnd = usize::try_from(state.window_handle).ok()? as HWND;
    let safe = inset(client, state.dpi)?;
    if hwnd.is_null() || b == safe || !hints::contains(rect(safe), rect(b)) {
        return None;
    }
    copy_client(state, client, b, current)
}

/// Sample only the icon column first. The adjacent caption column needs
/// evidence of repeated horizontal icon and text pairs in this inner strip.
pub(in crate::guide) fn read_icons(
    state: ExactWindowNativeState,
    client: Bounds,
    current: &dyn Fn() -> bool,
) -> Option<(Crop, usize)> {
    let mut b = rail_interior(client, state.dpi)?;
    if super::client(state)? != client {
        return None;
    }
    b.width = (54 * state.dpi as i32 / 96) - (6 * state.dpi as i32 + 95) / 96;
    Some((copy_client(state, client, b, current)?, b.width as usize))
}

/// A separate, fixed rail crop. It cannot take a caller-selected rectangle.
pub(in crate::guide) fn read_rail(
    state: ExactWindowNativeState,
    client: Bounds,
    current: &dyn Fn() -> bool,
) -> Option<Crop> {
    let b = rail_interior(client, state.dpi)?;
    if super::client(state)? != client {
        return None;
    }
    copy_client(state, client, b, current)
}

fn copy_client(
    state: ExactWindowNativeState,
    client: Bounds,
    b: Bounds,
    current: &dyn Fn() -> bool,
) -> Option<Crop> {
    copy_from(state.window_handle, client, b, current)
}

/// The app-specific caller must revalidate the exact signed root and the
/// independently matched native child before and after the restricted copy.
pub(in crate::guide) fn read_panel(
    state: ExactWindowNativeState,
    client: Bounds,
    hwnd: u64,
    panel: Bounds,
    b: Bounds,
    current: &dyn Fn() -> bool,
) -> Option<Crop> {
    let safe = inset(client, state.dpi)?;
    if hwnd == 0
        || hwnd == state.window_handle
        || b == panel
        || b == safe
        || !hints::contains(rect(safe), rect(b))
        || !hints::contains(rect(client), rect(panel))
    {
        return None;
    }
    copy_from(hwnd, panel, b, current)
}

fn copy_from(handle: u64, client: Bounds, b: Bounds, current: &dyn Fn() -> bool) -> Option<Crop> {
    let hwnd = usize::try_from(handle).ok()? as HWND;
    if hwnd.is_null()
        || !hints::contains(rect(client), rect(b))
        || !(32..=4096).contains(&b.width)
        || !(12..=4096).contains(&b.height)
        || b.width * b.height > 1_500_000
        || !current()
    {
        return None;
    }
    let dx = b.x.checked_sub(client.x)?;
    let dy = b.y.checked_sub(client.y)?;
    let info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: b.width,
            biHeight: -b.height,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB,
            ..Default::default()
        },
        ..Default::default()
    };
    // SAFETY: acquire a non-null client DC only. No screen DC, full frame,
    // layered-window flag, shared mapping, file or encoded image is involved.
    unsafe {
        let mut crop = Crop {
            hwnd,
            source: GetDC(hwnd),
            dest: null_mut(),
            bitmap: null_mut(),
            bits: null_mut(),
            len: (b.width * b.height * 4) as usize,
        };
        if crop.source.is_null() {
            return None;
        }
        crop.dest = CreateCompatibleDC(crop.source);
        if crop.dest.is_null() {
            return None;
        }
        let mut bits = null_mut();
        crop.bitmap =
            CreateDIBSection(crop.source, &info, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
        if crop.bitmap.is_null() || bits.is_null() {
            return None;
        }
        crop.bits = bits.cast();
        let previous = SelectObject(crop.dest, crop.bitmap);
        if previous.is_null() || previous as isize == -1 {
            return None;
        }
        windows::Win32::Graphics::Dwm::DwmFlush().ok()?;
        if !current() {
            return None;
        }
        if BitBlt(
            crop.dest,
            0,
            0,
            b.width,
            b.height,
            crop.source,
            dx,
            dy,
            SRCCOPY,
        ) == 0
            || GdiFlush() == 0
            || SelectObject(crop.dest, previous) != crop.bitmap
            || !current()
        {
            return None;
        }
        Some(crop)
    }
}
