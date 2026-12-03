//! Expressive game/pet-grade interaction & transition VFX for Swarm Companions:
//! - Projected movement trajectory preview & directional chevrons
//! - Agent-colored click laser beam + impact star + concentric shockwave
//! - Elastic drag tether with anchor pin and ghost handle
//! - Press-and-hold radial charge progress ring (0% → 100%)
//! - Kinetic typing keystroke sparks & neon text-box caret beam
//! - External web radar waves & cross-window portal warp ring
//! - Cartoon thought-cloud dots & cozy long-task `zZz` sleep particles

use std::f32::consts::{PI, TAU};

use dcc_cua_protocol::swarm_cursors::{SwarmCursorImpression, SwarmCursorTool, SwarmGoopMood};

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

    // Soft wide outer energy halo
    canvas.draw_line(
        node.cx,
        node.cy,
        end_x,
        end_y,
        (7.8 * scale) * (0.60 + 0.40 * fade),
        Rgba::new(r, g, b, (130.0 * op) as u8),
    );
    // Crisp bright inner laser core
    canvas.draw_line(
        node.cx,
        node.cy,
        end_x,
        end_y,
        (2.6 * scale) * (0.70 + 0.30 * fade),
        Rgba::new(
            r.saturating_add(((u16::from(255 - r) * 2) / 3) as u8),
            g.saturating_add(((u16::from(255 - g) * 2) / 3) as u8),
            b.saturating_add(((u16::from(255 - b) * 2) / 3) as u8),
            (250.0 * op) as u8,
        ),
    );
    // 3 racing plasma nodes along the laser beam
    for k in 0..3 {
        let u = ((t * 2.4 + k as f32 * 0.28).fract() * 0.82 + 0.10) * beam_reach;
        let bx = node.cx + (rx - node.cx) * u;
        let by = node.cy + (ry - node.cy) * u;
        canvas.fill_circle(
            bx,
            by,
            2.8 * scale,
            Rgba::new(255, 255, 255, (235.0 * op) as u8),
        );
    }

    // Impact star + expanding double shockwave right at exact click point
    let ring1 = (5.0 + 20.0 * t) * scale;
    let ring2 = (2.0 + 11.0 * t) * scale;
    canvas.stroke_circle(
        rx,
        ry,
        ring1,
        2.0 * scale,
        Rgba::new(r, g, b, (215.0 * op) as u8),
    );
    canvas.stroke_circle(
        rx,
        ry,
        ring2,
        1.4 * scale,
        Rgba::new(255, 255, 255, (230.0 * op) as u8),
    );
    canvas.fill_circle(
        rx,
        ry,
        (3.6 * fade).max(1.4) * scale,
        Rgba::new(255, 255, 255, (245.0 * op) as u8),
    );
    canvas.draw_four_point_star(
        rx,
        ry,
        (7.0 + 5.0 * t) * scale,
        1.4 * scale,
        Rgba::new(r, g, b, (220.0 * op) as u8),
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
    let radius = (16.0 + 4.0 * progress) * scale;

    // Soft backdrop track ring
    canvas.stroke_circle(
        hx,
        hy,
        radius,
        2.2 * scale,
        Rgba::new(r, g, b, (75.0 * op) as u8),
    );

    // Segmented luminous radial charge arc from -90 deg clockwise to `progress * TAU`
    let steps = ((progress * 28.0).ceil() as usize).clamp(2, 28);
    let total_angle = progress.clamp(0.02, 1.0) * TAU;
    for i in 0..steps {
        let a0 = -PI * 0.5 + (i as f32 / steps as f32) * total_angle;
        let a1 = -PI * 0.5 + ((i + 1) as f32 / steps as f32) * total_angle;
        canvas.draw_line(
            hx + a0.cos() * radius,
            hy + a0.sin() * radius,
            hx + a1.cos() * radius,
            hy + a1.sin() * radius,
            3.0 * scale,
            Rgba::new(r, g, b, (240.0 * op) as u8),
        );
    }
    // Pulsing center press dot
    let pulse = 0.75 + 0.25 * (c.elapsed_secs * 12.0).sin();
    canvas.fill_circle(
        hx,
        hy,
        (4.5 + 2.5 * progress) * scale * pulse,
        Rgba::new(r, g, b, (175.0 * op) as u8),
    );
    canvas.fill_circle(
        hx,
        hy,
        2.4 * scale,
        Rgba::new(255, 255, 255, (240.0 * op) as u8),
    );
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

    // Neon blinking caret right beside the companion (oriented toward look_at if present)
    let side = if c.look_dx < -0.15 { -1.0 } else { 1.0 };
    let caret_x = node.cx + side * (rad * 1.26);
    let caret_y = node.cy;
    let blink = if (c.elapsed_secs * 5.2).sin() > -0.2 {
        1.0
    } else {
        0.35
    };
    // Soft glowing halo behind neon caret
    canvas.fill_round_rect(
        caret_x - 3.6 * scale,
        caret_y - rad * 0.68,
        7.2 * scale,
        rad * 1.36,
        3.2 * scale,
        Rgba::new(r, g, b, (105.0 * blink * op) as u8),
    );
    canvas.fill_round_rect(
        caret_x - 1.6 * scale,
        caret_y - rad * 0.58,
        3.2 * scale,
        rad * 1.16,
        1.5 * scale,
        Rgba::new(255, 255, 255, (245.0 * blink * op) as u8),
    );

    // Target point inside the text box (from look_at or projected 3.4r ahead)
    let [tx, ty] = c.look_at.unwrap_or([node.cx + side * rad * 3.4, node.cy]);
    // Luminous dashed keystroke data beam into the input box
    canvas.draw_dashed_line(
        caret_x,
        caret_y,
        tx,
        ty,
        2.0 * scale,
        5.0 * scale,
        4.5 * scale,
        Rgba::new(r, g, b, (175.0 * op) as u8),
    );
    // Subtle glowing typing cursor bar inside the target field
    canvas.fill_round_rect(
        tx - 1.5 * scale,
        ty - 10.0 * scale,
        3.0 * scale,
        20.0 * scale,
        1.4 * scale,
        Rgba::new(r, g, b, (220.0 * blink * op) as u8),
    );
    canvas.stroke_circle(
        tx,
        ty,
        (7.5 + 3.0 * (c.elapsed_secs * 6.0).sin().abs()) * scale,
        1.5 * scale,
        Rgba::new(r, g, b, (165.0 * op) as u8),
    );

    // 6 vivid floating keycap-spark particles arcing into the text input
    for k in 0..6 {
        let phase = (c.elapsed_secs * 2.8 + k as f32 / 6.0).fract();
        let arc_x = caret_x + (tx - caret_x) * phase;
        let arc_y = caret_y + (ty - caret_y) * phase
            - (phase * PI).sin() * (rad * 0.95 + (k % 3) as f32 * 5.0 * scale)
            + ((k as f32 - 2.5) * 3.2 * scale);
        let sz = ((6.8 - phase * 2.4) * scale).max(2.6 * scale);
        let a = ((1.0 - phase * 0.72) * 245.0 * op) as u8;
        canvas.fill_round_rect(
            arc_x - sz * 0.5,
            arc_y - sz * 0.5,
            sz,
            sz,
            sz * 0.28,
            if k % 2 == 0 {
                Rgba::new(r, g, b, a)
            } else {
                Rgba::new(235, 250, 255, a)
            },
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

    // Cartoon sweat/alert droplet when Warn
    if c.mood == SwarmGoopMood::Warn {
        let drop_x = node.cx + rad * 0.88;
        let bob = (c.elapsed_secs * 5.0).sin().abs() * 3.0 * scale;
        let drop_y = node.cy - rad * 0.42 + bob;
        canvas.fill_circle(
            drop_x,
            drop_y,
            3.4 * scale,
            Rgba::new(56, 189, 248, (235.0 * op) as u8),
        );
        canvas.fill_circle(
            drop_x - 1.0 * scale,
            drop_y - 1.2 * scale,
            1.1 * scale,
            Rgba::new(255, 255, 255, (230.0 * op) as u8),
        );
    }

    // Floating cozy thought-cloud trail dots & dreamy pulses during deep long-task wait / Sleep
    let is_deep_wait = c.lifecycle == CursorLifecycle::Waiting && c.deep_wait_secs > 10.0
        || c.signal.as_ref().is_some_and(|s| {
            matches!(
                s.impression,
                SwarmCursorImpression::Sleep | SwarmCursorImpression::Think
            )
        });
    if is_deep_wait {
        for k in 0..3 {
            let phase = (c.elapsed_secs * 0.72 + k as f32 * 0.33).fract();
            let zx = node.cx + rad * (0.55 + phase * 0.75) + (phase * TAU).sin() * 4.0 * scale;
            let zy = node.cy - rad * (0.85 + phase * 1.15);
            let a = ((1.0 - phase * 0.72) * 240.0 * op) as u8;
            let z_sz = (4.8 + phase * 4.2) * scale;
            // Crisp little floating `Z` glyph drawn in 3 strokes!
            let col = Rgba::new(
                r.saturating_add(((u16::from(255 - r) * 2) / 3) as u8),
                g.saturating_add(((u16::from(255 - g) * 2) / 3) as u8),
                b.saturating_add(((u16::from(255 - b) * 2) / 3) as u8),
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
