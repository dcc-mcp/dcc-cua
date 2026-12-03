//! Unified `$DCC_CUA_HOME/config.json` CLI management (`dcc-cua config`).
//!
//! Subcommands:
//! - `dcc-cua config show [--config <PATH>]` — inspect effective layered config + provenance
//! - `dcc-cua config init [--force] [--config <PATH>]` — initialize `$DCC_CUA_HOME/config.json` & `skins/`
//! - `dcc-cua config set [--skin <ID>] [--companion auto|always|off] [--cursor-scale <F>] [--font-scale <F>] [--dock <MODE>] [--cursor-style <STYLE>] [--lod <LOD>] [--adaptive-resolution | --no-adaptive-resolution] [--reference-height <PX>] [--add-skin-dir <DIR>] [--add-codex-dir <DIR>]`
//! - `dcc-cua config skins [--skin-dir <DIR>] [--codex-pet-dir <DIR>]` — list all discoverable presets, custom skins & Codex pets

use std::path::PathBuf;

use dcc_cua_indicator::swarm_cursors::{
    CliConfigOverrides, default_home_config_path, discover_available_skins,
    parse_companion_mode_str, resolve_cua_config, resolve_skin_from_config, write_config_file,
};
use dcc_cua_protocol::swarm_cursors::{
    DEFAULT_REFERENCE_HEIGHT, SWARM_CONFIG_SCHEMA, SwarmCompanionMode, SwarmCuaConfig,
    SwarmCursorLod, SwarmCursorStyle, SwarmDockMode,
};
use serde_json::json;

use crate::cli_args::{flag_value, flag_values, has_flag};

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
        "skins" | "list-skins" => list_skins(rest),
        other => Err(format!(
            "unknown `dcc-cua config` subcommand '{other}'; expected one of: show, init, set, skins"
        )
        .into()),
    }
}

pub(crate) fn parse_cli_config_overrides(
    flags: &[String],
) -> Result<CliConfigOverrides, Box<dyn std::error::Error>> {
    let config_path = flag_value(flags, "--config").map(PathBuf::from);
    let skin = flag_value(flags, "--skin");
    let skin_dirs = flag_values(flags, "--skin-dir")
        .into_iter()
        .map(PathBuf::from)
        .collect();
    let codex_pet_dirs = flag_values(flags, "--codex-pet-dir")
        .into_iter()
        .map(PathBuf::from)
        .collect();
    let cursor_style = match flag_value(flags, "--cursor-style").as_deref() {
        None => None,
        Some("voxy") => Some(SwarmCursorStyle::Voxy),
        Some("hexie") => Some(SwarmCursorStyle::Hexie),
        Some("nody") => Some(SwarmCursorStyle::Nody),
        Some("goop") => Some(SwarmCursorStyle::Goop),
        Some("classic") => Some(SwarmCursorStyle::Classic),
        Some(other) => return Err(format!("invalid --cursor-style value: {other}").into()),
    };
    let dock = match flag_value(flags, "--dock").as_deref() {
        None => None,
        Some("frame") => Some(SwarmDockMode::Frame),
        Some("off") => Some(SwarmDockMode::Off),
        Some("hud") => Some(SwarmDockMode::Hud),
        Some("feed") => Some(SwarmDockMode::Feed),
        Some(other) => return Err(format!("invalid --dock value: {other}").into()),
    };
    let lod = match flag_value(flags, "--lod").as_deref() {
        None => None,
        Some("auto") => Some(SwarmCursorLod::Auto),
        Some("full") => Some(SwarmCursorLod::Full),
        Some("compact") => Some(SwarmCursorLod::Compact),
        Some("hive") => Some(SwarmCursorLod::Hive),
        Some(other) => return Err(format!("invalid --lod value: {other}").into()),
    };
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
    let hud_title = flag_value(flags, "--hud-title");
    let companion_mode = match flag_value(flags, "--companion") {
        None => None,
        Some(raw) => Some(parse_companion_mode_str(&raw).ok_or_else(|| {
            format!("invalid --companion value: {raw}; expected auto, always, or off")
        })?),
    };

    Ok(CliConfigOverrides {
        config_path,
        skin,
        skin_dirs,
        codex_pet_dirs,
        cursor_style,
        dock,
        lod,
        cursor_scale,
        font_scale,
        adaptive_resolution,
        reference_height,
        hud_title,
        companion_mode,
    })
}

fn show(flags: &[String]) -> Result<(), Box<dyn std::error::Error>> {
    let overrides = parse_cli_config_overrides(flags)?;
    let resolved = resolve_cua_config(&overrides)?;
    let (skin, skin_source, _) = resolve_skin_from_config(&resolved)?;
    let report = json!({
        "schema": SWARM_CONFIG_SCHEMA,
        "home_dir": resolved.home_dir,
        "home_config_path": resolved.home_config_path,
        "workspace_config_path": resolved.workspace_config_path,
        "explicit_config_path": resolved.explicit_config_path,
        "effective": resolved.effective,
        "resolved_skin": {
            "id": skin.id,
            "name": skin.name,
            "body_shape": skin.body_shape,
            "source": skin_source,
        },
        "skin_search_paths": resolved.skin_search_paths,
        "codex_pet_paths": resolved.codex_pet_paths,
        "sources": resolved.sources,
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
        default_skin: Some("voxy".to_owned()),
        skin_search_paths: Vec::new(),
        codex_pet_paths: Vec::new(),
        cursor_style: Some(SwarmCursorStyle::Voxy),
        dock: Some(SwarmDockMode::Frame),
        lod: Some(SwarmCursorLod::Auto),
        cursor_scale: Some(1.0),
        font_scale: Some(1.0),
        adaptive_resolution: Some(true),
        reference_height: Some(DEFAULT_REFERENCE_HEIGHT),
        hud_title: None,
        companion_mode: Some(SwarmCompanionMode::Auto),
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

    if let Some(skin) = overrides.skin {
        current.default_skin = Some(skin);
    }
    if let Some(style) = overrides.cursor_style {
        current.cursor_style = Some(style);
    }
    if let Some(dock) = overrides.dock {
        current.dock = Some(dock);
    }
    if let Some(lod) = overrides.lod {
        current.lod = Some(lod);
    }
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
    if let Some(title) = overrides.hud_title {
        current.hud_title = Some(title);
    }
    if let Some(mode) = overrides.companion_mode {
        current.companion_mode = Some(mode);
    }
    for dir in flag_values(flags, "--add-skin-dir") {
        let trimmed = dir.trim().to_owned();
        if !trimmed.is_empty()
            && !current
                .skin_search_paths
                .iter()
                .any(|p| p.eq_ignore_ascii_case(&trimmed))
        {
            current.skin_search_paths.push(trimmed);
        }
    }
    for dir in flag_values(flags, "--add-codex-dir") {
        let trimmed = dir.trim().to_owned();
        if !trimmed.is_empty()
            && !current
                .codex_pet_paths
                .iter()
                .any(|p| p.eq_ignore_ascii_case(&trimmed))
        {
            current.codex_pet_paths.push(trimmed);
        }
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

fn list_skins(flags: &[String]) -> Result<(), Box<dyn std::error::Error>> {
    let overrides = parse_cli_config_overrides(flags)?;
    let resolved = resolve_cua_config(&overrides)?;
    let skins = discover_available_skins(&resolved);
    let out = json!({
        "count": skins.len(),
        "skin_search_paths": resolved.skin_search_paths,
        "codex_pet_paths": resolved.codex_pet_paths,
        "skins": skins,
    });
    stdoutln!("{}", serde_json::to_string_pretty(&out)?);
    Ok(())
}
