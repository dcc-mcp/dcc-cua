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
        assert_eq!(destination.len(), self.len());
        let source = self.mapped.pData.cast::<u8>();
        let stride = self.mapped.RowPitch as usize;
        // SAFETY: new validated all offsets. The output is a separate allocation
        // of exactly the tight pixel length. Every byte is initialized once.
        unsafe {
            if stride == self.row_bytes {
                std::ptr::copy_nonoverlapping(source, destination.as_mut_ptr().cast(), self.len());
            } else {
                for (row, output) in destination.chunks_exact_mut(self.row_bytes).enumerate() {
                    std::ptr::copy_nonoverlapping(
                        source.add(row * stride),
                        output.as_mut_ptr().cast(),
                        self.row_bytes,
                    );
                }
            }
        }
    }
}

pub(super) trait ReadbackBuffer: AsRef<[u8]> {
    fn copy_rows(rows: &MappedBgra<'_>) -> Self;
}

impl ReadbackBuffer for Vec<u8> {
    fn copy_rows(rows: &MappedBgra<'_>) -> Self {
        let mut pixels = Vec::with_capacity(rows.len());
        rows.write(&mut pixels.spare_capacity_mut()[..rows.len()]);
        // SAFETY: write initialized exactly this many bytes.
        unsafe { pixels.set_len(rows.len()) };
        pixels
    }
}

impl ReadbackBuffer for Arc<[u8]> {
    fn copy_rows(rows: &MappedBgra<'_>) -> Self {
        let mut pixels = Arc::<[u8]>::new_uninit_slice(rows.len());
        rows.write(Arc::get_mut(&mut pixels).expect("new frame has a single owner"));
        // SAFETY: write initialized the complete slice, including alpha.
        unsafe { pixels.assume_init() }
    }
}
