//! Data-driven extensibility layer for Swarm Companion dynamics, skins, and
//! declarative custom visual FX elements (`dcc-cua.skin.v1` & `SwarmCursorEvent`).
//!
//! Allows studios, DCC plugins, and skin authors to customize physics feel
//! (`dynamics`) and attach arbitrary animated visual elements (`fx_layers` /
//! `custom_fx`) per mood or impression without modifying engine code.

use serde::{Deserialize, Serialize};

use super::{SwarmCursorImpression, SwarmGoopMood, parse_hex_rgb};

/// Maximum declarative FX layers permitted in one skin pack.
pub const MAX_SKIN_FX_LAYERS: usize = 8;
/// Maximum live per-event custom FX elements permitted in one cursor event.
pub const MAX_EVENT_CUSTOM_FX: usize = 6;
/// Maximum primitive instances per custom element (`count`).
pub const MAX_ELEMENT_INSTANCES: u8 = 16;

/// Declarative entrance choreography selectable per skin pack.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SwarmEnterStyle {
    /// Ballistic parabolic drop-in with elastic landing squash & dust spark ring (default).
    #[default]
    BallisticBounce,
    /// Directional warp-in from the nearest window edge with luminous portal ring.
    PortalWarp,
    /// Crisp elastic pop-in right in place (ideal for CAD/Blueprint skins).
    PopIn,
    /// Rises out of a shimmering liquid puddle before solidifying into shape.
    LiquifyRise,
    /// Minimal fade-in only (zero spatial displacement).
    None,
}

/// Declarative exit choreography selectable per skin pack.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SwarmExitStyle {
    /// Anticipation crouch -> hyper-stretch launch -> blazing 4-point supernova star pop (default).
    #[default]
    SupernovaPop,
    /// Clean scale-down fade-out without dramatic burst (minimal/precision skins).
    ShrinkFade,
    /// Exaggerated radial voxel burst pop-out on exit.
    ExplodeOut,
    /// Melts downward into a vanishing puddle on exit.
    MeltAway,
    /// Instant gentle alpha fade.
    None,
}

/// Tunable second-order soft-body physics & VFX scaling parameters for any skin pack.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SwarmDynamicsConfig {
    #[serde(default)]
    pub enter_style: SwarmEnterStyle,
    #[serde(default)]
    pub exit_style: SwarmExitStyle,
    /// Multiplier on squash-and-stretch amplitude (`0.0` = rigid, `1.0` = Pixar default, `2.0` = ultra-cartoon).
    #[serde(default = "default_one_f32")]
    pub squash_intensity: f32,
    /// Second-order spring stiffness for soft-body squash (`60.0..=420.0`, default `210.0`).
    #[serde(default = "default_squash_stiffness")]
    pub squash_stiffness: f32,
    /// Second-order spring damping for soft-body squash (`6.0..=36.0`, default `13.5`).
    #[serde(default = "default_squash_damping")]
    pub squash_damping: f32,
    /// Multiplier on click/explosion/barrier recoil kickback (`0.0..=2.0`, default `1.0`).
    #[serde(default = "default_one_f32")]
    pub recoil_intensity: f32,
    /// Global multiplier on declarative & action VFX scale (`0.0..=2.0`, default `1.0`).
    #[serde(default = "default_one_f32")]
    pub vfx_scale: f32,
    /// Inject a playful jello wobble when decelerating sharply from high travel speed.
    #[serde(default = "default_true_bool")]
    pub braking_wobble: bool,
}

fn default_one_f32() -> f32 {
    1.0
}
fn default_squash_stiffness() -> f32 {
    210.0
}
fn default_squash_damping() -> f32 {
    13.5
}
fn default_true_bool() -> bool {
    true
}

impl Default for SwarmDynamicsConfig {
    fn default() -> Self {
        Self {
            enter_style: SwarmEnterStyle::BallisticBounce,
            exit_style: SwarmExitStyle::SupernovaPop,
            squash_intensity: 1.0,
            squash_stiffness: 210.0,
            squash_damping: 13.5,
            recoil_intensity: 1.0,
            vfx_scale: 1.0,
            braking_wobble: true,
        }
    }
}

impl SwarmDynamicsConfig {
    #[must_use]
    pub fn normalized(mut self) -> Self {
        let clamp = |v: f32, lo: f32, hi: f32, fb: f32| {
            if v.is_finite() { v.clamp(lo, hi) } else { fb }
        };
        self.squash_intensity = clamp(self.squash_intensity, 0.0, 2.0, 1.0);
        self.squash_stiffness = clamp(self.squash_stiffness, 60.0, 420.0, 210.0);
        self.squash_damping = clamp(self.squash_damping, 6.0, 36.0, 13.5);
        self.recoil_intensity = clamp(self.recoil_intensity, 0.0, 2.0, 1.0);
        self.vfx_scale = clamp(self.vfx_scale, 0.0, 2.0, 1.0);
        self
    }
}

/// Declarative geometric primitive renderable by custom skin FX layers or live events.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SwarmElementShape {
    #[default]
    Ring,
    Star,
    Orbiter,
    SparkBurst,
    Halo,
    Scanline,
    BadgeDot,
    Diamond,
}

/// Declarative motion curve driving a [`SwarmCustomElement`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SwarmElementMotion {
    Static,
    #[default]
    Pulse,
    Orbit,
    Rise,
    Sweep,
    Flash,
}

/// Z-ordering layer for a declarative visual element relative to the companion body.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SwarmElementLayer {
    #[default]
    Foreground,
    Background,
}

/// One composable, data-driven visual element attachable via skin `fx_layers` or event `custom_fx`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SwarmCustomElement {
    #[serde(default)]
    pub shape: SwarmElementShape,
    #[serde(default)]
    pub motion: SwarmElementMotion,
    #[serde(default)]
    pub layer: SwarmElementLayer,
    /// Optional `#RRGGBB` override; falls back to the active Agent color.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    /// Radius relative to companion radius (`0.15..=3.2`, default `1.35`).
    #[serde(default = "default_element_radius_ratio")]
    pub radius_ratio: f32,
    /// Animation speed multiplier (`0.1..=8.0`, default `1.8`).
    #[serde(default = "default_element_speed")]
    pub speed: f32,
    /// Instance count for `Orbiter`, `SparkBurst`, `Diamond`, or `Star` (`1..=16`, default `4`).
    #[serde(default = "default_element_count")]
    pub count: u8,
    /// Peak opacity (`0.05..=1.0`, default `0.85`).
    #[serde(default = "default_element_opacity")]
    pub opacity: f32,
    /// Center offset relative to companion radius (`-4.0..=4.0`, default `[0.0, 0.0]`).
    #[serde(default)]
    pub offset: [f32; 2],
}

fn default_element_radius_ratio() -> f32 {
    1.35
}
fn default_element_speed() -> f32 {
    1.8
}
fn default_element_count() -> u8 {
    4
}
fn default_element_opacity() -> f32 {
    0.85
}

impl Default for SwarmCustomElement {
    fn default() -> Self {
        Self {
            shape: SwarmElementShape::Ring,
            motion: SwarmElementMotion::Pulse,
            layer: SwarmElementLayer::Foreground,
            color: None,
            radius_ratio: 1.35,
            speed: 1.8,
            count: 4,
            opacity: 0.85,
            offset: [0.0, 0.0],
        }
    }
}

impl SwarmCustomElement {
    #[must_use]
    pub fn normalized(mut self) -> Self {
        let clamp = |v: f32, lo: f32, hi: f32, fb: f32| {
            if v.is_finite() { v.clamp(lo, hi) } else { fb }
        };
        self.color = self.color.filter(|hex| parse_hex_rgb(hex).is_some());
        self.radius_ratio = clamp(self.radius_ratio, 0.15, 3.2, 1.35);
        self.speed = clamp(self.speed, 0.1, 8.0, 1.8);
        self.count = self.count.clamp(1, MAX_ELEMENT_INSTANCES);
        self.opacity = clamp(self.opacity, 0.05, 1.0, 0.85);
        self.offset = [
            clamp(self.offset[0], -4.0, 4.0, 0.0),
            clamp(self.offset[1], -4.0, 4.0, 0.0),
        ];
        self
    }
}

/// Conditional declarative FX layer attached to a `SwarmSkinSpec`.
///
/// Empty `when_impressions` matches any impression; empty `when_moods` matches any mood.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct SwarmFxLayerSpec {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub when_impressions: Vec<SwarmCursorImpression>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub when_moods: Vec<SwarmGoopMood>,
    #[serde(default)]
    pub element: SwarmCustomElement,
}

impl SwarmFxLayerSpec {
    #[must_use]
    pub fn normalized(mut self) -> Self {
        self.when_impressions.truncate(8);
        self.when_moods.truncate(4);
        self.element = self.element.normalized();
        self
    }

    /// True when this declarative layer should render for the active impression and mood.
    #[must_use]
    pub fn matches(&self, impression: Option<SwarmCursorImpression>, mood: SwarmGoopMood) -> bool {
        let imp_ok = self.when_impressions.is_empty()
            || impression.is_some_and(|imp| self.when_impressions.contains(&imp));
        let mood_ok = self.when_moods.is_empty() || self.when_moods.contains(&mood);
        imp_ok && mood_ok
    }
}
