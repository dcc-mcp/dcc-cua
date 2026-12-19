//! Windows Media Foundation hardware video encoder enumeration (H.264 / HEVC).
//!
//! Dynamically resolves `MFStartup`, `MFShutdown`, and `MFTEnumEx` from
//! `mfplat.dll` so zero extra crate dependencies are required and hosts without
//! Media Foundation degrade cleanly to `available: false`.

use std::ffi::c_void;
use std::ptr;

use serde::{Deserialize, Serialize};
use windows_sys::Win32::Foundation::{FreeLibrary, HMODULE};
use windows_sys::Win32::System::LibraryLoader::{
    GetProcAddress, LoadLibraryExW, LOAD_LIBRARY_SEARCH_SYSTEM32,
};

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

    fn to_canonical_string(self) -> String {
        format!(
            "{:08x}-{:04x}-{:04x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
            self.data1,
            self.data2,
            self.data3,
            self.data4[0],
            self.data4[1],
            self.data4[2],
            self.data4[3],
            self.data4[4],
            self.data4[5],
            self.data4[6],
            self.data4[7]
        )
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
struct MftRegisterTypeInfo {
    major_type: Guid,
    subtype: Guid,
}

const MF_VERSION: u32 = (2 << 16) | 0x0070;
const MFSTARTUP_LITE: u32 = 1;
const MFT_ENUM_FLAG_HARDWARE: u32 = 0x0000_0004;
const MFT_ENUM_FLAG_SORTANDFILTER: u32 = 0x0000_0040;
const COINIT_MULTITHREADED: u32 = 0x0;
const RPC_E_CHANGED_MODE: i32 = -2_147_417_850; // 0x80010106

const MFT_CATEGORY_VIDEO_ENCODER: Guid = Guid::new(
    0xf79e_ac7d,
    0xe545,
    0x4387,
    [0xbd, 0xee, 0xd6, 0x47, 0xd7, 0xbd, 0xe4, 0x2a],
);
const MF_MEDIA_TYPE_VIDEO: Guid = Guid::new(
    0x7364_6976,
    0x0000,
    0x0010,
    [0x80, 0x00, 0x00, 0xaa, 0x00, 0x38, 0x9b, 0x71],
);
const MF_VIDEO_FORMAT_NV12: Guid = Guid::new(
    0x3231_564e,
    0x0000,
    0x0010,
    [0x80, 0x00, 0x00, 0xaa, 0x00, 0x38, 0x9b, 0x71],
);
const MF_VIDEO_FORMAT_H264: Guid = Guid::new(
    0x3436_3248,
    0x0000,
    0x0010,
    [0x80, 0x00, 0x00, 0xaa, 0x00, 0x38, 0x9b, 0x71],
);
const MF_VIDEO_FORMAT_HEVC: Guid = Guid::new(
    0x4356_4548,
    0x0000,
    0x0010,
    [0x80, 0x00, 0x00, 0xaa, 0x00, 0x38, 0x9b, 0x71],
);
const MFT_FRIENDLY_NAME_ATTRIBUTE: Guid = Guid::new(
    0x314f_fbae,
    0x5b41,
    0x4c95,
    [0x9c, 0x19, 0x4e, 0x7d, 0x58, 0x6f, 0xac, 0xe3],
);
const MFT_TRANSFORM_CLSID_ATTRIBUTE: Guid = Guid::new(
    0x6821_c42b,
    0x65a4,
    0x4e82,
    [0x99, 0xbc, 0x9a, 0x88, 0x20, 0x5e, 0xcd, 0x0c],
);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HardwareVideoCodec {
    H264,
    Hevc,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HardwareEncoderVendor {
    NvidiaNvenc,
    IntelQuickSync,
    AmdAmf,
    Qualcomm,
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HardwareEncoderInfo {
    pub codec: HardwareVideoCodec,
    pub friendly_name: String,
    pub clsid: Option<String>,
    pub vendor: HardwareEncoderVendor,
    pub accepts_nv12: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HardwareEncoderInventory {
    pub media_foundation_available: bool,
    pub encoders: Vec<HardwareEncoderInfo>,
    pub preferred_h264: Option<HardwareEncoderInfo>,
    pub preferred_hevc: Option<HardwareEncoderInfo>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// Classify an encoder vendor from its Media Foundation friendly name.
#[must_use]
pub fn classify_encoder_vendor(name: &str) -> HardwareEncoderVendor {
    let lower = name.to_ascii_lowercase();
    if lower.contains("nvidia") || lower.contains("nvenc") {
        HardwareEncoderVendor::NvidiaNvenc
    } else if lower.contains("intel") || lower.contains("qsv") || lower.contains("quicksync") {
        HardwareEncoderVendor::IntelQuickSync
    } else if lower.contains("amd") || lower.contains("amf") || lower.contains("radeon") {
        HardwareEncoderVendor::AmdAmf
    } else if lower.contains("qualcomm") || lower.contains("qcom") {
        HardwareEncoderVendor::Qualcomm
    } else {
        HardwareEncoderVendor::Unknown
    }
}

/// Select the preferred encoder for `codec` (preferring NVENC > QSV > AMF > others).
#[must_use]
pub fn select_preferred_encoder(
    encoders: &[HardwareEncoderInfo],
    codec: HardwareVideoCodec,
) -> Option<HardwareEncoderInfo> {
    encoders
        .iter()
        .filter(|enc| enc.codec == codec && enc.accepts_nv12)
        .min_by_key(|enc| match enc.vendor {
            HardwareEncoderVendor::NvidiaNvenc => 0_u8,
            HardwareEncoderVendor::IntelQuickSync => 1,
            HardwareEncoderVendor::AmdAmf => 2,
            HardwareEncoderVendor::Qualcomm => 3,
            HardwareEncoderVendor::Unknown => 4,
        })
        .cloned()
}

struct OwnedLibrary(HMODULE);

impl OwnedLibrary {
    fn load(name: &str) -> Option<Self> {
        let wide: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
        // SAFETY: `wide` is NUL-terminated UTF-16.
        let module = unsafe {
            LoadLibraryExW(wide.as_ptr(), ptr::null_mut(), LOAD_LIBRARY_SEARCH_SYSTEM32)
        };
        if module.is_null() {
            None
        } else {
            Some(Self(module))
        }
    }

    fn symbol(&self, name: &[u8]) -> Option<*const c_void> {
        // SAFETY: caller supplies NUL-terminated ASCII symbol name and valid HMODULE.
        let proc = unsafe { GetProcAddress(self.0, name.as_ptr()) }?;
        Some(proc as *const c_void)
    }
}

impl Drop for OwnedLibrary {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: module handle was returned by `LoadLibraryW`.
            unsafe {
                let _ = FreeLibrary(self.0);
            }
        }
    }
}

type CoInitializeExFn = unsafe extern "system" fn(*const c_void, u32) -> i32;
type CoUninitializeFn = unsafe extern "system" fn();
type CoTaskMemFreeFn = unsafe extern "system" fn(*mut c_void);
type MfStartupFn = unsafe extern "system" fn(u32, u32) -> i32;
type MfShutdownFn = unsafe extern "system" fn() -> i32;
type MftEnumExFn = unsafe extern "system" fn(
    Guid,
    u32,
    *const MftRegisterTypeInfo,
    *const MftRegisterTypeInfo,
    *mut *mut *mut c_void,
    *mut u32,
) -> i32;

// Minimal COM vtable prefix for `IMFAttributes : IUnknown`.
#[repr(C)]
struct ImfAttributesVtbl {
    query_interface: *const c_void,
    add_ref: *const c_void,
    release: unsafe extern "system" fn(*mut c_void) -> u32,
    _get_item: *const c_void,
    _get_item_type: *const c_void,
    _compare_item: *const c_void,
    _compare: *const c_void,
    _get_uint32: *const c_void,
    _get_uint64: *const c_void,
    _get_double: *const c_void,
    get_guid: unsafe extern "system" fn(*mut c_void, *const Guid, *mut Guid) -> i32,
    get_string_length: unsafe extern "system" fn(*mut c_void, *const Guid, *mut u32) -> i32,
    get_string: unsafe extern "system" fn(*mut c_void, *const Guid, *mut u16, u32, *mut u32) -> i32,
}

unsafe fn read_mft_friendly_name(activate: *mut c_void) -> Option<String> {
    if activate.is_null() {
        return None;
    }
    let vtbl = unsafe { *(activate as *const *const ImfAttributesVtbl) };
    if vtbl.is_null() {
        return None;
    }
    let mut len: u32 = 0;
    let hr =
        unsafe { ((*vtbl).get_string_length)(activate, &MFT_FRIENDLY_NAME_ATTRIBUTE, &mut len) };
    if hr < 0 || len == 0 || len > 512 {
        return None;
    }
    let mut buf = vec![0_u16; (len as usize) + 1];
    let mut written: u32 = 0;
    let hr = unsafe {
        ((*vtbl).get_string)(
            activate,
            &MFT_FRIENDLY_NAME_ATTRIBUTE,
            buf.as_mut_ptr(),
            buf.len() as u32,
            &mut written,
        )
    };
    if hr < 0 {
        return None;
    }
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    Some(String::from_utf16_lossy(&buf[..end]))
}

unsafe fn read_mft_clsid(activate: *mut c_void) -> Option<String> {
    if activate.is_null() {
        return None;
    }
    let vtbl = unsafe { *(activate as *const *const ImfAttributesVtbl) };
    if vtbl.is_null() {
        return None;
    }
    let mut guid = Guid::new(0, 0, 0, [0; 8]);
    let hr = unsafe { ((*vtbl).get_guid)(activate, &MFT_TRANSFORM_CLSID_ATTRIBUTE, &mut guid) };
    (hr >= 0).then(|| guid.to_canonical_string())
}

unsafe fn release_com(ptr: *mut c_void) {
    if ptr.is_null() {
        return;
    }
    let vtbl = unsafe { *(ptr as *const *const ImfAttributesVtbl) };
    if !vtbl.is_null() {
        unsafe {
            ((*vtbl).release)(ptr);
        }
    }
}

/// Enumerate hardware H.264 and HEVC Media Foundation encoders accepting NV12
/// input on this Windows host. Never panics and degrades cleanly when Media
/// Foundation is absent.
#[must_use]
pub fn enumerate_hardware_encoders() -> HardwareEncoderInventory {
    let Some(ole32) = OwnedLibrary::load("ole32.dll") else {
        return HardwareEncoderInventory {
            media_foundation_available: false,
            encoders: Vec::new(),
            preferred_h264: None,
            preferred_hevc: None,
            error: Some("ole32.dll unavailable".into()),
        };
    };
    let Some(mfplat) = OwnedLibrary::load("mfplat.dll") else {
        return HardwareEncoderInventory {
            media_foundation_available: false,
            encoders: Vec::new(),
            preferred_h264: None,
            preferred_hevc: None,
            error: Some("mfplat.dll unavailable".into()),
        };
    };

    let (
        Some(co_init),
        Some(co_uninit),
        Some(co_free),
        Some(mf_startup),
        Some(mf_shutdown),
        Some(mft_enum_ex),
    ) = (
        ole32.symbol(b"CoInitializeEx\0"),
        ole32.symbol(b"CoUninitialize\0"),
        ole32.symbol(b"CoTaskMemFree\0"),
        mfplat.symbol(b"MFStartup\0"),
        mfplat.symbol(b"MFShutdown\0"),
        mfplat.symbol(b"MFTEnumEx\0"),
    )
    else {
        return HardwareEncoderInventory {
            media_foundation_available: false,
            encoders: Vec::new(),
            preferred_h264: None,
            preferred_hevc: None,
            error: Some("required Media Foundation exports unavailable".into()),
        };
    };

    // SAFETY: function pointers match documented Win32/Media Foundation ABIs.
    let co_init: CoInitializeExFn = unsafe { std::mem::transmute(co_init) };
    let co_uninit: CoUninitializeFn = unsafe { std::mem::transmute(co_uninit) };
    let co_free: CoTaskMemFreeFn = unsafe { std::mem::transmute(co_free) };
    let mf_startup: MfStartupFn = unsafe { std::mem::transmute(mf_startup) };
    let mf_shutdown: MfShutdownFn = unsafe { std::mem::transmute(mf_shutdown) };
    let mft_enum_ex: MftEnumExFn = unsafe { std::mem::transmute(mft_enum_ex) };

    let com_hr = unsafe { co_init(ptr::null(), COINIT_MULTITHREADED) };
    let should_co_uninit = com_hr >= 0;
    if com_hr < 0 && com_hr != RPC_E_CHANGED_MODE {
        return HardwareEncoderInventory {
            media_foundation_available: false,
            encoders: Vec::new(),
            preferred_h264: None,
            preferred_hevc: None,
            error: Some(format!("CoInitializeEx failed (0x{:08x})", com_hr as u32)),
        };
    }

    let mf_hr = unsafe { mf_startup(MF_VERSION, MFSTARTUP_LITE) };
    if mf_hr < 0 {
        if should_co_uninit {
            unsafe { co_uninit() };
        }
        return HardwareEncoderInventory {
            media_foundation_available: false,
            encoders: Vec::new(),
            preferred_h264: None,
            preferred_hevc: None,
            error: Some(format!("MFStartup failed (0x{:08x})", mf_hr as u32)),
        };
    }

    let input_nv12 = MftRegisterTypeInfo {
        major_type: MF_MEDIA_TYPE_VIDEO,
        subtype: MF_VIDEO_FORMAT_NV12,
    };
    let mut encoders: Vec<HardwareEncoderInfo> = Vec::new();
    let mut enumeration_error = None;
    for (codec, subtype) in [
        (HardwareVideoCodec::H264, MF_VIDEO_FORMAT_H264),
        (HardwareVideoCodec::Hevc, MF_VIDEO_FORMAT_HEVC),
    ] {
        let output_type = MftRegisterTypeInfo {
            major_type: MF_MEDIA_TYPE_VIDEO,
            subtype,
        };
        let mut activates: *mut *mut c_void = ptr::null_mut();
        let mut count: u32 = 0;
        let hr = unsafe {
            mft_enum_ex(
                MFT_CATEGORY_VIDEO_ENCODER,
                MFT_ENUM_FLAG_HARDWARE | MFT_ENUM_FLAG_SORTANDFILTER,
                &input_nv12,
                &output_type,
                &mut activates,
                &mut count,
            )
        };
        if hr < 0 {
            enumeration_error = Some(format!(
                "MFTEnumEx({codec:?}) failed (0x{:08x})",
                hr as u32
            ));
        } else if !activates.is_null() {
            for index in 0..count as usize {
                let item = unsafe { *activates.add(index) };
                if !item.is_null() {
                    let friendly_name = unsafe { read_mft_friendly_name(item) }
                        .unwrap_or_else(|| "Unknown Hardware Video Encoder".into());
                    let clsid = unsafe { read_mft_clsid(item) };
                    let vendor = classify_encoder_vendor(&friendly_name);
                    let info = HardwareEncoderInfo {
                        codec,
                        friendly_name,
                        clsid,
                        vendor,
                        accepts_nv12: true,
                    };
                    if !encoders.iter().any(|existing| {
                        existing.codec == info.codec
                            && existing.clsid == info.clsid
                            && existing.friendly_name == info.friendly_name
                    }) {
                        encoders.push(info);
                    }
                    unsafe { release_com(item) };
                }
            }
            unsafe { co_free(activates.cast()) };
        }
    }

    unsafe {
        let _ = mf_shutdown();
        if should_co_uninit {
            co_uninit();
        }
    }

    let preferred_h264 = select_preferred_encoder(&encoders, HardwareVideoCodec::H264);
    let preferred_hevc = select_preferred_encoder(&encoders, HardwareVideoCodec::Hevc);
    HardwareEncoderInventory {
        media_foundation_available: true,
        encoders,
        preferred_h264,
        preferred_hevc,
        error: enumeration_error,
    }
}

#[cfg(test)]
mod tests;
