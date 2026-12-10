use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::{cli_args::is_help_request, cua_config, update};

const WORKER_COMMAND: &str = "__update-notice-worker";
const CACHE_NAME: &str = "update-check.json";
const CURRENT: &str = env!("CARGO_PKG_VERSION");
const CHECK_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Deserialize, Serialize)]
struct CachedCheck {
    checked_at: u64,
    latest: Option<String>,
}

impl CachedCheck {
    fn read(home: &Path) -> Option<Self> {
        let mut bytes = Vec::new();
        File::open(home.join(CACHE_NAME))
            .ok()?
            .take(2048)
            .read_to_end(&mut bytes)
            .ok()?;
        serde_json::from_slice(&bytes).ok()
    }

    fn fresh(&self, now: u64) -> bool {
        let interval = if self.latest.is_some() { 86_400 } else { 3_600 };
        now.checked_sub(self.checked_at)
            .is_some_and(|elapsed| elapsed < interval)
    }

    fn notice(&self, now: u64) -> Option<String> {
        let latest = self.latest.as_deref()?;
        (self.fresh(now) && self_update::version::bump_is_greater(CURRENT, latest).ok()?).then(
            || {
                format!(
                    "dcc-cua update available: v{CURRENT} -> v{latest}\n\
                     Run 'dcc-cua update --apply' to refresh the runtime and installed dcc-cua Skills."
                )
            },
        )
    }

    fn write(&self, home: &Path) -> Option<()> {
        let staging = self_update::TempDir::new_in(home).ok()?;
        let path = staging.path().join(CACHE_NAME);
        fs::write(&path, serde_json::to_vec(self).ok()?).ok()?;
        fs::rename(path, home.join(CACHE_NAME)).ok()
    }
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

fn enabled_home() -> Option<PathBuf> {
    if std::env::var_os("CI").is_some_and(|value| value == "true" || value == "1")
        || std::env::var_os("DCC_CUA_NO_UPDATE_CHECK").is_some_and(|value| value == "1")
    {
        return None;
    }
    cua_config::default_home_dir()
}

struct Notice(PathBuf);

impl Notice {
    fn report(&self) {
        if let Some(message) = cached_notice(&self.0) {
            let _ = writeln!(std::io::stderr().lock(), "{message}");
        }
    }
}

fn for_command(arguments: &[String]) -> Option<Notice> {
    let (command, flags) = arguments.split_first()?;
    if command.starts_with(['-', '_'])
        || matches!(
            command.as_str(),
            "version"
                | "update"
                | "doctor"
                | "manifest"
                | "ping"
                | "host"
                | "host-jsonl"
                | "task-jsonl"
                | "mcp-server"
                | "host-service"
        )
        || is_help_request(command, flags)
        || crate::browser_extension::invocation_origin(arguments).is_some()
        || (command == "profile-state" && flags.iter().any(|flag| flag == "--watch"))
    {
        return None;
    }
    schedule().map(Notice)
}

pub(crate) fn handle_worker(arguments: &[String]) -> bool {
    if arguments == [WORKER_COMMAND] {
        let _ = refresh_cache();
        true
    } else {
        false
    }
}

pub(crate) fn run_with_notice<E>(
    arguments: Vec<String>,
    start: impl FnOnce(Vec<String>) -> Result<(), E>,
) -> Result<(), E> {
    let notice = for_command(&arguments);
    start(arguments)?;
    if let Some(notice) = notice {
        notice.report();
    }
    Ok(())
}

pub(crate) fn mcp_notice() -> Option<String> {
    cached_notice(&schedule()?)
}

fn cached_notice(home: &Path) -> Option<String> {
    CachedCheck::read(home)?.notice(now())
}

fn schedule() -> Option<PathBuf> {
    let home = enabled_home()?;
    if !CachedCheck::read(&home).is_some_and(|check| check.fresh(now())) {
        let mut worker = Command::new(std::env::current_exe().ok()?);
        worker
            .arg(WORKER_COMMAND)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;
            worker.creation_flags(CREATE_NO_WINDOW);
        }
        if let Ok(mut child) = worker.spawn() {
            // Reap the worker in long-lived MCP processes. One-shot CLI calls
            // can exit immediately because the worker owns no inherited stdio.
            let _ = std::thread::Builder::new().spawn(move || child.wait());
        }
    }
    Some(home)
}

fn refresh_cache() -> Option<()> {
    let home = enabled_home()?;
    fs::create_dir_all(&home).ok()?;
    let lock = File::options()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(home.join("update-check.lock"))
        .ok()?;
    lock.try_lock().ok()?;
    if CachedCheck::read(&home).is_some_and(|check| check.fresh(now())) {
        return Some(());
    }

    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .ok()?;
    let latest = runtime.block_on(async {
        tokio::time::timeout(CHECK_TIMEOUT, published_bundle_version())
            .await
            .ok()
            .flatten()
    });
    CachedCheck {
        checked_at: now(),
        latest,
    }
    .write(&home)
}

async fn published_bundle_version() -> Option<String> {
    let location = update::latest_release_location(CHECK_TIMEOUT).await.ok()?;
    let version = update::version_from_release_location(&location)?;
    if !self_update::version::bump_is_greater(CURRENT, &version).ok()? {
        return Some(version);
    }

    let release = update::fallback_release(&version, self_update::get_target());
    let [archive, checksum] = release.assets.as_slice() else {
        return None;
    };
    let client = reqwest::Client::builder()
        .timeout(CHECK_TIMEOUT)
        .build()
        .ok()?;
    let (archive, checksum) = tokio::join!(
        client.head(&archive.download_url).send(),
        client.head(&checksum.download_url).send()
    );
    (archive.ok()?.status().is_success() && checksum.ok()?.status().is_success()).then_some(version)
}
