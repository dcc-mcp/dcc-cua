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

pub(crate) fn sync_existing_managed_extensions(installed_exe: &Path) -> Vec<String> {
    let mut notes = refresh_stale_native_host_manifests(installed_exe);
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

pub(crate) fn execute_management(flags: &[String]) -> crate::update::UpdateResult<()> {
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

fn write_manifest_atomically(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let file_name = path
        .file_name()
        .ok_or_else(|| io::Error::other("native messaging manifest path requires a file name"))?
        .to_string_lossy();
    let temporary = path.with_file_name(format!(
        ".{file_name}.dcc-cua-{}-{}.tmp",
        std::process::id(),
        uuid::Uuid::new_v4().simple()
    ));
    if let Err(error) = std::fs::write(&temporary, bytes) {
        let _ = std::fs::remove_file(&temporary);
        return Err(error);
    }
    crate::replace_file(&temporary, path).inspect_err(|_| {
        let _ = std::fs::remove_file(&temporary);
    })
}

fn install_native_host(
    browser: BrowserFamily,
    extension_id: &str,
) -> crate::update::UpdateResult<String> {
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
    write_manifest_atomically(&manifest_path, &serde_json::to_vec_pretty(&manifest)?)?;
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
        .filter(|path| !path.trim().is_empty())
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
        .filter(|path| !path.trim().is_empty());
    if existing_path.is_some_and(|path| Path::new(path).is_file()) {
        return Ok(false);
    }
    if !current_exe.is_file() {
        return Err(format!(
            "cannot refresh native host manifest: executable does not exist at {}",
            current_exe.display()
        )
        .into());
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
    write_manifest_atomically(manifest_path, &serde_json::to_vec_pretty(&manifest)?)?;
    Ok(true)
}

fn refresh_stale_native_host_manifests(installed_exe: &Path) -> Vec<String> {
    let mut notes = Vec::new();
    for browser in [
        BrowserFamily::Chrome,
        BrowserFamily::Edge,
        BrowserFamily::Firefox,
    ] {
        let Ok(manifest_path) = native_manifest_path(browser) else {
            continue;
        };
        match refresh_stale_manifest_file(&manifest_path, installed_exe) {
            Ok(true) => notes.push(format!(
                "browser-extension ({}) refreshed stale native host path in {}",
                browser.name(),
                manifest_path.display()
            )),
            Ok(false) => {}
            Err(error) => notes.push(format!(
                "browser-extension ({}) failed to refresh stale native host path in {}: {error}",
                browser.name(),
                manifest_path.display()
            )),
        }
    }
    notes
}

fn native_host_status(
    browser: BrowserFamily,
    extension_id: &str,
) -> crate::update::UpdateResult<Value> {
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
) -> crate::update::UpdateResult<()> {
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

pub(super) fn validate_native_hello_caller(
    hello: &Value,
    invocation_origin: &str,
) -> Result<(), io::Error> {
    if hello["schema"].as_str() != Some("dcc-cua.browser-extension.v1")
        || hello["type"].as_str() != Some("hello")
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "native messaging caller did not send a protocol v1 hello",
        ));
    }
    let ext_id = hello["extension"]["id"]
        .as_str()
        .filter(|id| !id.is_empty() && id.len() <= 128)
        .ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                "native messaging hello omitted a valid extension id",
            )
        })?;
    let origin_matches = invocation_origin == ext_id
        || invocation_origin == format!("chrome-extension://{ext_id}/")
        || invocation_origin == format!("moz-extension://{ext_id}/");
    if !origin_matches {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "native messaging invocation origin does not match hello extension id",
        ));
    }
    Ok(())
}

pub(crate) async fn run_native_host(
    invocation_origin: String,
) -> Result<(), Box<dyn std::error::Error>> {
    let mut input = tokio::io::stdin();
    let mut output = tokio::io::stdout();
    let hello = read_native_message(&mut input).await?;
    validate_native_hello_caller(&hello, &invocation_origin)?;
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

#[cfg(any(windows, test))]
pub(super) fn resolve_browser_parent_pid(
    current: u32,
    table: &std::collections::HashMap<u32, (u32, String)>,
) -> Option<u32> {
    // On Windows, Chromium launches native messaging hosts via `cmd.exe /c`.
    // Walk up past transient console/shell wrappers (at most 4 hops, cycle-safe)
    // so we bind to the real browser process (`chrome.exe`, `msedge.exe`, etc.).
    let immediate_parent = table.get(&current).map(|(ppid, _)| *ppid).unwrap_or(0);
    let mut cursor = immediate_parent;
    let mut visited = std::collections::HashSet::new();
    visited.insert(current);
    let mut resolved = None;
    for _ in 0..4 {
        if cursor == 0 || !visited.insert(cursor) {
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
    resolved
        .or((immediate_parent > 0 && immediate_parent != current).then_some(immediate_parent))
        .filter(|process_id| *process_id > 0)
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
        return resolve_browser_parent_pid(current, &table).ok_or_else(|| {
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
mod tests;
