//! An update notice is a hint. Only a newly discovered official bundle may
//! enter the installer, and only the managed copy can replace itself.
use std::fs::{self, File};
use std::io::{self, Read};
use std::path::{Path, PathBuf};

use super::{
    backup, bounded_executable, companion_binary_names, install_release, policy, release_candidate,
    sha256_file, sku, update_entry_name,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Outcome {
    Installed,
    InstalledWithWarnings,
    Deferred,
    Failed,
    Unmanaged,
}

fn default_root() -> Option<PathBuf> {
    #[cfg(windows)]
    return std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .map(|p| p.join("dcc-mcp").join("bin"));
    #[cfg(not(windows))]
    crate::cua_config::user_home_dir().map(|p| p.join(".local").join("bin"))
}

fn managed(executable: &Path, default: Option<&Path>) -> bool {
    let Some(root) = executable.parent() else {
        return false;
    };
    if update_entry_name(executable).is_err() || bounded_executable(executable).is_err() {
        return false;
    }
    if default.is_some_and(|p| p == root || fs::canonicalize(p).is_ok_and(|p| p == root)) {
        return true;
    }
    // An installer receipt may predate a self-update. Only its product and
    // location identify the installation. Never trust a receipt for a version,
    // URL, path to another binary, or permission to update.
    let receipt = root.join(super::receipt::NAME);
    if !sku::existing_file(&receipt).unwrap_or(false) {
        return false;
    }
    let Ok(file) = File::open(receipt) else {
        return false;
    };
    serde_json::from_reader::<_, serde_json::Value>(file.take(1024 * 1024))
        .is_ok_and(|r| r["name"] == "dcc-cua" && r["schema_version"] == 1)
}

pub(crate) fn managed_executable() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    managed(&exe, default_root().as_deref()).then_some(exe)
}

fn eligible(home: &Path, current: &str, latest: &str) -> bool {
    policy::version_status(policy::effective_policy_in(home), current, latest)
        .is_some_and(|(_, _, automatic)| automatic)
}

fn shared_lock(root: &Path) -> io::Result<File> {
    let file = super::open_installation_lock(root)?;
    file.try_lock_shared().map_err(io::Error::from)?;
    Ok(file)
}

/// A task must not launch a companion from a different runtime generation.
/// An idle MCP connection holds no lease. OS cleanup also covers abrupt exit.
pub(crate) fn activity() -> Result<Option<File>, String> {
    let Some(exe) = managed_executable() else {
        return Ok(None);
    };
    let Some(root) = exe.parent() else {
        return Ok(None);
    };
    match shared_lock(root) {
        Ok(file) => Ok(Some(file)),
        Err(e) if e.kind() == io::ErrorKind::WouldBlock => Err(
            "dcc-cua is installing a runtime update. Reconnect before starting the task.".into(),
        ),
        // A read-only installation remains usable and cannot update itself.
        Err(e) if e.kind() == io::ErrorKind::PermissionDenied => Ok(None),
        Err(e) => Err(format!("cannot establish dcc-cua runtime lease: {e}")),
    }
}

pub(super) struct Authorization<'a> {
    home: &'a Path,
    running: &'a str,
    target: &'a str,
    original_sha256: String,
}

impl Authorization<'_> {
    pub(super) fn revalidate(&self, exe: &Path) -> io::Result<()> {
        if !eligible(self.home, self.running, self.target)
            || self.original_sha256 != sha256_file(exe)?
        {
            return Err(io::Error::other(
                "update consent or installed executable changed during download",
            ));
        }
        Ok(())
    }

    pub(super) fn validate_stage(&self, staged: &Path) -> io::Result<()> {
        for name in companion_binary_names() {
            bounded_executable(&staged.join(name))?;
        }
        bounded_executable(&staged.join(sku::SKILL_PREFIX).join("SKILL.md"))
    }
}

/// Invoked only by the detached worker, never in the MCP request thread.
pub(crate) fn apply(home: &Path, latest: &str) -> Option<Outcome> {
    let running = env!("CARGO_PKG_VERSION");
    if !eligible(home, running, latest) {
        return None;
    }
    let Some(exe) = managed_executable() else {
        return Some(Outcome::Unmanaged);
    };
    let root = exe.parent()?;
    // Never hold the installation lock during network I/O.
    if super::lock_installation(root).is_err() {
        return Some(Outcome::Deferred);
    }
    let Ok(original_sha256) = sha256_file(&exe) else {
        return Some(Outcome::Failed);
    };
    let auth = Authorization {
        home,
        running,
        target: latest,
        original_sha256,
    };
    let release = release_candidate(latest, self_update::get_target());
    let [archive, checksum] = release.assets.as_slice() else {
        return Some(Outcome::Failed);
    };
    let versions = backup::ReleaseVersions {
        running,
        target: latest,
    };
    match install_release(&exe, archive, checksum, versions, Some(&auth)) {
        Ok(report) => {
            let notes = crate::browser_extension::sync_existing_managed_extensions(&exe);
            Some(if report.report().is_ok() && notes.is_empty() {
                Outcome::Installed
            } else {
                Outcome::InstalledWithWarnings
            })
        }
        Err(_) if super::lock_installation(root).is_err() => Some(Outcome::Deferred),
        Err(_) => Some(Outcome::Failed),
    }
}
