//! Expressive game/pet-grade interaction & transition VFX for Swarm Companions:
//! - Projected movement trajectory preview & directional chevrons
//! - Agent-colored click laser beam + impact star + concentric shockwave
//! - Elastic drag tether with anchor pin and ghost handle
//! - Press-and-hold radial charge progress ring (0% → 100%)
//! - Kinetic typing keystroke sparks & neon text-box caret beam
//! - External web radar waves & cross-window portal warp ring
//! - Cartoon thought-cloud dots & cozy long-task `zZz` sleep particles

use std::f32::consts::{PI, TAU};

use dcc_cua_protocol::swarm_cursors::{SwarmCursorImpression, SwarmCursorTool};

use super::CompanionNode;
use crate::swarm_cursors::canvas::{Canvas, Rgba};
use crate::swarm_cursors::state::{
    ActiveSwarmCursor, CLICK_RAY_DURATION_SECS, CursorLifecycle, PORTAL_WARP_DURATION_SECS,
    TYPING_BURST_DURATION_SECS,
};

/// Render background action FX behind the companion body (projected movement route,
/// elastic drag tether, click laser ray, cross-window portal ring, and web radar waves).
pub(super) fn draw_action_background_fx(
    canvas: &mut Canvas<'_>,
    c: &ActiveSwarmCursor,
    node: &CompanionNode,
    scale: f32,
) {
    let op = node.opacity;
    if op <= 0.01 {
        return;
    }
    draw_projected_path_preview(canvas, c, node, scale);
    draw_portal_warp_fx(canvas, c, node, scale);
    draw_web_signal_fx(canvas, c, node, scale);
    draw_drag_tether_fx(canvas, c, node, scale);
    draw_click_laser_ray(canvas, c, node, scale);
}

/// Render foreground action FX over/around the companion body (press-and-hold radial
/// charge arc, kinetic typing keystroke sparks, and cozy long-wait `zZz` / `?` icons).
pub(super) fn draw_action_foreground_fx(
    canvas: &mut Canvas<'_>,
    c: &ActiveSwarmCursor,
    node: &CompanionNode,
    scale: f32,
) {
    let op = node.opacity;
    if op <= 0.01 {
        return;
    }
    draw_press_hold_charge_fx(canvas, c, node, scale);
    draw_typing_kinetic_fx(canvas, c, node, scale);
    draw_long_wait_zzz_and_sweat(canvas, c, node, scale);
}

fn draw_projected_path_preview(
    canvas: &mut Canvas<'_>,
    c: &ActiveSwarmCursor,
    node: &CompanionNode,
    scale: f32,
) {
    if c.lifecycle == CursorLifecycle::Exiting {
        return;
    }
    let (r, g, b) = c.rgb;
    let op = node.opacity;

    // 1. Multi-waypoint future path preview
    if c.path_points.len() >= 2 && c.path_duration > 0.0 && c.path_elapsed < c.path_duration {
        let mut prev = [node.cx, node.cy];
        let segs = c.path_points.len() - 1;
        let frac = (c.path_elapsed / c.path_duration).clamp(0.0, 1.0);
        let next_idx = ((frac * segs as f32).floor() as usize + 1).min(segs);
        for pt in &c.path_points[next_idx..] {
            let nx = pt[0] as f32;
            let ny = pt[1] as f32;
            canvas.draw_dashed_line(
                prev[0],
                prev[1],
                nx,
                ny,
                1.8 * scale,
                4.5 * scale,
                5.5 * scale,
                Rgba::new(r, g, b, (135.0 * op) as u8),
            );
            prev = [nx, ny];
        }
        // Subtle destination target reticle dot
        let goal = c.path_points[segs];
        let gx = goal[0] as f32;
        let gy = goal[1] as f32;
        canvas.stroke_circle(
            gx,
            gy,
            5.5 * scale,
            1.4 * scale,
            Rgba::new(r, g, b, (170.0 * op) as u8),
        );
        canvas.fill_circle(
            gx,
            gy,
            2.2 * scale,
            Rgba::new(255, 255, 255, (210.0 * op) as u8),
        );
        return;
    }

    // 2. Direct spring-glide projected route when moving > 42px toward a new target
    let tx = c.target_x as f32;
    let ty = c.target_y as f32;
    let dist = (tx - node.cx).hypot(ty - node.cy);
    if dist > 42.0 * scale && c.lifecycle == CursorLifecycle::Active {
        let fade = ((dist - 42.0 * scale) / (90.0 * scale)).clamp(0.0, 1.0);
        canvas.draw_dashed_line(
            node.cx,
            node.cy,
            tx,
            ty,
            1.6 * scale,
            4.0 * scale,
            6.0 * scale,
            Rgba::new(r, g, b, (115.0 * fade * op) as u8),
        );
        // Traveling chevron dot midway along route
        let pulse_t = (c.elapsed_secs * 2.4).fract();
        let px = node.cx + (tx - node.cx) * pulse_t;
        let py = node.cy + (ty - node.cy) * pulse_t;
        canvas.fill_circle(
            px,
            py,
            2.6 * scale,
            Rgba::new(255, 255, 255, (185.0 * fade * op) as u8),
        );
        canvas.stroke_circle(
            tx,
            ty,
            5.0 * scale,
            1.3 * scale,
            Rgba::new(r, g, b, (145.0 * fade * op) as u8),
        );
    }
}

fn draw_click_laser_ray(
    canvas: &mut Canvas<'_>,
    c: &ActiveSwarmCursor,
    node: &CompanionNode,
    scale: f32,
) {
    let Some([rx, ry]) = c.click_ray_target else {
        return;
    };
    let t = (c.click_ray_age / CLICK_RAY_DURATION_SECS).clamp(0.0, 1.0);
    if t >= 1.0 {
        return;
    }
    // Hold punchy beam intensity through initial impact before smooth tail fade
    let fade = if t < 0.32 {
        1.0
    } else {
        let u = (t - 0.32) / 0.68;
        (1.0 - u) * (1.0 - u)
    };
    let op = node.opacity * fade;
    let (r, g, b) = c.rgb;

    // Beam shoots smoothly from companion edge to click target in the first 16% of duration
    let beam_reach = (t / 0.16).clamp(0.30, 1.0);
    let end_x = node.cx + (rx - node.cx) * beam_reach;
    let end_y = node.cy + (ry - node.cy) * beam_reach;

    // Crisp precision laser ray (clean soft glow + razor-sharp luminous core + 1 traveling pulse!)
    canvas.draw_line(
        node.cx,
        node.cy,
        end_x,
        end_y,
        (5.0 * scale) * (0.65 + 0.35 * fade),
        Rgba::new(r, g, b, (95.0 * op) as u8),
    );
    canvas.draw_line(
        node.cx,
        node.cy,
        end_x,
        end_y,
        (2.1 * scale) * (0.75 + 0.25 * fade),
        Rgba::new(
            r.saturating_add(((u16::from(255 - r) * 3) / 4) as u8),
            g.saturating_add(((u16::from(255 - g) * 3) / 4) as u8),
            b.saturating_add(((u16::from(255 - b) * 3) / 4) as u8),
            (250.0 * op) as u8,
        ),
    );
    let u = ((t * 2.0).fract() * 0.78 + 0.12) * beam_reach;
    canvas.fill_circle(
        node.cx + (rx - node.cx) * u,
        node.cy + (ry - node.cy) * u,
        2.8 * scale,
        Rgba::new(255, 255, 255, (240.0 * op) as u8),
    );

    // Crisp dark-backed precision target reticle right on click point
    let ring1 = (6.5 + 14.0 * t) * scale;
    canvas.stroke_circle(
        rx,
        ry,
        ring1,
        2.0 * scale,
        Rgba::new(r, g, b, (225.0 * op) as u8),
    );
    canvas.fill_circle(
        rx,
        ry,
        4.4 * scale,
        Rgba::new(10, 16, 30, (210.0 * op) as u8),
    );
    canvas.fill_circle(
        rx,
        ry,
        2.6 * scale,
        Rgba::new(255, 255, 255, (250.0 * op) as u8),
    );
}

fn draw_drag_tether_fx(
    canvas: &mut Canvas<'_>,
    c: &ActiveSwarmCursor,
    node: &CompanionNode,
    scale: f32,
) {
    let is_drag = c.signal.as_ref().is_some_and(|s| {
        matches!(
            s.impression,
            SwarmCursorImpression::Drag | SwarmCursorImpression::Grab
        )
    });
    let Some([ox, oy]) = c.rubber_band_from else {
        return;
    };
    if !is_drag {
        return;
    }
    let (r, g, b) = c.rgb;
    let op = node.opacity;
    let cx = node.cx;
    let cy = node.cy;

    // Thick glowing elastic band + crisp center tension cord
    canvas.draw_line(
        ox,
        oy,
        cx,
        cy,
        4.6 * scale,
        Rgba::new(r, g, b, (75.0 * op) as u8),
    );
    canvas.draw_line(
        ox,
        oy,
        cx,
        cy,
        1.9 * scale,
        Rgba::new(r, g, b, (215.0 * op) as u8),
    );
    // Anchor pin + outer grab ring at origin
    canvas.stroke_circle(
        ox,
        oy,
        7.5 * scale,
        1.6 * scale,
        Rgba::new(r, g, b, (185.0 * op) as u8),
    );
    canvas.fill_circle(ox, oy, 3.8 * scale, Rgba::new(r, g, b, (230.0 * op) as u8));
    canvas.fill_circle(
        ox,
        oy,
        1.8 * scale,
        Rgba::new(255, 255, 255, (245.0 * op) as u8),
    );

    // Mid-span kinetic tension beads sliding toward current drag target
    for k in 0..3 {
        let u = ((c.elapsed_secs * 1.4 + k as f32 * 0.33).fract() * 0.72) + 0.14;
        let bx = ox + (cx - ox) * u;
        let by = oy + (cy - oy) * u;
        canvas.fill_circle(
            bx,
            by,
            2.3 * scale,
            Rgba::new(255, 255, 255, (205.0 * op) as u8),
        );
    }
}

fn draw_press_hold_charge_fx(
    canvas: &mut Canvas<'_>,
    c: &ActiveSwarmCursor,
    node: &CompanionNode,
    scale: f32,
) {
    let Some(progress) = c.hold_progress else {
        return;
    };
    let [hx, hy] = c.hold_target.unwrap_or([node.cx, node.cy]);
    let (r, g, b) = c.rgb;
    let op = node.opacity;
    let dist_from_body = (hx - node.cx).hypot(hy - node.cy);
    let centered_on_body = dist_from_body < node.r * 0.85;
    let [ax, ay] = if centered_on_body {
        [node.cx, node.cy]
    } else {
        [hx, hy]
    };
    // Surround the companion cleanly when no distant target is set so the ring NEVER crosses the face!
    let radius = if centered_on_body {
        node.r * (1.46 + 0.08 * progress)
    } else {
        (17.0 + 2.5 * progress) * scale
    };
    canvas.stroke_circle(
        ax,
        ay,
        radius,
        5.2 * scale,
        Rgba::new(10, 16, 30, (210.0 * op) as u8),
    );
    canvas.stroke_circle(
        ax,
        ay,
        radius,
        2.2 * scale,
        Rgba::new(r, g, b, (70.0 * op) as u8),
    );

    let steps = ((progress * 32.0).ceil() as usize).clamp(2, 32);
    let total_angle = progress.clamp(0.02, 1.0) * TAU;
    for i in 0..steps {
        let a0 = -PI * 0.5 + (i as f32 / steps as f32) * total_angle;
        let a1 = -PI * 0.5 + ((i + 1) as f32 / steps as f32) * total_angle;
        canvas.draw_line(
            ax + a0.cos() * radius,
            ay + a0.sin() * radius,
            ax + a1.cos() * radius,
            ay + a1.sin() * radius,
            3.2 * scale,
            Rgba::new(r, g, b, (248.0 * op) as u8),
        );
    }
    if !centered_on_body {
        canvas.fill_circle(
            ax,
            ay,
            4.2 * scale,
            Rgba::new(10, 16, 30, (215.0 * op) as u8),
        );
        canvas.fill_circle(
            ax,
            ay,
            2.6 * scale,
            Rgba::new(255, 255, 255, (248.0 * op) as u8),
        );
    }
}

fn draw_typing_kinetic_fx(
    canvas: &mut Canvas<'_>,
    c: &ActiveSwarmCursor,
    node: &CompanionNode,
    scale: f32,
) {
    let is_typing = c.tool == SwarmCursorTool::Type
        || c.signal
            .as_ref()
            .is_some_and(|s| s.impression == SwarmCursorImpression::Type)
        || c.typing_burst_age < TYPING_BURST_DURATION_SECS;
    if !is_typing || c.lifecycle == CursorLifecycle::Exiting {
        return;
    }
    let (r, g, b) = c.rgb;
    let op = node.opacity;
    let rad = node.r;
    let side = if c.look_dx < -0.15 { -1.0 } else { 1.0 };
    let caret_x = node.cx + side * (rad * 1.40);
    let caret_y = node.cy;
    let blink = if (c.elapsed_secs * 5.0).sin() > -0.2 {
        1.0
    } else {
        0.30
    };

    // Sleek dark-backed typing badge pill (`|··`) + clean link to target text box (zero confetti!)
    canvas.fill_round_rect(
        caret_x - 7.0 * scale,
        caret_y - 12.0 * scale,
        14.0 * scale,
        24.0 * scale,
        5.0 * scale,
        Rgba::new(10, 16, 30, (225.0 * op) as u8),
    );
    canvas.stroke_round_rect(
        caret_x - 7.0 * scale,
        caret_y - 12.0 * scale,
        14.0 * scale,
        24.0 * scale,
        5.0 * scale,
        1.2 * scale,
        Rgba::new(r, g, b, (175.0 * op) as u8),
    );
    canvas.fill_round_rect(
        caret_x - 1.5 * scale,
        caret_y - 7.5 * scale,
        3.0 * scale,
        15.0 * scale,
        1.4 * scale,
        Rgba::new(255, 255, 255, (250.0 * blink * op) as u8),
    );

    if let Some([tx, ty]) = c.look_at {
        canvas.draw_dashed_line(
            caret_x + side * 7.0 * scale,
            caret_y,
            tx,
            ty,
            1.6 * scale,
            4.5 * scale,
            4.5 * scale,
            Rgba::new(r, g, b, (150.0 * op) as u8),
        );
        canvas.fill_round_rect(
            tx - 1.5 * scale,
            ty - 10.0 * scale,
            3.0 * scale,
            20.0 * scale,
            1.4 * scale,
            Rgba::new(r, g, b, (235.0 * blink * op) as u8),
        );
    }
}

fn draw_web_signal_fx(
    canvas: &mut Canvas<'_>,
    c: &ActiveSwarmCursor,
    node: &CompanionNode,
    scale: f32,
) {
    let is_web = c
        .signal
        .as_ref()
        .is_some_and(|s| s.impression == SwarmCursorImpression::Web);
    if !is_web {
        return;
    }
    let (r, g, b) = c.rgb;
    let op = node.opacity;
    // 2 expanding concentric network radar waves around companion
    for k in 0..2 {
        let phase = (c.elapsed_secs * 1.15 + k as f32 * 0.5).fract();
        let rad = node.r * (1.15 + phase * 1.45);
        let alpha = ((1.0 - phase) * 185.0 * op) as u8;
        canvas.stroke_circle(
            node.cx,
            node.cy,
            rad,
            1.8 * scale,
            Rgba::new(r, g, b, alpha),
        );
    }
}

fn draw_portal_warp_fx(
    canvas: &mut Canvas<'_>,
    c: &ActiveSwarmCursor,
    node: &CompanionNode,
    scale: f32,
) {
    let Some([px, py]) = c.portal_edge_pos else {
        return;
    };
    let t = (c.portal_entry_age / PORTAL_WARP_DURATION_SECS).clamp(0.0, 1.0);
    if t >= 1.0 {
        return;
    }
    let fade = (1.0 - t) * (1.0 - t);
    let op = node.opacity * fade;
    let (r, g, b) = c.rgb;

    // Luminous entry portal ring on the window edge + motion streak to companion
    let ring_r = (node.r * (0.65 + t * 0.95)).max(10.0 * scale);
    canvas.stroke_circle(
        px,
        py,
        ring_r,
        3.0 * scale,
        Rgba::new(r, g, b, (220.0 * op) as u8),
    );
    canvas.stroke_circle(
        px,
        py,
        ring_r * 0.65,
        1.6 * scale,
        Rgba::new(255, 255, 255, (215.0 * op) as u8),
    );
    canvas.draw_line(
        px,
        py,
        node.cx,
        node.cy,
        2.4 * scale,
        Rgba::new(r, g, b, (145.0 * op) as u8),
    );
}

fn draw_long_wait_zzz_and_sweat(
    canvas: &mut Canvas<'_>,
    c: &ActiveSwarmCursor,
    node: &CompanionNode,
    scale: f32,
) {
    let op = node.opacity;
    let rad = node.r;
    let (r, g, b) = c.rgb;

    // Clean, calm 2-glyph ascending `z Z` + subtle breathing halo during deep wait / Sleep
    let is_deep_wait = c.lifecycle == CursorLifecycle::Waiting && c.deep_wait_secs > 10.0
        || c.signal.as_ref().is_some_and(|s| {
            matches!(
                s.impression,
                SwarmCursorImpression::Sleep
                    | SwarmCursorImpression::Think
                    | SwarmCursorImpression::Wait
            )
        });
    if is_deep_wait {
        for k in 0..2 {
            let phase = (c.elapsed_secs * 0.62 + k as f32 * 0.5).fract();
            let zx = node.cx + rad * (0.72 + phase * 0.65);
            let zy = node.cy - rad * (0.95 + phase * 0.95);
            let a = ((1.0 - phase * 0.78) * 240.0 * op) as u8;
            let z_sz = (5.4 + phase * 4.2) * scale;
            let col = Rgba::new(
                r.saturating_add(((u16::from(255 - r) * 3) / 4) as u8),
                g.saturating_add(((u16::from(255 - g) * 3) / 4) as u8),
                b.saturating_add(((u16::from(255 - b) * 3) / 4) as u8),
                a,
            );
            canvas.draw_line(
                zx - z_sz * 0.5,
                zy - z_sz * 0.5,
                zx + z_sz * 0.5,
                zy - z_sz * 0.5,
                2.0 * scale,
                col,
            );
            canvas.draw_line(
                zx + z_sz * 0.5,
                zy - z_sz * 0.5,
                zx - z_sz * 0.5,
                zy + z_sz * 0.5,
                2.0 * scale,
                col,
            );
            canvas.draw_line(
                zx - z_sz * 0.5,
                zy + z_sz * 0.5,
                zx + z_sz * 0.5,
                zy + z_sz * 0.5,
                2.0 * scale,
                col,
            );
        }
    }
}
