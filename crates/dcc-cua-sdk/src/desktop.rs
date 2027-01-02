//! Cross-platform desktop control helpers exported by `dcc-cua-sdk`.
//!
//! Consolidates pure-Rust Windows Shell Link (`.lnk`) parsing, desktop
//! application alias and family matching, protected system-process guards,
//! graceful `WM_CLOSE` window closing, O(1) window/foreground inspection,
//! background-safe window surfacing, related sub-window tracking, system-tray
//! wakeups, detached application launching, strict `http(s)` URL opening, and
//! UI Automation prompt coordinate projection.
//!
//! On Windows, OS-interacting functions delegate directly to
//! `dcc-cua-platform-windows` in-process with zero sidecar spawns. On Linux
//! and macOS, all pure parsing/matching helpers compile and run identically,
//! URL opening and detached app launch invoke the native OS launcher directly
//! without a shell, and Windows-only Win32 probes provide clean documented
//! fallbacks.

use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::native::{InstalledAppInfo, NativeUiSnapshot, NativeWindowInfo};

/// Maximum `.lnk` payload size read from disk by [`resolve_lnk_target`] (256 KiB).
#[cfg(not(windows))]
const MAX_LNK_FILE_BYTES: u64 = 256 * 1024;
/// Maximum accepted URL length for [`validate_open_url`] and [`open_url`].
const MAX_OPEN_URL_LEN: usize = 2048;
/// Maximum accepted application label length for [`launch_app_detached`].
const MAX_APP_LABEL_LEN: usize = 120;

/// A visible, unowned top-level window eligible for graceful closing.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClosableWindow {
    pub hwnd: u64,
    pub pid: u32,
    pub proc_stem: String,
    pub title: String,
}

/// Result summary returned by [`close_app_windows`] and [`close_app_windows_matching`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CloseAppOutcome {
    pub closed: usize,
    pub remaining: usize,
    pub app_name: String,
}

/// Normalized desktop window metadata shared across foreground inspection,
/// sub-window tracking, and system-tray wakeups.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WindowTargetInfo {
    pub pid: u32,
    pub window_id: u64,
    pub title: String,
    pub app_name: String,
    #[serde(default)]
    pub class_name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner_window_id: Option<u64>,
    /// Physical `[x, y, width, height]` on the virtual desktop (`[0, 0, 0, 0]` when unavailable).
    #[serde(default)]
    pub bounds: [i32; 4],
    #[serde(default)]
    pub dpi: u32,
    #[serde(default)]
    pub is_foreground: bool,
    #[serde(default)]
    pub minimized: bool,
    #[serde(default)]
    pub visible: bool,
}

impl WindowTargetInfo {
    /// Physical window width in pixels (clamped to `0` if invalid).
    #[must_use]
    pub fn width(&self) -> u32 {
        self.bounds[2].max(0) as u32
    }

    /// Physical window height in pixels (clamped to `0` if invalid).
    #[must_use]
    pub fn height(&self) -> u32 {
        self.bounds[3].max(0) as u32
    }

    /// Returns `true` when physical bounds have positive width and height.
    #[must_use]
    pub const fn has_valid_bounds(&self) -> bool {
        self.bounds[2] > 0 && self.bounds[3] > 0
    }

    /// Returns `true` when both descriptors identify the same live window identity.
    #[must_use]
    pub fn same_window(&self, other: &Self) -> bool {
        self.pid == other.pid
            && self.window_id == other.window_id
            && self.app_name == other.app_name
            && self.class_name == other.class_name
            && self.title == other.title
    }
}

impl From<NativeWindowInfo> for WindowTargetInfo {
    fn from(info: NativeWindowInfo) -> Self {
        Self {
            pid: info.pid,
            window_id: info.window_id,
            title: info.title,
            app_name: info.app_name,
            class_name: info.class_name,
            owner_window_id: info.owner_window_id,
            bounds: info.bounds,
            dpi: info.dpi,
            is_foreground: info.is_foreground,
            minimized: info.minimized,
            visible: info.visible,
        }
    }
}

/// Structured outcome returned by [`launch_app_detached`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DetachedLaunchOutcome {
    /// Resolved display label of the application that was woken or launched.
    pub app_label: String,
    /// OS process ID of the launched or woken application, when available.
    pub pid: Option<u32>,
    /// Launch tier used: `"tray_wake"`, `"os_catalog"`, `"start_menu"`,
    /// `"macos_open"`, or `"xdg_launch"`.
    pub launch_tier: String,
    /// Underlying executable path, AUMID, desktop entry ID, or app target.
    pub target: String,
}

// ---------------------------------------------------------------------------
// Pure-Rust Windows `.lnk` target parser & `.exe` helpers (all platforms)
// ---------------------------------------------------------------------------

/// Extract a clean Windows `.exe` path from a shortcut target string or command
/// line (handling quoted paths and trailing CLI arguments).
///
/// ```
/// use dcc_cua_sdk::desktop::extract_windows_exe;
///
/// assert_eq!(
///     extract_windows_exe(r#""C:\Program Files\App\app.exe" --flag"#).as_deref(),
///     Some(r"C:\Program Files\App\app.exe")
/// );
/// assert_eq!(extract_windows_exe("shell:appsFolder\\App!Id"), None);
/// ```
#[must_use]
pub fn extract_windows_exe(raw: &str) -> Option<String> {
    #[cfg(windows)]
    {
        dcc_cua_platform_windows::extract_windows_exe(raw)
    }
    #[cfg(not(windows))]
    {
        portable_lnk::extract_windows_exe(raw)
    }
}

/// Extract the filename stem from a Windows `.exe` path, handling both `\` and
/// `/` separators identically on every operating system.
///
/// ```
/// use dcc_cua_sdk::desktop::windows_exe_stem;
///
/// assert_eq!(
///     windows_exe_stem(r"C:\Program Files\Blender\blender-launcher.exe"),
///     Some("blender-launcher")
/// );
/// assert_eq!(windows_exe_stem(r"C:\Apps\readme.txt"), None);
/// ```
#[must_use]
pub fn windows_exe_stem(exe: &str) -> Option<&str> {
    let trimmed = exe.trim();
    let file_name = trimmed
        .rsplit(['\\', '/'])
        .next()
        .filter(|segment| !segment.is_empty())?;
    let (prefix, ext) = file_name.rsplit_once('.')?;
    (ext.eq_ignore_ascii_case("exe") && !prefix.is_empty()).then_some(prefix)
}

/// Strip a trailing `-launcher` suffix (ASCII case-insensitive) when a
/// non-empty base stem remains.
///
/// ```
/// use dcc_cua_sdk::desktop::strip_launcher_suffix;
///
/// assert_eq!(strip_launcher_suffix("blender-launcher"), "blender");
/// assert_eq!(strip_launcher_suffix("blender-LAUNCHER"), "blender");
/// assert_eq!(strip_launcher_suffix("-launcher"), "-launcher");
/// ```
#[must_use]
pub fn strip_launcher_suffix(stem: &str) -> &str {
    const SUFFIX: &str = "-launcher";
    let cut = stem.len().saturating_sub(SUFFIX.len());
    if stem.len() > SUFFIX.len()
        && stem.is_char_boundary(cut)
        && stem[cut..].eq_ignore_ascii_case(SUFFIX)
    {
        &stem[..cut]
    } else {
        stem
    }
}

/// Expand Windows `%VAR%` placeholders using a caller-provided lookup function.
/// Unresolved variables and unclosed `%` signs are preserved verbatim.
#[must_use]
pub fn expand_windows_env_vars_with<F>(raw: &str, mut lookup: F) -> String
where
    F: FnMut(&str) -> Option<String>,
{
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
            && let Some(val) = lookup(key)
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

/// Expand Windows `%VAR%` placeholders via case-insensitive lookup against the
/// current process environment.
#[must_use]
pub fn expand_windows_env_vars(raw: &str) -> String {
    expand_windows_env_vars_with(raw, |key| {
        std::env::vars_os()
            .find(|(k, _)| k.to_str().is_some_and(|ks| ks.eq_ignore_ascii_case(key)))
            .and_then(|(_, v)| v.into_string().ok())
    })
}

/// Parse candidate target paths from a Windows Shell Link (`.lnk`, MS-SHLLINK)
/// binary payload without spawning COM or PowerShell subprocesses.
///
/// Extracts `LinkInfo` (Unicode and ANSI, honoring `FORCE_NO_LINK_INFO`),
/// `EnvironmentVariableDataBlock` (honoring `DISABLE_LINK_PATH_TRACKING` and
/// expanding `%VAR%`), and `RelativePath` (joined with `lnk_dir` when given).
#[must_use]
pub fn parse_lnk_candidates(bytes: &[u8], lnk_dir: Option<&Path>) -> Vec<String> {
    #[cfg(windows)]
    {
        dcc_cua_platform_windows::parse_windows_lnk_candidates(bytes, lnk_dir)
    }
    #[cfg(not(windows))]
    {
        portable_lnk::parse_lnk_candidates(bytes, lnk_dir)
    }
}

/// Resolve a Windows `.lnk` shortcut file on disk to its underlying `.exe`
/// target path without spawning COM or PowerShell.
///
/// On Windows, additionally verifies that the resolved `.exe` path is absolute
/// and exists as a regular file on disk. On non-Windows hosts, returns the
/// first extracted absolute Windows `.exe` candidate parsed from the `.lnk`
/// file (up to 256 KiB).
#[must_use]
pub fn resolve_lnk_target(lnk_path: &Path) -> Option<String> {
    #[cfg(windows)]
    {
        dcc_cua_platform_windows::resolve_windows_lnk_target(lnk_path)
    }
    #[cfg(not(windows))]
    {
        let meta = std::fs::symlink_metadata(lnk_path).ok()?;
        if !meta.is_file() || meta.len() > MAX_LNK_FILE_BYTES {
            return None;
        }
        let bytes = std::fs::read(lnk_path).ok()?;
        for candidate in parse_lnk_candidates(&bytes, lnk_path.parent()) {
            let Some(exe) = extract_windows_exe(&candidate) else {
                continue;
            };
            if is_windows_absolute_path(&exe) || Path::new(&exe).is_absolute() {
                return Some(exe);
            }
        }
        None
    }
}

/// When `exe` ends with `*-launcher.exe` and a sibling `<base>.exe` regular
/// file exists in the same directory, return that sibling executable path;
/// otherwise return `exe` unchanged.
#[must_use]
pub fn resolve_direct_sibling_exe(exe: &str) -> String {
    if let Some(stem) = windows_exe_stem(exe) {
        let base = strip_launcher_suffix(stem);
        if base.len() < stem.len() {
            let sibling = Path::new(exe).with_file_name(format!("{base}.exe"));
            if std::fs::symlink_metadata(&sibling).is_ok_and(|meta| meta.is_file())
                && let Some(resolved) = sibling.to_str()
            {
                return resolved.to_owned();
            }
        }
    }
    exe.to_owned()
}

#[cfg(not(windows))]
fn is_windows_absolute_path(path: &str) -> bool {
    let bytes = path.as_bytes();
    (bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && matches!(bytes[2], b'\\' | b'/'))
        || path.starts_with(r"\\")
}

#[cfg(not(windows))]
mod portable_lnk {
    use std::path::Path;

    use super::expand_windows_env_vars;

    fn has_exe_suffix(value: &str) -> bool {
        let bytes = value.as_bytes();
        bytes.len() >= 4 && bytes[bytes.len() - 4..].eq_ignore_ascii_case(b".exe")
    }

    pub(super) fn extract_windows_exe(raw: &str) -> Option<String> {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return None;
        }
        let exe = if let Some(rest) = trimmed.strip_prefix('"') {
            let end = rest.find('"')?;
            &rest[..end]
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
            let unit = u16::from_le_bytes(*pair);
            if unit == 0 {
                break;
            }
            units.push(unit);
        }
        (!units.is_empty()).then(|| String::from_utf16_lossy(&units))
    }

    fn read_ansi_nul(bytes: &[u8], start: usize, limit: usize) -> Option<String> {
        let slice = bytes.get(start..limit)?;
        let end = slice.iter().position(|&b| b == 0).unwrap_or(slice.len());
        (end > 0).then(|| String::from_utf8_lossy(&slice[..end]).into_owned())
    }

    pub(super) fn parse_lnk_candidates(bytes: &[u8], lnk_dir: Option<&Path>) -> Vec<String> {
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
        const DISABLE_LINK_PATH_TRACKING: u32 = 0x0010_0000;
        const ENV_VAR_BLOCK_SIG: u32 = 0xA000_0001;

        if bytes.len() < 76 || read_u32_le(bytes, 0) != Some(LNK_HEADER_SIZE) {
            return Vec::new();
        }
        let Some(flags) = read_u32_le(bytes, 20) else {
            return Vec::new();
        };
        let is_unicode = (flags & IS_UNICODE) != 0;
        let force_no_link_info = (flags & FORCE_NO_LINK_INFO) != 0;
        let disable_link_path_tracking = (flags & DISABLE_LINK_PATH_TRACKING) != 0;
        let mut pos = 76usize;
        let mut out = Vec::new();
        let mut push_candidate = |cand: String| {
            let trimmed = cand.trim();
            if !trimmed.is_empty()
                && !out
                    .iter()
                    .any(|existing: &String| existing.eq_ignore_ascii_case(trimmed))
            {
                out.push(trimmed.to_owned());
            }
        };

        if (flags & HAS_TARGET_ID_LIST) != 0 {
            let Some(id_size) = read_u16_le(bytes, pos) else {
                return out;
            };
            let Some(next) = pos
                .checked_add(2)
                .and_then(|p| p.checked_add(usize::from(id_size)))
            else {
                return out;
            };
            if next > bytes.len() {
                return out;
            }
            pos = next;
        }

        if (flags & HAS_LINK_INFO) != 0 {
            let li_start = pos;
            let Some(li_size) = read_u32_le(bytes, pos).map(|n| n as usize) else {
                return out;
            };
            let Some(li_end) = li_start.checked_add(li_size) else {
                return out;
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
                return out;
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
            if bit == HAS_RELATIVE_PATH {
                let decoded = if is_unicode {
                    let units: Vec<u16> = raw_slice
                        .as_chunks::<2>()
                        .0
                        .iter()
                        .map(|pair| u16::from_le_bytes(*pair))
                        .collect();
                    String::from_utf16_lossy(&units)
                } else {
                    String::from_utf8_lossy(raw_slice).into_owned()
                };
                if !decoded.trim().is_empty() {
                    rel_path = Some(decoded.trim().to_owned());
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
            if !disable_link_path_tracking
                && blk_size >= 788
                && read_u32_le(bytes, pos + 4) == Some(ENV_VAR_BLOCK_SIG)
            {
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

        out
    }
}

// ---------------------------------------------------------------------------
// App normalization, alias/family matching & protected system-process guards
// ---------------------------------------------------------------------------

/// Normalize an application display name, process stem, or window title for
/// case- and whitespace-insensitive matching.
#[must_use]
pub fn normalize_app_token(raw: &str) -> String {
    raw.chars()
        .filter(|c| !c.is_whitespace() && *c != '&')
        .flat_map(char::to_lowercase)
        .collect()
}

/// Map a display label or executable filename onto its canonical desktop
/// application stem (e.g. `"Weixin.exe"` -> `"wechat"`, `"Code.exe"` ->
/// `"visualstudiocode"`, `"blender-launcher.exe"` -> `"blender"`).
#[must_use]
pub fn canonical_app_name(raw: &str) -> String {
    let trimmed = raw.trim();
    let without_exe = windows_exe_stem(trimmed)
        .map(strip_launcher_suffix)
        .unwrap_or_else(|| strip_launcher_suffix(trimmed));
    let norm = normalize_app_token(without_exe);
    let stem = norm.strip_suffix(".exe").unwrap_or(&norm);
    match stem {
        "ppt" | "powerpnt" | "microsoftpowerpoint" | "powerpoint" => "powerpoint".to_owned(),
        "winword" | "microsoftword" | "word" => "word".to_owned(),
        "microsoftexcel" | "excel" => "excel".to_owned(),
        "calculatorapp" | "calc" | "calculator" => "calculator".to_owned(),
        "googlechrome" | "chrome" => "chrome".to_owned(),
        "edge" | "microsoftedge" | "msedge" => "msedge".to_owned(),
        "firefox" | "mozilla" | "mozillafirefox" => "firefox".to_owned(),
        "code" | "vscode" | "visualstudiocode" => "visualstudiocode".to_owned(),
        "unrealeditor" | "unrealengine" => "unrealengine".to_owned(),
        "obs" | "obs32" | "obs64" | "obsstudio" => "obsstudio".to_owned(),
        "blenderlauncher" | "blender" => "blender".to_owned(),
        "houdinifx" | "houdinicore" | "hindie" | "hcore" | "hmaster" | "hescape" | "houdini" => {
            "houdini".to_owned()
        }
        "autodesk3dsmax" | "3dsmax" => "3dsmax".to_owned(),
        "weixin" | "wechat" => "wechat".to_owned(),
        "lark" | "feishu" => "feishu".to_owned(),
        "dingtalklauncher" | "dingtalk" => "dingtalk".to_owned(),
        "qqnt" | "qq" => "qq".to_owned(),
        other => other.to_owned(),
    }
}

/// Returns `true` when `proc_name` identifies a critical OS shell or session
/// process that must never be closed by [`close_app_windows`].
#[must_use]
pub fn is_protected_system_proc(proc_name: &str) -> bool {
    let norm = normalize_app_token(proc_name);
    let stem = norm.strip_suffix(".exe").unwrap_or(&norm);
    matches!(
        stem,
        "" | "explorer"
            | "dwm"
            | "csrss"
            | "winlogon"
            | "lsass"
            | "services"
            | "smss"
            | "wininit"
            | "svchost"
            | "searchhost"
            | "searchapp"
            | "shellexperiencehost"
            | "startmenuexperiencehost"
            | "applicationframehost"
            | "textinputhost"
            | "systemsettings"
            | "lockapp"
            | "sihost"
            | "ctfmon"
            | "conhost"
    )
}

/// Returns `true` when `class_name` identifies a Windows desktop shell or
/// taskbar chrome surface (not a user application window).
#[must_use]
pub fn is_shell_window_class(class_name: &str) -> bool {
    let lower = class_name.trim().to_ascii_lowercase();
    matches!(
        lower.as_str(),
        "shell_traywnd"
            | "shell_secondarytraywnd"
            | "progman"
            | "workerw"
            | "dv2controlhost"
            | "notifyiconoverflowwindow"
            | "toplevelwindowforoverflowxamlisland"
            | "tasklistthumbnailwnd"
            | "multitaskingviewframe"
    )
}

/// Expand a user query into normalized process/title aliases for graceful
/// window closing.
#[must_use]
pub fn expand_close_aliases(query: &str) -> Vec<String> {
    let mut aliases = Vec::new();
    let mut push = |raw: &str| {
        let norm = normalize_app_token(raw);
        let stem = norm.strip_suffix(".exe").unwrap_or(&norm);
        if !stem.is_empty() && !aliases.iter().any(|existing| existing == stem) {
            aliases.push(stem.to_owned());
        }
    };
    let canonical = canonical_app_name(query);
    push(&canonical);
    push(query);
    let extra: &[&str] = match canonical.as_str() {
        "wechat" => &["wechat", "weixin"],
        "chrome" => &["chrome", "googlechrome"],
        "msedge" => &["msedge", "edge", "microsoftedge"],
        "firefox" => &["firefox", "mozillafirefox"],
        "visualstudiocode" => &["visualstudiocode", "vscode", "code"],
        "unrealengine" => &["unrealengine", "unrealeditor"],
        "obsstudio" => &["obsstudio", "obs64", "obs32", "obs"],
        "powerpoint" => &["powerpoint", "powerpnt", "microsoftpowerpoint"],
        "word" => &["word", "winword", "microsoftword"],
        "excel" => &["excel", "microsoftexcel"],
        "calculator" => &["calculator", "calculatorapp", "calc"],
        "feishu" => &["feishu", "lark"],
        "dingtalk" => &["dingtalk", "dingtalklauncher"],
        "qq" => &["qq", "qqnt"],
        "blender" => &["blender", "blenderlauncher"],
        "houdini" => &["houdini", "houdinifx", "houdinicore", "hindie"],
        _ => &[],
    };
    for &alias in extra {
        push(alias);
    }
    aliases
}

/// Decide whether a top-level window matches any explicit executable or
/// canonical alias from [`expand_close_aliases`], always rejecting protected
/// system processes.
///
/// Only exact canonical or executable-stem matches qualify so unrelated
/// processes (for example `obsidian` vs `obs`, `1password` vs `word`, or a
/// browser tab mentioning another app in its title) are never closed.
#[must_use]
pub fn matches_close_window(proc_stem: &str, _title: &str, aliases: &[String]) -> bool {
    if is_protected_system_proc(proc_stem) {
        return false;
    }
    let proc_norm = normalize_app_token(proc_stem);
    let proc_norm = proc_norm.strip_suffix(".exe").unwrap_or(&proc_norm);
    let proc_base = strip_launcher_suffix(proc_norm);
    let proc_canon = canonical_app_name(proc_stem);

    for alias in aliases {
        if alias.chars().count() < 2 {
            continue;
        }
        if proc_canon == *alias || proc_norm == *alias || proc_base == *alias {
            return true;
        }
    }
    false
}

/// Expand a canonical or user-provided application name into all executable
/// stems (without `.exe`) that may own its system-tray-hidden main window.
#[must_use]
pub fn tray_process_aliases(raw: &str) -> Vec<String> {
    let canonical = canonical_app_name(raw);
    let mut out = Vec::new();
    let mut push = |value: &str| {
        let clean = value.trim().to_ascii_lowercase();
        let stem = clean.strip_suffix(".exe").unwrap_or(&clean);
        let stem = strip_launcher_suffix(stem);
        if !stem.is_empty() && !out.iter().any(|existing| existing == stem) {
            out.push(stem.to_owned());
        }
    };
    push(raw);
    push(&canonical);
    let extras: &[&str] = match canonical.as_str() {
        "wechat" => &["weixin", "wechat"],
        "feishu" => &["feishu", "lark"],
        "dingtalk" => &["dingtalk", "dingtalklauncher"],
        "qq" => &["qq", "qqnt"],
        "telegram" => &["telegram"],
        "discord" => &["discord"],
        "slack" => &["slack"],
        "visualstudiocode" => &["code", "visualstudiocode"],
        "chrome" => &["chrome"],
        "msedge" => &["msedge"],
        "firefox" => &["firefox"],
        "blender" => &["blender"],
        "obsstudio" => &["obs64", "obs32", "obs"],
        _ => &[],
    };
    for alias in extras {
        push(alias);
    }
    out
}

/// Returns `true` when two process or display names belong to the same logical
/// desktop application family (such as `Weixin.exe` and `WeChat.exe`,
/// `Code.exe` and `Visual Studio Code`, or `blender-launcher.exe` and `blender.exe`).
///
/// ```
/// use dcc_cua_sdk::desktop::same_app_family;
///
/// assert!(same_app_family("Weixin.exe", "WeChat.exe"));
/// assert!(same_app_family("Code.exe", "Visual Studio Code"));
/// assert!(same_app_family("blender-launcher.exe", "blender.exe"));
/// assert!(!same_app_family("notepad.exe", "chrome.exe"));
/// ```
#[must_use]
pub fn same_app_family(a: &str, b: &str) -> bool {
    let ca = canonical_app_name(a);
    let cb = canonical_app_name(b);
    if ca.is_empty() || cb.is_empty() {
        return false;
    }
    if ca == cb {
        return true;
    }
    let aliases_a = tray_process_aliases(a);
    let aliases_b = tray_process_aliases(b);
    aliases_a
        .iter()
        .any(|x| aliases_b.iter().any(|y| !x.is_empty() && x == y))
}

// ---------------------------------------------------------------------------
// Closable window enumeration & graceful WM_CLOSE
// ---------------------------------------------------------------------------

/// Enumerate visible, unowned top-level application windows (including
/// minimized taskbar windows), excluding `self_pid`.
///
/// On non-Windows hosts this currently returns an empty list.
#[must_use]
pub fn enumerate_closable_windows(self_pid: u32) -> Vec<ClosableWindow> {
    #[cfg(windows)]
    {
        dcc_cua_platform_windows::enumerate_closable_windows(self_pid)
            .into_iter()
            .map(|win| ClosableWindow {
                hwnd: win.hwnd,
                pid: win.pid,
                proc_stem: win.proc_stem,
                title: win.title,
            })
            .collect()
    }
    #[cfg(not(windows))]
    {
        let _ = self_pid;
        Vec::new()
    }
}

/// Gracefully close all matching top-level windows (including minimized taskbar
/// windows) of `query` using native `WM_CLOSE`, refusing protected system
/// processes and excluding `self_pid`.
///
/// Returns the number of windows confirmed closed within ~950 ms and any
/// windows still open (for example when an unsaved-changes dialog blocked exit).
pub fn close_app_windows(query: &str, self_pid: u32) -> Result<CloseAppOutcome, String> {
    close_app_windows_matching(query, self_pid, &[], |_| true)
}

/// Variant of [`close_app_windows`] that accepts additional caller-supplied
/// aliases and a per-window policy filter `allow`.
pub fn close_app_windows_matching<F>(
    query: &str,
    self_pid: u32,
    extra_aliases: &[String],
    allow: F,
) -> Result<CloseAppOutcome, String>
where
    F: Fn(&ClosableWindow) -> bool,
{
    let trimmed = query.trim();
    if trimmed.is_empty() {
        return Err("application query must not be empty".into());
    }
    if is_protected_system_proc(trimmed) || is_protected_system_proc(&canonical_app_name(trimmed)) {
        return Err(format!(
            "refusing to close protected system process `{trimmed}`"
        ));
    }

    #[cfg(windows)]
    {
        let mut aliases = expand_close_aliases(trimmed);
        for extra in extra_aliases {
            let norm = normalize_app_token(extra);
            let stem = norm.strip_suffix(".exe").unwrap_or(&norm);
            if !stem.is_empty() && !aliases.iter().any(|existing| existing == stem) {
                aliases.push(stem.to_owned());
            }
        }
        let initial = enumerate_closable_windows(self_pid);
        let targets: Vec<ClosableWindow> = initial
            .into_iter()
            .filter(|win| {
                win.pid != self_pid
                    && matches_close_window(&win.proc_stem, &win.title, &aliases)
                    && allow(win)
            })
            .collect();
        if targets.is_empty() {
            return Ok(CloseAppOutcome {
                closed: 0,
                remaining: 0,
                app_name: trimmed.to_owned(),
            });
        }

        let app_name = targets[0].proc_stem.clone();
        let target_identities: Vec<(u64, u32)> =
            targets.iter().map(|win| (win.hwnd, win.pid)).collect();
        for &(hwnd, _) in &target_identities {
            let _ = dcc_cua_platform_windows::post_wm_close_nonblocking(hwnd);
        }

        let deadline = std::time::Instant::now() + std::time::Duration::from_millis(950);
        let mut remaining = target_identities.len();
        while std::time::Instant::now() < deadline {
            std::thread::sleep(std::time::Duration::from_millis(100));
            // Probe each original HWND directly instead of only scanning visible
            // windows, so an app that hides to the system tray on WM_CLOSE stays
            // counted as remaining rather than falsely reported as closed.
            remaining = target_identities
                .iter()
                .filter(|&&(hwnd, pid)| {
                    inspect_hwnd_target(hwnd).is_some_and(|info| info.pid == pid)
                })
                .count();
            if remaining == 0 {
                break;
            }
        }
        let closed = target_identities.len().saturating_sub(remaining);
        Ok(CloseAppOutcome {
            closed,
            remaining,
            app_name,
        })
    }

    #[cfg(not(windows))]
    {
        let _ = (self_pid, extra_aliases, allow);
        Err("close_app_windows is currently implemented for Windows".into())
    }
}

// ---------------------------------------------------------------------------
// Window target inspection, foreground surfacing, sub-windows & tray wake
// ---------------------------------------------------------------------------

/// Returns `true` when OS process `pid` is currently running.
#[must_use]
pub fn process_alive(pid: u32) -> bool {
    if pid == 0 {
        return false;
    }
    #[cfg(windows)]
    {
        dcc_cua_platform_windows::process_alive(pid)
    }
    #[cfg(unix)]
    {
        unsafe extern "C" {
            fn kill(pid: i32, sig: i32) -> i32;
        }
        let Ok(pid_i32) = i32::try_from(pid) else {
            return false;
        };
        // SAFETY: `kill(pid, 0)` with `pid > 0` sends no signal and only probes existence.
        if unsafe { kill(pid_i32, 0) } == 0 {
            return true;
        }
        std::io::Error::last_os_error().kind() == std::io::ErrorKind::PermissionDenied
    }
    #[cfg(not(any(windows, unix)))]
    {
        false
    }
}

/// Returns the raw OS foreground window handle, if any.
#[must_use]
pub fn foreground_hwnd() -> Option<u64> {
    #[cfg(windows)]
    {
        dcc_cua_platform_windows::foreground_hwnd()
    }
    #[cfg(not(windows))]
    {
        None
    }
}

/// Returns `true` when Windows Desktop / Taskbar / Shell currently holds OS focus.
#[must_use]
pub fn foreground_is_shell() -> bool {
    #[cfg(windows)]
    {
        match dcc_cua_platform_windows::foreground_window_class() {
            None => dcc_cua_platform_windows::foreground_hwnd().is_none(),
            Some(class) => is_shell_window_class(&class),
        }
    }
    #[cfg(not(windows))]
    {
        false
    }
}

/// Inspect a single live window handle (`HWND` on Windows) in O(1) time.
///
/// Works for both top-level windows and owned modal dialogs (such as `#32770`
/// file pickers or preferences dialogs). Returns `None` on non-Windows hosts
/// or when `hwnd` is `0` / no longer valid.
#[must_use]
pub fn inspect_hwnd_target(hwnd: u64) -> Option<WindowTargetInfo> {
    if hwnd == 0 {
        return None;
    }
    #[cfg(windows)]
    {
        dcc_cua_platform_windows::inspect_hwnd_target(hwnd).map(WindowTargetInfo::from)
    }
    #[cfg(not(windows))]
    {
        None
    }
}

/// Inspect the current OS foreground window, returning its normalized
/// [`WindowTargetInfo`] when available.
#[must_use]
pub fn foreground_window_info() -> Option<WindowTargetInfo> {
    foreground_hwnd().and_then(inspect_hwnd_target)
}

/// Restore (if minimized) and surface a live window handle to the foreground.
///
/// On Windows this applies an `AttachThreadInput` + Z-order raise sequence with
/// a Foreground-Lock fallback (`Alt` key-up pulse + `SwitchToThisWindow`).
/// Returns `false` on non-Windows hosts or when `hwnd` cannot be surfaced.
#[must_use]
pub fn surface_hwnd(hwnd: u64) -> bool {
    if hwnd == 0 {
        return false;
    }
    #[cfg(windows)]
    {
        dcc_cua_platform_windows::surface_hwnd(hwnd)
    }
    #[cfg(not(windows))]
    {
        false
    }
}

/// Returns `true` when `candidate` is an interactive sub-window, modal dialog,
/// or OS file picker related to `current` (or returning to one of `ancestors`),
/// excluding `self_pid`, OS shell classes, and tiny transient menus/tooltips
/// (`< 180 x 90` pixels).
#[must_use]
pub fn is_related_subwindow_for_pid(
    current: &WindowTargetInfo,
    candidate: &WindowTargetInfo,
    ancestors: &[WindowTargetInfo],
    self_pid: u32,
) -> bool {
    if candidate.window_id == 0
        || candidate.pid == 0
        || candidate.window_id == current.window_id
        || candidate.pid == self_pid
        || !candidate.visible
        || candidate.minimized
    {
        return false;
    }
    let class_lower = candidate.class_name.trim().to_ascii_lowercase();
    if is_shell_window_class(&class_lower)
        || matches!(
            class_lower.as_str(),
            "consolewindowclass" | "tao thread event target" | "tooltips_class32" | "#32768"
        )
    {
        return false;
    }
    if candidate.bounds[2] < 180 || candidate.bounds[3] < 90 {
        return false;
    }
    candidate.pid == current.pid
        || candidate.owner_window_id == Some(current.window_id)
        || same_app_family(&current.app_name, &candidate.app_name)
        || ancestors.iter().any(|ancestor| {
            ancestor.window_id == candidate.window_id
                || (ancestor.pid != 0 && ancestor.pid == candidate.pid)
                || (ancestor.window_id != 0
                    && candidate.owner_window_id == Some(ancestor.window_id))
        })
}

/// Convenience wrapper around [`is_related_subwindow_for_pid`] using the
/// current process ID as `self_pid`.
#[must_use]
pub fn is_related_subwindow(
    current: &WindowTargetInfo,
    candidate: &WindowTargetInfo,
    ancestors: &[WindowTargetInfo],
) -> bool {
    is_related_subwindow_for_pid(current, candidate, ancestors, std::process::id())
}

/// Inspect the current OS foreground window and return it when it is a valid
/// related sub-window / modal dialog of `current` (or one of `ancestors`).
#[must_use]
pub fn foreground_related_window(
    current: &WindowTargetInfo,
    ancestors: &[WindowTargetInfo],
) -> Option<WindowTargetInfo> {
    let fg = foreground_window_info()?;
    if fg.window_id == current.window_id {
        return None;
    }
    is_related_subwindow(current, &fg, ancestors).then_some(fg)
}

/// Unhide and restore a running system-tray-hidden main window matching any
/// candidate application name or process stem (automatically expanding family
/// aliases via [`tray_process_aliases`]).
#[must_use]
pub fn wake_tray_window<S: AsRef<str>>(candidates: &[S]) -> Option<WindowTargetInfo> {
    if candidates.is_empty() {
        return None;
    }
    let mut expanded = Vec::new();
    for candidate in candidates {
        for alias in tray_process_aliases(candidate.as_ref()) {
            if !expanded.iter().any(|existing| existing == &alias) {
                expanded.push(alias);
            }
        }
    }
    if expanded.is_empty() {
        return None;
    }
    #[cfg(windows)]
    {
        let refs: Vec<&str> = expanded.iter().map(String::as_str).collect();
        dcc_cua_platform_windows::wake_tray_window(&refs).map(WindowTargetInfo::from)
    }
    #[cfg(not(windows))]
    {
        let _ = expanded;
        None
    }
}

// ---------------------------------------------------------------------------
// Catalog selection, detached app launch & strict http(s) URL opening
// ---------------------------------------------------------------------------

fn is_catalog_noise(name_lower: &str) -> bool {
    name_lower.contains("uninstall")
        || name_lower.contains("bugreporter")
        || name_lower.contains("readme")
        || name_lower.contains("license")
}

fn extract_version_tuple(label: &str) -> Vec<u32> {
    // Strip parenthesized/bracketed qualifier blocks such as `(64-bit)` or `[x64]`
    // so architecture suffixes never overwrite semantic application versions.
    let mut stripped = String::with_capacity(label.len());
    let mut depth = 0usize;
    for ch in label.chars() {
        match ch {
            '(' | '[' => {
                depth += 1;
                stripped.push(' ');
            }
            ')' | ']' => {
                depth = depth.saturating_sub(1);
                stripped.push(' ');
            }
            _ if depth == 0 => stripped.push(ch),
            _ => {}
        }
    }

    let mut best_dotted: Option<Vec<u32>> = None;
    let mut best_single: Option<Vec<u32>> = None;
    for raw_token in stripped.split_whitespace() {
        let lower = raw_token.to_ascii_lowercase();
        if lower.ends_with("-bit") || lower.ends_with("bit") {
            continue;
        }
        let cleaned = raw_token.trim_start_matches(['v', 'V']);
        for token in cleaned.split(|c: char| !c.is_ascii_digit() && c != '.') {
            let trimmed = token.trim_matches('.');
            if trimmed.is_empty() {
                continue;
            }
            let parts: Vec<u32> = trimmed
                .split('.')
                .filter_map(|p| p.parse::<u32>().ok())
                .collect();
            if parts.len() >= 2 {
                best_dotted = Some(parts);
            } else if parts.len() == 1 {
                best_single = Some(parts);
            }
        }
    }
    best_dotted.or(best_single).unwrap_or_default()
}

/// Select the best installed catalog entry matching `query`, preferring exact
/// name matches, then canonical/process-stem matches, then prefix matches, and
/// choosing the highest detected version (e.g. `"Blender 5.2"` over
/// `"Blender 4.3"`) within the same tier.
#[must_use]
pub fn select_catalog_app<'a>(
    apps: &'a [InstalledAppInfo],
    query: &str,
) -> Option<&'a InstalledAppInfo> {
    let trimmed = query.trim();
    if trimmed.is_empty() {
        return None;
    }
    let q_norm = normalize_app_token(trimmed);
    let q_canon = canonical_app_name(trimmed);

    let mut best: Option<(u8, Vec<u32>, usize, &'a InstalledAppInfo)> = None;
    for app in apps {
        let name_trimmed = app.name.trim();
        if name_trimmed.is_empty() {
            continue;
        }
        let name_lower = name_trimmed.to_ascii_lowercase();
        if is_catalog_noise(&name_lower) {
            continue;
        }
        let name_norm = normalize_app_token(name_trimmed);
        let name_canon = canonical_app_name(name_trimmed);
        let proc_canon = app
            .process_name
            .as_deref()
            .map(canonical_app_name)
            .unwrap_or_default();
        let path_canon = extract_windows_exe(&app.launch_path)
            .as_deref()
            .and_then(windows_exe_stem)
            .map(strip_launcher_suffix)
            .map(canonical_app_name)
            .unwrap_or_default();

        let tier = if name_trimmed.eq_ignore_ascii_case(trimmed) || name_norm == q_norm {
            3u8
        } else if !q_canon.is_empty()
            && (name_canon == q_canon || proc_canon == q_canon || path_canon == q_canon)
        {
            2u8
        } else if q_norm.chars().count() >= 3 && name_norm.starts_with(&q_norm) {
            1u8
        } else {
            continue;
        };

        let version = extract_version_tuple(name_trimmed);
        let key = (tier, version, usize::MAX - name_trimmed.len());
        let replace = match &best {
            None => true,
            Some((best_tier, best_ver, best_inv_len, _)) => {
                key > (*best_tier, best_ver.clone(), *best_inv_len)
            }
        };
        if replace {
            best = Some((key.0, key.1, key.2, app));
        }
    }
    best.map(|(_, _, _, app)| app)
}

fn is_valid_url_host(host: &str) -> bool {
    if host.is_empty() || host.starts_with('.') || host.ends_with('.') || host.contains("..") {
        return false;
    }
    host.chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-'))
}

fn validate_url_authority(authority: &str) -> Result<(), String> {
    if authority.is_empty() {
        return Err("URL host is empty or invalid".into());
    }
    let hostport = match authority.rsplit_once('@') {
        Some((userinfo, rest)) => {
            if userinfo.is_empty() || rest.is_empty() {
                return Err("URL authority is empty or invalid".into());
            }
            rest
        }
        None => authority,
    };
    if let Some(rest) = hostport.strip_prefix('[') {
        let Some((ipv6, after)) = rest.split_once(']') else {
            return Err("URL IPv6 host is missing closing bracket".into());
        };
        if ipv6.is_empty()
            || !ipv6.contains(':')
            || !ipv6
                .chars()
                .all(|c| c.is_ascii_hexdigit() || matches!(c, ':' | '.'))
        {
            return Err("URL IPv6 host is invalid".into());
        }
        if !after.is_empty() {
            let Some(port_str) = after.strip_prefix(':') else {
                return Err("URL authority has trailing characters after IPv6 host".into());
            };
            if port_str.parse::<u16>().ok().is_none_or(|p| p == 0) {
                return Err("URL port is invalid".into());
            }
        }
        return Ok(());
    }
    if hostport.contains(['[', ']']) {
        return Err("URL host contains unexpected brackets".into());
    }
    let (host, port) = match hostport.split_once(':') {
        Some((h, p)) => (h, Some(p)),
        None => (hostport, None),
    };
    if !is_valid_url_host(host) {
        return Err("URL host is empty or invalid".into());
    }
    if let Some(port_str) = port
        && port_str.parse::<u16>().ok().is_none_or(|p| p == 0)
    {
        return Err("URL port is invalid".into());
    }
    Ok(())
}

/// Strictly validate an external web URL before launching it.
///
/// Only `http://` and `https://` URLs with a non-empty valid host (including
/// optional valid ports and bracketed IPv6 literals) and no whitespace,
/// control characters, or shell/quoting metacharacters are allowed.
///
/// ```
/// use dcc_cua_sdk::desktop::validate_open_url;
///
/// assert!(validate_open_url("https://github.com/dcc-mcp/dcc-cua").is_ok());
/// assert!(validate_open_url("http://[::1]:8080/health").is_ok());
/// assert!(validate_open_url("https://:443").is_err());
/// assert!(validate_open_url("file:///etc/passwd").is_err());
/// assert!(validate_open_url("javascript:alert(1)").is_err());
/// ```
pub fn validate_open_url(raw: &str) -> Result<&str, String> {
    let url = raw.trim();
    if url.len() < 8 || url.len() > MAX_OPEN_URL_LEN {
        return Err("URL length out of range".into());
    }
    if url.chars().any(|c| {
        c.is_control()
            || c.is_whitespace()
            || matches!(c, '"' | '\'' | '`' | '<' | '>' | '\\' | '|')
    }) {
        return Err("URL contains disallowed characters".into());
    }
    let lower = url.to_ascii_lowercase();
    let host_part = lower
        .strip_prefix("https://")
        .or_else(|| lower.strip_prefix("http://"))
        .ok_or_else(|| "only http:// and https:// URLs are allowed".to_owned())?;
    let authority = host_part.split(['/', '?', '#']).next().unwrap_or("");
    validate_url_authority(authority)?;
    Ok(url)
}

/// Open a strictly validated `http://` or `https://` URL in the user's default
/// browser with zero shell expansion.
///
/// - Windows: in-process `ShellExecuteW` via `dcc-cua-platform-windows`.
/// - macOS: direct `open <url>` spawn (no shell).
/// - Linux/Unix: direct `xdg-open <url>` spawn (no shell).
pub fn open_url(url: &str) -> Result<(), String> {
    let clean = validate_open_url(url)?;
    #[cfg(windows)]
    {
        dcc_cua_platform_windows::open_url(clean)
    }
    #[cfg(target_os = "macos")]
    {
        let status = std::process::Command::new("open")
            .arg(clean)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .map_err(|err| format!("failed to launch browser URL via open: {err}"))?;
        if !status.success() {
            return Err(format!("open URL exited with status {status}"));
        }
        Ok(())
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let status = std::process::Command::new("xdg-open")
            .arg(clean)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .map_err(|err| format!("failed to launch browser URL via xdg-open: {err}"))?;
        if !status.success() {
            return Err(format!("xdg-open exited with status {status}"));
        }
        Ok(())
    }
    #[cfg(not(any(windows, unix)))]
    {
        let _ = clean;
        Err("open_url is unsupported on this platform".into())
    }
}

/// Launch a desktop application detached from the caller's process tree.
///
/// - Windows: wakes an already-running system-tray window if present
///   (`"tray_wake"`), otherwise selects the highest-version match from the
///   in-process OS catalog (`"os_catalog"`, reparenting direct `.exe` launches
///   to `explorer.exe`), falling back to the Start Menu launcher (`"start_menu"`).
/// - macOS: invokes `open -a <app_label>` directly without a shell.
/// - Linux/Unix: invokes `gtk-launch <label>.desktop` directly without a shell.
pub fn launch_app_detached(app_label: &str) -> Result<DetachedLaunchOutcome, String> {
    let trimmed = app_label.trim();
    if trimmed.is_empty()
        || trimmed.chars().count() > MAX_APP_LABEL_LEN
        || trimmed.chars().any(char::is_control)
    {
        return Err("invalid application label".into());
    }

    #[cfg(windows)]
    {
        if let Some(woken) = wake_tray_window(&[trimmed]) {
            return Ok(DetachedLaunchOutcome {
                app_label: if woken.title.trim().is_empty() {
                    trimmed.to_owned()
                } else {
                    woken.title
                },
                pid: Some(woken.pid),
                launch_tier: "tray_wake".into(),
                target: woken.app_name,
            });
        }

        let catalog = crate::native::list_installed_apps(true);
        if let Some(matched) = select_catalog_app(&catalog.apps, trimmed) {
            let aumid = matched
                .aumid
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned);
            let launch_path = matched.launch_path.trim();
            let req = crate::native::LaunchAppRequest {
                name: (aumid.is_none() && launch_path.is_empty()).then(|| matched.name.clone()),
                path: (aumid.is_none() && !launch_path.is_empty()).then(|| launch_path.to_owned()),
                aumid,
                ..Default::default()
            };
            let launched = crate::native::launch_app(&req)?;
            let pid = launched.pid.or_else(|| {
                let expected_proc = matched
                    .process_name
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned)
                    .or_else(|| {
                        extract_windows_exe(&launched.target)
                            .as_deref()
                            .and_then(windows_exe_stem)
                            .map(strip_launcher_suffix)
                            .map(str::to_owned)
                    })?;
                crate::native::wait_for_window(&crate::native::WaitForWindowQuery {
                    pid: None,
                    process_name: Some(expected_proc),
                    title_contains: None,
                    timeout_ms: Some(12_000),
                })
                .map(|win| win.pid)
            });
            return Ok(DetachedLaunchOutcome {
                app_label: matched.name.clone(),
                pid,
                launch_tier: "os_catalog".into(),
                target: launched.target,
            });
        }

        let launched = crate::native::launch_via_start_menu(trimmed, 14_000)?;
        Ok(DetachedLaunchOutcome {
            app_label: trimmed.to_owned(),
            pid: launched.pid,
            launch_tier: "start_menu".into(),
            target: launched.target,
        })
    }

    #[cfg(target_os = "macos")]
    {
        if trimmed.starts_with('-') {
            return Err("application label must not start with '-'".into());
        }
        let status = std::process::Command::new("open")
            .args(["-a", trimmed])
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .map_err(|err| format!("failed to launch `{trimmed}` via open: {err}"))?;
        if !status.success() {
            return Err(format!("open -a `{trimmed}` exited with status {status}"));
        }
        Ok(DetachedLaunchOutcome {
            app_label: trimmed.to_owned(),
            pid: None,
            launch_tier: "macos_open".into(),
            target: trimmed.to_owned(),
        })
    }

    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let candidates = linux_desktop_id_candidates(trimmed)?;
        let mut last_err = String::new();
        for desktop_id in candidates {
            match std::process::Command::new("gtk-launch")
                .arg(&desktop_id)
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .status()
            {
                Ok(status) if status.success() => {
                    return Ok(DetachedLaunchOutcome {
                        app_label: trimmed.to_owned(),
                        pid: None,
                        launch_tier: "xdg_launch".into(),
                        target: desktop_id,
                    });
                }
                Ok(status) => {
                    last_err = format!("gtk-launch `{desktop_id}` exited with status {status}");
                }
                Err(err) => {
                    return Err(format!(
                        "failed to launch `{desktop_id}` via gtk-launch: {err}"
                    ));
                }
            }
        }
        Err(last_err)
    }

    #[cfg(not(any(windows, unix)))]
    {
        let _ = trimmed;
        Err("launch_app_detached is unsupported on this platform".into())
    }
}

/// Build ordered Freedesktop `.desktop` ID candidates for a Linux `gtk-launch`
/// lookup, preserving exact case first (for reverse-DNS IDs such as
/// `org.example.CaseApp.desktop`) and falling back to lowercase when distinct.
pub fn linux_desktop_id_candidates(label: &str) -> Result<Vec<String>, String> {
    let trimmed = label.trim();
    if trimmed.is_empty()
        || trimmed.chars().count() > MAX_APP_LABEL_LEN
        || trimmed.chars().any(char::is_control)
        || trimmed.starts_with('-')
        || trimmed.contains("..")
        || trimmed.contains(['/', '\\'])
        || !trimmed
            .chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '_' | '-' | '.' | ' '))
    {
        return Err("invalid desktop entry label".into());
    }
    let stem = if trimmed.len() > ".desktop".len()
        && trimmed[trimmed.len() - ".desktop".len()..].eq_ignore_ascii_case(".desktop")
    {
        &trimmed[..trimmed.len() - ".desktop".len()]
    } else {
        trimmed
    };
    if stem.is_empty() || stem.ends_with('.') {
        return Err("invalid desktop entry label".into());
    }
    let exact = format!("{}.desktop", stem.replace(' ', "-"));
    let lower = format!("{}.desktop", stem.to_ascii_lowercase().replace(' ', "-"));
    let mut out = vec![exact];
    if out[0] != lower {
        out.push(lower);
    }
    Ok(out)
}

// ---------------------------------------------------------------------------
// UI Automation snapshot coordinate projection & prompt formatting
// ---------------------------------------------------------------------------

/// Project UIA element `#element_id`'s virtual-desktop center pixel from
/// `snapshot` into target coordinate space `space` (e.g. `[1000, 1000]` or
/// upload frame dimensions) relative to `window_rect` (`[x, y, width, height]`).
#[must_use]
pub fn resolve_ui_element_point(
    snapshot: &NativeUiSnapshot,
    element_id: u32,
    window_rect: [i32; 4],
    space: [u32; 2],
) -> Option<[u16; 2]> {
    if space[0] == 0 || space[1] == 0 {
        return None;
    }
    let element = snapshot.elements.iter().find(|el| el.id == element_id)?;
    let rw = f64::from(window_rect[2].max(1));
    let rh = f64::from(window_rect[3].max(1));
    let rx = (f64::from(element.center[0] - window_rect[0]) / rw).clamp(0.0, 0.999);
    let ry = (f64::from(element.center[1] - window_rect[1]) / rh).clamp(0.0, 0.999);
    let x = (rx * f64::from(space[0].saturating_sub(1))).round() as u16;
    let y = (ry * f64::from(space[1].saturating_sub(1))).round() as u16;
    Some([x, y])
}

/// Format a compact, token-efficient `UI_ELEMENTS` table from a
/// [`NativeUiSnapshot`] for visual grounding prompts.
#[must_use]
pub fn format_ui_snapshot_prompt(
    snapshot: &NativeUiSnapshot,
    window_rect: [i32; 4],
    space: [u32; 2],
    max_elements: usize,
) -> Option<String> {
    if snapshot.elements.is_empty() && snapshot.document_url.is_none() {
        return None;
    }
    let mut lines = Vec::new();
    if let Some(ref url) = snapshot.document_url {
        let title = serde_json::to_string(snapshot.document_title.as_deref().unwrap_or(""))
            .unwrap_or_else(|_| "\"\"".to_owned());
        let encoded_url = serde_json::to_string(url).unwrap_or_else(|_| "\"\"".to_owned());
        lines.push(format!("ACTIVE_DOCUMENT: title={title} url={encoded_url}"));
    }
    if !snapshot.elements.is_empty() && max_elements > 0 {
        let mut items = Vec::new();
        for el in snapshot.elements.iter().take(max_elements) {
            let Some([x, y]) = resolve_ui_element_point(snapshot, el.id, window_rect, space) else {
                continue;
            };
            let flags = match (el.editable, el.focused) {
                (true, true) => "*^",
                (true, false) => "*",
                (false, true) => "^",
                (false, false) => "",
            };
            let val = el
                .value
                .as_deref()
                .filter(|s| !s.is_empty())
                .map(|s| format!("={}", serde_json::to_string(s).unwrap_or_default()))
                .unwrap_or_default();
            let label = serde_json::to_string(&el.name).unwrap_or_else(|_| "\"\"".to_owned());
            items.push(format!(
                "#{} [{}{flags}] {label}{val} @({x},{y})",
                el.id, el.role
            ));
        }
        if !items.is_empty() {
            lines.push(format!(
                "UI_ELEMENTS (prefer `click #N` / `type #N \"text\"`; *=editable ^=focused): {}",
                items.join(" | ")
            ));
        }
    }
    (!lines.is_empty()).then(|| lines.join("\n"))
}

#[cfg(test)]
mod tests;
