use std::collections::BTreeSet;
use std::error::Error;
use std::fs::{self, File};
use std::io;
use std::path::{Component, Path, PathBuf};

use self_update::update::{Release, ReleaseAsset};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use super::{BrowserFamily, install_native_host, validate_extension_id};
use crate::cli_args::{flag_value, has_flag};

const OWNER: &str = "dcc-mcp";
const REPOSITORY: &str = "dcc-cua";
const EXTENSION_TAG_PREFIX: &str = "dcc-cua-browser-extension-v";
const MAX_EXTENSION_ARCHIVE_BYTES: u64 = 16 * 1024 * 1024;
const MAX_EXTENSION_FILE_BYTES: u64 = 8 * 1024 * 1024;
const MAX_EXTENSION_TOTAL_BYTES: u64 = 32 * 1024 * 1024;
const MAX_EXTENSION_FILES: usize = 64;
const EXPECTED_EXTENSION_NAME: &str = "DCC-CUA Browser Provider";
const MINIMAL_MV3_PERMISSIONS: [&str; 4] = ["activeTab", "nativeMessaging", "scripting", "storage"];

type ExtUpdateResult<T> = Result<T, Box<dyn Error>>;

/// Stable user-owned directory for unpacked extension updates.
/// Loading this one directory once keeps Chrome/Edge's deterministic extension
/// ID stable across all subsequent automated updates without silent sideloading.
pub(super) fn managed_extension_dir(browser: BrowserFamily) -> io::Result<PathBuf> {
    #[cfg(windows)]
    {
        let root = std::env::var_os("LOCALAPPDATA")
            .map(PathBuf::from)
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "LOCALAPPDATA is unavailable"))?;
        return Ok(root.join("dcc-cua").join("browser-extension").join(browser.name()));
    }
    #[cfg(target_os = "macos")]
    {
        let home = std::env::var_os("HOME")
            .map(PathBuf::from)
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "HOME is unavailable"))?;
        return Ok(home
            .join("Library/Application Support/dcc-cua/browser-extension")
            .join(browser.name()));
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let base = std::env::var_os("XDG_DATA_HOME")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share")))
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "HOME is unavailable"))?;
        return Ok(base.join("dcc-cua").join("browser-extension").join(browser.name()));
    }
    #[allow(unreachable_code)]
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "managed browser extension directory is unsupported on this platform",
    ))
}

/// Compute Chromium's deterministic 32-character (`a`..`p`) unpacked extension
/// ID from the canonicalized directory path.
pub(super) fn compute_unpacked_extension_id(dir: &Path) -> String {
    let resolved = fs::canonicalize(dir).unwrap_or_else(|_| dir.to_path_buf());
    let mut text = resolved.to_string_lossy().into_owned();
    if let Some(stripped) = text.strip_prefix(r"\\?\") {
        text = stripped.to_owned();
    }
    #[cfg(windows)]
    let raw: Vec<u8> = {
        let mut chars: Vec<char> = text.chars().collect();
        if chars.len() >= 2 && chars[1] == ':' {
            chars[0] = chars[0].to_ascii_uppercase();
        }
        let normalized: String = chars.into_iter().collect();
        normalized
            .encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect()
    };
    #[cfg(not(windows))]
    let raw: Vec<u8> = text.into_bytes();

    let digest = Sha256::digest(raw);
    let mut id = String::with_capacity(32);
    for byte in &digest[..16] {
        id.push((b'a' + (byte >> 4)) as char);
        id.push((b'a' + (byte & 0x0F)) as char);
    }
    id
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct StagedExtensionInfo {
    pub(super) version: String,
    pub(super) file_count: usize,
    pub(super) total_bytes: u64,
}

fn read_installed_version(dir: &Path) -> Option<String> {
    let manifest_path = dir.join("manifest.json");
    let bytes = fs::read(manifest_path).ok()?;
    let value: Value = serde_json::from_slice(&bytes).ok()?;
    value
        .get("version")
        .and_then(Value::as_str)
        .filter(|v| !v.is_empty() && v.len() <= 64)
        .map(str::to_owned)
}

fn is_valid_semver(version: &str) -> bool {
    let mut parts = version.split('.');
    matches!(
        (parts.next(), parts.next(), parts.next(), parts.next()),
        (Some(major), Some(minor), Some(patch), None)
            if major.parse::<u32>().is_ok()
                && minor.parse::<u32>().is_ok()
                && patch.parse::<u32>().is_ok()
    )
}

fn copy_regular_tree(
    src_root: &Path,
    src_dir: &Path,
    dst_dir: &Path,
    file_count: &mut usize,
    total_bytes: &mut u64,
) -> ExtUpdateResult<()> {
    fs::create_dir_all(dst_dir)?;
    for entry in fs::read_dir(src_dir)? {
        let entry = entry?;
        let name = entry.file_name();
        let src_path = entry.path();
        let meta = fs::symlink_metadata(&src_path)?;
        if meta.file_type().is_symlink() {
            return Err(format!(
                "refusing symlink inside browser extension bundle: {}",
                src_path.display()
            )
            .into());
        }
        let dst_path = dst_dir.join(&name);
        if meta.is_dir() {
            copy_regular_tree(src_root, &src_path, &dst_path, file_count, total_bytes)?;
        } else if meta.is_file() {
            *file_count += 1;
            if *file_count > MAX_EXTENSION_FILES {
                return Err("browser extension bundle exceeds file count bound".into());
            }
            let len = meta.len();
            if len > MAX_EXTENSION_FILE_BYTES {
                return Err("browser extension bundle file exceeds 8 MiB bound".into());
            }
            *total_bytes = total_bytes.saturating_add(len);
            if *total_bytes > MAX_EXTENSION_TOTAL_BYTES {
                return Err("browser extension bundle exceeds 32 MiB total bound".into());
            }
            fs::copy(&src_path, &dst_path)?;
        } else {
            return Err("browser extension bundle contains non-regular entry".into());
        }
    }
    let _ = src_root;
    Ok(())
}

fn audit_extracted_tree(
    dir: &Path,
    file_count: &mut usize,
    total_bytes: &mut u64,
) -> ExtUpdateResult<()> {
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        let meta = fs::symlink_metadata(&path)?;
        if meta.file_type().is_symlink() {
            return Err("extracted browser extension contains a symlink".into());
        }
        if meta.is_dir() {
            audit_extracted_tree(&path, file_count, total_bytes)?;
        } else if meta.is_file() {
            *file_count += 1;
            if *file_count > MAX_EXTENSION_FILES {
                return Err("extracted browser extension exceeds file count bound".into());
            }
            let len = meta.len();
            if len > MAX_EXTENSION_FILE_BYTES {
                return Err("extracted browser extension file exceeds 8 MiB bound".into());
            }
            *total_bytes = total_bytes.saturating_add(len);
            if *total_bytes > MAX_EXTENSION_TOTAL_BYTES {
                return Err("extracted browser extension exceeds 32 MiB total bound".into());
            }
        } else {
            return Err("extracted browser extension contains a non-regular file".into());
        }
    }
    Ok(())
}

fn safe_relative_path(raw: &str) -> Option<PathBuf> {
    let path = Path::new(raw);
    if path.is_absolute() {
        return None;
    }
    let mut clean = PathBuf::new();
    for component in path.components() {
        match component {
            Component::Normal(part) => clean.push(part),
            _ => return None,
        }
    }
    (!clean.as_os_str().is_empty()).then_some(clean)
}

/// Strictly verify a staged extension directory before swapping it into place:
/// MV3 only, exact extension name, SemVer version, minimal permissions only,
/// zero `host_permissions`, valid background & icons, no symlinks.
pub(super) fn validate_staged_extension_dir(dir: &Path) -> ExtUpdateResult<StagedExtensionInfo> {
    let mut file_count = 0usize;
    let mut total_bytes = 0u64;
    audit_extracted_tree(dir, &mut file_count, &mut total_bytes)?;
    if file_count == 0 {
        return Err("staged browser extension directory is empty".into());
    }
    let manifest_bytes = fs::read(dir.join("manifest.json"))
        .map_err(|_| "staged browser extension is missing manifest.json")?;
    let manifest: Value = serde_json::from_slice(&manifest_bytes)
        .map_err(|error| format!("staged manifest.json is invalid JSON: {error}"))?;
    if manifest["manifest_version"].as_u64() != Some(3) {
        return Err("staged browser extension must be Manifest V3".into());
    }
    if manifest["name"].as_str() != Some(EXPECTED_EXTENSION_NAME) {
        return Err("staged browser extension name does not match DCC-CUA Browser Provider".into());
    }
    let version = manifest["version"]
        .as_str()
        .filter(|v| is_valid_semver(v))
        .ok_or("staged browser extension manifest version is not valid SemVer")?
        .to_owned();
    if manifest.get("host_permissions").is_some() {
        return Err("staged browser extension must not declare blanket host_permissions".into());
    }
    let perms: BTreeSet<&str> = manifest["permissions"]
        .as_array()
        .ok_or("staged browser extension manifest is missing permissions")?
        .iter()
        .map(|entry| entry.as_str().ok_or("permission entry must be a string"))
        .collect::<Result<BTreeSet<_>, _>>()?;
    let expected: BTreeSet<&str> = MINIMAL_MV3_PERMISSIONS.into_iter().collect();
    if perms != expected {
        return Err(
            "staged browser extension permissions do not match the minimal DCC-CUA MV3 contract"
                .into(),
        );
    }
    if !manifest["background"].is_object() {
        return Err("staged browser extension is missing background entry".into());
    }
    let icons = manifest["icons"]
        .as_object()
        .ok_or("staged browser extension is missing icons")?;
    if icons.is_empty() {
        return Err("staged browser extension declares no icons".into());
    }
    for rel in icons.values() {
        let rel_str = rel
            .as_str()
            .ok_or("staged browser extension icon path must be a string")?;
        let clean = safe_relative_path(rel_str)
            .ok_or("staged browser extension icon path escapes extension root")?;
        let icon_path = dir.join(clean);
        let meta = fs::symlink_metadata(&icon_path)
            .map_err(|_| format!("staged browser extension icon is missing: {rel_str}"))?;
        if meta.file_type().is_symlink() || !meta.is_file() {
            return Err("staged browser extension icon is not a regular file".into());
        }
    }
    Ok(StagedExtensionInfo {
        version,
        file_count,
        total_bytes,
    })
}

fn official_extension_asset_url(tag: &str, name: &str) -> String {
    format!("https://github.com/{OWNER}/{REPOSITORY}/releases/download/{tag}/{name}")
}

fn is_official_extension_asset(asset: &ReleaseAsset, tag: &str) -> bool {
    let direct = official_extension_asset_url(tag, &asset.name);
    if asset.download_url == direct {
        return true;
    }
    let api_prefix = format!("https://api.github.com/repos/{OWNER}/{REPOSITORY}/releases/assets/");
    asset
        .download_url
        .strip_prefix(&api_prefix)
        .is_some_and(|id| !id.is_empty() && id.chars().all(|c| c.is_ascii_digit()))
}

fn find_latest_extension_release(
    releases: &[Release],
    browser: BrowserFamily,
) -> Option<(String, String, ReleaseAsset, ReleaseAsset)> {
    let mut best: Option<(String, String, ReleaseAsset, ReleaseAsset)> = None;
    for release in releases {
        let Some(version) = release.version.strip_prefix(EXTENSION_TAG_PREFIX).or_else(|| {
            release
                .name
                .strip_prefix(EXTENSION_TAG_PREFIX)
                .or_else(|| {
                    // self_update strips leading 'v' or stores raw tag in version depending on tag shape
                    release
                        .version
                        .strip_prefix("dcc-cua-browser-extension-")
                        .and_then(|rest| rest.strip_prefix('v').or(Some(rest)))
                })
        }) else {
            continue;
        };
        if !is_valid_semver(version) {
            continue;
        }
        let tag = format!("{EXTENSION_TAG_PREFIX}{version}");
        let archive_name = format!("dcc-cua-browser-extension-{version}-{}.zip", browser.name());
        let checksum_name = format!("{archive_name}.sha256");
        let Some(archive) = release
            .assets
            .iter()
            .find(|a| a.name == archive_name && is_official_extension_asset(a, &tag))
            .cloned()
        else {
            continue;
        };
        let Some(checksum) = release
            .assets
            .iter()
            .find(|a| a.name == checksum_name && is_official_extension_asset(a, &tag))
            .cloned()
        else {
            continue;
        };
        let is_newer = match &best {
            None => true,
            Some((best_ver, _, _, _)) => {
                self_update::version::bump_is_greater(best_ver, version).unwrap_or(false)
            }
        };
        if is_newer {
            best = Some((version.to_owned(), tag, archive, checksum));
        }
    }
    best
}

fn fetch_extension_releases() -> ExtUpdateResult<Vec<Release>> {
    let mut builder = self_update::backends::github::ReleaseList::configure();
    builder.repo_owner(OWNER).repo_name(REPOSITORY);
    if let Some(token) = crate::update::github_token() {
        builder.auth_token(&token);
    }
    Ok(builder.build()?.fetch()?)
}

fn download_extension_asset(asset: &ReleaseAsset, destination: &mut File) -> ExtUpdateResult<()> {
    let mut download = self_update::Download::from_url(&asset.download_url);
    download
        .show_progress(false)
        .set_header(
            "accept".parse().expect("valid static header name"),
            "application/octet-stream"
                .parse()
                .expect("valid static header value"),
        )
        .download_to(destination)?;
    Ok(())
}

fn stage_from_github_release(
    archive: &ReleaseAsset,
    checksum: &ReleaseAsset,
    staging_parent: &Path,
) -> ExtUpdateResult<(self_update::TempDir, PathBuf, StagedExtensionInfo)> {
    let transaction = self_update::TempDir::new_in(staging_parent)?;
    let checksum_path = transaction.path().join(&checksum.name);
    let mut checksum_file = File::create(&checksum_path)?;
    download_extension_asset(checksum, &mut checksum_file)?;
    checksum_file.sync_all()?;

    let archive_path = transaction.path().join(&archive.name);
    let mut archive_file = File::create(&archive_path)?;
    download_extension_asset(archive, &mut archive_file)?;
    archive_file.sync_all()?;
    if archive_file.metadata()?.len() > MAX_EXTENSION_ARCHIVE_BYTES {
        return Err("browser extension release archive exceeds 16 MiB bound".into());
    }
    let checksum_text = fs::read_to_string(&checksum_path)?;
    crate::update::verify_sha256(&archive_path, &checksum_text, &archive.name)
        .map_err(|e| format!("{e}"))?;

    let extracted = transaction.path().join("extracted");
    fs::create_dir(&extracted)?;
    self_update::Extract::from_source(&archive_path).extract_into(&extracted)?;
    let info = validate_staged_extension_dir(&extracted)?;
    Ok((transaction, extracted, info))
}

fn stage_from_source_dir(
    source_dir: &Path,
    staging_parent: &Path,
) -> ExtUpdateResult<(self_update::TempDir, PathBuf, StagedExtensionInfo)> {
    let source_meta = fs::symlink_metadata(source_dir)
        .map_err(|_| format!("source extension directory not found: {}", source_dir.display()))?;
    if source_meta.file_type().is_symlink() || !source_meta.is_dir() {
        return Err("source extension path must be a regular directory".into());
    }
    let transaction = self_update::TempDir::new_in(staging_parent)?;
    let staged = transaction.path().join("staged");
    let mut file_count = 0usize;
    let mut total_bytes = 0u64;
    copy_regular_tree(
        source_dir,
        source_dir,
        &staged,
        &mut file_count,
        &mut total_bytes,
    )?;
    let info = validate_staged_extension_dir(&staged)?;
    Ok((transaction, staged, info))
}

fn clear_directory_contents(dir: &Path) -> io::Result<()> {
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        let meta = fs::symlink_metadata(&path)?;
        if meta.is_dir() {
            fs::remove_dir_all(&path)?;
        } else {
            fs::remove_file(&path)?;
        }
    }
    Ok(())
}

/// Atomically replace the contents of `target_dir` with `staged_dir` under a
/// sibling installation lock, backing up and restoring on failure.
pub(super) fn apply_staged_extension_dir(
    staged_dir: &Path,
    target_dir: &Path,
) -> ExtUpdateResult<()> {
    let parent = target_dir
        .parent()
        .ok_or("target browser extension directory has no parent")?;
    fs::create_dir_all(parent)?;
    let _lock = crate::update::lock_installation(parent)?;
    let backup = self_update::TempDir::new_in(parent)?;
    let backup_prev = backup.path().join("previous");
    let had_previous = match fs::symlink_metadata(target_dir) {
        Ok(meta) if meta.file_type().is_symlink() => {
            return Err("target browser extension directory must not be a symlink".into());
        }
        Ok(meta) if !meta.is_dir() => {
            return Err("target browser extension path is not a directory".into());
        }
        Ok(_) => {
            let mut count = 0usize;
            let mut bytes = 0u64;
            copy_regular_tree(target_dir, target_dir, &backup_prev, &mut count, &mut bytes)?;
            true
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            fs::create_dir_all(target_dir)?;
            false
        }
        Err(error) => return Err(error.into()),
    };

    let swap = (|| -> ExtUpdateResult<()> {
        clear_directory_contents(target_dir)?;
        let mut count = 0usize;
        let mut bytes = 0u64;
        copy_regular_tree(staged_dir, staged_dir, target_dir, &mut count, &mut bytes)?;
        Ok(())
    })();

    if let Err(error) = swap {
        if had_previous {
            let _ = clear_directory_contents(target_dir);
            let mut count = 0usize;
            let mut bytes = 0u64;
            if copy_regular_tree(&backup_prev, &backup_prev, target_dir, &mut count, &mut bytes)
                .is_err()
            {
                let _ = backup.keep();
            }
        }
        return Err(error);
    }
    Ok(())
}

pub(super) fn execute_update(browser: BrowserFamily, flags: &[String]) -> ExtUpdateResult<()> {
    let check_only = has_flag(flags, "--check");
    let apply = has_flag(flags, "--apply");
    if check_only && apply {
        return Err("--check and --apply cannot be combined".into());
    }
    let do_apply = apply || !check_only;
    let register_native = has_flag(flags, "--register-native-host");
    let source_dir = flag_value(flags, "--source-dir").map(PathBuf::from);
    let target_dir = match flag_value(flags, "--target-dir") {
        Some(custom) => PathBuf::from(custom),
        None => managed_extension_dir(browser)?,
    };
    let explicit_extension_id = flag_value(flags, "--extension-id");
    if let Some(id) = explicit_extension_id.as_deref() {
        validate_extension_id(id)?;
    }

    let current_version = read_installed_version(&target_dir);

    if let Some(src) = source_dir {
        let staging_parent = target_dir
            .parent()
            .ok_or("target browser extension directory has no parent")?;
        fs::create_dir_all(staging_parent)?;
        let (_tx, staged, info) = stage_from_source_dir(&src, staging_parent)?;
        if !do_apply {
            let ext_id = explicit_extension_id
                .unwrap_or_else(|| compute_unpacked_extension_id(&target_dir));
            stdoutln!(
                "{}",
                serde_json::to_string_pretty(&json!({
                    "type": "browser_extension_update_check",
                    "browser": browser.name(),
                    "source": "local_dir",
                    "current_version": current_version,
                    "available_version": info.version,
                    "update_available": current_version.as_deref() != Some(info.version.as_str()),
                    "target_dir": target_dir,
                    "extension_id": ext_id,
                    "silent_extension_sideload": false,
                }))?
            );
            return Ok(());
        }
        apply_staged_extension_dir(&staged, &target_dir)?;
        let ext_id =
            explicit_extension_id.unwrap_or_else(|| compute_unpacked_extension_id(&target_dir));
        let manifest_path = if register_native {
            Some(install_native_host(browser, &ext_id)?)
        } else {
            None
        };
        stdoutln!(
            "{}",
            serde_json::to_string_pretty(&json!({
                "type": "browser_extension_updated",
                "browser": browser.name(),
                "source": "local_dir",
                "previous_version": current_version,
                "installed_version": info.version,
                "file_count": info.file_count,
                "total_bytes": info.total_bytes,
                "target_dir": target_dir,
                "extension_id": ext_id,
                "native_host_manifest_path": manifest_path,
                "silent_extension_sideload": false,
                "next_action": "if already loaded from target_dir, call reload_extension (extension_reload_v1) or reload once in chrome://extensions; if first time, load target_dir once as an unpacked extension",
            }))?
        );
        return Ok(());
    }

    let releases = fetch_extension_releases()?;
    let Some((latest_version, tag, archive, checksum)) =
        find_latest_extension_release(&releases, browser)
    else {
        return Err(format!(
            "no published dcc-cua-browser-extension release found for {} (pass --source-dir PATH for local builds)",
            browser.name()
        )
        .into());
    };

    let update_available = match current_version.as_deref() {
        None => true,
        Some(cur) => {
            !is_valid_semver(cur)
                || self_update::version::bump_is_greater(cur, &latest_version).unwrap_or(true)
        }
    };
    let ext_id =
        explicit_extension_id.unwrap_or_else(|| compute_unpacked_extension_id(&target_dir));
    if !do_apply {
        stdoutln!(
            "{}",
            serde_json::to_string_pretty(&json!({
                "type": "browser_extension_update_check",
                "browser": browser.name(),
                "source": "github_release",
                "release_tag": tag,
                "current_version": current_version,
                "available_version": latest_version,
                "update_available": update_available,
                "asset": archive.name,
                "target_dir": target_dir,
                "extension_id": ext_id,
                "silent_extension_sideload": false,
            }))?
        );
        return Ok(());
    }

    let staging_parent = target_dir
        .parent()
        .ok_or("target browser extension directory has no parent")?;
    fs::create_dir_all(staging_parent)?;
    let (_tx, staged, info) =
        stage_from_github_release(&archive, &checksum, staging_parent)?;
    apply_staged_extension_dir(&staged, &target_dir)?;
    let manifest_path = if register_native {
        Some(install_native_host(browser, &ext_id)?)
    } else {
        None
    };
    stdoutln!(
        "{}",
        serde_json::to_string_pretty(&json!({
            "type": "browser_extension_updated",
            "browser": browser.name(),
            "source": "github_release",
            "release_tag": tag,
            "previous_version": current_version,
            "installed_version": info.version,
            "file_count": info.file_count,
            "total_bytes": info.total_bytes,
            "target_dir": target_dir,
            "extension_id": ext_id,
            "native_host_manifest_path": manifest_path,
            "silent_extension_sideload": false,
            "next_action": "if already loaded from target_dir, call reload_extension (extension_reload_v1) or reload once in chrome://extensions; if first time, load target_dir once as an unpacked extension",
        }))?
    );
    Ok(())
}

/// Best-effort sync of already-opted-in managed unpacked extension directories
/// when `dcc-cua update --apply` finishes upgrading the native binary.
/// Never creates new managed directories or sideloads extensions.
pub(crate) fn sync_existing_managed_extensions() -> Vec<String> {
    let mut notes = Vec::new();
    let existing: Vec<(BrowserFamily, PathBuf, String)> = [
        BrowserFamily::Chrome,
        BrowserFamily::Edge,
        BrowserFamily::Firefox,
    ]
    .into_iter()
    .filter_map(|browser| {
        let dir = managed_extension_dir(browser).ok()?;
        let version = read_installed_version(&dir)?;
        Some((browser, dir, version))
    })
    .collect();
    if existing.is_empty() {
        return notes;
    }
    let Ok(releases) = fetch_extension_releases() else {
        return notes;
    };
    for (browser, dir, current_version) in existing {
        let Some((latest_version, _tag, archive, checksum)) =
            find_latest_extension_release(&releases, browser)
        else {
            continue;
        };
        let needs_update = !is_valid_semver(&current_version)
            || self_update::version::bump_is_greater(&current_version, &latest_version)
                .unwrap_or(false);
        if !needs_update {
            continue;
        }
        let Some(parent) = dir.parent() else {
            continue;
        };
        if let Ok((_tx, staged, info)) =
            stage_from_github_release(&archive, &checksum, parent)
            && apply_staged_extension_dir(&staged, &dir).is_ok()
        {
            notes.push(format!(
                "browser-extension ({}) updated v{current_version} -> v{} in {}",
                browser.name(),
                info.version,
                dir.display()
            ));
        }
    }
    notes
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    fn write_valid_mv3_bundle(dir: &Path, version: &str) {
        fs::create_dir_all(dir.join("icons")).unwrap();
        fs::write(
            dir.join("manifest.json"),
            serde_json::to_vec_pretty(&json!({
                "manifest_version": 3,
                "name": "DCC-CUA Browser Provider",
                "version": version,
                "permissions": ["activeTab", "nativeMessaging", "scripting", "storage"],
                "icons": { "16": "icons/icon-16.png" },
                "background": { "service_worker": "background.js" }
            }))
            .unwrap(),
        )
        .unwrap();
        fs::write(dir.join("background.js"), b"console.log('ok');").unwrap();
        fs::write(dir.join("icons/icon-16.png"), b"\x89PNG\r\n\x1a\n").unwrap();
    }

    #[test]
    fn staged_validation_accepts_minimal_mv3_and_rejects_blanket_hosts() {
        let tmp = TempDir::new().unwrap();
        let valid = tmp.path().join("valid");
        write_valid_mv3_bundle(&valid, "0.4.2");
        let info = validate_staged_extension_dir(&valid).unwrap();
        assert_eq!(info.version, "0.4.2");
        assert_eq!(info.file_count, 3);

        let bad_hosts = tmp.path().join("bad-hosts");
        write_valid_mv3_bundle(&bad_hosts, "0.4.2");
        let mut manifest: Value =
            serde_json::from_slice(&fs::read(bad_hosts.join("manifest.json")).unwrap()).unwrap();
        manifest["host_permissions"] = json!(["<all_urls>"]);
        fs::write(
            bad_hosts.join("manifest.json"),
            serde_json::to_vec(&manifest).unwrap(),
        )
        .unwrap();
        assert!(validate_staged_extension_dir(&bad_hosts).is_err());

        let bad_perms = tmp.path().join("bad-perms");
        write_valid_mv3_bundle(&bad_perms, "0.4.2");
        let mut manifest: Value =
            serde_json::from_slice(&fs::read(bad_perms.join("manifest.json")).unwrap()).unwrap();
        manifest["permissions"] = json!(["activeTab", "nativeMessaging", "scripting", "storage", "cookies"]);
        fs::write(
            bad_perms.join("manifest.json"),
            serde_json::to_vec(&manifest).unwrap(),
        )
        .unwrap();
        assert!(validate_staged_extension_dir(&bad_perms).is_err());
    }

    #[test]
    fn atomic_swap_updates_target_dir_preserving_deterministic_extension_id() {
        let tmp = TempDir::new().unwrap();
        let src_v1 = tmp.path().join("src-v1");
        let src_v2 = tmp.path().join("src-v2");
        let target = tmp.path().join("managed").join("chrome");
        write_valid_mv3_bundle(&src_v1, "0.4.1");
        write_valid_mv3_bundle(&src_v2, "0.4.2");
        fs::write(src_v2.join("tab-bridge.js"), b"// new bridge").unwrap();

        let (_tx1, staged1, _) = stage_from_source_dir(&src_v1, tmp.path()).unwrap();
        apply_staged_extension_dir(&staged1, &target).unwrap();
        let id_v1 = compute_unpacked_extension_id(&target);
        assert_eq!(read_installed_version(&target).as_deref(), Some("0.4.1"));

        let (_tx2, staged2, _) = stage_from_source_dir(&src_v2, tmp.path()).unwrap();
        apply_staged_extension_dir(&staged2, &target).unwrap();
        let id_v2 = compute_unpacked_extension_id(&target);
        assert_eq!(id_v1, id_v2);
        assert_eq!(read_installed_version(&target).as_deref(), Some("0.4.2"));
        assert!(target.join("tab-bridge.js").is_file());
    }

    #[test]
    fn cli_flag_allowlist_accepts_browser_extension_update_flags() {
        let flags: Vec<String> = [
            "update",
            "--browser",
            "chrome",
            "--apply",
            "--source-dir",
            "C:\\ext",
            "--target-dir",
            "C:\\managed",
            "--register-native-host",
        ]
        .into_iter()
        .map(str::to_owned)
        .collect();
        crate::cli_args::reject_unknown_flags("browser-extension", &flags).unwrap();
    }
}
