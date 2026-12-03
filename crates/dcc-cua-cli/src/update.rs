use std::env;
use std::error::Error;
use std::fs::{self, File};
use std::io::{self, Write};
use std::path::Path;
use std::time::Duration;

use self_update::update::{Release, ReleaseAsset};
use sha2::{Digest, Sha256};

use crate::cli_args::has_flag;

const OWNER: &str = "dcc-mcp";
const REPOSITORY: &str = "dcc-cua";
const BINARY: &str = "dcc-cua";
const MAX_ARCHIVE_BYTES: u64 = 256 * 1024 * 1024;
const MAX_BINARY_BYTES: u64 = 128 * 1024 * 1024;
const RELEASE_DISCOVERY_TIMEOUT: Duration = Duration::from_secs(30);

type UpdateResult<T> = Result<T, Box<dyn Error + Send + Sync>>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum UpdateMode {
    Prompt,
    Check,
    Apply,
}

pub fn run(flags: &[String]) -> UpdateResult<()> {
    let mode = update_mode(flags)?;
    let current = env!("CARGO_PKG_VERSION");
    let target = self_update::get_target();
    let releases = fetch_releases()?;
    let (release, asset, checksum) = latest_release_assets(&releases, target)
        .ok_or_else(|| format!("no complete {target} release bundle found"))?;

    if mode == UpdateMode::Check {
        stdoutln!(
            "{}",
            serde_json::json!({
                "current": current,
                "latest": release.version,
                "asset": asset.name,
            })
        );
        return Ok(());
    }
    if !should_install_release(current, &release.version)? {
        stdoutln!("dcc-cua is already up to date at v{current}");
        return Ok(());
    }

    if mode == UpdateMode::Prompt {
        confirm_update(current, &release.version)?;
    }
    install_release(&std::env::current_exe()?, &asset, &checksum)?;
    stdoutln!(
        "dcc-cua installed at v{}; reconnect MCP clients to load the installed runtime",
        release.version
    );
    for note in crate::browser_extension::sync_existing_managed_extensions() {
        stdoutln!("{note}");
    }
    Ok(())
}

pub(crate) fn update_mode(flags: &[String]) -> UpdateResult<UpdateMode> {
    match (has_flag(flags, "--check"), has_flag(flags, "--apply")) {
        (true, true) => Err("--check and --apply cannot be combined".into()),
        (true, false) => Ok(UpdateMode::Check),
        (false, true) => Ok(UpdateMode::Apply),
        (false, false) => Ok(UpdateMode::Prompt),
    }
}

/// Query GitHub for the available releases.
///
/// The primary source is the GitHub REST API via `self_update`, which returns
/// the full release list and lets the updater pick the newest release that
/// ships a complete bundle for this platform. The API allows only 60
/// unauthenticated requests per hour per IP address, and shared or proxied
/// networks routinely exhaust that quota (GitHub answers HTTP 403), so release
/// discovery falls back to the rate-limit-free public web endpoint:
/// `GET https://github.com/{owner}/{repo}/releases/latest` redirects to the
/// latest release tag page. Asset names follow a deterministic layout, so the
/// exact official download URLs can be rebuilt from the tag alone.
fn fetch_releases() -> UpdateResult<Vec<Release>> {
    let mut builder = self_update::backends::github::ReleaseList::configure();
    builder.repo_owner(OWNER).repo_name(REPOSITORY);
    if let Some(token) = github_token() {
        builder.auth_token(&token);
    }
    let api_result = builder.build()?.fetch();
    match api_result {
        Ok(releases) => Ok(releases),
        Err(api_error) => match latest_release_fallback() {
            Ok(release) => Ok(vec![release]),
            Err(fallback_error) => Err(format!(
                "GitHub release query failed: {api_error}; public release-page \
                 fallback failed: {fallback_error}. The GitHub REST API allows \
                 60 unauthenticated requests per hour per IP address; set \
                 GITHUB_TOKEN (or GH_TOKEN) to raise that limit, or retry later."
            )
            .into()),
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
    let location = latest_release_location()?;
    let version = version_from_release_location(&location)
        .ok_or_else(|| format!("unexpected latest-release redirect target: {location}"))?;
    Ok(fallback_release(&version, self_update::get_target()))
}

/// Request `releases/latest` without following redirects and return its
/// `Location` header, e.g.
/// `https://github.com/dcc-mcp/dcc-cua/releases/tag/v1.3.0`.
fn latest_release_location() -> UpdateResult<String> {
    let handle = tokio::runtime::Handle::try_current()
        .map_err(|_| "release discovery requires a running tokio runtime")?;
    handle.block_on(async {
        let client = reqwest::Client::builder()
            .timeout(RELEASE_DISCOVERY_TIMEOUT)
            .redirect(reqwest::redirect::Policy::none())
            .build()?;
        let latest_url = format!("https://github.com/{OWNER}/{REPOSITORY}/releases/latest");
        let response = client.get(latest_url).send().await?;
        if !matches!(
            response.status(),
            reqwest::StatusCode::MOVED_PERMANENTLY
                | reqwest::StatusCode::FOUND
                | reqwest::StatusCode::SEE_OTHER
                | reqwest::StatusCode::TEMPORARY_REDIRECT
                | reqwest::StatusCode::PERMANENT_REDIRECT
        ) {
            return Err(format!(
                "latest-release query returned HTTP {}",
                response.status().as_u16()
            )
            .into());
        }
        response
            .headers()
            .get(reqwest::header::LOCATION)
            .and_then(|value| value.to_str().ok())
            .map(str::to_owned)
            .ok_or_else(|| "latest-release query returned no Location header".into())
    })
}

/// Synthesize the release entry the updater expects from a validated version.
/// Asset names follow the deterministic release layout and the URLs are the
/// exact official `releases/download` locations the updater requires.
pub(crate) fn fallback_release(version: &str, target: &str) -> Release {
    let archive = release_archive_name(version, target);
    let checksum = format!("{archive}.sha256");
    Release {
        name: format!("v{version}"),
        version: version.to_owned(),
        date: String::new(),
        body: None,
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
    is_plausible_version(version).then_some(version.to_owned())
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
) -> UpdateResult<()> {
    let install_root = executable
        .parent()
        .ok_or("current executable has no installation directory")?;
    let current_name = update_entry_name(executable)?;
    let transaction = self_update::TempDir::new_in(install_root)?;
    let checksum_path = transaction.path().join(&checksum_asset.name);
    let mut checksum_file = File::create(&checksum_path)?;
    download_asset(checksum_asset, &mut checksum_file).map_err(|error| {
        format!(
            "{} release checksum download failed: {error}",
            checksum_asset.name
        )
    })?;
    checksum_file.sync_all()?;
    let archive_path = transaction.path().join(&asset.name);
    let mut archive = File::create(&archive_path)?;
    let mut download = self_update::Download::from_url(&asset.download_url);
    download
        .show_progress(true)
        .set_header(
            "accept".parse().expect("valid static header name"),
            "application/octet-stream"
                .parse()
                .expect("valid static header value"),
        )
        .download_to(&mut archive)
        .map_err(|error| format!("{} release archive download failed: {error}", asset.name))?;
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
    self_update::Extract::from_source(&archive_path).extract_file(&extracted, &current_name)?;
    for companion in companion_binary_names() {
        if let Err(error) =
            self_update::Extract::from_source(&archive_path).extract_file(&extracted, companion)
        {
            let _ = fs::remove_file(extracted.join(companion));
            if !is_missing_archive_entry(&error) {
                return Err(
                    format!("failed to extract companion binary {companion}: {error}").into(),
                );
            }
        }
    }
    install_single_with(executable, &extracted, |replacement| {
        self_update::self_replace::self_replace(replacement)
    })?;
    Ok(())
}

pub(crate) fn should_install_release(current: &str, latest: &str) -> UpdateResult<bool> {
    // Reapplying the current release repairs the installed executable without downgrading.
    Ok(!self_update::version::bump_is_greater(latest, current)?)
}

pub(crate) fn lock_installation(install_root: &Path) -> io::Result<File> {
    // Keep one inode for the lock across invocations. Removing it on unlock
    // could allow two processes to acquire locks on different files.
    let lock_path = install_root.join(".dcc-cua-update.lock");
    match fs::symlink_metadata(&lock_path) {
        Ok(metadata) if !metadata.is_file() || metadata.file_type().is_symlink() => {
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
    lock.try_lock()
        .map_err(|_| io::Error::other("another update owns this installation"))?;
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
    if metadata.file_type().is_symlink()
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

/// Replace the canonical executable and any extracted platform companion
/// binaries (such as `dcc-cua-uia.exe` on Windows), preserving the
/// installation lock and recovery bytes. Historical unowned sibling binaries
/// are never adopted or deleted.
pub(crate) fn install_single_with(
    executable: &Path,
    extracted: &Path,
    replace_current: impl Fn(&Path) -> io::Result<()>,
) -> io::Result<()> {
    install_single_with_replacer(
        executable,
        extracted,
        replace_current,
        replace_companion_binary,
    )
}

pub(crate) fn install_single_with_replacer(
    executable: &Path,
    extracted: &Path,
    replace_current: impl Fn(&Path) -> io::Result<()>,
    mut replace_companion: impl FnMut(&Path, &Path) -> io::Result<()>,
) -> io::Result<()> {
    let name = update_entry_name(executable)?;
    let install_root = executable
        .parent()
        .ok_or_else(|| io::Error::other("executable has no installation directory"))?;
    let _lock = lock_installation(install_root)?;
    let replacement = extracted.join(name);
    bounded_executable(&replacement)?;
    bounded_executable(executable)?;

    let mut companions = Vec::new();
    for &companion_name in companion_binary_names() {
        let source = extracted.join(companion_name);
        if fs::symlink_metadata(&source).is_ok() {
            bounded_executable(&source)?;
            let destination = install_root.join(companion_name);
            let existed = match fs::symlink_metadata(&destination) {
                Ok(_) => {
                    bounded_executable(&destination)?;
                    true
                }
                Err(error) if error.kind() == io::ErrorKind::NotFound => false,
                Err(error) => return Err(error),
            };
            companions.push((companion_name, source, destination, existed));
        }
    }

    let backup = self_update::TempDir::new_in(install_root)?;
    let old_current = backup.path().join("current");
    fs::copy(executable, &old_current)?;
    for (companion_name, _, destination, existed) in &companions {
        if *existed {
            fs::copy(destination, backup.path().join(companion_name))?;
        }
    }

    if let Err(error) = replace_current(&replacement) {
        let restore = match fs::symlink_metadata(executable) {
            Ok(_) => bounded_executable(executable),
            Err(missing) if missing.kind() == io::ErrorKind::NotFound => {
                fs::rename(&old_current, executable)
            }
            Err(other) => Err(other),
        };
        if restore.is_err() {
            let _recovery_directory = backup.keep();
            return Err(io::Error::other(
                "update failed and rollback was incomplete; recovery bytes retained; close clients and reinstall dcc-cua",
            ));
        }
        return Err(error);
    }

    for (index, (companion_name, source, destination, _)) in companions.iter().enumerate() {
        if let Err(error) = replace_companion(source, destination) {
            let mut rollback_ok = true;
            for (prev_name, _, prev_destination, prev_existed) in companions[..=index].iter().rev()
            {
                let step_result = if *prev_existed {
                    replace_companion_binary(&backup.path().join(prev_name), prev_destination)
                        .and_then(|_| bounded_executable(prev_destination))
                } else {
                    match fs::remove_file(prev_destination) {
                        Ok(()) => Ok(()),
                        Err(remove_err) if remove_err.kind() == io::ErrorKind::NotFound => Ok(()),
                        Err(remove_err) => Err(remove_err),
                    }
                };
                if step_result.is_err() {
                    rollback_ok = false;
                }
            }
            if replace_current(&old_current)
                .and_then(|_| bounded_executable(executable))
                .is_err()
            {
                rollback_ok = false;
            }
            if !rollback_ok {
                let _recovery_directory = backup.keep();
                return Err(io::Error::other(format!(
                    "failed to install companion binary {companion_name} and rollback was incomplete; recovery bytes retained; close clients and reinstall dcc-cua"
                )));
            }
            return Err(io::Error::other(format!(
                "failed to install companion binary {companion_name}; rolled back update: {error}"
            )));
        }
    }
    Ok(())
}

pub(crate) fn is_missing_archive_entry(error: &self_update::errors::Error) -> bool {
    match error {
        self_update::errors::Error::Io(io_error) if io_error.kind() == io::ErrorKind::NotFound => {
            true
        }
        other => {
            let message = other.to_string().to_ascii_lowercase();
            message.contains("specified file not found")
                || message.contains("not found in archive")
                || message.contains("could not find the required path in the archive")
        }
    }
}

fn replace_companion_binary(source: &Path, destination: &Path) -> io::Result<()> {
    let parent = destination
        .parent()
        .ok_or_else(|| io::Error::other("companion binary has no installation directory"))?;
    let staging = parent.join(format!(
        ".{}.staging-{}",
        destination
            .file_name()
            .and_then(|value| value.to_str())
            .unwrap_or("companion"),
        std::process::id()
    ));
    if let Err(error) = fs::copy(source, &staging) {
        let _ = fs::remove_file(&staging);
        return Err(error);
    }
    if let Err(error) = fs::rename(&staging, destination) {
        if destination.exists() {
            let _ = fs::remove_file(destination);
            if let Err(retry_error) = fs::rename(&staging, destination) {
                let _ = fs::remove_file(&staging);
                return Err(retry_error);
            }
            return Ok(());
        }
        let _ = fs::remove_file(&staging);
        return Err(error);
    }
    Ok(())
}

fn download_asset(asset: &ReleaseAsset, destination: &mut File) -> UpdateResult<()> {
    let mut download = self_update::Download::from_url(&asset.download_url);
    download
        .show_progress(true)
        .set_header(
            "accept".parse().expect("valid static header name"),
            "application/octet-stream"
                .parse()
                .expect("valid static header value"),
        )
        .download_to(destination)?;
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
    let bytes = fs::read(path)?;
    let actual = format!("{:x}", Sha256::digest(bytes));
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
