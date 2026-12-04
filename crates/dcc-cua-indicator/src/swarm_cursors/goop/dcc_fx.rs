//! Signature DCC-ecosystem visual effects for Swarm Companions:
//! - Rigging (`Rig`): articulated FK/IK kite-diamond bone chain, joint pivots & weight-paint halo
//! - Bucket Rendering (`Render`): animated VFX `[  ]` render buckets & raytrace sweep scan
//! - Fluid/Particle Simulation (`Sim`): swirling advection vortex particles with velocity trails
//! - UV Unwrap (`Uv`): 4x4 checkerboard UV tile with seam highlight & vertex pins
//! - Lookdev Shader (`Shader`): glossy 3D material preview sphere with orbiting specular & Fresnel rim
//! - Keyframe Animation (`Keyframe`): mini timeline rail, sweeping playhead & golden keyframe diamonds

use std::f32::consts::{PI, TAU};

use dcc_cua_protocol::swarm_cursors::SwarmCursorImpression;

use super::CompanionNode;
use crate::swarm_cursors::canvas::{Canvas, Rgba};
use crate::swarm_cursors::state::{ActiveSwarmCursor, CursorLifecycle};

#[inline]
fn brighten((r, g, b): (u8, u8, u8), num: u16, den: u16) -> (u8, u8, u8) {
    (
        r.saturating_add(((u16::from(255 - r) * num) / den) as u8),
        g.saturating_add(((u16::from(255 - g) * num) / den) as u8),
        b.saturating_add(((u16::from(255 - b) * num) / den) as u8),
    )
}

/// Render background DCC VFX layers behind the companion body (simulation vortex rings,
/// rigging weight-paint glow, and render-region frame).
pub(super) fn draw_dcc_background_fx(
    canvas: &mut Canvas<'_>,
    c: &ActiveSwarmCursor,
    node: &CompanionNode,
    scale: f32,
) {
    if node.opacity <= 0.01 || c.lifecycle == CursorLifecycle::Exiting {
        return;
    }
    let Some(sig) = c.signal.as_ref() else {
        return;
    };
    match sig.impression {
        SwarmCursorImpression::Sim => draw_sim_solver_vortex_bg(canvas, c, node, scale),
        SwarmCursorImpression::Rig => draw_rig_skeleton_bg(canvas, c, node, scale),
        SwarmCursorImpression::Render => draw_render_bucket_bg(canvas, c, node, scale),
        _ => {}
    }
}

/// Render foreground DCC VFX layers around/beside the companion body (articulated FK/IK bones,
/// dancing render buckets, advection vortex sparks, UV tile, Lookdev sphere, keyframe rail).
pub(super) fn draw_dcc_foreground_fx(
    canvas: &mut Canvas<'_>,
    c: &ActiveSwarmCursor,
    node: &CompanionNode,
    scale: f32,
) {
    if node.opacity <= 0.01 || c.lifecycle == CursorLifecycle::Exiting {
        return;
    }
    let Some(sig) = c.signal.as_ref() else {
        return;
    };
    match sig.impression {
        SwarmCursorImpression::Rig => draw_rig_skeleton_fg(canvas, c, node, scale),
        SwarmCursorImpression::Render => draw_render_bucket_fg(canvas, c, node, scale),
        SwarmCursorImpression::Sim => draw_sim_solver_vortex_fg(canvas, c, node, scale),
        SwarmCursorImpression::Uv => draw_uv_checker_tile_fg(canvas, c, node, scale),
        SwarmCursorImpression::Shader => draw_shader_material_orb_fg(canvas, c, node, scale),
        SwarmCursorImpression::Keyframe => draw_keyframe_timeline_fg(canvas, c, node, scale),
        _ => {}
    }
}

fn rig_chain_joints(c: &ActiveSwarmCursor, node: &CompanionNode, scale: f32) -> [[f32; 2]; 3] {
    let side = if c.look_dx < -0.15 { -1.0 } else { 1.0 };
    let t = c.elapsed_secs;
    let r = node.r;
    // Generous breathing room outside companion silhouette
    let j0 = [node.cx + side * (r * 1.45), node.cy + r * 0.24];
    let len1 = 32.0 * scale;
    let len2 = 28.0 * scale;
    let base_ang = if side > 0.0 { -0.44 } else { PI + 0.44 };
    let a1 = base_ang + (t * 2.2).sin() * 0.36 * side;
    let j1 = [j0[0] + a1.cos() * len1, j0[1] + a1.sin() * len1];
    let a2 = a1 + (0.64 + (t * 2.2 - 0.85).sin() * 0.44) * side;
    let j2 = [j1[0] + a2.cos() * len2, j1[1] + a2.sin() * len2];
    [j0, j1, j2]
}

fn draw_rig_skeleton_bg(
    canvas: &mut Canvas<'_>,
    c: &ActiveSwarmCursor,
    node: &CompanionNode,
    scale: f32,
) {
    let [j0, j1, j2] = rig_chain_joints(c, node, scale);
    let op = node.opacity;
    let (r, g, b) = c.rgb;
    // Clean dark obsidian studio card backing around the articulated bone chain so joints pop on ANY viewport!
    let pad = 14.0 * scale;
    let min_x = j0[0].min(j1[0]).min(j2[0]) - pad;
    let max_x = j0[0].max(j1[0]).max(j2[0]) + pad;
    let min_y = j0[1].min(j1[1]).min(j2[1]) - pad;
    let max_y = j0[1].max(j1[1]).max(j2[1]) + pad;
    canvas.fill_round_rect(
        min_x,
        min_y,
        (max_x - min_x).max(40.0 * scale),
        (max_y - min_y).max(34.0 * scale),
        8.0 * scale,
        Rgba::new(10, 16, 30, (224.0 * op) as u8),
    );
    canvas.stroke_round_rect(
        min_x,
        min_y,
        (max_x - min_x).max(40.0 * scale),
        (max_y - min_y).max(34.0 * scale),
        8.0 * scale,
        1.2 * scale,
        Rgba::new(r, g, b, (150.0 * op) as u8),
    );
}

fn draw_rig_skeleton_fg(
    canvas: &mut Canvas<'_>,
    c: &ActiveSwarmCursor,
    node: &CompanionNode,
    scale: f32,
) {
    let [j0, j1, j2] = rig_chain_joints(c, node, scale);
    let op = node.opacity;
    let (r, g, b) = c.rgb;
    let bright = brighten(c.rgb, 3, 4);

    // Crisp Maya/Blender octahedral kite-diamond bone prisms with thick high-contrast strokes
    for (a, b_pt) in [(j0, j1), (j1, j2)] {
        let dx = b_pt[0] - a[0];
        let dy = b_pt[1] - a[1];
        let len = dx.hypot(dy).max(1.0);
        let nx = -dy / len;
        let ny = dx / len;
        let mid_x = a[0] + dx * 0.28;
        let mid_y = a[1] + dy * 0.28;
        let w = 6.0 * scale;
        let p_left = [mid_x + nx * w, mid_y + ny * w];
        let p_right = [mid_x - nx * w, mid_y - ny * w];

        let bone_col = Rgba::new(bright.0, bright.1, bright.2, (245.0 * op) as u8);
        canvas.draw_line(a[0], a[1], p_left[0], p_left[1], 2.2 * scale, bone_col);
        canvas.draw_line(a[0], a[1], p_right[0], p_right[1], 2.2 * scale, bone_col);
        canvas.draw_line(
            p_left[0],
            p_left[1],
            b_pt[0],
            b_pt[1],
            2.2 * scale,
            bone_col,
        );
        canvas.draw_line(
            p_right[0],
            p_right[1],
            b_pt[0],
            b_pt[1],
            2.2 * scale,
            bone_col,
        );
        canvas.draw_line(
            p_left[0],
            p_left[1],
            p_right[0],
            p_right[1],
            1.4 * scale,
            Rgba::new(r, g, b, (205.0 * op) as u8),
        );
    }

    // Crisp concentric joint pivots (gold active knee/elbow bend joint)
    for (idx, pt) in [j0, j1, j2].iter().enumerate() {
        let jr = if idx == 1 { 5.4 * scale } else { 4.8 * scale };
        let ring_col = if idx == 1 {
            Rgba::new(250, 204, 21, (250.0 * op) as u8)
        } else {
            Rgba::new(r, g, b, (250.0 * op) as u8)
        };
        canvas.fill_circle(pt[0], pt[1], jr, Rgba::new(10, 16, 30, (245.0 * op) as u8));
        canvas.stroke_circle(pt[0], pt[1], jr, 2.0 * scale, ring_col);
        canvas.fill_circle(
            pt[0],
            pt[1],
            2.0 * scale,
            Rgba::new(255, 255, 255, (248.0 * op) as u8),
        );
    }
    // Crisp IK end-effector crosshair
    let cr = 9.0 * scale;
    let xhair = Rgba::new(224, 246, 255, (220.0 * op) as u8);
    canvas.draw_line(j2[0] - cr, j2[1], j2[0] + cr, j2[1], 1.4 * scale, xhair);
    canvas.draw_line(j2[0], j2[1] - cr, j2[0], j2[1] + cr, 1.4 * scale, xhair);
}

fn render_region_rect(c: &ActiveSwarmCursor, node: &CompanionNode, scale: f32) -> [f32; 4] {
    let side = if c.look_dx < -0.15 { -1.0 } else { 1.0 };
    let w = 74.0 * scale;
    let h = 52.0 * scale;
    let x = if side > 0.0 {
        node.cx + node.r * 1.44
    } else {
        node.cx - node.r * 1.44 - w
    };
    let y = node.cy - h * 0.5;
    [x, y, w, h]
}

fn draw_render_bucket_bg(
    canvas: &mut Canvas<'_>,
    c: &ActiveSwarmCursor,
    node: &CompanionNode,
    scale: f32,
) {
    let [rx, ry, rw, rh] = render_region_rect(c, node, scale);
    let op = node.opacity;
    let (r, g, b) = c.rgb;
    canvas.fill_round_rect(
        rx,
        ry,
        rw,
        rh,
        7.0 * scale,
        Rgba::new(10, 16, 30, (232.0 * op) as u8),
    );
    let prog = c
        .target_progress
        .map_or((c.elapsed_secs * 0.35).fract(), |_| {
            c.display_progress.clamp(0.08, 1.0)
        });
    canvas.fill_round_rect(
        rx + 2.5 * scale,
        ry + 2.5 * scale,
        (rw - 5.0 * scale).max(2.0),
        ((rh - 5.0 * scale) * prog).max(2.0),
        4.5 * scale,
        Rgba::new(r, g, b, (52.0 * op) as u8),
    );
    canvas.stroke_round_rect(
        rx,
        ry,
        rw,
        rh,
        7.0 * scale,
        1.4 * scale,
        Rgba::new(r, g, b, (175.0 * op) as u8),
    );
}

fn draw_render_bucket_fg(
    canvas: &mut Canvas<'_>,
    c: &ActiveSwarmCursor,
    node: &CompanionNode,
    scale: f32,
) {
    let [rx, ry, rw, rh] = render_region_rect(c, node, scale);
    let op = node.opacity;
    let cols = 4usize;
    let rows = 3usize;
    let bw = rw / cols as f32;
    let bh = rh / rows as f32;

    // Subtle tile grid guides inside render viewport
    let grid_col = Rgba::new(148, 163, 184, (36.0 * op) as u8);
    for gx in 1..cols {
        let lx = rx + gx as f32 * bw;
        canvas.draw_line(
            lx,
            ry + 3.0 * scale,
            lx,
            ry + rh - 3.0 * scale,
            1.0 * scale,
            grid_col,
        );
    }
    for gy in 1..rows {
        let ly = ry + gy as f32 * bh;
        canvas.draw_line(
            rx + 3.0 * scale,
            ly,
            rx + rw - 3.0 * scale,
            ly,
            1.0 * scale,
            grid_col,
        );
    }

    // ONE bold, crisp active `[  ]` render bucket (clean, unmistakable — no 3-color clutter!)
    let total = cols * rows;
    let cell = ((c.elapsed_secs * 3.8).floor() as usize) % total;
    let gx = cell % cols;
    let gy = cell / cols;
    let bx = rx + gx as f32 * bw + 1.5 * scale;
    let by = ry + gy as f32 * bh + 1.5 * scale;
    let cw = (bw - 3.0 * scale).max(5.0);
    let ch = (bh - 3.0 * scale).max(5.0);
    let arm = (cw.min(ch) * 0.42).max(3.5 * scale);
    let bcol = Rgba::new(250, 204, 21, (250.0 * op) as u8);
    let th = 2.2 * scale;
    canvas.draw_line(bx, by, bx + arm, by, th, bcol);
    canvas.draw_line(bx, by, bx, by + arm, th, bcol);
    canvas.draw_line(bx + cw - arm, by, bx + cw, by, th, bcol);
    canvas.draw_line(bx + cw, by, bx + cw, by + arm, th, bcol);
    canvas.draw_line(bx, by + ch, bx + arm, by + ch, th, bcol);
    canvas.draw_line(bx, by + ch - arm, bx, by + ch, th, bcol);
    canvas.draw_line(bx + cw - arm, by + ch, bx + cw, by + ch, th, bcol);
    canvas.draw_line(bx + cw, by + ch - arm, bx + cw, by + ch, th, bcol);

    // Crisp horizontal scanline sweep
    let sweep = (c.elapsed_secs * 0.65).fract();
    let sy = ry + 3.5 * scale + sweep * (rh - 7.0 * scale);
    canvas.draw_line(
        rx + 2.5 * scale,
        sy,
        rx + rw - 2.5 * scale,
        sy,
        2.0 * scale,
        Rgba::new(235, 248, 255, (235.0 * op) as u8),
    );
}

fn draw_sim_solver_vortex_bg(
    canvas: &mut Canvas<'_>,
    c: &ActiveSwarmCursor,
    node: &CompanionNode,
    scale: f32,
) {
    let op = node.opacity;
    let (r, g, b) = c.rgb;
    let t = c.elapsed_secs;
    // ONE crisp expanding containment wave + subtle solver field circle
    let phase = (t * 0.85).fract();
    let rad = node.r * (1.30 + phase * 0.92);
    canvas.stroke_circle(
        node.cx,
        node.cy,
        rad,
        1.8 * scale,
        Rgba::new(r, g, b, ((1.0 - phase) * 155.0 * op) as u8),
    );
    canvas.stroke_circle(
        node.cx,
        node.cy,
        node.r * 1.48,
        1.4 * scale,
        Rgba::new(r, g, b, (95.0 * op) as u8),
    );
}

fn draw_sim_solver_vortex_fg(
    canvas: &mut Canvas<'_>,
    c: &ActiveSwarmCursor,
    node: &CompanionNode,
    scale: f32,
) {
    let op = node.opacity;
    let (r, g, b) = c.rgb;
    let hi = brighten(c.rgb, 2, 3);
    let t = c.elapsed_secs;

    // 6 sleek, cohesive advection flow streaks orbiting cleanly outside body (no 12-dot rainbow clutter!)
    for k in 0..6usize {
        let kf = k as f32;
        let orb_r = node.r * (1.52 + 0.16 * (t * 1.4 + kf * 1.1).sin());
        let ang = t * 2.2 + kf * (TAU / 6.0);
        let prev_ang = ang - 0.36;
        let px = node.cx + ang.cos() * orb_r;
        let py = node.cy + ang.sin() * orb_r * 0.84;
        let tx = node.cx + prev_ang.cos() * orb_r;
        let ty = node.cy + prev_ang.sin() * orb_r * 0.84;
        canvas.draw_line(
            tx,
            ty,
            px,
            py,
            2.2 * scale,
            Rgba::new(r, g, b, (185.0 * op) as u8),
        );
        canvas.fill_circle(
            px,
            py,
            3.0 * scale,
            Rgba::new(hi.0, hi.1, hi.2, (240.0 * op) as u8),
        );
    }
}

fn draw_uv_checker_tile_fg(
    canvas: &mut Canvas<'_>,
    c: &ActiveSwarmCursor,
    node: &CompanionNode,
    scale: f32,
) {
    let op = node.opacity;
    let (r, g, b) = c.rgb;
    let side = if c.look_dx < -0.15 { -1.0 } else { 1.0 };
    let grid = 4usize;
    let cell = 11.0 * scale;
    let size = cell * grid as f32;
    let ox = if side > 0.0 {
        node.cx + node.r * 1.48
    } else {
        node.cx - node.r * 1.48 - size
    };
    let oy = node.cy - size * 0.5;

    // Dark obsidian frame backing behind crisp 4x4 UV checkerboard
    canvas.fill_round_rect(
        ox - 3.5 * scale,
        oy - 3.5 * scale,
        size + 7.0 * scale,
        size + 7.0 * scale,
        6.0 * scale,
        Rgba::new(10, 16, 30, (235.0 * op) as u8),
    );
    for gy in 0..grid {
        for gx in 0..grid {
            let even = (gx + gy) % 2 == 0;
            let col = if even {
                Rgba::new(224, 242, 254, (235.0 * op) as u8)
            } else {
                Rgba::new(30, 41, 66, (240.0 * op) as u8)
            };
            canvas.fill_round_rect(
                ox + gx as f32 * cell + 0.6,
                oy + gy as f32 * cell + 0.6,
                cell - 1.2,
                cell - 1.2,
                1.2 * scale,
                col,
            );
        }
    }
    // Crisp Agent-colored UV seam frame + 4 high-contrast corner vertex pins
    canvas.stroke_round_rect(
        ox - 1.0 * scale,
        oy - 1.0 * scale,
        size + 2.0 * scale,
        size + 2.0 * scale,
        3.0 * scale,
        2.0 * scale,
        Rgba::new(r, g, b, (245.0 * op) as u8),
    );
    for (cx, cy) in [
        (ox, oy),
        (ox + size, oy),
        (ox, oy + size),
        (ox + size, oy + size),
    ] {
        canvas.fill_circle(
            cx,
            cy,
            3.8 * scale,
            Rgba::new(10, 16, 30, (245.0 * op) as u8),
        );
        canvas.fill_circle(
            cx,
            cy,
            2.4 * scale,
            Rgba::new(255, 255, 255, (252.0 * op) as u8),
        );
    }
}

fn draw_shader_material_orb_fg(
    canvas: &mut Canvas<'_>,
    c: &ActiveSwarmCursor,
    node: &CompanionNode,
    scale: f32,
) {
    let op = node.opacity;
    let (r, g, b) = c.rgb;
    let side = if c.look_dx < -0.15 { -1.0 } else { 1.0 };
    let orb_r = 20.0 * scale;
    let ox = node.cx + side * (node.r * 1.50 + orb_r * 0.72);
    let oy = node.cy;

    // Dark obsidian studio bezel ring + crisp 3-point shaded Lookdev sphere
    canvas.fill_circle(
        ox,
        oy,
        orb_r + 3.2 * scale,
        Rgba::new(10, 16, 30, (235.0 * op) as u8),
    );
    canvas.fill_circle(
        ox,
        oy,
        orb_r,
        Rgba::new(
            (u16::from(r) / 3) as u8,
            (u16::from(g) / 3) as u8,
            (u16::from(b) / 2) as u8,
            (248.0 * op) as u8,
        ),
    );
    canvas.fill_circle(
        ox - orb_r * 0.14,
        oy - orb_r * 0.15,
        orb_r * 0.78,
        Rgba::new(r, g, b, (235.0 * op) as u8),
    );
    let ang = c.elapsed_secs * 1.4;
    let hx = ox + ang.cos() * orb_r * 0.24 - orb_r * 0.20;
    let hy = oy + ang.sin() * orb_r * 0.16 - orb_r * 0.28;
    canvas.fill_circle(
        hx,
        hy,
        orb_r * 0.34,
        Rgba::new(255, 255, 255, (195.0 * op) as u8),
    );
    canvas.fill_circle(
        hx - 1.5 * scale,
        hy - 1.5 * scale,
        orb_r * 0.16,
        Rgba::new(255, 255, 255, (252.0 * op) as u8),
    );
    let rim = brighten(c.rgb, 2, 3);
    canvas.stroke_circle(
        ox,
        oy,
        orb_r,
        1.8 * scale,
        Rgba::new(rim.0, rim.1, rim.2, (230.0 * op) as u8),
    );
}

fn draw_keyframe_timeline_fg(
    canvas: &mut Canvas<'_>,
    c: &ActiveSwarmCursor,
    node: &CompanionNode,
    scale: f32,
) {
    let op = node.opacity;
    let (r, g, b) = c.rgb;
    let side = if c.look_dx < -0.15 { -1.0 } else { 1.0 };
    let rail_w = 78.0 * scale;
    let rx0 = if side > 0.0 {
        node.cx + node.r * 1.44
    } else {
        node.cx - node.r * 1.44 - rail_w
    };
    let ry = node.cy;

    // High-contrast dark studio timeline bar with crisp border
    canvas.fill_round_rect(
        rx0 - 6.0 * scale,
        ry - 13.0 * scale,
        rail_w + 12.0 * scale,
        26.0 * scale,
        7.0 * scale,
        Rgba::new(10, 16, 30, (235.0 * op) as u8),
    );
    canvas.stroke_round_rect(
        rx0 - 6.0 * scale,
        ry - 13.0 * scale,
        rail_w + 12.0 * scale,
        26.0 * scale,
        7.0 * scale,
        1.2 * scale,
        Rgba::new(r, g, b, (150.0 * op) as u8),
    );
    canvas.draw_line(
        rx0,
        ry,
        rx0 + rail_w,
        ry,
        1.8 * scale,
        Rgba::new(148, 163, 184, (175.0 * op) as u8),
    );

    // Crisp sweeping playhead needle
    let scrub = (c.elapsed_secs * 0.55).fract();
    let px = rx0 + scrub * rail_w;
    canvas.draw_line(
        px,
        ry - 9.5 * scale,
        px,
        ry + 9.5 * scale,
        2.2 * scale,
        Rgba::new(244, 63, 94, (250.0 * op) as u8),
    );

    // 3 bold golden diamond keyframes (`◆`)
    for &frac in &[0.16f32, 0.50, 0.84] {
        let kx = rx0 + frac * rail_w;
        let hit = (1.0 - ((scrub - frac).abs() / 0.14)).clamp(0.0, 1.0);
        let d = (5.4 + hit * 2.0) * scale;
        let col = if hit > 0.3 {
            Rgba::new(255, 250, 205, (254.0 * op) as u8)
        } else {
            Rgba::new(250, 204, 21, (245.0 * op) as u8)
        };
        canvas.draw_line(kx, ry - d, kx + d, ry, 2.2 * scale, col);
        canvas.draw_line(kx + d, ry, kx, ry + d, 2.2 * scale, col);
        canvas.draw_line(kx, ry + d, kx - d, ry, 2.2 * scale, col);
        canvas.draw_line(kx - d, ry, kx, ry - d, 2.2 * scale, col);
        canvas.fill_circle(kx, ry, 2.8 * scale, col);
    }
}
