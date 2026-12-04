//! Declarative, data-driven custom VFX element renderer (`skin.fx_layers` +
//! `cursor.custom_fx`).
//!
//! Renders all 8 composable [`SwarmElementShape`] primitives × 6 [`SwarmElementMotion`]
//! curves in either `Background` or `Foreground` pass, enabling studios and skin
//! authors to invent brand-new visual states and decorations purely via JSON.

use std::f32::consts::{PI, TAU};

use dcc_cua_protocol::swarm_cursors::{
    SwarmCustomElement, SwarmElementLayer, SwarmElementMotion, SwarmElementShape, SwarmSkinSpec,
    parse_hex_rgb,
};

use super::CompanionNode;
use crate::swarm_cursors::canvas::{Canvas, Rgba};
use crate::swarm_cursors::state::{ActiveSwarmCursor, CursorLifecycle};

/// Render declarative custom FX layers matching `layer` (`Background` or `Foreground`).
pub(super) fn draw_custom_fx_layers(
    canvas: &mut Canvas<'_>,
    c: &ActiveSwarmCursor,
    node: &CompanionNode,
    skin: &SwarmSkinSpec,
    scale: f32,
    layer: SwarmElementLayer,
) {
    let vfx_scale = skin.dynamics.vfx_scale;
    if node.opacity <= 0.01 || vfx_scale <= 0.01 || c.lifecycle == CursorLifecycle::Exiting {
        return;
    }
    let imp = c.signal.as_ref().map(|s| s.impression);

    // 1. Skin-declared conditional FX layers (`skin.fx_layers`)
    for spec in &skin.fx_layers {
        if spec.element.layer == layer && spec.matches(imp, c.mood) {
            draw_element(canvas, c, node, &spec.element, scale * vfx_scale);
        }
    }

    // 2. Live per-event declarative FX elements (`event.custom_fx`)
    for elem in &c.custom_fx {
        if elem.layer == layer {
            draw_element(canvas, c, node, elem, scale * vfx_scale);
        }
    }
}

fn draw_element(
    canvas: &mut Canvas<'_>,
    c: &ActiveSwarmCursor,
    node: &CompanionNode,
    el: &SwarmCustomElement,
    scale: f32,
) {
    let rgb = el.color.as_deref().and_then(parse_hex_rgb).unwrap_or(c.rgb);
    let (r, g, b) = rgb;
    let t = c.elapsed_secs * el.speed;
    let base_r = node.r * el.radius_ratio;
    let cx = node.cx + el.offset[0] * node.r;
    let cy = node.cy + el.offset[1] * node.r;

    let (motion_scale, motion_alpha, phase) = match el.motion {
        SwarmElementMotion::Static => (1.0f32, 1.0f32, 0.0f32),
        SwarmElementMotion::Pulse => {
            let s = 0.5 + 0.5 * t.sin();
            (0.88 + 0.24 * s, 0.55 + 0.45 * s, s)
        }
        SwarmElementMotion::Orbit => (1.0, 0.92, t),
        SwarmElementMotion::Rise => {
            let p = (t * 0.42).fract();
            (1.0, (1.0 - p * 0.82).clamp(0.0, 1.0), p)
        }
        SwarmElementMotion::Sweep => {
            let p = (t * 0.48).fract();
            (1.0, 0.85, p)
        }
        SwarmElementMotion::Flash => {
            let on = if (t * 2.5).sin() > 0.0 { 1.0 } else { 0.22 };
            (1.0 + 0.08 * on, on, on)
        }
    };

    let op = (node.opacity * el.opacity * motion_alpha).clamp(0.0, 1.0);
    let col = Rgba::new(r, g, b, (240.0 * op) as u8);
    let count = usize::from(el.count.max(1));

    match el.shape {
        SwarmElementShape::Ring => {
            let rad = base_r * motion_scale;
            canvas.stroke_circle(cx, cy, rad, 1.8 * scale, col);
        }
        SwarmElementShape::Halo => {
            let rad = base_r * motion_scale;
            canvas.stroke_circle(cx, cy, rad, 4.6 * scale, col.with_alpha_scale(0.32));
            canvas.stroke_circle(cx, cy, rad, 1.6 * scale, col);
        }
        SwarmElementShape::Star => {
            for k in 0..count {
                let kf = k as f32;
                let (px, py, local_a) =
                    element_instance_pos(cx, cy, base_r, el.motion, t, kf, count as f32, scale);
                let sz = (5.5 + 2.5 * motion_scale) * scale;
                canvas.draw_four_point_star(px, py, sz, 1.5 * scale, col.with_alpha_scale(local_a));
            }
        }
        SwarmElementShape::Orbiter => {
            for k in 0..count {
                let kf = k as f32;
                let ang = t + kf * (TAU / count as f32);
                let px = cx + ang.cos() * base_r * motion_scale;
                let py = cy + ang.sin() * base_r * motion_scale * 0.86;
                let dot_r = (3.4 * scale).max(1.8);
                canvas.fill_circle(px, py, dot_r, col);
                canvas.fill_circle(
                    px,
                    py,
                    (dot_r * 0.45).max(1.0),
                    Rgba::new(255, 255, 255, (230.0 * op) as u8),
                );
            }
        }
        SwarmElementShape::SparkBurst => {
            for k in 0..count {
                let kf = k as f32;
                let p = (t * 0.55 + kf / count as f32).fract();
                let (px, py) = if el.motion == SwarmElementMotion::Rise {
                    let spread = (kf - (count as f32 - 1.0) * 0.5) * 9.0 * scale;
                    (
                        cx + spread + (p * TAU).sin() * 3.0 * scale,
                        cy - p * base_r * 1.15,
                    )
                } else {
                    let ang = kf * (TAU / count as f32) + 0.3;
                    let dist = base_r * (0.45 + p * 0.95);
                    (cx + ang.cos() * dist, cy + ang.sin() * dist)
                };
                let sz = ((5.2 - p * 2.4) * scale).max(1.8 * scale);
                let a = (1.0 - p * 0.85).clamp(0.0, 1.0);
                canvas.fill_round_rect(
                    px - sz * 0.5,
                    py - sz * 0.5,
                    sz,
                    sz,
                    sz * 0.25,
                    col.with_alpha_scale(a),
                );
            }
        }
        SwarmElementShape::Scanline => {
            let sweep = if el.motion == SwarmElementMotion::Sweep {
                (phase * 2.0 - 1.0) * base_r * 0.72
            } else {
                t.sin() * base_r * 0.65
            };
            canvas.draw_line(
                cx - base_r * 0.88,
                cy + sweep,
                cx + base_r * 0.88,
                cy + sweep,
                2.0 * scale,
                col,
            );
        }
        SwarmElementShape::BadgeDot => {
            let rad = (5.0 * motion_scale * scale).max(2.5);
            canvas.fill_circle(cx, cy, rad, col);
            canvas.stroke_circle(
                cx,
                cy,
                rad + 2.0 * scale,
                1.2 * scale,
                Rgba::new(255, 255, 255, (210.0 * op) as u8),
            );
        }
        SwarmElementShape::Diamond => {
            for k in 0..count {
                let kf = k as f32;
                let (px, py, local_a) =
                    element_instance_pos(cx, cy, base_r, el.motion, t, kf, count as f32, scale);
                let d = (5.2 * motion_scale * scale).max(2.5);
                let dc = col.with_alpha_scale(local_a);
                canvas.draw_line(px, py - d, px + d, py, 1.8 * scale, dc);
                canvas.draw_line(px + d, py, px, py + d, 1.8 * scale, dc);
                canvas.draw_line(px, py + d, px - d, py, 1.8 * scale, dc);
                canvas.draw_line(px - d, py, px, py - d, 1.8 * scale, dc);
                canvas.fill_circle(
                    px,
                    py,
                    (1.8 * scale).max(1.0),
                    Rgba::new(255, 255, 255, (220.0 * op * local_a) as u8),
                );
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn element_instance_pos(
    cx: f32,
    cy: f32,
    base_r: f32,
    motion: SwarmElementMotion,
    t: f32,
    kf: f32,
    total: f32,
    scale: f32,
) -> (f32, f32, f32) {
    match motion {
        SwarmElementMotion::Orbit => {
            let ang = t + kf * (TAU / total);
            (cx + ang.cos() * base_r, cy + ang.sin() * base_r * 0.85, 1.0)
        }
        SwarmElementMotion::Rise => {
            let p = (t * 0.45 + kf / total).fract();
            let x_off =
                ((kf - (total - 1.0) * 0.5) * 11.0 * scale) + (p * PI * 2.0).sin() * 3.0 * scale;
            (
                cx + x_off,
                cy - p * base_r * 1.35,
                (1.0 - p * 0.85).clamp(0.0, 1.0),
            )
        }
        _ => {
            let ang = kf * (TAU / total) - PI * 0.5;
            (cx + ang.cos() * base_r, cy + ang.sin() * base_r, 1.0)
        }
    }
}
