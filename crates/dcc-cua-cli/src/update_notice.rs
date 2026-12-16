use std::ffi::OsStr;
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::update::automatic::Outcome;
use crate::update::policy::{
    POLICY_COMMAND, UPDATE_COMMAND, UpdatePolicy, effective_policy_in, version_status,
};
use crate::{cli_args::is_help_request, cua_config, update};

const WORKER_COMMAND: &str = "__update-notice-worker";
const CACHE_NAME: &str = "update-check.json";
const CURRENT: &str = env!("CARGO_PKG_VERSION");
const CHECK_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
pub(crate) struct UpdateMetadata {
    pub(crate) current_version: String,
    pub(crate) latest_version: Option<String>,
    pub(crate) update_available: bool,
    pub(crate) policy: UpdatePolicy,
    pub(crate) same_major: bool,
    pub(crate) auto_eligible: bool,
    pub(crate) update_command: String,
    pub(crate) policy_command: String,
    pub(crate) refreshes_skills: bool,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
struct CachedCheck {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    automatic: Option<Outcome>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    checked_policy: Option<UpdatePolicy>,
    checked_at: u64,
    latest: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    current_version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    latest_version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    update_available: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    same_major: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    update_command: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    policy_command: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    refreshes_skills: Option<bool>,
}

fn resolve_version_status(
    policy: UpdatePolicy,
    current: &str,
    latest: Option<&str>,
) -> (bool, bool, bool) {
    match latest {
        Some(version) => version_status(policy, current, version).unwrap_or_else(|| {
            let available =
                self_update::version::bump_is_greater(current, version).unwrap_or(false);
            (available, false, false)
        }),
        None => (false, false, false),
    }
}

impl CachedCheck {
    fn from_latest(checked_at: u64, latest: Option<String>) -> Self {
        Self::from_latest_for(CURRENT, checked_at, latest)
    }

    fn from_latest_for(current: &str, checked_at: u64, latest: Option<String>) -> Self {
        let (update_available, same_major, _) =
            resolve_version_status(UpdatePolicy::Ask, current, latest.as_deref());
        Self {
            checked_at,
            automatic: None,
            checked_policy: None,
            latest_version: latest.clone(),
            latest,
            current_version: Some(current.to_owned()),
            update_available: Some(update_available),
            same_major: Some(same_major),
            update_command: Some(UPDATE_COMMAND.to_owned()),
            policy_command: Some(POLICY_COMMAND.to_owned()),
            refreshes_skills: Some(true),
        }
    }

    fn read(home: &Path) -> Option<Self> {
        let mut bytes = Vec::new();
        File::open(home.join(CACHE_NAME))
            .ok()?
            .take(4096)
            .read_to_end(&mut bytes)
            .ok()?;
        serde_json::from_slice(&bytes).ok()
    }

    fn fresh(&self, now: u64) -> bool {
        let interval = if self.latest.is_some() { 86_400 } else { 3_600 };
        now.checked_sub(self.checked_at)
            .is_some_and(|elapsed| elapsed < interval)
    }

    fn due(&self, now: u64, current: &str, policy: UpdatePolicy) -> bool {
        if policy == UpdatePolicy::Off {
            return false;
        }
        if !self.fresh(now) {
            return true;
        }
        if policy != UpdatePolicy::Auto {
            return false;
        }
        if self.checked_policy != Some(policy) || self.current_version.as_deref() != Some(current) {
            return true;
        }
        let interval = match self.automatic {
            Some(Outcome::Deferred) => 60,
            Some(Outcome::Failed) => 900,
            _ => 3600,
        };
        now.saturating_sub(self.checked_at) >= interval
    }

    fn metadata_for(&self, current: &str, policy: UpdatePolicy) -> UpdateMetadata {
        let (update_available, same_major, auto_eligible) =
            resolve_version_status(policy, current, self.latest.as_deref());
        UpdateMetadata {
            current_version: current.to_owned(),
            latest_version: self.latest.clone(),
            update_available,
            policy,
            same_major,
            auto_eligible,
            update_command: UPDATE_COMMAND.to_owned(),
            policy_command: POLICY_COMMAND.to_owned(),
            refreshes_skills: true,
        }
    }

    fn notice_for(&self, current: &str, now: u64, policy: UpdatePolicy) -> Option<String> {
        if policy == UpdatePolicy::Off || !self.fresh(now) {
            return None;
        }
        let latest = self.latest.as_deref()?;
        let (update_available, _, auto_eligible) =
            resolve_version_status(policy, current, Some(latest));
        if !update_available {
            return None;
        }
        if auto_eligible
            && self.current_version.as_deref() == Some(current)
            && matches!(
                self.automatic,
                Some(Outcome::Installed | Outcome::InstalledWithWarnings)
            )
        {
            return Some(format!(
                "dcc-cua v{latest} installed. Reconnect this v{current} session to use the new runtime. Check 'dcc-cua update check' for maintenance status."
            ));
        }
        let message = match (policy, auto_eligible) {
            (UpdatePolicy::Off, _) => return None,
            (UpdatePolicy::Auto, true) => format!(
                "dcc-cua update available: v{current} -> v{latest} (policy: auto, same-major auto-update authorized)\n\
                 Run '{UPDATE_COMMAND}' to update the runtime and installed dcc-cua Skills, then reload the agent session."
            ),
            (UpdatePolicy::Auto, false) => format!(
                "dcc-cua update available: v{current} -> v{latest} (policy: ask for major/prerelease upgrade; configured policy: auto)\n\
                 Ask the user before running '{UPDATE_COMMAND}' to update the runtime and installed dcc-cua Skills."
            ),
            (UpdatePolicy::Ask, _) => format!(
                "dcc-cua update available: v{current} -> v{latest} (policy: ask)\n\
                 Run '{UPDATE_COMMAND}' to refresh the runtime and installed dcc-cua Skills (or opt into same-major auto-updates with '{POLICY_COMMAND}')."
            ),
        };
        Some(message)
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

fn is_disabled_in_env_values(
    ci: Option<&OsStr>,
    no_update_check: Option<&OsStr>,
    mcp_disable: Option<&OsStr>,
) -> bool {
    ci.is_some_and(|value| value == "true" || value == "1")
        || no_update_check.is_some_and(|value| value == "1")
        || mcp_disable.is_some_and(|value| value == "1")
}

fn is_disabled_in_env() -> bool {
    is_disabled_in_env_values(
        std::env::var_os("CI").as_deref(),
        std::env::var_os("DCC_CUA_NO_UPDATE_CHECK").as_deref(),
        std::env::var_os("DCC_MCP_DISABLE_UPDATE_CHECK").as_deref(),
    )
}

fn enabled_home_from(home: Option<PathBuf>) -> Option<PathBuf> {
    if is_disabled_in_env() {
        return None;
    }
    let home = home?;
    if effective_policy_in(&home) == UpdatePolicy::Off {
        return None;
    }
    Some(home)
}

fn enabled_home() -> Option<PathBuf> {
    enabled_home_from(cua_config::default_home_dir())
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
    enabled_home().map(Notice)
}

pub(crate) fn handle_worker(arguments: &[String]) -> bool {
    if arguments == [WORKER_COMMAND] {
        let _ = refresh_cache();
        true
    } else {
        false
    }
}

pub(crate) fn run_with_notice<E: From<String>>(
    arguments: Vec<String>,
    start: impl FnOnce(Vec<String>) -> Result<(), E>,
) -> Result<(), E> {
    let protocol_host = matches!(
        arguments.first().map(String::as_str),
        Some("host" | "host-jsonl" | "task-jsonl" | "host-service")
    );
    let notice = for_command(&arguments);
    let lease = if protocol_host || notice.is_some() {
        update::automatic::activity()?
    } else {
        None
    };
    start(arguments)?;
    drop(lease);
    if protocol_host || notice.is_some() {
        after_task();
    }
    if let Some(notice) = notice {
        notice.report();
    }
    Ok(())
}

pub(crate) fn mcp_notice() -> Option<String> {
    cached_mcp_notice(&schedule()?)
}

#[allow(dead_code)]
pub(crate) fn mcp_notice_metadata() -> Option<UpdateMetadata> {
    cached_notice_metadata(&schedule()?)
}

fn cached_notice(home: &Path) -> Option<String> {
    let policy = effective_policy_in(home);
    CachedCheck::read(home)?.notice_for(CURRENT, now(), policy)
}

fn cached_notice_metadata(home: &Path) -> Option<UpdateMetadata> {
    let policy = effective_policy_in(home);
    if policy == UpdatePolicy::Off {
        return None;
    }
    let check = CachedCheck::read(home)?;
    if !check.fresh(now()) {
        return None;
    }
    let metadata = check.metadata_for(CURRENT, policy);
    metadata.update_available.then_some(metadata)
}

fn cached_mcp_notice(home: &Path) -> Option<String> {
    let policy = effective_policy_in(home);
    let check = CachedCheck::read(home)?;
    let timestamp = now();
    let notice = check.notice_for(CURRENT, timestamp, policy)?;
    let metadata = check.metadata_for(CURRENT, policy);
    let metadata_json = serde_json::to_string(&metadata).ok()?;
    Some(format!("{notice}\nupdate_metadata: {metadata_json}"))
}

pub(crate) fn maintenance_status() -> serde_json::Value {
    let last = cua_config::default_home_dir().and_then(|home| CachedCheck::read(&home));
    let managed = update::automatic::managed_executable().is_some();
    serde_json::json!({
        "managed_installation": managed,
        "enabled": managed && !is_disabled_in_env() && update::policy::effective_policy() == UpdatePolicy::Auto,
        "environment_disabled": is_disabled_in_env(),
        "last_checked_at": last.as_ref().map(|check| check.checked_at),
        "last_checked_version": last.as_ref().and_then(|check| check.latest.as_ref()),
        "last_outcome": last.as_ref().and_then(|check| check.automatic),
    })
}

/// Piggyback on task boundaries, including long-lived MCP connections.
/// No timer, network access or installation work runs on the request path.
pub(crate) fn after_task() {
    let _ = schedule();
}

fn due(home: &Path) -> bool {
    let policy = effective_policy_in(home);
    if policy == UpdatePolicy::Off
        || (policy == UpdatePolicy::Auto && update::automatic::managed_executable().is_none())
    {
        return false;
    }
    CachedCheck::read(home).is_none_or(|check| {
        check.due(now(), CURRENT, policy)
            || (policy == UpdatePolicy::Auto
                && check.automatic == Some(Outcome::Deferred)
                && update::automatic::managed_executable()
                    .as_deref()
                    .and_then(Path::parent)
                    .is_some_and(|root| update::lock_installation(root).is_ok()))
    })
}

fn schedule() -> Option<PathBuf> {
    let home = enabled_home()?;
    if due(&home) {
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
    if !due(&home) {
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
    drop(runtime);
    let policy = effective_policy_in(&home);
    if policy == UpdatePolicy::Off {
        return None;
    }
    // Never use a cached value as the source of an installation.
    let automatic = latest
        .as_deref()
        .and_then(|version| update::automatic::apply(&home, version));
    let mut check = CachedCheck::from_latest(now(), latest);
    check.automatic = automatic;
    check.checked_policy = Some(policy);
    check.write(&home)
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

#[cfg(test)]
mod tests;
