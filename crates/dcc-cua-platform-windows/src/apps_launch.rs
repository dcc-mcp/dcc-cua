//! In-process Windows installed-application discovery (with shared warm cache),
//! direct Win32 application launching (`ShellExecuteExW`), window readiness
//! waiting, and GPU/cache runtime capability probing.
//!
//! Designed so `dcc_cua_sdk.dll` hosts (Rust, C/C++, Python, Node.js) never
//! need to spawn a short-lived `dcc-cua.exe` sidecar for `apps`, `launch`, or
//! `wait-window`, while still reading and populating the shared warm cache
//! whenever a resident `dcc-cua` service or sibling DLL host is present.

use std::collections::{BTreeMap, HashSet};
use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use windows_sys::Win32::Foundation::{CloseHandle, GetLastError, HANDLE};
use windows_sys::Win32::System::Threading::{
    CREATE_BREAKAWAY_FROM_JOB, CREATE_DEFAULT_ERROR_MODE, CREATE_NEW_CONSOLE,
    CREATE_NEW_PROCESS_GROUP, CREATE_NO_WINDOW, CreateProcessW, DeleteProcThreadAttributeList,
    EXTENDED_STARTUPINFO_PRESENT, GetProcessId, InitializeProcThreadAttributeList,
    LPPROC_THREAD_ATTRIBUTE_LIST, OpenProcess, PROC_THREAD_ATTRIBUTE_PARENT_PROCESS,
    PROCESS_CREATE_PROCESS, PROCESS_INFORMATION, PROCESS_QUERY_LIMITED_INFORMATION,
    QueryFullProcessImageNameW, STARTF_USESHOWWINDOW, STARTUPINFOEXW, STARTUPINFOW,
    UpdateProcThreadAttribute,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP, KEYEVENTF_UNICODE, SendInput,
    VK_LWIN, VK_RETURN,
};
use windows_sys::Win32::UI::Shell::{
    SEE_MASK_FLAG_NO_UI, SEE_MASK_NOASYNC, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW,
    ShellExecuteExW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GetForegroundWindow, GetShellWindow, GetWindowThreadProcessId, SW_SHOWMINNOACTIVE,
    SW_SHOWNORMAL,
};

use crate::hardware_encoders::{HardwareEncoderInventory, enumerate_hardware_encoders};
use crate::native_session::{NativeWindowInfo, list_visible_windows};

const CACHE_SCHEMA: &str = "dcc-cua/installed-apps-cache/v2";
const WARM_CACHE_TTL_SECS: u64 = 300;
const MAX_SCAN_DEPTH: usize = 3;
const MAX_APPS: usize = 512;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InstalledAppInfo {
    pub name: String,
    pub launch_path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub aumid: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub process_name: Option<String>,
    pub source: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InstalledAppsCatalog {
    pub apps: Vec<InstalledAppInfo>,
    pub from_warm_cache: bool,
    pub cache_age_secs: Option<u64>,
    pub elapsed_ms: u64,
}

#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(default)]
pub struct LaunchAppRequest {
    pub name: Option<String>,
    pub path: Option<String>,
    pub launch_path: Option<String>,
    pub aumid: Option<String>,
    pub arguments: Vec<String>,
    pub new_instance: bool,
    pub start_minimized: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LaunchAppResult {
    pub ok: bool,
    pub pid: Option<u32>,
    pub launch_kind: String,
    pub target: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(default)]
pub struct WaitForWindowQuery {
    pub pid: Option<u32>,
    pub process_name: Option<String>,
    pub title_contains: Option<String>,
    pub timeout_ms: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NativeRuntimeCapabilities {
    pub platform: String,
    pub wgc_d3d11: bool,
    pub wic_jpeg: bool,
    pub human_takeover_hook: bool,
    pub warm_cache_available: bool,
    pub warm_cache_age_secs: Option<u64>,
    pub resident_host_detected: bool,
    pub hardware_encoders: HardwareEncoderInventory,
}

#[derive(Debug, Serialize, Deserialize)]
struct WarmAppsCacheFile {
    schema: String,
    updated_at_epoch_secs: u64,
    source_pid: u32,
    apps: Vec<InstalledAppInfo>,
}

fn unix_epoch_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

fn cache_dir() -> Option<PathBuf> {
    if let Ok(explicit) = std::env::var("DCC_CUA_CACHE_DIR")
        && !explicit.trim().is_empty()
    {
        return Some(PathBuf::from(explicit));
    }
    std::env::var_os("LOCALAPPDATA").map(|local| PathBuf::from(local).join("dcc-cua").join("cache"))
}

fn apps_cache_path() -> Option<PathBuf> {
    cache_dir().map(|d| d.join("installed_apps.v2.json"))
}

fn read_warm_apps_cache() -> Option<(Vec<InstalledAppInfo>, u64)> {
    let path = apps_cache_path()?;
    let bytes = std::fs::read(path).ok()?;
    let parsed: WarmAppsCacheFile = serde_json::from_slice(&bytes).ok()?;
    if parsed.schema != CACHE_SCHEMA || parsed.apps.is_empty() {
        return None;
    }
    let age = unix_epoch_secs().saturating_sub(parsed.updated_at_epoch_secs);
    (age <= WARM_CACHE_TTL_SECS).then_some((parsed.apps, age))
}

fn write_warm_apps_cache(apps: &[InstalledAppInfo]) {
    let Some(path) = apps_cache_path() else {
        return;
    };
    let Some(parent) = path.parent() else {
        return;
    };
    if std::fs::create_dir_all(parent).is_err() {
        return;
    }
    let payload = WarmAppsCacheFile {
        schema: CACHE_SCHEMA.into(),
        updated_at_epoch_secs: unix_epoch_secs(),
        source_pid: std::process::id(),
        apps: apps.to_vec(),
    };
    let Ok(bytes) = serde_json::to_vec(&payload) else {
        return;
    };
    let tmp = parent.join(format!("installed_apps.{}.tmp", std::process::id()));
    if std::fs::write(&tmp, bytes).is_ok() {
        let _ = std::fs::rename(&tmp, &path);
    }
}

fn is_noise_shortcut(stem_lower: &str) -> bool {
    stem_lower.contains("uninstall")
        || stem_lower.contains("卸载")
        || stem_lower.contains("readme")
        || stem_lower.contains("license")
        || stem_lower.contains("documentation")
        || stem_lower.contains("help")
        || stem_lower.contains("website")
        || stem_lower.contains("manual")
}

fn read_u16_le(bytes: &[u8], off: usize) -> Option<u16> {
    let slice: [u8; 2] = bytes.get(off..off.checked_add(2)?)?.try_into().ok()?;
    Some(u16::from_le_bytes(slice))
}

fn read_u32_le(bytes: &[u8], off: usize) -> Option<u32> {
    let slice: [u8; 4] = bytes.get(off..off.checked_add(4)?)?.try_into().ok()?;
    Some(u32::from_le_bytes(slice))
}

fn read_utf16_nul(bytes: &[u8], start: usize, limit: usize) -> Option<String> {
    let slice = bytes.get(start..limit)?;
    let mut units = Vec::new();
    for pair in slice.as_chunks::<2>().0 {
        let u = u16::from_le_bytes(*pair);
        if u == 0 {
            break;
        }
        units.push(u);
    }
    (!units.is_empty()).then(|| String::from_utf16_lossy(&units))
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn MultiByteToWideChar(
        code_page: u32,
        dw_flags: u32,
        lp_multi_byte_str: *const u8,
        cb_multi_byte: i32,
        lp_wide_char_str: *mut u16,
        cch_wide_char: i32,
    ) -> i32;
}

fn decode_windows_ansi(bytes: &[u8]) -> Option<String> {
    if bytes.is_empty() {
        return None;
    }
    let len = i32::try_from(bytes.len()).ok()?;
    // `CP_ACP = 0`: decode legacy MS-SHLLINK ANSI bytes with the system code page.
    // SAFETY: `bytes` is valid for `len` bytes and output buffer is sized from the query call.
    let needed = unsafe { MultiByteToWideChar(0, 0, bytes.as_ptr(), len, std::ptr::null_mut(), 0) };
    if needed <= 0 {
        return Some(String::from_utf8_lossy(bytes).into_owned());
    }
    let mut wide = vec![0u16; needed as usize];
    // SAFETY: `wide` has capacity `needed` UTF-16 code units.
    let written =
        unsafe { MultiByteToWideChar(0, 0, bytes.as_ptr(), len, wide.as_mut_ptr(), needed) };
    if written <= 0 {
        return Some(String::from_utf8_lossy(bytes).into_owned());
    }
    wide.truncate(written as usize);
    Some(String::from_utf16_lossy(&wide))
}

fn read_ansi_nul(bytes: &[u8], start: usize, limit: usize) -> Option<String> {
    let slice = bytes.get(start..limit)?;
    let end = slice.iter().position(|&b| b == 0).unwrap_or(slice.len());
    (end > 0)
        .then(|| decode_windows_ansi(&slice[..end]))
        .flatten()
}

fn has_exe_suffix(value: &str) -> bool {
    let bytes = value.as_bytes();
    bytes.len() >= 4 && bytes[bytes.len() - 4..].eq_ignore_ascii_case(b".exe")
}

fn strip_launcher_suffix(stem: &str) -> Option<&str> {
    const SUFFIX: &[u8] = b"-launcher";
    let bytes = stem.as_bytes();
    if bytes.len() > SUFFIX.len()
        && bytes[bytes.len() - SUFFIX.len()..].eq_ignore_ascii_case(SUFFIX)
    {
        stem.get(..stem.len() - SUFFIX.len())
    } else {
        None
    }
}

fn expand_windows_env_vars(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut rest = raw;
    while let Some(open) = rest.find('%') {
        out.push_str(&rest[..open]);
        let after = &rest[open + 1..];
        let Some(close) = after.find('%') else {
            out.push('%');
            out.push_str(after);
            return out;
        };
        let key = &after[..close];
        if !key.is_empty()
            && let Some(val) = std::env::vars_os()
                .find(|(k, _)| k.to_str().is_some_and(|ks| ks.eq_ignore_ascii_case(key)))
                .and_then(|(_, v)| v.into_string().ok())
        {
            out.push_str(&val);
        } else {
            out.push('%');
            out.push_str(key);
            out.push('%');
        }
        rest = &after[close + 1..];
    }
    out.push_str(rest);
    out
}

/// Extract a clean Windows `.exe` path from a shortcut target string (quoted or
/// followed by trailing CLI arguments).
#[must_use]
pub fn extract_windows_exe(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let exe = if let Some(rest) = trimmed.strip_prefix('"') {
        let end = rest.find('"')?;
        &rest[..end]
    } else if has_exe_suffix(trimmed) {
        trimmed
    } else {
        let lower = trimmed.to_ascii_lowercase();
        let mut search_from = 0;
        let mut found = None;
        while let Some(rel) = lower[search_from..].find(".exe") {
            let end = search_from + rel + 4;
            if end == trimmed.len()
                || trimmed[end..]
                    .chars()
                    .next()
                    .is_some_and(char::is_whitespace)
            {
                found = Some(&trimmed[..end]);
                break;
            }
            search_from = end;
        }
        found?
    };
    let exe = exe.trim();
    has_exe_suffix(exe).then(|| exe.to_owned())
}

#[derive(Debug, Default)]
struct ParsedLnkInfo {
    candidates: Vec<String>,
    keep_shortcut: bool,
}

fn parse_windows_lnk_info(bytes: &[u8], lnk_dir: Option<&Path>) -> ParsedLnkInfo {
    const LNK_HEADER_SIZE: u32 = 0x4C;
    const HAS_TARGET_ID_LIST: u32 = 0x01;
    const HAS_LINK_INFO: u32 = 0x02;
    const HAS_NAME: u32 = 0x04;
    const HAS_RELATIVE_PATH: u32 = 0x08;
    const HAS_WORKING_DIR: u32 = 0x10;
    const HAS_ARGUMENTS: u32 = 0x20;
    const HAS_ICON_LOCATION: u32 = 0x40;
    const IS_UNICODE: u32 = 0x80;
    const FORCE_NO_LINK_INFO: u32 = 0x100;
    const RUN_AS_USER: u32 = 0x2000;
    const ENV_VAR_BLOCK_SIG: u32 = 0xA000_0001;

    if bytes.len() < 76 || read_u32_le(bytes, 0) != Some(LNK_HEADER_SIZE) {
        return ParsedLnkInfo::default();
    }
    let Some(flags) = read_u32_le(bytes, 20) else {
        return ParsedLnkInfo::default();
    };
    let is_unicode = (flags & IS_UNICODE) != 0;
    let force_no_link_info = (flags & FORCE_NO_LINK_INFO) != 0;
    let mut pos = 76usize;
    let mut info = ParsedLnkInfo {
        candidates: Vec::new(),
        keep_shortcut: (flags & RUN_AS_USER) != 0,
    };
    let mut push_candidate = |cand: String| {
        let trimmed = cand.trim();
        if !trimmed.is_empty()
            && !info
                .candidates
                .iter()
                .any(|existing: &String| existing.eq_ignore_ascii_case(trimmed))
        {
            info.candidates.push(trimmed.to_owned());
        }
    };

    if (flags & HAS_TARGET_ID_LIST) != 0 {
        let Some(id_size) = read_u16_le(bytes, pos) else {
            return info;
        };
        let Some(next) = pos
            .checked_add(2)
            .and_then(|p| p.checked_add(usize::from(id_size)))
        else {
            return info;
        };
        if next > bytes.len() {
            return info;
        }
        pos = next;
    }

    if (flags & HAS_LINK_INFO) != 0 {
        let li_start = pos;
        let Some(li_size) = read_u32_le(bytes, pos).map(|n| n as usize) else {
            return info;
        };
        let Some(li_end) = li_start.checked_add(li_size) else {
            return info;
        };
        if li_size >= 28 && li_end <= bytes.len() {
            let li_hdr_size = read_u32_le(bytes, pos + 4).unwrap_or(0);
            let li_flags = read_u32_le(bytes, pos + 8).unwrap_or(0);
            if !force_no_link_info && (li_flags & 0x01) != 0 {
                if li_hdr_size >= 0x24
                    && li_size >= 36
                    && let Some(u_base_off) = read_u32_le(bytes, pos + 28).map(|n| n as usize)
                    && u_base_off > 0
                    && let Some(base_pos) = li_start.checked_add(u_base_off)
                    && let Some(mut path) = read_utf16_nul(bytes, base_pos, li_end)
                {
                    if let Some(u_suf_off) = read_u32_le(bytes, pos + 32).map(|n| n as usize)
                        && u_suf_off > 0
                        && let Some(suf_pos) = li_start.checked_add(u_suf_off)
                        && let Some(suf) = read_utf16_nul(bytes, suf_pos, li_end)
                    {
                        path.push_str(&suf);
                    }
                    push_candidate(path);
                }
                if let Some(base_off) = read_u32_le(bytes, pos + 16).map(|n| n as usize)
                    && base_off > 0
                    && let Some(base_pos) = li_start.checked_add(base_off)
                    && let Some(mut path) = read_ansi_nul(bytes, base_pos, li_end)
                {
                    if let Some(suf_off) = read_u32_le(bytes, pos + 24).map(|n| n as usize)
                        && suf_off > 0
                        && let Some(suf_pos) = li_start.checked_add(suf_off)
                        && let Some(suf) = read_ansi_nul(bytes, suf_pos, li_end)
                    {
                        path.push_str(&suf);
                    }
                    push_candidate(path);
                }
            }
            pos = li_end;
        } else {
            return info;
        }
    }

    let mut rel_path: Option<String> = None;
    for bit in [
        HAS_NAME,
        HAS_RELATIVE_PATH,
        HAS_WORKING_DIR,
        HAS_ARGUMENTS,
        HAS_ICON_LOCATION,
    ] {
        if (flags & bit) == 0 {
            continue;
        }
        let Some(count) = read_u16_le(bytes, pos).map(usize::from) else {
            break;
        };
        let char_bytes = if is_unicode { 2 } else { 1 };
        let Some(str_start) = pos.checked_add(2) else {
            break;
        };
        let Some(str_end) = count
            .checked_mul(char_bytes)
            .and_then(|n| str_start.checked_add(n))
        else {
            break;
        };
        let Some(raw_slice) = bytes.get(str_start..str_end) else {
            break;
        };
        if matches!(bit, HAS_RELATIVE_PATH | HAS_WORKING_DIR | HAS_ARGUMENTS) {
            let decoded = if is_unicode {
                let units: Vec<u16> = raw_slice
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .map(|p| u16::from_le_bytes(*p))
                    .collect();
                String::from_utf16_lossy(&units)
            } else {
                decode_windows_ansi(raw_slice).unwrap_or_default()
            };
            let trimmed = decoded.trim();
            if !trimmed.is_empty() {
                if bit == HAS_RELATIVE_PATH {
                    rel_path = Some(trimmed.to_owned());
                } else {
                    info.keep_shortcut = true;
                }
            }
        }
        pos = str_end;
    }

    while let Some(blk_size) = read_u32_le(bytes, pos).map(|n| n as usize) {
        if blk_size < 4 {
            break;
        }
        let Some(blk_end) = pos.checked_add(blk_size) else {
            break;
        };
        if blk_end > bytes.len() {
            break;
        }
        if blk_size >= 788 && read_u32_le(bytes, pos + 4) == Some(ENV_VAR_BLOCK_SIG) {
            if let Some(u_target) = read_utf16_nul(bytes, pos + 268, blk_end) {
                push_candidate(expand_windows_env_vars(&u_target));
            }
            if let Some(a_target) = read_ansi_nul(bytes, pos + 8, pos + 268) {
                push_candidate(expand_windows_env_vars(&a_target));
            }
        }
        pos = blk_end;
    }

    if let Some(rel) = rel_path
        && let Some(dir) = lnk_dir
    {
        push_candidate(dir.join(rel).to_string_lossy().into_owned());
    }

    info
}

/// Parse candidate target paths from a Windows Shell Link (`.lnk`, MS-SHLLINK)
/// binary payload without COM or PowerShell subprocesses.
#[must_use]
pub fn parse_windows_lnk_candidates(bytes: &[u8], lnk_dir: Option<&Path>) -> Vec<String> {
    parse_windows_lnk_info(bytes, lnk_dir).candidates
}

fn resolve_windows_lnk_with_meta(lnk_path: &Path) -> Option<(String, bool)> {
    let meta = std::fs::symlink_metadata(lnk_path).ok()?;
    if !meta.is_file() || meta.len() > 256 * 1024 {
        return None;
    }
    let bytes = std::fs::read(lnk_path).ok()?;
    let info = parse_windows_lnk_info(&bytes, lnk_path.parent());
    for candidate in info.candidates {
        let Some(exe) = extract_windows_exe(&candidate) else {
            continue;
        };
        let path = Path::new(&exe);
        if path.is_absolute() && path.is_file() {
            return Some((exe, info.keep_shortcut));
        }
    }
    None
}

/// Resolve a Windows `.lnk` file on disk to its underlying `.exe` target path
/// when available (returning `None` for MSI-advertised or shell-only links).
#[must_use]
pub fn resolve_windows_lnk_target(lnk_path: &Path) -> Option<String> {
    resolve_windows_lnk_with_meta(lnk_path).map(|(exe, _)| exe)
}

fn resolve_direct_sibling_exe(exe: &str) -> String {
    let path = Path::new(exe);
    if let Some(stem) = path.file_stem().and_then(OsStr::to_str)
        && let Some(base) = strip_launcher_suffix(stem)
    {
        let sibling = path.with_file_name(format!("{base}.exe"));
        if std::fs::symlink_metadata(&sibling).is_ok_and(|m| m.is_file())
            && let Some(s) = sibling.to_str()
        {
            return s.to_owned();
        }
    }
    exe.to_owned()
}

fn derive_process_name_from_exe(exe: &str) -> Option<String> {
    let direct = resolve_direct_sibling_exe(exe);
    Path::new(&direct)
        .file_name()
        .and_then(OsStr::to_str)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

fn scan_start_menu_dir(dir: &Path, depth: usize, out: &mut BTreeMap<String, InstalledAppInfo>) {
    if depth > MAX_SCAN_DEPTH || out.len() >= MAX_APPS {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        if out.len() >= MAX_APPS {
            break;
        }
        let path = entry.path();
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        if meta.is_dir() {
            scan_start_menu_dir(&path, depth + 1, out);
            continue;
        }
        let is_lnk = path
            .extension()
            .and_then(OsStr::to_str)
            .is_some_and(|ext| ext.eq_ignore_ascii_case("lnk"));
        if !is_lnk {
            continue;
        }
        let Some(stem) = path.file_stem().and_then(OsStr::to_str) else {
            continue;
        };
        let name = stem.trim();
        if name.is_empty() || name.len() > 120 {
            continue;
        }
        let key = name.to_ascii_lowercase();
        if is_noise_shortcut(&key) {
            continue;
        }
        let (launch_path, process_name) = match resolve_windows_lnk_with_meta(&path) {
            Some((exe, has_working_dir_or_args)) => {
                let proc_name = derive_process_name_from_exe(&exe);
                if has_working_dir_or_args {
                    (path.to_string_lossy().into_owned(), proc_name)
                } else {
                    (exe, proc_name)
                }
            }
            None => (path.to_string_lossy().into_owned(), None),
        };
        out.entry(key).or_insert_with(|| InstalledAppInfo {
            name: name.to_owned(),
            launch_path,
            aumid: None,
            process_name,
            source: "start_menu".into(),
        });
    }
}

fn add_known_system_apps(out: &mut BTreeMap<String, InstalledAppInfo>) {
    let sys_root = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into());
    let sys32 = PathBuf::from(&sys_root).join("System32");
    let prog_files = std::env::var("ProgramFiles").unwrap_or_else(|_| r"C:\Program Files".into());
    let prog_x86 =
        std::env::var("ProgramFiles(x86)").unwrap_or_else(|_| r"C:\Program Files (x86)".into());
    let local_app = std::env::var("LOCALAPPDATA").unwrap_or_default();

    let known: [(&str, &str, PathBuf); 9] = [
        ("Notepad", "notepad.exe", sys32.join("notepad.exe")),
        ("Calculator", "calc.exe", sys32.join("calc.exe")),
        ("Paint", "mspaint.exe", sys32.join("mspaint.exe")),
        ("Command Prompt", "cmd.exe", sys32.join("cmd.exe")),
        (
            "Windows PowerShell",
            "powershell.exe",
            sys32.join(r"WindowsPowerShell\v1.0\powershell.exe"),
        ),
        (
            "File Explorer",
            "explorer.exe",
            PathBuf::from(&sys_root).join("explorer.exe"),
        ),
        (
            "Google Chrome",
            "chrome.exe",
            PathBuf::from(&prog_files).join(r"Google\Chrome\Application\chrome.exe"),
        ),
        (
            "Microsoft Edge",
            "msedge.exe",
            PathBuf::from(&prog_x86).join(r"Microsoft\Edge\Application\msedge.exe"),
        ),
        (
            "Visual Studio Code",
            "Code.exe",
            PathBuf::from(&local_app).join(r"Programs\Microsoft VS Code\Code.exe"),
        ),
    ];

    for (name, proc_name, path) in known {
        if path.is_file() {
            let key = name.to_ascii_lowercase();
            out.entry(key).or_insert_with(|| InstalledAppInfo {
                name: name.to_owned(),
                launch_path: path.to_string_lossy().into_owned(),
                aumid: None,
                process_name: Some(proc_name.to_owned()),
                source: "system".into(),
            });
        }
    }
}

/// Enumerate installed desktop applications in-process, hitting the shared
/// warm cache (`< 1 ms`) when fresh and populating it on a cold scan.
#[must_use]
pub fn list_installed_apps(use_warm_cache: bool) -> InstalledAppsCatalog {
    let started = Instant::now();
    if use_warm_cache && let Some((apps, age)) = read_warm_apps_cache() {
        return InstalledAppsCatalog {
            apps,
            from_warm_cache: true,
            cache_age_secs: Some(age),
            elapsed_ms: started.elapsed().as_millis() as u64,
        };
    }

    let mut map = BTreeMap::<String, InstalledAppInfo>::new();
    add_known_system_apps(&mut map);

    for (env_var, suffix) in [
        ("ProgramData", r"Microsoft\Windows\Start Menu\Programs"),
        ("APPDATA", r"Microsoft\Windows\Start Menu\Programs"),
    ] {
        if let Ok(base) = std::env::var(env_var) {
            let dir = PathBuf::from(base).join(suffix);
            if dir.is_dir() {
                scan_start_menu_dir(&dir, 0, &mut map);
            }
        }
    }

    let apps: Vec<InstalledAppInfo> = map.into_values().collect();
    if !apps.is_empty() {
        write_warm_apps_cache(&apps);
    }
    InstalledAppsCatalog {
        apps,
        from_warm_cache: false,
        cache_age_secs: Some(0),
        elapsed_ms: started.elapsed().as_millis() as u64,
    }
}

fn wide_null(text: &str) -> Vec<u16> {
    OsStr::new(text).encode_wide().chain([0]).collect()
}

fn quote_win_arg(arg: &str) -> String {
    if !arg.is_empty()
        && !arg
            .bytes()
            .any(|b| matches!(b, b' ' | b'\t' | b'\n' | b'\r' | b'"'))
    {
        return arg.to_owned();
    }
    let mut out = String::with_capacity(arg.len() + 2);
    out.push('"');
    let mut slashes = 0usize;
    for ch in arg.chars() {
        match ch {
            '\\' => slashes += 1,
            '"' => {
                for _ in 0..(slashes * 2 + 1) {
                    out.push('\\');
                }
                out.push('"');
                slashes = 0;
            }
            c => {
                for _ in 0..slashes {
                    out.push('\\');
                }
                slashes = 0;
                out.push(c);
            }
        }
    }
    for _ in 0..(slashes * 2) {
        out.push('\\');
    }
    out.push('"');
    out
}

fn resolve_launch_target(req: &LaunchAppRequest) -> Result<(String, String), String> {
    if let Some(aumid) = req
        .aumid
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        if aumid.chars().any(|c| c.is_control()) {
            return Err("invalid control character in aumid".into());
        }
        return Ok((format!(r"shell:appsfolder\{aumid}"), "aumid".into()));
    }
    if let Some(path) = req
        .path
        .as_deref()
        .or(req.launch_path.as_deref())
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        if path.chars().any(|c| c.is_control()) {
            return Err("invalid control character in launch path".into());
        }
        let kind = if path.to_ascii_lowercase().starts_with("shell:appsfolder\\") {
            "aumid"
        } else {
            "path"
        };
        return Ok((path.to_owned(), kind.into()));
    }
    if let Some(name) = req.name.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        let lower = name.to_ascii_lowercase();
        let catalog = list_installed_apps(true);
        if let Some(found) = catalog
            .apps
            .iter()
            .find(|a| a.name.eq_ignore_ascii_case(name))
            .or_else(|| {
                catalog
                    .apps
                    .iter()
                    .find(|a| a.name.to_ascii_lowercase().contains(&lower))
            })
        {
            return Ok((found.launch_path.clone(), "name".into()));
        }
        return Err(format!("installed application not found: {name}"));
    }
    Err("launch_app requires one of: path, launch_path, aumid, or name".into())
}

fn is_hybrid_gui_console_exe(exe_path: &str) -> bool {
    let Some(stem) = Path::new(exe_path).file_stem().and_then(OsStr::to_str) else {
        return false;
    };
    let lower = stem.to_ascii_lowercase();
    lower == "blender"
        || lower.starts_with("houdini")
        || matches!(lower.as_str(), "hindie" | "hcore" | "hescape" | "hmaster")
        || lower.starts_with("nuke")
}

/// Spawn a direct `.exe` detached from the host process tree by reparenting
/// it to `explorer.exe` via `PROC_THREAD_ATTRIBUTE_PARENT_PROCESS` (when a
/// desktop shell window is available). This prevents the launched application
/// from appearing nested under the agent service in Task Manager or being
/// excluded by WASAPI `PROCESS_LOOPBACK_MODE_EXCLUDE_TARGET_PROCESS_TREE`.
///
/// When `suppress_console` is true (e.g., when a GUI `*-launcher.exe` was
/// resolved to its underlying console-subsystem GUI app like `blender.exe`),
/// `CREATE_NO_WINDOW` prevents Windows from spawning a stray Terminal/conhost
/// window alongside the application's GUI window.
fn spawn_detached_exe(
    exe_path: &str,
    arguments: &[String],
    show_cmd: i32,
    suppress_console: bool,
) -> Option<(u32, &'static str)> {
    let exe = Path::new(exe_path);
    if !exe.is_absolute()
        || !exe.is_file()
        || !exe
            .extension()
            .and_then(OsStr::to_str)
            .is_some_and(|e| e.eq_ignore_ascii_case("exe"))
    {
        return None;
    }

    let mut cmd_line = quote_win_arg(exe_path);
    for arg in arguments {
        cmd_line.push(' ');
        cmd_line.push_str(&quote_win_arg(arg));
    }
    let mut cmd_w = wide_null(&cmd_line);
    let app_w = wide_null(exe_path);
    let workdir_w = exe
        .parent()
        .and_then(Path::to_str)
        .filter(|s| !s.is_empty())
        .map(wide_null);

    // SAFETY: Win32 shell/process handle queries check null/zero before use and
    // close every acquired handle before returning.
    let explorer_handle: HANDLE = unsafe {
        let shell_hwnd = GetShellWindow();
        if shell_hwnd.is_null() {
            std::ptr::null_mut()
        } else {
            let mut shell_pid = 0u32;
            GetWindowThreadProcessId(shell_hwnd, &raw mut shell_pid);
            if shell_pid != 0 && shell_pid != std::process::id() {
                OpenProcess(PROCESS_CREATE_PROCESS, 0, shell_pid)
            } else {
                std::ptr::null_mut()
            }
        }
    };

    let try_create = |breakaway: bool| -> Option<(u32, &'static str)> {
        let mut cmd_buf = cmd_w.clone();
        let base_flags = CREATE_NEW_PROCESS_GROUP
            | CREATE_DEFAULT_ERROR_MODE
            | if suppress_console {
                CREATE_NO_WINDOW
            } else {
                CREATE_NEW_CONSOLE
            }
            | if breakaway {
                CREATE_BREAKAWAY_FROM_JOB
            } else {
                0
            };

        if !explorer_handle.is_null() {
            // SAFETY: `attr_buf` is 8-byte aligned and stays alive until
            // `DeleteProcThreadAttributeList` completes; `parent_slot` stays
            // alive across `CreateProcessW`.
            unsafe {
                let mut attr_size: usize = 0;
                let _ = InitializeProcThreadAttributeList(
                    std::ptr::null_mut(),
                    1,
                    0,
                    &raw mut attr_size,
                );
                if attr_size > 0 {
                    let word_count = attr_size.div_ceil(std::mem::size_of::<usize>());
                    let mut attr_buf = vec![0usize; word_count];
                    let attr_list: LPPROC_THREAD_ATTRIBUTE_LIST = attr_buf.as_mut_ptr().cast();
                    if InitializeProcThreadAttributeList(attr_list, 1, 0, &raw mut attr_size) != 0 {
                        let mut parent_slot: HANDLE = explorer_handle;
                        let updated = UpdateProcThreadAttribute(
                            attr_list,
                            0,
                            PROC_THREAD_ATTRIBUTE_PARENT_PROCESS as usize,
                            (&raw mut parent_slot).cast(),
                            std::mem::size_of::<HANDLE>(),
                            std::ptr::null_mut(),
                            std::ptr::null_mut(),
                        );
                        if updated != 0 {
                            let mut si_ex: STARTUPINFOEXW = std::mem::zeroed();
                            si_ex.StartupInfo.cb = std::mem::size_of::<STARTUPINFOEXW>() as u32;
                            si_ex.StartupInfo.dwFlags = STARTF_USESHOWWINDOW;
                            si_ex.StartupInfo.wShowWindow = show_cmd as u16;
                            si_ex.lpAttributeList = attr_list;
                            let mut pi: PROCESS_INFORMATION = std::mem::zeroed();
                            let ok = CreateProcessW(
                                app_w.as_ptr(),
                                cmd_buf.as_mut_ptr(),
                                std::ptr::null(),
                                std::ptr::null(),
                                0,
                                base_flags | EXTENDED_STARTUPINFO_PRESENT,
                                std::ptr::null(),
                                workdir_w.as_ref().map_or(std::ptr::null(), |v| v.as_ptr()),
                                &raw const si_ex.StartupInfo,
                                &raw mut pi,
                            );
                            DeleteProcThreadAttributeList(attr_list);
                            if ok != 0 {
                                let pid = pi.dwProcessId;
                                if !pi.hThread.is_null() {
                                    let _ = CloseHandle(pi.hThread);
                                }
                                if !pi.hProcess.is_null() {
                                    let _ = CloseHandle(pi.hProcess);
                                }
                                return (pid != 0).then_some((pid, "detached_explorer_parent"));
                            }
                            return None;
                        }
                        DeleteProcThreadAttributeList(attr_list);
                    }
                }
            }
        }

        // SAFETY: Standard detached `CreateProcessW` without handle inheritance.
        unsafe {
            let mut si: STARTUPINFOW = std::mem::zeroed();
            si.cb = std::mem::size_of::<STARTUPINFOW>() as u32;
            si.dwFlags = STARTF_USESHOWWINDOW;
            si.wShowWindow = show_cmd as u16;
            let mut pi: PROCESS_INFORMATION = std::mem::zeroed();
            let ok = CreateProcessW(
                app_w.as_ptr(),
                cmd_buf.as_mut_ptr(),
                std::ptr::null(),
                std::ptr::null(),
                0,
                base_flags,
                std::ptr::null(),
                workdir_w.as_ref().map_or(std::ptr::null(), |v| v.as_ptr()),
                &raw const si,
                &raw mut pi,
            );
            if ok != 0 {
                let pid = pi.dwProcessId;
                if !pi.hThread.is_null() {
                    let _ = CloseHandle(pi.hThread);
                }
                if !pi.hProcess.is_null() {
                    let _ = CloseHandle(pi.hProcess);
                }
                return (pid != 0).then_some((pid, "detached"));
            }
        }
        None
    };

    let result = try_create(true).or_else(|| try_create(false));
    if !explorer_handle.is_null() {
        // SAFETY: Handle obtained from `OpenProcess` above.
        unsafe {
            let _ = CloseHandle(explorer_handle);
        }
    }
    let _ = &mut cmd_w;
    result
}

/// Launch an application directly in-process without spawning `dcc-cua.exe`.
/// Direct `.exe` targets are launched detached and reparented to `explorer.exe`
/// so they never inherit the agent host's process tree, Job Object, or WASAPI
/// loopback exclusion tree; `.lnk` and UWP `shell:appsfolder\` targets use
/// Win32 `ShellExecuteExW`.
pub fn launch_app(req: &LaunchAppRequest) -> Result<LaunchAppResult, String> {
    let (raw_target, launch_kind) = resolve_launch_target(req)?;
    let mut suppress_console = false;
    let target = if raw_target.to_ascii_lowercase().ends_with(".lnk") {
        if let Some((resolved_exe, has_working_dir_or_args)) =
            resolve_windows_lnk_with_meta(Path::new(&raw_target))
        {
            if has_working_dir_or_args {
                raw_target
            } else {
                let direct = resolve_direct_sibling_exe(&resolved_exe);
                suppress_console = !direct.eq_ignore_ascii_case(&resolved_exe)
                    || is_hybrid_gui_console_exe(&direct);
                direct
            }
        } else {
            raw_target
        }
    } else if has_exe_suffix(&raw_target)
        && let Some(exe) = extract_windows_exe(&raw_target)
    {
        let direct = resolve_direct_sibling_exe(&exe);
        suppress_console = !direct.eq_ignore_ascii_case(&exe) || is_hybrid_gui_console_exe(&direct);
        direct
    } else {
        raw_target
    };

    let show_cmd = if req.start_minimized {
        SW_SHOWMINNOACTIVE
    } else {
        SW_SHOWNORMAL
    };

    if launch_kind != "aumid"
        && let Some((pid, launch_mode)) =
            spawn_detached_exe(&target, &req.arguments, show_cmd, suppress_console)
    {
        return Ok(LaunchAppResult {
            ok: true,
            pid: Some(pid),
            launch_kind,
            target,
            message: Some(launch_mode.into()),
        });
    }

    let verb_w = wide_null("open");
    let file_w = wide_null(&target);
    let params_str = req
        .arguments
        .iter()
        .map(|a| quote_win_arg(a))
        .collect::<Vec<_>>()
        .join(" ");
    let params_w = (!params_str.is_empty()).then(|| wide_null(&params_str));

    // SAFETY: `SHELLEXECUTEINFOW` pointers remain valid throughout `ShellExecuteExW`,
    // and any returned `hProcess` handle is closed immediately after reading its PID.
    let pid = unsafe {
        let mut sei: SHELLEXECUTEINFOW = std::mem::zeroed();
        sei.cbSize = std::mem::size_of::<SHELLEXECUTEINFOW>() as u32;
        sei.fMask = SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC | SEE_MASK_FLAG_NO_UI;
        sei.lpVerb = verb_w.as_ptr();
        sei.lpFile = file_w.as_ptr();
        sei.lpParameters = params_w.as_ref().map_or(std::ptr::null(), |v| v.as_ptr());
        sei.nShow = show_cmd;

        if ShellExecuteExW(&raw mut sei) == 0 {
            let err = GetLastError();
            return Err(format!(
                "ShellExecuteExW failed for `{target}` (win32 error {err})"
            ));
        }

        if !sei.hProcess.is_null() {
            let id = GetProcessId(sei.hProcess);
            let _ = CloseHandle(sei.hProcess);
            (id != 0).then_some(id)
        } else {
            None
        }
    };

    Ok(LaunchAppResult {
        ok: true,
        pid,
        launch_kind,
        target,
        message: None,
    })
}

fn send_vk_tap(vk: u16) -> Result<(), String> {
    let inputs = [
        INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: vk,
                    wScan: 0,
                    dwFlags: 0,
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        },
        INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: vk,
                    wScan: 0,
                    dwFlags: KEYEVENTF_KEYUP,
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        },
    ];
    // SAFETY: `inputs` is a stack array of valid `INPUT` structs.
    let sent = unsafe {
        SendInput(
            inputs.len() as u32,
            inputs.as_ptr(),
            std::mem::size_of::<INPUT>() as i32,
        )
    };
    if sent != inputs.len() as u32 {
        return Err(format!("SendInput key tap failed (sent {sent}/2)"));
    }
    Ok(())
}

fn send_unicode_text_single_line(text: &str) -> Result<(), String> {
    let mut inputs = Vec::with_capacity(text.len() * 2);
    for unit in text.encode_utf16() {
        inputs.push(INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: 0,
                    wScan: unit,
                    dwFlags: KEYEVENTF_UNICODE,
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        });
        inputs.push(INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: 0,
                    wScan: unit,
                    dwFlags: KEYEVENTF_UNICODE | KEYEVENTF_KEYUP,
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        });
    }
    if inputs.is_empty() {
        return Ok(());
    }
    // SAFETY: `inputs` contains valid `KEYEVENTF_UNICODE` `INPUT` entries.
    let sent = unsafe {
        SendInput(
            inputs.len() as u32,
            inputs.as_ptr(),
            std::mem::size_of::<INPUT>() as i32,
        )
    };
    if sent != inputs.len() as u32 {
        return Err(format!(
            "SendInput unicode text failed (sent {sent}/{})",
            inputs.len()
        ));
    }
    Ok(())
}

fn is_windows_shell_chrome(app_name: &str) -> bool {
    let lower = app_name.to_ascii_lowercase();
    matches!(
        lower.trim_end_matches(".exe"),
        "searchhost"
            | "searchapp"
            | "startmenuexperiencehost"
            | "shellexperiencehost"
            | "textinputhost"
            | "explorer"
    )
}

fn foreground_process_basename() -> Option<String> {
    // SAFETY: Queries the current foreground window's PID and image path, then closes handle.
    unsafe {
        let hwnd = GetForegroundWindow();
        if hwnd.is_null() {
            return None;
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, &raw mut pid);
        if pid == 0 {
            return None;
        }
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if handle.is_null() {
            return None;
        }
        let mut buf = vec![0u16; 1024];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(handle, 0, buf.as_mut_ptr(), &raw mut len);
        let _ = CloseHandle(handle);
        if ok == 0 || len == 0 {
            return None;
        }
        let full = String::from_utf16_lossy(&buf[..len as usize]);
        Path::new(&full)
            .file_name()
            .and_then(OsStr::to_str)
            .map(str::to_owned)
    }
}

fn is_start_search_shell_process(app_name: &str) -> bool {
    let lower = app_name.to_ascii_lowercase();
    matches!(
        lower.trim_end_matches(".exe"),
        "searchhost" | "searchapp" | "startmenuexperiencehost" | "shellexperiencehost"
    )
}

fn is_start_search_shell_foreground() -> bool {
    foreground_process_basename()
        .as_deref()
        .is_some_and(is_start_search_shell_process)
}

fn wait_for_start_shell_foreground(timeout: Duration) -> bool {
    let deadline = Instant::now() + timeout;
    loop {
        if is_start_search_shell_foreground() {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        std::thread::sleep(Duration::from_millis(30));
    }
}

/// Skydive-style universal Windows Start Menu launcher fallback:
/// presses `Win`, confirms a Start/Search shell window is foreground, types a
/// validated single-line application query via Unicode `SendInput`, re-confirms
/// the shell remains foreground, presses `Enter`, and waits for a newly opened
/// matching non-shell window. Because Windows Explorer launches the Start Menu
/// result, the spawned process is automatically detached from the caller's
/// process tree.
pub fn launch_via_start_menu(app_name: &str, timeout_ms: u32) -> Result<LaunchAppResult, String> {
    let trimmed = app_name.trim();
    if trimmed.is_empty() || trimmed.chars().count() > 72 || trimmed.chars().any(char::is_control) {
        return Err("invalid single-line application name for Start Menu launch".into());
    }
    let self_pid = std::process::id();
    let before_hwnds: HashSet<u64> = list_visible_windows(None, None)
        .into_iter()
        .map(|w| w.window_id)
        .collect();
    if is_start_search_shell_foreground() {
        return Err(
            "Start Menu or Search shell is already foreground; close it before launching".into(),
        );
    }

    send_vk_tap(VK_LWIN)?;
    if !wait_for_start_shell_foreground(Duration::from_millis(1_500)) {
        return Err(
            "Start Menu or Search shell window did not become foreground after Win key".into(),
        );
    }
    send_unicode_text_single_line(trimmed)?;
    let settle_deadline = Instant::now() + Duration::from_millis(480);
    while Instant::now() < settle_deadline {
        if !is_start_search_shell_foreground() {
            return Err(
                "Start Menu or Search shell lost foreground before confirming launch".into(),
            );
        }
        std::thread::sleep(Duration::from_millis(40));
    }
    if !is_start_search_shell_foreground() {
        return Err("Start Menu or Search shell lost foreground before pressing Enter".into());
    }
    send_vk_tap(VK_RETURN)?;

    let query_lower = trimmed.to_ascii_lowercase();
    let query_compact: String = query_lower
        .chars()
        .filter(|c| c.is_alphanumeric())
        .collect();
    let deadline =
        Instant::now() + Duration::from_millis(u64::from(timeout_ms.clamp(2_000, 25_000)));

    loop {
        let windows = list_visible_windows(None, None);
        for w in windows {
            if w.pid == self_pid
                || before_hwnds.contains(&w.window_id)
                || w.minimized
                || w.title.trim().is_empty()
                || is_windows_shell_chrome(&w.app_name)
            {
                continue;
            }
            let is_app_frame = w
                .app_name
                .trim_end_matches(".exe")
                .eq_ignore_ascii_case("applicationframehost");
            let app_compact: String = if is_app_frame {
                String::new()
            } else {
                w.app_name
                    .trim_end_matches(".exe")
                    .to_ascii_lowercase()
                    .chars()
                    .filter(|c| c.is_alphanumeric())
                    .collect()
            };
            let title_lower = w.title.to_ascii_lowercase();
            let matched = (!query_compact.is_empty()
                && !app_compact.is_empty()
                && (app_compact == query_compact
                    || app_compact.contains(&query_compact)
                    || query_compact.contains(&app_compact)))
                || title_lower.contains(&query_lower);
            if matched {
                return Ok(LaunchAppResult {
                    ok: true,
                    pid: Some(w.pid),
                    launch_kind: "start_menu".into(),
                    target: w.app_name,
                    message: Some(w.title),
                });
            }
        }
        if Instant::now() >= deadline {
            return Err(format!(
                "no new application window appeared after Start Menu launch for `{trimmed}`"
            ));
        }
        std::thread::sleep(Duration::from_millis(60));
    }
}

/// Wait in-process for a visible top-level window matching `query` (`pid`,
/// `process_name`, and/or `title_contains`) using 25 ms polling.
#[must_use]
pub fn wait_for_window(query: &WaitForWindowQuery) -> Option<NativeWindowInfo> {
    let timeout_ms = query.timeout_ms.unwrap_or(8_000).clamp(50, 30_000);
    let deadline = Instant::now() + Duration::from_millis(u64::from(timeout_ms));
    let proc_filter = query
        .process_name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| s.to_ascii_lowercase().trim_end_matches(".exe").to_owned());
    let title_filter = query
        .title_contains
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_ascii_lowercase);

    loop {
        let windows = list_visible_windows(query.pid, None);
        if let Some(found) = windows.into_iter().find(|w| {
            let proc_ok = proc_filter.as_ref().is_none_or(|needle| {
                let app = w.app_name.to_ascii_lowercase();
                let stem = app.trim_end_matches(".exe");
                stem == needle || app.contains(needle.as_str())
            });
            let title_ok = title_filter
                .as_ref()
                .is_none_or(|needle| w.title.to_ascii_lowercase().contains(needle.as_str()));
            proc_ok && title_ok && !w.title.trim().is_empty() && !w.minimized
        }) {
            return Some(found);
        }
        if Instant::now() >= deadline {
            return None;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
}

fn resident_host_detected() -> bool {
    if let Ok(local) = std::env::var("LOCALAPPDATA") {
        let ep = PathBuf::from(local)
            .join("dcc-cua")
            .join("host.endpoint.json");
        if ep.is_file() {
            return true;
        }
    }
    Path::new(r"\\.\pipe\dcc-cua-host").exists()
}

/// Inspect native GPU hardware encoder inventory (Media Foundation NVENC/QSV/AMF),
/// WGC/WIC availability, and shared warm-cache freshness.
#[must_use]
pub fn probe_runtime_capabilities() -> NativeRuntimeCapabilities {
    let warm = read_warm_apps_cache();
    NativeRuntimeCapabilities {
        platform: "windows".into(),
        wgc_d3d11: true,
        wic_jpeg: true,
        human_takeover_hook: true,
        warm_cache_available: warm.is_some(),
        warm_cache_age_secs: warm.map(|(_, age)| age),
        resident_host_detected: resident_host_detected(),
        hardware_encoders: enumerate_hardware_encoders(),
    }
}
