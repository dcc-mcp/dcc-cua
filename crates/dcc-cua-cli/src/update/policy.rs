//! Persistent `dcc-mcp-update-policy/v1` state and same-major upgrade guard.

use std::fmt;
use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::str::FromStr;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{UpdateResult, sku};
use crate::cua_config;

pub(crate) const POLICY_SCHEMA: &str = "dcc-mcp-update-policy/v1";
pub(crate) const POLICY_SCHEMA_VERSION: u32 = 1;
pub(crate) const POLICY_FILE_NAME: &str = "update-policy.json";
pub(crate) const UPDATE_COMMAND: &str = "dcc-cua update apply";
pub(crate) const POLICY_COMMAND: &str = "dcc-cua update policy set auto --yes";
const POLICY_MAX_BYTES: u64 = 16 * 1024;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum UpdatePolicy {
    #[default]
    Ask,
    Auto,
    Off,
}

impl UpdatePolicy {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::Ask => "ask",
            Self::Auto => "auto",
            Self::Off => "off",
        }
    }
}

impl fmt::Display for UpdatePolicy {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

impl FromStr for UpdatePolicy {
    type Err = String;

    fn from_str(raw: &str) -> Result<Self, Self::Err> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "ask" => Ok(Self::Ask),
            "auto" => Ok(Self::Auto),
            "off" => Ok(Self::Off),
            other => Err(format!(
                "invalid update policy '{other}'; expected one of: ask, auto, off"
            )),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct UpdatePolicyRecord {
    pub(crate) schema_version: u32,
    pub(crate) policy: UpdatePolicy,
    pub(crate) updated_at: u64,
}

pub(crate) fn policy_path(home: &Path) -> PathBuf {
    home.join(POLICY_FILE_NAME)
}

pub(crate) fn now_unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

pub(crate) fn read_record_in(home: &Path) -> UpdateResult<Option<UpdatePolicyRecord>> {
    let path = policy_path(home);
    if !sku::existing_file(&path)? {
        return Ok(None);
    }
    let mut bytes = Vec::new();
    File::open(&path)?
        .take(POLICY_MAX_BYTES)
        .read_to_end(&mut bytes)?;
    let record: UpdatePolicyRecord = serde_json::from_slice(&bytes)?;
    if record.schema_version != POLICY_SCHEMA_VERSION {
        return Err(format!(
            "unsupported {POLICY_FILE_NAME} schema_version {}; expected {POLICY_SCHEMA_VERSION}",
            record.schema_version
        )
        .into());
    }
    Ok(Some(record))
}

pub(crate) fn effective_policy_in(home: &Path) -> UpdatePolicy {
    match read_record_in(home) {
        Ok(Some(record)) => record.policy,
        Ok(None) | Err(_) => UpdatePolicy::Ask,
    }
}

pub(crate) fn effective_policy() -> UpdatePolicy {
    cua_config::default_home_dir()
        .map(|home| effective_policy_in(&home))
        .unwrap_or_default()
}

pub(crate) fn write_record_in(
    home: &Path,
    policy: UpdatePolicy,
    updated_at: u64,
) -> UpdateResult<UpdatePolicyRecord> {
    fs::create_dir_all(home)?;
    let path = policy_path(home);
    let _ = sku::existing_file(&path)?;
    let record = UpdatePolicyRecord {
        schema_version: POLICY_SCHEMA_VERSION,
        policy,
        updated_at,
    };
    let mut body = serde_json::to_string_pretty(&record)?;
    body.push('\n');
    let staging = self_update::TempDir::new_in(home)?;
    let staged_path = staging.path().join(POLICY_FILE_NAME);
    fs::write(&staged_path, body)?;
    fs::rename(&staged_path, &path)?;
    Ok(record)
}

pub(crate) fn parse_version(raw: &str) -> Option<semver::Version> {
    let trimmed = raw.trim();
    let normalized = trimmed
        .strip_prefix('v')
        .or_else(|| trimmed.strip_prefix('V'))
        .unwrap_or(trimmed);
    semver::Version::parse(normalized).ok()
}

/// Only non-prerelease upgrades within the same major version are eligible for
/// automatic updates; major upgrades and prereleases drop back to `ask`.
pub(crate) fn is_auto_eligible(current: &semver::Version, latest: &semver::Version) -> bool {
    latest.cmp_precedence(current).is_gt() && latest.major == current.major && latest.pre.is_empty()
}

pub(crate) fn version_status(
    policy: UpdatePolicy,
    current: &str,
    latest: &str,
) -> Option<(bool, bool, bool)> {
    let current = parse_version(current)?;
    let latest = parse_version(latest)?;
    let update_available = latest.cmp_precedence(&current).is_gt();
    let same_major = latest.major == current.major;
    let auto_eligible = policy == UpdatePolicy::Auto && is_auto_eligible(&current, &latest);
    Some((update_available, same_major, auto_eligible))
}

pub(crate) fn run(flags: &[String]) -> UpdateResult<()> {
    let home = cua_config::default_home_dir()
        .ok_or("cannot resolve DCC_CUA_HOME for update-policy.json")?;
    let report = run_in(&home, flags, now_unix_secs())?;
    stdoutln!("{}", serde_json::to_string_pretty(&report)?);
    Ok(())
}

pub(crate) fn run_in(home: &Path, flags: &[String], now: u64) -> UpdateResult<Value> {
    let sub = flags.first().map(String::as_str).unwrap_or("show");
    match sub {
        "show" => {
            if flags.len() > 1 {
                return Err("usage: dcc-cua update policy show".into());
            }
            let record = read_record_in(home)?;
            let path = policy_path(home);
            Ok(json!({
                "schema": POLICY_SCHEMA,
                "schema_version": POLICY_SCHEMA_VERSION,
                "policy": record.as_ref().map(|item| item.policy).unwrap_or_default(),
                "updated_at": record.as_ref().map(|item| item.updated_at),
                "persisted": record.is_some(),
                "path": path,
            }))
        }
        "set" => {
            let mut has_yes = false;
            let mut positional = Vec::new();
            for argument in &flags[1..] {
                if argument == "--yes" {
                    has_yes = true;
                } else if argument.starts_with('-') {
                    return Err(format!(
                        "unsupported flag '{argument}' for `dcc-cua update policy set`; only --yes is accepted"
                    )
                    .into());
                } else {
                    positional.push(argument.as_str());
                }
            }
            let [raw_policy] = positional.as_slice() else {
                return Err("usage: dcc-cua update policy set <ask|auto|off> [--yes]".into());
            };
            let target_policy = raw_policy.parse::<UpdatePolicy>()?;
            if target_policy == UpdatePolicy::Auto && !has_yes {
                return Err(
                    "setting update policy to 'auto' requires --yes to authorize automatic same-major updates"
                        .into(),
                );
            }
            let record = write_record_in(home, target_policy, now)?;
            Ok(json!({
                "ok": true,
                "schema": POLICY_SCHEMA,
                "schema_version": POLICY_SCHEMA_VERSION,
                "policy": record.policy,
                "updated_at": record.updated_at,
                "path": policy_path(home),
            }))
        }
        other => Err(format!(
            "unknown `dcc-cua update policy` subcommand '{other}'; expected `show` or `set <ask|auto|off> [--yes]`"
        )
        .into()),
    }
}

#[cfg(test)]
mod tests;
