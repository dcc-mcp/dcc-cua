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
    // Root joint anchored just beside companion shoulder
    let j0 = [node.cx + side * (r * 1.12), node.cy + r * 0.25];
    let len1 = 30.0 * scale;
    let len2 = 26.0 * scale;
    let base_ang = if side > 0.0 { -0.45 } else { PI + 0.45 };
    let a1 = base_ang + (t * 2.6).sin() * 0.42 * side;
    let j1 = [j0[0] + a1.cos() * len1, j0[1] + a1.sin() * len1];
    let a2 = a1 + (0.68 + (t * 2.6 - 0.9).sin() * 0.52) * side;
    let j2 = [j1[0] + a2.cos() * len2, j1[1] + a2.sin() * len2];
    [j0, j1, j2]
}

fn draw_rig_skeleton_bg(
    canvas: &mut Canvas<'_>,
    c: &ActiveSwarmCursor,
    node: &CompanionNode,
    scale: f32,
) {
    let [_, j1, _] = rig_chain_joints(c, node, scale);
    let op = node.opacity;
    let pulse = 0.78 + 0.22 * (c.elapsed_secs * 4.0).sin();
    // Skin-weight paint heat halo around the active bend joint (amber -> coral falloff)
    canvas.fill_circle(
        j1[0],
        j1[1],
        18.0 * scale * pulse,
        Rgba::new(249, 115, 22, (42.0 * op) as u8),
    );
    canvas.stroke_circle(
        j1[0],
        j1[1],
        14.0 * scale * pulse,
        1.4 * scale,
        Rgba::new(250, 204, 21, (140.0 * op) as u8),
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
    let bright = brighten(c.rgb, 2, 3);

    // Draw classic Maya/Blender octahedral kite-diamond bone prisms for both segments
    for (a, b_pt) in [(j0, j1), (j1, j2)] {
        let dx = b_pt[0] - a[0];
        let dy = b_pt[1] - a[1];
        let len = dx.hypot(dy).max(1.0);
        let nx = -dy / len;
        let ny = dx / len;
        let mid_x = a[0] + dx * 0.28;
        let mid_y = a[1] + dy * 0.28;
        let w = 5.4 * scale;
        let p_left = [mid_x + nx * w, mid_y + ny * w];
        let p_right = [mid_x - nx * w, mid_y - ny * w];

        let bone_col = Rgba::new(bright.0, bright.1, bright.2, (230.0 * op) as u8);
        let core_col = Rgba::new(r, g, b, (175.0 * op) as u8);
        canvas.draw_line(a[0], a[1], p_left[0], p_left[1], 1.8 * scale, bone_col);
        canvas.draw_line(a[0], a[1], p_right[0], p_right[1], 1.8 * scale, bone_col);
        canvas.draw_line(
            p_left[0],
            p_left[1],
            b_pt[0],
            b_pt[1],
            1.8 * scale,
            bone_col,
        );
        canvas.draw_line(
            p_right[0],
            p_right[1],
            b_pt[0],
            b_pt[1],
            1.8 * scale,
            bone_col,
        );
        canvas.draw_line(
            p_left[0],
            p_left[1],
            p_right[0],
            p_right[1],
            1.3 * scale,
            core_col,
        );
        // Inner spine centerline
        canvas.draw_line(
            a[0],
            a[1],
            b_pt[0],
            b_pt[1],
            1.2 * scale,
            Rgba::new(255, 255, 255, (150.0 * op) as u8),
        );
    }

    // Concentric joint pivot spheres + IK effector crosshair
    for (idx, pt) in [j0, j1, j2].iter().enumerate() {
        let jr = if idx == 2 { 4.8 * scale } else { 4.2 * scale };
        let ring_col = if idx == 1 {
            Rgba::new(250, 204, 21, (245.0 * op) as u8) // Gold bend joint
        } else {
            Rgba::new(r, g, b, (245.0 * op) as u8)
        };
        canvas.fill_circle(pt[0], pt[1], jr, Rgba::new(11, 22, 42, (235.0 * op) as u8));
        canvas.stroke_circle(pt[0], pt[1], jr, 1.8 * scale, ring_col);
        canvas.fill_circle(
            pt[0],
            pt[1],
            1.8 * scale,
            Rgba::new(255, 255, 255, (240.0 * op) as u8),
        );
    }
    // IK pole target crosshair at end effector
    let cr = 8.5 * scale;
    canvas.draw_line(
        j2[0] - cr,
        j2[1],
        j2[0] + cr,
        j2[1],
        1.2 * scale,
        Rgba::new(56, 189, 248, (185.0 * op) as u8),
    );
    canvas.draw_line(
        j2[0],
        j2[1] - cr,
        j2[0],
        j2[1] + cr,
        1.2 * scale,
        Rgba::new(56, 189, 248, (185.0 * op) as u8),
    );
}

fn render_region_rect(c: &ActiveSwarmCursor, node: &CompanionNode, scale: f32) -> [f32; 4] {
    let side = if c.look_dx < -0.15 { -1.0 } else { 1.0 };
    let w = 68.0 * scale;
    let h = 48.0 * scale;
    let x = if side > 0.0 {
        node.cx + node.r * 1.28
    } else {
        node.cx - node.r * 1.28 - w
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
    // Translucent dark render-view frame with subtle scan progress fill
    canvas.fill_round_rect(
        rx,
        ry,
        rw,
        rh,
        6.0 * scale,
        Rgba::new(11, 18, 34, (190.0 * op) as u8),
    );
    let prog = c
        .target_progress
        .map_or((c.elapsed_secs * 0.35).fract(), |_| {
            c.display_progress.clamp(0.05, 1.0)
        });
    canvas.fill_round_rect(
        rx + 2.0 * scale,
        ry + 2.0 * scale,
        (rw - 4.0 * scale).max(2.0),
        ((rh - 4.0 * scale) * prog).max(2.0),
        4.0 * scale,
        Rgba::new(r, g, b, (44.0 * op) as u8),
    );
    canvas.stroke_round_rect(
        rx,
        ry,
        rw,
        rh,
        6.0 * scale,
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
    let (r, g, b) = c.rgb;
    let cols = 4usize;
    let rows = 3usize;
    let bw = rw / cols as f32;
    let bh = rh / rows as f32;
    let total = cols * rows;
    let tick = (c.elapsed_secs * 5.2).floor() as usize;

    // Draw 3 active Arnold/Cycles/V-Ray style `[  ]` bucket corner-bracket workers jumping across the frame!
    for worker in 0..3usize {
        let cell = (tick + worker * 4) % total;
        let gx = cell % cols;
        let gy = cell / cols;
        let bx = rx + gx as f32 * bw + 1.5 * scale;
        let by = ry + gy as f32 * bh + 1.5 * scale;
        let cw = (bw - 3.0 * scale).max(4.0);
        let ch = (bh - 3.0 * scale).max(4.0);
        let arm = (cw.min(ch) * 0.38).max(3.0 * scale);
        let col = match worker {
            0 => Rgba::new(250, 204, 21, (245.0 * op) as u8), // Gold primary bucket
            1 => Rgba::new(56, 189, 248, (235.0 * op) as u8), // Cyan bucket
            _ => Rgba::new(255, 255, 255, (225.0 * op) as u8), // White bucket
        };
        let th = 1.8 * scale;
        // 4 crisp corner brackets `[  ]`
        // Top-left
        canvas.draw_line(bx, by, bx + arm, by, th, col);
        canvas.draw_line(bx, by, bx, by + arm, th, col);
        // Top-right
        canvas.draw_line(bx + cw - arm, by, bx + cw, by, th, col);
        canvas.draw_line(bx + cw, by, bx + cw, by + arm, th, col);
        // Bottom-left
        canvas.draw_line(bx, by + ch, bx + arm, by + ch, th, col);
        canvas.draw_line(bx, by + ch - arm, bx, by + ch, th, col);
        // Bottom-right
        canvas.draw_line(bx + cw - arm, by + ch, bx + cw, by + ch, th, col);
        canvas.draw_line(bx + cw, by + ch - arm, bx + cw, by + ch, th, col);
    }

    // Crisp horizontal raytrace scanline sweeping down the render frame
    let sweep = (c.elapsed_secs * 0.72).fract();
    let sy = ry + 3.0 * scale + sweep * (rh - 6.0 * scale);
    canvas.draw_line(
        rx + 2.0 * scale,
        sy,
        rx + rw - 2.0 * scale,
        sy,
        1.8 * scale,
        Rgba::new(224, 246, 255, (220.0 * op) as u8),
    );
    // Subtle link from companion to render viewport
    canvas.draw_dashed_line(
        node.cx
            + if rx > node.cx {
                node.r * 0.9
            } else {
                -node.r * 0.9
            },
        node.cy,
        if rx > node.cx { rx } else { rx + rw },
        node.cy,
        1.5 * scale,
        3.5 * scale,
        3.5 * scale,
        Rgba::new(r, g, b, (160.0 * op) as u8),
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
    // Dual pulsing fluid/pyro containment rings around companion
    for k in 0..2 {
        let phase = (t * 0.95 + k as f32 * 0.5).fract();
        let rad = node.r * (1.22 + phase * 1.15);
        let alpha = ((1.0 - phase) * 145.0 * op) as u8;
        canvas.stroke_circle(
            node.cx,
            node.cy,
            rad,
            1.8 * scale,
            Rgba::new(r, g, b, alpha),
        );
    }
    // Soft swirling energy core halo
    canvas.stroke_circle(
        node.cx,
        node.cy,
        node.r * 1.38,
        1.3 * scale,
        Rgba::new(20, 184, 166, (125.0 * op) as u8),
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
    let t = c.elapsed_secs;

    // 12 swirling Houdini FLIP/Pyro advection particles spiraling inward & orbiting with velocity trails!
    for k in 0..12usize {
        let kf = k as f32;
        let spiral_phase = (t * 0.55 + kf / 12.0).fract();
        let orb_r = node.r * (1.05 + (1.0 - spiral_phase) * 1.35);
        let ang = t * (2.6 + (k % 3) as f32 * 0.55) + kf * (TAU / 12.0);
        let prev_ang = ang - 0.34;
        let prev_r = orb_r + node.r * 0.14;

        let px = node.cx + ang.cos() * orb_r;
        let py = node.cy + ang.sin() * orb_r * 0.82; // Slight 2.5D perspective tilt!
        let tx = node.cx + prev_ang.cos() * prev_r;
        let ty = node.cy + prev_ang.sin() * prev_r * 0.82;

        let alpha = ((0.30 + 0.70 * (1.0 - (spiral_phase - 0.5).abs() * 1.8).clamp(0.0, 1.0))
            * 235.0
            * op) as u8;
        let col = match k % 3 {
            0 => Rgba::new(r, g, b, alpha),
            1 => Rgba::new(56, 189, 248, alpha),
            _ => Rgba::new(251, 146, 60, alpha), // Pyro / thermal orange spark
        };
        canvas.draw_line(tx, ty, px, py, 2.0 * scale, col.with_alpha_scale(0.65));
        canvas.fill_circle(px, py, (2.6 + (k % 2) as f32 * 1.2) * scale, col);
        canvas.fill_circle(
            px,
            py,
            1.1 * scale,
            Rgba::new(255, 255, 255, (alpha as f32 * 0.85) as u8),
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
    let side = if c.look_dx < -0.15 { -1.0 } else { 1.0 };
    let grid = 4usize;
    let cell = 9.5 * scale;
    let size = cell * grid as f32;
    let bob = (c.elapsed_secs * 2.8).sin() * 2.5 * scale;
    let ox = if side > 0.0 {
        node.cx + node.r * 1.32
    } else {
        node.cx - node.r * 1.32 - size
    };
    let oy = node.cy - size * 0.5 + bob;

    // 4x4 classic UV checkerboard grid
    for gy in 0..grid {
        for gx in 0..grid {
            let even = (gx + gy) % 2 == 0;
            let col = if even {
                Rgba::new(56, 189, 248, (205.0 * op) as u8)
            } else {
                Rgba::new(30, 41, 72, (220.0 * op) as u8)
            };
            canvas.fill_round_rect(
                ox + gx as f32 * cell + 0.5,
                oy + gy as f32 * cell + 0.5,
                cell - 1.0,
                cell - 1.0,
                1.2 * scale,
                col,
            );
        }
    }
    // Highlighted orange UV seam edge + glowing white vertex pins at corners
    canvas.stroke_round_rect(
        ox,
        oy,
        size,
        size,
        2.5 * scale,
        1.8 * scale,
        Rgba::new(249, 115, 22, (240.0 * op) as u8),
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
            2.8 * scale,
            Rgba::new(255, 255, 255, (245.0 * op) as u8),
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
    let orb_r = 16.5 * scale;
    let ox = node.cx + side * (node.r * 1.45 + orb_r * 0.65);
    let oy = node.cy + (c.elapsed_secs * 2.4).sin() * 2.8 * scale;

    // Layered glossy Lookdev material sphere (deep shadow base -> mid diffuse -> orbiting specular + Fresnel rim)
    canvas.fill_circle(
        ox,
        oy,
        orb_r,
        Rgba::new(
            (u16::from(r) / 3) as u8,
            (u16::from(g) / 3) as u8,
            (u16::from(b) / 2) as u8,
            (235.0 * op) as u8,
        ),
    );
    canvas.fill_circle(
        ox - orb_r * 0.14,
        oy - orb_r * 0.14,
        orb_r * 0.78,
        Rgba::new(r, g, b, (220.0 * op) as u8),
    );
    let ang = c.elapsed_secs * 1.8;
    let hx = ox + ang.cos() * orb_r * 0.34 - orb_r * 0.16;
    let hy = oy + ang.sin() * orb_r * 0.24 - orb_r * 0.28;
    canvas.fill_circle(
        hx,
        hy,
        orb_r * 0.32,
        Rgba::new(255, 255, 255, (215.0 * op) as u8),
    );
    canvas.fill_circle(
        hx - 1.5 * scale,
        hy - 1.5 * scale,
        orb_r * 0.14,
        Rgba::new(255, 255, 255, (250.0 * op) as u8),
    );
    let rim = brighten(c.rgb, 2, 3);
    canvas.stroke_circle(
        ox,
        oy,
        orb_r,
        1.8 * scale,
        Rgba::new(rim.0, rim.1, rim.2, (235.0 * op) as u8),
    );
}

fn draw_keyframe_timeline_fg(
    canvas: &mut Canvas<'_>,
    c: &ActiveSwarmCursor,
    node: &CompanionNode,
    scale: f32,
) {
    let op = node.opacity;
    let side = if c.look_dx < -0.15 { -1.0 } else { 1.0 };
    let rail_w = 72.0 * scale;
    let rx0 = if side > 0.0 {
        node.cx + node.r * 1.24
    } else {
        node.cx - node.r * 1.24 - rail_w
    };
    let ry = node.cy + 2.0 * scale;

    // Dark timeline strip backdrop + rail line
    canvas.fill_round_rect(
        rx0 - 4.0 * scale,
        ry - 11.0 * scale,
        rail_w + 8.0 * scale,
        22.0 * scale,
        6.0 * scale,
        Rgba::new(11, 20, 38, (215.0 * op) as u8),
    );
    canvas.draw_line(
        rx0,
        ry,
        rx0 + rail_w,
        ry,
        1.6 * scale,
        Rgba::new(100, 128, 168, (185.0 * op) as u8),
    );

    // Sweeping playhead needle
    let scrub = (c.elapsed_secs * 0.65).fract();
    let px = rx0 + scrub * rail_w;
    canvas.draw_line(
        px,
        ry - 9.0 * scale,
        px,
        ry + 9.0 * scale,
        2.0 * scale,
        Rgba::new(244, 63, 94, (245.0 * op) as u8),
    );

    // 3 classic golden animation diamond keyframes (`◆`) that glow brighter when crossed by playhead!
    for &frac in &[0.16f32, 0.52, 0.84] {
        let kx = rx0 + frac * rail_w;
        let hit = (1.0 - ((scrub - frac).abs() / 0.14)).clamp(0.0, 1.0);
        let d = (4.8 + hit * 2.2) * scale;
        let col = if hit > 0.3 {
            Rgba::new(255, 245, 180, (250.0 * op) as u8)
        } else {
            Rgba::new(250, 204, 21, (235.0 * op) as u8)
        };
        canvas.draw_line(kx, ry - d, kx + d, ry, 2.0 * scale, col);
        canvas.draw_line(kx + d, ry, kx, ry + d, 2.0 * scale, col);
        canvas.draw_line(kx, ry + d, kx - d, ry, 2.0 * scale, col);
        canvas.draw_line(kx - d, ry, kx, ry - d, 2.0 * scale, col);
        canvas.fill_circle(kx, ry, 2.0 * scale, col);
    }
}
