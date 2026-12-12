//! Unified `$DCC_CUA_HOME/config.json` CLI management (`dcc-cua config`).
//!
//! Overlay presentation and companion skins are now managed by `dcc-buddy`.
//! Subcommands:
//! - `dcc-cua config show [--config <PATH>]` — inspect effective config + provenance
//! - `dcc-cua config init [--force] [--config <PATH>]` — initialize `$DCC_CUA_HOME/config.json`
//! - `dcc-cua config set [--cursor-scale <F>] [--font-scale <F>] [--adaptive-resolution | --no-adaptive-resolution] [--reference-height <PX>]`

use std::path::{Path, PathBuf};

use dcc_cua_protocol::swarm_cursors::{
    DEFAULT_REFERENCE_HEIGHT, SWARM_CONFIG_SCHEMA, SwarmCuaConfig, SwarmPerformanceTier,
};
use serde_json::json;

use crate::cli_args::{flag_value, has_flag};

pub(crate) fn run(flags: &[String]) -> Result<(), Box<dyn std::error::Error>> {
    let sub = flags
        .first()
        .filter(|arg| !arg.starts_with('-'))
        .map(String::as_str)
        .unwrap_or("show");
    let rest = if flags.first().is_some_and(|arg| !arg.starts_with('-')) {
        &flags[1..]
    } else {
        flags
    };

    match sub {
        "show" => show(rest),
        "init" => init(rest),
        "set" => set(rest),
        other => Err(format!(
            "unknown `dcc-cua config` subcommand '{other}'; expected one of: show, init, set"
        )
        .into()),
    }
}

struct CliConfigOverrides {
    config_path: Option<PathBuf>,
    cursor_scale: Option<f32>,
    font_scale: Option<f32>,
    adaptive_resolution: Option<bool>,
    reference_height: Option<u32>,
    performance_tier: Option<SwarmPerformanceTier>,
    max_fps: Option<u16>,
}

fn parse_performance_tier(raw: &str) -> Result<SwarmPerformanceTier, String> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "auto" => Ok(SwarmPerformanceTier::Auto),
        "full" => Ok(SwarmPerformanceTier::Full),
        "balanced" => Ok(SwarmPerformanceTier::Balanced),
        "lite" => Ok(SwarmPerformanceTier::Lite),
        "reduced" => Ok(SwarmPerformanceTier::Reduced),
        _ => Err(format!(
            "invalid --performance-tier value: {raw} (expected auto|full|balanced|lite|reduced)"
        )),
    }
}

fn parse_cli_config_overrides(
    flags: &[String],
) -> Result<CliConfigOverrides, Box<dyn std::error::Error>> {
    let config_path = flag_value(flags, "--config").map(PathBuf::from);
    let cursor_scale = match flag_value(flags, "--cursor-scale") {
        None => None,
        Some(raw) => Some(
            raw.trim()
                .parse::<f32>()
                .map_err(|_| format!("invalid --cursor-scale value: {raw}"))?,
        ),
    };
    let font_scale = match flag_value(flags, "--font-scale") {
        None => None,
        Some(raw) => Some(
            raw.trim()
                .parse::<f32>()
                .map_err(|_| format!("invalid --font-scale value: {raw}"))?,
        ),
    };
    let adaptive_resolution = if has_flag(flags, "--no-adaptive-resolution") {
        Some(false)
    } else if has_flag(flags, "--adaptive-resolution") {
        Some(true)
    } else {
        None
    };
    let reference_height = match flag_value(flags, "--reference-height") {
        None => None,
        Some(raw) => Some(
            raw.trim()
                .parse::<u32>()
                .map_err(|_| format!("invalid --reference-height value: {raw}"))?,
        ),
    };
    let performance_tier = match flag_value(flags, "--performance-tier") {
        None => None,
        Some(raw) => Some(parse_performance_tier(&raw)?),
    };
    let max_fps = match flag_value(flags, "--max-fps") {
        None => None,
        Some(raw) => Some(
            raw.trim()
                .parse::<u16>()
                .map_err(|_| format!("invalid --max-fps value: {raw}"))?,
        ),
    };

    Ok(CliConfigOverrides {
        config_path,
        cursor_scale,
        font_scale,
        adaptive_resolution,
        reference_height,
        performance_tier,
        max_fps,
    })
}

pub(crate) fn default_home_dir() -> Option<PathBuf> {
    if let Some(explicit) = std::env::var_os("DCC_CUA_HOME").filter(|v| !v.is_empty()) {
        return Some(PathBuf::from(explicit));
    }
    user_home_dir().map(|dir| dir.join(".dcc-cua"))
}

pub(crate) fn user_home_dir() -> Option<PathBuf> {
    #[cfg(windows)]
    return std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map(PathBuf::from);

    #[cfg(not(windows))]
    std::env::var_os("HOME").map(PathBuf::from)
}

fn default_home_config_path() -> Option<PathBuf> {
    default_home_dir().map(|dir| dir.join("config.json"))
}

fn write_config_file(
    path: &Path,
    config: &SwarmCuaConfig,
) -> Result<(), Box<dyn std::error::Error>> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let body = serde_json::to_string_pretty(config)?;
    std::fs::write(path, format!("{body}\n"))?;
    Ok(())
}

fn show(flags: &[String]) -> Result<(), Box<dyn std::error::Error>> {
    let overrides = parse_cli_config_overrides(flags)?;
    let home_dir = default_home_dir();
    let home_config_path = default_home_config_path();
    let explicit_config_path = overrides.config_path;
    let active_path = explicit_config_path
        .clone()
        .or_else(|| home_config_path.clone());
    let mut effective = if let Some(path) = active_path.as_ref().filter(|p| p.is_file()) {
        let raw = std::fs::read_to_string(path)?;
        SwarmCuaConfig::from_json_str(&raw)?
    } else {
        SwarmCuaConfig::default()
    };
    if let Some(cs) = overrides.cursor_scale {
        effective.cursor_scale = Some(cs);
    }
    if let Some(fs) = overrides.font_scale {
        effective.font_scale = Some(fs);
    }
    if let Some(ar) = overrides.adaptive_resolution {
        effective.adaptive_resolution = Some(ar);
    }
    if let Some(rh) = overrides.reference_height {
        effective.reference_height = Some(rh);
    }
    if let Some(tier) = overrides.performance_tier {
        effective.performance_tier = Some(tier);
    }
    if let Some(fps) = overrides.max_fps {
        effective.max_fps = Some(fps);
    }
    effective = effective.normalized();
    let report = json!({
        "schema": SWARM_CONFIG_SCHEMA,
        "managed_by": "dcc-buddy",
        "home_dir": home_dir,
        "home_config_path": home_config_path,
        "explicit_config_path": explicit_config_path,
        "effective": effective,
    });
    stdoutln!("{}", serde_json::to_string_pretty(&report)?);
    Ok(())
}

fn target_config_path(flags: &[String]) -> Result<PathBuf, Box<dyn std::error::Error>> {
    if let Some(explicit) = flag_value(flags, "--config") {
        return Ok(PathBuf::from(explicit));
    }
    default_home_config_path().ok_or_else(|| "cannot resolve DCC_CUA_HOME config path".into())
}

fn init(flags: &[String]) -> Result<(), Box<dyn std::error::Error>> {
    let path = target_config_path(flags)?;
    if path.is_file() && !has_flag(flags, "--force") {
        let out = json!({
            "ok": true,
            "created": false,
            "path": path,
            "note": "config already exists; pass --force to overwrite",
        });
        stdoutln!("{}", serde_json::to_string_pretty(&out)?);
        return Ok(());
    }
    let starter = SwarmCuaConfig {
        schema: SWARM_CONFIG_SCHEMA.to_owned(),
        cursor_scale: Some(1.0),
        font_scale: Some(1.0),
        adaptive_resolution: Some(true),
        reference_height: Some(DEFAULT_REFERENCE_HEIGHT),
        ..SwarmCuaConfig::default()
    };
    write_config_file(&path, &starter)?;
    let out = json!({
        "ok": true,
        "created": true,
        "path": path,
        "config": starter,
    });
    stdoutln!("{}", serde_json::to_string_pretty(&out)?);
    Ok(())
}

fn set(flags: &[String]) -> Result<(), Box<dyn std::error::Error>> {
    let path = target_config_path(flags)?;
    let overrides = parse_cli_config_overrides(flags)?;
    let mut current = if path.is_file() {
        let raw = std::fs::read_to_string(&path)?;
        SwarmCuaConfig::from_json_str(&raw)?
    } else {
        SwarmCuaConfig::default()
    };

    if let Some(cs) = overrides.cursor_scale {
        current.cursor_scale = Some(cs);
    }
    if let Some(fs) = overrides.font_scale {
        current.font_scale = Some(fs);
    }
    if let Some(ar) = overrides.adaptive_resolution {
        current.adaptive_resolution = Some(ar);
    }
    if let Some(rh) = overrides.reference_height {
        current.reference_height = Some(rh);
    }
    if let Some(tier) = overrides.performance_tier {
        current.performance_tier = Some(tier);
    }
    if let Some(fps) = overrides.max_fps {
        current.max_fps = Some(fps);
    }

    current = current.normalized();
    write_config_file(&path, &current)?;
    let out = json!({
        "ok": true,
        "path": path,
        "config": current,
    });
    stdoutln!("{}", serde_json::to_string_pretty(&out)?);
    Ok(())
}
