//! BitBlt clips against the destination DC. Use the exact union of pointer
//! neighborhoods so a diagonal path cannot copy unrelated pixels in its gaps.
//! https://learn.microsoft.com/windows/win32/api/wingdi/nf-wingdi-bitblt
use windows::{
    Win32::{
        Foundation::{E_FAIL, E_INVALIDARG},
        Graphics::Gdi::{
            CAPTUREBLT, COMPLEXREGION, CombineRgn, CreateRectRgn, DeleteObject, HDC, HRGN, RGN_OR,
            ROP_CODE, SIMPLEREGION, SRCCOPY, SelectClipRgn, SetRectRgn,
        },
    },
    core::Result,
};

struct Region(HRGN);

impl Region {
    fn empty() -> Result<Self> {
        // SAFETY: successful creation transfers a new GDI object to this guard.
        let region = unsafe { CreateRectRgn(0, 0, 0, 0) };
        if region.0.is_null() {
            return Err(E_FAIL.into());
        }
        Ok(Self(region))
    }
}

impl Drop for Region {
    fn drop(&mut self) {
        // SAFETY: SelectClipRgn copies the region. The original stays ours.
        unsafe {
            let _ = DeleteObject(self.0);
        }
    }
}

/// The caller owns the private memory DC for one readback. A failed clip
/// must go through normal DC cleanup without issuing an unclipped BitBlt.
pub(super) fn select(dc: HDC, crop: [i32; 4], samples: &[[i32; 4]]) -> Result<ROP_CODE> {
    if !(1..=201).contains(&samples.len()) {
        return Err(E_INVALIDARG.into());
    }
    let union = Region::empty()?;
    let part = Region::empty()?;
    for &sample in samples {
        let [x, y, w, h] = sample;
        if crate::occlusion::intersection(crop, sample) != Some(sample) {
            return Err(E_INVALIDARG.into());
        }
        let (left, top) = (x - crop[0], y - crop[1]);
        // SAFETY: the validated sample lies within the bounded scratch bitmap.
        // CombineRgn permits the destination to alias an input region.
        unsafe {
            if !SetRectRgn(part.0, left, top, left + w, top + h).as_bool()
                || !matches!(
                    CombineRgn(union.0, union.0, part.0, RGN_OR),
                    SIMPLEREGION | COMPLEXREGION
                )
            {
                return Err(E_FAIL.into());
            }
        }
    }
    // SAFETY: the DC is live for this synchronous call and copies the region.
    if !matches!(
        unsafe { SelectClipRgn(dc, union.0) },
        SIMPLEREGION | COMPLEXREGION
    ) {
        return Err(E_FAIL.into());
    }
    Ok(SRCCOPY | CAPTUREBLT)
}

#[cfg(test)]
mod tests;
