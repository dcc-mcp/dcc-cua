use std::env;
use std::error::Error;
use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use sha2::{Digest, Sha256};

use crate::cli_args::has_flag;

pub(crate) mod automatic;
mod backup;
mod diagnostics;
pub(crate) mod discovery;
pub(crate) use diagnostics::UpdateFailure;
use diagnostics::{Request, transport_failure};
pub(crate) mod policy;
mod receipt;
mod skill_sync;
mod sku;

/// Only the fields used for release selection and source validation cross
/// the boundary between the GitHub client and the installer.
#[derive(Clone, Debug, Default)]
pub(crate) struct Release {
    pub(crate) name: String,
    pub(crate) version: String,
    pub(crate) assets: Vec<ReleaseAsset>,
}

#[derive(Clone, Debug)]
pub(crate) struct ReleaseAsset {
    pub(crate) name: String,
    pub(crate) download_url: String,
}

const OWNER: &str = "dcc-mcp";
const REPOSITORY: &str = "dcc-cua";
const BINARY: &str = "dcc-cua";
const MAX_ARCHIVE_BYTES: u64 = 256 * 1024 * 1024;
const MAX_BINARY_BYTES: u64 = 128 * 1024 * 1024;
const RELEASE_DISCOVERY_TIMEOUT: Duration = Duration::from_secs(10);

pub(crate) type UpdateResult<T> = Result<T, Box<dyn Error + Send + Sync>>;

/// Transfer the concrete error through the worker boundary so the CLI can
/// project UpdateFailure without exposing transport or credential details.
pub(crate) async fn run_worker(
    operation: impl FnOnce() -> UpdateResult<()> + Send + 'static,
) -> Result<(), Box<dyn Error>> {
    tokio::task::spawn_blocking(operation)
        .await
        .map_err(|_| std::io::Error::other("update worker failed"))?
        .map_err(|error| -> Box<dyn Error> { error })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum UpdateMode {
    Prompt,
    Check,
    Apply,
    Policy,
}

pub fn run(flags: &[String]) -> UpdateResult<()> {
    let mode = update_mode(flags)?;
    if mode == UpdateMode::Policy {
        return policy::run(&flags[1..]);
    }
    let current = env!("CARGO_PKG_VERSION");
    let target = self_update::get_target();
    let releases = fetch_releases()?;
    let (release, asset, checksum) = latest_release_assets(&releases, target)
        .ok_or_else(|| format!("no complete {target} release bundle found"))?;

    if mode == UpdateMode::Check {
        let configured_policy = policy::effective_policy();
        let mut report =
            check_output_json(current, &release.version, &asset.name, configured_policy);
        report["automatic_maintenance"] = crate::update_notice::maintenance_status();
        stdoutln!("{}", report);
        return Ok(());
    }
    if !should_install_release(current, &release.version)? {
        stdoutln!("dcc-cua is already up to date at v{current}");
        let report = apply_report_json(false, current, current, 0, 0, None, &[]);
        stdoutln!("update_report: {}", serde_json::to_string(&report)?);
        return Ok(());
    }

    if mode == UpdateMode::Prompt {
        confirm_update(current, &release.version)?;
    }
    let versions = backup::ReleaseVersions {
        running: current,
        target: &release.version,
    };
    let installed_exe = std::env::current_exe()?;
    let skills = install_release(&installed_exe, &asset, &checksum, versions, None)?;
    let skill_version = skills.version().map(str::to_owned);
    let skills_refreshed = skills.refreshed();
    let skills_unchanged = skills.unchanged();
    stdoutln!(
        "dcc-cua v{} installed. Reconnect MCP clients and reload the agent session to load the updated runtime and Skills.",
        release.version
    );
    let extension_notes =
        crate::browser_extension::sync_existing_managed_extensions(&installed_exe);
    for note in &extension_notes {
        stdoutln!("{note}");
    }
    skills.report()?;
    let report = apply_report_json(
        true,
        current,
        &release.version,
        skills_refreshed,
        skills_unchanged,
        skill_version.as_deref(),
        &extension_notes,
    );
    stdoutln!("update_report: {}", serde_json::to_string(&report)?);
    Ok(())
}

pub(crate) fn check_output_json(
    current: &str,
    latest: &str,
    asset_name: &str,
    configured_policy: policy::UpdatePolicy,
) -> serde_json::Value {
    let (update_available, same_major, auto_eligible) =
        policy::version_status(configured_policy, current, latest).unwrap_or_else(|| {
            let available = self_update::version::bump_is_greater(current, latest).unwrap_or(false);
            (available, false, false)
        });
    serde_json::json!({
        "current": current,
        "latest": latest,
        "asset": asset_name,
        "current_version": current,
        "latest_version": latest,
        "update_available": update_available,
        "policy": configured_policy.as_str(),
        "same_major": same_major,
        "auto_eligible": auto_eligible,
        "update_command": policy::UPDATE_COMMAND,
        "policy_command": policy::POLICY_COMMAND,
        "refreshes_skills": true,
    })
}

pub(crate) fn apply_report_json(
    updated: bool,
    previous_version: &str,
    installed_version: &str,
    skills_refreshed: usize,
    skills_unchanged: usize,
    skill_version: Option<&str>,
    extension_notes: &[String],
) -> serde_json::Value {
    serde_json::json!({
        "ok": true,
        "updated": updated,
        "previous_version": previous_version,
        "installed_version": installed_version,
        "skills_refreshed": skills_refreshed,
        "skills_unchanged": skills_unchanged,
        "skill_version": skill_version,
        "reload_required": skills_refreshed > 0,
        "reconnect_required": updated,
        "extension_notes": extension_notes,
    })
}

pub(crate) fn update_mode(flags: &[String]) -> UpdateResult<UpdateMode> {
    let has_check = has_flag(flags, "--check");
    let has_apply = has_flag(flags, "--apply");
    if has_check && has_apply {
        return Err("--check and --apply cannot be combined".into());
    }
    if let Some(sub @ ("check" | "apply" | "policy")) = flags.first().map(String::as_str) {
        if has_check || has_apply {
            return Err(format!("{sub} cannot be combined with --check or --apply").into());
        }
        if sub == "policy" {
            return Ok(UpdateMode::Policy);
        }
        if has_flag(&flags[1..], "--yes") {
            return Err("--yes is only supported with `dcc-cua update policy set ...`".into());
        }
        if let Some(extra) = flags.get(1) {
            return Err(format!("unexpected argument '{extra}' for `dcc-cua update {sub}`").into());
        }
        return Ok(if sub == "check" {
            UpdateMode::Check
        } else {
            UpdateMode::Apply
        });
    }
    if has_flag(flags, "--yes") {
        return Err("--yes is only supported with `dcc-cua update policy set ...`".into());
    }
    if let Some(positional) = flags.iter().find(|argument| !argument.starts_with('-')) {
        return Err(format!(
            "unexpected argument '{positional}'; use `dcc-cua update [check|apply|--check|--apply]` or `dcc-cua update policy [show|set ...]`"
        )
        .into());
    }
    match (has_check, has_apply) {
        (true, false) => Ok(UpdateMode::Check),
        (false, true) => Ok(UpdateMode::Apply),
        (false, false) => Ok(UpdateMode::Prompt),
        (true, true) => unreachable!("checked above"),
    }
}

/// Stop at the newest complete platform bundle. Loading every historical
/// release lets slow pagination delay even an up-to-date installation.
fn fetch_releases() -> UpdateResult<Vec<Release>> {
    let handle = tokio::runtime::Handle::try_current()?;
    let api_result = handle.block_on(discovery::fetch(self_update::get_target()));
    releases_or_fallback(api_result, latest_release_fallback)
}

fn releases_or_fallback(
    api_result: Result<Vec<Release>, UpdateFailure>,
    fallback: impl FnOnce() -> UpdateResult<Release>,
) -> UpdateResult<Vec<Release>> {
    match api_result {
        Ok(releases) => Ok(releases),
        Err(api_error) => match fallback() {
            Ok(release) => Ok(vec![release]),
            Err(fallback_error) => {
                let failure = fallback_error
                    .downcast::<UpdateFailure>()
                    .map(|failure| *failure)
                    .unwrap_or_else(|_| UpdateFailure::invalid_response(Request::LatestRelease));
                Err(failure.with_api_failure(api_error).into())
            }
        },
    }
}

pub(crate) fn github_token() -> Option<String> {
    env::var("GITHUB_TOKEN")
        .or_else(|_| env::var("GH_TOKEN"))
        .ok()
        .filter(|token| !token.is_empty())
}

/// Discover the newest release through the public web redirect instead of the
/// rate-limited REST API.
fn latest_release_fallback() -> UpdateResult<Release> {
    let handle = tokio::runtime::Handle::try_current()
        .map_err(|_| "release discovery requires a running tokio runtime")?;
    handle.block_on(async {
        tokio::time::timeout(RELEASE_DISCOVERY_TIMEOUT, async {
            let location = latest_release_location(RELEASE_DISCOVERY_TIMEOUT).await?;
            let version = version_from_release_location(&location)
                .ok_or_else(|| UpdateFailure::invalid_response(Request::LatestRelease))?;
            fallback_release(
                &version,
                self_update::get_target(),
                RELEASE_DISCOVERY_TIMEOUT,
            )
            .await
        })
        .await
        .map_err(|_| UpdateFailure::new(Request::LatestRelease, None))?
    })
}

/// Request `releases/latest` without following redirects and return its
/// `Location` header, e.g.
/// `https://github.com/dcc-mcp/dcc-cua/releases/tag/v1.3.0`.
pub(crate) async fn latest_release_location(timeout: Duration) -> UpdateResult<String> {
    let client = reqwest::Client::builder()
        .timeout(timeout)
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|_| UpdateFailure::new(Request::LatestRelease, None))?;
    let latest_url = format!("https://github.com/{OWNER}/{REPOSITORY}/releases/latest");
    let response = client
        .get(latest_url)
        .send()
        .await
        .map_err(|_| UpdateFailure::new(Request::LatestRelease, None))?;
    if !matches!(
        response.status(),
        reqwest::StatusCode::MOVED_PERMANENTLY
            | reqwest::StatusCode::FOUND
            | reqwest::StatusCode::SEE_OTHER
            | reqwest::StatusCode::TEMPORARY_REDIRECT
            | reqwest::StatusCode::PERMANENT_REDIRECT
    ) {
        return Err(
            UpdateFailure::new(Request::LatestRelease, Some(response.status().as_u16())).into(),
        );
    }
    response
        .headers()
        .get(reqwest::header::LOCATION)
        .and_then(|value| value.to_str().ok())
        .map(str::to_owned)
        .ok_or_else(|| UpdateFailure::invalid_response(Request::LatestRelease).into())
}

/// Verify both official assets before advertising a public-page fallback.
pub(crate) async fn fallback_release(
    version: &str,
    target: &str,
    timeout: Duration,
) -> UpdateResult<Release> {
    let client = reqwest::Client::builder()
        .timeout(timeout)
        .build()
        .map_err(|_| UpdateFailure::new(Request::LatestRelease, None))?;
    fallback_release_with(version, target, |asset| {
        let request = client.head(&asset.download_url);
        async move {
            request
                .send()
                .await
                .map(|response| response.status().as_u16())
                .map_err(|_| ())
        }
    })
    .await
}

async fn fallback_release_with<F, Fut>(
    version: &str,
    target: &str,
    mut probe: F,
) -> UpdateResult<Release>
where
    F: FnMut(&ReleaseAsset) -> Fut,
    Fut: std::future::Future<Output = Result<u16, ()>>,
{
    let release = release_candidate(version, target);
    for (asset, request) in release
        .assets
        .iter()
        .zip([Request::Archive, Request::Checksum])
    {
        let status = probe(asset).await.ok();
        if !status.is_some_and(|status| (200..300).contains(&status)) {
            return Err(UpdateFailure::new(request, status)
                .for_asset(version, &asset.name)
                .into());
        }
    }
    Ok(release)
}

/// Build a download candidate, not evidence that a release is installable.
/// Asset names follow the deterministic release layout and the URLs are the
/// exact official `releases/download` locations the updater requires.
pub(crate) fn release_candidate(version: &str, target: &str) -> Release {
    let archive = release_archive_name(version, target);
    let checksum = format!("{archive}.sha256");
    Release {
        name: format!("v{version}"),
        version: version.to_owned(),
        assets: vec![
            ReleaseAsset {
                name: archive.clone(),
                download_url: official_asset_url(version, &archive),
            },
            ReleaseAsset {
                name: checksum.clone(),
                download_url: official_asset_url(version, &checksum),
            },
        ],
    }
}

/// Extract the release version from the exact official `releases/latest`
/// redirect target, rejecting anything that is not
/// `https://github.com/{OWNER}/{REPOSITORY}/releases/tag/v{VERSION}`.
pub(crate) fn version_from_release_location(location: &str) -> Option<String> {
    let (scheme, rest) = location.split_once("://")?;
    if !scheme.eq_ignore_ascii_case("https") {
        return None;
    }
    let (host, path) = rest.split_once('/')?;
    if !host.eq_ignore_ascii_case("github.com") {
        return None;
    }
    let expected = format!("{OWNER}/{REPOSITORY}/releases/tag/v");
    let version = path.strip_prefix(&expected)?;
    is_stable_release_version(version).then_some(version.to_owned())
}

fn is_stable_release_version(version: &str) -> bool {
    is_plausible_version(version)
        && policy::parse_version(version).is_some_and(|parsed| parsed.pre.is_empty())
}

fn is_plausible_version(version: &str) -> bool {
    !version.is_empty()
        && !version.starts_with('.')
        && !version.ends_with('.')
        && version.chars().any(|character| character.is_ascii_digit())
        && version.chars().all(|character| {
            character.is_ascii_digit()
                || character.is_ascii_alphabetic()
                || matches!(character, '.' | '-' | '+')
        })
}

pub(crate) fn release_archive_name(version: &str, target: &str) -> String {
    let extension = if target.contains("windows") {
        "zip"
    } else {
        "tar.gz"
    };
    format!("{BINARY}-{version}-{target}.{extension}")
}

pub(crate) fn latest_release_assets<'a>(
    releases: &'a [Release],
    target: &str,
) -> Option<(&'a Release, ReleaseAsset, ReleaseAsset)> {
    releases.iter().find_map(|release| {
        if !is_stable_release_version(&release.version) {
            return None;
        }
        let expected = release_archive_name(&release.version, target);
        release.assets.iter().find(|asset| {
            asset.name == expected && is_official_asset_reference(asset, &release.version)
        })?;
        let archive = ReleaseAsset {
            name: expected.clone(),
            download_url: official_asset_url(&release.version, &expected),
        };
        let checksum_name = format!("{expected}.sha256");
        release.assets.iter().find(|asset| {
            asset.name == checksum_name && is_official_asset_reference(asset, &release.version)
        })?;
        let checksum = ReleaseAsset {
            name: checksum_name.clone(),
            download_url: official_asset_url(&release.version, &checksum_name),
        };
        Some((release, archive, checksum))
    })
}

fn is_official_asset_reference(asset: &ReleaseAsset, version: &str) -> bool {
    if asset.download_url == official_asset_url(version, &asset.name) {
        return true;
    }
    let prefix = format!("https://api.github.com/repos/{OWNER}/{REPOSITORY}/releases/assets/");
    asset
        .download_url
        .strip_prefix(&prefix)
        .is_some_and(|asset_id| {
            !asset_id.is_empty() && asset_id.chars().all(|character| character.is_ascii_digit())
        })
}

fn official_asset_url(version: &str, name: &str) -> String {
    format!("https://github.com/{OWNER}/{REPOSITORY}/releases/download/v{version}/{name}")
}

fn install_release(
    executable: &Path,
    asset: &ReleaseAsset,
    checksum_asset: &ReleaseAsset,
    versions: backup::ReleaseVersions<'_>,
    authorization: Option<&automatic::Authorization<'_>>,
) -> UpdateResult<skill_sync::Report> {
    let install_root = executable
        .parent()
        .ok_or("current executable has no installation directory")?;
    let current_name = update_entry_name(executable)?;
    let transaction = tempfile::TempDir::new_in(install_root)?;
    let checksum_path = transaction.path().join(&checksum_asset.name);
    let mut checksum_file = File::create(&checksum_path)?;
    download_asset(
        checksum_asset,
        &mut checksum_file,
        4096,
        versions.target,
        Request::Checksum,
    )?;
    checksum_file.sync_all()?;
    let archive_path = transaction.path().join(&asset.name);
    let mut archive = File::create(&archive_path)?;
    download_asset(
        asset,
        &mut archive,
        MAX_ARCHIVE_BYTES,
        versions.target,
        Request::Archive,
    )?;
    archive.sync_all()?;
    if archive.metadata()?.len() > MAX_ARCHIVE_BYTES {
        return Err("release archive exceeds the 256 MiB update limit".into());
    }
    verify_sha256(
        &archive_path,
        &fs::read_to_string(&checksum_path)?,
        &asset.name,
    )?;

    let extracted = transaction.path().join("extracted");
    fs::create_dir(&extracted)?;
    let managed = sku::existing_file(&install_root.join(receipt::NAME))?;
    let skills = sku::stage(&archive_path, &extracted, &current_name, managed)?;
    install_runtime(
        executable,
        &extracted,
        |replacement| self_replace::self_replace(replacement),
        replace_companion_binary,
        Some(versions),
        authorization,
    )?;
    Ok(skill_sync::refresh_installed(&extracted, &skills))
}

pub(crate) fn should_install_release(current: &str, latest: &str) -> UpdateResult<bool> {
    // Reapplying the current release repairs the installed executable without downgrading.
    Ok(!self_update::version::bump_is_greater(latest, current)?)
}

pub(crate) fn lock_installation(install_root: &Path) -> io::Result<File> {
    let lock = open_installation_lock(install_root)?;
    lock.try_lock().map_err(|_| {
        io::Error::other("an active session or another update owns this installation")
    })?;
    Ok(lock)
}

fn open_installation_lock(install_root: &Path) -> io::Result<File> {
    // Keep one inode for the lock across invocations. Removing it on unlock
    // could allow two processes to acquire locks on different files.
    let lock_path = install_root.join(".dcc-cua-update.lock");
    match fs::symlink_metadata(&lock_path) {
        Ok(metadata) if !metadata.is_file() || sku::linked(&metadata) => {
            return Err(io::Error::other("update lock is not a regular file"));
        }
        Ok(_) => {}
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(error),
    }
    let lock = File::options()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(lock_path)?;
    Ok(lock)
}

pub(crate) fn update_entry_name(executable: &Path) -> io::Result<String> {
    let name = format!("{BINARY}{}", std::env::consts::EXE_SUFFIX);
    if executable.file_name().and_then(|value| value.to_str()) != Some(name.as_str()) {
        return Err(io::Error::other(
            "self-update requires an unrenamed dcc-cua executable",
        ));
    }
    Ok(name)
}

fn bounded_executable(path: &Path) -> io::Result<()> {
    let metadata = fs::symlink_metadata(path)?;
    if sku::linked(&metadata)
        || !metadata.is_file()
        || metadata.len() == 0
        || metadata.len() > MAX_BINARY_BYTES
    {
        return Err(io::Error::other("executable is not a bounded regular file"));
    }
    Ok(())
}

pub(crate) fn companion_binary_names() -> &'static [&'static str] {
    #[cfg(windows)]
    {
        &["dcc-cua-uia.exe", "dcc_cua_sdk.dll", "dcc_cua_abi.h"]
    }
    #[cfg(target_os = "macos")]
    {
        &["libdcc_cua_sdk.dylib", "dcc_cua_abi.h"]
    }
    #[cfg(all(not(windows), not(target_os = "macos")))]
    {
        &["libdcc_cua_sdk.so", "dcc_cua_abi.h"]
    }
}

fn install_runtime(
    executable: &Path,
    extracted: &Path,
    replace_current: impl Fn(&Path) -> io::Result<()>,
    replace_companion: impl FnMut(&Path, &Path) -> io::Result<()>,
    versions: Option<backup::ReleaseVersions<'_>>,
    authorization: Option<&automatic::Authorization<'_>>,
) -> io::Result<()> {
    let name = update_entry_name(executable)?;
    let root = executable
        .parent()
        .ok_or_else(|| io::Error::other("executable has no installation directory"))?;
    let _lock = lock_installation(root)?;
    if let Some(auth) = authorization {
        auth.revalidate(executable)?;
        auth.validate_stage(extracted)?;
    }
    let replacement = extracted.join(&name);
    bounded_executable(&replacement)?;
    bounded_executable(executable)?;
    let mut changes = BundleChanges::default();
    for &name in companion_binary_names() {
        if sku::existing_file(&extracted.join(name))? {
            bounded_executable(&extracted.join(name))?;
            changes.replacements.push(name.into());
        }
    }

    let backup = tempfile::TempDir::new_in(root)?;
    let old_current = backup.path().join("current");
    fs::copy(executable, &old_current)?;
    if let Some(versions) = versions {
        receipt::plan(root, extracted, &name, versions.target, &mut changes)?;
    }
    let mut files = FileTransaction::prepare(root, backup.path(), &changes)?;
    let previous = match versions {
        Some(versions) => {
            backup::PreviousRelease::prepare(root, backup.path(), &name, &replacement, versions)?
        }
        None => None,
    };
    let mut attempted_main = false;
    let result = files
        .apply(extracted, &changes, replace_companion)
        .and_then(|()| {
            attempted_main = true;
            replace_current(&replacement)?;
            if let Some(previous) = previous {
                previous.publish()?;
            }
            Ok(())
        });
    if let Err(error) = result {
        let mut restored = files.rollback();
        if attempted_main {
            restored &= restore_executable(executable, &old_current, replace_current).is_ok();
        }
        if !restored {
            let _recovery_directory = backup.keep();
            return Err(io::Error::other(format!(
                "{error}; rollback was incomplete; recovery bytes retained; close clients and reinstall dcc-cua"
            )));
        }
        return Err(io::Error::other(format!("{error}; rolled back update")));
    }
    Ok(())
}

#[derive(Default)]
struct BundleChanges {
    replacements: Vec<PathBuf>,
    retirements: Vec<PathBuf>,
    directories: Vec<PathBuf>,
}

struct FileTransaction<'a> {
    root: &'a Path,
    backup: &'a Path,
    existing: std::collections::HashSet<&'a PathBuf>,
    attempted_files: Vec<&'a PathBuf>,
    created_dirs: Vec<&'a PathBuf>,
}

impl<'a> FileTransaction<'a> {
    fn prepare(root: &'a Path, backup: &'a Path, changes: &'a BundleChanges) -> io::Result<Self> {
        let mut existing = std::collections::HashSet::new();
        for relative in changes.replacements.iter().chain(&changes.retirements) {
            let destination = root.join(relative);
            if sku::existing_file(&destination)? {
                let copy = backup.join(relative);
                fs::create_dir_all(copy.parent().expect("backup file parent"))?;
                fs::copy(destination, copy)?;
                existing.insert(relative);
            }
        }
        Ok(Self {
            root,
            backup,
            existing,
            attempted_files: Vec::new(),
            created_dirs: Vec::new(),
        })
    }

    fn apply(
        &mut self,
        source: &Path,
        changes: &'a BundleChanges,
        mut replace: impl FnMut(&Path, &Path) -> io::Result<()>,
    ) -> io::Result<()> {
        for directory in &changes.directories {
            fs::create_dir(directory)?;
            self.created_dirs.push(directory);
        }
        for relative in &changes.replacements {
            self.attempted_files.push(relative);
            replace(&source.join(relative), &self.root.join(relative)).map_err(|error| {
                io::Error::other(format!("failed to install {}: {error}", relative.display()))
            })?;
        }
        for relative in &changes.retirements {
            self.attempted_files.push(relative);
            fs::remove_file(self.root.join(relative))?;
        }
        Ok(())
    }

    fn rollback(self) -> bool {
        let mut restored = true;
        for relative in self.attempted_files.into_iter().rev() {
            let destination = self.root.join(relative);
            let result = if self.existing.contains(relative) {
                replace_companion_binary(&self.backup.join(relative), &destination)
            } else {
                remove_if_present(&destination, |path| fs::remove_file(path))
            };
            restored &= result.is_ok();
        }
        for directory in self.created_dirs.into_iter().rev() {
            restored &= remove_if_present(directory, |path| fs::remove_dir(path)).is_ok();
        }
        restored
    }
}

fn restore_executable(
    executable: &Path,
    backup: &Path,
    replace: impl FnOnce(&Path) -> io::Result<()>,
) -> io::Result<()> {
    match fs::symlink_metadata(executable) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return fs::rename(backup, executable);
        }
        Err(error) => return Err(error),
        Ok(_) => bounded_executable(executable)?,
    }
    if sha256_file(executable)? != sha256_file(backup)? {
        replace(backup)?;
        bounded_executable(executable)?;
    }
    Ok(())
}

fn remove_if_present(path: &Path, remove: impl FnOnce(&Path) -> io::Result<()>) -> io::Result<()> {
    match remove(path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        result => result,
    }
}

fn replace_companion_binary(source: &Path, destination: &Path) -> io::Result<()> {
    let parent = destination
        .parent()
        .ok_or_else(|| io::Error::other("bundle file has no installation directory"))?;
    let transaction = tempfile::TempDir::new_in(parent)?;
    let staging = transaction.path().join("replacement");
    fs::copy(source, &staging)?;
    fs::rename(staging, destination)
}

pub(super) fn sha256_file(path: &Path) -> io::Result<String> {
    let mut digest = Sha256::new();
    io::copy(&mut File::open(path)?, &mut digest)?;
    Ok(format!("{:x}", digest.finalize()))
}

/// Apply the download limit while streaming, before an oversized response
/// can fill the installation volume. Keep the same transport for manual updates.
struct LimitedAsset<'a, W> {
    sink: &'a mut W,
    remaining: u64,
}
impl<W: Write> Write for LimitedAsset<'_, W> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        if buf.len() as u64 > self.remaining {
            return Err(io::Error::other("release asset exceeds its download limit"));
        }
        let written = self.sink.write(buf)?;
        self.remaining -= written as u64;
        Ok(written)
    }
    fn flush(&mut self) -> io::Result<()> {
        self.sink.flush()
    }
}

fn download_asset(
    asset: &ReleaseAsset,
    destination: &mut File,
    limit: u64,
    version: &str,
    request: Request,
) -> UpdateResult<()> {
    let mut download = self_update::Download::from_url(&asset.download_url);
    download
        .show_download_progress(true)
        .request_header("accept", "application/octet-stream")
        .download_to(LimitedAsset {
            sink: destination,
            remaining: limit,
        })
        .map_err(|error| transport_failure(&error, request).for_asset(version, &asset.name))?;
    Ok(())
}

pub(crate) fn verify_sha256(path: &Path, sidecar: &str, expected_name: &str) -> UpdateResult<()> {
    let mut fields = sidecar.split_whitespace();
    let expected = fields.next().ok_or("checksum sidecar is empty")?;
    let name = fields
        .next()
        .ok_or("checksum sidecar must include the exact archive name")?
        .trim_start_matches('*');
    if fields.next().is_some() || name != expected_name || expected.len() != 64 {
        return Err("checksum sidecar does not name the exact archive".into());
    }
    let actual = sha256_file(path)?;
    if !actual.eq_ignore_ascii_case(expected) {
        return Err("release archive SHA-256 mismatch".into());
    }
    Ok(())
}

fn confirm_update(current: &str, latest: &str) -> UpdateResult<()> {
    print!("Update dcc-cua v{current} to v{latest}? [Y/n] ");
    io::stdout().flush()?;
    let mut answer = String::new();
    io::stdin().read_line(&mut answer)?;
    if matches!(
        answer.trim().to_ascii_lowercase().as_str(),
        "" | "y" | "yes"
    ) {
        Ok(())
    } else {
        Err("update aborted".into())
    }
}

#[cfg(test)]
mod tests;
