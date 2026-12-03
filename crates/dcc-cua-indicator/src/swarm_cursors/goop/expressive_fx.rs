//! Exaggerated creative, safety, and dynamic enter/exit VFX for Swarm Companions:
//! - Liquify / Melt (`Liquify`): glossy gooey molten puddle, falling viscous drips & simmering bubbles
//! - Explode / Kaboom (`Explode`): anticipation flash, 12-point comic blast star, dual shockwaves,
//!   14 ballistic gravity-affected tumbling debris chunks & rising cartoon smoke puffs
//! - Permission / Security Barrier (`Permission`): red-amber hexagonal laser forcefield, animated
//!   padlock icon, `!` alert spikes & double cartoon sweat drops
//! - Glitch / Error (`Glitch`): RGB chromatic split ghosts, scan-tear bars & crackling electric arcs
//! - Dynamic Enter / Exit: landing squash shock dust ring & anticipation-crouch supernova star pop

use std::f32::consts::{PI, TAU};

use dcc_cua_protocol::swarm_cursors::{SwarmCursorImpression, SwarmExitStyle, SwarmSkinSpec};

use super::CompanionNode;
use crate::swarm_cursors::canvas::{Canvas, Rgba};
use crate::swarm_cursors::dynamics::{
    ENTER_IMPACT_RING_SECS, EXPLODE_ANTICIPATION_SECS, EXPLODE_DURATION_SECS,
};
use crate::swarm_cursors::state::{ActiveSwarmCursor, CursorLifecycle, EXIT_DURATION_SECS};

#[inline]
fn brighten((r, g, b): (u8, u8, u8), num: u16, den: u16) -> (u8, u8, u8) {
    (
        r.saturating_add(((u16::from(255 - r) * num) / den) as u8),
        g.saturating_add(((u16::from(255 - g) * num) / den) as u8),
        b.saturating_add(((u16::from(255 - b) * num) / den) as u8),
    )
}

/// Render background creative & dynamics FX behind the companion body (liquify puddle base,
/// chromatic glitch ghosts, explosion smoke & shockwaves, enter/exit halos).
pub(super) fn draw_expressive_background_fx(
    canvas: &mut Canvas<'_>,
    c: &ActiveSwarmCursor,
    node: &CompanionNode,
    skin: &SwarmSkinSpec,
    scale: f32,
) {
    if scale <= 0.01 || (node.opacity <= 0.01 && c.lifecycle != CursorLifecycle::Exiting) {
        return;
    }
    draw_enter_exit_bg(canvas, c, node, skin, scale);
    if c.dynamics.melt_amount > 0.04 {
        draw_liquify_puddle_bg(canvas, c, node, scale);
    }
    if c.dynamics.explode_age.is_some()
        || c.signal
            .as_ref()
            .is_some_and(|s| s.impression == SwarmCursorImpression::Explode)
    {
        draw_explosion_bg(canvas, c, node, scale);
    }
    if c.signal
        .as_ref()
        .is_some_and(|s| s.impression == SwarmCursorImpression::Glitch)
    {
        draw_glitch_bg(canvas, c, node, scale);
    }
}

/// Render foreground creative & safety FX over/around the companion body (viscous drips,
/// ballistic blast chunks, permission hex-shield + padlock, electric glitch arcs, exit supernova pop).
pub(super) fn draw_expressive_foreground_fx(
    canvas: &mut Canvas<'_>,
    c: &ActiveSwarmCursor,
    node: &CompanionNode,
    skin: &SwarmSkinSpec,
    scale: f32,
) {
    if scale <= 0.01 {
        return;
    }
    draw_enter_exit_fg(canvas, c, node, skin, scale);
    if node.opacity <= 0.01 {
        return;
    }
    if c.dynamics.melt_amount > 0.04 {
        draw_liquify_drips_fg(canvas, c, node, scale);
    }
    if c.dynamics.explode_age.is_some()
        || c.signal
            .as_ref()
            .is_some_and(|s| s.impression == SwarmCursorImpression::Explode)
    {
        draw_explosion_fg(canvas, c, node, scale);
    }
    if c.signal
        .as_ref()
        .is_some_and(|s| s.impression == SwarmCursorImpression::Permission)
    {
        draw_permission_barrier_fg(canvas, c, node, scale);
    }
    if c.signal
        .as_ref()
        .is_some_and(|s| s.impression == SwarmCursorImpression::Glitch)
    {
        draw_glitch_fg(canvas, c, node, scale);
    }
}

fn draw_liquify_puddle_bg(
    canvas: &mut Canvas<'_>,
    c: &ActiveSwarmCursor,
    node: &CompanionNode,
    scale: f32,
) {
    let m = c.dynamics.melt_amount.clamp(0.0, 1.0);
    let op = node.opacity * m;
    let (r, g, b) = c.rgb;
    let hi = brighten(c.rgb, 1, 2);
    let wobble = (c.elapsed_secs * 4.4).sin() * 3.2 * scale;
    let pw = node.r * (2.65 + 0.55 * m) + wobble;
    let ph = node.r * (0.62 + 0.20 * m);
    let py = node.cy + node.r * 0.42;

    // Soft glowing molten outer edge + thick goo puddle body
    canvas.fill_round_rect(
        node.cx - pw * 0.5 - 3.0 * scale,
        py - ph * 0.5 - 2.0 * scale,
        pw + 6.0 * scale,
        ph + 4.0 * scale,
        ph * 0.55,
        Rgba::new(r, g, b, (90.0 * op) as u8),
    );
    canvas.fill_round_rect(
        node.cx - pw * 0.5,
        py - ph * 0.5,
        pw,
        ph,
        ph * 0.5,
        Rgba::new(r, g, b, (225.0 * op) as u8),
    );
    // Side lobe blobs fusing into the main puddle for organic liquid silhouette
    canvas.fill_circle(
        node.cx - pw * 0.42,
        py + ph * 0.08,
        ph * 0.46,
        Rgba::new(r, g, b, (220.0 * op) as u8),
    );
    canvas.fill_circle(
        node.cx + pw * 0.43,
        py + ph * 0.12,
        ph * 0.40,
        Rgba::new(r, g, b, (220.0 * op) as u8),
    );
    // Wet glossy specular sheen across the puddle
    canvas.fill_round_rect(
        node.cx - pw * 0.34,
        py - ph * 0.24,
        pw * 0.54,
        (3.4 * scale).max(2.0),
        2.0 * scale,
        Rgba::new(hi.0, hi.1, hi.2, (195.0 * op) as u8),
    );
}

fn draw_liquify_drips_fg(
    canvas: &mut Canvas<'_>,
    c: &ActiveSwarmCursor,
    node: &CompanionNode,
    scale: f32,
) {
    let m = c.dynamics.melt_amount.clamp(0.0, 1.0);
    let op = node.opacity * m;
    let (r, g, b) = c.rgb;
    let base_y = node.cy + node.r * 0.56;

    // 4 stretching viscous drips accelerating downward under gravity + splash ripples!
    for (k, &x_off) in [-1.10f32, -0.42, 0.36, 1.04].iter().enumerate() {
        let phase = (c.elapsed_secs * (0.78 + (k % 2) as f32 * 0.18) + k as f32 * 0.27).fract();
        let dx = node.cx + x_off * node.r;
        if phase < 0.52 {
            // Viscous hanging neck stretching downward before pinching off
            let stretch = phase / 0.52;
            let len = (6.0 + stretch * 24.0) * scale;
            canvas.draw_line(
                dx,
                base_y,
                dx,
                base_y + len,
                (3.8 - stretch * 1.4) * scale,
                Rgba::new(r, g, b, (225.0 * op) as u8),
            );
            let bulb_r = (3.4 + stretch * 2.2) * scale;
            canvas.fill_circle(
                dx,
                base_y + len,
                bulb_r,
                Rgba::new(r, g, b, (240.0 * op) as u8),
            );
            canvas.fill_circle(
                dx - bulb_r * 0.3,
                base_y + len - bulb_r * 0.3,
                (bulb_r * 0.32).max(1.0),
                Rgba::new(255, 255, 255, (210.0 * op) as u8),
            );
        } else {
            // Detached droplet falling parabolically under gravity!
            let fall = (phase - 0.52) / 0.48;
            let dy = base_y + (30.0 + fall * fall * 38.0) * scale;
            let dr = (4.8 * (1.0 - fall * 0.45)) * scale;
            let da = ((1.0 - fall * 0.85) * 235.0 * op) as u8;
            canvas.fill_circle(dx, dy, dr, Rgba::new(r, g, b, da));
            canvas.fill_circle(
                dx - dr * 0.25,
                dy - dr * 0.25,
                (dr * 0.34).max(1.0),
                Rgba::new(255, 255, 255, da),
            );
        }
    }

    // 3 tiny simmering goo bubbles rising gently out of the puddle
    for k in 0..3 {
        let bp = (c.elapsed_secs * 1.15 + k as f32 * 0.33).fract();
        let bx = node.cx + (k as f32 - 1.0) * node.r * 0.82 + (bp * TAU).sin() * 2.5 * scale;
        let by = node.cy + node.r * 0.35 - bp * node.r * 1.1;
        let br = (2.4 + bp * 2.8) * scale;
        let ba = ((1.0 - bp) * 200.0 * op) as u8;
        canvas.stroke_circle(bx, by, br, 1.3 * scale, Rgba::new(255, 255, 255, ba));
    }
}

fn draw_explosion_bg(
    canvas: &mut Canvas<'_>,
    c: &ActiveSwarmCursor,
    node: &CompanionNode,
    scale: f32,
) {
    let age = c.dynamics.explode_age.unwrap_or(0.28);
    let op = node.opacity;
    if age < EXPLODE_ANTICIPATION_SECS {
        // Pre-detonation warning glow + contracting energy charge ring
        let u = (age / EXPLODE_ANTICIPATION_SECS).clamp(0.0, 1.0);
        let rad = node.r * (2.2 - 1.0 * u);
        canvas.stroke_circle(
            node.cx,
            node.cy,
            rad,
            2.4 * scale,
            Rgba::new(251, 146, 60, (220.0 * op) as u8),
        );
        canvas.fill_circle(
            node.cx,
            node.cy,
            node.r * (1.1 + 0.3 * u),
            Rgba::new(254, 240, 138, (120.0 * u * op) as u8),
        );
        return;
    }

    let t = ((age - EXPLODE_ANTICIPATION_SECS)
        / (EXPLODE_DURATION_SECS - EXPLODE_ANTICIPATION_SECS))
        .clamp(0.0, 1.0);
    let fade = (1.0 - t) * (1.0 - t);

    // Dual expanding shockwave blast rings!
    let r1 = node.r * (1.1 + t * 3.6);
    let r2 = node.r * (0.8 + t * 2.4);
    canvas.stroke_circle(
        node.cx,
        node.cy,
        r1,
        (4.2 * (1.0 - t * 0.6)) * scale,
        Rgba::new(249, 115, 22, (230.0 * fade * op) as u8),
    );
    canvas.stroke_circle(
        node.cx,
        node.cy,
        r2,
        2.4 * scale,
        Rgba::new(254, 240, 138, (240.0 * fade * op) as u8),
    );

    // Jagged 12-point comic blast star behind Voxy during peak detonation
    if t < 0.58 {
        let bf = (1.0 - t / 0.58).clamp(0.0, 1.0);
        let spikes = 12usize;
        let outer_r = node.r * (1.75 + t * 2.4);
        let inner_r = node.r * (0.95 + t * 1.1);
        let mut prev = [node.cx + outer_r, node.cy];
        for i in 1..=(spikes * 2) {
            let ang = (i as f32 / (spikes * 2) as f32) * TAU + 0.15;
            let rad = if i % 2 == 0 { outer_r } else { inner_r };
            let pt = [node.cx + ang.cos() * rad, node.cy + ang.sin() * rad];
            canvas.draw_line(
                prev[0],
                prev[1],
                pt[0],
                pt[1],
                3.0 * scale,
                Rgba::new(249, 115, 22, (235.0 * bf * op) as u8),
            );
            canvas.draw_line(
                node.cx,
                node.cy,
                pt[0],
                pt[1],
                2.0 * scale,
                Rgba::new(254, 240, 138, (150.0 * bf * op) as u8),
            );
            prev = pt;
        }
    }

    // 6 rising cartoon smoke puffs drifting upward and expanding
    for k in 0..6usize {
        let ang = (k as f32 / 6.0) * TAU + 0.4;
        let dist = node.r * (0.85 + t * 2.1);
        let sx = node.cx + ang.cos() * dist;
        let sy = node.cy + ang.sin() * dist * 0.72 - t * 28.0 * scale;
        let sr = (8.0 + t * 13.0) * scale;
        let sa = ((1.0 - t) * 125.0 * op) as u8;
        canvas.fill_circle(sx, sy, sr, Rgba::new(148, 163, 184, sa));
    }
}

fn draw_explosion_fg(
    canvas: &mut Canvas<'_>,
    c: &ActiveSwarmCursor,
    node: &CompanionNode,
    scale: f32,
) {
    let age = c.dynamics.explode_age.unwrap_or(0.28);
    if age < EXPLODE_ANTICIPATION_SECS {
        return;
    }
    let op = node.opacity;
    let t = ((age - EXPLODE_ANTICIPATION_SECS)
        / (EXPLODE_DURATION_SECS - EXPLODE_ANTICIPATION_SECS))
        .clamp(0.0, 1.0);
    let fade = (1.0 - t * 0.92).clamp(0.0, 1.0);
    let (r, g, b) = c.rgb;

    // 14 ballistic tumbling debris chunks launched radially with real parabolic gravity!
    for k in 0..14usize {
        let kf = k as f32;
        let ang = (kf / 14.0) * TAU + 0.22;
        let speed = (68.0 + ((k * 37) % 55) as f32) * scale;
        let vx = ang.cos() * speed;
        let vy = ang.sin() * speed - 36.0 * scale;
        let px = node.cx + vx * t;
        let py = node.cy + vy * t + 115.0 * scale * t * t; // Gravity pull!
        let sz = ((7.4 - t * 3.8) * scale).max(2.2 * scale);
        let a = (fade * 245.0 * op) as u8;
        let col = match k % 4 {
            0 => Rgba::new(249, 115, 22, a),  // Fiery orange
            1 => Rgba::new(250, 204, 21, a),  // Blazing gold
            2 => Rgba::new(r, g, b, a),       // Agent voxel shard
            _ => Rgba::new(255, 255, 255, a), // Hot white spark
        };
        canvas.fill_round_rect(px - sz * 0.5, py - sz * 0.5, sz, sz, sz * 0.25, col);
    }
}

fn draw_permission_barrier_fg(
    canvas: &mut Canvas<'_>,
    c: &ActiveSwarmCursor,
    node: &CompanionNode,
    scale: f32,
) {
    let op = node.opacity;
    let side = if c.look_dx < -0.15 { -1.0 } else { 1.0 };
    let pulse = 0.72 + 0.28 * (c.elapsed_secs * 6.5).sin();
    let shield_x = node.cx + side * (node.r * 1.62);
    let shield_y = node.cy;
    let sr = 24.0 * scale;

    // Red-Amber glowing hexagonal laser forcefield barrier!
    let mut hex = [[0.0f32; 2]; 6];
    for (i, pt) in hex.iter_mut().enumerate() {
        let ang = (i as f32) * (TAU / 6.0) - PI * 0.5;
        *pt = [shield_x + ang.cos() * sr * 0.88, shield_y + ang.sin() * sr];
    }
    // Soft crimson translucent forcefield fill
    canvas.fill_circle(
        shield_x,
        shield_y,
        sr * 0.84,
        Rgba::new(239, 68, 68, (58.0 * pulse * op) as u8),
    );
    for i in 0..6 {
        let a = hex[i];
        let b = hex[(i + 1) % 6];
        canvas.draw_line(
            a[0],
            a[1],
            b[0],
            b[1],
            4.2 * scale,
            Rgba::new(239, 68, 68, (95.0 * pulse * op) as u8),
        );
        canvas.draw_line(
            a[0],
            a[1],
            b[0],
            b[1],
            2.0 * scale,
            Rgba::new(251, 146, 60, (245.0 * op) as u8),
        );
    }

    // Crisp vector animated Padlock icon (`🔒`) right on the barrier!
    let lw = 14.0 * scale;
    let lh = 11.5 * scale;
    let lx = shield_x - lw * 0.5;
    let ly = shield_y - 1.0 * scale;
    // Padlock shackle arc (top U-arch)
    let sh_r = 4.6 * scale;
    let sh_y = ly;
    for s in 0..10 {
        let a0 = PI + (s as f32 / 10.0) * PI;
        let a1 = PI + ((s + 1) as f32 / 10.0) * PI;
        canvas.draw_line(
            shield_x + a0.cos() * sh_r,
            sh_y + a0.sin() * sh_r,
            shield_x + a1.cos() * sh_r,
            sh_y + a1.sin() * sh_r,
            2.2 * scale,
            Rgba::new(254, 240, 138, (245.0 * op) as u8),
        );
    }
    // Padlock body + keyhole
    canvas.fill_round_rect(
        lx,
        ly,
        lw,
        lh,
        2.8 * scale,
        Rgba::new(250, 204, 21, (245.0 * op) as u8),
    );
    canvas.fill_circle(
        shield_x,
        ly + lh * 0.44,
        2.0 * scale,
        Rgba::new(127, 29, 29, (245.0 * op) as u8),
    );
    canvas.draw_line(
        shield_x,
        ly + lh * 0.48,
        shield_x,
        ly + lh * 0.78,
        1.8 * scale,
        Rgba::new(127, 29, 29, (245.0 * op) as u8),
    );

    // Impact sparks between Voxy and the barrier
    let mid_x = (node.cx + side * node.r + shield_x - side * sr * 0.8) * 0.5;
    canvas.draw_four_point_star(
        mid_x,
        shield_y - 6.0 * scale,
        6.5 * scale * pulse,
        1.4 * scale,
        Rgba::new(254, 240, 138, (235.0 * op) as u8),
    );

    // Double bobbing cartoon sweat drops on Voxy's opposite cheek + `!` alert spike!
    let bob = (c.elapsed_secs * 6.0).sin().abs() * 3.5 * scale;
    let sx = node.cx - side * (node.r * 0.96);
    let sy = node.cy - node.r * 0.55 + bob;
    canvas.fill_circle(
        sx,
        sy,
        3.6 * scale,
        Rgba::new(56, 189, 248, (240.0 * op) as u8),
    );
    canvas.fill_circle(
        sx - side * 5.0 * scale,
        sy + 7.5 * scale,
        2.4 * scale,
        Rgba::new(56, 189, 248, (215.0 * op) as u8),
    );
    // Crisp `!` alert sign above Voxy
    let ex = node.cx - side * node.r * 0.55;
    let ey = node.cy - node.r * 1.48;
    canvas.draw_line(
        ex,
        ey - 8.0 * scale,
        ex,
        ey - 1.5 * scale,
        2.6 * scale,
        Rgba::new(239, 68, 68, (245.0 * op) as u8),
    );
    canvas.fill_circle(
        ex,
        ey + 2.2 * scale,
        1.7 * scale,
        Rgba::new(239, 68, 68, (245.0 * op) as u8),
    );
}

fn draw_glitch_bg(
    canvas: &mut Canvas<'_>,
    c: &ActiveSwarmCursor,
    node: &CompanionNode,
    scale: f32,
) {
    let op = node.opacity;
    let r = node.r;
    let jitter = ((c.elapsed_secs * 24.0).floor().sin()) * 4.5 * scale;
    // RGB chromatic aberration ghost split (cyan left, magenta right)
    canvas.stroke_round_rect(
        node.cx - r - 6.0 * scale + jitter,
        node.cy - r * 0.92,
        r * 2.0,
        r * 1.84,
        r * 0.35,
        2.2 * scale,
        Rgba::new(34, 211, 238, (185.0 * op) as u8),
    );
    canvas.stroke_round_rect(
        node.cx - r + 6.0 * scale - jitter,
        node.cy - r * 0.92,
        r * 2.0,
        r * 1.84,
        r * 0.35,
        2.2 * scale,
        Rgba::new(244, 63, 94, (185.0 * op) as u8),
    );
}

fn draw_glitch_fg(
    canvas: &mut Canvas<'_>,
    c: &ActiveSwarmCursor,
    node: &CompanionNode,
    scale: f32,
) {
    let op = node.opacity;
    let t = (c.elapsed_secs * 18.0).floor();
    // 3 horizontal digital scan-tear glitch slices
    for k in 0..3 {
        let gy = node.cy + ((k as f32 - 1.0) * node.r * 0.62);
        let off = ((t * (k as f32 + 3.1)).sin()) * 14.0 * scale;
        let gw = (18.0 + (k as f32 * 7.0)) * scale;
        let col = if k % 2 == 0 {
            Rgba::new(34, 211, 238, (210.0 * op) as u8)
        } else {
            Rgba::new(244, 63, 94, (210.0 * op) as u8)
        };
        canvas.fill_round_rect(node.cx + off - gw * 0.5, gy, gw, 2.4 * scale, 1.0, col);
    }

    // 2 crackling zig-zag electric lightning arcs snapping off Voxy!
    for side in [-1.0f32, 1.0] {
        let p0 = [node.cx + side * node.r * 0.92, node.cy - node.r * 0.4];
        let p1 = [p0[0] + side * 10.0 * scale, p0[1] - 7.0 * scale];
        let p2 = [p1[0] + side * 4.0 * scale, p1[1] + 9.0 * scale];
        let p3 = [p2[0] + side * 11.0 * scale, p2[1] - 6.0 * scale];
        let col = Rgba::new(250, 204, 21, (245.0 * op) as u8);
        canvas.draw_line(p0[0], p0[1], p1[0], p1[1], 2.0 * scale, col);
        canvas.draw_line(p1[0], p1[1], p2[0], p2[1], 2.0 * scale, col);
        canvas.draw_line(
            p2[0],
            p2[1],
            p3[0],
            p3[1],
            1.8 * scale,
            Rgba::new(255, 255, 255, (245.0 * op) as u8),
        );
    }
}

fn draw_enter_exit_bg(
    canvas: &mut Canvas<'_>,
    c: &ActiveSwarmCursor,
    node: &CompanionNode,
    skin: &SwarmSkinSpec,
    scale: f32,
) {
    let (r, g, b) = c.rgb;
    // Dynamic Entrance landing dust/spark ring when touchdown fires!
    let full_r = (c.goop_radius * scale).max(16.0 * scale);
    if let Some(age) = c.dynamics.enter_impact_age {
        let u = (age / ENTER_IMPACT_RING_SECS).clamp(0.0, 1.0);
        let fade = (1.0 - u) * (1.0 - u);
        let foot_y = node.cy + full_r * 0.82;
        let rx = full_r * (1.05 + u * 1.65);
        canvas.stroke_round_rect(
            node.cx - rx,
            foot_y - 6.0 * scale,
            rx * 2.0,
            12.0 * scale,
            6.0 * scale,
            2.6 * scale,
            Rgba::new(r, g, b, (235.0 * fade) as u8),
        );
        for k in 0..8 {
            let side = if k < 4 { -1.0 } else { 1.0 };
            let idx = (k % 4) as f32;
            let sx = node.cx + side * (full_r * 0.65 + u * (28.0 + idx * 10.0) * scale);
            let sy = foot_y - (u * (1.0 - u) * 42.0 + idx * 4.5) * scale;
            canvas.fill_circle(
                sx,
                sy,
                (3.8 * (1.0 - u * 0.55)) * scale,
                Rgba::new(255, 255, 255, (240.0 * fade) as u8),
            );
        }
    }

    // Dynamic Exiting anticipation charge ring (for SupernovaPop exit style)
    if c.lifecycle == CursorLifecycle::Exiting
        && skin.dynamics.exit_style == SwarmExitStyle::SupernovaPop
    {
        let u = (c.lifecycle_age / EXIT_DURATION_SECS).clamp(0.0, 1.0);
        if u < 0.35 {
            let cu = u / 0.35;
            let ring_r = full_r * (2.05 - 0.80 * cu);
            canvas.stroke_circle(
                node.cx,
                node.cy,
                ring_r,
                2.8 * scale,
                Rgba::new(r, g, b, (230.0 * cu) as u8),
            );
        }
    }
}

fn draw_enter_exit_fg(
    canvas: &mut Canvas<'_>,
    c: &ActiveSwarmCursor,
    _node: &CompanionNode,
    skin: &SwarmSkinSpec,
    scale: f32,
) {
    if c.lifecycle != CursorLifecycle::Exiting
        || skin.dynamics.exit_style != SwarmExitStyle::SupernovaPop
    {
        return;
    }
    let u = (c.lifecycle_age / EXIT_DURATION_SECS).clamp(0.0, 1.0);
    if u < 0.30 {
        return;
    }
    // Blazing supernova 4-point star pop + radial farewell sparkle burst using full_r
    // (never shrinks with the disappearing body!)
    let v = ((u - 0.30) / 0.70).clamp(0.0, 1.0);
    let fade = (1.0 - v * 0.85).clamp(0.0, 1.0);
    let (r, g, b) = c.rgb;
    let full_r = (c.goop_radius * scale).max(18.0 * scale);
    let cx = c.x as f32;
    let cy = c.y as f32 - v * 28.0 * scale;

    let star_r = full_r * (0.85 + (v * PI).sin() * 1.45);
    canvas.draw_four_point_star(
        cx,
        cy,
        star_r,
        3.0 * scale,
        Rgba::new(255, 255, 255, (250.0 * fade) as u8),
    );
    canvas.stroke_circle(
        cx,
        cy,
        full_r * (0.95 + v * 2.45),
        2.6 * scale,
        Rgba::new(r, g, b, (235.0 * fade) as u8),
    );
    for k in 0..8 {
        let ang = (k as f32 / 8.0) * TAU + 0.25;
        let d0 = full_r * (0.55 + v * 0.95);
        let d1 = full_r * (1.05 + v * 2.35);
        canvas.draw_line(
            cx + ang.cos() * d0,
            cy + ang.sin() * d0,
            cx + ang.cos() * d1,
            cy + ang.sin() * d1,
            2.4 * scale,
            Rgba::new(r, g, b, (240.0 * fade) as u8),
        );
    }
}
