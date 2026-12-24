use std::io;
use std::path::Path;

use dcc_cua_protocol::MAX_JSON_FRAME_BYTES;
use serde_json::{Value, json};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

use crate::cli_args::flag_value;

pub(crate) mod onboarding;
mod relay;
mod update;
const NATIVE_HOST_NAME: &str = "com.dcc_mcp.dcc_cua";

pub(crate) fn sync_existing_managed_extensions() -> Vec<String> {
    let mut notes = refresh_stale_native_host_manifests();
    notes.extend(update::sync_existing_managed_extensions());
    notes
}

pub(super) fn native_hello_ack() -> Value {
    json!({
        "schema": "dcc-cua.browser-extension.v1",
        "type": "hello_ack",
        "protocol": 1,
        "capabilities": ["native_host_bridge_v1", "task_owned_pairing_v1"],
    })
}

#[derive(Clone, Copy)]
enum BrowserFamily {
    Chrome,
    Edge,
    Firefox,
}

impl BrowserFamily {
    fn parse(value: &str) -> Result<Self, String> {
        match value {
            "chrome" => Ok(Self::Chrome),
            "edge" => Ok(Self::Edge),
            "firefox" => Ok(Self::Firefox),
            _ => Err("--browser must be chrome, edge, or firefox".into()),
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Chrome => "chrome",
            Self::Edge => "edge",
            Self::Firefox => "firefox",
        }
    }
}

pub(crate) fn execute_management(flags: &[String]) -> Result<(), Box<dyn std::error::Error>> {
    let subcommand = flags
        .first()
        .map(String::as_str)
        .ok_or("browser-extension requires plan, status, install-native-host, or update")?;
    let browser = flag_value(flags, "--browser")
        .ok_or("browser-extension requires --browser chrome|edge|firefox")?;
    let browser = BrowserFamily::parse(&browser)?;
    if subcommand == "update" {
        return update::execute_update(browser, &flags[1..]);
    }
    let extension_id = flag_value(flags, "--extension-id")
        .ok_or("browser-extension requires --extension-id PUBLISHED_ID")?;
    validate_extension_id(&extension_id)?;
    match subcommand {
        "install-native-host" => {
            let manifest_path = install_native_host(browser, &extension_id)?;
            stdoutln!(
                "{}",
                serde_json::to_string_pretty(&json!({
                    "type": "browser_extension_native_host_installed",
                    "browser": browser.name(),
                    "extension_id": extension_id,
                    "manifest_path": manifest_path,
                    "next_action": "verify the signed extension installation, then use task-authorized browser_extension_pair when advertised; verify the exact-origin pairing and a fresh snapshot before testing",
                    "silent_extension_sideload": false,
                }))?
            );
        }
        "status" => {
            stdoutln!(
                "{}",
                serde_json::to_string_pretty(&native_host_status(browser, &extension_id)?)?
            );
        }
        "plan" => {
            let cdp_state = flag_value(flags, "--cdp-state").unwrap_or_else(|| "available".into());
            if !matches!(cdp_state.as_str(), "available" | "unavailable") {
                return Err("--cdp-state must be available or unavailable".into());
            }
            let status = native_host_status(browser, &extension_id)?;
            let registered = status["native_host_registered"].as_bool() == Some(true);
            let plan = onboarding::provider_plan(cdp_state == "available", registered);
            stdoutln!(
                "{}",
                serde_json::to_string_pretty(&json!({
                    "type": "browser_provider_plan",
                    "browser": browser.name(),
                    "extension_id": extension_id,
                    "cdp_state": cdp_state,
                    "native_host": status,
                    "plan": plan,
                    "onboarding": onboarding::setup_guidance(browser.name(), &extension_id),
                }))?
            );
        }
        _ => {
            return Err(
                "browser-extension requires plan, status, install-native-host, or update".into(),
            );
        }
    }
    Ok(())
}

pub(super) fn validate_extension_id(extension_id: &str) -> Result<(), String> {
    if extension_id.is_empty()
        || extension_id.len() > 128
        || !extension_id
            .chars()
            .all(|character| character.is_ascii_alphanumeric() || "@._-".contains(character))
    {
        return Err("extension id must contain 1..128 ASCII letters, digits, @, ., _, or -".into());
    }
    Ok(())
}

fn normalize_native_host_executable(path: &Path) -> std::path::PathBuf {
    #[cfg(windows)]
    {
        let raw = path.to_string_lossy();
        if let Some(unc) = raw.strip_prefix(r"\\?\UNC\") {
            return std::path::PathBuf::from(format!(r"\\{unc}"));
        }
        if let Some(stripped) = raw.strip_prefix(r"\\?\") {
            return std::path::PathBuf::from(stripped);
        }
    }
    path.to_path_buf()
}

fn install_native_host(
    browser: BrowserFamily,
    extension_id: &str,
) -> Result<String, Box<dyn std::error::Error>> {
    let manifest_path = native_manifest_path(browser)?;
    let parent = manifest_path
        .parent()
        .ok_or("native messaging manifest path has no parent")?;
    std::fs::create_dir_all(parent)?;
    // Chromium on Windows invokes native hosts via `cmd.exe /c`, which rejects
    // `\\?\` verbatim prefixes emitted by `std::fs::canonicalize`.
    let executable =
        normalize_native_host_executable(&std::fs::canonicalize(std::env::current_exe()?)?);
    let identity_field = match browser {
        BrowserFamily::Firefox => json!({"allowed_extensions": [extension_id]}),
        BrowserFamily::Chrome | BrowserFamily::Edge => json!({
            "allowed_origins": [format!("chrome-extension://{extension_id}/")]
        }),
    };
    let mut manifest = json!({
        "name": NATIVE_HOST_NAME,
        "description": "DCC-CUA browser extension native messaging bridge",
        "path": executable,
        "type": "stdio",
    });
    manifest
        .as_object_mut()
        .expect("manifest is an object")
        .extend(
            identity_field
                .as_object()
                .expect("identity is an object")
                .clone(),
        );
    std::fs::write(&manifest_path, serde_json::to_vec_pretty(&manifest)?)?;
    register_native_manifest(browser, &manifest_path)?;
    Ok(manifest_path.to_string_lossy().into_owned())
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct NativeHostHealth {
    exact_identity: bool,
    executable_path: Option<String>,
    executable_exists: bool,
    executable_matches_current: bool,
}

fn normalized_path_eq(left: &Path, right: &Path) -> bool {
    let normalize = |path: &Path| {
        let canonical = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
        let cleaned = normalize_native_host_executable(&canonical);
        let text = cleaned.to_string_lossy().into_owned();
        #[cfg(windows)]
        {
            text.to_ascii_lowercase()
        }
        #[cfg(not(windows))]
        {
            text
        }
    };
    normalize(left) == normalize(right)
}

fn inspect_native_manifest(
    browser: BrowserFamily,
    extension_id: &str,
    manifest: Option<&Value>,
    current_exe: Option<&Path>,
) -> NativeHostHealth {
    let exact_identity = manifest.is_some_and(|manifest| match browser {
        BrowserFamily::Firefox => manifest["allowed_extensions"]
            .as_array()
            .is_some_and(|values| values.iter().any(|value| value == extension_id)),
        BrowserFamily::Chrome | BrowserFamily::Edge => manifest["allowed_origins"]
            .as_array()
            .is_some_and(|values| {
                values
                    .iter()
                    .any(|value| value == &format!("chrome-extension://{extension_id}/"))
            }),
    });
    let executable_path = manifest
        .and_then(|manifest| manifest["path"].as_str())
        .map(str::trim)
        .filter(|path| !path.is_empty())
        .map(str::to_owned);
    let executable_exists = executable_path
        .as_deref()
        .is_some_and(|path| Path::new(path).is_file());
    let executable_matches_current = executable_exists
        && executable_path
            .as_deref()
            .zip(current_exe)
            .is_some_and(|(path, current)| normalized_path_eq(Path::new(path), current));
    NativeHostHealth {
        exact_identity,
        executable_path,
        executable_exists,
        executable_matches_current,
    }
}

/// Repair an already-present native messaging manifest whose recorded `path`
/// no longer exists on disk, without creating new browser registrations or
/// changing `allowed_origins` / `allowed_extensions`.
fn refresh_stale_manifest_file(
    manifest_path: &Path,
    current_exe: &Path,
) -> Result<bool, Box<dyn std::error::Error>> {
    let Ok(bytes) = std::fs::read(manifest_path) else {
        return Ok(false);
    };
    let Ok(mut manifest) = serde_json::from_slice::<Value>(&bytes) else {
        return Ok(false);
    };
    if manifest["name"].as_str() != Some(NATIVE_HOST_NAME) {
        return Ok(false);
    }
    let existing_path = manifest["path"]
        .as_str()
        .map(str::trim)
        .filter(|path| !path.is_empty());
    if existing_path.is_some_and(|path| Path::new(path).is_file()) {
        return Ok(false);
    }
    let Some(object) = manifest.as_object_mut() else {
        return Ok(false);
    };
    let normalized = normalize_native_host_executable(
        &std::fs::canonicalize(current_exe).unwrap_or_else(|_| current_exe.to_path_buf()),
    );
    object.insert(
        "path".to_owned(),
        Value::String(normalized.to_string_lossy().into_owned()),
    );
    std::fs::write(manifest_path, serde_json::to_vec_pretty(&manifest)?)?;
    Ok(true)
}

fn refresh_stale_native_host_manifests() -> Vec<String> {
    let mut notes = Vec::new();
    let Ok(current_exe) = std::env::current_exe() else {
        return notes;
    };
    for browser in [
        BrowserFamily::Chrome,
        BrowserFamily::Edge,
        BrowserFamily::Firefox,
    ] {
        let Ok(manifest_path) = native_manifest_path(browser) else {
            continue;
        };
        if matches!(
            refresh_stale_manifest_file(&manifest_path, &current_exe),
            Ok(true)
        ) {
            let _ = register_native_manifest(browser, &manifest_path);
            notes.push(format!(
                "browser-extension ({}) refreshed stale native host path in {}",
                browser.name(),
                manifest_path.display()
            ));
        }
    }
    notes
}

fn native_host_status(
    browser: BrowserFamily,
    extension_id: &str,
) -> Result<Value, Box<dyn std::error::Error>> {
    let manifest_path = native_manifest_path(browser)?;
    let manifest = std::fs::read(&manifest_path)
        .ok()
        .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok());
    let current_exe = std::env::current_exe().ok();
    let health = inspect_native_manifest(
        browser,
        extension_id,
        manifest.as_ref(),
        current_exe.as_deref(),
    );
    Ok(json!({
        "type": "browser_extension_native_host_status",
        "browser": browser.name(),
        "extension_id": extension_id,
        "manifest_path": manifest_path,
        "executable_path": health.executable_path,
        "executable_exists": health.executable_exists,
        "executable_matches_current": health.executable_matches_current,
        "native_host_registered": health.exact_identity
            && health.executable_exists
            && native_manifest_registered(browser, &manifest_path),
        "extension_connection": "query Host browser_extension_status after opening the exact logical-task window session",
    }))
}

fn native_manifest_path(browser: BrowserFamily) -> Result<std::path::PathBuf, io::Error> {
    #[cfg(windows)]
    {
        let root = std::env::var_os("LOCALAPPDATA")
            .map(std::path::PathBuf::from)
            .ok_or_else(|| {
                io::Error::new(io::ErrorKind::NotFound, "LOCALAPPDATA is unavailable")
            })?;
        return Ok(root
            .join("dcc-cua")
            .join("native-messaging")
            .join(format!("{}.json", browser.name())));
    }
    #[cfg(target_os = "macos")]
    {
        let home = std::env::var_os("HOME")
            .map(std::path::PathBuf::from)
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "HOME is unavailable"))?;
        let directory = match browser {
            BrowserFamily::Chrome => {
                "Library/Application Support/Google/Chrome/NativeMessagingHosts"
            }
            BrowserFamily::Edge => {
                "Library/Application Support/Microsoft Edge/NativeMessagingHosts"
            }
            BrowserFamily::Firefox => "Library/Application Support/Mozilla/NativeMessagingHosts",
        };
        return Ok(home
            .join(directory)
            .join(format!("{NATIVE_HOST_NAME}.json")));
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let home = std::env::var_os("HOME")
            .map(std::path::PathBuf::from)
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "HOME is unavailable"))?;
        let directory = match browser {
            BrowserFamily::Chrome => ".config/google-chrome/NativeMessagingHosts",
            BrowserFamily::Edge => ".config/microsoft-edge/NativeMessagingHosts",
            BrowserFamily::Firefox => ".mozilla/native-messaging-hosts",
        };
        return Ok(home
            .join(directory)
            .join(format!("{NATIVE_HOST_NAME}.json")));
    }
    #[allow(unreachable_code)]
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "native messaging is unsupported on this platform",
    ))
}

fn register_native_manifest(
    browser: BrowserFamily,
    manifest_path: &Path,
) -> Result<(), Box<dyn std::error::Error>> {
    #[cfg(windows)]
    {
        let vendor = match browser {
            BrowserFamily::Chrome => "Google\\Chrome",
            BrowserFamily::Edge => "Microsoft\\Edge",
            BrowserFamily::Firefox => "Mozilla",
        };
        let key = format!("HKCU\\Software\\{vendor}\\NativeMessagingHosts\\{NATIVE_HOST_NAME}");
        let output = crate::owned_process::command(
            crate::owned_process::OwnedConsoleChildRole::NativeMessagingRegistry,
            "reg.exe",
        )
        .args(["add", &key, "/ve", "/t", "REG_SZ", "/d"])
        .arg(manifest_path)
        .arg("/f")
        .output()?;
        if !output.status.success() {
            return Err(format!(
                "failed to register native messaging manifest: {}",
                String::from_utf8_lossy(&output.stderr).trim()
            )
            .into());
        }
    }
    #[cfg(not(windows))]
    {
        let _ = browser;
        let _ = manifest_path;
    }
    Ok(())
}

fn native_manifest_registered(browser: BrowserFamily, manifest_path: &Path) -> bool {
    #[cfg(windows)]
    {
        let vendor = match browser {
            BrowserFamily::Chrome => "Google\\Chrome",
            BrowserFamily::Edge => "Microsoft\\Edge",
            BrowserFamily::Firefox => "Mozilla",
        };
        let key = format!("HKCU\\Software\\{vendor}\\NativeMessagingHosts\\{NATIVE_HOST_NAME}");
        let Ok(output) = crate::owned_process::command(
            crate::owned_process::OwnedConsoleChildRole::NativeMessagingRegistry,
            "reg.exe",
        )
        .args(["query", &key, "/ve"])
        .output() else {
            return false;
        };
        output.status.success()
            && String::from_utf8_lossy(&output.stdout)
                .contains(manifest_path.to_string_lossy().as_ref())
    }
    #[cfg(not(windows))]
    {
        let _ = browser;
        manifest_path.is_file()
    }
}

pub(crate) fn invocation_origin(arguments: &[String]) -> Option<String> {
    if let Some(origin) = arguments.first().filter(|argument| {
        argument.starts_with("chrome-extension://") || argument.starts_with("moz-extension://")
    }) {
        return Some((*origin).clone());
    }
    // Chromium on Windows may also pass `--parent-window=<hwnd>` before the origin argument.
    if arguments.len() >= 2
        && arguments[0].starts_with("--parent-window=")
        && (arguments[1].starts_with("chrome-extension://")
            || arguments[1].starts_with("moz-extension://"))
    {
        return Some(arguments[1].clone());
    }
    if arguments.len() >= 2
        && Path::new(&arguments[0])
            .extension()
            .is_some_and(|extension| extension.eq_ignore_ascii_case("json"))
        && !arguments[1].starts_with('-')
    {
        return Some(arguments[1].clone());
    }
    None
}

pub(crate) async fn run_native_host(
    invocation_origin: String,
) -> Result<(), Box<dyn std::error::Error>> {
    let mut input = tokio::io::stdin();
    let mut output = tokio::io::stdout();
    let hello = read_native_message(&mut input).await?;
    write_native_message(&mut output, &native_hello_ack()).await?;
    let pid = browser_process_id()?;
    let hwnd = current_browser_window(pid).await?;
    relay::run(hello, invocation_origin, pid, hwnd).await
}

async fn current_browser_window(pid: u32) -> Result<u64, Box<dyn std::error::Error>> {
    let windows = dcc_cua_core::ComputerUseDriver::create()?
        .list_windows_filtered(Some(pid), true)
        .await?;
    Ok(paired_native_window(&windows, pid)?)
}

fn paired_native_window(windows: &[Value], pid: u32) -> Result<u64, io::Error> {
    let mut matches = windows.iter().filter(|row| {
        row["pid"].as_u64() == Some(u64::from(pid)) && row["is_foreground"].as_bool() == Some(true)
    });
    let hwnd = matches
        .next()
        .and_then(|row| row["window_id"].as_u64())
        .filter(|id| *id != 0);
    if matches.next().is_some() {
        return Err(io::Error::other("ambiguous foreground browser window"));
    }
    hwnd.ok_or_else(|| io::Error::other("explicit pairing requires a foreground browser window"))
}

pub(super) async fn read_native_message<R>(
    reader: &mut R,
) -> Result<Value, Box<dyn std::error::Error>>
where
    R: AsyncRead + Unpin,
{
    let mut prefix = [0_u8; 4];
    reader.read_exact(&mut prefix).await?;
    let length = u32::from_le_bytes(prefix) as usize;
    if length == 0 || length > MAX_JSON_FRAME_BYTES {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("native message length must be between 1 and {MAX_JSON_FRAME_BYTES}"),
        )
        .into());
    }
    let mut body = vec![0_u8; length];
    reader.read_exact(&mut body).await?;
    Ok(serde_json::from_slice(&body)?)
}

pub(super) async fn write_native_message<W>(
    writer: &mut W,
    value: &Value,
) -> Result<(), Box<dyn std::error::Error>>
where
    W: AsyncWrite + Unpin,
{
    let body = serde_json::to_vec(value)?;
    if body.is_empty() || body.len() > MAX_JSON_FRAME_BYTES {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "native response exceeds the bounded message size",
        )
        .into());
    }
    writer.write_all(&(body.len() as u32).to_le_bytes()).await?;
    writer.write_all(&body).await?;
    writer.flush().await?;
    Ok(())
}

fn browser_process_id() -> Result<u32, io::Error> {
    #[cfg(windows)]
    {
        use std::collections::HashMap;
        use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
        use windows_sys::Win32::System::Diagnostics::ToolHelp::{
            CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW,
            TH32CS_SNAPPROCESS,
        };

        let snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
        if snapshot == INVALID_HANDLE_VALUE {
            return Err(io::Error::last_os_error());
        }
        let current = std::process::id();
        let mut entry: PROCESSENTRY32W = unsafe { std::mem::zeroed() };
        entry.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
        let mut table: HashMap<u32, (u32, String)> = HashMap::new();
        if unsafe { Process32FirstW(snapshot, &mut entry) } != 0 {
            loop {
                let exe_len = entry
                    .szExeFile
                    .iter()
                    .position(|&ch| ch == 0)
                    .unwrap_or(entry.szExeFile.len());
                let exe =
                    String::from_utf16_lossy(&entry.szExeFile[..exe_len]).to_ascii_lowercase();
                table.insert(entry.th32ProcessID, (entry.th32ParentProcessID, exe));
                if unsafe { Process32NextW(snapshot, &mut entry) } == 0 {
                    break;
                }
            }
        }
        unsafe { CloseHandle(snapshot) };
        // On Windows, Chromium launches native messaging hosts via `cmd.exe /c`.
        // Walk up past transient console/shell wrappers (at most 4 hops) so we bind
        // to the real browser process (`chrome.exe`, `msedge.exe`, `firefox.exe`, etc.).
        let immediate_parent = table.get(&current).map(|(ppid, _)| *ppid).unwrap_or(0);
        let mut cursor = immediate_parent;
        let mut resolved = None;
        for _ in 0..4 {
            if cursor == 0 {
                break;
            }
            let Some((next_parent, exe)) = table.get(&cursor) else {
                resolved = Some(cursor);
                break;
            };
            if matches!(
                exe.as_str(),
                "cmd.exe" | "conhost.exe" | "powershell.exe" | "pwsh.exe" | "openconsole.exe"
            ) {
                cursor = *next_parent;
                continue;
            }
            resolved = Some(cursor);
            break;
        }
        let chosen = resolved.or((immediate_parent > 0).then_some(immediate_parent));
        return chosen.filter(|process_id| *process_id > 0).ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::NotFound,
                "browser parent process was not found",
            )
        });
    }
    #[cfg(unix)]
    {
        let process_id = unsafe { libc::getppid() };
        return u32::try_from(process_id)
            .ok()
            .filter(|process_id| *process_id > 0)
            .ok_or_else(|| {
                io::Error::new(
                    io::ErrorKind::NotFound,
                    "browser parent process was not found",
                )
            });
    }
    #[allow(unreachable_code)]
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "browser process discovery is unsupported on this platform",
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_dir(prefix: &str) -> std::path::PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock")
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("{prefix}-{}-{nanos}", std::process::id()));
        fs::create_dir_all(&dir).expect("create temp dir");
        dir
    }

    #[test]
    fn inspect_native_manifest_rejects_deleted_or_mismatched_executable_paths() {
        let dir = temp_dir("dcc-cua-native-host-health");
        let existing_exe = dir.join("dcc-cua-live.exe");
        let other_exe = dir.join("dcc-cua-other.exe");
        let missing_exe = dir.join("dcc-cua-deleted.exe");
        fs::write(&existing_exe, b"binary").expect("write live exe");
        fs::write(&other_exe, b"binary").expect("write other exe");

        let ext_id = "hmeciioibcmnheigjeeiojjgodaccnlm";
        let healthy = json!({
            "name": NATIVE_HOST_NAME,
            "path": existing_exe,
            "type": "stdio",
            "allowed_origins": [format!("chrome-extension://{ext_id}/")],
        });
        let status = inspect_native_manifest(
            BrowserFamily::Chrome,
            ext_id,
            Some(&healthy),
            Some(&existing_exe),
        );
        assert!(status.exact_identity);
        assert!(status.executable_exists);
        assert!(status.executable_matches_current);

        let different_live = inspect_native_manifest(
            BrowserFamily::Chrome,
            ext_id,
            Some(&healthy),
            Some(&other_exe),
        );
        assert!(different_live.exact_identity);
        assert!(different_live.executable_exists);
        assert!(!different_live.executable_matches_current);

        let stale = json!({
            "name": NATIVE_HOST_NAME,
            "path": missing_exe,
            "type": "stdio",
            "allowed_origins": [format!("chrome-extension://{ext_id}/")],
        });
        let stale_status = inspect_native_manifest(
            BrowserFamily::Chrome,
            ext_id,
            Some(&stale),
            Some(&existing_exe),
        );
        assert!(stale_status.exact_identity);
        assert!(!stale_status.executable_exists);
        assert!(!stale_status.executable_matches_current);

        let wrong_origin = json!({
            "name": NATIVE_HOST_NAME,
            "path": existing_exe,
            "type": "stdio",
            "allowed_origins": ["chrome-extension://aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa/"],
        });
        let wrong = inspect_native_manifest(
            BrowserFamily::Chrome,
            ext_id,
            Some(&wrong_origin),
            Some(&existing_exe),
        );
        assert!(!wrong.exact_identity);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn refresh_stale_manifest_repairs_dead_path_without_altering_origins() {
        let dir = temp_dir("dcc-cua-native-host-refresh");
        let live_exe = dir.join("dcc-cua-live.exe");
        let missing_exe = dir.join("stale-target.exe");
        let manifest_path = dir.join("chrome.json");
        fs::write(&live_exe, b"binary").expect("write live exe");

        let origin = "chrome-extension://hmeciioibcmnheigjeeiojjgodaccnlm/";
        let initial = json!({
            "name": NATIVE_HOST_NAME,
            "description": "DCC-CUA browser extension native messaging bridge",
            "path": missing_exe,
            "type": "stdio",
            "allowed_origins": [origin],
        });
        fs::write(&manifest_path, serde_json::to_vec_pretty(&initial).unwrap())
            .expect("write stale manifest");

        assert!(refresh_stale_manifest_file(&manifest_path, &live_exe).unwrap());
        let updated: Value =
            serde_json::from_slice(&fs::read(&manifest_path).unwrap()).expect("read manifest");
        assert_eq!(updated["allowed_origins"], json!([origin]));
        assert!(Path::new(updated["path"].as_str().unwrap()).is_file());

        // Second pass is a no-op because the manifest now points to a live file.
        assert!(!refresh_stale_manifest_file(&manifest_path, &live_exe).unwrap());

        // Unrelated host names are never touched.
        let foreign_path = dir.join("foreign.json");
        let foreign = json!({
            "name": "com.example.other",
            "path": missing_exe,
            "type": "stdio",
        });
        fs::write(&foreign_path, serde_json::to_vec_pretty(&foreign).unwrap())
            .expect("write foreign manifest");
        assert!(!refresh_stale_manifest_file(&foreign_path, &live_exe).unwrap());

        let _ = fs::remove_dir_all(&dir);
    }
}
