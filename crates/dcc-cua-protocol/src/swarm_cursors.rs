//! Shared protocol contract for non-blocking, multi-agent Swarm Cursor overlays.
//!
//! Designed to be consumed identically by the native desktop overlay
//! (`dcc-cua-indicator`), local CLI/Host streaming (`dcc-cua swarm-cursors`),
//! DCC script bridges (e.g. Maya `M3dView.worldToView`), and the browser
//! extension Shadow DOM overlay (`browser-extension/chrome/swarm-overlay.ts`).

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

pub const SWARM_CURSOR_SCHEMA: &str = "dcc-cua.swarm-cursor.v1";
pub const SWARM_SKIN_SCHEMA: &str = "dcc-cua.skin.v1";
pub const SWARM_CONFIG_SCHEMA: &str = "dcc-cua.config.v1";
pub const DEFAULT_REFERENCE_HEIGHT: u32 = 1080;
pub const MIN_REFERENCE_HEIGHT: u32 = 480;
pub const MAX_REFERENCE_HEIGHT: u32 = 2160;
pub const MIN_CURSOR_SCALE: f32 = 0.5;
pub const MAX_CURSOR_SCALE: f32 = 2.5;
pub const MIN_FONT_SCALE: f32 = 0.6;
pub const MAX_FONT_SCALE: f32 = 2.2;
pub const MAX_SEARCH_PATHS: usize = 32;
pub const MAX_AGENT_ID_CHARS: usize = 64;
pub const MAX_NAME_CHARS: usize = 32;
pub const MAX_AVATAR_CHARS: usize = 16;
pub const MAX_VERB_CHARS: usize = 36;
pub const MAX_DETAIL_CHARS: usize = 96;
pub const MAX_KEYS_COUNT: usize = 8;
pub const MAX_KEY_CHARS: usize = 16;
pub const MAX_ROLE_CHARS: usize = 20;
pub const MAX_MODIFIER_CHARS: usize = 24;
pub const MAX_BADGE_CHARS: usize = 20;
pub const MAX_HUD_TEXT_CHARS: usize = 96;
pub const MAX_PATH_POINTS: usize = 64;
pub const MAX_SPRITE_DATA_BYTES: usize = 262_144;
pub const MAX_SPRITE_DIM: u32 = 256;
pub const MAX_ATLAS_DATA_BYTES: usize = 4_194_304;
pub const MAX_ATLAS_DIM: u32 = 4096;
pub const MAX_IMPRESSION_OVERRIDES: usize = 32;
pub const DEFAULT_CURSOR_TTL_MS: u64 = 4_000;
pub const MAX_CURSOR_TTL_MS: u64 = 60_000;
pub const MAX_ANIM_DURATION_MS: u32 = 30_000;

/// Visual density level-of-detail for parallel Swarm Cursors.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SwarmCursorLod {
    /// Automatically chooses Full (<=4), Compact (5..=9), or Hive (10+).
    #[default]
    Auto,
    /// Full pill + avatar + progress bar + detail toast on every cursor.
    Full,
    /// Compact pills with 2D repulsion; only recent focal agents show detail toasts.
    Compact,
    /// High-density 10..32+ agent hive mode: trails + mini-badges + focal promotion + dock.
    Hive,
}

/// Window-chrome & telemetry overlay presentation mode.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SwarmDockMode {
    /// No global HUD chrome or window border (cursors only).
    Off,
    /// Skin-colored breathing 4-edge target window border with no top-right status pill (default).
    #[default]
    Frame,
    /// Breathing window border + top-right live status pill.
    Hud,
    /// Breathing window border + top-right live status pill + translucent right-edge Swarm Command Dock feed.
    Feed,
}

/// Visual renderer style for Swarm Cursors.
///
/// Defaults to `Voxy` (DCC-MCP's exclusive SubD Voxel-Puff companion) and can be
/// overridden via CLI flags, environment variables (`DCC_CUA_SKIN` /
/// `DCC_CUA_CURSOR_STYLE`), settings files, or runtime `configure` messages.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SwarmCursorStyle {
    /// Default official DCC-MCP companion: living SubD Default Cube with drifting
    /// pixel-voxels and real-time Subdivision / Modifier signal morphing.
    #[default]
    Voxy,
    /// Protocol Hexagon companion with tethered floating MCP vertex node.
    Hexie,
    /// Chamfered D-orb companion with floating Bezier tangent handle crown.
    Nody,
    /// Classic organic cat-eared liquid Goop preset (opt-in / legacy compatibility).
    Goop,
    /// Classic Figma-style vector arrow pointer + avatar pill + telemetry HUD.
    Classic,
}

impl SwarmCursorStyle {
    /// Whether this style renders using the analytic 2D SDF companion engine.
    #[must_use]
    pub const fn uses_sdf_companion(self) -> bool {
        !matches!(self, Self::Classic)
    }

    #[must_use]
    pub const fn default_body_shape(self) -> SwarmBodyShape {
        match self {
            Self::Voxy => SwarmBodyShape::VoxySubd,
            Self::Hexie => SwarmBodyShape::HexieProtocol,
            Self::Nody => SwarmBodyShape::NodyBezier,
            Self::Goop => SwarmBodyShape::GoopCat,
            Self::Classic => SwarmBodyShape::ClassicPointer,
        }
    }
}

/// Declarative companion body morphology selectable by any `dcc-cua.skin.v1` pack.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SwarmBodyShape {
    /// Living SubD Default Cube (`sd_round_box` with live corner-radius morphing 0..=3).
    #[default]
    VoxySubd,
    /// Rounded MCP Protocol Hexagon (`sd_hexagon - cr`).
    HexieProtocol,
    /// Chamfered D-drop orb with navy visor (`sd_chamfer_drop`).
    NodyBezier,
    /// Smooth luminous companion orb with orbital energy core.
    OrbBot,
    /// Faceted isometric crystal/diamond prism for FX & technical-art pipelines.
    DiamondPrism,
    /// Bring-your-own-agent sprite pack rendered from `sprites` (transparent PNG/WebP).
    CustomSprite,
    /// Multi-frame animated grid spritesheet atlas (100% compatible with Codex Pet v1/v2 & custom sheets).
    SpriteAtlas,
    /// Opt-in cat-eared liquid blob.
    GoopCat,
    /// Classic vector pointer arrow.
    ClassicPointer,
}

/// Declarative idle motion loop for any companion or custom-sprite agent.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SwarmIdleAnimation {
    /// Buoyant float + periodic playful micro-hop + orbital particles (Voxy default).
    #[default]
    OrbitalHover,
    /// Continuous smooth Lissajous figure-8 levitation.
    Figure8Float,
    /// Energetic rhythmic double-hop with squash-and-stretch.
    BouncyHop,
    /// Calm slow vertical sine breathing.
    GentleBob,
    /// Zero idle drift (strict minimal/precision mode).
    Still,
}

/// Declarative celebration animation triggered when mood enters `happy` or signal `done`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SwarmCelebrateAnimation {
    /// Joyful double-bounce hop with colorful pixel-voxel confetti burst (Voxy default).
    #[default]
    ConfettiHop,
    /// Expanding dual luminous concentric rings + soft bounce.
    RingBurst,
    /// Rotating luminous halo crown with orbiting accent dots.
    HaloSpin,
    /// Rising 4-point star sparkles drifting upward off the agent.
    SparkleRise,
    /// Quiet completion (optional `done_badge` only, no particles or hop).
    None,
}

/// Declarative click/action burst visual style.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SwarmBurstKind {
    /// Expanding ripple + 4 outward pixel-voxels (Voxy default).
    #[default]
    Voxels,
    /// Clean expanding concentric ripple rings.
    Rings,
    /// Crisp 6-way radial spark ticks.
    Sparks,
    /// 4-point star sparkles bursting outward.
    Stars,
    /// No click burst animation.
    None,
}

/// Completion badge rendered beside the companion when `happy` / `done`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SwarmDoneBadge {
    /// Bright emerald orb with crisp white checkmark (default).
    #[default]
    CheckOrb,
    /// Warm luminous star badge orb.
    StarOrb,
    /// Clean concentric success halo ring around the companion.
    HaloRing,
    /// No completion badge.
    None,
}

/// Signal-slot aura presentation policy.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SwarmAuraStyle {
    /// Full domain-adaptive DCC/Browser signal-slot visual cues (default).
    #[default]
    Adaptive,
    /// Minimal agent-colored focus ring around the companion.
    Ring,
    /// Crisp viewfinder corner brackets around the companion.
    Corners,
    /// Disable background/foreground signal auras for ultra-clean custom mascots.
    None,
}

/// Expressive eye geometry style for companion skins.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SwarmEyeStyle {
    /// Rounded-square voxel eyes inside crisp white sockets (Voxy signature).
    #[default]
    VoxelSquare,
    /// Tall upright pill eyes.
    Pill,
    /// High-contrast glowing cyan visor capsules inside dark navy recess.
    Visor,
}

/// Companion micro-particle motif floating beside the body.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SwarmParticleKind {
    /// Drifting square pixel-voxels off the top-left shoulder (Voxy / DCC signature).
    #[default]
    Voxels,
    /// Single tethered MCP vertex-node orb on top-right facet (Hexie signature).
    VertexNode,
    /// Floating Bezier tangent arc with twin hollow control rings (Nody signature).
    BezierHandles,
    /// No floating companion particles.
    None,
}

/// Color tokens for a `dcc-cua.skin.v1` pack (defaults to official DCC-MCP palette).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SwarmSkinPalette {
    pub primary: String,
    pub secondary: String,
    #[serde(default = "default_teal_hex")]
    pub accent: String,
    #[serde(default = "default_navy_hex")]
    pub navy: String,
    #[serde(default = "default_ice_hex")]
    pub eye: String,
    #[serde(default = "default_navy_hex")]
    pub pupil: String,
    #[serde(default = "default_blush_hex")]
    pub blush: String,
    #[serde(default = "default_tab_hex")]
    pub tab: String,
    #[serde(default = "default_success_hex")]
    pub success: String,
    #[serde(default = "default_warn_hex")]
    pub warn: String,
    #[serde(default = "default_swarm_palette_hex")]
    pub swarm_palette: Vec<String>,
    #[serde(default)]
    pub role_colors: BTreeMap<String, String>,
}

fn default_teal_hex() -> String {
    "#149C9C".to_owned()
}
fn default_navy_hex() -> String {
    "#0B1F45".to_owned()
}
fn default_ice_hex() -> String {
    "#E9F6FB".to_owned()
}
fn default_blush_hex() -> String {
    "#5EEAD4".to_owned()
}
fn default_tab_hex() -> String {
    "#3A3D42".to_owned()
}
fn default_success_hex() -> String {
    "#34D399".to_owned()
}
fn default_warn_hex() -> String {
    "#F59E0B".to_owned()
}
fn default_swarm_palette_hex() -> Vec<String> {
    vec![
        "#0A74DA".to_owned(),
        "#16B9E6".to_owned(),
        "#149C9C".to_owned(),
        "#38BDF8".to_owned(),
        "#6366F1".to_owned(),
        "#10B981".to_owned(),
        "#F43F5E".to_owned(),
        "#F59E0B".to_owned(),
    ]
}

impl Default for SwarmSkinPalette {
    fn default() -> Self {
        let mut role_colors = BTreeMap::new();
        role_colors.insert("sculpt".to_owned(), "#16B9E6".to_owned());
        role_colors.insert("smooth".to_owned(), "#38BDF8".to_owned());
        role_colors.insert("modifier".to_owned(), "#0A74DA".to_owned());
        role_colors.insert("rig".to_owned(), "#149C9C".to_owned());
        role_colors.insert("light".to_owned(), "#F59E0B".to_owned());
        role_colors.insert("uv".to_owned(), "#8B5CF6".to_owned());
        role_colors.insert("browser".to_owned(), "#10B981".to_owned());
        role_colors.insert("cua".to_owned(), "#F43F5E".to_owned());
        Self {
            primary: "#16B9E6".to_owned(),
            secondary: "#0A74DA".to_owned(),
            accent: default_teal_hex(),
            navy: default_navy_hex(),
            eye: default_ice_hex(),
            pupil: default_navy_hex(),
            blush: default_blush_hex(),
            tab: default_tab_hex(),
            success: default_success_hex(),
            warn: default_warn_hex(),
            swarm_palette: default_swarm_palette_hex(),
            role_colors,
        }
    }
}

/// Parametric SDF geometry & motion tokens for a skin pack.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SwarmSkinGeometry {
    #[serde(default = "default_subd_idle")]
    pub subd_idle: f32,
    #[serde(default = "default_subd_work")]
    pub subd_work: f32,
    #[serde(default = "default_bevel_depth")]
    pub bevel_depth: f32,
    #[serde(default)]
    pub eye_style: SwarmEyeStyle,
    #[serde(default = "default_smin_pair_k")]
    pub smin_pair_k: f32,
    #[serde(default = "default_smin_latch_k")]
    pub smin_latch_k: f32,
    #[serde(default = "default_breathing_amp")]
    pub breathing_amp: f32,
    #[serde(default = "default_stretch_max")]
    pub stretch_max: f32,
    #[serde(default = "default_true")]
    pub zero_halo: bool,
}

fn default_subd_idle() -> f32 {
    0.64
}
fn default_subd_work() -> f32 {
    0.34
}
fn default_bevel_depth() -> f32 {
    0.16
}
fn default_smin_pair_k() -> f32 {
    0.70
}
fn default_smin_latch_k() -> f32 {
    0.62
}
fn default_breathing_amp() -> f32 {
    0.022
}
fn default_stretch_max() -> f32 {
    0.24
}
fn default_true() -> bool {
    true
}

impl Default for SwarmSkinGeometry {
    fn default() -> Self {
        Self {
            subd_idle: default_subd_idle(),
            subd_work: default_subd_work(),
            bevel_depth: default_bevel_depth(),
            eye_style: SwarmEyeStyle::VoxelSquare,
            smin_pair_k: default_smin_pair_k(),
            smin_latch_k: default_smin_latch_k(),
            breathing_amp: default_breathing_amp(),
            stretch_max: default_stretch_max(),
            zero_halo: true,
        }
    }
}

/// Companion micro-particle configuration.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SwarmSkinParticles {
    #[serde(default)]
    pub kind: SwarmParticleKind,
    #[serde(default = "default_particle_count")]
    pub count: u8,
    #[serde(default = "default_orbit_speed")]
    pub orbit_speed: f32,
}

fn default_particle_count() -> u8 {
    2
}
fn default_orbit_speed() -> f32 {
    3.4
}

impl Default for SwarmSkinParticles {
    fn default() -> Self {
        Self {
            kind: SwarmParticleKind::Voxels,
            count: default_particle_count(),
            orbit_speed: default_orbit_speed(),
        }
    }
}

/// Multi-agent swarm split sizing and inheritance policy.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SwarmSplitPolicy {
    #[serde(default = "default_mother_radius")]
    pub mother_radius: f32,
    #[serde(default = "default_sub_agent_radius")]
    pub sub_agent_radius: f32,
    #[serde(default = "default_true")]
    pub inherit_body_shape: bool,
}

fn default_mother_radius() -> f32 {
    23.0
}
fn default_sub_agent_radius() -> f32 {
    18.5
}

impl Default for SwarmSplitPolicy {
    fn default() -> Self {
        Self {
            mother_radius: default_mother_radius(),
            sub_agent_radius: default_sub_agent_radius(),
            inherit_body_shape: true,
        }
    }
}

/// Declarative motion, idle, celebration, gaze, and spring physics tokens.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SwarmSkinMotion {
    #[serde(default)]
    pub idle_animation: SwarmIdleAnimation,
    #[serde(default)]
    pub celebrate_animation: SwarmCelebrateAnimation,
    #[serde(default = "default_one")]
    pub hover_amp: f32,
    #[serde(default = "default_one")]
    pub hop_height: f32,
    #[serde(default = "default_one")]
    pub gaze_strength: f32,
    #[serde(default = "default_true")]
    pub gaze_ticks: bool,
    #[serde(default = "default_true")]
    pub eye_catchlight: bool,
    #[serde(default = "default_true")]
    pub focused_brows: bool,
    #[serde(default = "default_blink_interval")]
    pub blink_interval_secs: f32,
    #[serde(default = "default_spring_omega")]
    pub spring_omega: f32,
    #[serde(default = "default_pulse_pop_scale")]
    pub pulse_pop_scale: f32,
}

fn default_one() -> f32 {
    1.0
}
fn default_blink_interval() -> f32 {
    3.6
}
fn default_spring_omega() -> f32 {
    24.0
}
fn default_pulse_pop_scale() -> f32 {
    0.11
}

impl Default for SwarmSkinMotion {
    fn default() -> Self {
        Self {
            idle_animation: SwarmIdleAnimation::OrbitalHover,
            celebrate_animation: SwarmCelebrateAnimation::ConfettiHop,
            hover_amp: default_one(),
            hop_height: default_one(),
            gaze_strength: default_one(),
            gaze_ticks: true,
            eye_catchlight: true,
            focused_brows: true,
            blink_interval_secs: default_blink_interval(),
            spring_omega: default_spring_omega(),
            pulse_pop_scale: default_pulse_pop_scale(),
        }
    }
}

/// Per-impression / per-modifier declarative visual override inside `effects`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct SwarmImpressionOverride {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub badge: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub radius_scale: Option<f32>,
}

/// Declarative click bursts, celebration palettes, pill styling, and impression bindings.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SwarmSkinEffects {
    #[serde(default)]
    pub click_burst: SwarmBurstKind,
    #[serde(default)]
    pub celebrate_colors: Vec<String>,
    #[serde(default = "default_celebrate_count")]
    pub celebrate_count: u8,
    #[serde(default)]
    pub done_badge: SwarmDoneBadge,
    #[serde(default)]
    pub aura_style: SwarmAuraStyle,
    #[serde(default = "default_true")]
    pub show_label_pill: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pill_bg: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pill_text: Option<String>,
    #[serde(default)]
    pub impression_overrides: BTreeMap<String, SwarmImpressionOverride>,
}

fn default_celebrate_count() -> u8 {
    6
}

impl Default for SwarmSkinEffects {
    fn default() -> Self {
        Self {
            click_burst: SwarmBurstKind::Voxels,
            celebrate_colors: Vec::new(),
            celebrate_count: default_celebrate_count(),
            done_badge: SwarmDoneBadge::CheckOrb,
            aura_style: SwarmAuraStyle::Adaptive,
            show_label_pill: true,
            pill_bg: None,
            pill_text: None,
            impression_overrides: BTreeMap::new(),
        }
    }
}

/// Bring-your-own-agent sprite pack (`body_shape: "custom_sprite"`).
///
/// Accepts bounded `data:image/png;base64,...` (or `data:image/webp;base64,...` in browser)
/// or safe relative `.png` paths next to `cua-skin.json` (inlined by `load_skin_file`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SwarmSkinSprites {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub idle: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub work: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub look: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub happy: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub warn: Option<String>,
    #[serde(default = "default_true")]
    pub flip_with_gaze: bool,
    #[serde(default = "default_true")]
    pub accent_ring: bool,
    #[serde(default = "default_sprite_scale")]
    pub scale: f32,
}

fn default_sprite_scale() -> f32 {
    1.15
}

impl Default for SwarmSkinSprites {
    fn default() -> Self {
        Self {
            idle: None,
            work: None,
            look: None,
            happy: None,
            warn: None,
            flip_with_gaze: true,
            accent_ring: true,
            scale: default_sprite_scale(),
        }
    }
}

impl SwarmSkinSprites {
    /// Select the best sprite source for the current companion mood (falling back to `idle`).
    #[must_use]
    pub fn source_for_mood(&self, mood: SwarmGoopMood) -> Option<&str> {
        let primary = match mood {
            SwarmGoopMood::Work => self.work.as_deref(),
            SwarmGoopMood::Look => self.look.as_deref(),
            SwarmGoopMood::Happy => self.happy.as_deref(),
            SwarmGoopMood::Warn => self.warn.as_deref(),
            SwarmGoopMood::Idle | SwarmGoopMood::Shy | SwarmGoopMood::Blink => self.idle.as_deref(),
        };
        primary
            .or(self.idle.as_deref())
            .or(self.work.as_deref())
            .or(self.look.as_deref())
            .or(self.happy.as_deref())
            .or(self.warn.as_deref())
    }
}

/// Standard grid layout preset for multi-frame animated sprite atlases.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SwarmAtlasFormat {
    /// OpenAI Codex Pet v1 standard (`8 cols × 9 rows`, `1536×1872` / `192×208` cells).
    #[default]
    CodexV1,
    /// OpenAI Codex Pet v2 standard (`8 cols × 11 rows`, adds 16-angle `look-directions` in rows 9–10).
    CodexV2,
    /// Arbitrary community/studio grid spritesheet with custom `cols`, `rows`, and `states`.
    CustomGrid,
}

/// One animation row slice inside a `SwarmSpriteAtlas`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct SwarmAtlasRow {
    pub row: u8,
    pub frames: u8,
}

/// Multi-frame animated grid spritesheet configuration (`body_shape: "sprite_atlas"`).
///
/// Directly compatible with Codex desktop pet packages (`pet.json` + `spritesheet.webp`/`.png`)
/// as well as arbitrary studio spritesheets, while unlocking all `dcc-cua` signal slots,
/// multi-agent swarm splitting, click bursts, and celebration effects.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SwarmSpriteAtlas {
    #[serde(default)]
    pub format: SwarmAtlasFormat,
    /// Relative `.png`/`.webp` file next to the skin JSON or bounded `data:image/...;base64,...` URI.
    pub image: String,
    #[serde(default = "default_atlas_cols")]
    pub cols: u8,
    #[serde(default = "default_atlas_rows")]
    pub rows: u8,
    #[serde(default = "default_atlas_fps")]
    pub fps: f32,
    #[serde(default = "default_atlas_scale")]
    pub scale: f32,
    /// Draw a subtle agent-colored ring halo behind the pet (auto-enabled on split sub-agents).
    #[serde(default)]
    pub accent_ring: bool,
    /// Optional per-state `{ row, frames }` overrides (`idle`, `move_right`, `move_left`,
    /// `wave`, `happy`, `warn`, `wait`, `work`, `review`, `look_a`, `look_b`).
    #[serde(default)]
    pub states: BTreeMap<String, SwarmAtlasRow>,
}

fn default_atlas_cols() -> u8 {
    8
}
fn default_atlas_rows() -> u8 {
    9
}
fn default_atlas_fps() -> f32 {
    9.0
}
fn default_atlas_scale() -> f32 {
    0.98
}

impl SwarmSpriteAtlas {
    /// Resolve `(row_index, frame_count)` for a semantic state, using explicit `states`
    /// overrides first and falling back to the verified Codex v1/v2 row table.
    #[must_use]
    pub fn row_for_state(&self, state: &str) -> (u8, u8) {
        let max_row = self.rows.saturating_sub(1);
        let max_cols = self.cols.max(1);
        if let Some(entry) = self.states.get(state) {
            return (entry.row.min(max_row), entry.frames.clamp(1, max_cols));
        }
        let (default_row, default_frames) = match state {
            "idle" => (0u8, 6u8),
            "move_right" => (1, 8),
            "move_left" => (2, 8),
            "wave" => (3, 4),
            "happy" => (4, 5),
            "warn" => (5, 8),
            "wait" => (6, 6),
            "work" => (7, 6),
            "review" => (8, 6),
            "look_a" => (9, 8),
            "look_b" => (10, 8),
            _ => (0, 6),
        };
        (default_row.min(max_row), default_frames.clamp(1, max_cols))
    }

    /// True when the atlas includes Codex v2 16-angle look-direction rows (rows 9 and 10).
    #[must_use]
    pub fn has_directional_look_rows(&self) -> bool {
        (self.format == SwarmAtlasFormat::CodexV2 && self.rows >= 11)
            || (self.states.contains_key("look_a") && self.states.contains_key("look_b"))
    }
}

/// Complete declarative skin pack (`dcc-cua.skin.v1`), injectable via env,
/// settings file, CLI `--skin`, or runtime `configure.skin`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SwarmSkinSpec {
    #[serde(default = "default_skin_schema")]
    pub schema: String,
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub author: Option<String>,
    #[serde(default)]
    pub version: Option<String>,
    #[serde(default)]
    pub body_shape: SwarmBodyShape,
    #[serde(default)]
    pub palette: SwarmSkinPalette,
    #[serde(default)]
    pub geometry: SwarmSkinGeometry,
    #[serde(default)]
    pub particles: SwarmSkinParticles,
    #[serde(default)]
    pub swarm_split: SwarmSplitPolicy,
    #[serde(default)]
    pub motion: SwarmSkinMotion,
    #[serde(default)]
    pub effects: SwarmSkinEffects,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sprites: Option<SwarmSkinSprites>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sprite_atlas: Option<SwarmSpriteAtlas>,
}

fn default_skin_schema() -> String {
    SWARM_SKIN_SCHEMA.to_owned()
}

impl Default for SwarmSkinSpec {
    fn default() -> Self {
        Self::voxy_default()
    }
}

impl SwarmSkinSpec {
    /// Official default DCC-MCP skin: **Voxy** (SubD Voxel-Puff).
    #[must_use]
    pub fn voxy_default() -> Self {
        Self {
            schema: SWARM_SKIN_SCHEMA.to_owned(),
            id: "dcc-mcp.voxy".to_owned(),
            name: "Voxy (SubD Default Cube)".to_owned(),
            author: Some("DCC-MCP".to_owned()),
            version: Some("1.0.0".to_owned()),
            body_shape: SwarmBodyShape::VoxySubd,
            palette: SwarmSkinPalette::default(),
            geometry: SwarmSkinGeometry::default(),
            particles: SwarmSkinParticles::default(),
            swarm_split: SwarmSplitPolicy::default(),
            motion: SwarmSkinMotion::default(),
            effects: SwarmSkinEffects::default(),
            sprites: None,
            sprite_atlas: None,
        }
    }

    /// Alternative built-in preset: **Hexie** (MCP Protocol Hexagon).
    #[must_use]
    pub fn hexie_preset() -> Self {
        Self {
            schema: SWARM_SKIN_SCHEMA.to_owned(),
            id: "dcc-mcp.hexie".to_owned(),
            name: "Hexie (Protocol Hex-Sprite)".to_owned(),
            author: Some("DCC-MCP".to_owned()),
            version: Some("1.0.0".to_owned()),
            body_shape: SwarmBodyShape::HexieProtocol,
            palette: SwarmSkinPalette {
                primary: "#0A74DA".to_owned(),
                secondary: "#16B9E6".to_owned(),
                ..SwarmSkinPalette::default()
            },
            geometry: SwarmSkinGeometry {
                eye_style: SwarmEyeStyle::Pill,
                bevel_depth: 0.14,
                ..SwarmSkinGeometry::default()
            },
            particles: SwarmSkinParticles {
                kind: SwarmParticleKind::VertexNode,
                count: 1,
                orbit_speed: 3.8,
            },
            swarm_split: SwarmSplitPolicy::default(),
            motion: SwarmSkinMotion::default(),
            effects: SwarmSkinEffects::default(),
            sprites: None,
            sprite_atlas: None,
        }
    }

    /// Alternative built-in preset: **Nody** (Chamfered D-Drop + Bezier Handles).
    #[must_use]
    pub fn nody_preset() -> Self {
        Self {
            schema: SWARM_SKIN_SCHEMA.to_owned(),
            id: "dcc-mcp.nody".to_owned(),
            name: "Nody (Bezier Node-Drop)".to_owned(),
            author: Some("DCC-MCP".to_owned()),
            version: Some("1.0.0".to_owned()),
            body_shape: SwarmBodyShape::NodyBezier,
            palette: SwarmSkinPalette {
                primary: "#0A74DA".to_owned(),
                secondary: "#0B1F45".to_owned(),
                eye: "#E9F6FB".to_owned(),
                ..SwarmSkinPalette::default()
            },
            geometry: SwarmSkinGeometry {
                eye_style: SwarmEyeStyle::Visor,
                bevel_depth: 0.12,
                ..SwarmSkinGeometry::default()
            },
            particles: SwarmSkinParticles {
                kind: SwarmParticleKind::BezierHandles,
                count: 2,
                orbit_speed: 3.2,
            },
            swarm_split: SwarmSplitPolicy::default(),
            motion: SwarmSkinMotion::default(),
            effects: SwarmSkinEffects::default(),
            sprites: None,
            sprite_atlas: None,
        }
    }

    /// Built-in open companion preset: **Orb** (luminous figure-8 floating AI orb).
    #[must_use]
    pub fn orb_preset() -> Self {
        Self {
            schema: SWARM_SKIN_SCHEMA.to_owned(),
            id: "dcc-mcp.orb".to_owned(),
            name: "Orb Companion (Luminous Core)".to_owned(),
            author: Some("DCC-MCP".to_owned()),
            version: Some("1.2.0".to_owned()),
            body_shape: SwarmBodyShape::OrbBot,
            palette: SwarmSkinPalette {
                primary: "#38BDF8".to_owned(),
                secondary: "#6366F1".to_owned(),
                accent: "#A5F3FC".to_owned(),
                navy: "#0F172A".to_owned(),
                eye: "#F0F9FF".to_owned(),
                pupil: "#0F172A".to_owned(),
                blush: "#818CF8".to_owned(),
                ..SwarmSkinPalette::default()
            },
            geometry: SwarmSkinGeometry {
                eye_style: SwarmEyeStyle::Visor,
                bevel_depth: 0.16,
                breathing_amp: 0.032,
                ..SwarmSkinGeometry::default()
            },
            particles: SwarmSkinParticles {
                kind: SwarmParticleKind::VertexNode,
                count: 2,
                orbit_speed: 4.0,
            },
            swarm_split: SwarmSplitPolicy::default(),
            motion: SwarmSkinMotion {
                idle_animation: SwarmIdleAnimation::Figure8Float,
                celebrate_animation: SwarmCelebrateAnimation::RingBurst,
                hover_amp: 1.2,
                ..SwarmSkinMotion::default()
            },
            effects: SwarmSkinEffects {
                click_burst: SwarmBurstKind::Rings,
                done_badge: SwarmDoneBadge::HaloRing,
                ..SwarmSkinEffects::default()
            },
            sprites: None,
            sprite_atlas: None,
        }
    }

    /// Built-in open companion preset: **Prism** (faceted FX crystal with rising star sparkles).
    #[must_use]
    pub fn prism_preset() -> Self {
        Self {
            schema: SWARM_SKIN_SCHEMA.to_owned(),
            id: "dcc-mcp.prism".to_owned(),
            name: "Prism (Faceted FX Crystal)".to_owned(),
            author: Some("DCC-MCP".to_owned()),
            version: Some("1.2.0".to_owned()),
            body_shape: SwarmBodyShape::DiamondPrism,
            palette: SwarmSkinPalette {
                primary: "#A855F7".to_owned(),
                secondary: "#6D28D9".to_owned(),
                accent: "#38BDF8".to_owned(),
                navy: "#1E103C".to_owned(),
                eye: "#FAF5FF".to_owned(),
                pupil: "#1E103C".to_owned(),
                blush: "#F472B6".to_owned(),
                ..SwarmSkinPalette::default()
            },
            geometry: SwarmSkinGeometry {
                eye_style: SwarmEyeStyle::VoxelSquare,
                bevel_depth: 0.20,
                breathing_amp: 0.025,
                ..SwarmSkinGeometry::default()
            },
            particles: SwarmSkinParticles {
                kind: SwarmParticleKind::Voxels,
                count: 3,
                orbit_speed: 3.6,
            },
            swarm_split: SwarmSplitPolicy::default(),
            motion: SwarmSkinMotion {
                idle_animation: SwarmIdleAnimation::GentleBob,
                celebrate_animation: SwarmCelebrateAnimation::SparkleRise,
                ..SwarmSkinMotion::default()
            },
            effects: SwarmSkinEffects {
                click_burst: SwarmBurstKind::Stars,
                done_badge: SwarmDoneBadge::StarOrb,
                ..SwarmSkinEffects::default()
            },
            sprites: None,
            sprite_atlas: None,
        }
    }

    /// Opt-in legacy Goop preset (only used when explicitly requested).
    #[must_use]
    pub fn goop_preset() -> Self {
        Self {
            schema: SWARM_SKIN_SCHEMA.to_owned(),
            id: "dcc-mcp.goop".to_owned(),
            name: "Goop (Organic Liquid)".to_owned(),
            author: Some("DCC-MCP".to_owned()),
            version: Some("1.0.0".to_owned()),
            body_shape: SwarmBodyShape::GoopCat,
            palette: SwarmSkinPalette {
                primary: "#0A74DA".to_owned(),
                secondary: "#16B9E6".to_owned(),
                ..SwarmSkinPalette::default()
            },
            geometry: SwarmSkinGeometry {
                eye_style: SwarmEyeStyle::Pill,
                bevel_depth: 0.0,
                ..SwarmSkinGeometry::default()
            },
            particles: SwarmSkinParticles {
                kind: SwarmParticleKind::None,
                count: 0,
                orbit_speed: 0.0,
            },
            swarm_split: SwarmSplitPolicy::default(),
            motion: SwarmSkinMotion::default(),
            effects: SwarmSkinEffects::default(),
            sprites: None,
            sprite_atlas: None,
        }
    }

    /// Built-in animated skin: **Voxy Studio Mint**.
    #[must_use]
    pub fn voxy_studio_mint_preset() -> Self {
        Self {
            schema: SWARM_SKIN_SCHEMA.to_owned(),
            id: "dcc-mcp.voxy.studio-mint".to_owned(),
            name: "Voxy Studio Mint".to_owned(),
            author: Some("DCC-MCP".to_owned()),
            version: Some("1.1.0".to_owned()),
            body_shape: SwarmBodyShape::VoxySubd,
            palette: SwarmSkinPalette {
                primary: "#10B981".to_owned(),
                secondary: "#047857".to_owned(),
                accent: "#34D399".to_owned(),
                navy: "#064E3B".to_owned(),
                eye: "#ECFDF5".to_owned(),
                pupil: "#064E3B".to_owned(),
                blush: "#6EE7B7".to_owned(),
                ..SwarmSkinPalette::default()
            },
            geometry: SwarmSkinGeometry {
                subd_idle: 0.68,
                subd_work: 0.36,
                breathing_amp: 0.030,
                ..SwarmSkinGeometry::default()
            },
            particles: SwarmSkinParticles {
                kind: SwarmParticleKind::Voxels,
                count: 3,
                orbit_speed: 3.8,
            },
            swarm_split: SwarmSplitPolicy::default(),
            motion: SwarmSkinMotion::default(),
            effects: SwarmSkinEffects::default(),
            sprites: None,
            sprite_atlas: None,
        }
    }

    /// Built-in animated skin: **Voxy Ember Forge** (warm sculpt & render glow).
    #[must_use]
    pub fn voxy_ember_forge_preset() -> Self {
        Self {
            schema: SWARM_SKIN_SCHEMA.to_owned(),
            id: "dcc-mcp.voxy.ember-forge".to_owned(),
            name: "Voxy Ember Forge".to_owned(),
            author: Some("DCC-MCP".to_owned()),
            version: Some("1.1.0".to_owned()),
            body_shape: SwarmBodyShape::VoxySubd,
            palette: SwarmSkinPalette {
                primary: "#F97316".to_owned(),
                secondary: "#C2410C".to_owned(),
                accent: "#FACC15".to_owned(),
                navy: "#2A1208".to_owned(),
                eye: "#FFF7ED".to_owned(),
                pupil: "#2A1208".to_owned(),
                blush: "#FB7185".to_owned(),
                ..SwarmSkinPalette::default()
            },
            geometry: SwarmSkinGeometry {
                subd_idle: 0.60,
                subd_work: 0.28,
                bevel_depth: 0.18,
                breathing_amp: 0.036,
                stretch_max: 0.30,
                ..SwarmSkinGeometry::default()
            },
            particles: SwarmSkinParticles {
                kind: SwarmParticleKind::Voxels,
                count: 4,
                orbit_speed: 4.8,
            },
            swarm_split: SwarmSplitPolicy {
                mother_radius: 28.0,
                sub_agent_radius: 19.0,
                inherit_body_shape: true,
            },
            motion: SwarmSkinMotion {
                idle_animation: SwarmIdleAnimation::BouncyHop,
                celebrate_animation: SwarmCelebrateAnimation::SparkleRise,
                ..SwarmSkinMotion::default()
            },
            effects: SwarmSkinEffects {
                click_burst: SwarmBurstKind::Sparks,
                ..SwarmSkinEffects::default()
            },
            sprites: None,
            sprite_atlas: None,
        }
    }

    /// Built-in animated skin: **Voxy Hyper Violet** (neon dark-studio visor Voxy).
    #[must_use]
    pub fn voxy_hyper_violet_preset() -> Self {
        Self {
            schema: SWARM_SKIN_SCHEMA.to_owned(),
            id: "dcc-mcp.voxy.hyper-violet".to_owned(),
            name: "Voxy Hyper Violet".to_owned(),
            author: Some("DCC-MCP".to_owned()),
            version: Some("1.1.0".to_owned()),
            body_shape: SwarmBodyShape::VoxySubd,
            palette: SwarmSkinPalette {
                primary: "#8B5CF6".to_owned(),
                secondary: "#5B21B6".to_owned(),
                accent: "#22D3EE".to_owned(),
                navy: "#1E103C".to_owned(),
                eye: "#F5F3FF".to_owned(),
                pupil: "#1E103C".to_owned(),
                blush: "#F472B6".to_owned(),
                ..SwarmSkinPalette::default()
            },
            geometry: SwarmSkinGeometry {
                subd_idle: 0.68,
                subd_work: 0.36,
                eye_style: SwarmEyeStyle::Visor,
                breathing_amp: 0.032,
                stretch_max: 0.28,
                ..SwarmSkinGeometry::default()
            },
            particles: SwarmSkinParticles {
                kind: SwarmParticleKind::Voxels,
                count: 3,
                orbit_speed: 4.4,
            },
            swarm_split: SwarmSplitPolicy {
                mother_radius: 28.0,
                sub_agent_radius: 18.5,
                inherit_body_shape: true,
            },
            motion: SwarmSkinMotion {
                celebrate_animation: SwarmCelebrateAnimation::HaloSpin,
                ..SwarmSkinMotion::default()
            },
            effects: SwarmSkinEffects {
                click_burst: SwarmBurstKind::Stars,
                ..SwarmSkinEffects::default()
            },
            sprites: None,
            sprite_atlas: None,
        }
    }

    /// Built-in animated skin: **Voxy Blueprint CAD** (crisp Maya/CAD wireframe cube).
    #[must_use]
    pub fn voxy_blueprint_preset() -> Self {
        Self {
            schema: SWARM_SKIN_SCHEMA.to_owned(),
            id: "dcc-mcp.voxy.blueprint-wire".to_owned(),
            name: "Voxy Blueprint CAD".to_owned(),
            author: Some("DCC-MCP".to_owned()),
            version: Some("1.1.0".to_owned()),
            body_shape: SwarmBodyShape::VoxySubd,
            palette: SwarmSkinPalette {
                primary: "#38BDF8".to_owned(),
                secondary: "#0369A1".to_owned(),
                accent: "#E0F2FE".to_owned(),
                navy: "#082F49".to_owned(),
                eye: "#F0F9FF".to_owned(),
                pupil: "#082F49".to_owned(),
                blush: "#7DD3FC".to_owned(),
                ..SwarmSkinPalette::default()
            },
            geometry: SwarmSkinGeometry {
                subd_idle: 0.30,
                subd_work: 0.16,
                bevel_depth: 0.22,
                eye_style: SwarmEyeStyle::VoxelSquare,
                breathing_amp: 0.024,
                stretch_max: 0.22,
                ..SwarmSkinGeometry::default()
            },
            particles: SwarmSkinParticles {
                kind: SwarmParticleKind::Voxels,
                count: 3,
                orbit_speed: 3.6,
            },
            swarm_split: SwarmSplitPolicy {
                mother_radius: 26.0,
                sub_agent_radius: 17.5,
                inherit_body_shape: true,
            },
            motion: SwarmSkinMotion {
                idle_animation: SwarmIdleAnimation::GentleBob,
                celebrate_animation: SwarmCelebrateAnimation::RingBurst,
                ..SwarmSkinMotion::default()
            },
            effects: SwarmSkinEffects {
                click_burst: SwarmBurstKind::Rings,
                aura_style: SwarmAuraStyle::Corners,
                ..SwarmSkinEffects::default()
            },
            sprites: None,
            sprite_atlas: None,
        }
    }

    /// Resolve a built-in skin preset by short alias or canonical ID.
    #[must_use]
    pub fn from_preset_name(name: &str) -> Option<Self> {
        match name.trim().to_ascii_lowercase().as_str() {
            "voxy" | "dcc-mcp.voxy" | "default" | "b" => Some(Self::voxy_default()),
            "mint" | "voxy-studio-mint" | "dcc-mcp.voxy.studio-mint" => {
                Some(Self::voxy_studio_mint_preset())
            }
            "ember" | "voxy-ember-forge" | "dcc-mcp.voxy.ember-forge" => {
                Some(Self::voxy_ember_forge_preset())
            }
            "violet" | "voxy-hyper-violet" | "dcc-mcp.voxy.hyper-violet" => {
                Some(Self::voxy_hyper_violet_preset())
            }
            "blueprint" | "voxy-blueprint-wire" | "dcc-mcp.voxy.blueprint-wire" => {
                Some(Self::voxy_blueprint_preset())
            }
            "orb" | "orb-companion" | "dcc-mcp.orb" => Some(Self::orb_preset()),
            "prism" | "diamond-prism" | "dcc-mcp.prism" => Some(Self::prism_preset()),
            "hexie" | "dcc-mcp.hexie" | "a" => Some(Self::hexie_preset()),
            "nody" | "dcc-mcp.nody" | "c" => Some(Self::nody_preset()),
            "goop" | "dcc-mcp.goop" => Some(Self::goop_preset()),
            _ => None,
        }
    }

    /// Parse and normalize a `dcc-cua.skin.v1` JSON string.
    pub fn from_json_str(raw: &str) -> Result<Self, String> {
        let parsed: Self = serde_json::from_str(raw).map_err(|e| format!("invalid skin json: {e}"))?;
        if parsed.schema != SWARM_SKIN_SCHEMA {
            return Err(format!(
                "unsupported skin schema '{}' (expected '{SWARM_SKIN_SCHEMA}')",
                parsed.schema
            ));
        }
        Ok(parsed.normalized())
    }

    /// Clamp numeric geometry/motion/effect bounds and sanitize text/colors/sprites safely.
    #[must_use]
    pub fn normalized(mut self) -> Self {
        self.id = sanitize_display_text(&self.id, MAX_AGENT_ID_CHARS);
        if self.id.is_empty() {
            self.id = "dcc-mcp.custom".to_owned();
        }
        self.name = sanitize_display_text(&self.name, 48);
        if self.name.is_empty() {
            self.name = self.id.clone();
        }
        self.author = self
            .author
            .as_deref()
            .map(|v| sanitize_display_text(v, 64))
            .filter(|v| !v.is_empty());
        self.geometry.subd_idle = self.geometry.subd_idle.clamp(0.08, 0.92);
        self.geometry.subd_work = self.geometry.subd_work.clamp(0.08, 0.92);
        self.geometry.bevel_depth = self.geometry.bevel_depth.clamp(0.0, 0.35);
        self.geometry.smin_pair_k = self.geometry.smin_pair_k.clamp(0.0, 1.2);
        self.geometry.smin_latch_k = self.geometry.smin_latch_k.clamp(0.0, 1.2);
        self.geometry.breathing_amp = self.geometry.breathing_amp.clamp(0.0, 0.08);
        self.geometry.stretch_max = self.geometry.stretch_max.clamp(0.0, 0.40);
        self.particles.count = self.particles.count.min(4);
        self.particles.orbit_speed = self.particles.orbit_speed.clamp(0.0, 8.0);
        self.swarm_split.mother_radius = self.swarm_split.mother_radius.clamp(12.0, 40.0);
        self.swarm_split.sub_agent_radius = self.swarm_split.sub_agent_radius.clamp(10.0, 32.0);

        // Motion bounds
        self.motion.hover_amp = finite_clamp(self.motion.hover_amp, 0.0, 2.5, 1.0);
        self.motion.hop_height = finite_clamp(self.motion.hop_height, 0.0, 2.5, 1.0);
        self.motion.gaze_strength = finite_clamp(self.motion.gaze_strength, 0.0, 2.0, 1.0);
        self.motion.blink_interval_secs =
            finite_clamp(self.motion.blink_interval_secs, 0.0, 12.0, 3.6);
        self.motion.spring_omega = finite_clamp(self.motion.spring_omega, 8.0, 48.0, 24.0);
        self.motion.pulse_pop_scale = finite_clamp(self.motion.pulse_pop_scale, 0.0, 0.35, 0.11);

        // Effects bounds & sanitization
        self.effects.celebrate_count = self.effects.celebrate_count.min(12);
        self.effects.celebrate_colors = self
            .effects
            .celebrate_colors
            .into_iter()
            .filter(|hex| parse_hex_rgb(hex).is_some())
            .take(8)
            .collect();
        self.effects.pill_bg = self
            .effects
            .pill_bg
            .filter(|hex| parse_hex_rgb(hex).is_some());
        self.effects.pill_text = self
            .effects
            .pill_text
            .filter(|hex| parse_hex_rgb(hex).is_some());
        self.effects.impression_overrides = self
            .effects
            .impression_overrides
            .into_iter()
            .filter_map(|(k, mut ov)| {
                let key = sanitize_display_text(&k, MAX_MODIFIER_CHARS).to_ascii_lowercase();
                if key.is_empty() {
                    return None;
                }
                ov.color = ov.color.filter(|hex| parse_hex_rgb(hex).is_some());
                ov.badge = ov
                    .badge
                    .as_deref()
                    .map(|b| sanitize_display_text(b, MAX_BADGE_CHARS))
                    .filter(|b| !b.is_empty());
                ov.radius_scale = ov
                    .radius_scale
                    .filter(|v| v.is_finite())
                    .map(|v| v.clamp(0.5, 2.0));
                Some((key, ov))
            })
            .take(MAX_IMPRESSION_OVERRIDES)
            .collect();

        // Sprite bounds & fail-closed source sanitization
        if let Some(ref mut sprites) = self.sprites {
            sprites.idle = sanitize_sprite_source(sprites.idle.take());
            sprites.work = sanitize_sprite_source(sprites.work.take());
            sprites.look = sanitize_sprite_source(sprites.look.take());
            sprites.happy = sanitize_sprite_source(sprites.happy.take());
            sprites.warn = sanitize_sprite_source(sprites.warn.take());
            sprites.scale = finite_clamp(sprites.scale, 0.5, 2.0, 1.15);
        }
        // Multi-frame sprite atlas bounds & fail-closed source sanitization
        if let Some(mut atlas) = self.sprite_atlas.take() {
            if let Some(clean_img) = sanitize_atlas_source(&atlas.image) {
                atlas.image = clean_img;
                atlas.cols = atlas.cols.clamp(1, 32);
                atlas.rows = match atlas.format {
                    SwarmAtlasFormat::CodexV1 => atlas.rows.clamp(1, 32),
                    SwarmAtlasFormat::CodexV2 => atlas.rows.clamp(1, 32),
                    SwarmAtlasFormat::CustomGrid => atlas.rows.clamp(1, 32),
                };
                atlas.fps = finite_clamp(atlas.fps, 1.0, 30.0, 9.0);
                atlas.scale = finite_clamp(atlas.scale, 0.5, 2.5, 0.98);
                let max_row = atlas.rows.saturating_sub(1);
                let max_cols = atlas.cols.max(1);
                atlas.states = atlas
                    .states
                    .into_iter()
                    .filter_map(|(k, v)| {
                        let key = sanitize_display_text(&k, 24).to_ascii_lowercase();
                        if key.is_empty() {
                            return None;
                        }
                        Some((
                            key,
                            SwarmAtlasRow {
                                row: v.row.min(max_row),
                                frames: v.frames.clamp(1, max_cols),
                            },
                        ))
                    })
                    .take(24)
                    .collect();
                self.sprite_atlas = Some(atlas);
            }
        }
        self
    }

    #[must_use]
    pub fn primary_rgb(&self) -> (u8, u8, u8) {
        parse_hex_rgb(&self.palette.primary).unwrap_or((0x16, 0xB9, 0xE6))
    }

    #[must_use]
    pub fn secondary_rgb(&self) -> (u8, u8, u8) {
        parse_hex_rgb(&self.palette.secondary).unwrap_or((0x0A, 0x74, 0xDA))
    }

    #[must_use]
    pub fn accent_rgb(&self) -> (u8, u8, u8) {
        parse_hex_rgb(&self.palette.accent).unwrap_or((0x14, 0x9C, 0x9C))
    }

    #[must_use]
    pub fn navy_rgb(&self) -> (u8, u8, u8) {
        parse_hex_rgb(&self.palette.navy).unwrap_or((0x0B, 0x1F, 0x45))
    }

    #[must_use]
    pub fn eye_rgb(&self) -> (u8, u8, u8) {
        parse_hex_rgb(&self.palette.eye).unwrap_or((0xE9, 0xF6, 0xFB))
    }

    #[must_use]
    pub fn pupil_rgb(&self) -> (u8, u8, u8) {
        parse_hex_rgb(&self.palette.pupil).unwrap_or((0x0B, 0x1F, 0x45))
    }

    #[must_use]
    pub fn blush_rgb(&self) -> (u8, u8, u8) {
        parse_hex_rgb(&self.palette.blush).unwrap_or((0x5E, 0xEA, 0xD4))
    }

    #[must_use]
    pub fn tab_rgb(&self) -> (u8, u8, u8) {
        parse_hex_rgb(&self.palette.tab).unwrap_or((0x3A, 0x3D, 0x42))
    }

    #[must_use]
    pub fn success_rgb(&self) -> (u8, u8, u8) {
        parse_hex_rgb(&self.palette.success).unwrap_or((0x34, 0xD3, 0x99))
    }

    #[must_use]
    pub fn warn_rgb(&self) -> (u8, u8, u8) {
        parse_hex_rgb(&self.palette.warn).unwrap_or((0xF5, 0x9E, 0x0B))
    }

    #[must_use]
    pub fn pill_bg_rgb(&self) -> (u8, u8, u8) {
        self.effects
            .pill_bg
            .as_deref()
            .and_then(parse_hex_rgb)
            .unwrap_or((11, 22, 42))
    }

    #[must_use]
    pub fn pill_text_rgb(&self) -> (u8, u8, u8) {
        self.effects
            .pill_text
            .as_deref()
            .and_then(parse_hex_rgb)
            .unwrap_or((248, 250, 255))
    }

    /// Resolve celebration confetti/sparkle palette (skin custom `effects.celebrate_colors` or festive default).
    #[must_use]
    pub fn celebrate_palette_rgb(&self, agent_rgb: (u8, u8, u8)) -> Vec<(u8, u8, u8)> {
        let custom: Vec<(u8, u8, u8)> = self
            .effects
            .celebrate_colors
            .iter()
            .filter_map(|hex| parse_hex_rgb(hex))
            .collect();
        if !custom.is_empty() {
            return custom;
        }
        vec![
            agent_rgb,
            self.success_rgb(),
            (250, 204, 21),
            (56, 189, 248),
            (244, 63, 94),
            self.eye_rgb(),
        ]
    }

    /// Look up a declarative per-impression or per-modifier override in `effects.impression_overrides`.
    #[must_use]
    pub fn resolve_impression_override(
        &self,
        signal: Option<&SwarmSignalSlot>,
    ) -> Option<&SwarmImpressionOverride> {
        let sig = signal?;
        if let Some(mod_name) = sig.modifier.as_deref() {
            let key = mod_name.trim().to_ascii_lowercase();
            if let Some(ov) = self.effects.impression_overrides.get(&key) {
                return Some(ov);
            }
        }
        let imp_key = sig.impression.as_str();
        self.effects.impression_overrides.get(imp_key)
    }

    /// Resolve a role/modifier/agent color using the skin pack's own role map & swarm palette.
    #[must_use]
    pub fn resolve_agent_rgb(
        &self,
        agent_id: &str,
        explicit_hex: Option<&str>,
        role: Option<&str>,
    ) -> (u8, u8, u8) {
        if let Some(rgb) = explicit_hex.and_then(parse_hex_rgb) {
            return rgb;
        }
        if let Some(role_key) = role {
            let lower = role_key.trim().to_ascii_lowercase();
            if let Some(rgb) = self
                .palette
                .role_colors
                .get(&lower)
                .and_then(|hex| parse_hex_rgb(hex))
            {
                return rgb;
            }
        }
        if !self.palette.swarm_palette.is_empty() {
            let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
            for byte in agent_id.as_bytes() {
                hash ^= u64::from(*byte);
                hash = hash.wrapping_mul(0x0100_0000_01b3);
            }
            let idx = (hash as usize) % self.palette.swarm_palette.len();
            if let Some(rgb) = parse_hex_rgb(&self.palette.swarm_palette[idx]) {
                return rgb;
            }
        }
        self.primary_rgb()
    }
}

fn finite_clamp(v: f32, lo: f32, hi: f32, fallback: f32) -> f32 {
    if v.is_finite() {
        v.clamp(lo, hi)
    } else {
        fallback
    }
}

/// Accept only bounded inline PNG/WebP data URIs or safe relative `.png` paths (no remote URLs or `..` escapes).
fn sanitize_sprite_source(raw: Option<String>) -> Option<String> {
    let trimmed = raw?.trim().to_owned();
    if trimmed.is_empty() || trimmed.len() > MAX_SPRITE_DATA_BYTES {
        return None;
    }
    if trimmed.starts_with("data:image/png;base64,")
        || trimmed.starts_with("data:image/webp;base64,")
    {
        return Some(trimmed);
    }
    // Reject URLs, absolute paths, drive prefixes, and parent directory traversal
    if trimmed.contains("://")
        || trimmed.starts_with("data:")
        || trimmed.starts_with('/')
        || trimmed.starts_with('\\')
        || trimmed.contains(':')
        || trimmed.contains("..")
        || trimmed.len() > 256
    {
        return None;
    }
    let lower = trimmed.to_ascii_lowercase();
    if lower.ends_with(".png") {
        Some(trimmed)
    } else {
        None
    }
}

/// Accept bounded inline PNG/WebP data URIs (up to 4 MiB) or safe relative `.png`/`.webp` paths
/// for multi-frame Codex / custom sprite atlases.
fn sanitize_atlas_source(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.len() > MAX_ATLAS_DATA_BYTES {
        return None;
    }
    if trimmed.starts_with("data:image/png;base64,")
        || trimmed.starts_with("data:image/webp;base64,")
    {
        return Some(trimmed.to_owned());
    }
    if trimmed.contains("://")
        || trimmed.starts_with("data:")
        || trimmed.starts_with('/')
        || trimmed.starts_with('\\')
        || trimmed.contains(':')
        || trimmed.contains("..")
        || trimmed.len() > 256
    {
        return None;
    }
    let lower = trimmed.to_ascii_lowercase();
    if lower.ends_with(".png") || lower.ends_with(".webp") {
        Some(trimmed.to_owned())
    } else {
        None
    }
}

/// Emotional expression state for companion cursors.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SwarmGoopMood {
    #[default]
    Idle,
    Look,
    Work,
    Happy,
    Shy,
    Blink,
    Warn,
}

/// Minimal geometric DCC specialty badge perched on a companion's Crown anchor.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SwarmGoopCrown {
    #[default]
    None,
    Joint,
    Clay,
    Spark,
    Node,
    Cam,
}

/// Domain originating a live companion signal-slot update.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SwarmSignalDomain {
    #[default]
    Dcc,
    Browser,
    Desktop,
    Generic,
}

/// Semantic cursor impression & DCC/Browser operation state driven via the signal slot.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SwarmCursorImpression {
    #[default]
    Idle,
    Pointer,
    Select,
    Grab,
    Click,
    Type,
    Wait,
    Scroll,
    Extract,
    Smooth,
    Sculpt,
    Extrude,
    Bevel,
    Mirror,
    Array,
    Boolean,
    Rig,
    Uv,
    Light,
    Render,
    Sim,
    Done,
    Warn,
}

impl SwarmCursorImpression {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Idle => "idle",
            Self::Pointer => "pointer",
            Self::Select => "select",
            Self::Grab => "grab",
            Self::Click => "click",
            Self::Type => "type",
            Self::Wait => "wait",
            Self::Scroll => "scroll",
            Self::Extract => "extract",
            Self::Smooth => "smooth",
            Self::Sculpt => "sculpt",
            Self::Extrude => "extrude",
            Self::Bevel => "bevel",
            Self::Mirror => "mirror",
            Self::Array => "array",
            Self::Boolean => "boolean",
            Self::Rig => "rig",
            Self::Uv => "uv",
            Self::Light => "light",
            Self::Render => "render",
            Self::Sim => "sim",
            Self::Done => "done",
            Self::Warn => "warn",
        }
    }
}

/// Structured live signal slot allowing DCC adapters (Maya / Blender / Houdini /
/// 3ds Max / ZBrush / Nuke) and Browser agents to drive companion morphology,
/// Subdivision level (`0..=3`), active modifier badges, symmetry, and auras.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct SwarmSignalSlot {
    #[serde(default)]
    pub domain: SwarmSignalDomain,
    #[serde(default)]
    pub impression: SwarmCursorImpression,
    /// Live Catmull-Clark / Subdivision level (`0` = sharp voxel cage, `3` = plush smooth puff).
    #[serde(default)]
    pub subd_level: Option<u8>,
    /// Active DCC modifier or operation key (e.g. `subsurf`, `mirror`, `bevel`, `array`, `boolean`, `solidify`).
    #[serde(default)]
    pub modifier: Option<String>,
    /// Continuous normalized tool strength (`0.0..=1.0`, scales brush/smooth/modifier aura).
    #[serde(default)]
    pub intensity: Option<f32>,
    /// True when live mirror/symmetry mode is enabled in the DCC tool.
    #[serde(default)]
    pub symmetry: Option<bool>,
    /// True when wireframe/cage display is toggled (draws crisp corner cage ticks on Voxy).
    #[serde(default)]
    pub wireframe: Option<bool>,
    /// Short live signal badge text (e.g. `"SubD 2"`, `"Mirror X"`, `"DOM Snap"`).
    #[serde(default)]
    pub badge: Option<String>,
}

impl SwarmSignalSlot {
    #[must_use]
    pub fn normalized(mut self) -> Self {
        self.subd_level = self.subd_level.map(|lvl| lvl.min(3));
        self.modifier = self
            .modifier
            .as_deref()
            .map(|value| sanitize_display_text(value, MAX_MODIFIER_CHARS))
            .filter(|value| !value.is_empty());
        self.intensity = self
            .intensity
            .filter(|v| v.is_finite())
            .map(|v| v.clamp(0.0, 1.0));
        self.badge = self
            .badge
            .as_deref()
            .map(|value| sanitize_display_text(value, MAX_BADGE_CHARS))
            .filter(|value| !value.is_empty());
        self
    }
}

/// Dynamic runtime settings for one Swarm Cursor overlay session.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct SwarmOverlaySettings {
    #[serde(default)]
    pub cursor_style: Option<SwarmCursorStyle>,
    /// Preset alias (`"voxy"`, `"hexie"`, `"nody"`), `codex:<id>`, or skin identifier.
    #[serde(default)]
    pub skin_name: Option<String>,
    /// Full declarative `dcc-cua.skin.v1` pack overriding geometry, palette, and particles.
    #[serde(default)]
    pub skin: Option<SwarmSkinSpec>,
    #[serde(default)]
    pub lod: Option<SwarmCursorLod>,
    #[serde(default)]
    pub dock: Option<SwarmDockMode>,
    #[serde(default)]
    pub hud_title: Option<String>,
    #[serde(default)]
    pub metrics_text: Option<String>,
    /// User scale multiplier for companion/agent cursor size (`0.5..=2.5`, default `1.0`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cursor_scale: Option<f32>,
    /// User scale multiplier for label/pill/HUD typography (`0.6..=2.2`, default `1.0`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub font_scale: Option<f32>,
    /// Automatically scale cursor & font size across 1K/2K/4K displays (`true` by default).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub adaptive_resolution: Option<bool>,
    /// Baseline logical viewport height for `1.0x` adaptive scaling (default `1080`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reference_height: Option<u32>,
}

impl SwarmOverlaySettings {
    #[must_use]
    pub fn normalized(mut self) -> Self {
        self.skin_name = self
            .skin_name
            .as_deref()
            .map(|value| sanitize_display_text(value, MAX_AGENT_ID_CHARS))
            .filter(|value| !value.is_empty());
        self.skin = self.skin.map(SwarmSkinSpec::normalized);
        self.hud_title = self
            .hud_title
            .as_deref()
            .map(|value| sanitize_display_text(value, MAX_HUD_TEXT_CHARS))
            .filter(|value| !value.is_empty());
        self.metrics_text = self
            .metrics_text
            .as_deref()
            .map(|value| sanitize_display_text(value, MAX_HUD_TEXT_CHARS))
            .filter(|value| !value.is_empty());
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
        self
    }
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
            .filter(|s| !s.is_empty() && s.len() <= 512)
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
}

/// Coordinate space of a Swarm Cursor event.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SwarmCursorSpace {
    /// Normalized `[0.0, 1.0]` relative to the bound target window bounds.
    #[default]
    WindowNormalized,
    /// Physical pixels relative to the bound target window top-left corner.
    WindowPx,
    /// Physical pixels on the virtual desktop.
    ScreenPx,
}

/// Visual cursor glyph that communicates the active agent tool.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SwarmCursorTool {
    #[default]
    Pointer,
    Click,
    Drag,
    Brush,
    Pen,
    NodeWire,
    RigAxis,
    Type,
    Inspect,
}

/// Transient visual feedback triggered when an event arrives.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SwarmCursorEffect {
    #[default]
    None,
    Pulse,
    Trail,
    RubberBand,
    KeyCombo,
}

/// One fire-and-forget visual telemetry update for a single parallel agent cursor.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SwarmCursorEvent {
    pub agent_id: String,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub avatar: Option<String>,
    #[serde(default)]
    pub color: Option<String>,
    #[serde(default)]
    pub window_handle: Option<u64>,
    #[serde(default)]
    pub space: SwarmCursorSpace,
    #[serde(default)]
    pub x: f64,
    #[serde(default)]
    pub y: f64,
    #[serde(default)]
    pub highlight_rect: Option<[f64; 4]>,
    #[serde(default)]
    pub zone_rect: Option<[f64; 4]>,
    #[serde(default)]
    pub rubber_band_from: Option<[f64; 2]>,
    #[serde(default)]
    pub handoff_from: Option<[f64; 2]>,
    #[serde(default)]
    pub role: Option<String>,
    #[serde(default)]
    pub tool: SwarmCursorTool,
    #[serde(default)]
    pub verb: Option<String>,
    #[serde(default)]
    pub detail: Option<String>,
    #[serde(default)]
    pub progress: Option<f32>,
    #[serde(default)]
    pub progress_target: Option<f32>,
    #[serde(default)]
    pub progress_duration_ms: Option<u32>,
    #[serde(default)]
    pub path: Vec<[f64; 2]>,
    #[serde(default)]
    pub path_duration_ms: Option<u32>,
    #[serde(default)]
    pub effect: SwarmCursorEffect,
    #[serde(default)]
    pub mood: Option<SwarmGoopMood>,
    #[serde(default)]
    pub crown: Option<SwarmGoopCrown>,
    #[serde(default)]
    pub latch_anchor: Option<[f64; 2]>,
    #[serde(default)]
    pub look_at: Option<[f64; 2]>,
    #[serde(default)]
    pub radius: Option<f32>,
    /// Optional parent/mother agent ID when splitting a multi-agent swarm from Mother Voxy.
    #[serde(default)]
    pub parent_id: Option<String>,
    /// Structured live DCC/Browser signal slot (SubD smooth level, modifiers, symmetry, impressions).
    #[serde(default)]
    pub signal: Option<SwarmSignalSlot>,
    #[serde(default)]
    pub keys: Vec<String>,
    #[serde(default)]
    pub ttl_ms: Option<u64>,
    #[serde(default)]
    pub remove: bool,
}

/// JSONL stream message accepted by `dcc-cua swarm-cursors` and browser bridges.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum SwarmCursorCommand {
    Control { cmd: SwarmControlVerb },
    Configure { configure: SwarmOverlaySettings },
    Batch { batch: Vec<SwarmCursorEvent> },
    Event(Box<SwarmCursorEvent>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SwarmControlVerb {
    Clear,
    Quit,
}

/// Sanitize user/agent display text by stripping control and bidi override chars.
#[must_use]
pub fn sanitize_display_text(input: &str, max_chars: usize) -> String {
    input
        .chars()
        .filter(|character| {
            !character.is_control()
                && !matches!(
                    *character,
                    '\u{2028}'
                        | '\u{2029}'
                        | '\u{200e}'
                        | '\u{200f}'
                        | '\u{202a}'..='\u{202e}'
                        | '\u{2066}'..='\u{2069}'
                )
        })
        .take(max_chars)
        .collect::<String>()
        .trim()
        .to_owned()
}

/// Parse `#RRGGBB` hex color into `(r, g, b)`.
#[must_use]
pub fn parse_hex_rgb(hex: &str) -> Option<(u8, u8, u8)> {
    let trimmed = hex.trim().strip_prefix('#').unwrap_or(hex.trim());
    if trimmed.len() != 6 || !trimmed.is_ascii() {
        return None;
    }
    let r = u8::from_str_radix(&trimmed[0..2], 16).ok()?;
    let g = u8::from_str_radix(&trimmed[2..4], 16).ok()?;
    let b = u8::from_str_radix(&trimmed[4..6], 16).ok()?;
    Some((r, g, b))
}

/// Deterministic vibrant accent color from an `agent_id`.
#[must_use]
pub fn default_agent_rgb(agent_id: &str) -> (u8, u8, u8) {
    const PALETTE: &[(u8, u8, u8)] = &[
        (0x7C, 0x5C, 0xFF), // Vivid Violet (Sculptor)
        (0x00, 0xC2, 0xFF), // Electric Cyan (CurveTech)
        (0xFF, 0x9F, 0x1C), // Warm Amber (Rigger)
        (0x10, 0xB9, 0x81), // Emerald (Lookdev / Browser)
        (0xF4, 0x3F, 0x5E), // Coral Rose (Animator / FACS)
        (0x3B, 0x82, 0xF6), // Cobalt Blue (Layout)
        (0xA8, 0x55, 0xF7), // Orchid Purple (GeoNodes)
        (0x14, 0xB8, 0xA6), // Teal (SkinWeight)
        (0xEC, 0x48, 0x99), // Magenta Pink (BlendShape)
        (0xEA, 0xB3, 0x08), // Solar Gold (Lighting)
        (0x22, 0xC5, 0x5E), // Neon Mint (SymmetryQA)
        (0xF9, 0x73, 0x16), // Tangerine (Cloth / Sim)
        (0x06, 0xB6, 0xD4), // Sky Aqua (Vision)
        (0x8B, 0x5C, 0xF6), // Indigo Glow (Shader)
        (0xFB, 0x71, 0x85), // Salmon Pink (Lip/Eye)
        (0x38, 0xBD, 0xF8), // Ice Blue (Camera)
    ];
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in agent_id.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    PALETTE[(hash as usize) % PALETTE.len()]
}

impl SwarmCursorEvent {
    /// Validate and normalize fields in-place before passing to any renderer.
    pub fn normalized(mut self) -> Result<Self, String> {
        self.agent_id = sanitize_display_text(&self.agent_id, MAX_AGENT_ID_CHARS);
        if self.agent_id.is_empty() {
            return Err("agent_id must be a non-empty printable identifier".into());
        }
        if !self.remove && (!self.x.is_finite() || !self.y.is_finite()) {
            return Err("cursor x and y must be finite numbers".into());
        }
        if let Some(rect) = self.highlight_rect
            && (!rect.iter().all(|v| v.is_finite()) || rect[2] <= 0.0 || rect[3] <= 0.0)
        {
            self.highlight_rect = None;
        }
        if let Some(rect) = self.zone_rect
            && (!rect.iter().all(|v| v.is_finite()) || rect[2] <= 0.0 || rect[3] <= 0.0)
        {
            self.zone_rect = None;
        }
        if let Some(origin) = self.rubber_band_from
            && !origin.iter().all(|v| v.is_finite())
        {
            self.rubber_band_from = None;
        }
        if let Some(origin) = self.handoff_from
            && !origin.iter().all(|v| v.is_finite())
        {
            self.handoff_from = None;
        }
        if let Some(anchor) = self.latch_anchor
            && !anchor.iter().all(|v| v.is_finite())
        {
            self.latch_anchor = None;
        }
        if let Some(target) = self.look_at
            && !target.iter().all(|v| v.is_finite())
        {
            self.look_at = None;
        }
        self.radius = self
            .radius
            .filter(|value| value.is_finite())
            .map(|value| value.clamp(8.0, 48.0));
        self.parent_id = self
            .parent_id
            .as_deref()
            .map(|value| sanitize_display_text(value, MAX_AGENT_ID_CHARS))
            .filter(|value| !value.is_empty());
        self.signal = self.signal.map(SwarmSignalSlot::normalized);
        self.role = self
            .role
            .as_deref()
            .map(|value| sanitize_display_text(value, MAX_ROLE_CHARS))
            .filter(|value| !value.is_empty());
        self.name = self
            .name
            .as_deref()
            .map(|value| sanitize_display_text(value, MAX_NAME_CHARS))
            .filter(|value| !value.is_empty());
        self.avatar = self
            .avatar
            .as_deref()
            .map(|value| sanitize_display_text(value, MAX_AVATAR_CHARS))
            .filter(|value| !value.is_empty());
        self.verb = self
            .verb
            .as_deref()
            .map(|value| sanitize_display_text(value, MAX_VERB_CHARS))
            .filter(|value| !value.is_empty());
        self.detail = self
            .detail
            .as_deref()
            .map(|value| sanitize_display_text(value, MAX_DETAIL_CHARS))
            .filter(|value| !value.is_empty());
        self.progress = self
            .progress
            .filter(|value| value.is_finite())
            .map(|value| value.clamp(0.0, 1.0));
        self.progress_target = self
            .progress_target
            .filter(|value| value.is_finite())
            .map(|value| value.clamp(0.0, 1.0));
        self.progress_duration_ms = self
            .progress_duration_ms
            .map(|ms| ms.clamp(50, MAX_ANIM_DURATION_MS));
        self.path = self
            .path
            .into_iter()
            .filter(|pt| pt[0].is_finite() && pt[1].is_finite())
            .take(MAX_PATH_POINTS)
            .collect();
        self.path_duration_ms = self
            .path_duration_ms
            .map(|ms| ms.clamp(50, MAX_ANIM_DURATION_MS));
        self.keys = self
            .keys
            .into_iter()
            .map(|key| sanitize_display_text(&key, MAX_KEY_CHARS))
            .filter(|key| !key.is_empty())
            .take(MAX_KEYS_COUNT)
            .collect();
        self.ttl_ms = self.ttl_ms.map(|ttl| ttl.clamp(250, MAX_CURSOR_TTL_MS));
        Ok(self)
    }

    #[must_use]
    pub fn resolved_rgb(&self) -> (u8, u8, u8) {
        self.color
            .as_deref()
            .and_then(parse_hex_rgb)
            .unwrap_or_else(|| default_agent_rgb(&self.agent_id))
    }

    #[must_use]
    pub fn resolved_name(&self) -> &str {
        self.name.as_deref().unwrap_or(&self.agent_id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rstest::rstest;

    #[test]
    fn parses_single_event_batch_and_control() {
        let single: SwarmCursorCommand = serde_json::from_str(
            r##"{"agent_id":"sculpt-1","name":"Sculptor","color":"#7C5CFF","x":0.5,"y":0.4,"tool":"brush","verb":"Smooth","progress":0.5,"detail":"Moved to (640, 420)","effect":"pulse"}"##,
        )
        .expect("single event");
        match single {
            SwarmCursorCommand::Event(event) => {
                let event = event.normalized().expect("normalized");
                assert_eq!(event.resolved_name(), "Sculptor");
                assert_eq!(event.resolved_rgb(), (0x7C, 0x5C, 0xFF));
                assert_eq!(event.progress, Some(0.5));
                assert_eq!(event.tool, SwarmCursorTool::Brush);
                assert_eq!(event.effect, SwarmCursorEffect::Pulse);
            }
            other => panic!("unexpected command: {other:?}"),
        }

        let batch: SwarmCursorCommand = serde_json::from_str(
            r#"{"batch":[{"agent_id":"a","x":0.1,"y":0.2},{"agent_id":"b","x":0.8,"y":0.7}]}"#,
        )
        .expect("batch");
        assert!(matches!(batch, SwarmCursorCommand::Batch { batch } if batch.len() == 2));

        let quit: SwarmCursorCommand =
            serde_json::from_str(r#"{"cmd":"quit"}"#).expect("quit command");
        assert_eq!(
            quit,
            SwarmCursorCommand::Control {
                cmd: SwarmControlVerb::Quit
            }
        );

        let cfg: SwarmCursorCommand = serde_json::from_str(
            r#"{"configure":{"lod":"hive","dock":"feed","hud_title":"MAYA PHOTO-FACE SWARM","metrics_text":"MATCH 95.4% · 14 AGENTS"}}"#,
        )
        .expect("configure command");
        match cfg {
            SwarmCursorCommand::Configure { configure } => {
                assert_eq!(configure.lod, Some(SwarmCursorLod::Hive));
                assert_eq!(configure.dock, Some(SwarmDockMode::Feed));
                assert_eq!(configure.hud_title.as_deref(), Some("MAYA PHOTO-FACE SWARM"));
            }
            other => panic!("unexpected command: {other:?}"),
        }

        let ramped: SwarmCursorCommand = serde_json::from_str(
            r#"{"agent_id":"jaw","x":0.4,"y":0.5,"path":[[0.4,0.5],[0.5,0.6]],"path_duration_ms":900,"progress":0.1,"progress_target":0.9,"progress_duration_ms":1200,"handoff_from":[0.2,0.3],"zone_rect":[0.3,0.4,0.2,0.2],"role":"Rig"}"#,
        )
        .expect("ramped event");
        match ramped {
            SwarmCursorCommand::Event(ev) => {
                let ev = ev.normalized().expect("normalized");
                assert_eq!(ev.path.len(), 2);
                assert_eq!(ev.progress_target, Some(0.9));
                assert_eq!(ev.role.as_deref(), Some("Rig"));
                assert!(ev.handoff_from.is_some());
                assert!(ev.zone_rect.is_some());
            }
            other => panic!("unexpected command: {other:?}"),
        }
    }

    #[rstest]
    #[case("Smooth\u{202e}50%", "Smooth50%")]
    #[case("  Moved to X\n\t ", "Moved to X")]
    fn sanitizes_spoofed_display_strings(#[case] raw: &str, #[case] expected: &str) {
        assert_eq!(sanitize_display_text(raw, 48), expected);
    }

    #[test]
    fn voxy_is_default_skin_and_parses_dcc_signal_slots() {
        assert_eq!(SwarmCursorStyle::default(), SwarmCursorStyle::Voxy);
        let default_skin = SwarmSkinSpec::default();
        assert_eq!(default_skin.id, "dcc-mcp.voxy");
        assert_eq!(default_skin.body_shape, SwarmBodyShape::VoxySubd);
        assert_eq!(default_skin.particles.kind, SwarmParticleKind::Voxels);
        assert_eq!(default_skin.primary_rgb(), (0x16, 0xB9, 0xE6));
        assert_eq!(default_skin.secondary_rgb(), (0x0A, 0x74, 0xDA));

        let custom_raw = serde_json::to_string(&SwarmSkinSpec::hexie_preset()).expect("serialize");
        let parsed = SwarmSkinSpec::from_json_str(&custom_raw).expect("parse skin");
        assert_eq!(parsed.body_shape, SwarmBodyShape::HexieProtocol);

        let ev_cmd: SwarmCursorCommand = serde_json::from_str(
            r#"{"agent_id":"voxy-subd","parent_id":"voxy-mother","x":0.4,"y":0.5,"signal":{"domain":"dcc","impression":"smooth","subd_level":5,"modifier":"subsurf","intensity":0.85,"symmetry":true,"wireframe":true,"badge":"SubD 3"}}"#,
        )
        .expect("parse signal slot event");
        match ev_cmd {
            SwarmCursorCommand::Event(ev) => {
                let ev = ev.normalized().expect("normalized");
                assert_eq!(ev.parent_id.as_deref(), Some("voxy-mother"));
                let sig = ev.signal.expect("signal");
                assert_eq!(sig.domain, SwarmSignalDomain::Dcc);
                assert_eq!(sig.impression, SwarmCursorImpression::Smooth);
                assert_eq!(sig.subd_level, Some(3)); // clamped to 0..=3
                assert_eq!(sig.modifier.as_deref(), Some("subsurf"));
                assert_eq!(sig.symmetry, Some(true));
                assert_eq!(sig.wireframe, Some(true));
            }
            other => panic!("unexpected command: {other:?}"),
        }
    }

    #[test]
    fn parses_open_motion_effects_impression_overrides_and_custom_sprites_with_bounds() {
        // Legacy v1 JSON without motion/effects/sprites remains 100% backwards-compatible.
        let minimal_v1 = r##"{
            "schema": "dcc-cua.skin.v1",
            "id": "studio.legacy",
            "name": "Legacy Skin",
            "body_shape": "voxy_subd",
            "palette": {"primary": "#16B9E6", "secondary": "#0A74DA", "eye": "#E9F6FB"}
        }"##;
        let legacy = SwarmSkinSpec::from_json_str(minimal_v1).expect("legacy v1 json parses");
        assert_eq!(legacy.motion.idle_animation, SwarmIdleAnimation::OrbitalHover);
        assert_eq!(legacy.motion.celebrate_animation, SwarmCelebrateAnimation::ConfettiHop);
        assert_eq!(legacy.effects.click_burst, SwarmBurstKind::Voxels);
        assert!(legacy.sprites.is_none());

        // Full open custom-agent pack with motion, effects, impression_overrides, and sprites.
        let open_json = r##"{
            "schema": "dcc-cua.skin.v1",
            "id": "community.custom-bot",
            "name": "Custom Bot",
            "body_shape": "custom_sprite",
            "palette": {"primary": "#22D3EE", "secondary": "#0E7490", "eye": "#FFFFFF"},
            "motion": {
                "idle_animation": "figure8_float",
                "celebrate_animation": "sparkle_rise",
                "hover_amp": 99.0,
                "hop_height": -2.0,
                "gaze_strength": 1.6,
                "gaze_ticks": false,
                "eye_catchlight": false,
                "focused_brows": false,
                "blink_interval_secs": 0.0,
                "spring_omega": 120.0,
                "pulse_pop_scale": 0.9
            },
            "effects": {
                "click_burst": "stars",
                "celebrate_colors": ["#FF00AA", "not-a-hex", "#00FFCC"],
                "celebrate_count": 99,
                "done_badge": "star_orb",
                "aura_style": "corners",
                "show_label_pill": true,
                "pill_bg": "#101828",
                "pill_text": "#F8FAFC",
                "impression_overrides": {
                    "Sculpt": {"color": "#F43F5E", "badge": "Clay+", "radius_scale": 1.35},
                    "subsurf": {"color": "#10B981", "badge": "SmoothHQ", "radius_scale": 9.0}
                }
            },
            "sprites": {
                "idle": "data:image/png;base64,iVBORw0KGgo=",
                "work": "assets/work.png",
                "look": "https://evil.example/remote.png",
                "happy": "../escape.png",
                "flip_with_gaze": true,
                "accent_ring": true,
                "scale": 4.2
            }
        }"##;
        let parsed = SwarmSkinSpec::from_json_str(open_json).expect("open skin json parses");
        assert_eq!(parsed.body_shape, SwarmBodyShape::CustomSprite);
        assert_eq!(parsed.motion.idle_animation, SwarmIdleAnimation::Figure8Float);
        assert_eq!(parsed.motion.celebrate_animation, SwarmCelebrateAnimation::SparkleRise);
        assert!((parsed.motion.hover_amp - 2.5).abs() < 1e-5);
        assert!((parsed.motion.hop_height - 0.0).abs() < 1e-5);
        assert!((parsed.motion.spring_omega - 48.0).abs() < 1e-5);
        assert!((parsed.motion.pulse_pop_scale - 0.35).abs() < 1e-5);
        assert_eq!(parsed.effects.click_burst, SwarmBurstKind::Stars);
        assert_eq!(parsed.effects.celebrate_colors, vec!["#FF00AA", "#00FFCC"]);
        assert_eq!(parsed.effects.celebrate_count, 12);
        assert_eq!(parsed.effects.done_badge, SwarmDoneBadge::StarOrb);
        assert_eq!(parsed.effects.aura_style, SwarmAuraStyle::Corners);
        assert_eq!(parsed.pill_bg_rgb(), (0x10, 0x18, 0x28));
        assert_eq!(parsed.pill_text_rgb(), (0xF8, 0xFA, 0xFC));

        let sig = SwarmSignalSlot {
            impression: SwarmCursorImpression::Sculpt,
            ..SwarmSignalSlot::default()
        };
        let ov = parsed
            .resolve_impression_override(Some(&sig))
            .expect("sculpt override");
        assert_eq!(ov.color.as_deref(), Some("#F43F5E"));
        assert_eq!(ov.badge.as_deref(), Some("Clay+"));
        assert_eq!(ov.radius_scale, Some(1.35));

        let sig_mod = SwarmSignalSlot {
            impression: SwarmCursorImpression::Smooth,
            modifier: Some("SubSurf".to_owned()),
            ..SwarmSignalSlot::default()
        };
        let ov_mod = parsed
            .resolve_impression_override(Some(&sig_mod))
            .expect("modifier override takes priority");
        assert_eq!(ov_mod.radius_scale, Some(2.0)); // clamped from 9.0

        let sprites = parsed.sprites.as_ref().expect("sprites");
        assert!(sprites.idle.as_deref().unwrap().starts_with("data:image/png;base64,"));
        assert_eq!(sprites.work.as_deref(), Some("assets/work.png"));
        assert!(sprites.look.is_none(), "remote URLs must be rejected fail-closed");
        assert!(sprites.happy.is_none(), "path traversal must be rejected fail-closed");
        assert!((sprites.scale - 2.0).abs() < 1e-5);

        // Built-in open presets
        assert_eq!(
            SwarmSkinSpec::from_preset_name("orb").unwrap().body_shape,
            SwarmBodyShape::OrbBot
        );
        assert_eq!(
            SwarmSkinSpec::from_preset_name("prism").unwrap().body_shape,
            SwarmBodyShape::DiamondPrism
        );
    }

    #[test]
    fn parses_and_merges_cua_config_with_bounds_and_precedence() {
        let home_cfg = SwarmCuaConfig::from_json_str(
            r##"{
                "schema": "dcc-cua.config.v1",
                "default_skin": "voxy",
                "skin_search_paths": ["~/my-skins", "shared/skins"],
                "codex_pet_paths": ["~/.codex/pets"],
                "dock": "frame",
                "cursor_scale": 1.15,
                "font_scale": 0.95,
                "adaptive_resolution": true,
                "reference_height": 1080
            }"##,
        )
        .expect("home config parses");

        let env_cfg = SwarmCuaConfig::from_json_str(
            r##"{
                "schema": "dcc-cua.config.v1",
                "default_skin": "codex:boba",
                "skin_search_paths": ["studio/skins", "shared/skins"],
                "cursor_scale": 9.0,
                "font_scale": 0.2,
                "reference_height": 9999
            }"##,
        )
        .expect("env config parses");

        let merged = home_cfg.merge_overlay(env_cfg);
        assert_eq!(merged.default_skin.as_deref(), Some("codex:boba"));
        assert_eq!(
            merged.skin_search_paths,
            vec!["studio/skins", "shared/skins", "~/my-skins"]
        );
        assert_eq!(merged.dock, Some(SwarmDockMode::Frame));
        assert!((merged.cursor_scale.unwrap() - MAX_CURSOR_SCALE).abs() < 1e-5);
        assert!((merged.font_scale.unwrap() - MIN_FONT_SCALE).abs() < 1e-5);
        assert_eq!(merged.reference_height, Some(MAX_REFERENCE_HEIGHT));
        assert_eq!(merged.adaptive_resolution, Some(true));
    }
}
