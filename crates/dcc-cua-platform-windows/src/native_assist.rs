//! Native Windows desktop helpers exposed through `dcc-cua-sdk` and
//! `dcc_cua_sdk.dll`:
//!
//! 1. [`open_url`] — strict `http://`/`https://` shell URL launcher
//!    (in-process `ShellExecuteW`).
//! 2. [`snapshot_ui_elements`] — compact interactive Windows UI Automation (UIA)
//!    element table (`#1..#N`) with virtual-desktop bounds, center points, and
//!    strict password/credential redaction (delegates to a per-call
//!    `UiaSession`, which runs PowerShell under the hood).
//! 3. [`capture_desktop_frame`] — fast primary-monitor BGRA desktop capture
//!    compatible with `NativeCapturedFrame::encode_jpeg` (in-process GDI,
//!    respecting `WDA_EXCLUDEFROMCAPTURE` overlays such as GuideKit).

use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use std::ptr;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetThreadDpiAwarenessContext,
};
use windows_sys::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BitBlt, CreateCompatibleDC, CreateDIBSection,
    DIB_RGB_COLORS, DeleteDC, DeleteObject, GdiFlush, GetDC, ReleaseDC, SRCCOPY, SelectObject,
};
use windows_sys::Win32::UI::Shell::ShellExecuteW;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GetSystemMetrics, SM_CXSCREEN, SM_CYSCREEN, SW_SHOWNORMAL,
};

use crate::contracts::UiaTarget;
use crate::native_session::NativeCapturedFrame;
use crate::windows::UiaSession;

const MAX_URL_LEN: usize = 2048;
const DEFAULT_MAX_UI_ELEMENTS: usize = 48;
static DESKTOP_FRAME_SEQ: AtomicU64 = AtomicU64::new(1);

/// Compact interactive UI control extracted from Windows UI Automation.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct NativeUiElement {
    /// 1-based reference id (`#1..#N`) for deterministic model targeting.
    pub id: u32,
    pub role: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<String>,
    /// Virtual-desktop physical bounds `[x, y, width, height]`.
    pub bounds: [i32; 4],
    /// Virtual-desktop physical click center `[cx, cy]`.
    pub center: [i32; 2],
    pub enabled: bool,
    pub focused: bool,
    pub editable: bool,
}

/// Compact UIA element snapshot for a target window.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct NativeUiSnapshot {
    pub pid: u32,
    pub window_id: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub document_title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub document_url: Option<String>,
    pub elements: Vec<NativeUiElement>,
    pub elapsed_ms: u64,
}

/// Strictly validate an external web URL before handing it to `ShellExecuteW`.
/// Only `http://` and `https://` URLs without control chars, whitespace, or
/// shell/quoting delimiters are accepted.
pub fn validate_open_url(raw: &str) -> Result<&str, String> {
    let url = raw.trim();
    if url.len() < 8 || url.len() > MAX_URL_LEN {
        return Err("URL length out of range".into());
    }
    let lower = url.to_ascii_lowercase();
    let host_part = lower
        .strip_prefix("https://")
        .or_else(|| lower.strip_prefix("http://"))
        .ok_or_else(|| "only http:// and https:// URLs are allowed".to_owned())?;
    let host = host_part.split(['/', '?', '#']).next().unwrap_or("");
    if host.is_empty() || host.starts_with('.') {
        return Err("URL host is empty or invalid".into());
    }
    if url.chars().any(|c| {
        c.is_control()
            || c.is_whitespace()
            || matches!(c, '"' | '\'' | '`' | '<' | '>' | '\\' | '|')
    }) {
        return Err("URL contains disallowed characters".into());
    }
    Ok(url)
}

/// Open a validated `http://` or `https://` URL in the user's default browser
/// directly in-process via `ShellExecuteW` (zero `cmd.exe` / sidecar spawn).
pub fn open_url(url: &str) -> Result<(), String> {
    let clean = validate_open_url(url)?;
    let verb = to_wide("open");
    let target = to_wide(clean);
    // SAFETY: `ShellExecuteW` receives valid NUL-terminated UTF-16 strings for a
    // strictly validated `http(s)` URL.
    let rc = unsafe {
        ShellExecuteW(
            ptr::null_mut(),
            verb.as_ptr(),
            target.as_ptr(),
            ptr::null(),
            ptr::null(),
            SW_SHOWNORMAL,
        ) as isize
    };
    if rc <= 32 {
        return Err(format!("ShellExecuteW failed opening URL (code={rc})"));
    }
    Ok(())
}

/// Extract interactive UIA elements from a raw normalized snapshot JSON value.
/// Password and credential fields are always skipped/redacted.
pub fn extract_interactive_ui_elements(
    pid: u32,
    window_id: u64,
    raw_snapshot: &Value,
    max_elements: usize,
    elapsed_ms: u64,
) -> NativeUiSnapshot {
    let cap = max_elements.clamp(1, 128);
    let document_title = raw_snapshot
        .get("document_title")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| truncate_chars(s, 96));
    let document_url = raw_snapshot
        .get("document_url")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| truncate_chars(s, 180));

    let mut elements = Vec::new();
    let Some(items) = raw_snapshot.get("elements").and_then(Value::as_array) else {
        return NativeUiSnapshot {
            pid,
            window_id,
            document_title,
            document_url,
            elements,
            elapsed_ms,
        };
    };

    for item in items {
        if elements.len() >= cap {
            break;
        }
        if item
            .get("offscreen")
            .and_then(Value::as_bool)
            .unwrap_or(false)
        {
            continue;
        }
        let is_password = item
            .get("is_password")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let policy_cat = item
            .get("policy_category")
            .and_then(Value::as_str)
            .unwrap_or("");
        if is_password || policy_cat == "credential" {
            continue;
        }
        let Some(bounds) = parse_bounds(item.get("bounds")) else {
            continue;
        };
        if bounds[2] < 4 || bounds[3] < 4 {
            continue;
        }
        let role = item
            .get("role")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_owned();
        let name = item
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_owned();
        let enabled = item.get("enabled").and_then(Value::as_bool).unwrap_or(true);
        let focused = item
            .get("focused")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let invoke = item
            .get("invoke_pattern_available")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let editable = item
            .get("value_pattern_available")
            .and_then(Value::as_bool)
            .unwrap_or(false)
            || is_edit_role(&role);

        if !is_interactive_role(&role) && !invoke && !editable {
            continue;
        }
        if name.is_empty() && !editable && !focused {
            continue;
        }

        let value = item
            .get("value")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| truncate_chars(s, 48));

        let cx = bounds[0].saturating_add(bounds[2] / 2);
        let cy = bounds[1].saturating_add(bounds[3] / 2);
        let id = (elements.len() as u32) + 1;
        elements.push(NativeUiElement {
            id,
            role,
            name: truncate_chars(&name, 64),
            value,
            bounds,
            center: [cx, cy],
            enabled,
            focused,
            editable,
        });
    }

    NativeUiSnapshot {
        pid,
        window_id,
        document_title,
        document_url,
        elements,
        elapsed_ms,
    }
}

/// Capture a compact interactive UIA element table for `(pid, hwnd)` in-process.
pub fn snapshot_ui_elements(
    pid: u32,
    hwnd: u64,
    max_nodes: u32,
    max_depth: u32,
) -> Result<NativeUiSnapshot, String> {
    if pid == 0 || hwnd == 0 {
        return Err("pid and hwnd must be non-zero".into());
    }
    let started = Instant::now();
    let mut session = UiaSession::new(UiaTarget {
        process_id: pid,
        window_handle: hwnd,
    });
    let raw = session
        .snapshot(max_nodes.clamp(24, 240), max_depth.clamp(2, 10), false)
        .map_err(|err| format!("UIA snapshot failed: {err}"))?;
    let elapsed_ms = started.elapsed().as_millis() as u64;
    Ok(extract_interactive_ui_elements(
        pid,
        hwnd,
        &raw,
        DEFAULT_MAX_UI_ELEMENTS,
        elapsed_ms,
    ))
}

/// Capture the primary desktop monitor in-process as top-down 32bpp BGRA.
/// Windows overlays marked `WDA_EXCLUDEFROMCAPTURE` (including GuideKit) are
/// automatically excluded by DWM.
pub fn capture_desktop_frame() -> Result<NativeCapturedFrame, String> {
    let started = Instant::now();
    let prev_dpi =
        unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    let _dpi_restore = DpiRestoreGuard(prev_dpi);

    let width = unsafe { GetSystemMetrics(SM_CXSCREEN) };
    let height = unsafe { GetSystemMetrics(SM_CYSCREEN) };
    if width <= 0 || height <= 0 {
        return Err("primary monitor dimensions unavailable".into());
    }
    let screen_dc = unsafe { GetDC(ptr::null_mut()) };
    if screen_dc.is_null() {
        return Err("GetDC(NULL) failed".into());
    }
    let mem_dc = unsafe { CreateCompatibleDC(screen_dc) };
    if mem_dc.is_null() {
        unsafe {
            ReleaseDC(ptr::null_mut(), screen_dc);
        }
        return Err("CreateCompatibleDC failed".into());
    }

    let bmi = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: width,
            biHeight: -height, // top-down DIB
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB,
            biSizeImage: 0,
            biXPelsPerMeter: 0,
            biYPelsPerMeter: 0,
            biClrUsed: 0,
            biClrImportant: 0,
        },
        bmiColors: [Default::default()],
    };
    let mut bits_ptr: *mut std::ffi::c_void = ptr::null_mut();
    let dib = unsafe {
        CreateDIBSection(
            mem_dc,
            &bmi,
            DIB_RGB_COLORS,
            &mut bits_ptr,
            ptr::null_mut(),
            0,
        )
    };
    if dib.is_null() || bits_ptr.is_null() {
        unsafe {
            DeleteDC(mem_dc);
            ReleaseDC(ptr::null_mut(), screen_dc);
        }
        return Err("CreateDIBSection failed".into());
    }

    let old = unsafe { SelectObject(mem_dc, dib) };
    let ok = unsafe { BitBlt(mem_dc, 0, 0, width, height, screen_dc, 0, 0, SRCCOPY) };
    let byte_len = (width as usize) * (height as usize) * 4;
    let bgra: Result<Vec<u8>, String> = if ok != 0 {
        // Flush pending GDI commands before reading the DIB backing memory.
        // SAFETY: Valid on the calling thread; ensures `BitBlt` pixels are committed.
        let _ = unsafe { GdiFlush() };
        // SAFETY: `bits_ptr` points to a valid `width * height * 4` BGRA buffer owned by `dib`.
        let slice = unsafe { std::slice::from_raw_parts(bits_ptr as *const u8, byte_len) };
        let mut buf = slice.to_vec();
        // Force opaque alpha so downstream encoders treat every pixel consistently.
        for px in buf.as_chunks_mut::<4>().0 {
            px[3] = 255;
        }
        Ok(buf)
    } else {
        Err("BitBlt primary desktop capture failed".to_owned())
    };

    unsafe {
        SelectObject(mem_dc, old);
        DeleteObject(dib);
        DeleteDC(mem_dc);
        ReleaseDC(ptr::null_mut(), screen_dc);
    }

    let bgra = bgra?;
    let seq = DESKTOP_FRAME_SEQ.fetch_add(1, Ordering::Relaxed);
    Ok(NativeCapturedFrame {
        width: width as u32,
        height: height as u32,
        bounds: [0, 0, width, height],
        dpi: 96,
        sequence: seq,
        capture_ms: started.elapsed().as_millis() as u64,
        reused_cached: false,
        bgra: Arc::new(bgra),
    })
}

struct DpiRestoreGuard(windows::Win32::UI::HiDpi::DPI_AWARENESS_CONTEXT);

impl Drop for DpiRestoreGuard {
    fn drop(&mut self) {
        if !self.0.0.is_null() {
            unsafe {
                let _ = SetThreadDpiAwarenessContext(self.0);
            }
        }
    }
}

fn to_wide(text: &str) -> Vec<u16> {
    OsStr::new(text).encode_wide().chain(Some(0)).collect()
}

fn truncate_chars(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        text.to_owned()
    } else {
        let mut out: String = text.chars().take(max_chars.saturating_sub(1)).collect();
        out.push('…');
        out
    }
}

fn parse_bounds(raw: Option<&Value>) -> Option<[i32; 4]> {
    let val = raw?;
    if let Some(arr) = val.as_array()
        && arr.len() == 4
    {
        return Some([
            arr[0].as_i64()? as i32,
            arr[1].as_i64()? as i32,
            arr[2].as_i64()? as i32,
            arr[3].as_i64()? as i32,
        ]);
    }
    let obj = val.as_object()?;
    let x = obj.get("x").or_else(|| obj.get("left"))?.as_f64()? as i32;
    let y = obj.get("y").or_else(|| obj.get("top"))?.as_f64()? as i32;
    let w = obj
        .get("width")
        .or_else(|| obj.get("w"))
        .and_then(Value::as_f64)
        .map(|v| v as i32)
        .or_else(|| {
            obj.get("right")
                .and_then(Value::as_f64)
                .map(|r| (r as i32) - x)
        })?;
    let h = obj
        .get("height")
        .or_else(|| obj.get("h"))
        .and_then(Value::as_f64)
        .map(|v| v as i32)
        .or_else(|| {
            obj.get("bottom")
                .and_then(Value::as_f64)
                .map(|b| (b as i32) - y)
        })?;
    Some([x, y, w, h])
}

fn is_edit_role(role: &str) -> bool {
    matches!(
        role.to_ascii_lowercase().as_str(),
        "edit" | "textbox" | "searchbox" | "combobox" | "spinbutton" | "document"
    )
}

fn is_interactive_role(role: &str) -> bool {
    matches!(
        role.to_ascii_lowercase().as_str(),
        "button"
            | "edit"
            | "textbox"
            | "searchbox"
            | "link"
            | "hyperlink"
            | "tab"
            | "tabitem"
            | "menuitem"
            | "checkbox"
            | "radiobutton"
            | "combobox"
            | "listitem"
            | "treeitem"
            | "slider"
            | "togglebutton"
            | "splitbutton"
    )
}
