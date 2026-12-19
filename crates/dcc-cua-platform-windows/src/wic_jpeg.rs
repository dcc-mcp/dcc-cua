//! Zero-dependency Windows Imaging Component (WIC) native JPEG encoder.
//!
//! Encodes captured BGRA frames directly through Windows' built-in
//! `windowscodecs.dll` SIMD/native JPEG encoder (`IWICImagingFactory` +
//! `GUID_ContainerFormatJpeg`) so vision-model observation frames shrink by
//! 5x–10x vs lossless PNG and encode in a few milliseconds without adding any
//! third-party crate dependencies.

use std::cell::RefCell;
use std::ffi::c_void;
use std::ptr;
use std::sync::OnceLock;

use windows_sys::Win32::Foundation::{FreeLibrary, HMODULE};
use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};

/// Default JPEG quality (matches Freefall / Opensky visual-grounding balance).
pub const DEFAULT_WIC_JPEG_QUALITY: f32 = 0.75;

const CLSCTX_INPROC_SERVER: u32 = 1;
const COINIT_MULTITHREADED: u32 = 0x0;
const RPC_E_CHANGED_MODE: i32 = -2_147_417_850; // 0x80010106
const WIC_BITMAP_ENCODER_NO_CACHE: u32 = 2;
const VT_R4: u16 = 4;

#[repr(C)]
#[derive(Clone, Copy, PartialEq, Eq)]
struct Guid {
    data1: u32,
    data2: u16,
    data3: u16,
    data4: [u8; 8],
}

impl Guid {
    const fn new(data1: u32, data2: u16, data3: u16, data4: [u8; 8]) -> Self {
        Self {
            data1,
            data2,
            data3,
            data4,
        }
    }
}

const CLSID_WIC_IMAGING_FACTORY: Guid = Guid::new(
    0xcaca_f262,
    0x9370,
    0x4615,
    [0xa1, 0x3b, 0x9f, 0x55, 0x39, 0xda, 0x4c, 0x0a],
);
const IID_IWIC_IMAGING_FACTORY: Guid = Guid::new(
    0xec5e_c8a9,
    0xc395,
    0x4314,
    [0x9c, 0x77, 0x54, 0xd7, 0xa9, 0x35, 0xff, 0x70],
);
const GUID_CONTAINER_FORMAT_JPEG: Guid = Guid::new(
    0x19e4_a5aa,
    0x5662,
    0x4fc5,
    [0xa0, 0xc0, 0x17, 0x58, 0x02, 0x8e, 0x10, 0x57],
);
const GUID_WIC_PIXEL_FORMAT_24BPP_BGR: Guid = Guid::new(
    0x6fdd_c324,
    0x4e03,
    0x4bfe,
    [0xb1, 0x85, 0x3d, 0x77, 0x76, 0x8d, 0xc9, 0x0c],
);

#[repr(C)]
struct PropBag2 {
    dw_type: u32,
    vt: u16,
    cf_type: u16,
    dw_hint: u32,
    pstr_name: *mut u16,
    clsid: Guid,
}

#[repr(C)]
struct VariantR4 {
    vt: u16,
    reserved1: u16,
    reserved2: u16,
    reserved3: u16,
    flt_val: f32,
    #[cfg(target_pointer_width = "64")]
    padding: [u32; 3],
    #[cfg(target_pointer_width = "32")]
    padding: [u32; 1],
}

type CoInitializeExFn = unsafe extern "system" fn(*const c_void, u32) -> i32;
type CoUninitializeFn = unsafe extern "system" fn();
type CoCreateInstanceFn =
    unsafe extern "system" fn(*const Guid, *mut c_void, u32, *const Guid, *mut *mut c_void) -> i32;
type CreateStreamOnHGlobalFn = unsafe extern "system" fn(*mut c_void, i32, *mut *mut c_void) -> i32;
type GetHGlobalFromStreamFn = unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> i32;

#[link(name = "kernel32")]
unsafe extern "system" {
    fn GlobalSize(hmem: *mut c_void) -> usize;
    fn GlobalLock(hmem: *mut c_void) -> *mut c_void;
    fn GlobalUnlock(hmem: *mut c_void) -> i32;
}

struct ComPtr(*mut c_void);

impl ComPtr {
    fn new(ptr: *mut c_void) -> Option<Self> {
        (!ptr.is_null()).then_some(Self(ptr))
    }

    fn as_ptr(&self) -> *mut c_void {
        self.0
    }

    unsafe fn vtable_entry(&self, index: usize) -> *const c_void {
        unsafe {
            let vtable = *(self.0 as *const *const *const c_void);
            *vtable.add(index)
        }
    }
}

impl Drop for ComPtr {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                type ReleaseFn = unsafe extern "system" fn(*mut c_void) -> u32;
                let release: ReleaseFn = std::mem::transmute(self.vtable_entry(2));
                let _ = release(self.0);
            }
        }
    }
}

struct Ole32 {
    _module: HMODULE,
    co_init: CoInitializeExFn,
    co_uninit: CoUninitializeFn,
    co_create: CoCreateInstanceFn,
    create_stream: CreateStreamOnHGlobalFn,
    get_hglobal: GetHGlobalFromStreamFn,
}

// SAFETY: `Ole32` stores only an immutable process-lifetime DLL module handle
// and immutable resolved Win32 function pointers.
unsafe impl Send for Ole32 {}
unsafe impl Sync for Ole32 {}

impl Ole32 {
    fn global() -> Result<&'static Self, String> {
        static OLE32: OnceLock<Result<Ole32, String>> = OnceLock::new();
        OLE32.get_or_init(Self::load).as_ref().map_err(Clone::clone)
    }

    fn load() -> Result<Self, String> {
        let wide: Vec<u16> = "ole32.dll\0".encode_utf16().collect();
        let module = unsafe { LoadLibraryW(wide.as_ptr()) };
        if module.is_null() {
            return Err("wic_jpeg: failed to load ole32.dll".into());
        }
        unsafe {
            let get = |name: &[u8]| -> Result<*const c_void, String> {
                let p = GetProcAddress(module, name.as_ptr());
                p.map(|f| f as *const c_void)
                    .ok_or_else(|| format!("wic_jpeg: missing export {:?}", name))
            };
            let res = (|| {
                Ok(Self {
                    _module: module,
                    co_init: std::mem::transmute::<*const c_void, CoInitializeExFn>(get(
                        b"CoInitializeEx\0",
                    )?),
                    co_uninit: std::mem::transmute::<*const c_void, CoUninitializeFn>(get(
                        b"CoUninitialize\0",
                    )?),
                    co_create: std::mem::transmute::<*const c_void, CoCreateInstanceFn>(get(
                        b"CoCreateInstance\0",
                    )?),
                    create_stream: std::mem::transmute::<*const c_void, CreateStreamOnHGlobalFn>(
                        get(b"CreateStreamOnHGlobal\0")?,
                    ),
                    get_hglobal: std::mem::transmute::<*const c_void, GetHGlobalFromStreamFn>(get(
                        b"GetHGlobalFromStream\0",
                    )?),
                })
            })();
            if res.is_err() {
                FreeLibrary(module);
            }
            res
        }
    }
}

struct ThreadWicState {
    factory: ComPtr,
    scratch_bgr24: Vec<u8>,
    ole: &'static Ole32,
    owns_com: bool,
}

impl Drop for ThreadWicState {
    fn drop(&mut self) {
        // Release the COM factory BEFORE calling CoUninitialize on thread exit.
        self.factory = ComPtr(ptr::null_mut());
        if self.owns_com {
            unsafe { (self.ole.co_uninit)() };
        }
    }
}

impl ThreadWicState {
    fn init(ole: &'static Ole32) -> Result<Self, String> {
        let hr_init = unsafe { (ole.co_init)(ptr::null(), COINIT_MULTITHREADED) };
        let owns_com = if hr_init >= 0 {
            true
        } else if hr_init == RPC_E_CHANGED_MODE {
            false
        } else {
            return Err(format!(
                "wic_jpeg: CoInitializeEx failed (0x{:08x})",
                hr_init as u32
            ));
        };
        let mut factory_raw: *mut c_void = ptr::null_mut();
        let hr_factory = unsafe {
            (ole.co_create)(
                &CLSID_WIC_IMAGING_FACTORY,
                ptr::null_mut(),
                CLSCTX_INPROC_SERVER,
                &IID_IWIC_IMAGING_FACTORY,
                &mut factory_raw,
            )
        };
        if hr_factory < 0 {
            if owns_com {
                unsafe { (ole.co_uninit)() };
            }
            return Err(format!(
                "wic_jpeg: CoCreateInstance(CLSID_WICImagingFactory) failed (HRESULT 0x{:08x})",
                hr_factory as u32
            ));
        }
        let Some(factory) = ComPtr::new(factory_raw) else {
            if owns_com {
                unsafe { (ole.co_uninit)() };
            }
            return Err("wic_jpeg: null imaging factory".into());
        };
        Ok(Self {
            factory,
            scratch_bgr24: Vec::new(),
            ole,
            owns_com,
        })
    }
}

thread_local! {
    static THREAD_WIC: RefCell<Option<ThreadWicState>> = const { RefCell::new(None) };
}

fn pack_bgra_to_bgr24_into(
    bgra: &[u8],
    width: u32,
    height: u32,
    src_stride_bytes: usize,
    out: &mut Vec<u8>,
) -> Option<u32> {
    if width == 0 || height == 0 {
        return None;
    }
    let w = width as usize;
    let h = height as usize;
    let min_src_row = w.checked_mul(4)?;
    if src_stride_bytes < min_src_row {
        return None;
    }
    let required = src_stride_bytes
        .checked_mul(h - 1)?
        .checked_add(min_src_row)?;
    if bgra.len() < required {
        return None;
    }
    let dst_stride = w.checked_mul(3)?.div_ceil(4).checked_mul(4)?;
    let total = dst_stride.checked_mul(h)?;
    out.resize(total, 0);
    for y in 0..h {
        let src_row = &bgra[y * src_stride_bytes..y * src_stride_bytes + min_src_row];
        let dst_row = &mut out[y * dst_stride..y * dst_stride + w * 3];
        for (src_px, dst_px) in src_row
            .as_chunks::<4>()
            .0
            .iter()
            .zip(dst_row.as_chunks_mut::<3>().0)
        {
            dst_px[0] = src_px[0];
            dst_px[1] = src_px[1];
            dst_px[2] = src_px[2];
        }
    }
    u32::try_from(dst_stride).ok()
}

/// Pack 32-bit BGRA rows into 24-bit BGR rows padded to a 4-byte stride for WIC.
#[must_use]
pub fn bgra_to_bgr24_padded(
    bgra: &[u8],
    width: u32,
    height: u32,
    src_stride_bytes: usize,
) -> Option<(u32, Vec<u8>)> {
    if width == 0 || height == 0 {
        return None;
    }
    let w = width as usize;
    let h = height as usize;
    let min_src_row = w.checked_mul(4)?;
    if src_stride_bytes < min_src_row {
        return None;
    }
    let required = src_stride_bytes
        .checked_mul(h - 1)?
        .checked_add(min_src_row)?;
    if bgra.len() < required {
        return None;
    }
    let dst_stride = w.checked_mul(3)?.div_ceil(4).checked_mul(4)?;
    let mut out = vec![0u8; dst_stride.checked_mul(h)?];
    for y in 0..h {
        let src_row = &bgra[y * src_stride_bytes..y * src_stride_bytes + min_src_row];
        let dst_row = &mut out[y * dst_stride..y * dst_stride + w * 3];
        for (src_px, dst_px) in src_row
            .as_chunks::<4>()
            .0
            .iter()
            .zip(dst_row.as_chunks_mut::<3>().0)
        {
            dst_px[0] = src_px[0];
            dst_px[1] = src_px[1];
            dst_px[2] = src_px[2];
        }
    }
    Some((u32::try_from(dst_stride).ok()?, out))
}

fn check_hr(step: &str, hr: i32) -> Result<(), String> {
    if hr < 0 {
        Err(format!(
            "wic_jpeg: {step} failed (HRESULT 0x{:08x})",
            hr as u32
        ))
    } else {
        Ok(())
    }
}

/// Encode raw BGRA pixels to a standard Baseline JPEG using Windows' built-in
/// WIC encoder (`windowscodecs.dll`).
///
/// `quality` is clamped into `0.10..=1.00`.
pub fn encode_bgra_to_wic_jpeg(
    bgra: &[u8],
    width: u32,
    height: u32,
    src_stride_bytes: usize,
    quality: f32,
) -> Result<Vec<u8>, String> {
    let clamped_quality = if quality.is_finite() {
        quality.clamp(0.10, 1.00)
    } else {
        DEFAULT_WIC_JPEG_QUALITY
    };

    let ole = Ole32::global()?;
    THREAD_WIC.with(|cell| {
        let mut slot = cell.borrow_mut();
        if slot.is_none() {
            *slot = Some(ThreadWicState::init(ole)?);
        }
        let state = slot.as_mut().expect("initialized thread WIC state");
        let stride = pack_bgra_to_bgr24_into(
            bgra,
            width,
            height,
            src_stride_bytes,
            &mut state.scratch_bgr24,
        )
        .ok_or_else(|| "wic_jpeg: invalid BGRA dimensions or stride".to_owned())?;
        encode_bgr24_with_factory(
            ole,
            &state.factory,
            &state.scratch_bgr24,
            width,
            height,
            stride,
            clamped_quality,
        )
    })
}

fn encode_bgr24_with_factory(
    ole: &Ole32,
    factory: &ComPtr,
    bgr24: &[u8],
    width: u32,
    height: u32,
    stride: u32,
    clamped_quality: f32,
) -> Result<Vec<u8>, String> {
    unsafe {
        // 1. CreateStreamOnHGlobal(NULL, TRUE, &stream)
        let mut stream_raw: *mut c_void = ptr::null_mut();
        check_hr(
            "CreateStreamOnHGlobal",
            (ole.create_stream)(ptr::null_mut(), 1, &mut stream_raw),
        )?;
        let stream = ComPtr::new(stream_raw).ok_or("wic_jpeg: null HGLOBAL stream")?;

        // 3. IWICImagingFactory::CreateEncoder (slot 8)
        type CreateEncoderFn = unsafe extern "system" fn(
            *mut c_void,
            *const Guid,
            *const Guid,
            *mut *mut c_void,
        ) -> i32;
        let create_encoder: CreateEncoderFn = std::mem::transmute(factory.vtable_entry(8));
        let mut encoder_raw: *mut c_void = ptr::null_mut();
        check_hr(
            "CreateEncoder(JPEG)",
            create_encoder(
                factory.as_ptr(),
                &GUID_CONTAINER_FORMAT_JPEG,
                ptr::null(),
                &mut encoder_raw,
            ),
        )?;
        let encoder = ComPtr::new(encoder_raw).ok_or("wic_jpeg: null JPEG encoder")?;

        // 4. IWICBitmapEncoder::Initialize (slot 3)
        type EncoderInitFn = unsafe extern "system" fn(*mut c_void, *mut c_void, u32) -> i32;
        let encoder_init: EncoderInitFn = std::mem::transmute(encoder.vtable_entry(3));
        check_hr(
            "IWICBitmapEncoder::Initialize",
            encoder_init(
                encoder.as_ptr(),
                stream.as_ptr(),
                WIC_BITMAP_ENCODER_NO_CACHE,
            ),
        )?;

        // 5. IWICBitmapEncoder::CreateNewFrame (slot 10)
        type CreateNewFrameFn =
            unsafe extern "system" fn(*mut c_void, *mut *mut c_void, *mut *mut c_void) -> i32;
        let create_frame: CreateNewFrameFn = std::mem::transmute(encoder.vtable_entry(10));
        let mut frame_raw: *mut c_void = ptr::null_mut();
        let mut bag_raw: *mut c_void = ptr::null_mut();
        check_hr(
            "IWICBitmapEncoder::CreateNewFrame",
            create_frame(encoder.as_ptr(), &mut frame_raw, &mut bag_raw),
        )?;
        let frame = ComPtr::new(frame_raw).ok_or("wic_jpeg: null frame encoder")?;
        let bag = ComPtr::new(bag_raw);

        // 6. IPropertyBag2::Write (slot 4) -> ImageQuality = VT_R4
        if let Some(ref bag_ptr) = bag {
            let mut prop_name: Vec<u16> = "ImageQuality\0".encode_utf16().collect();
            let mut bag_entry = PropBag2 {
                dw_type: 0,
                vt: 0,
                cf_type: 0,
                dw_hint: 0,
                pstr_name: prop_name.as_mut_ptr(),
                clsid: Guid::new(0, 0, 0, [0; 8]),
            };
            let mut variant = VariantR4 {
                vt: VT_R4,
                reserved1: 0,
                reserved2: 0,
                reserved3: 0,
                flt_val: clamped_quality,
                #[cfg(target_pointer_width = "64")]
                padding: [0; 3],
                #[cfg(target_pointer_width = "32")]
                padding: [0; 1],
            };
            type PropBagWriteFn =
                unsafe extern "system" fn(*mut c_void, u32, *mut PropBag2, *mut VariantR4) -> i32;
            let write_prop: PropBagWriteFn = std::mem::transmute(bag_ptr.vtable_entry(4));
            check_hr(
                "IPropertyBag2::Write(ImageQuality)",
                write_prop(bag_ptr.as_ptr(), 1, &mut bag_entry, &mut variant),
            )?;
        }

        // 7. IWICBitmapFrameEncode::Initialize (slot 3)
        type FrameInitFn = unsafe extern "system" fn(*mut c_void, *mut c_void) -> i32;
        let frame_init: FrameInitFn = std::mem::transmute(frame.vtable_entry(3));
        let bag_arg = bag.as_ref().map_or(ptr::null_mut(), ComPtr::as_ptr);
        check_hr(
            "IWICBitmapFrameEncode::Initialize",
            frame_init(frame.as_ptr(), bag_arg),
        )?;

        // 8. IWICBitmapFrameEncode::SetSize (slot 4)
        type SetSizeFn = unsafe extern "system" fn(*mut c_void, u32, u32) -> i32;
        let set_size: SetSizeFn = std::mem::transmute(frame.vtable_entry(4));
        check_hr(
            "IWICBitmapFrameEncode::SetSize",
            set_size(frame.as_ptr(), width, height),
        )?;

        // 9. IWICBitmapFrameEncode::SetPixelFormat (slot 6)
        type SetPixelFormatFn = unsafe extern "system" fn(*mut c_void, *mut Guid) -> i32;
        let set_fmt: SetPixelFormatFn = std::mem::transmute(frame.vtable_entry(6));
        let mut fmt = GUID_WIC_PIXEL_FORMAT_24BPP_BGR;
        check_hr(
            "IWICBitmapFrameEncode::SetPixelFormat",
            set_fmt(frame.as_ptr(), &mut fmt),
        )?;
        if fmt != GUID_WIC_PIXEL_FORMAT_24BPP_BGR {
            return Err("wic_jpeg: WIC encoder refused 24bpp BGR pixel format".into());
        }

        // 10. IWICBitmapFrameEncode::WritePixels (slot 10)
        type WritePixelsFn =
            unsafe extern "system" fn(*mut c_void, u32, u32, u32, *const u8) -> i32;
        let write_pixels: WritePixelsFn = std::mem::transmute(frame.vtable_entry(10));
        let byte_len = u32::try_from(bgr24.len())
            .map_err(|_| "wic_jpeg: BGR24 frame exceeds 4 GiB".to_owned())?;
        check_hr(
            "IWICBitmapFrameEncode::WritePixels",
            write_pixels(frame.as_ptr(), height, stride, byte_len, bgr24.as_ptr()),
        )?;

        // 11. IWICBitmapFrameEncode::Commit (slot 12) + IWICBitmapEncoder::Commit (slot 11)
        type CommitFn = unsafe extern "system" fn(*mut c_void) -> i32;
        let frame_commit: CommitFn = std::mem::transmute(frame.vtable_entry(12));
        check_hr(
            "IWICBitmapFrameEncode::Commit",
            frame_commit(frame.as_ptr()),
        )?;
        let encoder_commit: CommitFn = std::mem::transmute(encoder.vtable_entry(11));
        check_hr(
            "IWICBitmapEncoder::Commit",
            encoder_commit(encoder.as_ptr()),
        )?;

        // 12. Extract encoded bytes from backing HGLOBAL
        let mut hglobal: *mut c_void = ptr::null_mut();
        check_hr(
            "GetHGlobalFromStream",
            (ole.get_hglobal)(stream.as_ptr(), &mut hglobal),
        )?;
        if hglobal.is_null() {
            return Err("wic_jpeg: stream returned null HGLOBAL".into());
        }
        let size = GlobalSize(hglobal);
        if size < 4 {
            return Err("wic_jpeg: WIC encoder produced empty buffer".into());
        }
        let locked = GlobalLock(hglobal);
        if locked.is_null() {
            return Err("wic_jpeg: GlobalLock failed".into());
        }
        let raw = std::slice::from_raw_parts(locked as *const u8, size);
        // GlobalSize can round up slightly; trim trailing zero bytes past EOI (0xFF 0xD9) if needed.
        let mut out = raw.to_vec();
        GlobalUnlock(hglobal);

        if out.len() < 4 || out[0] != 0xFF || out[1] != 0xD8 {
            return Err("wic_jpeg: output does not start with JPEG SOI marker".into());
        }
        if let Some(eoi) = out.windows(2).rposition(|w| w == [0xFF, 0xD9]) {
            out.truncate(eoi + 2);
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests;
