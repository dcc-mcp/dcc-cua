use dcc_cua_protocol::swarm_cursors::{
    SwarmBodyShape, SwarmCursorImpression, SwarmDoneBadge, SwarmEyeStyle, SwarmGoopCrown,
    SwarmGoopMood, SwarmSkinSpec,
};

use super::CompanionNode;
use crate::swarm_cursors::canvas::{Canvas, Rgba};
use crate::swarm_cursors::state::ActiveSwarmCursor;

pub(super) fn draw_companion_face_and_crown(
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
                canvas.draw_line(
                    ex - arc_w,
                    ey + arc_h * 0.4,
                    ex,
                    ey - arc_h * 0.6,
                    thick,
                    eye_col,
                );
                canvas.draw_line(
                    ex,
                    ey - arc_h * 0.6,
                    ex + arc_w,
                    ey + arc_h * 0.4,
                    thick,
                    eye_col,
                );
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
            canvas.fill_circle(
                crown_x,
                crown_y,
                cr,
                Rgba::new(11, 31, 69, (225.0 * op) as u8),
            );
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
            canvas.draw_line(
                crown_x - arm,
                crown_y,
                crown_x + arm,
                crown_y,
                1.5 * scale,
                col,
            );
            canvas.draw_line(
                crown_x,
                crown_y - arm,
                crown_x,
                crown_y + arm,
                1.5 * scale,
                col,
            );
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
            canvas.fill_circle(
                crown_x,
                crown_y,
                cr * 1.35,
                Rgba::new(244, 63, 94, (110.0 * op) as u8),
            );
            canvas.fill_circle(
                crown_x,
                crown_y,
                cr,
                Rgba::new(255, 92, 118, (250.0 * op) as u8),
            );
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
            canvas.fill_circle(
                dot_x,
                dot_y,
                orb_r * 1.24,
                Rgba::new(250, 204, 21, (115.0 * op) as u8),
            );
            canvas.fill_circle(
                dot_x,
                dot_y,
                orb_r,
                Rgba::new(245, 158, 11, (255.0 * op) as u8),
            );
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
