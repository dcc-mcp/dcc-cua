//! Pure-Rust 2D Signed Distance Field (SDF) + polynomial `smin` skin-driven
//! DCC-MCP companion & Swarm Cursor renderer.
//!
//! Default morphology: **Voxy (SubD Voxel-Puff)** — DCC-MCP's exclusive living
//! Subdivision Default Cube (`sd_round_box` with real-time `subd_level 0..=3`
//! morphing), signature 2.5D left bevel depth, drifting top-left square
//! pixel-voxels, expressive rounded-square voxel eyes, zero dark halo, and
//! full DCC / Browser signal-slot visual impressions (Smooth, Mirror, Bevel,
//! Array, Boolean, Extrude, Sculpt, Rig, UV, Light, Render, Type, Wait, Done).
//!
//! Also supports skin-injected morphologies (`hexie_protocol`, `nody_bezier`,
//! opt-in `goop_cat`) from any `dcc-cua.skin.v1` JSON skin pack.
//!
//! Performance: evaluated strictly inside each companion cluster's tight dirty
//! bounding box (< 0.35ms/frame on CPU for 1..6 agents, zero GPU/VRAM
//! contention with Maya/Blender/Houdini/Unreal viewports).

use dcc_cua_protocol::swarm_cursors::{
    SwarmAuraStyle, SwarmBodyShape, SwarmBurstKind, SwarmCelebrateAnimation, SwarmCursorImpression,
    SwarmDoneBadge, SwarmEyeStyle, SwarmGoopCrown, SwarmGoopMood, SwarmIdleAnimation,
    SwarmParticleKind, SwarmSkinSpec, SwarmSpriteAtlas,
};

use super::canvas::{Canvas, CursorTextLayout, Rgba};
use super::sprites::SpriteCache;
use super::state::{ActiveSwarmCursor, CursorLifecycle, resolve_pill_repulsion};

#[inline]
pub(crate) fn smin(a: f32, b: f32, k: f32) -> f32 {
    if k <= 1e-4 {
        return a.min(b);
    }
    let h = (k - (a - b).abs()).max(0.0) / k;
    a.min(b) - h * h * k * 0.25
}

/// Polynomial smooth minimum returning `(distance, weight_of_b)` where `weight_of_b` is in `0..=1`.
#[inline]
pub(crate) fn smin_blend(a: f32, b: f32, k: f32) -> (f32, f32) {
    if k <= 1e-4 {
        return if a <= b { (a, 0.0) } else { (b, 1.0) };
    }
    let h = (0.5 + 0.5 * (b - a) / k).clamp(0.0, 1.0);
    let d = b * (1.0 - h) + a * h - k * h * (1.0 - h);
    (d, 1.0 - h)
}

#[inline]
fn sd_capsule(px: f32, py: f32, ax: f32, ay: f32, bx: f32, by: f32, r: f32) -> f32 {
    let pax = px - ax;
    let pay = py - ay;
    let bax = bx - ax;
    let bay = by - ay;
    let denom = (bax * bax + bay * bay).max(1e-6);
    let h = ((pax * bax + pay * bay) / denom).clamp(0.0, 1.0);
    (pax - bax * h).hypot(pay - bay * h) - r
}

#[inline]
fn sd_round_box(px: f32, py: f32, cx: f32, cy: f32, hx: f32, hy: f32, rad: f32) -> f32 {
    let qx = (px - cx).abs() - (hx - rad).max(0.0);
    let qy = (py - cy).abs() - (hy - rad).max(0.0);
    let outside = qx.max(0.0).hypot(qy.max(0.0));
    let inside = qx.max(qy).min(0.0);
    outside + inside - rad
}

/// Vertical regular hexagon SDF (pointy top/bottom matching the official MCP hexagon),
/// softly rounded by `corner_r`.
#[inline]
fn sd_rounded_hexagon(lx: f32, ly: f32, r: f32, corner_r: f32) -> f32 {
    // Rotate 90deg so vertices sit at top/bottom (-y/+y), flat sides on left/right
    let mut px = ly.abs();
    let mut py = lx.abs();
    const KX: f32 = -0.866_025_4;
    const KY: f32 = 0.5;
    const KZ: f32 = 0.577_350_26;
    let dot = 2.0 * (KX * px + KY * py).min(0.0);
    px -= dot * KX;
    py -= dot * KY;
    let clamped_x = px.clamp(-KZ * r, KZ * r);
    let dx = px - clamped_x;
    let dy = py - r;
    let d = dx.hypot(dy) * dy.signum();
    d - corner_r
}

/// Faceted isometric rhombus/diamond prism SDF softly rounded by `corner_r`.
#[inline]
fn sd_rounded_diamond(lx: f32, ly: f32, hx: f32, hy: f32, corner_r: f32) -> f32 {
    let px = lx.abs();
    let py = ly.abs();
    let ndot = (hx * (px - hx) - hy * (py - hy)) / (hx * hx + hy * hy).max(1e-5);
    let h = ndot.clamp(-1.0, 1.0);
    let dx = px - 0.5 * hx * (1.0 - h);
    let dy = py - 0.5 * hy * (1.0 + h);
    let d = dx.hypot(dy) * (px * hy + py * hx - hx * hy).signum();
    d - corner_r
}

#[inline]
fn mix_rgb(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    let u = t.clamp(0.0, 1.0);
    [
        a[0] + (b[0] - a[0]) * u,
        a[1] + (b[1] - a[1]) * u,
        a[2] + (b[2] - a[2]) * u,
    ]
}

#[inline]
fn rgb_f32(rgb: (u8, u8, u8)) -> [f32; 3] {
    [f32::from(rgb.0), f32::from(rgb.1), f32::from(rgb.2)]
}

struct CompanionNode {
    cx: f32,
    cy: f32,
    r: f32,
    rgb: [f32; 3],
    side_rgb: [f32; 3],
    accent_rgb: [f32; 3],
    navy_rgb: [f32; 3],
    tab_rgb: [f32; 3],
    opacity: f32,
    body_shape: SwarmBodyShape,
    subd_ratio: f32,
    bevel_depth: f32,
    smin_pair_k: f32,
    smin_latch_k: f32,
    // Velocity squash-and-stretch orthonormal frame
    dir_x: f32,
    dir_y: f32,
    stretch: f32,
    squash: f32,
    // Expressive 2.5D head-turn gaze direction
    look_dx: f32,
    look_dy: f32,
    gaze_strength: f32,
    // True when rendered as a user-supplied PNG sprite or animated spritesheet atlas
    use_custom_sprite: bool,
    use_sprite_atlas: bool,
    // Optional legacy window edge latch tab + stretch ratio (GoopCat only!)
    latch: Option<[f32; 2]>,
    latch_dist: f32,
    is_latched: bool,
    // Trailing snap-off droplet
    droplet: Option<[f32; 3]>,
}

impl CompanionNode {
    fn from_cursor(
        c: &ActiveSwarmCursor,
        skin: &SwarmSkinSpec,
        scale: f32,
        has_sprite: bool,
        has_atlas: bool,
    ) -> Self {
        let base_r = (c.goop_radius * scale * c.lifecycle_scale).max(2.0);
        let mut cx = c.x as f32;
        let mut cy = c.y as f32 + c.lifecycle_y_offset * scale;

        // Only opt-in legacy GoopCat uses the window-edge ceiling tab; all open skins
        // use declarative free-hover / figure-8 / bouncy / gentle idle & celebration motion!
        let allow_ceiling_tab = skin.body_shape == SwarmBodyShape::GoopCat;
        let effective_latch = if allow_ceiling_tab { c.latch_anchor } else { None };
        let (latch_dist, is_latched) = if let Some([ax, ay]) = effective_latch {
            let d = (cx - ax).hypot(cy - ay);
            (d, d < base_r * 1.45)
        } else {
            (f32::INFINITY, false)
        };

        // Velocity magnitude for hover / hop / squash-stretch decisions
        let vx = c.vx as f32;
        let vy = c.vy as f32;
        let spd = vx.hypot(vy);
        let hover_amp = skin.motion.hover_amp;
        let hop_h = skin.motion.hop_height;

        // Declarative idle & celebration choreography driven by `skin.motion`!
        let mut hop_stretch = 1.0f32;
        let mut hop_squash = 1.0f32;
        if !allow_ceiling_tab {
            if c.mood == SwarmGoopMood::Happy {
                match skin.motion.celebrate_animation {
                    SwarmCelebrateAnimation::ConfettiHop => {
                        let t = c.celebrate_age;
                        let bounce = (t * 8.5).sin().abs() * (-t * 1.25).exp() * hop_h;
                        let gentle_float = (c.anim_phase * 1.15).sin() * base_r * 0.10 * hover_amp;
                        cy -= bounce * base_r * 0.52 + gentle_float;
                        hop_stretch = 1.0 + bounce * 0.14;
                        hop_squash = 1.0 / (1.0 + bounce * 0.09);
                    }
                    SwarmCelebrateAnimation::RingBurst
                    | SwarmCelebrateAnimation::HaloSpin
                    | SwarmCelebrateAnimation::SparkleRise => {
                        let t = c.celebrate_age;
                        let pop = (t * 6.5).sin().abs() * (-t * 1.6).exp() * hop_h;
                        cy -= pop * base_r * 0.28 + (c.anim_phase * 1.05).sin() * base_r * 0.08 * hover_amp;
                        hop_stretch = 1.0 + pop * 0.08;
                        hop_squash = 1.0 / (1.0 + pop * 0.05);
                    }
                    SwarmCelebrateAnimation::None => {}
                }
            } else if c.mood == SwarmGoopMood::Idle && spd < 24.0 {
                match skin.motion.idle_animation {
                    SwarmIdleAnimation::OrbitalHover => {
                        let float_y = (c.anim_phase * 0.90).sin() * base_r * 0.14 * hover_amp;
                        let float_x = (c.anim_phase * 0.45).cos() * base_r * 0.06 * hover_amp;
                        let hop_cycle = (c.anim_phase * 0.35) % 1.0;
                        let micro_hop = if hop_cycle < 0.18 {
                            let u = hop_cycle / 0.18;
                            (u * std::f32::consts::PI).sin() * hop_h
                        } else {
                            0.0
                        };
                        cx += float_x;
                        cy += float_y - micro_hop * base_r * 0.34;
                        hop_stretch = 1.0 + micro_hop * 0.12;
                        hop_squash = 1.0 / (1.0 + micro_hop * 0.08);
                    }
                    SwarmIdleAnimation::Figure8Float => {
                        let t = c.anim_phase * 0.85;
                        cx += t.sin() * base_r * 0.24 * hover_amp;
                        cy += (t * 2.0).sin() * base_r * 0.14 * hover_amp;
                    }
                    SwarmIdleAnimation::BouncyHop => {
                        let bounce = (c.anim_phase * 1.35).sin().abs() * hop_h;
                        cy -= bounce * base_r * 0.42;
                        hop_stretch = 1.0 + bounce * 0.14;
                        hop_squash = 1.0 / (1.0 + bounce * 0.09);
                    }
                    SwarmIdleAnimation::GentleBob => {
                        cy += (c.anim_phase * 0.72).sin() * base_r * 0.12 * hover_amp;
                    }
                    SwarmIdleAnimation::Still => {}
                }
            } else if spd < 18.0 && skin.motion.idle_animation != SwarmIdleAnimation::Still {
                // Subtle living micro-float while inspecting/working in place
                cy += (c.anim_phase * 0.85).sin() * base_r * 0.05 * hover_amp;
            }
        }

        // Tactile click/action pulse pop scale (configurable via `motion.pulse_pop_scale`)
        let pop_amp = skin.motion.pulse_pop_scale;
        let pulse_pop = c
            .pulses
            .iter()
            .filter(|p| p.age_secs < 0.24)
            .map(|p| ((p.age_secs / 0.24) * std::f32::consts::PI).sin() * pop_amp)
            .fold(0.0f32, f32::max);

        let size_factor = if is_latched { 0.86 } else { 1.0 + pulse_pop };
        let breath = 1.0 + skin.geometry.breathing_amp * c.anim_phase.sin();
        let r = base_r * size_factor * breath;

        // Velocity squash-and-stretch along travel axis (or vertical hop squash-stretch)
        let max_s = skin.geometry.stretch_max;
        let (dir_x, dir_y, stretch, squash) = if spd > 22.0 && !is_latched && max_s > 0.001 {
            let amount = ((spd - 22.0) / 920.0).clamp(0.0, max_s);
            (vx / spd, vy / spd, 1.0 + amount, 1.0 / (1.0 + amount * 0.58))
        } else if (hop_stretch - 1.0).abs() > 0.002 {
            (0.0, 1.0, hop_stretch, hop_squash)
        } else {
            (0.0, 1.0, 1.0, 1.0)
        };

        let droplet = if allow_ceiling_tab {
            c.snap_droplet.and_then(|[dx, dy, dr, age]| {
                let fade = (1.0 - age / 0.55).clamp(0.0, 1.0);
                let rad = dr * scale * fade;
                (rad > 1.2).then_some([dx, dy, rad])
            })
        } else {
            None
        };

        let rgb = rgb_f32(c.rgb);
        let secondary = rgb_f32(skin.secondary_rgb());
        // Signature Voxy 2.5D side face: blends agent color cleanly with deeper cobalt tone
        let side_rgb = mix_rgb(
            [rgb[0] * 0.62, rgb[1] * 0.68, rgb[2] * 0.86],
            secondary,
            0.35,
        );

        Self {
            cx,
            cy,
            r,
            rgb,
            side_rgb,
            accent_rgb: rgb_f32(skin.accent_rgb()),
            navy_rgb: rgb_f32(skin.navy_rgb()),
            tab_rgb: rgb_f32(skin.tab_rgb()),
            opacity: c.opacity,
            body_shape: skin.body_shape,
            subd_ratio: c.subd_ratio,
            bevel_depth: skin.geometry.bevel_depth,
            smin_pair_k: skin.geometry.smin_pair_k,
            smin_latch_k: skin.geometry.smin_latch_k,
            dir_x,
            dir_y,
            stretch,
            squash,
            look_dx: c.look_dx,
            look_dy: c.look_dy,
            gaze_strength: skin.motion.gaze_strength,
            use_custom_sprite: (skin.body_shape == SwarmBodyShape::CustomSprite && has_sprite)
                || (skin.body_shape == SwarmBodyShape::SpriteAtlas && has_atlas),
            use_sprite_atlas: skin.body_shape == SwarmBodyShape::SpriteAtlas && has_atlas,
            latch: effective_latch,
            latch_dist,
            is_latched,
            droplet,
        }
    }

    #[inline]
    fn to_local(&self, px: f32, py: f32) -> (f32, f32) {
        let dx = px - self.cx;
        let dy = py - self.cy;
        let along = dx * self.dir_x + dy * self.dir_y;
        let perp = -dx * self.dir_y + dy * self.dir_x;
        let u_along = along / self.stretch;
        let u_perp = perp / self.squash;
        (
            u_along * self.dir_x - u_perp * self.dir_y,
            u_along * self.dir_y + u_perp * self.dir_x,
        )
    }

    /// Evaluate body SDF + per-pixel surface shading color (2.5D Voxy bevel / Hexie rim / Nody visor).
    #[inline]
    fn eval_body(&self, px: f32, py: f32) -> (f32, [f32; 3]) {
        let (lx, ly) = self.to_local(px, py);
        let r = self.r;

        let (mut d, col) = match self.body_shape {
            SwarmBodyShape::VoxySubd
            | SwarmBodyShape::ClassicPointer
            | SwarmBodyShape::CustomSprite
            | SwarmBodyShape::SpriteAtlas => {
                // Living SubD Default Cube: corner radius morphs continuously from SubD-0..SubD-3!
                let hx = r * 1.02;
                let hy = r * 0.96;
                let corner_r = (r * self.subd_ratio.clamp(0.12, 0.84)).min(hy * 0.92);
                let d_box = sd_round_box(lx, ly, 0.0, 0.0, hx, hy, corner_r);

                // Crisp 2.5D side-face depth that dynamically turns with `look_dx`!
                // Looking RIGHT shows more left bevel; looking LEFT turns Voxy's cube face left!
                let mut shade = self.rgb;
                if self.bevel_depth > 0.01 {
                    let front_shift = r
                        * (self.bevel_depth * 0.72 + self.look_dx * 0.22 * self.gaze_strength)
                            .clamp(-0.28, 0.34);
                    let d_front = sd_round_box(
                        lx,
                        ly,
                        front_shift,
                        self.look_dy * r * 0.06 * self.gaze_strength,
                        (hx - front_shift.abs() * 0.62).max(r * 0.55),
                        hy,
                        corner_r,
                    );
                    // Smooth 1.2px AA transition between front face & 2.5D side bevel
                    let side_w = (d_front / 1.4).clamp(0.0, 1.0);
                    shade = mix_rgb(self.rgb, self.side_rgb, side_w);
                }
                (d_box, shade)
            }
            SwarmBodyShape::OrbBot => {
                // Smooth luminous companion orb with crisp radial core highlight & deep crescent rim
                let d_orb = lx.hypot(ly) - r * 0.98;
                let glow_dist =
                    (lx + r * 0.24 - self.look_dx * r * 0.14 * self.gaze_strength)
                        .hypot(ly + r * 0.26 - self.look_dy * r * 0.12 * self.gaze_strength);
                let spec_w = (1.0 - glow_dist / (r * 0.82)).clamp(0.0, 1.0);
                let rim_w = ((ly - r * 0.15) / (r * 0.95)).clamp(0.0, 1.0);
                let base = mix_rgb(self.rgb, self.side_rgb, rim_w * 0.52);
                let shade = mix_rgb(base, mix_rgb(self.accent_rgb, [245.0, 252.0, 255.0], 0.45), spec_w * 0.42);
                (d_orb, shade)
            }
            SwarmBodyShape::DiamondPrism => {
                // Faceted isometric FX crystal with split-plane 2.5D crystal lighting!
                let cr = r * (0.14 + 0.14 * self.subd_ratio);
                let d_dia = sd_rounded_diamond(lx, ly, r * 0.98, r * 1.02, cr);
                let split_x = self.look_dx * r * 0.18 * self.gaze_strength;
                let left_w = ((split_x - lx) / (r * 0.22 + 1.0)).clamp(0.0, 1.0);
                let top_w = ((-ly) / (r * 0.65 + 1.0)).clamp(0.0, 1.0);
                let faceted = mix_rgb(self.rgb, self.side_rgb, left_w * 0.65);
                let shade = mix_rgb(faceted, mix_rgb(self.accent_rgb, [245.0, 248.0, 255.0], 0.35), top_w * 0.30);
                (d_dia, shade)
            }
            SwarmBodyShape::HexieProtocol => {
                // Softly rounded vertical MCP Protocol Hexagon
                let cr = r * (0.20 + 0.16 * self.subd_ratio);
                let d_hex = sd_rounded_hexagon(lx, ly, r * 0.82, cr);
                // Crisp luminous top-facet cyan highlight rim
                let rim_w = ((-ly - r * 0.52) / (r * 0.28)).clamp(0.0, 1.0);
                let shade = mix_rgb(self.rgb, mix_rgb(self.rgb, [233.0, 246.0, 251.0], 0.35), rim_w * 0.55);
                (d_hex, shade)
            }
            SwarmBodyShape::NodyBezier => {
                // Rounded pointer-drop orb + deep navy inner face visor
                let top_orb = lx.hypot(ly + r * 0.08) - r * 0.92;
                let tip = sd_capsule(lx, ly, 0.0, r * 0.18, 0.0, r * 0.92, r * 0.34);
                let d_drop = smin(top_orb, tip, r * 0.38);
                let d_visor = sd_round_box(lx, ly, 0.0, -r * 0.04, r * 0.66, r * 0.60, r * 0.48);
                let visor_w = (0.5 - d_visor).clamp(0.0, 1.0);
                let shade = mix_rgb(self.rgb, self.navy_rgb, visor_w);
                (d_drop, shade)
            }
            SwarmBodyShape::GoopCat => {
                let ex = lx / (r * 1.06);
                let ey = (ly - r * 0.04) / (r * 0.96);
                let d_body = (ex.hypot(ey) - 1.0) * r * 0.96;
                let ear_l = sd_capsule(lx, ly, -0.44 * r, -0.52 * r, -0.54 * r, -0.96 * r, 0.22 * r);
                let ear_r = sd_capsule(lx, ly, 0.44 * r, -0.52 * r, 0.54 * r, -0.96 * r, 0.22 * r);
                (smin(d_body, ear_l.min(ear_r), 0.26 * r), self.rgb)
            }
        };

        if let Some([tx, ty, tr]) = self.droplet {
            let d_drop = (px - tx).hypot(py - ty) - tr;
            d = smin(d, d_drop, tr * 0.45);
        }
        let _ = self.accent_rgb;
        (d, col)
    }

    #[inline]
    fn sd_latch_and_neck(&self, px: f32, py: f32) -> Option<(f32, [f32; 3], f32)> {
        let [ax, ay] = self.latch?;
        let r = self.r;
        let max_tether = r * 4.85;
        if self.latch_dist > max_tether {
            return None;
        }
        if self.is_latched {
            let tab_w = r * 1.62;
            let tab_h = r * 1.38;
            let d_tab = sd_round_box(px, py, ax, ay + r * 0.08, tab_w, tab_h, r * 0.62);
            let d_bar = sd_round_box(px, py, ax, ay - r * 0.85, tab_w * 1.55, r * 0.34, r * 0.25);
            return Some((smin(d_tab, d_bar, r * 0.38), self.tab_rgb, 0.0));
        }
        let stretch_t = ((self.latch_dist - r * 1.2) / (max_tether - r * 1.2)).clamp(0.0, 1.0);
        let neck_r = r * (0.42 * (1.0 - stretch_t * 0.82)).max(0.06);
        let anchor_blob = (px - ax).hypot(py - ay) - r * (0.72 * (1.0 - stretch_t * 0.48));
        let neck = sd_capsule(px, py, ax, ay, self.cx, self.cy, neck_r);
        let d_tether = smin(anchor_blob, neck, r * 0.42);
        let melt_k = r * (self.smin_latch_k * (1.0 - stretch_t * 0.55));
        Some((d_tether, self.tab_rgb, melt_k))
    }

    fn bounds(&self) -> [i32; 4] {
        let pad = self.r * 2.1 + 12.0;
        let mut x0 = self.cx - pad;
        let mut y0 = self.cy - pad;
        let mut x1 = self.cx + pad;
        let mut y1 = self.cy + pad;
        if let Some([ax, ay]) = self.latch
            && self.latch_dist <= self.r * 4.85
        {
            x0 = x0.min(ax - pad * 1.3);
            y0 = y0.min(ay - pad);
            x1 = x1.max(ax + pad * 1.3);
            y1 = y1.max(ay + pad);
        }
        if let Some([tx, ty, tr]) = self.droplet {
            x0 = x0.min(tx - tr - 6.0);
            y0 = y0.min(ty - tr - 6.0);
            x1 = x1.max(tx + tr + 6.0);
            y1 = y1.max(ty + tr + 6.0);
        }
        [
            x0.floor() as i32,
            y0.floor() as i32,
            x1.ceil() as i32,
            y1.ceil() as i32,
        ]
    }
}

/// Render all active cursors in skin-driven SDF or Custom-Sprite companion mode
/// (default: **Voxy**) and return lightweight anti-overlap text layouts.
#[allow(clippy::too_many_arguments)]
pub(crate) fn draw_goop_scene(
    canvas: &mut Canvas<'_>,
    cursors: &[&ActiveSwarmCursor],
    skin: &SwarmSkinSpec,
    sprites: &SpriteCache,
    scale: f32,
    font_scale: f32,
    measure_text: &mut dyn FnMut(&str) -> i32,
) -> Vec<CursorTextLayout> {
    if cursors.is_empty() {
        return Vec::new();
    }

    let has_atlas = skin.body_shape == SwarmBodyShape::SpriteAtlas
        && skin.sprite_atlas.is_some()
        && sprites.atlas().is_some();
    let nodes: Vec<CompanionNode> = cursors
        .iter()
        .map(|c| {
            let has_sprite = skin.body_shape == SwarmBodyShape::CustomSprite
                && sprites.sprite_for_mood(skin, c.mood).is_some();
            CompanionNode::from_cursor(c, skin, scale, has_sprite, has_atlas)
        })
        .collect();

    // 1. Subtle low-alpha dotted landmark tethers, declarative click bursts, and background signal auras
    for (c, node) in cursors.iter().zip(nodes.iter()) {
        let (r, g, b) = c.rgb;
        let cx = c.x as f32;
        let cy = c.y as f32;
        let op = c.opacity;
        if let Some([ox, oy]) = c.rubber_band_from {
            canvas.draw_dashed_line(
                ox,
                oy,
                cx,
                cy,
                1.5 * scale,
                4.5 * scale,
                5.0 * scale,
                Rgba::new(r, g, b, (125.0 * op) as u8),
            );
            canvas.fill_circle(ox, oy, 3.5 * scale, Rgba::new(r, g, b, (205.0 * op) as u8));
            canvas.fill_circle(
                ox,
                oy,
                1.8 * scale,
                Rgba::new(233, 246, 251, (235.0 * op) as u8),
            );
        }
        for pulse in &c.pulses {
            draw_click_burst(canvas, pulse.x, pulse.y, pulse.age_secs, c.goop_radius, c.rgb, op, skin, scale);
        }
        // Background DCC/Browser signal-slot auras (respects `effects.aura_style`)
        draw_signal_background_effects(canvas, c, node, skin, scale);
        // Smooth orbiting 3-dot waiting halo when in Waiting lifecycle state
        if c.lifecycle == CursorLifecycle::Waiting && op > 0.05 {
            let orbit_r = (node.r * 1.48).max(16.0 * scale);
            let dot_r = (2.6 * scale).max(1.8);
            for k in 0..3 {
                let ang = c.elapsed_secs * 2.8 + (k as f32) * (std::f32::consts::TAU / 3.0);
                let pulse = 0.45 + 0.55 * (c.elapsed_secs * 4.0 + (k as f32) * 1.9).sin().abs();
                let dx = node.cx + ang.cos() * orbit_r;
                let dy = node.cy + ang.sin() * orbit_r;
                canvas.fill_circle(
                    dx,
                    dy,
                    dot_r * (0.8 + 0.35 * pulse),
                    Rgba::new(c.rgb.0, c.rgb.1, c.rgb.2, (235.0 * op * pulse) as u8),
                );
            }
        }
    }

    // 2. Render latched window-edge housings seamlessly matched to toolbar chrome (zero dark halo!)
    let tab_rgb_u8 = skin.tab_rgb();
    for node in &nodes {
        if node.is_latched
            && let Some([ax, ay]) = node.latch
        {
            let b = node.bounds();
            let x0 = b[0].clamp(0, canvas.width - 1);
            let y0 = b[1].clamp(0, canvas.height - 1);
            let x1 = b[2].clamp(0, canvas.width - 1);
            let y1 = b[3].clamp(0, canvas.height - 1);
            canvas.mark_dirty(x0, y0, x1 + 1, y1 + 1);
            let tab_col = Rgba::new(
                tab_rgb_u8.0,
                tab_rgb_u8.1,
                tab_rgb_u8.2,
                (250.0 * node.opacity) as u8,
            );
            let r = node.r;
            let tab_w = r * 1.48;
            let tab_h = r * 1.28;
            for y in y0..=y1 {
                let py = y as f32 + 0.5;
                if py < ay - r * 0.92 {
                    continue;
                }
                for x in x0..=x1 {
                    let px = x as f32 + 0.5;
                    let d_tab = sd_round_box(px, py, ax, ay + r * 0.06, tab_w, tab_h, r * 0.56);
                    let d_bar =
                        sd_round_box(px, py, ax, ay - r * 0.90, tab_w * 1.42, r * 0.28, r * 0.20);
                    let d = smin(d_tab, d_bar, r * 0.34);
                    if d < 0.75 {
                        let cov = (0.5 - d).clamp(0.0, 1.0);
                        if cov > 0.0 {
                            canvas.blend_pixel(x, y, tab_col, cov);
                        }
                    }
                }
            }
        }
    }

    // 3. Connected-component metaball SDF field pass for parametric nodes
    let mut visited = vec![false; nodes.len()];
    let mut clusters: Vec<Vec<usize>> = Vec::new();
    for i in 0..nodes.len() {
        if visited[i] || nodes[i].use_custom_sprite {
            visited[i] = true;
            continue;
        }
        let mut stack = vec![i];
        let mut comp = Vec::new();
        visited[i] = true;
        while let Some(u) = stack.pop() {
            comp.push(u);
            for v in 0..nodes.len() {
                if visited[v] || nodes[v].use_custom_sprite {
                    continue;
                }
                let dist = (nodes[u].cx - nodes[v].cx).hypot(nodes[u].cy - nodes[v].cy);
                let merge_reach = (nodes[u].r + nodes[v].r) * 2.55;
                if dist <= merge_reach {
                    visited[v] = true;
                    stack.push(v);
                }
            }
        }
        clusters.push(comp);
    }

    for cluster in &clusters {
        let mut x0 = canvas.width;
        let mut y0 = canvas.height;
        let mut x1 = 0i32;
        let mut y1 = 0i32;
        for &idx in cluster {
            let b = nodes[idx].bounds();
            x0 = x0.min(b[0]);
            y0 = y0.min(b[1]);
            x1 = x1.max(b[2]);
            y1 = y1.max(b[3]);
        }
        x0 = (x0 - 2).clamp(0, canvas.width - 1);
        y0 = (y0 - 2).clamp(0, canvas.height - 1);
        x1 = (x1 + 2).clamp(0, canvas.width - 1);
        y1 = (y1 + 2).clamp(0, canvas.height - 1);
        if x1 <= x0 || y1 <= y0 {
            continue;
        }
        canvas.mark_dirty(x0, y0, x1 + 1, y1 + 1);

        for y in y0..=y1 {
            let py = y as f32 + 0.5;
            for x in x0..=x1 {
                let px = x as f32 + 0.5;
                let mut d_total = f32::INFINITY;
                let mut col_total = [0.0f32; 3];
                let mut op_total = 0.0f32;

                for &idx in cluster {
                    let node = &nodes[idx];
                    let (mut d_node, mut c_node) = node.eval_body(px, py);

                    if !node.is_latched
                        && let Some((d_tether, tab_rgb, melt_k)) = node.sd_latch_and_neck(px, py)
                    {
                        let (d_m, w_tab) = smin_blend(d_node, d_tether, melt_k);
                        d_node = d_m;
                        c_node = mix_rgb(c_node, tab_rgb, w_tab);
                    }

                    if d_total == f32::INFINITY {
                        d_total = d_node;
                        col_total = c_node;
                        op_total = node.opacity;
                    } else {
                        let k_pair = node.r * node.smin_pair_k;
                        let (d_m, w_new) = smin_blend(d_total, d_node, k_pair);
                        d_total = d_m;
                        col_total = mix_rgb(col_total, c_node, w_new);
                        op_total = op_total.max(node.opacity);
                    }
                }

                // Pure 1-device-pixel antialiased flat matte fill (ZERO dark halo/shadow fringe!)
                if d_total < 0.75 {
                    let cov = (0.5 - d_total).clamp(0.0, 1.0);
                    if cov > 0.0 {
                        let col = Rgba::new(
                            col_total[0].clamp(0.0, 255.0) as u8,
                            col_total[1].clamp(0.0, 255.0) as u8,
                            col_total[2].clamp(0.0, 255.0) as u8,
                            (255.0 * op_total) as u8,
                        );
                        canvas.blend_pixel(x, y, col, cov);
                    }
                }
            }
        }
    }

    // 3b. Bring-your-own-agent Custom PNG Sprite & Animated SpriteAtlas (Codex Pet v1/v2) pass
    for (c, node) in cursors.iter().zip(nodes.iter()) {
        if !node.use_custom_sprite {
            continue;
        }
        let r = node.r;
        let op = node.opacity;

        if node.use_sprite_atlas {
            let Some(atlas_cfg) = skin.sprite_atlas.as_ref() else {
                continue;
            };
            let Some(decoded) = sprites.atlas() else {
                continue;
            };
            // Subtle agent-colored ring when explicitly enabled OR for multi-agent split sub-agents!
            if atlas_cfg.accent_ring || c.parent_id.is_some() {
                let ring_alpha = if c.parent_id.is_some() { 185.0 } else { 145.0 };
                canvas.stroke_circle(
                    node.cx,
                    node.cy,
                    r * (atlas_cfg.scale * 1.04).max(0.95),
                    1.5 * scale,
                    Rgba::new(c.rgb.0, c.rgb.1, c.rgb.2, (ring_alpha * op) as u8),
                );
            }
            let cols = u32::from(atlas_cfg.cols.max(1));
            let rows = u32::from(atlas_cfg.rows.max(1));
            let cell_w = (decoded.width / cols).max(1);
            let cell_h = (decoded.height / rows).max(1);
            let (row_idx, col_idx, flip_x) = select_atlas_cell(c, atlas_cfg);
            let src_x = u32::from(col_idx) * cell_w;
            let src_y = u32::from(row_idx) * cell_h;

            let aspect = (cell_w as f32) / (cell_h as f32);
            let base_half = r * atlas_cfg.scale;
            let (mut half_w, mut half_h) = if aspect >= 1.0 {
                (base_half, base_half / aspect)
            } else {
                (base_half * aspect, base_half)
            };
            let vertical_bias = node.dir_y.abs();
            let sx = node.squash * vertical_bias + node.stretch * (1.0 - vertical_bias);
            let sy = node.stretch * vertical_bias + node.squash * (1.0 - vertical_bias);
            half_w *= sx;
            half_h *= sy;

            canvas.draw_sprite_region_rgba(
                decoded.width,
                decoded.height,
                &decoded.rgba,
                src_x,
                src_y,
                cell_w,
                cell_h,
                node.cx,
                node.cy,
                half_w,
                half_h,
                flip_x,
                op,
            );
            continue;
        }

        let Some(sprite_cfg) = skin.sprites.as_ref() else {
            continue;
        };
        let Some(decoded) = sprites.sprite_for_mood(skin, c.mood) else {
            continue;
        };
        if sprite_cfg.accent_ring {
            canvas.stroke_circle(
                node.cx,
                node.cy,
                r * (sprite_cfg.scale * 0.92).max(1.0),
                1.8 * scale,
                Rgba::new(c.rgb.0, c.rgb.1, c.rgb.2, (175.0 * op) as u8),
            );
        }
        let aspect = (decoded.width as f32) / (decoded.height.max(1) as f32);
        let base_half = r * sprite_cfg.scale;
        let (mut half_w, mut half_h) = if aspect >= 1.0 {
            (base_half, base_half / aspect)
        } else {
            (base_half * aspect, base_half)
        };
        // Apply squash-and-stretch subtly to the custom mascot sprite so it feels physically alive!
        let vertical_bias = node.dir_y.abs();
        let sx = node.squash * vertical_bias + node.stretch * (1.0 - vertical_bias);
        let sy = node.stretch * vertical_bias + node.squash * (1.0 - vertical_bias);
        half_w *= sx;
        half_h *= sy;
        let flip_x = sprite_cfg.flip_with_gaze && c.look_dx < -0.22;
        canvas.draw_sprite_rgba(
            decoded.width,
            decoded.height,
            &decoded.rgba,
            node.cx,
            node.cy,
            half_w,
            half_h,
            flip_x,
            op,
        );
    }

    // 4. Companion particles, celebration effects, expressive eyes/badges,
    //    DCC/Browser foreground signal cues & anti-overlap micro-tags
    let mut chip_items: Vec<(usize, String, i32)> = Vec::new();
    let mut chip_rects: Vec<[i32; 4]> = Vec::new();
    let fscale = font_scale.clamp(0.70, 4.5);
    let pad_x = (10.0 * fscale).round() as i32;
    let chip_h = (22.0 * fscale).round() as i32;
    let show_pills = skin.effects.show_label_pill;

    for (idx, (c, node)) in cursors.iter().zip(nodes.iter()).enumerate() {
        draw_companion_particles(canvas, c, node, skin, scale);
        draw_companion_face_and_crown(canvas, c, node, skin, scale);
        draw_signal_foreground_effects(canvas, c, node, skin, scale);

        if node.is_latched || !show_pills {
            continue;
        }
        let signal_tag = format_signal_suffix(c, skin);
        let label = match (&c.verb, signal_tag.as_deref(), c.target_progress) {
            (Some(v), Some(sig), Some(_)) => {
                let pct = (c.display_progress * 100.0).round() as i32;
                if v.eq_ignore_ascii_case(sig) {
                    format!("{} · {v} {pct}%", c.name)
                } else {
                    format!("{} · {v} [{sig}] {pct}%", c.name)
                }
            }
            (Some(v), None, Some(_)) => {
                let pct = (c.display_progress * 100.0).round() as i32;
                format!("{} · {v} {pct}%", c.name)
            }
            (None, Some(sig), Some(_)) => {
                let pct = (c.display_progress * 100.0).round() as i32;
                format!("{} · {sig} {pct}%", c.name)
            }
            (Some(v), Some(sig), None) => {
                if v.eq_ignore_ascii_case(sig) {
                    format!("{} · {v}", c.name)
                } else {
                    format!("{} · {v} [{sig}]", c.name)
                }
            }
            (Some(v), None, None) => format!("{} · {v}", c.name),
            (None, Some(sig), None) => format!("{} · {sig}", c.name),
            (None, None, Some(_)) => {
                let pct = (c.display_progress * 100.0).round() as i32;
                format!("{} {pct}%", c.name)
            }
            (None, None, None) => c.name.clone(),
        };
        let tw = measure_text(&label);
        let chip_w = (tw + pad_x * 2).max((64.0 * fscale) as i32);
        let chip_x = (node.cx as i32 - chip_w / 2).clamp(10, (canvas.width - chip_w - 10).max(10));
        let chip_y = (node.cy as i32 + (node.r * 1.24) as i32 + (7.0 * fscale) as i32)
            .clamp(48, (canvas.height - chip_h - 10).max(48));
        chip_items.push((idx, label, chip_w));
        chip_rects.push([chip_x, chip_y, chip_w, chip_h]);
    }

    resolve_pill_repulsion(&mut chip_rects, canvas.width, canvas.height, (6.0 * fscale) as i32, 0);

    let pill_bg = skin.pill_bg_rgb();
    let mut layouts = Vec::with_capacity(chip_items.len());
    for ((idx, label, chip_w), [chip_x, chip_y, _, _]) in chip_items.into_iter().zip(chip_rects) {
        let c = cursors[idx];
        let (cr, cg, cb) = c.rgb;
        let op = c.opacity;
        canvas.fill_round_rect(
            chip_x as f32,
            chip_y as f32,
            chip_w as f32,
            chip_h as f32,
            (chip_h as f32) * 0.5,
            Rgba::new(pill_bg.0, pill_bg.1, pill_bg.2, (224.0 * op) as u8),
        );
        canvas.stroke_round_rect(
            chip_x as f32,
            chip_y as f32,
            chip_w as f32,
            chip_h as f32,
            (chip_h as f32) * 0.5,
            1.15 * fscale,
            Rgba::new(cr, cg, cb, (190.0 * op) as u8),
        );
        if c.target_progress.is_some() {
            let bar_x = chip_x as f32 + 10.0 * fscale;
            let bar_w = (chip_w as f32 - 20.0 * fscale).max(8.0);
            let bar_y = (chip_y + chip_h) as f32 - 3.0 * fscale;
            canvas.fill_round_rect(
                bar_x,
                bar_y,
                bar_w * c.display_progress.clamp(0.0, 1.0),
                2.0 * fscale,
                1.0 * fscale,
                Rgba::new(cr, cg, cb, (235.0 * op) as u8),
            );
        }

        layouts.push(CursorTextLayout {
            title_text: label,
            title_rect: [
                chip_x + pad_x,
                chip_y + (2.0 * fscale) as i32,
                chip_x + chip_w - pad_x + 4,
                chip_y + chip_h - (2.0 * fscale) as i32,
            ],
            detail_text: None,
            detail_rect: None,
            opacity: op,
            detail_opacity: 0.0,
            compact_font: true,
        });
    }

    layouts
}

/// Map live cursor motion, mood, verb hints, DCC/Browser signal slot, arrival/handoff,
/// and `look_at` angle to an exact `(row, col, flip_x)` cell inside a Codex v1 (`8x9`)
/// or Codex v2 (`8x11` with 16-angle look) or custom sprite atlas.
fn select_atlas_cell(c: &ActiveSwarmCursor, atlas: &SwarmSpriteAtlas) -> (u8, u8, bool) {
    let vx = c.vx as f32;
    let vy = c.vy as f32;
    let spd = vx.hypot(vy);

    // 1. Directional running / trotting takes precedence on brisk horizontal OR diagonal/vertical travel
    if (spd > 28.0 && vx.abs() >= vy.abs() * 0.45) || spd > 48.0 {
        let facing_right = if vx.abs() > 4.0 {
            vx >= 0.0
        } else {
            c.look_dx >= 0.0
        };
        let state_key = if facing_right { "move_right" } else { "move_left" };
        let (row, frames) = atlas.row_for_state(state_key);
        let col = ((c.elapsed_secs * atlas.fps).floor() as u32 % u32::from(frames.max(1))) as u8;
        return (row, col, false);
    }

    let imp = c.signal.as_ref().map(|s| s.impression);
    let verb_lower = c
        .verb
        .as_deref()
        .unwrap_or("")
        .to_ascii_lowercase();

    // 2. Codex v2 16-angle clockwise look-directions across rows 9 & 10 when `look_at` is set
    if c.look_at.is_some()
        && matches!(c.mood, SwarmGoopMood::Look | SwarmGoopMood::Work)
        && atlas.has_directional_look_rows()
        && c.look_dx.hypot(c.look_dy) > 0.25
    {
        let mut ang = c.look_dx.atan2(-c.look_dy);
        if ang < 0.0 {
            ang += std::f32::consts::TAU;
        }
        let sector = ((ang / std::f32::consts::TAU) * 16.0).round() as u8 % 16;
        let (row, col) = if sector < 8 {
            let (r, f) = atlas.row_for_state("look_a");
            (r, sector % f.max(1))
        } else {
            let (r, f) = atlas.row_for_state("look_b");
            (r, (sector - 8) % f.max(1))
        };
        return (row, col, false);
    }

    // 3. Semantic mood + DCC/Browser signal-slot + verb + arrival/handoff mapping across all 9 Codex states
    let verb_is_wait = verb_lower.contains("wait")
        || verb_lower.contains("pause")
        || verb_lower.contains("confirm")
        || verb_lower.contains("think")
        || verb_lower.contains("load");
    let verb_is_wave = verb_lower.contains("wave")
        || verb_lower.contains("hello")
        || verb_lower.contains("greet")
        || verb_lower.contains("swap");
    let verb_is_review = verb_lower.contains("review")
        || verb_lower.contains("inspect")
        || verb_lower.contains("audit")
        || verb_lower.contains("scan");
    let fresh_handoff_or_arrival = (c.handoff_from.is_some() && c.handoff_age_secs < 0.85)
        || (c.elapsed_secs < 0.80 && c.mood == SwarmGoopMood::Idle && imp.is_none());

    let state_key = if c.mood == SwarmGoopMood::Warn || imp == Some(SwarmCursorImpression::Warn) {
        "warn"
    } else if c.mood == SwarmGoopMood::Happy
        || imp == Some(SwarmCursorImpression::Done)
        || c.lifecycle == CursorLifecycle::Completing
    {
        "happy"
    } else if imp == Some(SwarmCursorImpression::Wait)
        || c.lifecycle == CursorLifecycle::Waiting
        || (c.mood == SwarmGoopMood::Idle && verb_is_wait)
    {
        "wait"
    } else if c.mood == SwarmGoopMood::Shy || verb_is_wave || fresh_handoff_or_arrival {
        "wave"
    } else if c.mood == SwarmGoopMood::Look || imp == Some(SwarmCursorImpression::Extract) || verb_is_review {
        "review"
    } else if c.mood == SwarmGoopMood::Work
        || matches!(
            imp,
            Some(
                SwarmCursorImpression::Sculpt
                    | SwarmCursorImpression::Smooth
                    | SwarmCursorImpression::Bevel
                    | SwarmCursorImpression::Extrude
                    | SwarmCursorImpression::Mirror
                    | SwarmCursorImpression::Array
                    | SwarmCursorImpression::Boolean
                    | SwarmCursorImpression::Rig
                    | SwarmCursorImpression::Uv
                    | SwarmCursorImpression::Light
                    | SwarmCursorImpression::Render
                    | SwarmCursorImpression::Sim
                    | SwarmCursorImpression::Grab
                    | SwarmCursorImpression::Click
                    | SwarmCursorImpression::Type
                    | SwarmCursorImpression::Scroll
            )
        )
    {
        "work"
    } else {
        "idle"
    };

    let (row, frames) = atlas.row_for_state(state_key);
    let col = ((c.elapsed_secs * atlas.fps).floor() as u32 % u32::from(frames.max(1))) as u8;
    let flip_x = !atlas.has_directional_look_rows()
        && matches!(state_key, "review" | "work")
        && c.look_at.is_some()
        && c.look_dx < -0.35;
    (row, col, flip_x)
}

#[allow(clippy::too_many_arguments)]
fn draw_click_burst(
    canvas: &mut Canvas<'_>,
    px: f32,
    py: f32,
    age_secs: f32,
    goop_radius: f32,
    rgb: (u8, u8, u8),
    op: f32,
    skin: &SwarmSkinSpec,
    scale: f32,
) {
    let t = (age_secs / 0.52).clamp(0.0, 1.0);
    let eased = 1.0 - (1.0 - t).powi(3);
    let (r, g, b) = rgb;
    let alpha = ((1.0 - t) * 190.0 * op) as u8;
    if alpha == 0 {
        return;
    }
    match skin.effects.click_burst {
        SwarmBurstKind::None => {}
        SwarmBurstKind::Rings => {
            let radius = (goop_radius * 0.72 + eased * 26.0) * scale;
            canvas.stroke_circle(
                px,
                py,
                radius,
                (2.2 * (1.0 - t * 0.5)) * scale,
                Rgba::new(r, g, b, alpha),
            );
            let inner = (goop_radius * 0.45 + eased * 15.0) * scale;
            canvas.stroke_circle(
                px,
                py,
                inner,
                1.2 * scale,
                Rgba::new(233, 246, 251, ((1.0 - t) * 120.0 * op) as u8),
            );
        }
        SwarmBurstKind::Voxels => {
            let radius = (goop_radius * 0.72 + eased * 22.0) * scale;
            canvas.stroke_circle(
                px,
                py,
                radius,
                (1.8 * (1.0 - t * 0.5)) * scale,
                Rgba::new(r, g, b, ((1.0 - t) * 145.0 * op) as u8),
            );
            let dist = (goop_radius * 0.55 + eased * 26.0) * scale;
            let sz = ((5.2 * (1.0 - t * 0.45)) * scale).max(2.2 * scale);
            let dirs = [(-0.82f32, -0.78f32), (0.82, -0.72), (-0.74, 0.80), (0.78, 0.74)];
            for (dx, dy) in dirs {
                canvas.fill_round_rect(
                    px + dx * dist - sz * 0.5,
                    py + dy * dist - sz * 0.5,
                    sz,
                    sz,
                    sz * 0.28,
                    Rgba::new(r, g, b, alpha),
                );
            }
        }
        SwarmBurstKind::Sparks => {
            let r0 = (goop_radius * 0.50 + eased * 14.0) * scale;
            let r1 = (goop_radius * 0.85 + eased * 28.0) * scale;
            let th = (2.0 * (1.0 - t * 0.4)) * scale;
            for i in 0..6 {
                let ang = (i as f32) * (std::f32::consts::TAU / 6.0) + 0.25;
                canvas.draw_line(
                    px + ang.cos() * r0,
                    py + ang.sin() * r0,
                    px + ang.cos() * r1,
                    py + ang.sin() * r1,
                    th,
                    Rgba::new(r, g, b, alpha),
                );
            }
        }
        SwarmBurstKind::Stars => {
            let dist = (goop_radius * 0.52 + eased * 25.0) * scale;
            let sr = (5.4 * (1.0 - t * 0.35)) * scale;
            let acc = skin.accent_rgb();
            for i in 0..4 {
                let ang = (i as f32) * (std::f32::consts::FRAC_PI_2) + 0.78;
                let col = if i % 2 == 0 {
                    Rgba::new(r, g, b, alpha)
                } else {
                    Rgba::new(acc.0, acc.1, acc.2, alpha)
                };
                canvas.draw_four_point_star(
                    px + ang.cos() * dist,
                    py + ang.sin() * dist,
                    sr,
                    1.4 * scale,
                    col,
                );
            }
        }
    }
}

fn format_signal_suffix(c: &ActiveSwarmCursor, skin: &SwarmSkinSpec) -> Option<String> {
    let sig = c.signal.as_ref()?;
    if let Some(badge) = sig.badge.as_deref() {
        return Some(badge.to_owned());
    }
    if let Some(ov_badge) = skin
        .resolve_impression_override(Some(sig))
        .and_then(|ov| ov.badge.as_deref())
    {
        return Some(ov_badge.to_owned());
    }
    if let Some(mod_name) = sig.modifier.as_deref() {
        if let Some(lvl) = sig.subd_level {
            return Some(format!("{mod_name} L{lvl}"));
        }
        return Some(mod_name.to_owned());
    }
    if let Some(lvl) = sig.subd_level {
        return Some(format!("SubD {lvl}"));
    }
    match sig.impression {
        SwarmCursorImpression::Idle | SwarmCursorImpression::Pointer => None,
        SwarmCursorImpression::Smooth => Some("Smooth".to_owned()),
        SwarmCursorImpression::Mirror => Some("Mirror".to_owned()),
        SwarmCursorImpression::Bevel => Some("Bevel".to_owned()),
        SwarmCursorImpression::Array => Some("Array".to_owned()),
        SwarmCursorImpression::Boolean => Some("Bool".to_owned()),
        SwarmCursorImpression::Extrude => Some("Extrude".to_owned()),
        SwarmCursorImpression::Sculpt => Some("Sculpt".to_owned()),
        SwarmCursorImpression::Rig => Some("Rig".to_owned()),
        SwarmCursorImpression::Uv => Some("UV".to_owned()),
        SwarmCursorImpression::Light => Some("Light".to_owned()),
        SwarmCursorImpression::Render => Some("Render".to_owned()),
        SwarmCursorImpression::Type => Some("Type".to_owned()),
        SwarmCursorImpression::Scroll => Some("Scroll".to_owned()),
        SwarmCursorImpression::Extract => Some("Extract".to_owned()),
        _ => None,
    }
}

/// Draw celebration animations (independent of particle kind) plus signature
/// companion micro-particles (Voxy drifting pixels, Hexie vertex node, Nody Bezier handles).
fn draw_companion_particles(
    canvas: &mut Canvas<'_>,
    c: &ActiveSwarmCursor,
    node: &CompanionNode,
    skin: &SwarmSkinSpec,
    scale: f32,
) {
    let r = node.r;
    let op = node.opacity;
    let phase = c.anim_phase * (skin.particles.orbit_speed / 3.0).max(0.2);
    let vel_lag_x = (-(c.vx as f32) * 0.015).clamp(-r * 0.35, r * 0.35);
    let vel_lag_y = (-(c.vy as f32) * 0.015).clamp(-r * 0.35, r * 0.35);
    let sec = skin.secondary_rgb();
    let acc = skin.accent_rgb();
    let ice = skin.eye_rgb();

    // 0. Dynamic velocity wake particles (stardust/voxel motes trailing behind brisk movement!)
    let vx = c.vx as f32;
    let vy = c.vy as f32;
    let spd = vx.hypot(vy);
    if spd > 38.0 {
        let nx = -vx / spd;
        let ny = -vy / spd;
        let px = -ny;
        let py = nx;
        let wake_strength = ((spd - 38.0) / 180.0).clamp(0.25, 1.0);
        for i in 0..4usize {
            let fi = (i + 1) as f32;
            let dist = r * (0.95 + fi * 0.42) * (0.75 + 0.35 * wake_strength);
            let flutter = ((phase * 3.2 + fi * 1.4).sin()) * r * 0.14;
            let wx = node.cx + nx * dist + px * flutter;
            let wy = node.cy + ny * dist + py * flutter;
            let fade = (1.0 - fi * 0.21).max(0.18) * wake_strength * op;
            let (wr, wg, wb) = if i % 2 == 0 { c.rgb } else { acc };
            let sz = (r * (0.20 - fi * 0.03)).max(2.2 * scale);
            if i % 2 == 0 {
                canvas.fill_round_rect(
                    wx - sz * 0.5,
                    wy - sz * 0.5,
                    sz,
                    sz,
                    sz * 0.32,
                    Rgba::new(wr, wg, wb, (215.0 * fade) as u8),
                );
            } else {
                canvas.draw_four_point_star(
                    wx,
                    wy,
                    sz * 0.85,
                    1.1 * scale,
                    Rgba::new(ice.0, ice.1, ice.2, (205.0 * fade) as u8),
                );
            }
        }
    }

    // 0b. State-reactive expressive micro-VFX across Wave / Work / Review (all skins + Codex Pets!)
    if c.mood == SwarmGoopMood::Shy {
        // Cheerful twin wave sparkles + soft welcoming outer halo
        let pulse = 0.5 + 0.5 * (phase * 2.4).sin();
        canvas.stroke_circle(
            node.cx,
            node.cy,
            r * (1.24 + 0.14 * pulse),
            1.4 * scale,
            Rgba::new(acc.0, acc.1, acc.2, (115.0 * (1.0 - pulse * 0.4) * op) as u8),
        );
        for side in [-1.0f32, 1.0] {
            let sx = node.cx + side * r * 1.15;
            let sy = node.cy - r * (0.95 + 0.16 * (phase * 2.8 + side).sin());
            canvas.draw_four_point_star(
                sx,
                sy,
                (r * 0.24).max(3.4 * scale),
                1.3 * scale,
                Rgba::new(ice.0, ice.1, ice.2, (235.0 * op) as u8),
            );
        }
    } else if c.mood == SwarmGoopMood::Work && spd <= 38.0 {
        // Luminous rotating orbital energy comet + active work sparks
        let comet_r = r * 1.38;
        for step in 0..5usize {
            let ang = phase * 1.85 - (step as f32) * 0.24;
            let ox = node.cx + ang.cos() * comet_r;
            let oy = node.cy + ang.sin() * comet_r;
            let fade = (1.0 - step as f32 * 0.18).max(0.18);
            let dot_r = (r * (0.12 - step as f32 * 0.014)).max(1.6 * scale);
            let (dr, dg, db) = if step == 0 { ice } else { c.rgb };
            canvas.fill_circle(ox, oy, dot_r, Rgba::new(dr, dg, db, (215.0 * fade * op) as u8));
        }
    } else if c.mood == SwarmGoopMood::Look && c.look_at.is_some() {
        // Directional review focus-reticle glint oriented toward `look_at`
        let len = c.look_dx.hypot(c.look_dy).max(0.001);
        let dx = c.look_dx / len;
        let dy = c.look_dy / len;
        let gx = node.cx + dx * r * 1.42;
        let gy = node.cy + dy * r * 1.42;
        let pulse = 0.75 + 0.25 * (phase * 2.0).sin();
        canvas.stroke_circle(
            gx,
            gy,
            (r * 0.20 * pulse).max(3.2 * scale),
            1.3 * scale,
            Rgba::new(ice.0, ice.1, ice.2, (210.0 * op) as u8),
        );
        canvas.fill_circle(
            gx,
            gy,
            (r * 0.07).max(1.4 * scale),
            Rgba::new(acc.0, acc.1, acc.2, (240.0 * op) as u8),
        );
    }

    // 1. Declarative celebration visual (`motion.celebrate_animation` + `effects.celebrate_colors/count`)
    if c.mood == SwarmGoopMood::Happy {
        let palette = skin.celebrate_palette_rgb(c.rgb);
        let count = usize::from(skin.effects.celebrate_count).max(8);
        let burst_t = (c.celebrate_age * 1.8).clamp(0.0, 1.0);
        let burst_eased = 1.0 - (1.0 - burst_t).powi(3);
        match skin.motion.celebrate_animation {
            SwarmCelebrateAnimation::None => {}
            SwarmCelebrateAnimation::ConfettiHop => {
                // Expanding soft joy halo + ballistic-arc tumbling confetti voxels + rising sparkles!
                let ring_t = (c.celebrate_age * 1.1) % 1.0;
                canvas.stroke_circle(
                    node.cx,
                    node.cy,
                    r * (1.12 + ring_t * 0.92),
                    1.8 * scale,
                    Rgba::new(acc.0, acc.1, acc.2, ((1.0 - ring_t) * 165.0 * op) as u8),
                );
                if count > 0 {
                    for i in 0..count {
                        let (cr, cg, cb) = palette[i % palette.len()];
                        let ang = phase * 0.82 + (i as f32) * (std::f32::consts::TAU / count as f32);
                        let arc_lift = ((phase * 1.6 + i as f32 * 0.9).sin() * 0.5 + 0.5) * r * 0.22;
                        let orbit_r = r * (1.30 + 0.40 * burst_eased + 0.10 * (phase + i as f32).sin());
                        let ox = node.cx + ang.cos() * orbit_r;
                        let oy = node.cy + ang.sin() * orbit_r * 0.80 - r * 0.16 * burst_eased - arc_lift;
                        let s = (r * (0.26 - 0.02 * (i % 3) as f32)).max(3.4 * scale);
                        if i % 3 == 0 {
                            canvas.draw_four_point_star(
                                ox,
                                oy,
                                s * 0.72,
                                1.3 * scale,
                                Rgba::new(cr, cg, cb, (248.0 * op) as u8),
                            );
                        } else {
                            canvas.fill_round_rect(
                                ox - s * 0.5,
                                oy - s * 0.5,
                                s,
                                s,
                                s * 0.25,
                                Rgba::new(cr, cg, cb, (245.0 * op) as u8),
                            );
                        }
                    }
                }
            }
            SwarmCelebrateAnimation::RingBurst => {
                let cycle = (c.celebrate_age * 0.95) % 1.0;
                let (c0r, c0g, c0b) = palette[0];
                let (c1r, c1g, c1b) = palette[1 % palette.len()];
                let rad1 = r * (1.05 + cycle * 0.95);
                let a1 = ((1.0 - cycle) * 210.0 * op) as u8;
                canvas.stroke_circle(node.cx, node.cy, rad1, 2.2 * scale, Rgba::new(c0r, c0g, c0b, a1));
                let cycle2 = (cycle + 0.5) % 1.0;
                let rad2 = r * (1.05 + cycle2 * 0.95);
                let a2 = ((1.0 - cycle2) * 185.0 * op) as u8;
                canvas.stroke_circle(node.cx, node.cy, rad2, 1.6 * scale, Rgba::new(c1r, c1g, c1b, a2));
            }
            SwarmCelebrateAnimation::HaloSpin => {
                let halo_r = r * 1.38;
                let (hr, hg, hb) = palette[1 % palette.len()];
                canvas.stroke_circle(
                    node.cx,
                    node.cy,
                    halo_r,
                    1.8 * scale,
                    Rgba::new(hr, hg, hb, (155.0 * op) as u8),
                );
                let n = count.clamp(3, 8);
                for i in 0..n {
                    let (cr, cg, cb) = palette[i % palette.len()];
                    let ang = phase * 1.15 + (i as f32) * (std::f32::consts::TAU / n as f32);
                    let ox = node.cx + ang.cos() * halo_r;
                    let oy = node.cy + ang.sin() * halo_r;
                    canvas.fill_circle(ox, oy, (r * 0.14).max(2.6 * scale), Rgba::new(cr, cg, cb, (245.0 * op) as u8));
                }
            }
            SwarmCelebrateAnimation::SparkleRise => {
                let n = count.clamp(2, 10);
                for i in 0..n {
                    let (cr, cg, cb) = palette[i % palette.len()];
                    let u = ((c.celebrate_age * 0.85) + (i as f32) / (n as f32)) % 1.0;
                    let spread = ((i as f32) - (n as f32 - 1.0) * 0.5) / (n as f32).max(1.0);
                    let sx = node.cx + spread * r * 2.5 + (phase + i as f32).sin() * r * 0.18;
                    let sy = node.cy + r * 0.35 - u * r * 2.35;
                    let fade = (1.0 - u).clamp(0.0, 1.0);
                    let sr = (r * 0.24 * (0.65 + 0.35 * fade)).max(3.2 * scale);
                    canvas.draw_four_point_star(
                        sx,
                        sy,
                        sr,
                        1.4 * scale,
                        Rgba::new(cr, cg, cb, (245.0 * fade * op) as u8),
                    );
                }
            }
        }
        return;
    }

    if skin.particles.count == 0 {
        return;
    }

    match skin.particles.kind {
        SwarmParticleKind::Voxels => {
            if c.mood == SwarmGoopMood::Idle
                && skin.motion.idle_animation == SwarmIdleAnimation::OrbitalHover
            {
                // 100% original Voxy Free-Hover Idle: inclined orbital halo of 3-4 glowing pixel-voxels!
                let count = skin.particles.count.clamp(3, 4) as usize;
                let cols = [c.rgb, sec, acc, ice];
                for i in 0..count {
                    let ang = phase * 0.65 + (i as f32) * (std::f32::consts::TAU / count as f32);
                    let depth = 0.82 + 0.24 * ang.sin();
                    let ox = node.cx + ang.cos() * r * 1.48;
                    let oy = node.cy + ang.sin() * r * 0.62 - r * 0.26;
                    let s = (r * 0.26 * depth).max(3.4 * scale);
                    let (cr, cg, cb) = cols[i % cols.len()];
                    canvas.fill_round_rect(
                        ox - s * 0.5,
                        oy - s * 0.5,
                        s,
                        s,
                        s * 0.25,
                        Rgba::new(cr, cg, cb, (235.0 * op) as u8),
                    );
                }
            } else {
                // Active work/look or non-orbital idle: drifting square pixel-voxels off shoulder
                let b1 = phase.sin() * r * 0.09;
                let s1 = (r * 0.34).max(4.5 * scale);
                let p1x = node.cx - r * 1.18 + vel_lag_x - s1 * 0.5;
                let p1y = node.cy - r * 1.12 + b1 + vel_lag_y - s1 * 0.5;
                canvas.fill_round_rect(
                    p1x,
                    p1y,
                    s1,
                    s1,
                    s1 * 0.24,
                    Rgba::new(c.rgb.0, c.rgb.1, c.rgb.2, (245.0 * op) as u8),
                );
                if skin.particles.count >= 2 {
                    let b2 = (phase * 1.25 + 1.1).cos() * r * 0.10;
                    let s2 = (r * 0.25).max(3.5 * scale);
                    let p2x = node.cx - r * 1.46 + vel_lag_x * 1.35 - s2 * 0.5;
                    let p2y = node.cy - r * 0.62 + b2 + vel_lag_y * 1.35 - s2 * 0.5;
                    canvas.fill_round_rect(
                        p2x,
                        p2y,
                        s2,
                        s2,
                        s2 * 0.24,
                        Rgba::new(sec.0, sec.1, sec.2, (230.0 * op) as u8),
                    );
                }
                if skin.particles.count >= 3 {
                    let b3 = (phase * 1.55 + 2.3).sin() * r * 0.11;
                    let s3 = (r * 0.20).max(3.0 * scale);
                    let p3x = node.cx + r * 1.22 + vel_lag_x * 1.15 - s3 * 0.5;
                    let p3y = node.cy - r * 0.96 + b3 + vel_lag_y * 1.15 - s3 * 0.5;
                    canvas.fill_round_rect(
                        p3x,
                        p3y,
                        s3,
                        s3,
                        s3 * 0.25,
                        Rgba::new(acc.0, acc.1, acc.2, (235.0 * op) as u8),
                    );
                }
                if skin.particles.count >= 4 {
                    let b4 = (phase * 1.85 + 0.7).cos() * r * 0.10;
                    let s4 = (r * 0.18).max(2.8 * scale);
                    let p4x = node.cx + r * 1.36 + vel_lag_x * 1.45 - s4 * 0.5;
                    let p4y = node.cy - r * 0.34 + b4 + vel_lag_y * 1.45 - s4 * 0.5;
                    canvas.fill_round_rect(
                        p4x,
                        p4y,
                        s4,
                        s4,
                        s4 * 0.25,
                        Rgba::new(ice.0, ice.1, ice.2, (220.0 * op) as u8),
                    );
                }
            }
            // Tiny crisp ice pixel accent nested inside top-left corner of Voxy (parametric Voxy only!)
            if node.body_shape == SwarmBodyShape::VoxySubd && !node.use_custom_sprite {
                let in_s = (r * 0.21).max(3.0 * scale);
                canvas.fill_round_rect(
                    node.cx - r * 0.68 + c.look_dx * r * 0.10 * node.gaze_strength - in_s * 0.5,
                    node.cy - r * 0.60 - in_s * 0.5,
                    in_s,
                    in_s,
                    in_s * 0.24,
                    Rgba::new(ice.0, ice.1, ice.2, (220.0 * op) as u8),
                );
            }
        }
        SwarmParticleKind::VertexNode => {
            // Hexie tethered floating MCP vertex-node orb on top-right facet
            let bob = phase.sin() * r * 0.08;
            let nx = node.cx + r * 0.86 + vel_lag_x;
            let ny = node.cy - r * 1.04 + bob + vel_lag_y;
            canvas.draw_dashed_line(
                node.cx + r * 0.44,
                node.cy - r * 0.68,
                nx,
                ny,
                1.4 * scale,
                3.0 * scale,
                3.0 * scale,
                Rgba::new(acc.0, acc.1, acc.2, (220.0 * op) as u8),
            );
            canvas.fill_circle(
                nx,
                ny,
                (r * 0.22).max(3.8 * scale),
                Rgba::new(22, 185, 230, (250.0 * op) as u8),
            );
            canvas.fill_circle(
                nx,
                ny,
                (r * 0.09).max(1.6 * scale),
                Rgba::new(ice.0, ice.1, ice.2, (250.0 * op) as u8),
            );
        }
        SwarmParticleKind::BezierHandles => {
            // Nody floating Bezier tangent arc + twin hollow control-vertex rings
            let sway = phase.sin() * r * 0.06;
            let lx = node.cx - r * 0.96 + vel_lag_x;
            let ly = node.cy - r * 0.82 + sway + vel_lag_y;
            let rx = node.cx + r * 0.96 + vel_lag_x;
            let ry = node.cy - r * 0.82 - sway + vel_lag_y;
            let mid_x = node.cx + vel_lag_x * 0.5;
            let mid_y = node.cy - r * 1.24 + vel_lag_y * 0.5;
            let arc_col = Rgba::new(22, 185, 230, (230.0 * op) as u8);
            canvas.draw_line(lx, ly, mid_x, mid_y, 1.5 * scale, arc_col);
            canvas.draw_line(mid_x, mid_y, rx, ry, 1.5 * scale, arc_col);
            let hr = (r * 0.16).max(3.0 * scale);
            let navy = skin.navy_rgb();
            for (hx, hy) in [(lx, ly), (rx, ry)] {
                canvas.fill_circle(hx, hy, hr, Rgba::new(navy.0, navy.1, navy.2, (240.0 * op) as u8));
                canvas.stroke_circle(
                    hx,
                    hy,
                    hr,
                    1.4 * scale,
                    Rgba::new(ice.0, ice.1, ice.2, (250.0 * op) as u8),
                );
            }
        }
        SwarmParticleKind::None => {}
    }
}

/// Draw background DCC/Browser signal-slot visual cues behind the companion body.
fn draw_signal_background_effects(
    canvas: &mut Canvas<'_>,
    c: &ActiveSwarmCursor,
    node: &CompanionNode,
    skin: &SwarmSkinSpec,
    scale: f32,
) {
    let r = node.r;
    let op = node.opacity;
    match skin.effects.aura_style {
        SwarmAuraStyle::None => return,
        SwarmAuraStyle::Ring => {
            let pulse = 0.5 + 0.5 * (c.anim_phase * 1.2).sin();
            canvas.stroke_circle(
                node.cx,
                node.cy,
                r * (1.28 + 0.08 * pulse),
                1.6 * scale,
                Rgba::new(c.rgb.0, c.rgb.1, c.rgb.2, (135.0 * op) as u8),
            );
            return;
        }
        SwarmAuraStyle::Corners => {
            let bx = r * 1.26;
            let by = r * 1.20;
            let tick = (r * 0.30).max(4.5 * scale);
            let col = Rgba::new(c.rgb.0, c.rgb.1, c.rgb.2, (195.0 * op) as u8);
            let th = 1.5 * scale;
            for sx in [-1.0f32, 1.0] {
                for sy in [-1.0f32, 1.0] {
                    let cx = node.cx + sx * bx;
                    let cy = node.cy + sy * by;
                    canvas.draw_line(cx, cy, cx - sx * tick, cy, th, col);
                    canvas.draw_line(cx, cy, cx, cy - sy * tick, th, col);
                }
            }
            return;
        }
        SwarmAuraStyle::Adaptive => {}
    }
    let Some(sig) = c.signal.as_ref() else {
        return;
    };
    let inten = sig.intensity.unwrap_or(0.65);
    let mod_lower = sig
        .modifier
        .as_deref()
        .unwrap_or("")
        .to_ascii_lowercase();
    let is_mirror = sig.symmetry == Some(true)
        || sig.impression == SwarmCursorImpression::Mirror
        || mod_lower.contains("mirror")
        || mod_lower.contains("sym");
    let is_array = sig.impression == SwarmCursorImpression::Array || mod_lower.contains("array");
    let is_sculpt = matches!(
        sig.impression,
        SwarmCursorImpression::Sculpt | SwarmCursorImpression::Smooth
    );

    if is_sculpt {
        // Dual concentric breathing sculpting / smoothing brush aura + 4 orbiting clay/vertex motes!
        let pulse = 0.5 + 0.5 * (c.anim_phase * 1.4).sin();
        let rad = r * (1.35 + 0.45 * inten + 0.08 * pulse);
        canvas.stroke_circle(
            node.cx,
            node.cy,
            rad,
            1.6 * scale,
            Rgba::new(c.rgb.0, c.rgb.1, c.rgb.2, (125.0 * op) as u8),
        );
        canvas.stroke_circle(
            node.cx,
            node.cy,
            rad * 0.84,
            1.0 * scale,
            Rgba::new(233, 246, 251, (65.0 * op) as u8),
        );
        for i in 0..4usize {
            let ang = c.anim_phase * 1.25 + (i as f32) * std::f32::consts::FRAC_PI_2;
            let mx = node.cx + ang.cos() * rad;
            let my = node.cy + ang.sin() * rad;
            canvas.fill_circle(
                mx,
                my,
                (r * 0.09).max(1.8 * scale),
                Rgba::new(233, 246, 251, (205.0 * op) as u8),
            );
        }
    }

    if is_mirror {
        // Dashed vertical symmetry plane + translucent reflected ghost voxel beside Voxy!
        let axis_x = node.cx + r * 1.38;
        canvas.draw_dashed_line(
            axis_x,
            node.cy - r * 1.25,
            axis_x,
            node.cy + r * 1.25,
            1.4 * scale,
            4.0 * scale,
            3.5 * scale,
            Rgba::new(22, 185, 230, (190.0 * op) as u8),
        );
        let ghost_x = axis_x + r * 0.72;
        let gs = r * 0.78;
        canvas.fill_round_rect(
            ghost_x - gs * 0.5,
            node.cy - gs * 0.5,
            gs,
            gs,
            gs * node.subd_ratio.clamp(0.15, 0.45),
            Rgba::new(c.rgb.0, c.rgb.1, c.rgb.2, (72.0 * op) as u8),
        );
        canvas.stroke_round_rect(
            ghost_x - gs * 0.5,
            node.cy - gs * 0.5,
            gs,
            gs,
            gs * node.subd_ratio.clamp(0.15, 0.45),
            1.1 * scale,
            Rgba::new(233, 246, 251, (150.0 * op) as u8),
        );
    }

    if is_array {
        // 2 translucent mini-voxel array instances fanning neatly behind Voxy!
        for k in [2usize, 1] {
            let kf = k as f32;
            let off_x = r * (0.62 * kf);
            let off_y = -r * (0.28 * kf);
            let s = r * (1.28 - 0.16 * kf);
            let a = (105.0 - 28.0 * kf).max(28.0) * op;
            canvas.fill_round_rect(
                node.cx + off_x - s * 0.5,
                node.cy + off_y - s * 0.5,
                s,
                s,
                s * 0.28,
                Rgba::new(c.rgb.0, c.rgb.1, c.rgb.2, a as u8),
            );
        }
    }

    if sig.impression == SwarmCursorImpression::Light {
        // Warm studio key-light directional rays + shimmering bokeh star glints
        let warm = skin.warn_rgb();
        let lcol = Rgba::new(warm.0, warm.1, warm.2, (175.0 * op) as u8);
        for ang in [-0.50f32, 0.0, 0.50] {
            let x0 = node.cx + r * 1.12 * ang.cos();
            let y0 = node.cy + r * 1.12 * ang.sin();
            let x1 = node.cx + r * 1.76 * ang.cos();
            let y1 = node.cy + r * 1.76 * ang.sin();
            canvas.draw_line(x0, y0, x1, y1, 1.8 * scale, lcol);
        }
        let glint_t = 0.65 + 0.35 * (c.anim_phase * 2.2).sin();
        canvas.draw_four_point_star(
            node.cx + r * 1.56,
            node.cy - r * 0.72,
            (r * 0.24 * glint_t).max(3.2 * scale),
            1.2 * scale,
            Rgba::new(255, 245, 200, (230.0 * op) as u8),
        );
    }

    if sig.impression == SwarmCursorImpression::Sim {
        // Swirling simulation vortex micro-particles
        let acc = skin.accent_rgb();
        for i in 0..6usize {
            let fi = i as f32;
            let ang = c.anim_phase * 2.1 + fi * (std::f32::consts::TAU / 6.0);
            let swirl_r = r * (1.15 + 0.32 * ((c.anim_phase + fi * 0.7).sin() * 0.5 + 0.5));
            let sx = node.cx + ang.cos() * swirl_r;
            let sy = node.cy + ang.sin() * swirl_r;
            let (sr, sg, sb) = if i % 2 == 0 { c.rgb } else { acc };
            canvas.fill_circle(
                sx,
                sy,
                (r * 0.11).max(2.0 * scale),
                Rgba::new(sr, sg, sb, (210.0 * op) as u8),
            );
        }
    }
}

/// Draw crisp foreground DCC/Browser signal-slot indicators (SubD cage brackets,
/// Bevel chamfers, UV 2x2 checker tile, Boolean cut, Extrude arrow, Type caret, Wait voxels).
fn draw_signal_foreground_effects(
    canvas: &mut Canvas<'_>,
    c: &ActiveSwarmCursor,
    node: &CompanionNode,
    skin: &SwarmSkinSpec,
    scale: f32,
) {
    if skin.effects.aura_style != SwarmAuraStyle::Adaptive {
        return;
    }
    let Some(sig) = c.signal.as_ref() else {
        return;
    };
    let r = node.r;
    let op = node.opacity;
    let ice = skin.eye_rgb();
    let warn = skin.warn_rgb();
    let mod_lower = sig
        .modifier
        .as_deref()
        .unwrap_or("")
        .to_ascii_lowercase();

    // Wireframe / SubD-0 cage corner ticks framing Voxy's cube!
    if sig.wireframe == Some(true) || sig.subd_level == Some(0) {
        let bx = r * 1.16;
        let by = r * 1.10;
        let tick = (r * 0.30).max(4.5 * scale);
        let col = Rgba::new(ice.0, ice.1, ice.2, (215.0 * op) as u8);
        let th = 1.4 * scale;
        for sx in [-1.0f32, 1.0] {
            for sy in [-1.0f32, 1.0] {
                let cx = node.cx + sx * bx;
                let cy = node.cy + sy * by;
                canvas.draw_line(cx, cy, cx - sx * tick, cy, th, col);
                canvas.draw_line(cx, cy, cx, cy - sy * tick, th, col);
            }
        }
    }

    if sig.impression == SwarmCursorImpression::Bevel || mod_lower.contains("bevel") {
        // Luminous 45-degree chamfer accent lines on top-right & bottom-left corners
        let col = Rgba::new(ice.0, ice.1, ice.2, (240.0 * op) as u8);
        canvas.draw_line(
            node.cx + r * 0.56,
            node.cy - r * 1.06,
            node.cx + r * 1.10,
            node.cy - r * 0.52,
            2.1 * scale,
            col,
        );
        canvas.draw_line(
            node.cx - r * 1.10,
            node.cy + r * 0.52,
            node.cx - r * 0.56,
            node.cy + r * 1.06,
            2.1 * scale,
            col,
        );
    }

    if sig.impression == SwarmCursorImpression::Uv || mod_lower.contains("uv") {
        // Adorable 2x2 cyan/ice UV checkerboard badge at top-right shoulder
        let cell = (r * 0.24).max(3.5 * scale);
        let ox = node.cx + r * 0.84;
        let oy = node.cy - r * 1.08;
        for row in 0..2 {
            for col_i in 0..2 {
                let light = (row + col_i) % 2 == 0;
                let rgba = if light {
                    Rgba::new(ice.0, ice.1, ice.2, (245.0 * op) as u8)
                } else {
                    Rgba::new(11, 31, 69, (240.0 * op) as u8)
                };
                canvas.fill_round_rect(
                    ox + (col_i as f32) * cell,
                    oy + (row as f32) * cell,
                    cell,
                    cell,
                    1.0,
                    rgba,
                );
            }
        }
    }

    if sig.impression == SwarmCursorImpression::Extrude || mod_lower.contains("extrude") {
        let ax0 = node.cx + r * 1.10;
        let ax1 = node.cx + r * 1.66;
        let col = Rgba::new(ice.0, ice.1, ice.2, (240.0 * op) as u8);
        canvas.draw_line(ax0, node.cy, ax1, node.cy, 2.0 * scale, col);
        canvas.draw_line(ax1, node.cy, ax1 - r * 0.26, node.cy - r * 0.22, 2.0 * scale, col);
        canvas.draw_line(ax1, node.cy, ax1 - r * 0.26, node.cy + r * 0.22, 2.0 * scale, col);
    }

    if sig.impression == SwarmCursorImpression::Boolean || mod_lower.contains("bool") {
        let s = r * 0.58;
        canvas.stroke_round_rect(
            node.cx + r * 0.52,
            node.cy - r * 1.12,
            s,
            s,
            s * 0.18,
            1.6 * scale,
            Rgba::new(warn.0, warn.1, warn.2, (235.0 * op) as u8),
        );
    }

    if sig.impression == SwarmCursorImpression::Render {
        // Horizontal live scanline sweep across Voxy's face
        let scan_t = (c.anim_phase * 0.45).sin();
        let sy = node.cy + scan_t * r * 0.68;
        canvas.draw_line(
            node.cx - r * 0.88,
            sy,
            node.cx + r * 0.88,
            sy,
            1.8 * scale,
            Rgba::new(ice.0, ice.1, ice.2, (210.0 * op) as u8),
        );
    }

    if sig.impression == SwarmCursorImpression::Type {
        // Pulsing vertical text caret beside Voxy
        let blink_on = (c.anim_phase * 2.2).sin() > -0.2;
        if blink_on {
            let cx = node.cx + r * 1.24;
            canvas.draw_line(
                cx,
                node.cy - r * 0.56,
                cx,
                node.cy + r * 0.56,
                2.2 * scale,
                Rgba::new(ice.0, ice.1, ice.2, (245.0 * op) as u8),
            );
        }
    }

    if sig.impression == SwarmCursorImpression::Wait {
        // Smooth 6-dot comet-tail orbiting progress spinner (head-to-tail alpha & radius taper)
        let acc = skin.accent_rgb();
        for i in 0..6usize {
            let tail = i as f32 / 5.0;
            let ang = c.anim_phase * 2.4 - (i as f32) * 0.48;
            let ox = node.cx + ang.cos() * r * 1.38;
            let oy = node.cy + ang.sin() * r * 1.38;
            let rad = (r * (0.16 - 0.08 * tail)).max(1.8 * scale);
            let alpha = ((1.0 - tail * 0.72) * 245.0 * op) as u8;
            let (wr, wg, wb) = if i == 0 { ice } else if i <= 2 { c.rgb } else { acc };
            canvas.fill_circle(ox, oy, rad, Rgba::new(wr, wg, wb, alpha));
        }
    }

    if sig.impression == SwarmCursorImpression::Warn {
        let pulse = 0.5 + 0.5 * (c.anim_phase * 3.0).sin();
        canvas.stroke_round_rect(
            node.cx - r * 1.10,
            node.cy - r * 1.04,
            r * 2.20,
            r * 2.08,
            r * 0.52,
            2.0 * scale,
            Rgba::new(warn.0, warn.1, warn.2, (235.0 * op) as u8),
        );
        // Outer pulsing amber radar halo + top-right alert spark ticks
        canvas.stroke_circle(
            node.cx,
            node.cy,
            r * (1.30 + 0.16 * pulse),
            1.4 * scale,
            Rgba::new(warn.0, warn.1, warn.2, ((1.0 - pulse * 0.65) * 170.0 * op) as u8),
        );
        for side in [-1.0f32, 1.0] {
            let tx = node.cx + side * r * 1.18;
            let ty = node.cy - r * 1.06;
            canvas.draw_line(
                tx,
                ty,
                tx + side * r * 0.24,
                ty - r * 0.22,
                1.8 * scale,
                Rgba::new(warn.0, warn.1, warn.2, (240.0 * op) as u8),
            );
        }
    }
}

fn draw_companion_face_and_crown(
    canvas: &mut Canvas<'_>,
    c: &ActiveSwarmCursor,
    node: &CompanionNode,
    skin: &SwarmSkinSpec,
    scale: f32,
) {
    let r = node.r;
    let op = node.opacity;
    let gaze_mul = node.gaze_strength;
    // Dynamic 2.5D head-turn bias: front face + eyes shift unmistakably toward `look_at`!
    let front_bias = if node.body_shape == SwarmBodyShape::VoxySubd && !node.use_custom_sprite {
        r * (node.bevel_depth * 0.48 + c.look_dx * 0.22 * gaze_mul)
    } else {
        0.0
    };
    let gaze_x = node.cx + front_bias + c.look_dx * r * 0.16 * gaze_mul;
    let gaze_y = node.cy + c.look_dy * r * 0.19 * gaze_mul + r * 0.02;

    let eye_rgb = skin.eye_rgb();
    let pupil_rgb = skin.pupil_rgb();
    let blush_rgb = skin.blush_rgb();
    let succ_rgb = skin.success_rgb();
    let eye_col = Rgba::new(eye_rgb.0, eye_rgb.1, eye_rgb.2, (252.0 * op) as u8);
    let pupil_col = Rgba::new(pupil_rgb.0, pupil_rgb.1, pupil_rgb.2, (252.0 * op) as u8);

    // Subtle luminous gaze-lock focus ticks when actively looking at a reference/controller!
    if skin.motion.gaze_ticks
        && c.look_at.is_some()
        && matches!(c.mood, SwarmGoopMood::Look | SwarmGoopMood::Work)
    {
        let len = c.look_dx.hypot(c.look_dy);
        if len > 0.25 {
            let ux = c.look_dx / len;
            let uy = c.look_dy / len;
            let pulse = 0.65 + 0.35 * (c.anim_phase * 2.1).sin();
            for (k, dist_mul) in [(0usize, 1.38f32), (1usize, 1.66f32)] {
                let tx = node.cx + ux * r * dist_mul;
                let ty = node.cy + uy * r * dist_mul;
                let sz = (r * (0.14 - 0.03 * k as f32)).max(2.4 * scale);
                let alpha = ((if k == 0 { 220.0 } else { 140.0 }) * pulse * op) as u8;
                canvas.fill_round_rect(
                    tx - sz * 0.5,
                    ty - sz * 0.5,
                    sz,
                    sz,
                    sz * 0.3,
                    Rgba::new(eye_rgb.0, eye_rgb.1, eye_rgb.2, alpha),
                );
            }
        }
    }

    // Completion badge for Happy/Done mood (rendered for both parametric & custom_sprite agents!)
    if c.mood == SwarmGoopMood::Happy {
        draw_done_badge(canvas, node, succ_rgb, op, skin.effects.done_badge, scale);
    }

    // Custom PNG sprites bring their own face artwork; skip parametric blush/eyes.
    if !node.use_custom_sprite {
        // Optional soft cheek blush (Happy / Shy)
        if matches!(c.mood, SwarmGoopMood::Happy | SwarmGoopMood::Shy) {
            let blush_a = if c.mood == SwarmGoopMood::Shy {
                0.55
            } else {
                0.40
            };
            let blush = Rgba::new(
                blush_rgb.0,
                blush_rgb.1,
                blush_rgb.2,
                (255.0 * blush_a * op) as u8,
            );
            for side in [-1.0f32, 1.0] {
                canvas.fill_round_rect(
                    gaze_x + side * r * 0.44 - r * 0.16,
                    gaze_y + r * 0.22 - r * 0.09,
                    r * 0.32,
                    r * 0.18,
                    r * 0.09,
                    blush,
                );
            }
        }

        let blink_iv = skin.motion.blink_interval_secs;
        let natural_blink = blink_iv > 0.25
            && c.blink_timer > (blink_iv - 0.16)
            && c.blink_timer < (blink_iv - 0.04);
        let eye_spacing = r * 0.28;
        let is_focused_grab = skin.motion.focused_brows
            && matches!(
                c.signal.as_ref().map(|s| s.impression),
                Some(
                    SwarmCursorImpression::Grab
                        | SwarmCursorImpression::Sculpt
                        | SwarmCursorImpression::Rig
                        | SwarmCursorImpression::Extrude
                )
            );
        if c.mood == SwarmGoopMood::Happy {
            let arc_w = r * 0.21;
            let arc_h = r * 0.14;
            let thick = (r * 0.11).max(1.8 * scale);
            for side in [-1.0f32, 1.0] {
                let ex = gaze_x + side * eye_spacing;
                let ey = gaze_y + r * 0.04;
                canvas.draw_line(ex - arc_w, ey + arc_h * 0.4, ex, ey - arc_h * 0.6, thick, eye_col);
                canvas.draw_line(ex, ey - arc_h * 0.6, ex + arc_w, ey + arc_h * 0.4, thick, eye_col);
            }
        } else if c.mood == SwarmGoopMood::Blink || natural_blink {
            let ew = r * 0.26;
            let thick = (r * 0.10).max(1.7 * scale);
            for side in [-1.0f32, 1.0] {
                let ex = gaze_x + side * eye_spacing;
                canvas.draw_line(ex - ew * 0.5, gaze_y, ex + ew * 0.5, gaze_y, thick, eye_col);
            }
        } else {
            match skin.geometry.eye_style {
                SwarmEyeStyle::VoxelSquare => {
                    // Approved B · Voxy signature eyes: crisp rounded-square sockets + expressive dark pupils + catchlight!
                    let sw = (r * 0.35).max(4.5 * scale);
                    let sh = (r * if is_focused_grab { 0.37 } else { 0.44 }).max(5.2 * scale);
                    let pw = sw * 0.50;
                    let ph = sh * 0.54;
                    let p_off_x = c.look_dx * sw * 0.29 * gaze_mul;
                    let p_off_y = c.look_dy * sh * 0.24 * gaze_mul;
                    let glint = (pw * 0.28).max(1.2 * scale);
                    let glint_col = Rgba::new(255, 255, 255, (238.0 * op) as u8);
                    for side in [-1.0f32, 1.0] {
                        let ex = gaze_x + side * (r * 0.29);
                        canvas.fill_round_rect(
                            ex - sw * 0.5,
                            gaze_y - sh * 0.5,
                            sw,
                            sh,
                            sw * 0.34,
                            eye_col,
                        );
                        let px = ex + p_off_x;
                        let py = gaze_y + p_off_y;
                        canvas.fill_round_rect(
                            px - pw * 0.5,
                            py - ph * 0.5,
                            pw,
                            ph,
                            pw * 0.38,
                            pupil_col,
                        );
                        if skin.motion.eye_catchlight {
                            canvas.fill_circle(px - pw * 0.18, py - ph * 0.22, glint, glint_col);
                        }
                        if is_focused_grab {
                            canvas.draw_line(
                                ex - sw * 0.44,
                                gaze_y - sh * 0.62 - side * r * 0.04,
                                ex + sw * 0.44,
                                gaze_y - sh * 0.62 + side * r * 0.04,
                                (r * 0.075).max(1.4 * scale),
                                pupil_col,
                            );
                        }
                    }
                }
                SwarmEyeStyle::Pill => {
                    let ew = (r * 0.24).max(2.6 * scale);
                    let eh = (r * 0.48).max(5.5 * scale);
                    for side in [-1.0f32, 1.0] {
                        let ex = gaze_x + side * eye_spacing;
                        canvas.fill_round_rect(
                            ex - ew * 0.5,
                            gaze_y - eh * 0.5,
                            ew,
                            eh,
                            ew * 0.5,
                            eye_col,
                        );
                    }
                }
                SwarmEyeStyle::Visor => {
                    // Dual-tone glowing capsules inside dark visor + gaze tracking
                    let ew = (r * 0.23).max(2.6 * scale);
                    let eh = (r * if is_focused_grab { 0.38 } else { 0.47 }).max(5.2 * scale);
                    let left_ex = gaze_x - eye_spacing;
                    let right_ex = gaze_x + eye_spacing;
                    let acc = skin.accent_rgb();
                    canvas.fill_round_rect(
                        left_ex - ew * 0.5,
                        gaze_y - eh * 0.5,
                        ew,
                        eh,
                        ew * 0.5,
                        eye_col,
                    );
                    canvas.fill_round_rect(
                        right_ex - ew * 0.5,
                        gaze_y - eh * 0.5,
                        ew,
                        eh,
                        ew * 0.5,
                        Rgba::new(acc.0, acc.1, acc.2, (252.0 * op) as u8),
                    );
                }
            }
        }
    }

    // Minimal geometric DCC Crown badge perched cleanly above the top edge
    let crown_x = node.cx + front_bias;
    let crown_y = node.cy - r * 1.12;
    match c.crown {
        SwarmGoopCrown::None => {}
        SwarmGoopCrown::Joint => {
            let cr = (r * 0.22).max(3.5 * scale);
            canvas.fill_circle(crown_x, crown_y, cr, Rgba::new(11, 31, 69, (225.0 * op) as u8));
            canvas.stroke_circle(
                crown_x,
                crown_y,
                cr,
                1.4 * scale,
                Rgba::new(22, 185, 230, (250.0 * op) as u8),
            );
            canvas.fill_circle(
                crown_x,
                crown_y,
                cr * 0.36,
                Rgba::new(233, 246, 251, (245.0 * op) as u8),
            );
        }
        SwarmGoopCrown::Clay => {
            let cr = (r * 0.16).max(2.8 * scale);
            canvas.fill_circle(
                crown_x,
                crown_y + r * 0.10,
                cr,
                Rgba::new(233, 246, 251, (230.0 * op) as u8),
            );
        }
        SwarmGoopCrown::Spark => {
            let arm = (r * 0.26).max(4.5 * scale);
            let col = Rgba::new(255, 236, 170, (250.0 * op) as u8);
            canvas.draw_line(crown_x - arm, crown_y, crown_x + arm, crown_y, 1.5 * scale, col);
            canvas.draw_line(crown_x, crown_y - arm, crown_x, crown_y + arm, 1.5 * scale, col);
            canvas.fill_circle(
                crown_x,
                crown_y,
                1.8 * scale,
                Rgba::new(255, 255, 255, (250.0 * op) as u8),
            );
        }
        SwarmGoopCrown::Node => {
            let cr = (r * 0.17).max(3.0 * scale);
            let col = Rgba::new(22, 185, 230, (245.0 * op) as u8);
            canvas.stroke_circle(crown_x - cr * 0.7, crown_y, cr, 1.3 * scale, col);
            canvas.stroke_circle(crown_x + cr * 0.7, crown_y, cr, 1.3 * scale, col);
        }
        SwarmGoopCrown::Cam => {
            let cr = (r * 0.20).max(3.2 * scale);
            canvas.fill_circle(crown_x, crown_y, cr * 1.35, Rgba::new(244, 63, 94, (110.0 * op) as u8));
            canvas.fill_circle(crown_x, crown_y, cr, Rgba::new(255, 92, 118, (250.0 * op) as u8));
        }
    }
}

fn draw_done_badge(
    canvas: &mut Canvas<'_>,
    node: &CompanionNode,
    succ_rgb: (u8, u8, u8),
    op: f32,
    badge: SwarmDoneBadge,
    scale: f32,
) {
    let r = node.r;
    let dot_x = node.cx + r * 0.78;
    let dot_y = node.cy - r * 0.78;
    let orb_r = (r * 0.26).max(5.5 * scale);
    match badge {
        SwarmDoneBadge::None => {}
        SwarmDoneBadge::CheckOrb => {
            canvas.fill_circle(
                dot_x,
                dot_y,
                orb_r * 1.24,
                Rgba::new(succ_rgb.0, succ_rgb.1, succ_rgb.2, (115.0 * op) as u8),
            );
            canvas.fill_circle(
                dot_x,
                dot_y,
                orb_r,
                Rgba::new(succ_rgb.0, succ_rgb.1, succ_rgb.2, (255.0 * op) as u8),
            );
            let ck_t = (orb_r * 0.28).max(1.4 * scale);
            let ck_col = Rgba::new(255, 255, 255, (250.0 * op) as u8);
            canvas.draw_line(
                dot_x - orb_r * 0.42,
                dot_y + orb_r * 0.04,
                dot_x - orb_r * 0.08,
                dot_y + orb_r * 0.38,
                ck_t,
                ck_col,
            );
            canvas.draw_line(
                dot_x - orb_r * 0.08,
                dot_y + orb_r * 0.38,
                dot_x + orb_r * 0.46,
                dot_y - orb_r * 0.32,
                ck_t,
                ck_col,
            );
        }
        SwarmDoneBadge::StarOrb => {
            canvas.fill_circle(dot_x, dot_y, orb_r * 1.24, Rgba::new(250, 204, 21, (115.0 * op) as u8));
            canvas.fill_circle(dot_x, dot_y, orb_r, Rgba::new(245, 158, 11, (255.0 * op) as u8));
            canvas.draw_four_point_star(
                dot_x,
                dot_y,
                orb_r * 0.68,
                1.3 * scale,
                Rgba::new(255, 255, 255, (252.0 * op) as u8),
            );
        }
        SwarmDoneBadge::HaloRing => {
            canvas.stroke_circle(
                node.cx,
                node.cy,
                r * 1.24,
                2.2 * scale,
                Rgba::new(succ_rgb.0, succ_rgb.1, succ_rgb.2, (225.0 * op) as u8),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;
    use base64::Engine as _;
    use dcc_cua_protocol::swarm_cursors::{
        SwarmCursorEffect, SwarmCursorEvent, SwarmCursorSpace, SwarmOverlaySettings,
        SwarmSkinSprites,
    };
    use crate::swarm_cursors::state::SwarmSceneState;

    fn make_solid_png_data_uri(r: u8, g: u8, b: u8) -> String {
        let mut out = Vec::new();
        {
            let mut encoder = png::Encoder::new(&mut out, 8, 8);
            encoder.set_color(png::ColorType::Rgba);
            encoder.set_depth(png::BitDepth::Eight);
            let mut writer = encoder.write_header().expect("header");
            let mut px = Vec::with_capacity(8 * 8 * 4);
            for _ in 0..64 {
                px.extend_from_slice(&[r, g, b, 255]);
            }
            writer.write_image_data(&px).expect("pixels");
        }
        format!(
            "data:image/png;base64,{}",
            base64::engine::general_purpose::STANDARD.encode(out)
        )
    }

    #[test]
    fn renders_orb_prism_and_custom_sprite_agents_cleanly() {
        let now = Instant::now();
        let mut pixels = vec![0u8; 200 * 200 * 4];

        // 1. Custom PNG sprite renders its exact crimson pixel color at center!
        let mut sprite_skin = SwarmSkinSpec::voxy_default();
        sprite_skin.id = "community.crimson-bot".to_owned();
        sprite_skin.body_shape = SwarmBodyShape::CustomSprite;
        sprite_skin.sprites = Some(SwarmSkinSprites {
            idle: Some(make_solid_png_data_uri(235, 42, 95)),
            ..SwarmSkinSprites::default()
        });
        let mut scene = SwarmSceneState::default();
        scene.apply_settings(SwarmOverlaySettings {
            skin: Some(sprite_skin),
            ..SwarmOverlaySettings::default()
        });
        let ev: SwarmCursorEvent = serde_json::from_str(
            r#"{"agent_id":"my-bot","x":100,"y":100,"space":"window_px","mood":"work","effect":"pulse"}"#,
        )
        .expect("event");
        scene.apply_event(ev.normalized().expect("norm"), [0, 0, 200, 200], now);
        let cursors: Vec<_> = scene.cursors.values().collect();
        {
            let mut canvas = Canvas::new(200, 200, &mut pixels);
            let layouts = draw_goop_scene(&mut canvas, &cursors, &scene.skin, &scene.sprite_cache, 1.0, 1.0, &mut |_| 48);
            assert_eq!(layouts.len(), 1);
        }
        // Center BGRA pixel should be crimson (B=95, G=42, R=235, A=255)
        let center_idx = (100 * 200 + 100) * 4;
        assert!(pixels[center_idx + 2] > 220, "expected custom sprite red channel at center, got {}", pixels[center_idx + 2]);
        assert!(pixels[center_idx + 3] > 240, "expected opaque alpha at center");

        // 2. OrbBot and DiamondPrism also render non-empty pixels without panicking
        for preset in [SwarmSkinSpec::orb_preset(), SwarmSkinSpec::prism_preset()] {
            pixels.fill(0);
            scene.apply_settings(SwarmOverlaySettings {
                skin: Some(preset),
                ..SwarmOverlaySettings::default()
            });
            let ev_happy: SwarmCursorEvent = serde_json::from_str(
                r#"{"agent_id":"my-bot","x":100,"y":100,"space":"window_px","mood":"happy","effect":"pulse"}"#,
            )
            .expect("happy event");
            scene.apply_event(ev_happy.normalized().expect("norm"), [0, 0, 200, 200], now);
            scene.step(0.12, now);
            let cursors: Vec<_> = scene.cursors.values().collect();
            let mut canvas = Canvas::new(200, 200, &mut pixels);
            let _ = draw_goop_scene(&mut canvas, &cursors, &scene.skin, &scene.sprite_cache, 1.0, 1.0, &mut |_| 48);
            let non_zero = pixels.as_chunks::<4>().0.iter().filter(|p| p[3] > 20).count();
            assert!(non_zero > 500, "expected rendered pixels for {}, got {non_zero}", scene.skin.id);
        }
        let _ = (SwarmCursorEffect::Pulse, SwarmCursorSpace::WindowPx);
    }

    #[test]
    fn codex_pet_atlas_dynamically_maps_all_nine_v1_states() {
        use dcc_cua_protocol::swarm_cursors::{SwarmAtlasFormat, SwarmSignalSlot};

        let atlas = SwarmSpriteAtlas {
            image: "spritesheet.webp".to_owned(),
            format: SwarmAtlasFormat::CodexV1,
            cols: 8,
            rows: 9,
            fps: 9.0,
            scale: 0.98,
            accent_ring: false,
            states: Default::default(),
        };
        let now = Instant::now();
        let mut scene = SwarmSceneState::default();
        let ev: SwarmCursorEvent = serde_json::from_str(
            r#"{"agent_id":"boba","x":100,"y":100,"space":"window_px","mood":"idle"}"#,
        )
        .unwrap();
        scene.apply_event(ev.normalized().unwrap(), [0, 0, 800, 600], now);
        let c = scene.cursors.get_mut("boba").unwrap();

        // Fresh arrival (<0.8s idle) automatically maps to Row 3 (wave)
        c.elapsed_secs = 0.2;
        assert_eq!(select_atlas_cell(c, &atlas).0, 3);

        // Steady idle -> Row 0
        c.elapsed_secs = 2.0;
        assert_eq!(select_atlas_cell(c, &atlas).0, 0);

        // Moving right -> Row 1; moving left -> Row 2
        c.vx = 180.0;
        c.vy = 10.0;
        assert_eq!(select_atlas_cell(c, &atlas).0, 1);
        c.vx = -180.0;
        assert_eq!(select_atlas_cell(c, &atlas).0, 2);
        c.vx = 0.0;
        c.vy = 0.0;

        // Happy -> Row 4
        c.mood = SwarmGoopMood::Happy;
        assert_eq!(select_atlas_cell(c, &atlas).0, 4);

        // Warn -> Row 5
        c.mood = SwarmGoopMood::Warn;
        assert_eq!(select_atlas_cell(c, &atlas).0, 5);

        // Wait signal -> Row 6
        c.mood = SwarmGoopMood::Idle;
        c.signal = Some(SwarmSignalSlot {
            impression: SwarmCursorImpression::Wait,
            ..SwarmSignalSlot::default()
        });
        assert_eq!(select_atlas_cell(c, &atlas).0, 6);

        // Work / Sculpt -> Row 7
        c.signal = Some(SwarmSignalSlot {
            impression: SwarmCursorImpression::Sculpt,
            ..SwarmSignalSlot::default()
        });
        assert_eq!(select_atlas_cell(c, &atlas).0, 7);

        // Review / Look -> Row 8
        c.signal = None;
        c.mood = SwarmGoopMood::Look;
        assert_eq!(select_atlas_cell(c, &atlas).0, 8);
    }

    #[test]
    fn smin_smoothly_blends_below_minimum_when_within_k() {
        let exact = smin(2.0, 3.0, 0.0);
        assert!((exact - 2.0).abs() < 1e-6);
        let smooth = smin(2.0, 3.0, 4.0);
        assert!(smooth < 2.0, "smooth minimum should undercut min(a, b) inside radius k");
        let (blended, w) = smin_blend(2.0, 2.0, 4.0);
        assert!((blended - 1.0).abs() < 1e-5);
        assert!((w - 0.5).abs() < 1e-5);
    }

    #[test]
    fn voxy_subd_cube_sdf_rounds_corners_smoothly_by_subd_ratio() {
        let hard = sd_round_box(19.0, 19.0, 0.0, 0.0, 20.0, 20.0, 20.0 * 0.14);
        let soft = sd_round_box(19.0, 19.0, 0.0, 0.0, 20.0, 20.0, 20.0 * 0.74);
        // A point near the corner (19, 19) is inside SubD-0 sharp cube (<0) and outside SubD-3 smooth puff (>0)!
        assert!(hard < 0.0, "SubD-0 sharp corner should enclose (19,19), got {hard}");
        assert!(soft > 0.0, "SubD-3 rounded corner should carve (19,19), got {soft}");
    }

    #[test]
    fn hexie_protocol_sdf_is_symmetric_and_negative_at_origin() {
        let center = sd_rounded_hexagon(0.0, 0.0, 20.0, 4.0);
        assert!(center < -15.0);
        let left = sd_rounded_hexagon(-12.0, 5.0, 20.0, 4.0);
        let right = sd_rounded_hexagon(12.0, 5.0, 20.0, 4.0);
        assert!((left - right).abs() < 1e-5);
    }
}
