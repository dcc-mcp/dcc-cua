//! Lightweight Win32 desktop window inspection, surfacing, process liveness,
//! and graceful `WM_CLOSE` enumeration primitives backing `dcc_cua_sdk::desktop`.

use std::ffi::OsString;
use std::os::windows::ffi::OsStringExt;
use std::path::Path;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use windows::Win32::Foundation::{HWND as WinHwnd, RECT as WinRect};
use windows::Win32::Graphics::Dwm::{DWMWA_EXTENDED_FRAME_BOUNDS, DwmGetWindowAttribute};
use windows_sys::Win32::Foundation::{CloseHandle, HWND, LPARAM, RECT, TRUE, WAIT_TIMEOUT};
use windows_sys::Win32::System::Threading::{
    AttachThreadInput, GetCurrentThreadId, OpenProcess, PROCESS_NAME_WIN32,
    PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE, QueryFullProcessImageNameW,
    WaitForSingleObject,
};
use windows_sys::Win32::UI::HiDpi::GetDpiForWindow;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP, SendInput, VK_MENU,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    ASFW_ANY, AllowSetForegroundWindow, BringWindowToTop, EnumWindows, GA_ROOTOWNER, GW_OWNER,
    GWL_EXSTYLE, GetAncestor, GetClassNameW, GetForegroundWindow, GetWindow, GetWindowLongPtrW,
    GetWindowRect, GetWindowTextLengthW, GetWindowTextW, GetWindowThreadProcessId, HWND_NOTOPMOST,
    HWND_TOPMOST, IsIconic, IsWindow, IsWindowVisible, PostMessageW, SW_RESTORE,
    SWP_ASYNCWINDOWPOS, SWP_NOMOVE, SWP_NOSIZE, SWP_SHOWWINDOW, SetForegroundWindow, SetWindowPos,
    ShowWindowAsync, SwitchToThisWindow, WM_CLOSE, WS_EX_TOPMOST,
};
use windows_sys::core::BOOL;

use crate::native_session::{NativeWindowInfo, PmV2DpiGuard};

/// Top-level unowned application window discovered by [`enumerate_closable_windows`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClosableWindowInfo {
    pub hwnd: u64,
    pub pid: u32,
    pub proc_stem: String,
    pub title: String,
}

fn query_process_image_path(pid: u32) -> Option<String> {
    if pid == 0 {
        return None;
    }
    // SAFETY: Read-only image path query for `pid`; handle is closed before returning.
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if handle.is_null() {
            return None;
        }
        let mut buf = [0u16; 1024];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(handle, PROCESS_NAME_WIN32, buf.as_mut_ptr(), &mut len);
        let _ = CloseHandle(handle);
        if ok == 0 || len == 0 {
            return None;
        }
        Some(
            OsString::from_wide(&buf[..len as usize])
                .to_string_lossy()
                .into_owned(),
        )
    }
}

fn read_window_title(hwnd: HWND) -> String {
    // SAFETY: Read-only title query on a live HWND with stack/heap UTF-16 buffer.
    unsafe {
        let len = GetWindowTextLengthW(hwnd);
        if len <= 0 {
            return String::new();
        }
        let mut buf = vec![0u16; (len as usize) + 1];
        let written = GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32);
        if written <= 0 {
            return String::new();
        }
        String::from_utf16_lossy(&buf[..written as usize])
    }
}

fn read_window_class(hwnd: HWND) -> String {
    let mut buf = [0u16; 256];
    // SAFETY: Read-only class name query into stack-allocated UTF-16 buffer.
    let len = unsafe { GetClassNameW(hwnd, buf.as_mut_ptr(), buf.len() as i32) };
    if len <= 0 {
        return String::new();
    }
    String::from_utf16_lossy(&buf[..len as usize])
}

fn read_physical_bounds(hwnd: HWND) -> [i32; 4] {
    let mut dwm_rect = WinRect::default();
    let win_hwnd = WinHwnd(hwnd);
    // SAFETY: Read-only DWM extended frame bounds query into stack struct.
    let dwm_ok = unsafe {
        DwmGetWindowAttribute(
            win_hwnd,
            DWMWA_EXTENDED_FRAME_BOUNDS,
            (&raw mut dwm_rect).cast(),
            std::mem::size_of::<WinRect>() as u32,
        )
    }
    .is_ok();
    if dwm_ok {
        let w = dwm_rect.right - dwm_rect.left;
        let h = dwm_rect.bottom - dwm_rect.top;
        if w > 0 && h > 0 {
            return [dwm_rect.left, dwm_rect.top, w, h];
        }
    }
    let mut rect = RECT {
        left: 0,
        top: 0,
        right: 0,
        bottom: 0,
    };
    // SAFETY: Read-only Win32 window rect query into stack struct.
    if unsafe { GetWindowRect(hwnd, &mut rect) } != 0 {
        let w = rect.right - rect.left;
        let h = rect.bottom - rect.top;
        if w > 0 && h > 0 {
            return [rect.left, rect.top, w, h];
        }
    }
    [0, 0, 0, 0]
}

/// Returns `true` when the given OS process ID is currently alive.
#[must_use]
pub fn process_alive(pid: u32) -> bool {
    if pid == 0 {
        return false;
    }
    // SAFETY: Read-only process liveness probe; handle is closed before returning.
    unsafe {
        let handle = OpenProcess(PROCESS_SYNCHRONIZE, 0, pid);
        if handle.is_null() {
            return false;
        }
        let alive = WaitForSingleObject(handle, 0) == WAIT_TIMEOUT;
        let _ = CloseHandle(handle);
        alive
    }
}

/// Returns the raw Win32 `HWND` of the current foreground window, if any.
#[must_use]
pub fn foreground_hwnd() -> Option<u64> {
    // SAFETY: Read-only Win32 foreground window query.
    let hwnd = unsafe { GetForegroundWindow() };
    (!hwnd.is_null()).then_some(hwnd as usize as u64)
}

/// Returns the Win32 window class name of the current foreground window, if any.
#[must_use]
pub fn foreground_window_class() -> Option<String> {
    // SAFETY: Read-only Win32 foreground window query.
    let hwnd = unsafe { GetForegroundWindow() };
    if hwnd.is_null() {
        return None;
    }
    let class = read_window_class(hwnd);
    (!class.is_empty()).then_some(class)
}

/// Inspect a single Win32 `HWND` in O(1) time without enumerating every
/// desktop window. Works for both top-level application windows and owned
/// modal dialogs (such as `#32770` OS file pickers and settings dialogs).
#[must_use]
pub fn inspect_hwnd_target(hwnd_u64: u64) -> Option<NativeWindowInfo> {
    if hwnd_u64 == 0 {
        return None;
    }
    let _dpi = PmV2DpiGuard::enter();
    let hwnd = hwnd_u64 as usize as HWND;
    if hwnd.is_null() {
        return None;
    }
    // SAFETY: Read-only Win32 queries on a validated HWND.
    unsafe {
        if IsWindow(hwnd) == 0 {
            return None;
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, &mut pid);
        if pid == 0 {
            return None;
        }
        let visible = IsWindowVisible(hwnd) != 0;
        let minimized = IsIconic(hwnd) != 0;
        let bounds = read_physical_bounds(hwnd);
        let dpi = GetDpiForWindow(hwnd).max(96);
        let class_name = read_window_class(hwnd);
        let title = read_window_title(hwnd);
        let direct_owner = GetWindow(hwnd, GW_OWNER);
        let owner_window_id = if !direct_owner.is_null() {
            let id = direct_owner as usize as u64;
            (id != 0 && id != hwnd_u64).then_some(id)
        } else {
            let root_owner = GetAncestor(hwnd, GA_ROOTOWNER);
            let id = root_owner as usize as u64;
            (id != 0 && id != hwnd_u64).then_some(id)
        };
        let app_name = query_process_image_path(pid)
            .and_then(|full| {
                Path::new(&full)
                    .file_name()
                    .and_then(|name| name.to_str())
                    .map(str::to_owned)
            })
            .unwrap_or_default();
        let is_foreground = foreground_hwnd() == Some(hwnd_u64);
        Some(NativeWindowInfo {
            pid,
            window_id: hwnd_u64,
            title,
            app_name,
            class_name,
            owner_window_id,
            bounds,
            dpi,
            is_foreground,
            minimized,
            visible,
        })
    }
}

/// Restore (if minimized) and bring a live Win32 `HWND` to the foreground,
/// falling back to an unlocked `Alt` key-up + `SwitchToThisWindow` sequence
/// when Windows Foreground Lock rejects background activation.
#[must_use]
pub fn surface_hwnd(hwnd_u64: u64) -> bool {
    if hwnd_u64 == 0 {
        return false;
    }
    let hwnd = hwnd_u64 as usize as HWND;
    if hwnd.is_null() {
        return false;
    }
    // SAFETY: Standard Win32 activation sequence guarded by `IsWindow` check;
    // `AttachThreadInput` is always paired with a matching detach call.
    unsafe {
        if IsWindow(hwnd) == 0 {
            return false;
        }
        if IsIconic(hwnd) != 0 {
            let _ = ShowWindowAsync(hwnd, SW_RESTORE);
        }
        let was_topmost = (GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST) != 0;
        let _ = AllowSetForegroundWindow(ASFW_ANY);
        let fg = GetForegroundWindow();
        let fg_tid = if !fg.is_null() {
            GetWindowThreadProcessId(fg, std::ptr::null_mut())
        } else {
            0
        };
        let cur_tid = GetCurrentThreadId();
        let attached =
            fg_tid != 0 && fg_tid != cur_tid && AttachThreadInput(cur_tid, fg_tid, 1) != 0;
        let flags = SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW | SWP_ASYNCWINDOWPOS;
        SetWindowPos(hwnd, HWND_TOPMOST, 0, 0, 0, 0, flags);
        if !was_topmost {
            SetWindowPos(hwnd, HWND_NOTOPMOST, 0, 0, 0, 0, flags);
        }
        BringWindowToTop(hwnd);
        let _ = SetForegroundWindow(hwnd);
        if attached {
            AttachThreadInput(cur_tid, fg_tid, 0);
        }
        if foreground_hwnd() == Some(hwnd_u64) {
            return true;
        }
        // Fallback when Windows Foreground Lock rejects background-triggered
        // activation: emit a lone Alt key-up pulse (unlocks foreground transfer
        // without opening a menu bar) followed by `SwitchToThisWindow`.
        let mut alt_up: INPUT = std::mem::zeroed();
        alt_up.r#type = INPUT_KEYBOARD;
        alt_up.Anonymous = INPUT_0 {
            ki: KEYBDINPUT {
                wVk: VK_MENU,
                wScan: 0,
                dwFlags: KEYEVENTF_KEYUP,
                time: 0,
                dwExtraInfo: 0,
            },
        };
        SendInput(1, &alt_up, std::mem::size_of::<INPUT>() as i32);
        SwitchToThisWindow(hwnd, 1);
        BringWindowToTop(hwnd);
        let _ = SetForegroundWindow(hwnd);
    }
    for _ in 0..8 {
        if foreground_hwnd() == Some(hwnd_u64) {
            return true;
        }
        std::thread::sleep(Duration::from_millis(12));
    }
    foreground_hwnd() == Some(hwnd_u64)
}

/// Enumerate visible, unowned top-level windows (including minimized taskbar
/// windows) excluding `self_pid`.
#[must_use]
pub fn enumerate_closable_windows(self_pid: u32) -> Vec<ClosableWindowInfo> {
    struct Ctx {
        self_pid: u32,
        out: Vec<ClosableWindowInfo>,
    }

    unsafe extern "system" fn callback(hwnd: HWND, lparam: LPARAM) -> BOOL {
        // SAFETY: `lparam` points to stack-owned `Ctx` for the synchronous `EnumWindows` call.
        unsafe {
            let ctx = &mut *(lparam as *mut Ctx);
            if IsWindowVisible(hwnd) == 0 {
                return TRUE;
            }
            if !GetWindow(hwnd, GW_OWNER).is_null() {
                return TRUE;
            }
            let mut pid = 0u32;
            GetWindowThreadProcessId(hwnd, &mut pid);
            if pid == 0 || pid == ctx.self_pid {
                return TRUE;
            }
            let title = read_window_title(hwnd).trim().to_owned();
            let Some(full) = query_process_image_path(pid) else {
                return TRUE;
            };
            let proc_stem = Path::new(&full)
                .file_stem()
                .map(|stem| stem.to_string_lossy().into_owned())
                .unwrap_or_default();
            if proc_stem.is_empty() {
                return TRUE;
            }
            ctx.out.push(ClosableWindowInfo {
                hwnd: hwnd as usize as u64,
                pid,
                proc_stem,
                title,
            });
            TRUE
        }
    }

    let mut ctx = Ctx {
        self_pid,
        out: Vec::new(),
    };
    // SAFETY: Synchronous enumeration with stack-owned context pointer.
    unsafe {
        let _ = EnumWindows(Some(callback), (&raw mut ctx) as LPARAM);
    }
    ctx.out
}

/// Post a graceful asynchronous `WM_CLOSE` message to a live `HWND`.
#[must_use]
pub fn post_wm_close_nonblocking(hwnd_u64: u64) -> bool {
    if hwnd_u64 == 0 {
        return false;
    }
    let hwnd = hwnd_u64 as usize as HWND;
    if hwnd.is_null() {
        return false;
    }
    // SAFETY: Validates handle liveness before posting asynchronous `WM_CLOSE`.
    unsafe { IsWindow(hwnd) != 0 && PostMessageW(hwnd, WM_CLOSE, 0, 0) != 0 }
}

#[cfg(test)]
mod tests;
