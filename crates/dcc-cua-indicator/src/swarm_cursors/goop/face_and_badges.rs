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
    let front_bias = if node.body_shape == SwarmBodyShape::VoxySubd && !node.use_custom_sprite {
        r * (node.bevel_depth * 0.44 + c.look_dx * 0.16 * gaze_mul)
    } else {
        0.0
    };
    let gaze_x = node.cx + front_bias + c.look_dx * r * 0.14 * gaze_mul;
    let gaze_y = node.cy + r * 0.03 + c.look_dy * r * 0.14 * gaze_mul;

    let eye_rgb = skin.eye_rgb();
    let blush_rgb = skin.blush_rgb();
    let succ_rgb = skin.success_rgb();
    let warn_rgb = skin.warn_rgb();
    let imp = c.signal.as_ref().map(|s| s.impression);
    let is_permission = imp == Some(SwarmCursorImpression::Permission);
    let is_alert = c.mood == SwarmGoopMood::Warn
        || matches!(
            imp,
            Some(
                SwarmCursorImpression::Warn
                    | SwarmCursorImpression::Permission
                    | SwarmCursorImpression::Glitch
            )
        );
    let is_sleepy = matches!(
        imp,
        Some(SwarmCursorImpression::Wait | SwarmCursorImpression::Sleep)
    ) || c.lifecycle == super::CursorLifecycle::Waiting;

    // Luminous emissive eye tint inside the dark obsidian glass visor
    let glow_rgb = if is_permission {
        (255u8, 107u8, 107u8)
    } else if is_alert {
        warn_rgb
    } else if c.mood == SwarmGoopMood::Happy {
        (167u8, 243u8, 208u8)
    } else {
        (
            c.rgb
                .0
                .saturating_add(((u16::from(255 - c.rgb.0) * 3) / 4) as u8),
            c.rgb
                .1
                .saturating_add(((u16::from(255 - c.rgb.1) * 3) / 4) as u8),
            c.rgb
                .2
                .saturating_add(((u16::from(255 - c.rgb.2) * 3) / 4) as u8),
        )
    };
    let eye_col = Rgba::new(eye_rgb.0, eye_rgb.1, eye_rgb.2, (254.0 * op) as u8);
    let eye_bloom = Rgba::new(glow_rgb.0, glow_rgb.1, glow_rgb.2, (88.0 * op) as u8);
    let visor_bg = Rgba::new(10, 16, 30, (250.0 * op) as u8);

    // Completion badge for Happy/Done mood
    if c.mood == SwarmGoopMood::Happy {
        draw_done_badge(canvas, node, succ_rgb, op, skin.effects.done_badge, scale);
    }

    // Custom PNG sprites bring their own face artwork; skip parametric visor eyes.
    if !node.use_custom_sprite {
        let blink_iv = skin.motion.blink_interval_secs;
        let natural_blink = blink_iv > 0.25
            && c.blink_timer > (blink_iv - 0.16)
            && c.blink_timer < (blink_iv - 0.04);
        let eye_spacing = r * 0.27;
        let is_focused = skin.motion.focused_brows
            && (c.mood == SwarmGoopMood::Work
                || matches!(
                    imp,
                    Some(
                        SwarmCursorImpression::Grab
                            | SwarmCursorImpression::Drag
                            | SwarmCursorImpression::Hold
                            | SwarmCursorImpression::Sculpt
                            | SwarmCursorImpression::Rig
                            | SwarmCursorImpression::Render
                            | SwarmCursorImpression::Sim
                            | SwarmCursorImpression::Extrude
                    )
                ));

        // Subtle warm cheek glow inside lower visor corners when Happy or Shy
        if matches!(c.mood, SwarmGoopMood::Happy | SwarmGoopMood::Shy) {
            let blush = Rgba::new(blush_rgb.0, blush_rgb.1, blush_rgb.2, (105.0 * op) as u8);
            for side in [-1.0f32, 1.0] {
                canvas.fill_round_rect(
                    gaze_x + side * r * 0.42 - r * 0.11,
                    gaze_y + r * 0.20 - r * 0.05,
                    r * 0.22,
                    r * 0.10,
                    r * 0.05,
                    blush,
                );
            }
        }

        if c.mood == SwarmGoopMood::Happy {
            // Crisp glowing upward joy arcs `◠ ◠` inside the dark glass visor
            let arc_w = r * 0.18;
            let arc_h = r * 0.13;
            let thick = (r * 0.11).max(2.2 * scale);
            for side in [-1.0f32, 1.0] {
                let ex = gaze_x + side * eye_spacing;
                let ey = gaze_y + r * 0.03;
                canvas.draw_line(
                    ex - arc_w,
                    ey + arc_h * 0.4,
                    ex,
                    ey - arc_h * 0.65,
                    thick + 2.4 * scale,
                    eye_bloom,
                );
                canvas.draw_line(
                    ex,
                    ey - arc_h * 0.65,
                    ex + arc_w,
                    ey + arc_h * 0.4,
                    thick + 2.4 * scale,
                    eye_bloom,
                );
                canvas.draw_line(
                    ex - arc_w,
                    ey + arc_h * 0.4,
                    ex,
                    ey - arc_h * 0.65,
                    thick,
                    eye_col,
                );
                canvas.draw_line(
                    ex,
                    ey - arc_h * 0.65,
                    ex + arc_w,
                    ey + arc_h * 0.4,
                    thick,
                    eye_col,
                );
            }
        } else if is_alert {
            // Expressive crisp `> <` alert/blocked emissive eyes in amber/crimson!
            let aw = r * 0.16;
            let ah = r * 0.14;
            let thick = (r * 0.10).max(2.0 * scale);
            let alert_col = Rgba::new(glow_rgb.0, glow_rgb.1, glow_rgb.2, (252.0 * op) as u8);
            for side in [-1.0f32, 1.0] {
                let ex = gaze_x + side * eye_spacing;
                let tip_x = ex - side * aw * 0.55;
                let outer_x = ex + side * aw * 0.85;
                canvas.draw_line(
                    outer_x,
                    gaze_y - ah,
                    tip_x,
                    gaze_y,
                    thick + 2.2 * scale,
                    eye_bloom,
                );
                canvas.draw_line(
                    tip_x,
                    gaze_y,
                    outer_x,
                    gaze_y + ah,
                    thick + 2.2 * scale,
                    eye_bloom,
                );
                canvas.draw_line(outer_x, gaze_y - ah, tip_x, gaze_y, thick, alert_col);
                canvas.draw_line(tip_x, gaze_y, outer_x, gaze_y + ah, thick, alert_col);
            }
        } else if c.mood == SwarmGoopMood::Blink || natural_blink {
            let ew = r * 0.24;
            let thick = (r * 0.09).max(1.8 * scale);
            for side in [-1.0f32, 1.0] {
                let ex = gaze_x + side * eye_spacing;
                canvas.draw_line(ex - ew * 0.5, gaze_y, ex + ew * 0.5, gaze_y, thick, eye_col);
            }
        } else if is_sleepy {
            // Calm half-lidded waiting/sleepy emissive eyes (cozy, clear!)
            let ew = (r * 0.27).max(4.4 * scale);
            let eh = (r * 0.18).max(3.0 * scale);
            for side in [-1.0f32, 1.0] {
                let ex = gaze_x + side * eye_spacing;
                let ey = gaze_y + r * 0.05;
                canvas.fill_round_rect(
                    ex - ew * 0.5 - 1.5 * scale,
                    ey - eh * 0.5 - 1.5 * scale,
                    ew + 3.0 * scale,
                    eh + 3.0 * scale,
                    (eh + 3.0 * scale) * 0.5,
                    eye_bloom,
                );
                canvas.fill_round_rect(ex - ew * 0.5, ey - eh * 0.5, ew, eh, eh * 0.5, eye_col);
            }
        } else {
            // Flagship Studio Emissive LED Eyes inside the recessed dark obsidian visor!
            let (ew, eh) = match skin.geometry.eye_style {
                SwarmEyeStyle::VoxelSquare => (
                    (r * 0.25).max(4.5 * scale),
                    (r * if is_focused { 0.34 } else { 0.40 }).max(6.0 * scale),
                ),
                SwarmEyeStyle::Pill => ((r * 0.21).max(3.8 * scale), (r * 0.42).max(6.4 * scale)),
                SwarmEyeStyle::Visor => (
                    (r * 0.24).max(4.2 * scale),
                    (r * if is_focused { 0.30 } else { 0.36 }).max(5.5 * scale),
                ),
            };
            let acc = skin.accent_rgb();
            let look_x = c.look_dx * r * 0.08 * gaze_mul;
            let look_y = c.look_dy * r * 0.07 * gaze_mul;
            for (idx, side) in [-1.0f32, 1.0].iter().enumerate() {
                let ex = gaze_x + side * eye_spacing + look_x;
                let ey = gaze_y + look_y;
                let primary_eye = if skin.geometry.eye_style == SwarmEyeStyle::Visor && idx == 1 {
                    Rgba::new(
                        acc.0
                            .saturating_add(((u16::from(255 - acc.0) * 2) / 3) as u8),
                        acc.1
                            .saturating_add(((u16::from(255 - acc.1) * 2) / 3) as u8),
                        acc.2
                            .saturating_add(((u16::from(255 - acc.2) * 2) / 3) as u8),
                        (254.0 * op) as u8,
                    )
                } else {
                    eye_col
                };
                // Soft emissive halo on the dark glass behind each eye
                canvas.fill_round_rect(
                    ex - ew * 0.5 - 2.0 * scale,
                    ey - eh * 0.5 - 2.0 * scale,
                    ew + 4.0 * scale,
                    eh + 4.0 * scale,
                    (ew + 4.0 * scale) * 0.48,
                    eye_bloom,
                );
                // Crisp luminous eye capsule
                canvas.fill_round_rect(
                    ex - ew * 0.5,
                    ey - eh * 0.5,
                    ew,
                    eh,
                    ew * 0.46,
                    primary_eye,
                );
                // Bright studio catchlight dot at top-left of each emissive eye
                if skin.motion.eye_catchlight {
                    let glint_r = (ew * 0.24).max(1.2 * scale);
                    canvas.fill_circle(
                        ex - ew * 0.16,
                        ey - eh * 0.20,
                        glint_r,
                        Rgba::new(255, 255, 255, (250.0 * op) as u8),
                    );
                }
                // Sleek confident focused eyelid bevel cut when actively working (`╲ ╱`)
                if is_focused {
                    let cut_y = ey - eh * 0.48;
                    canvas.draw_line(
                        ex - ew * 0.56,
                        cut_y + side * r * 0.042,
                        ex + ew * 0.56,
                        cut_y - side * r * 0.042,
                        (r * 0.095).max(2.0 * scale),
                        visor_bg,
                    );
                }
            }
        }
    }

    // Minimal precision status antenna pip on studio cube/hex silhouettes (omit on Nody/Prism/Orb so their crowns stay unobstructed)
    let crown_x = node.cx + front_bias * 0.65;
    let crown_y = node.cy - r * 1.16;
    let supports_antenna_pip = matches!(
        node.body_shape,
        SwarmBodyShape::VoxySubd | SwarmBodyShape::HexieProtocol | SwarmBodyShape::ClassicPointer
    );
    match c.crown {
        SwarmGoopCrown::None
            if supports_antenna_pip && !node.use_custom_sprite && c.dynamics.melt_amount < 0.15 =>
        {
            let pip_rgb = if is_permission {
                (239u8, 68u8, 68u8)
            } else if is_alert {
                warn_rgb
            } else if c.mood == SwarmGoopMood::Happy {
                succ_rgb
            } else if is_sleepy {
                (148u8, 163u8, 184u8)
            } else {
                c.rgb
            };
            let stem_top = node.cy - r * 1.24;
            let stem_bot = node.cy - r * 0.94;
            let orb_r = (r * 0.145).max(3.2 * scale);
            canvas.draw_line(
                crown_x,
                stem_bot,
                crown_x,
                stem_top,
                1.8 * scale,
                Rgba::new(10, 16, 30, (235.0 * op) as u8),
            );
            canvas.fill_circle(
                crown_x,
                stem_top,
                orb_r + 1.3 * scale,
                Rgba::new(10, 16, 30, (235.0 * op) as u8),
            );
            canvas.fill_circle(
                crown_x,
                stem_top,
                orb_r,
                Rgba::new(pip_rgb.0, pip_rgb.1, pip_rgb.2, (250.0 * op) as u8),
            );
            canvas.fill_circle(
                crown_x - orb_r * 0.28,
                stem_top - orb_r * 0.28,
                (orb_r * 0.36).max(1.0),
                Rgba::new(255, 255, 255, (235.0 * op) as u8),
            );
        }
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
