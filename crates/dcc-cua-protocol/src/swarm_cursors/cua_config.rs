use serde::{Deserialize, Serialize};

use super::{
    MAX_CURSOR_SCALE, MAX_FONT_SCALE, MAX_HUD_TEXT_CHARS, MAX_REFERENCE_HEIGHT, MAX_SEARCH_PATHS,
    MIN_CURSOR_SCALE, MIN_FONT_SCALE, MIN_REFERENCE_HEIGHT, SWARM_CONFIG_SCHEMA, SwarmCursorLod,
    SwarmCursorStyle, SwarmDockMode, SwarmOverlaySettings, sanitize_display_text,
};

pub const MIN_MAX_FPS: u16 = 10;
pub const MAX_MAX_FPS: u16 = 120;

/// Adaptive runtime performance & animation tier for overlays.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SwarmPerformanceTier {
    /// Automatically adapts between `Full`, `Balanced`, `Lite`, and `Reduced`
    /// based on measured frame times, `prefers-reduced-motion`, and remote sessions.
    #[default]
    Auto,
    /// Full 60fps spring dynamics, blur, shadows, and SVG/burst effects.
    Full,
    /// High responsiveness without backdrop blur or full-screen breathing chrome.
    Balanced,
    /// ~30fps, zero drop-shadows/blur, simplified aura and capped lightweight bursts.
    Lite,
    /// ~15fps or event-driven snap motion, static borders, no decorative particles.
    Reduced,
}

fn default_config_schema() -> String {
    SWARM_CONFIG_SCHEMA.to_owned()
}

/// Persistent user/workspace configuration stored in `$DCC_CUA_HOME/config.json`
/// (default `~/.dcc-cua/config.json`) or workspace `.dcc-mcp/cua-config.json`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SwarmCuaConfig {
    #[serde(default = "default_config_schema")]
    pub schema: String,
    /// Default skin preset, skin ID (searched across `skin_search_paths`), `codex:<id>`, or file path.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_skin: Option<String>,
    /// Additional directories searched for `<id>.skin.json`, `<id>/cua-skin.json`, or `<id>/pet.json`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub skin_search_paths: Vec<String>,
    /// Additional directories searched for Codex Desktop Pets (`<pet-id>/pet.json`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub codex_pet_paths: Vec<String>,
    /// Default renderer style (`voxy` | `hexie` | `nody` | `goop` | `classic`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cursor_style: Option<SwarmCursorStyle>,
    /// Default target window chrome mode (`frame` | `off` | `hud` | `feed`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dock: Option<SwarmDockMode>,
    /// Default multi-agent LOD policy (`auto` | `full` | `compact` | `hive`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lod: Option<SwarmCursorLod>,
    /// Default adaptive performance tier (`auto` | `full` | `balanced` | `lite` | `reduced`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub performance_tier: Option<SwarmPerformanceTier>,
    /// Optional explicit frame rate cap (`10..=120`) for overlay animation loops.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_fps: Option<u16>,
    /// Default agent/cursor size scale multiplier (`0.5..=2.5`, default `1.0`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cursor_scale: Option<f32>,
    /// Default pill/HUD font scale multiplier (`0.6..=2.2`, default `1.0`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub font_scale: Option<f32>,
    /// Enable automatic 1K/2K/4K resolution-adaptive cursor & font scaling (`true` by default).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub adaptive_resolution: Option<bool>,
    /// Reference logical height in pixels where adaptive scale equals `1.0x` (default `1080`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reference_height: Option<u32>,
    /// Optional custom HUD banner title when `--dock hud|feed` is used.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hud_title: Option<String>,
}

impl Default for SwarmCuaConfig {
    fn default() -> Self {
        Self {
            schema: SWARM_CONFIG_SCHEMA.to_owned(),
            default_skin: None,
            skin_search_paths: Vec::new(),
            codex_pet_paths: Vec::new(),
            cursor_style: None,
            dock: None,
            lod: None,
            performance_tier: None,
            max_fps: None,
            cursor_scale: None,
            font_scale: None,
            adaptive_resolution: None,
            reference_height: None,
            hud_title: None,
        }
    }
}

impl SwarmCuaConfig {
    /// Parse a `dcc-cua.config.v1` JSON string and validate/clamp all bounded fields.
    pub fn from_json_str(raw: &str) -> Result<Self, String> {
        let parsed: Self = serde_json::from_str(raw)
            .map_err(|err| format!("invalid dcc-cua config JSON: {err}"))?;
        if !parsed.schema.trim().is_empty() && parsed.schema != SWARM_CONFIG_SCHEMA {
            return Err(format!(
                "unsupported config schema '{}' (expected '{SWARM_CONFIG_SCHEMA}')",
                parsed.schema
            ));
        }
        Ok(parsed.normalized())
    }

    #[must_use]
    pub fn normalized(mut self) -> Self {
        self.schema = SWARM_CONFIG_SCHEMA.to_owned();
        self.default_skin = self
            .default_skin
            .as_deref()
            .map(str::trim)
            .filter(|s| {
                let max_len = if s.starts_with('{') { 256 * 1024 } else { 512 };
                !s.is_empty() && s.len() <= max_len
            })
            .map(str::to_owned);
        self.skin_search_paths = self
            .skin_search_paths
            .into_iter()
            .map(|p| p.trim().to_owned())
            .filter(|p| !p.is_empty() && p.len() <= 512 && !p.contains('\0'))
            .take(MAX_SEARCH_PATHS)
            .collect();
        self.codex_pet_paths = self
            .codex_pet_paths
            .into_iter()
            .map(|p| p.trim().to_owned())
            .filter(|p| !p.is_empty() && p.len() <= 512 && !p.contains('\0'))
            .take(MAX_SEARCH_PATHS)
            .collect();
        self.max_fps = self.max_fps.map(|fps| fps.clamp(MIN_MAX_FPS, MAX_MAX_FPS));
        self.cursor_scale = self
            .cursor_scale
            .filter(|v| v.is_finite())
            .map(|v| v.clamp(MIN_CURSOR_SCALE, MAX_CURSOR_SCALE));
        self.font_scale = self
            .font_scale
            .filter(|v| v.is_finite())
            .map(|v| v.clamp(MIN_FONT_SCALE, MAX_FONT_SCALE));
        self.reference_height = self
            .reference_height
            .map(|h| h.clamp(MIN_REFERENCE_HEIGHT, MAX_REFERENCE_HEIGHT));
        self.hud_title = self
            .hud_title
            .as_deref()
            .map(|value| sanitize_display_text(value, MAX_HUD_TEXT_CHARS))
            .filter(|value| !value.is_empty());
        self
    }

    /// Overlay higher-priority `other` onto `self` (scalar fields override when `Some`,
    /// search paths prepend higher-priority entries while preserving order & deduplicating).
    #[must_use]
    pub fn merge_overlay(mut self, other: Self) -> Self {
        if other.default_skin.is_some() {
            self.default_skin = other.default_skin;
        }
        if !other.skin_search_paths.is_empty() {
            let mut merged = other.skin_search_paths;
            for p in self.skin_search_paths {
                if !merged.iter().any(|e| e.eq_ignore_ascii_case(&p)) {
                    merged.push(p);
                }
            }
            merged.truncate(MAX_SEARCH_PATHS);
            self.skin_search_paths = merged;
        }
        if !other.codex_pet_paths.is_empty() {
            let mut merged = other.codex_pet_paths;
            for p in self.codex_pet_paths {
                if !merged.iter().any(|e| e.eq_ignore_ascii_case(&p)) {
                    merged.push(p);
                }
            }
            merged.truncate(MAX_SEARCH_PATHS);
            self.codex_pet_paths = merged;
        }
        if other.cursor_style.is_some() {
            self.cursor_style = other.cursor_style;
        }
        if other.dock.is_some() {
            self.dock = other.dock;
        }
        if other.lod.is_some() {
            self.lod = other.lod;
        }
        if other.performance_tier.is_some() {
            self.performance_tier = other.performance_tier;
        }
        if other.max_fps.is_some() {
            self.max_fps = other.max_fps;
        }
        if other.cursor_scale.is_some() {
            self.cursor_scale = other.cursor_scale;
        }
        if other.font_scale.is_some() {
            self.font_scale = other.font_scale;
        }
        if other.adaptive_resolution.is_some() {
            self.adaptive_resolution = other.adaptive_resolution;
        }
        if other.reference_height.is_some() {
            self.reference_height = other.reference_height;
        }
        if other.hud_title.is_some() {
            self.hud_title = other.hud_title;
        }
        self.normalized()
    }

    /// Project the persisted config fields into a runtime [`SwarmOverlaySettings`]
    /// payload suitable for `SwarmCursorCommand::Configure` or browser extension
    /// `configure` messages. Unset fields remain `None` so overlay defaults hold.
    #[must_use]
    pub fn to_overlay_settings(&self) -> SwarmOverlaySettings {
        SwarmOverlaySettings {
            cursor_style: self.cursor_style,
            skin_name: None,
            skin: None,
            lod: self.lod,
            dock: self.dock,
            hud_title: self.hud_title.clone(),
            metrics_text: None,
            cursor_scale: self.cursor_scale,
            font_scale: self.font_scale,
            adaptive_resolution: self.adaptive_resolution,
            reference_height: self.reference_height,
            safe_zone_patrol: None,
            performance_tier: self.performance_tier,
            max_fps: self.max_fps,
        }
        .normalized()
    }
}
