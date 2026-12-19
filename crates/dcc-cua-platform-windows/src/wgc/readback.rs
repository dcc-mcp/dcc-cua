//! Copy the mapped rows directly into the buffer owned by the caller.
//! Padding belongs to the GPU and must never be published as pixel data.

use std::mem::MaybeUninit;
use std::sync::Arc;

use super::{D3D11_MAPPED_SUBRESOURCE, WgcCaptureError, WgcGeometryError, geometry_error};

pub(super) struct MappedBgra<'a> {
    mapped: &'a D3D11_MAPPED_SUBRESOURCE,
    row_bytes: usize,
    height: usize,
}

impl<'a> MappedBgra<'a> {
    /// # Safety
    /// The resource must remain mapped for this borrow. Each of the given
    /// rows must contain at least `row_bytes` initialized bytes at its pitch.
    pub(super) unsafe fn new(
        mapped: &'a D3D11_MAPPED_SUBRESOURCE,
        row_bytes: usize,
        height: usize,
    ) -> Result<Self, WgcCaptureError> {
        let stride = mapped.RowPitch as usize;
        if mapped.pData.is_null()
            || row_bytes == 0
            || height == 0
            || stride < row_bytes
            || stride
                .checked_mul(height)
                .is_none_or(|len| len > isize::MAX as usize)
        {
            return Err(geometry_error(WgcGeometryError::RawShapeMismatch));
        }
        Ok(Self {
            mapped,
            row_bytes,
            height,
        })
    }

    fn len(&self) -> usize {
        self.row_bytes * self.height
    }

    fn write(&self, destination: &mut [MaybeUninit<u8>]) {
        // SAFETY: exclusive storage of exactly destination.len() bytes.
        unsafe { self.copy_to(destination.as_mut_ptr().cast(), destination.len()) }
    }

    fn overwrite(&self, destination: &mut [u8]) {
        // SAFETY: exclusive storage of exactly destination.len() bytes.
        unsafe { self.copy_to(destination.as_mut_ptr(), destination.len()) }
    }

    // SAFETY: destination must be writable for length bytes and disjoint from the mapped texture.
    unsafe fn copy_to(&self, destination: *mut u8, length: usize) {
        assert_eq!(length, self.len());
        let source = self.mapped.pData.cast::<u8>();
        let stride = self.mapped.RowPitch as usize;
        // SAFETY: new validated all offsets. The output is a separate allocation
        // of exactly the tight pixel length. Every byte is initialized once.
        unsafe {
            if stride == self.row_bytes {
                std::ptr::copy_nonoverlapping(source, destination, self.len());
            } else {
                for row in 0..self.height {
                    std::ptr::copy_nonoverlapping(
                        source.add(row * stride),
                        destination.add(row * self.row_bytes),
                        self.row_bytes,
                    );
                }
            }
        }
    }
}

pub(super) trait ReadbackBuffer: AsRef<[u8]> {
    fn copy_rows(rows: &MappedBgra<'_>, pool: &mut SharedSlots) -> Self;
}

impl ReadbackBuffer for Vec<u8> {
    fn copy_rows(rows: &MappedBgra<'_>, _pool: &mut SharedSlots) -> Self {
        let mut pixels = Vec::with_capacity(rows.len());
        rows.write(&mut pixels.spare_capacity_mut()[..rows.len()]);
        // SAFETY: write initialized exactly this many bytes.
        unsafe { pixels.set_len(rows.len()) };
        pixels
    }
}

// The watch receiver normally owns the latest frame; the encoder can
// retain the preceding one. Bound retention by both count and byte size.
// There is no lookup by timestamp or fallback to existing pixels.
#[derive(Default)]
pub(super) struct SharedSlots {
    slots: [Option<Arc<[u8]>>; 3],
    next: usize,
}

impl ReadbackBuffer for Arc<[u8]> {
    fn copy_rows(rows: &MappedBgra<'_>, pool: &mut SharedSlots) -> Self {
        let reusable = rows.len() <= 48 * 1024 * 1024 / pool.slots.len();
        if reusable {
            for slot in pool.slots.iter_mut().flatten() {
                if slot.len() == rows.len()
                    && let Some(out) = Arc::get_mut(slot)
                {
                    rows.overwrite(out);
                    return Arc::clone(slot);
                }
            }
        }
        let mut pixels = Arc::<[u8]>::new_uninit_slice(rows.len());
        rows.write(Arc::get_mut(&mut pixels).expect("new frame has a single owner"));
        // SAFETY: write initialized the complete slice, including alpha.
        let pixels = unsafe { pixels.assume_init() };
        if reusable {
            pool.slots[pool.next] = Some(Arc::clone(&pixels));
            pool.next = (pool.next + 1) % pool.slots.len();
        }
        pixels
    }
}
