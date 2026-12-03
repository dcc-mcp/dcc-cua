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
    SwarmGoopMood, SwarmIdleAnimation, SwarmParticleKind, SwarmSkinSpec, SwarmSpriteAtlas,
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
    let h = ((hx * (hx - 2.0 * px) - hy * (hy - 2.0 * py)) / (hx * hx + hy * hy).max(1e-5))
        .clamp(-1.0, 1.0);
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
        let dyn_deform = c.dynamics.compute_deform(
            c.elapsed_secs,
            c.signal.as_ref().map(|s| s.impression),
            c.lifecycle,
            c.lifecycle_age,
            [
                super::state::ENTER_DURATION_SECS,
                super::state::EXIT_DURATION_SECS,
            ],
            &skin.dynamics,
        );
        let mut cx = c.x as f32 + dyn_deform.offset_x * scale;
        let mut cy = c.y as f32 + (c.lifecycle_y_offset + dyn_deform.offset_y) * scale;

        // Only opt-in legacy GoopCat uses the window-edge ceiling tab; all open skins
        // use declarative free-hover / figure-8 / bouncy / gentle idle & celebration motion!
        let allow_ceiling_tab = skin.body_shape == SwarmBodyShape::GoopCat;
        let effective_latch = if allow_ceiling_tab {
            c.latch_anchor
        } else {
            None
        };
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
                        cy -= pop * base_r * 0.28
                            + (c.anim_phase * 1.05).sin() * base_r * 0.08 * hover_amp;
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

        // Velocity squash-and-stretch along travel axis combined with 2nd-order soft-body dynamics
        let max_s = skin.geometry.stretch_max;
        let (dir_x, dir_y, stretch, squash) = if spd > 22.0 && !is_latched && max_s > 0.001 {
            let amount = ((spd - 22.0) / 920.0).clamp(0.0, max_s);
            (
                vx / spd,
                vy / spd,
                ((1.0 + amount) * dyn_deform.scale_y).clamp(0.42, 1.85),
                ((1.0 / (1.0 + amount * 0.58)) * dyn_deform.scale_x).clamp(0.42, 1.85),
            )
        } else {
            let sy = (hop_stretch * dyn_deform.scale_y).clamp(0.42, 1.85);
            let sx = (hop_squash * dyn_deform.scale_x).clamp(0.42, 1.85);
            (0.0, 1.0, sy, sx)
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

    /// Evaluate body SDF + per-pixel sculpted 3-point studio shading & recessed dark glass visor.
    #[inline]
    fn eval_body(&self, px: f32, py: f32) -> (f32, [f32; 3]) {
        let (lx, ly) = self.to_local(px, py);
        let r = self.r;
        let inv_r = 1.0 / r.max(1.0);
        // Normalized studio 3-point lighting terms (top-left key light, bottom-right core shadow)
        let nx = lx * inv_r;
        let ny = ly * inv_r;
        let dome_light = (1.0 - (nx + 0.34).hypot(ny + 0.42) * 0.68).clamp(0.0, 1.0);
        let core_shadow = ((nx * 0.42 + ny * 0.78 + 0.22) * 0.72).clamp(0.0, 1.0);
        let top_highlight = mix_rgb(self.rgb, [248.0, 252.0, 255.0], 0.44);
        let deep_shadow = mix_rgb(
            [self.rgb[0] * 0.46, self.rgb[1] * 0.50, self.rgb[2] * 0.64],
            self.side_rgb,
            0.35,
        );
        let base_3pt = mix_rgb(
            mix_rgb(self.rgb, deep_shadow, core_shadow * 0.52),
            top_highlight,
            dome_light * 0.34,
        );

        // Recessed obsidian glass faceplate helper (clamped strictly inside outer body bevel!)
        let eval_visor = |vx: f32,
                          vy: f32,
                          vhx: f32,
                          vhy: f32,
                          vcr: f32,
                          body_d: f32,
                          body_col: [f32; 3]|
         -> [f32; 3] {
            let d_visor = sd_round_box(lx, ly, vx, vy, vhx, vhy, vcr);
            // Crisp 1.3px recessed bevel lip around the glass visor, never poking past the outer silhouette
            if d_visor < 1.35 && body_d < -2.2 {
                let glass_w = (0.55 - d_visor).clamp(0.0, 1.0);
                // Deep skin-tinted obsidian glass with subtle diagonal studio reflection
                let sheen_band = (1.0
                    - ((lx - vx) * 0.65 + (ly - vy) * 0.85 + vhy * 0.52).abs() / (vhy * 0.46))
                    .clamp(0.0, 1.0);
                let obsidian = mix_rgb([9.0, 15.0, 28.0], self.navy_rgb, 0.30);
                let glass_top = mix_rgb(obsidian, [36.0, 52.0, 78.0], sheen_band * 0.48);
                let glass_col = mix_rgb(glass_top, self.rgb, 0.06);
                // Thin bottom-edge catchlight & dark top recess shadow on the bezel rim
                let rim_col = if ly > vy {
                    mix_rgb(body_col, [240.0, 248.0, 255.0], 0.38)
                } else {
                    mix_rgb(body_col, [6.0, 10.0, 20.0], 0.48)
                };
                let rim_w = (1.35 - d_visor.max(0.0)).clamp(0.0, 1.0);
                let with_rim = mix_rgb(body_col, rim_col, rim_w * 0.72);
                mix_rgb(with_rim, glass_col, glass_w)
            } else {
                body_col
            }
        };

        let (mut d, col) = match self.body_shape {
            SwarmBodyShape::VoxySubd
            | SwarmBodyShape::ClassicPointer
            | SwarmBodyShape::CustomSprite
            | SwarmBodyShape::SpriteAtlas => {
                // Sculpted Studio SubD Cube: smooth beveled cushion + turning 2.5D side + recessed dark glass visor
                let hx = r * 1.04;
                let hy = r * 0.96;
                let corner_r = (r * self.subd_ratio.clamp(0.22, 0.76)).min(hy * 0.88);
                let d_box = sd_round_box(lx, ly, 0.0, 0.0, hx, hy, corner_r);

                let mut shade = base_3pt;
                let mut front_shift = 0.0f32;
                if self.bevel_depth > 0.01 {
                    front_shift = r
                        * (self.bevel_depth * 0.62 + self.look_dx * 0.22 * self.gaze_strength)
                            .clamp(-0.24, 0.28);
                    let d_front = sd_round_box(
                        lx,
                        ly,
                        front_shift,
                        self.look_dy * r * 0.05 * self.gaze_strength,
                        (hx - front_shift.abs() * 0.56).max(r * 0.62),
                        hy * 0.98,
                        corner_r * 0.94,
                    );
                    let side_w = (d_front / 1.5).clamp(0.0, 1.0);
                    shade = mix_rgb(base_3pt, deep_shadow, side_w * 0.68);
                }
                // Crisp top-left bevel specular rim highlight inside the outer edge
                if d_box > -4.2 && d_box < -1.1 && (nx * 0.55 + ny * 0.85) < -0.15 {
                    let spec_w = (1.0 - (d_box + 2.5).abs() / 1.6).clamp(0.0, 1.0);
                    shade = mix_rgb(shade, [252.0, 254.0, 255.0], spec_w * 0.42);
                }
                // Recessed dark glass visor centered on front face
                let vx = front_shift * 0.75 + self.look_dx * r * 0.10 * self.gaze_strength;
                let vy = r * 0.03 + self.look_dy * r * 0.09 * self.gaze_strength;
                let shade = eval_visor(vx, vy, r * 0.66, r * 0.45, r * 0.24, d_box, shade);
                (d_box, shade)
            }
            SwarmBodyShape::OrbBot => {
                // Sculpted studio ceramic sphere + sleek recessed dark visor
                let d_orb = lx.hypot(ly) - r * 0.98;
                let mut shade = base_3pt;
                if d_orb > -4.2 && d_orb < -1.1 && (nx * 0.5 + ny * 0.85) < -0.2 {
                    let spec_w = (1.0 - (d_orb + 2.4).abs() / 1.6).clamp(0.0, 1.0);
                    shade = mix_rgb(shade, [252.0, 254.0, 255.0], spec_w * 0.48);
                }
                let vx = self.look_dx * r * 0.14 * self.gaze_strength;
                let vy = r * 0.02 + self.look_dy * r * 0.12 * self.gaze_strength;
                let shade = eval_visor(vx, vy, r * 0.64, r * 0.40, r * 0.30, d_orb, shade);
                (d_orb, shade)
            }
            SwarmBodyShape::DiamondPrism => {
                // Faceted isometric crystal with crisp split-plane studio shading & flush inner visor
                let cr = r * (0.12 + 0.08 * self.subd_ratio);
                let d_dia = sd_rounded_diamond(lx, ly, r * 0.94, r * 0.98, cr);
                let split_x = self.look_dx * r * 0.16 * self.gaze_strength;
                let left_w = ((split_x - lx) / (r * 0.18 + 1.0)).clamp(0.0, 1.0);
                let top_w = ((-ly) / (r * 0.60 + 1.0)).clamp(0.0, 1.0);
                let faceted = mix_rgb(base_3pt, deep_shadow, left_w * 0.58);
                let mut shade = mix_rgb(faceted, top_highlight, top_w * 0.34);
                let vx = self.look_dx * r * 0.08 * self.gaze_strength;
                let vy = self.look_dy * r * 0.07 * self.gaze_strength;
                shade = eval_visor(vx, vy, r * 0.44, r * 0.30, r * 0.16, d_dia, shade);
                (d_dia, shade)
            }
            SwarmBodyShape::HexieProtocol => {
                // Sculpted MCP Protocol Hexagon + recessed visor
                let cr = r * (0.20 + 0.14 * self.subd_ratio);
                let d_hex = sd_rounded_hexagon(lx, ly, r * 0.86, cr);
                let rim_w = ((-ly - r * 0.48) / (r * 0.28)).clamp(0.0, 1.0);
                let mut shade = mix_rgb(base_3pt, top_highlight, rim_w * 0.45);
                let vx = self.look_dx * r * 0.12 * self.gaze_strength;
                let vy = self.look_dy * r * 0.10 * self.gaze_strength;
                shade = eval_visor(vx, vy, r * 0.54, r * 0.38, r * 0.21, d_hex, shade);
                (d_hex, shade)
            }
            SwarmBodyShape::NodyBezier => {
                // Sculpted Bezier pointer-drop + deep recessed glass visor
                let top_orb = lx.hypot(ly + r * 0.08) - r * 0.92;
                let tip = sd_capsule(lx, ly, 0.0, r * 0.18, 0.0, r * 0.92, r * 0.34);
                let d_drop = smin(top_orb, tip, r * 0.38);
                let vx = self.look_dx * r * 0.12 * self.gaze_strength;
                let vy = -r * 0.04 + self.look_dy * r * 0.10 * self.gaze_strength;
                let shade = eval_visor(vx, vy, r * 0.58, r * 0.42, r * 0.30, d_drop, base_3pt);
                (d_drop, shade)
            }
            SwarmBodyShape::GoopCat => {
                let ex = lx / (r * 1.06);
                let ey = (ly - r * 0.04) / (r * 0.96);
                let d_body = (ex.hypot(ey) - 1.0) * r * 0.96;
                let ear_l =
                    sd_capsule(lx, ly, -0.44 * r, -0.52 * r, -0.54 * r, -0.96 * r, 0.22 * r);
                let ear_r = sd_capsule(lx, ly, 0.44 * r, -0.52 * r, 0.54 * r, -0.96 * r, 0.22 * r);
                (smin(d_body, ear_l.min(ear_r), 0.26 * r), base_3pt)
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
    measure_text: &mut dyn FnMut(bool, &str) -> i32,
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

    // 1. Subtle landmark tethers, declarative click bursts, and background signal/action/DCC/custom VFX
    for (c, node) in cursors.iter().zip(nodes.iter()) {
        let (r, g, b) = c.rgb;
        let cx = c.x as f32;
        let cy = c.y as f32;
        let op = c.opacity;
        let is_drag = c.signal.as_ref().is_some_and(|s| {
            matches!(
                s.impression,
                SwarmCursorImpression::Drag | SwarmCursorImpression::Grab
            )
        });
        if !is_drag && let Some([ox, oy]) = c.rubber_band_from {
            canvas.draw_dashed_line(
                ox,
                oy,
                cx,
                cy,
                1.5 * scale,
                4.5 * scale,
                5.0 * scale,
                Rgba::new(r, g, b, (120.0 * op) as u8),
            );
            canvas.fill_circle(ox, oy, 3.2 * scale, Rgba::new(r, g, b, (195.0 * op) as u8));
        }
        for pulse in &c.pulses {
            draw_click_burst(
                canvas,
                pulse.x,
                pulse.y,
                pulse.age_secs,
                c.goop_radius,
                c.rgb,
                op,
                skin,
                scale,
            );
        }
        // Background action, DCC-ecosystem, expressive & skin-declared custom VFX
        let vfx_s = scale * skin.dynamics.vfx_scale;
        draw_action_background_fx(canvas, c, node, vfx_s);
        draw_dcc_background_fx(canvas, c, node, vfx_s);
        draw_expressive_background_fx(canvas, c, node, skin, vfx_s);
        draw_custom_fx_layers(canvas, c, node, skin, scale, SwarmElementLayer::Background);
        draw_signal_background_effects(canvas, c, node, skin, scale);
        // Grounded 3D studio contact shadow under parametric companion (gives crisp depth on any UI!)
        if !node.use_custom_sprite && op > 0.05 && c.dynamics.melt_amount < 0.05 {
            let shadow_y = node.cy + node.r * 1.12;
            let sw = node.r * 1.56;
            let sh = (node.r * 0.34).max(4.0 * scale);
            canvas.fill_round_rect(
                node.cx - sw * 0.5,
                shadow_y - sh * 0.5,
                sw,
                sh,
                sh * 0.5,
                Rgba::new(4, 8, 18, (64.0 * op) as u8),
            );
            canvas.fill_round_rect(
                node.cx - sw * 0.34,
                shadow_y - sh * 0.34,
                sw * 0.68,
                sh * 0.68,
                sh * 0.34,
                Rgba::new(4, 8, 18, (54.0 * op) as u8),
            );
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
                        op_total += (node.opacity - op_total) * w_new;
                    }
                }

                // Sculpted studio fill + crisp 1.45px obsidian outer keyline for sharp readability on any viewport
                if d_total < 0.75 {
                    let cov = (0.5 - d_total).clamp(0.0, 1.0);
                    if cov > 0.0 {
                        let rim_w = ((d_total + 1.45) / 1.15).clamp(0.0, 1.0);
                        let final_rgb = mix_rgb(col_total, [8.0, 13.0, 26.0], rim_w * 0.88);
                        let col = Rgba::new(
                            final_rgb[0].clamp(0.0, 255.0) as u8,
                            final_rgb[1].clamp(0.0, 255.0) as u8,
                            final_rgb[2].clamp(0.0, 255.0) as u8,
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
        let vfx_s = scale * skin.dynamics.vfx_scale;
        draw_action_foreground_fx(canvas, c, node, vfx_s);
        draw_dcc_foreground_fx(canvas, c, node, vfx_s);
        draw_expressive_foreground_fx(canvas, c, node, skin, vfx_s);
        draw_custom_fx_layers(canvas, c, node, skin, scale, SwarmElementLayer::Foreground);

        if node.is_latched || !show_pills {
            continue;
        }
        let signal_tag = format_signal_suffix(c, skin);
        let verb_covers_sig = |v: &str, sig: &str| -> bool {
            let vl = v.to_ascii_lowercase();
            let sl = sig.to_ascii_lowercase();
            let root = sl.trim_end_matches('e');
            vl == sl || (root.len() >= 3 && vl.starts_with(root))
        };
        let label = match (&c.verb, signal_tag.as_deref(), c.target_progress) {
            (Some(v), Some(sig), Some(_)) => {
                let pct = (c.display_progress * 100.0).round() as i32;
                if verb_covers_sig(v, sig) {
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
                if verb_covers_sig(v, sig) {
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
        let tw = measure_text(false, &label);
        let dot_lead = (12.0 * fscale).round() as i32;
        let chip_w = (tw + pad_x * 2 + dot_lead).max((68.0 * fscale) as i32);
        let chip_x = (node.cx as i32 - chip_w / 2).clamp(10, (canvas.width - chip_w - 10).max(10));
        let chip_y = (node.cy as i32 + (node.r * 1.24) as i32 + (9.0 * fscale) as i32)
            .clamp(48, (canvas.height - chip_h - 10).max(48));
        chip_items.push((idx, label, chip_w));
        chip_rects.push([chip_x, chip_y, chip_w, chip_h]);
    }

    resolve_pill_repulsion(
        &mut chip_rects,
        canvas.width,
        canvas.height,
        (6.0 * fscale) as i32,
        0,
    );

    let pill_bg = skin.pill_bg_rgb();
    let dot_lead = (12.0 * fscale).round() as i32;
    let mut layouts = Vec::with_capacity(chip_items.len());
    for ((idx, label, chip_w), [chip_x, chip_y, _, _]) in chip_items.into_iter().zip(chip_rects) {
        let c = cursors[idx];
        let (cr, cg, cb) = c.rgb;
        let op = c.opacity;
        // Subtle frosted-glass drop shadow + dark studio pill + crisp Agent status dot
        canvas.fill_round_rect(
            chip_x as f32,
            chip_y as f32 + 1.5 * fscale,
            chip_w as f32,
            chip_h as f32,
            (chip_h as f32) * 0.5,
            Rgba::new(4, 8, 18, (110.0 * op) as u8),
        );
        canvas.fill_round_rect(
            chip_x as f32,
            chip_y as f32,
            chip_w as f32,
            chip_h as f32,
            (chip_h as f32) * 0.5,
            Rgba::new(pill_bg.0, pill_bg.1, pill_bg.2, (236.0 * op) as u8),
        );
        canvas.stroke_round_rect(
            chip_x as f32,
            chip_y as f32,
            chip_w as f32,
            chip_h as f32,
            (chip_h as f32) * 0.5,
            1.1 * fscale,
            Rgba::new(cr, cg, cb, (150.0 * op) as u8),
        );
        // Clean colored Agent status dot on left of nameplate
        let dot_cx = chip_x as f32 + pad_x as f32 + 3.0 * fscale;
        let dot_cy = chip_y as f32 + chip_h as f32 * 0.5;
        canvas.fill_circle(
            dot_cx,
            dot_cy,
            3.2 * fscale,
            Rgba::new(cr, cg, cb, (245.0 * op) as u8),
        );
        if c.target_progress.is_some() {
            let bar_x = chip_x as f32 + 11.0 * fscale;
            let bar_w = (chip_w as f32 - 22.0 * fscale).max(8.0);
            let bar_y = (chip_y + chip_h) as f32 - 3.0 * fscale;
            canvas.fill_round_rect(
                bar_x,
                bar_y,
                bar_w,
                2.0 * fscale,
                1.0 * fscale,
                Rgba::new(255, 255, 255, (32.0 * op) as u8),
            );
            canvas.fill_round_rect(
                bar_x,
                bar_y,
                bar_w * c.display_progress.clamp(0.0, 1.0),
                2.0 * fscale,
                1.0 * fscale,
                Rgba::new(cr, cg, cb, (235.0 * op) as u8),
            );
        }

        let mut detail_text = None;
        let mut detail_rect = None;
        if let Some(thought) = c.detail.as_deref()
            && !thought.is_empty()
            && c.detail_opacity > 0.04
        {
            let dop = op * c.detail_opacity;
            let node = &nodes[idx];
            // Measure with FONT_DETAIL so thought bubble hugs text tightly with zero dead space!
            let dtw = measure_text(true, thought);
            let d_pad = (9.0 * fscale).round() as i32;
            let bubble_w = (dtw + d_pad * 2).max((48.0 * fscale) as i32);
            let bubble_h = (21.0 * fscale).round() as i32;
            let above_y = (node.cy - node.r * 1.66) as i32 - bubble_h - (10.0 * fscale) as i32;
            let (bx, by, tail_side) = if above_y >= 12 {
                let x = (node.cx as i32 - bubble_w / 2)
                    .clamp(12, (canvas.width - bubble_w - 12).max(12));
                (x, above_y, 0i32)
            } else {
                let prefer_right =
                    (node.cx as i32 + (node.r * 1.55) as i32 + bubble_w + 16) < canvas.width;
                let x = if prefer_right {
                    (node.cx as i32 + (node.r * 1.50) as i32 + (10.0 * fscale) as i32)
                        .clamp(12, (canvas.width - bubble_w - 12).max(12))
                } else {
                    (node.cx as i32 - (node.r * 1.50) as i32 - bubble_w - (10.0 * fscale) as i32)
                        .clamp(12, (canvas.width - bubble_w - 12).max(12))
                };
                let y = (node.cy as i32 - bubble_h / 2)
                    .clamp(12, (canvas.height - bubble_h - 12).max(12));
                (x, y, if prefer_right { 1 } else { -1 })
            };
            // Single sleek minimal pointer dot connecting companion to thought bubble
            let (dx, dy) = match tail_side {
                0 => (node.cx, by as f32 + bubble_h as f32 + 4.0 * fscale),
                1 => (bx as f32 - 5.0 * fscale, by as f32 + bubble_h as f32 * 0.5),
                _ => (
                    bx as f32 + bubble_w as f32 + 5.0 * fscale,
                    by as f32 + bubble_h as f32 * 0.5,
                ),
            };
            canvas.fill_circle(
                dx,
                dy,
                2.2 * fscale,
                Rgba::new(cr, cg, cb, (195.0 * dop) as u8),
            );
            canvas.fill_round_rect(
                bx as f32,
                by as f32 + 1.0 * fscale,
                bubble_w as f32,
                bubble_h as f32,
                (bubble_h as f32) * 0.45,
                Rgba::new(4, 8, 18, (95.0 * dop) as u8),
            );
            canvas.fill_round_rect(
                bx as f32,
                by as f32,
                bubble_w as f32,
                bubble_h as f32,
                (bubble_h as f32) * 0.45,
                Rgba::new(pill_bg.0, pill_bg.1, pill_bg.2, (236.0 * dop) as u8),
            );
            canvas.stroke_round_rect(
                bx as f32,
                by as f32,
                bubble_w as f32,
                bubble_h as f32,
                (bubble_h as f32) * 0.45,
                1.0 * fscale,
                Rgba::new(cr, cg, cb, (140.0 * dop) as u8),
            );
            detail_text = Some(thought.to_owned());
            detail_rect = Some([
                bx + d_pad,
                by + (2.0 * fscale) as i32,
                bx + bubble_w - d_pad + 4,
                by + bubble_h - (2.0 * fscale) as i32,
            ]);
        }

        layouts.push(CursorTextLayout {
            title_text: label,
            title_rect: [
                chip_x + pad_x + dot_lead,
                chip_y + (2.0 * fscale) as i32,
                chip_x + chip_w - pad_x + 4,
                chip_y + chip_h - (2.0 * fscale) as i32,
            ],
            detail_text,
            detail_rect,
            opacity: op,
            detail_opacity: c.detail_opacity,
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
        let state_key = if facing_right {
            "move_right"
        } else {
            "move_left"
        };
        let (row, frames) = atlas.row_for_state(state_key);
        let col = ((c.elapsed_secs * atlas.fps).floor() as u32 % u32::from(frames.max(1))) as u8;
        return (row, col, false);
    }

    let imp = c.signal.as_ref().map(|s| s.impression);
    let verb_lower = c.verb.as_deref().unwrap_or("").to_ascii_lowercase();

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
    } else if c.mood == SwarmGoopMood::Look
        || imp == Some(SwarmCursorImpression::Extract)
        || verb_is_review
    {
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
            let dirs = [
                (-0.82f32, -0.78f32),
                (0.82, -0.72),
                (-0.74, 0.80),
                (0.78, 0.74),
            ];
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

/// Draw restrained companion accents (subtle high-speed slipstream, cohesive
/// celebration burst, and Hexie/Nody signature geometry — zero idle/work confetti!).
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
    let vel_lag_x = (-(c.vx as f32) * 0.015).clamp(-r * 0.32, r * 0.32);
    let vel_lag_y = (-(c.vy as f32) * 0.015).clamp(-r * 0.32, r * 0.32);
    let acc = skin.accent_rgb();
    let ice = skin.eye_rgb();

    // 0. Subtle 2-mote slipstream wake only during genuinely fast travel (zero clutter when stationary)
    let vx = c.vx as f32;
    let vy = c.vy as f32;
    let spd = vx.hypot(vy);
    if spd > 110.0 {
        let nx = -vx / spd;
        let ny = -vy / spd;
        let wake_strength = ((spd - 110.0) / 220.0).clamp(0.25, 0.85);
        for i in 0..2usize {
            let fi = (i + 1) as f32;
            let dist = r * (1.15 + fi * 0.48);
            let wx = node.cx + nx * dist;
            let wy = node.cy + ny * dist;
            let fade = (1.0 - fi * 0.35).max(0.20) * wake_strength * op;
            let sz = (r * (0.15 - fi * 0.03)).max(2.2 * scale);
            canvas.fill_circle(
                wx,
                wy,
                sz,
                Rgba::new(c.rgb.0, c.rgb.1, c.rgb.2, (165.0 * fade) as u8),
            );
        }
    }

    // 1. Clean, cohesive celebration effect on Happy/Done (honors custom celebrate_count & celebrate_colors!)
    if c.mood == SwarmGoopMood::Happy {
        let succ = skin.success_rgb();
        let count = usize::from(skin.effects.celebrate_count.min(12));
        let palette = skin.celebrate_palette_rgb(c.rgb);
        let use_custom_palette = !skin.effects.celebrate_colors.is_empty();
        match skin.motion.celebrate_animation {
            SwarmCelebrateAnimation::None => {}
            SwarmCelebrateAnimation::ConfettiHop | SwarmCelebrateAnimation::RingBurst => {
                let ring_t = (c.celebrate_age * 1.05) % 1.0;
                canvas.stroke_circle(
                    node.cx,
                    node.cy,
                    r * (1.12 + ring_t * 0.82),
                    1.8 * scale,
                    Rgba::new(succ.0, succ.1, succ.2, ((1.0 - ring_t) * 180.0 * op) as u8),
                );
                for i in 0..count {
                    let ang = phase * 0.55
                        + (i as f32 / count.max(1) as f32) * std::f32::consts::TAU
                        + 0.4;
                    let orbit_r = r * 1.48;
                    let ox = node.cx + ang.cos() * orbit_r;
                    let oy = node.cy + ang.sin() * orbit_r * 0.78 - r * 0.14;
                    let sr = (r * 0.16).max(3.0 * scale);
                    let (pr, pg, pb) = if use_custom_palette {
                        palette[i % palette.len()]
                    } else if i % 2 == 0 {
                        succ
                    } else {
                        ice
                    };
                    canvas.draw_four_point_star(
                        ox,
                        oy,
                        sr,
                        1.3 * scale,
                        Rgba::new(pr, pg, pb, (228.0 * op) as u8),
                    );
                }
            }
            SwarmCelebrateAnimation::HaloSpin => {
                let halo_r = r * 1.38;
                canvas.stroke_circle(
                    node.cx,
                    node.cy,
                    halo_r,
                    1.6 * scale,
                    Rgba::new(succ.0, succ.1, succ.2, (150.0 * op) as u8),
                );
            }
            SwarmCelebrateAnimation::SparkleRise => {
                for i in 0..count {
                    let u = ((c.celebrate_age * 0.85) + (i as f32 / count.max(1) as f32)) % 1.0;
                    let spread = (i as f32 - (count as f32 - 1.0) * 0.5) * 0.36;
                    let sx = node.cx + spread * r * 1.45;
                    let sy = node.cy + r * 0.2 - u * r * 2.1;
                    let fade = (1.0 - u).clamp(0.0, 1.0);
                    let sr = (r * 0.18).max(3.0 * scale);
                    let (pr, pg, pb) = if use_custom_palette {
                        palette[i % palette.len()]
                    } else {
                        succ
                    };
                    canvas.draw_four_point_star(
                        sx,
                        sy,
                        sr,
                        1.3 * scale,
                        Rgba::new(pr, pg, pb, (235.0 * fade * op) as u8),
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
        SwarmParticleKind::Voxels | SwarmParticleKind::None => {
            // Precision top-left chassis glint only (replaces noisy 4-cube shoulder scatter!)
        }
        SwarmParticleKind::VertexNode => {
            let bob = phase.sin() * r * 0.06;
            let nx = node.cx + r * 0.92 + vel_lag_x;
            let ny = node.cy - r * 1.04 + bob + vel_lag_y;
            canvas.draw_dashed_line(
                node.cx + r * 0.48,
                node.cy - r * 0.68,
                nx,
                ny,
                1.3 * scale,
                3.0 * scale,
                3.0 * scale,
                Rgba::new(acc.0, acc.1, acc.2, (195.0 * op) as u8),
            );
            canvas.fill_circle(
                nx,
                ny,
                (r * 0.18).max(3.4 * scale),
                Rgba::new(c.rgb.0, c.rgb.1, c.rgb.2, (245.0 * op) as u8),
            );
            canvas.fill_circle(
                nx,
                ny,
                (r * 0.08).max(1.5 * scale),
                Rgba::new(ice.0, ice.1, ice.2, (245.0 * op) as u8),
            );
        }
        SwarmParticleKind::BezierHandles => {
            let sway = phase.sin() * r * 0.05;
            let lx = node.cx - r * 0.98 + vel_lag_x;
            let ly = node.cy - r * 0.84 + sway + vel_lag_y;
            let rx = node.cx + r * 0.98 + vel_lag_x;
            let ry = node.cy - r * 0.84 - sway + vel_lag_y;
            let mid_x = node.cx + vel_lag_x * 0.5;
            let mid_y = node.cy - r * 1.24 + vel_lag_y * 0.5;
            let arc_col = Rgba::new(c.rgb.0, c.rgb.1, c.rgb.2, (215.0 * op) as u8);
            canvas.draw_line(lx, ly, mid_x, mid_y, 1.4 * scale, arc_col);
            canvas.draw_line(mid_x, mid_y, rx, ry, 1.4 * scale, arc_col);
            let hr = (r * 0.14).max(2.8 * scale);
            let navy = skin.navy_rgb();
            for (hx, hy) in [(lx, ly), (rx, ry)] {
                canvas.fill_circle(
                    hx,
                    hy,
                    hr,
                    Rgba::new(navy.0, navy.1, navy.2, (240.0 * op) as u8),
                );
                canvas.stroke_circle(
                    hx,
                    hy,
                    hr,
                    1.3 * scale,
                    Rgba::new(ice.0, ice.1, ice.2, (245.0 * op) as u8),
                );
            }
        }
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
    let mod_lower = sig.modifier.as_deref().unwrap_or("").to_ascii_lowercase();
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
        let warm = skin.warn_rgb();
        let lcol = Rgba::new(warm.0, warm.1, warm.2, (195.0 * op) as u8);
        for ang in [-0.45f32, 0.0, 0.45] {
            let x0 = node.cx + r * 1.18 * ang.cos();
            let y0 = node.cy + r * 1.18 * ang.sin();
            let x1 = node.cx + r * 1.72 * ang.cos();
            let y1 = node.cy + r * 1.72 * ang.sin();
            canvas.draw_line(x0, y0, x1, y1, 2.0 * scale, lcol);
        }
    }
}

/// Draw crisp foreground modeling-modifier signal indicators (SubD cage brackets,
/// Bevel chamfers, Boolean cut, Extrude arrow, Warn frame). Dedicated DCC/Action
/// states (`Rig`, `Render`, `Sim`, `Uv`, `Shader`, `Keyframe`, `Type`, `Wait`) are
/// rendered exclusively by `dcc_fx.rs` and `action_fx.rs` so layers never pile up!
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
    let mod_lower = sig.modifier.as_deref().unwrap_or("").to_ascii_lowercase();

    // Wireframe / SubD-0 cage corner ticks framing Voxy's cube
    if sig.wireframe == Some(true) || sig.subd_level == Some(0) {
        let bx = r * 1.20;
        let by = r * 1.14;
        let tick = (r * 0.28).max(5.0 * scale);
        let col = Rgba::new(ice.0, ice.1, ice.2, (220.0 * op) as u8);
        let th = 1.6 * scale;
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
        let col = Rgba::new(ice.0, ice.1, ice.2, (240.0 * op) as u8);
        canvas.draw_line(
            node.cx + r * 0.60,
            node.cy - r * 1.12,
            node.cx + r * 1.14,
            node.cy - r * 0.58,
            2.2 * scale,
            col,
        );
    }

    if sig.impression == SwarmCursorImpression::Extrude || mod_lower.contains("extrude") {
        let ax0 = node.cx + r * 1.18;
        let ax1 = node.cx + r * 1.72;
        let col = Rgba::new(ice.0, ice.1, ice.2, (240.0 * op) as u8);
        canvas.draw_line(ax0, node.cy, ax1, node.cy, 2.2 * scale, col);
        canvas.draw_line(
            ax1,
            node.cy,
            ax1 - r * 0.24,
            node.cy - r * 0.20,
            2.2 * scale,
            col,
        );
        canvas.draw_line(
            ax1,
            node.cy,
            ax1 - r * 0.24,
            node.cy + r * 0.20,
            2.2 * scale,
            col,
        );
    }

    if sig.impression == SwarmCursorImpression::Boolean || mod_lower.contains("bool") {
        let s = r * 0.62;
        canvas.stroke_round_rect(
            node.cx + r * 0.58,
            node.cy - r * 1.16,
            s,
            s,
            s * 0.18,
            1.8 * scale,
            Rgba::new(warn.0, warn.1, warn.2, (235.0 * op) as u8),
        );
    }

    if sig.impression == SwarmCursorImpression::Warn {
        let pulse = 0.5 + 0.5 * (c.anim_phase * 2.8).sin();
        canvas.stroke_circle(
            node.cx,
            node.cy,
            r * (1.28 + 0.12 * pulse),
            1.8 * scale,
            Rgba::new(
                warn.0,
                warn.1,
                warn.2,
                ((1.0 - pulse * 0.45) * 200.0 * op) as u8,
            ),
        );
    }
}

mod action_fx;
mod custom_fx;
mod dcc_fx;
mod expressive_fx;
mod face_and_badges;
use action_fx::{draw_action_background_fx, draw_action_foreground_fx};
use custom_fx::draw_custom_fx_layers;
use dcc_cua_protocol::swarm_cursors::SwarmElementLayer;
use dcc_fx::{draw_dcc_background_fx, draw_dcc_foreground_fx};
use expressive_fx::{draw_expressive_background_fx, draw_expressive_foreground_fx};
use face_and_badges::draw_companion_face_and_crown;

#[cfg(test)]
mod tests;
