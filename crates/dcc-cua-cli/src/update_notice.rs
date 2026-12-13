use std::ffi::OsStr;
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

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
    CachedCheck::from_latest(now(), latest).write(&home)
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
mod tests {
    use super::*;
    use crate::update::policy::write_record_in;
    use rstest::rstest;

    #[rstest]
    #[case(Some("true"), None, None, true)]
    #[case(Some("1"), None, None, true)]
    #[case(None, Some("1"), None, true)]
    #[case(None, None, Some("1"), true)]
    #[case(Some("false"), Some("0"), Some("0"), false)]
    #[case(None, None, None, false)]
    fn update_check_env_disable_honors_dcc_mcp_and_cua_flags(
        #[case] ci: Option<&str>,
        #[case] no_update_check: Option<&str>,
        #[case] mcp_disable: Option<&str>,
        #[case] expected: bool,
    ) {
        assert_eq!(
            is_disabled_in_env_values(
                ci.map(OsStr::new),
                no_update_check.map(OsStr::new),
                mcp_disable.map(OsStr::new),
            ),
            expected
        );
    }

    #[rstest]
    fn off_policy_suppresses_proactive_and_mcp_notices() {
        let home = tempfile::tempdir().unwrap();
        let timestamp = now();
        CachedCheck::from_latest(timestamp, Some("999.0.0".into()))
            .write(home.path())
            .unwrap();
        write_record_in(home.path(), UpdatePolicy::Off, timestamp).unwrap();

        assert!(cached_notice(home.path()).is_none());
        assert!(cached_mcp_notice(home.path()).is_none());
        assert!(cached_notice_metadata(home.path()).is_none());
    }

    #[rstest]
    fn legacy_cached_check_json_yields_structured_metadata_and_policy_aware_notices() {
        let home = tempfile::tempdir().unwrap();
        let timestamp = now();
        // Legacy format with only checked_at + latest
        fs::write(
            home.path().join(CACHE_NAME),
            serde_json::json!({
                "checked_at": timestamp,
                "latest": "1.999.0"
            })
            .to_string(),
        )
        .unwrap();

        let check = CachedCheck::read(home.path()).unwrap();
        let ask_notice = check
            .notice_for("1.28.0", timestamp, UpdatePolicy::Ask)
            .unwrap();
        assert!(ask_notice.contains("policy: ask"));
        assert!(ask_notice.contains(UPDATE_COMMAND));
        assert!(ask_notice.contains(POLICY_COMMAND));

        let auto_same_major = check
            .notice_for("1.28.0", timestamp, UpdatePolicy::Auto)
            .unwrap();
        assert!(auto_same_major.contains("same-major auto-update authorized"));
        assert!(auto_same_major.contains(UPDATE_COMMAND));

        let major_check = CachedCheck::from_latest_for("1.28.0", timestamp, Some("2.0.0".into()));
        let auto_major = major_check
            .notice_for("1.28.0", timestamp, UpdatePolicy::Auto)
            .unwrap();
        assert!(auto_major.contains("policy: ask for major/prerelease upgrade"));

        let meta_ask = check.metadata_for("1.28.0", UpdatePolicy::Ask);
        assert!(meta_ask.update_available);
        assert_eq!(meta_ask.policy, UpdatePolicy::Ask);
        assert!(meta_ask.same_major);
        assert!(!meta_ask.auto_eligible);

        let meta_off = check.metadata_for("1.28.0", UpdatePolicy::Off);
        assert_eq!(meta_off.policy, UpdatePolicy::Off);
        assert!(!meta_off.auto_eligible);

        let meta = check.metadata_for("1.28.0", UpdatePolicy::Auto);
        assert_eq!(meta.current_version, "1.28.0");
        assert_eq!(meta.latest_version.as_deref(), Some("1.999.0"));
        assert!(meta.update_available);
        assert_eq!(meta.policy, UpdatePolicy::Auto);
        assert!(meta.same_major);
        assert!(meta.auto_eligible);
        assert_eq!(meta.update_command, UPDATE_COMMAND);
        assert_eq!(meta.policy_command, POLICY_COMMAND);
        assert!(meta.refreshes_skills);

        let major_meta = major_check.metadata_for("1.28.0", UpdatePolicy::Auto);
        assert!(major_meta.update_available);
        assert!(!major_meta.same_major);
        assert!(!major_meta.auto_eligible);

        let mcp_text = cached_mcp_notice(home.path()).unwrap();
        assert!(mcp_text.contains("update_metadata:"));
        assert!(mcp_text.contains("\"auto_eligible\":false"));
        assert!(mcp_text.contains("\"refreshes_skills\":true"));
        assert!(mcp_text.contains("\"policy\":\"ask\""));
    }

    #[rstest]
    fn cached_check_round_trip_writes_structured_fields() {
        let home = tempfile::tempdir().unwrap();
        let timestamp = 1_700_000_000;
        let built = CachedCheck::from_latest_for("1.28.0", timestamp, Some("1.29.0".into()));
        built.write(home.path()).unwrap();
        let parsed: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(home.path().join(CACHE_NAME)).unwrap())
                .unwrap();
        assert_eq!(parsed["current_version"], "1.28.0");
        assert_eq!(parsed["latest_version"], "1.29.0");
        assert_eq!(parsed["update_available"], true);
        assert_eq!(parsed["same_major"], true);
        assert!(parsed.get("auto_eligible").is_none());
        assert_eq!(parsed["update_command"], UPDATE_COMMAND);
        assert_eq!(parsed["policy_command"], POLICY_COMMAND);
        assert_eq!(parsed["refreshes_skills"], true);
    }
}
