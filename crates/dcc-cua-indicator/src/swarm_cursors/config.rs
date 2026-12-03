//! Industry-standard layered configuration, skin search paths, and 1K/2K/4K
//! resolution-adaptive scaling for DCC-CUA Swarm Cursors.
//!
//! Precedence (highest -> lowest):
//! 1. CLI flags (`--skin`, `--skin-dir`, `--cursor-scale`, `--font-scale`, ...)
//! 2. Environment variables (`DCC_CUA_HOME`, `DCC_CUA_CONFIG`, `DCC_CUA_SKIN*`,
//!    `DCC_CUA_SKIN_PATHS`, `DCC_CUA_CODEX_PETS_DIR`, `DCC_CUA_CURSOR_SCALE`,
//!    `DCC_CUA_FONT_SCALE`, `DCC_CUA_ADAPTIVE_RESOLUTION`, `DCC_CUA_REFERENCE_HEIGHT`,
//!    `DCC_CUA_DOCK`, `DCC_CUA_CURSOR_STYLE`)
//! 3. Workspace config (`.dcc-mcp/cua-config.json`, `.dcc-mcp/cua-skin.json`)
//! 4. User Home config (`$DCC_CUA_HOME/config.json`, default `~/.dcc-cua/config.json`,
//!    plus legacy fallback `~/.dcc-mcp/cua-skin.json`)
//! 5. Built-in defaults (Voxy skin, `--dock frame`, `1.0x` scale, adaptive resolution on)

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use dcc_cua_protocol::swarm_cursors::{
    DEFAULT_REFERENCE_HEIGHT, MAX_CURSOR_SCALE, MAX_FONT_SCALE, MAX_REFERENCE_HEIGHT,
    MIN_CURSOR_SCALE, MIN_FONT_SCALE, MIN_REFERENCE_HEIGHT, SwarmCuaConfig, SwarmCursorLod,
    SwarmCursorStyle, SwarmDockMode, SwarmSkinSpec,
};
use serde::Serialize;

use super::sprites;

/// CLI flag overrides passed into [`resolve_cua_config`].
#[derive(Debug, Clone, Default)]
pub struct CliConfigOverrides {
    pub config_path: Option<PathBuf>,
    pub skin: Option<String>,
    pub skin_dirs: Vec<PathBuf>,
    pub codex_pet_dirs: Vec<PathBuf>,
    pub cursor_style: Option<SwarmCursorStyle>,
    pub dock: Option<SwarmDockMode>,
    pub lod: Option<SwarmCursorLod>,
    pub cursor_scale: Option<f32>,
    pub font_scale: Option<f32>,
    pub adaptive_resolution: Option<bool>,
    pub reference_height: Option<u32>,
    pub hud_title: Option<String>,
}

/// Effective resolved configuration together with provenance and expanded search paths.
#[derive(Debug, Clone, Serialize)]
pub struct ResolvedCuaConfig {
    pub home_dir: Option<PathBuf>,
    pub home_config_path: Option<PathBuf>,
    pub workspace_config_path: Option<PathBuf>,
    pub explicit_config_path: Option<PathBuf>,
    pub effective: SwarmCuaConfig,
    pub skin_search_paths: Vec<PathBuf>,
    pub codex_pet_paths: Vec<PathBuf>,
    pub sources: BTreeMap<String, String>,
}

/// One discoverable skin or Codex pet entry returned by [`discover_available_skins`].
#[derive(Debug, Clone, Serialize)]
pub struct DiscoveredSkin {
    pub id: String,
    pub name: String,
    pub kind: String,
    pub source: String,
    pub path: Option<PathBuf>,
}

/// Computed DPI + resolution-adaptive scales for a live target window frame.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ResolvedOverlayScales {
    pub dpi_scale: f32,
    pub resolution_cursor_factor: f32,
    pub resolution_font_factor: f32,
    /// Chrome/margin/border scale (DPI × adaptive resolution).
    pub ui_scale: f32,
    /// Companion/cursor geometry & sprite scale (DPI × adaptive resolution × user `cursor_scale`).
    pub cursor_scale: f32,
    /// Label/pill/HUD typography scale (DPI × adaptive font factor × user `font_scale`).
    pub font_scale: f32,
}

/// Compute DPI-aware, 1K/2K/4K resolution-adaptive cursor and font scales without double-scaling OS DPI.
///
/// - `1080p @ 100% DPI` (logical height 1080): `resolution_cursor_factor = 1.00`, `resolution_font_factor = 1.00`
/// - `720p @ 100% DPI` (logical height 720): `~0.83x` cursor / `~0.86x` font (nimble on small displays)
/// - `1440p (2K) @ 100% DPI` (logical height 1440): `~1.14x` cursor / `~1.12x` font
/// - `2160p (4K) @ 100% DPI` (logical height 2160): `~1.37x` cursor / `~1.30x` font
/// - `2160p (4K) @ 200% OS DPI` (logical height 1080): `resolution_factor = 1.00`, total = `2.00x` (zero double-scaling!)
#[must_use]
pub fn compute_adaptive_scales(
    dpi: u32,
    width: i32,
    height: i32,
    user_cursor_scale: f32,
    user_font_scale: f32,
    adaptive_resolution: bool,
    reference_height: u32,
) -> ResolvedOverlayScales {
    let dpi_scale = (f32::from(dpi.clamp(96, 384) as u16) / 96.0).clamp(1.0, 4.0);
    let user_c = if user_cursor_scale.is_finite() {
        user_cursor_scale.clamp(MIN_CURSOR_SCALE, MAX_CURSOR_SCALE)
    } else {
        1.0
    };
    let user_f = if user_font_scale.is_finite() {
        user_font_scale.clamp(MIN_FONT_SCALE, MAX_FONT_SCALE)
    } else {
        1.0
    };
    let ref_h = reference_height.clamp(MIN_REFERENCE_HEIGHT, MAX_REFERENCE_HEIGHT) as f32;

    let (res_c, res_f) = if adaptive_resolution && width > 0 && height > 0 {
        let logical_h = (height as f32 / dpi_scale).max(240.0);
        let logical_w = (width as f32 / dpi_scale).max(320.0);
        // Clamp ultrawide / ultra-tall aspect outliers gracefully
        let eff_h = logical_h.min(logical_w * 0.72);
        let ratio = (eff_h / ref_h).clamp(0.35, 3.0);
        (
            ratio.powf(0.45).clamp(0.80, 1.65),
            ratio.powf(0.38).clamp(0.84, 1.55),
        )
    } else {
        (1.0, 1.0)
    };

    ResolvedOverlayScales {
        dpi_scale,
        resolution_cursor_factor: res_c,
        resolution_font_factor: res_f,
        ui_scale: (dpi_scale * res_c).clamp(0.78, 4.5),
        cursor_scale: (dpi_scale * res_c * user_c).clamp(0.55, 5.5),
        font_scale: (dpi_scale * res_f * user_f).clamp(0.72, 4.5),
    }
}

/// Resolve the user home directory (`USERPROFILE` on Windows, `HOME` on Unix).
#[must_use]
pub fn user_home_dir() -> Option<PathBuf> {
    std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" })
        .or_else(|| std::env::var_os("HOME"))
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
}

/// Resolve unified `DCC_CUA_HOME` directory (matching `profile_context` and `dcc-cua-profiles`):
/// `env::var_os("DCC_CUA_HOME")` -> fallback `~/.dcc-cua`.
#[must_use]
pub fn resolve_cua_home_dir() -> Option<PathBuf> {
    if let Some(raw) = std::env::var_os("DCC_CUA_HOME")
        && !raw.is_empty()
    {
        return Some(expand_tilde_path(Path::new(&raw)));
    }
    user_home_dir().map(|home| home.join(".dcc-cua"))
}

/// Default unified user config file path: `$DCC_CUA_HOME/config.json` (`~/.dcc-cua/config.json`).
#[must_use]
pub fn default_home_config_path() -> Option<PathBuf> {
    resolve_cua_home_dir().map(|dir| dir.join("config.json"))
}

/// Expand leading `~` or `~/` / `~\` against user home directory.
#[must_use]
pub fn expand_tilde_path(path: &Path) -> PathBuf {
    let raw = path.to_string_lossy();
    if raw == "~"
        && let Some(home) = user_home_dir()
    {
        return home;
    }
    if let Some(rest) = raw.strip_prefix("~/").or_else(|| raw.strip_prefix("~\\"))
        && let Some(home) = user_home_dir()
    {
        return home.join(rest);
    }
    path.to_path_buf()
}

fn push_unique_path(list: &mut Vec<PathBuf>, candidate: PathBuf) {
    let expanded = expand_tilde_path(&candidate);
    if expanded.as_os_str().is_empty() {
        return;
    }
    let key = expanded.to_string_lossy().to_ascii_lowercase();
    if !list
        .iter()
        .any(|p| p.to_string_lossy().to_ascii_lowercase() == key)
    {
        list.push(expanded);
    }
}

fn parse_env_path_list(var_name: &str) -> Vec<PathBuf> {
    let Some(raw) = std::env::var_os(var_name) else {
        return Vec::new();
    };
    if raw.is_empty() {
        return Vec::new();
    }
    std::env::split_paths(&raw)
        .filter(|p| !p.as_os_str().is_empty())
        .map(|p| expand_tilde_path(&p))
        .collect()
}

fn parse_bool_str(raw: &str) -> Option<bool> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "1" | "true" | "yes" | "on" => Some(true),
        "0" | "false" | "no" | "off" => Some(false),
        _ => None,
    }
}

fn parse_cursor_style_str(raw: &str) -> Option<SwarmCursorStyle> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "voxy" => Some(SwarmCursorStyle::Voxy),
        "hexie" => Some(SwarmCursorStyle::Hexie),
        "nody" => Some(SwarmCursorStyle::Nody),
        "goop" => Some(SwarmCursorStyle::Goop),
        "classic" => Some(SwarmCursorStyle::Classic),
        _ => None,
    }
}

fn parse_dock_mode_str(raw: &str) -> Option<SwarmDockMode> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "frame" => Some(SwarmDockMode::Frame),
        "off" => Some(SwarmDockMode::Off),
        "hud" => Some(SwarmDockMode::Hud),
        "feed" => Some(SwarmDockMode::Feed),
        _ => None,
    }
}

fn parse_lod_str(raw: &str) -> Option<SwarmCursorLod> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "auto" => Some(SwarmCursorLod::Auto),
        "full" => Some(SwarmCursorLod::Full),
        "compact" => Some(SwarmCursorLod::Compact),
        "hive" => Some(SwarmCursorLod::Hive),
        _ => None,
    }
}

fn load_config_file(path: &Path) -> Result<SwarmCuaConfig, String> {
    let raw = std::fs::read_to_string(path)
        .map_err(|err| format!("failed to read config '{}': {err}", path.display()))?;
    SwarmCuaConfig::from_json_str(&raw)
        .map_err(|err| format!("invalid config '{}': {err}", path.display()))
}

fn record_config_sources(
    sources: &mut BTreeMap<String, String>,
    cfg: &SwarmCuaConfig,
    label: &str,
) {
    if cfg.default_skin.is_some() {
        sources.insert("default_skin".to_owned(), label.to_owned());
    }
    if cfg.cursor_style.is_some() {
        sources.insert("cursor_style".to_owned(), label.to_owned());
    }
    if cfg.dock.is_some() {
        sources.insert("dock".to_owned(), label.to_owned());
    }
    if cfg.lod.is_some() {
        sources.insert("lod".to_owned(), label.to_owned());
    }
    if cfg.cursor_scale.is_some() {
        sources.insert("cursor_scale".to_owned(), label.to_owned());
    }
    if cfg.font_scale.is_some() {
        sources.insert("font_scale".to_owned(), label.to_owned());
    }
    if cfg.adaptive_resolution.is_some() {
        sources.insert("adaptive_resolution".to_owned(), label.to_owned());
    }
    if cfg.reference_height.is_some() {
        sources.insert("reference_height".to_owned(), label.to_owned());
    }
    if cfg.hud_title.is_some() {
        sources.insert("hud_title".to_owned(), label.to_owned());
    }
}

/// Resolve the full layered DCC-CUA configuration across built-in defaults,
/// `$DCC_CUA_HOME/config.json`, workspace `.dcc-mcp/cua-config.json`, `DCC_CUA_*`
/// environment variables, and explicit CLI overrides.
pub fn resolve_cua_config(overrides: &CliConfigOverrides) -> Result<ResolvedCuaConfig, String> {
    let home_dir = resolve_cua_home_dir();
    let home_cfg_path = home_dir.as_ref().map(|d| d.join("config.json"));
    let workspace_cfg_path = PathBuf::from(".dcc-mcp").join("cua-config.json");
    let explicit_cfg_path = overrides
        .config_path
        .clone()
        .or_else(|| {
            std::env::var_os("DCC_CUA_CONFIG")
                .filter(|v| !v.is_empty())
                .map(PathBuf::from)
        })
        .map(|p| expand_tilde_path(&p));

    let mut sources = BTreeMap::new();
    for key in [
        "default_skin",
        "cursor_style",
        "dock",
        "lod",
        "cursor_scale",
        "font_scale",
        "adaptive_resolution",
        "reference_height",
    ] {
        sources.insert(key.to_owned(), "default".to_owned());
    }

    // Layer 0: Built-in industry defaults
    let mut merged = SwarmCuaConfig {
        default_skin: None,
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
        ..SwarmCuaConfig::default()
    };

    // Layer 1: User Home config (`$DCC_CUA_HOME/config.json`, default `~/.dcc-cua/config.json`)
    let mut loaded_home_path = None;
    if let Some(ref hp) = home_cfg_path
        && hp.is_file()
    {
        let cfg = load_config_file(hp)?;
        let label = format!("home:{}", hp.display());
        record_config_sources(&mut sources, &cfg, &label);
        merged = merged.merge_overlay(cfg);
        loaded_home_path = Some(hp.clone());
    }

    // Layer 2: Workspace config (`.dcc-mcp/cua-config.json`)
    let mut loaded_workspace_path = None;
    if workspace_cfg_path.is_file() {
        let cfg = load_config_file(&workspace_cfg_path)?;
        let label = format!("workspace:{}", workspace_cfg_path.display());
        record_config_sources(&mut sources, &cfg, &label);
        merged = merged.merge_overlay(cfg);
        loaded_workspace_path = Some(workspace_cfg_path.clone());
    }

    // Layer 2b: Explicit config file (`--config` or `DCC_CUA_CONFIG`)
    if let Some(ref ep) = explicit_cfg_path {
        let cfg = load_config_file(ep)?;
        let label = format!("config:{}", ep.display());
        record_config_sources(&mut sources, &cfg, &label);
        merged = merged.merge_overlay(cfg);
    }

    // Layer 3: Environment variables (`DCC_CUA_*`)
    let mut env_layer = SwarmCuaConfig::default();
    if let Ok(v) = std::env::var("DCC_CUA_SKIN")
        && !v.trim().is_empty()
    {
        env_layer.default_skin = Some(v.trim().to_owned());
        sources.insert("default_skin".to_owned(), "env:DCC_CUA_SKIN".to_owned());
    }
    if let Ok(v) = std::env::var("DCC_CUA_SKIN_PATH")
        && !v.trim().is_empty()
    {
        env_layer.default_skin = Some(v.trim().to_owned());
        sources.insert("default_skin".to_owned(), "env:DCC_CUA_SKIN_PATH".to_owned());
    }
    if let Ok(v) = std::env::var("DCC_CUA_SKIN_JSON")
        && !v.trim().is_empty()
    {
        env_layer.default_skin = Some(v.trim().to_owned());
        sources.insert("default_skin".to_owned(), "env:DCC_CUA_SKIN_JSON".to_owned());
    }
    if let Ok(v) = std::env::var("DCC_CUA_CURSOR_STYLE")
        && let Some(style) = parse_cursor_style_str(&v)
    {
        env_layer.cursor_style = Some(style);
        sources.insert(
            "cursor_style".to_owned(),
            "env:DCC_CUA_CURSOR_STYLE".to_owned(),
        );
    }
    if let Ok(v) = std::env::var("DCC_CUA_DOCK")
        && let Some(dock) = parse_dock_mode_str(&v)
    {
        env_layer.dock = Some(dock);
        sources.insert("dock".to_owned(), "env:DCC_CUA_DOCK".to_owned());
    }
    if let Ok(v) = std::env::var("DCC_CUA_LOD")
        && let Some(lod) = parse_lod_str(&v)
    {
        env_layer.lod = Some(lod);
        sources.insert("lod".to_owned(), "env:DCC_CUA_LOD".to_owned());
    }
    if let Ok(v) = std::env::var("DCC_CUA_CURSOR_SCALE")
        && let Ok(parsed) = v.trim().parse::<f32>()
    {
        env_layer.cursor_scale = Some(parsed);
        sources.insert(
            "cursor_scale".to_owned(),
            "env:DCC_CUA_CURSOR_SCALE".to_owned(),
        );
    }
    if let Ok(v) = std::env::var("DCC_CUA_FONT_SCALE")
        && let Ok(parsed) = v.trim().parse::<f32>()
    {
        env_layer.font_scale = Some(parsed);
        sources.insert(
            "font_scale".to_owned(),
            "env:DCC_CUA_FONT_SCALE".to_owned(),
        );
    }
    if let Ok(v) = std::env::var("DCC_CUA_ADAPTIVE_RESOLUTION")
        && let Some(flag) = parse_bool_str(&v)
    {
        env_layer.adaptive_resolution = Some(flag);
        sources.insert(
            "adaptive_resolution".to_owned(),
            "env:DCC_CUA_ADAPTIVE_RESOLUTION".to_owned(),
        );
    }
    if let Ok(v) = std::env::var("DCC_CUA_REFERENCE_HEIGHT")
        && let Ok(h) = v.trim().parse::<u32>()
    {
        env_layer.reference_height = Some(h);
        sources.insert(
            "reference_height".to_owned(),
            "env:DCC_CUA_REFERENCE_HEIGHT".to_owned(),
        );
    }
    if let Ok(v) = std::env::var("DCC_CUA_HUD_TITLE")
        && !v.trim().is_empty()
    {
        env_layer.hud_title = Some(v);
        sources.insert("hud_title".to_owned(), "env:DCC_CUA_HUD_TITLE".to_owned());
    }
    merged = merged.merge_overlay(env_layer);

    // Layer 4: CLI flags (highest priority)
    let mut cli_layer = SwarmCuaConfig::default();
    if let Some(ref skin) = overrides.skin
        && !skin.trim().is_empty()
    {
        cli_layer.default_skin = Some(skin.trim().to_owned());
        sources.insert("default_skin".to_owned(), "cli:--skin".to_owned());
    }
    if let Some(style) = overrides.cursor_style {
        cli_layer.cursor_style = Some(style);
        sources.insert("cursor_style".to_owned(), "cli:--cursor-style".to_owned());
    }
    if let Some(dock) = overrides.dock {
        cli_layer.dock = Some(dock);
        sources.insert("dock".to_owned(), "cli:--dock".to_owned());
    }
    if let Some(lod) = overrides.lod {
        cli_layer.lod = Some(lod);
        sources.insert("lod".to_owned(), "cli:--lod".to_owned());
    }
    if let Some(cs) = overrides.cursor_scale {
        cli_layer.cursor_scale = Some(cs);
        sources.insert("cursor_scale".to_owned(), "cli:--cursor-scale".to_owned());
    }
    if let Some(fs) = overrides.font_scale {
        cli_layer.font_scale = Some(fs);
        sources.insert("font_scale".to_owned(), "cli:--font-scale".to_owned());
    }
    if let Some(ar) = overrides.adaptive_resolution {
        cli_layer.adaptive_resolution = Some(ar);
        sources.insert(
            "adaptive_resolution".to_owned(),
            "cli:--adaptive-resolution".to_owned(),
        );
    }
    if let Some(rh) = overrides.reference_height {
        cli_layer.reference_height = Some(rh);
        sources.insert(
            "reference_height".to_owned(),
            "cli:--reference-height".to_owned(),
        );
    }
    if let Some(ref title) = overrides.hud_title
        && !title.trim().is_empty()
    {
        cli_layer.hud_title = Some(title.clone());
        sources.insert("hud_title".to_owned(), "cli:--hud-title".to_owned());
    }
    merged = merged.merge_overlay(cli_layer);

    // Ordered skin search paths: CLI -> Env -> Config -> Workspace/Home/Bundled defaults
    let mut skin_search_paths = Vec::new();
    for dir in &overrides.skin_dirs {
        push_unique_path(&mut skin_search_paths, dir.clone());
    }
    for dir in parse_env_path_list("DCC_CUA_SKIN_PATHS") {
        push_unique_path(&mut skin_search_paths, dir);
    }
    for dir in parse_env_path_list("DCC_CUA_SKIN_DIRS") {
        push_unique_path(&mut skin_search_paths, dir);
    }
    for dir in &merged.skin_search_paths {
        push_unique_path(&mut skin_search_paths, PathBuf::from(dir));
    }
    push_unique_path(&mut skin_search_paths, PathBuf::from(".dcc-mcp").join("skins"));
    if let Some(ref h) = home_dir {
        push_unique_path(&mut skin_search_paths, h.join("skins"));
    }
    if let Some(uh) = user_home_dir() {
        push_unique_path(&mut skin_search_paths, uh.join(".dcc-mcp").join("skins"));
    }
    push_unique_path(&mut skin_search_paths, PathBuf::from("assets").join("skins"));

    // Ordered Codex Desktop Pet roots: CLI -> Env -> Config -> CODEX_HOME -> DCC_CUA_HOME -> ~/.codex/pets
    let mut codex_pet_paths = Vec::new();
    for dir in &overrides.codex_pet_dirs {
        push_unique_path(&mut codex_pet_paths, dir.clone());
    }
    for dir in parse_env_path_list("DCC_CUA_CODEX_PETS_DIR") {
        push_unique_path(&mut codex_pet_paths, dir);
    }
    for dir in &merged.codex_pet_paths {
        push_unique_path(&mut codex_pet_paths, PathBuf::from(dir));
    }
    if let Ok(codex_home) = std::env::var("CODEX_HOME")
        && !codex_home.trim().is_empty()
    {
        push_unique_path(
            &mut codex_pet_paths,
            PathBuf::from(codex_home.trim()).join("pets"),
        );
    }
    if let Some(ref h) = home_dir {
        push_unique_path(&mut codex_pet_paths, h.join("pets"));
    }
    if let Some(uh) = user_home_dir() {
        push_unique_path(&mut codex_pet_paths, uh.join(".codex").join("pets"));
    }

    Ok(ResolvedCuaConfig {
        home_dir,
        home_config_path: loaded_home_path.or(home_cfg_path),
        workspace_config_path: loaded_workspace_path,
        explicit_config_path: explicit_cfg_path,
        effective: merged,
        skin_search_paths,
        codex_pet_paths,
        sources,
    })
}

/// Resolve the active [`SwarmSkinSpec`] using the layered [`ResolvedCuaConfig`]
/// (returns `(skin, provenance_label, has_explicit_skin)`).
pub fn resolve_skin_from_config(
    resolved: &ResolvedCuaConfig,
) -> Result<(SwarmSkinSpec, String, bool), String> {
    // 1. CLI / Env / Config `default_skin`
    if let Some(spec) = resolved.effective.default_skin.as_deref() {
        let src = resolved
            .sources
            .get("default_skin")
            .cloned()
            .unwrap_or_else(|| "config".to_owned());
        let skin = load_skin_spec_with_paths(
            spec,
            &resolved.skin_search_paths,
            &resolved.codex_pet_paths,
        )?;
        return Ok((skin, src, true));
    }

    // 2. Legacy drop-in workspace skin file `.dcc-mcp/cua-skin.json`
    let ws_skin = PathBuf::from(".dcc-mcp").join("cua-skin.json");
    if ws_skin.is_file() {
        let skin = load_skin_file(&ws_skin)?;
        return Ok((skin, format!("workspace:{}", ws_skin.display()), true));
    }

    // 3. Drop-in home skin files (`$DCC_CUA_HOME/cua-skin.json` or `~/.dcc-mcp/cua-skin.json`)
    if let Some(ref home_dir) = resolved.home_dir {
        let home_skin = home_dir.join("cua-skin.json");
        if home_skin.is_file() {
            let skin = load_skin_file(&home_skin)?;
            return Ok((skin, format!("home:{}", home_skin.display()), true));
        }
    }
    if let Some(uh) = user_home_dir() {
        let legacy_home_skin = uh.join(".dcc-mcp").join("cua-skin.json");
        if legacy_home_skin.is_file() {
            let skin = load_skin_file(&legacy_home_skin)?;
            return Ok((skin, format!("home:{}", legacy_home_skin.display()), true));
        }
    }

    // 4. Built-in default: Voxy
    Ok((SwarmSkinSpec::voxy_default(), "default".to_owned(), false))
}

/// Load a skin pack from a preset alias, `codex:<pet-id>`, inline JSON,
/// explicit path, or skin slug searched across `skin_search_paths` & `codex_pet_paths`.
pub fn load_skin_spec_with_paths(
    spec: &str,
    skin_search_paths: &[PathBuf],
    codex_pet_paths: &[PathBuf],
) -> Result<SwarmSkinSpec, String> {
    let trimmed = spec.trim();
    if let Some(preset) = SwarmSkinSpec::from_preset_name(trimmed) {
        return Ok(preset);
    }
    if let Some(codex_id) = trimmed
        .strip_prefix("codex:")
        .or_else(|| trimmed.strip_prefix("CODEX:"))
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return load_codex_pet_from_roots(codex_id, codex_pet_paths, skin_search_paths);
    }
    if trimmed.starts_with('{') {
        return SwarmSkinSpec::from_json_str(trimmed);
    }

    let direct_path = expand_tilde_path(Path::new(trimmed));
    if direct_path.exists() {
        return load_skin_file(&direct_path);
    }

    // Search configured skin_search_paths by slug or `id`
    if !trimmed.contains("..") && !trimmed.contains('/') && !trimmed.contains('\\') {
        if let Some(found) = find_skin_in_search_paths(trimmed, skin_search_paths) {
            return load_skin_file(&found);
        }
        // Convenience fallback: allow bare Codex pet ID if installed under codex_pet_paths
        for root in codex_pet_paths {
            let pet_json = root.join(trimmed).join("pet.json");
            if pet_json.is_file() {
                return load_skin_file(&pet_json);
            }
        }
    }

    load_skin_file(&direct_path)
}

fn find_skin_in_search_paths(slug: &str, roots: &[PathBuf]) -> Option<PathBuf> {
    for root in roots {
        if !root.is_dir() {
            continue;
        }
        for rel in [
            format!("{slug}.skin.json"),
            format!("{slug}.json"),
            format!("{slug}/cua-skin.json"),
            format!("{slug}/pet.json"),
        ] {
            let cand = root.join(rel);
            if cand.is_file() {
                return Some(cand);
            }
        }
        // Fallback scan: match declared `"id"` inside `*.skin.json` in this search directory
        if let Ok(entries) = std::fs::read_dir(root) {
            for entry in entries.flatten() {
                let p = entry.path();
                if p.is_file()
                    && p.file_name()
                        .and_then(|n| n.to_str())
                        .is_some_and(|n| n.ends_with(".skin.json"))
                    && let Ok(text) = std::fs::read_to_string(&p)
                    && let Ok(val) = serde_json::from_str::<serde_json::Value>(&text)
                    && val
                        .get("id")
                        .and_then(|v| v.as_str())
                        .is_some_and(|id| id.eq_ignore_ascii_case(slug))
                {
                    return Some(p);
                }
            }
        }
    }
    None
}

fn load_codex_pet_from_roots(
    pet_id: &str,
    codex_roots: &[PathBuf],
    skin_roots: &[PathBuf],
) -> Result<SwarmSkinSpec, String> {
    if pet_id.contains("..") || pet_id.contains('/') || pet_id.contains('\\') || pet_id.contains(':')
    {
        return Err(format!("invalid Codex pet id '{pet_id}'"));
    }
    for root in codex_roots.iter().chain(skin_roots.iter()) {
        let candidate = root.join(pet_id).join("pet.json");
        if candidate.is_file() {
            return load_skin_file(&candidate);
        }
    }
    Err(format!(
        "Codex pet '{pet_id}' not found under {}",
        codex_roots
            .iter()
            .map(|p| p.display().to_string())
            .collect::<Vec<_>>()
            .join(", ")
    ))
}

pub(crate) fn load_skin_file(path: &Path) -> Result<SwarmSkinSpec, String> {
    let target = if path.is_dir() {
        let cua = path.join("cua-skin.json");
        let codex = path.join("pet.json");
        if cua.is_file() {
            cua
        } else if codex.is_file() {
            codex
        } else {
            return Err(format!(
                "directory '{}' contains neither cua-skin.json nor pet.json",
                path.display()
            ));
        }
    } else {
        path.to_path_buf()
    };
    let content = std::fs::read_to_string(&target)
        .map_err(|err| format!("failed to read skin file '{}': {err}", target.display()))?;
    if sprites::looks_like_codex_pet_json(&content) {
        return sprites::load_codex_pet_manifest(&target, &content);
    }
    let mut skin = SwarmSkinSpec::from_json_str(&content)?;
    if let Some(parent) = target.parent() {
        sprites::inline_relative_sprite_files(&mut skin, parent);
    }
    Ok(skin)
}

/// Discover all built-in presets, custom `.skin.json` packs across `skin_search_paths`,
/// and installed Codex pets across `codex_pet_paths`.
#[must_use]
pub fn discover_available_skins(resolved: &ResolvedCuaConfig) -> Vec<DiscoveredSkin> {
    let mut out = Vec::new();
    for (alias, label) in [
        ("voxy", "Voxy (DCC-MCP Default)"),
        ("mint", "Voxy Studio Mint"),
        ("ember", "Voxy Ember Forge"),
        ("violet", "Voxy Hyper Violet"),
        ("blueprint", "Voxy Blueprint Wire"),
        ("orb", "Orb Companion"),
        ("prism", "Prism FX"),
        ("hexie", "Hexie Protocol"),
        ("nody", "Nody Bezier"),
        ("goop", "Goop Classic"),
    ] {
        out.push(DiscoveredSkin {
            id: alias.to_owned(),
            name: label.to_owned(),
            kind: "builtin_preset".to_owned(),
            source: "builtin".to_owned(),
            path: None,
        });
    }

    for root in &resolved.skin_search_paths {
        let Ok(entries) = std::fs::read_dir(root) else {
            continue;
        };
        let mut paths: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
        paths.sort();
        for p in paths {
            let target = if p.is_file()
                && p.file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n.ends_with(".skin.json"))
            {
                p
            } else if p.is_dir() && p.join("cua-skin.json").is_file() {
                p.join("cua-skin.json")
            } else {
                continue;
            };
            if let Ok(raw) = std::fs::read_to_string(&target)
                && let Ok(val) = serde_json::from_str::<serde_json::Value>(&raw)
                && let Some(id) = val.get("id").and_then(|v| v.as_str())
            {
                let name = val
                    .get("name")
                    .and_then(|v| v.as_str())
                    .unwrap_or(id)
                    .to_owned();
                let shape = val
                    .get("body_shape")
                    .and_then(|v| v.as_str())
                    .unwrap_or("custom_skin")
                    .to_owned();
                out.push(DiscoveredSkin {
                    id: id.to_owned(),
                    name,
                    kind: shape,
                    source: root.display().to_string(),
                    path: Some(target),
                });
            }
        }
    }

    for root in &resolved.codex_pet_paths {
        let Ok(entries) = std::fs::read_dir(root) else {
            continue;
        };
        let mut paths: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
        paths.sort();
        for p in paths {
            let pet_json = p.join("pet.json");
            if !pet_json.is_file() {
                continue;
            }
            if let Ok(raw) = std::fs::read_to_string(&pet_json)
                && let Ok(val) = serde_json::from_str::<serde_json::Value>(&raw)
                && let Some(id) = val.get("id").and_then(|v| v.as_str())
            {
                let display = val
                    .get("displayName")
                    .and_then(|v| v.as_str())
                    .unwrap_or(id);
                out.push(DiscoveredSkin {
                    id: format!("codex:{id}"),
                    name: format!("{display} (Codex Pet)"),
                    kind: "codex_pet".to_owned(),
                    source: root.display().to_string(),
                    path: Some(pet_json),
                });
            }
        }
    }

    out
}

/// Atomically persist a `dcc-cua.config.v1` JSON file (creating parent directories
/// and sibling `skins/` folder when writing inside `$DCC_CUA_HOME`).
pub fn write_config_file(path: &Path, cfg: &SwarmCuaConfig) -> Result<(), String> {
    let normalized = cfg.clone().normalized();
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|err| format!("failed to create config dir '{}': {err}", parent.display()))?;
        let _ = std::fs::create_dir_all(parent.join("skins"));
    }
    let json = serde_json::to_string_pretty(&normalized)
        .map_err(|err| format!("failed to serialize config: {err}"))?;
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, format!("{json}\n"))
        .map_err(|err| format!("failed to write temp config '{}': {err}", tmp.display()))?;
    std::fs::rename(&tmp, path)
        .map_err(|err| format!("failed to save config '{}': {err}", path.display()))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adaptive_scaling_handles_1k_2k_4k_without_double_scaling_dpi() {
        // 1K (1080p) at 100% DPI -> exact 1.0x baseline
        let s1080 = compute_adaptive_scales(96, 1920, 1080, 1.0, 1.0, true, 1080);
        assert!((s1080.resolution_cursor_factor - 1.0).abs() < 1e-4);
        assert!((s1080.cursor_scale - 1.0).abs() < 1e-4);
        assert!((s1080.font_scale - 1.0).abs() < 1e-4);

        // 2K (1440p) at 100% DPI -> gentle upscaling
        let s1440 = compute_adaptive_scales(96, 2560, 1440, 1.0, 1.0, true, 1080);
        assert!(s1440.cursor_scale > 1.10 && s1440.cursor_scale < 1.20);
        assert!(s1440.font_scale > 1.08 && s1440.font_scale < 1.18);

        // 4K (2160p) at 100% DPI -> larger crisp cursor & font
        let s4k_100 = compute_adaptive_scales(96, 3840, 2160, 1.0, 1.0, true, 1080);
        assert!(s4k_100.cursor_scale > 1.30 && s4k_100.cursor_scale < 1.45);
        assert!(s4k_100.font_scale > 1.25 && s4k_100.font_scale < 1.40);

        // 4K (2160p) at 200% OS DPI -> logical height is 1080, NO double-scaling!
        let s4k_200 = compute_adaptive_scales(192, 3840, 2160, 1.0, 1.0, true, 1080);
        assert!((s4k_200.resolution_cursor_factor - 1.0).abs() < 1e-4);
        assert!((s4k_200.cursor_scale - 2.0).abs() < 1e-4);

        // 720p small display -> slightly nimbler than 1080p
        let s720 = compute_adaptive_scales(96, 1280, 720, 1.0, 1.0, true, 1080);
        assert!(s720.cursor_scale < 0.90 && s720.cursor_scale >= 0.80);

        // User multipliers apply independently to cursor vs font
        let s_custom = compute_adaptive_scales(96, 1920, 1080, 1.25, 0.85, true, 1080);
        assert!((s_custom.cursor_scale - 1.25).abs() < 1e-4);
        assert!((s_custom.font_scale - 0.85).abs() < 1e-4);

        // Disabling adaptive_resolution locks resolution factors to 1.0
        let s_fixed = compute_adaptive_scales(96, 3840, 2160, 1.0, 1.0, false, 1080);
        assert!((s_fixed.resolution_cursor_factor - 1.0).abs() < 1e-4);
        assert!((s_fixed.cursor_scale - 1.0).abs() < 1e-4);
    }

    #[test]
    fn resolves_custom_skin_slug_from_search_paths() {
        let dir = std::env::temp_dir().join(format!(
            "dcc_cua_search_path_test_{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let skin_path = dir.join("studio-neo.skin.json");
        std::fs::write(
            &skin_path,
            r##"{"schema":"dcc-cua.skin.v1","id":"studio.neo","name":"Studio Neo","body_shape":"orb_bot","palette":{"primary":"#10B981","secondary":"#047857"}}"##,
        )
        .unwrap();

        let by_slug = load_skin_spec_with_paths("studio-neo", std::slice::from_ref(&dir), &[])
            .expect("load by filename slug");
        assert_eq!(by_slug.id, "studio.neo");

        let by_id = load_skin_spec_with_paths("studio.neo", std::slice::from_ref(&dir), &[])
            .expect("load by declared id");
        assert_eq!(by_id.name, "Studio Neo");

        let _ = std::fs::remove_dir_all(&dir);
    }
}
