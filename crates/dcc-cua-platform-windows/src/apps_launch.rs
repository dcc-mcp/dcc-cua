//! In-process Windows installed-application discovery (with shared warm cache),
//! direct Win32 application launching (`ShellExecuteExW`), window readiness
//! waiting, and GPU/cache runtime capability probing.
//!
//! Designed so `dcc_cua_sdk.dll` hosts (Rust, C/C++, Python, Node.js) never
//! need to spawn a short-lived `dcc-cua.exe` sidecar for `apps`, `launch`, or
//! `wait-window`, while still reading and populating the shared warm cache
//! whenever a resident `dcc-cua` service or sibling DLL host is present.

use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use windows_sys::Win32::Foundation::{CloseHandle, GetLastError};
use windows_sys::Win32::System::Threading::GetProcessId;
use windows_sys::Win32::UI::Shell::{
    SEE_MASK_FLAG_NO_UI, SEE_MASK_NOASYNC, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW,
    ShellExecuteExW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{SW_SHOWMINNOACTIVE, SW_SHOWNORMAL};

use crate::hardware_encoders::{HardwareEncoderInventory, enumerate_hardware_encoders};
use crate::native_session::{NativeWindowInfo, list_visible_windows};

const CACHE_SCHEMA: &str = "dcc-cua/installed-apps-cache/v1";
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
    cache_dir().map(|d| d.join("installed_apps.v1.json"))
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
        out.entry(key).or_insert_with(|| InstalledAppInfo {
            name: name.to_owned(),
            launch_path: path.to_string_lossy().into_owned(),
            aumid: None,
            process_name: None,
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

/// Launch an application directly in-process via Win32 `ShellExecuteExW`
/// without spawning `dcc-cua.exe`.
pub fn launch_app(req: &LaunchAppRequest) -> Result<LaunchAppResult, String> {
    let (target, launch_kind) = resolve_launch_target(req)?;
    let verb_w = wide_null("open");
    let file_w = wide_null(&target);
    let params_str = req
        .arguments
        .iter()
        .map(|a| quote_win_arg(a))
        .collect::<Vec<_>>()
        .join(" ");
    let params_w = (!params_str.is_empty()).then(|| wide_null(&params_str));

    let show_cmd = if req.start_minimized {
        SW_SHOWMINNOACTIVE
    } else {
        SW_SHOWNORMAL
    };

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
