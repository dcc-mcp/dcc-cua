//! Automatic action-to-companion telemetry bridge.
//!
//! Translates every scoped native `ComputerUseAction` executed by `dcc-cua-core`
//! into expressive, zero-blocking Swarm Companion animations (gaze lock,
//! projected movement route, click laser ray + ripple, elastic drag tether,
//! press-and-hold radial charge, kinetic typing sparks, and scroll waves).
//!
//! Security invariant: NEVER reflects raw `action.text` values into overlay text
//! so secrets, passwords, or private inputs can never leak into on-screen bubbles.

use std::sync::atomic::{AtomicUsize, Ordering};

use dcc_cua_indicator::ControlBanner;
use dcc_cua_protocol::swarm_cursors::{
    SwarmCursorEffect, SwarmCursorEvent, SwarmCursorImpression, SwarmCursorSpace, SwarmCursorTool,
    SwarmGoopMood, SwarmSignalDomain, SwarmSignalSlot,
};

use crate::contracts::{ComputerUseAction, ComputerUseObservation};

static THOUGHT_ROTATION: AtomicUsize = AtomicUsize::new(0);

fn pick_micro_thought(variants: &'static [&'static str]) -> String {
    let idx = THOUGHT_ROTATION.fetch_add(1, Ordering::Relaxed) % variants.len();
    variants[idx].to_owned()
}

pub(super) fn emit_action_companion_event(
    banner: Option<&ControlBanner>,
    agent_name: &str,
    action: &ComputerUseAction,
    observation: &ComputerUseObservation,
) {
    let Some(banner) = banner else {
        return;
    };
    let w = f64::from(observation.width.max(1));
    let h = f64::from(observation.height.max(1));
    let norm =
        |px: f64, py: f64| -> [f64; 2] { [(px / w).clamp(0.02, 0.98), (py / h).clamp(0.02, 0.98)] };

    let target_pt = action.x.zip(action.y).map(|(x, y)| norm(x, y));
    let act = action.action.as_str();
    let is_long_press = matches!(act, "mouse_down" | "hold" | "press_and_hold")
        || (act == "click" && action.duration_ms.unwrap_or(0) >= 250);

    let mut ev = SwarmCursorEvent {
        agent_id: "cua-companion".into(),
        name: Some(agent_name.to_owned()),
        space: SwarmCursorSpace::WindowNormalized,
        x: 0.5,
        y: 0.055,
        dock_anchor: Some([0.5, 0.055]),
        safe_zone_patrol: Some(true),
        ttl_ms: Some(60_000),
        ..SwarmCursorEvent::default()
    };

    if is_long_press {
        let pt = target_pt.unwrap_or([0.5, 0.5]);
        ev.x = (pt[0] - 0.06).clamp(0.06, 0.94);
        ev.y = (pt[1] - 0.06).clamp(0.06, 0.94);
        ev.look_at = Some(pt);
        ev.click_ray_target = Some(pt);
        ev.hold_progress = Some(0.22);
        ev.tool = SwarmCursorTool::Drag;
        ev.mood = Some(SwarmGoopMood::Work);
        ev.verb = Some("Holding".into());
        ev.thought = Some(pick_micro_thought(&[
            "Charging hold…",
            "Pressing steady",
            "Holding target",
        ]));
        ev.signal = Some(SwarmSignalSlot {
            domain: SwarmSignalDomain::Generic,
            impression: SwarmCursorImpression::Hold,
            ..SwarmSignalSlot::default()
        });
    } else if act == "drag" {
        let mut pts: Vec<[f64; 2]> = action.path.iter().map(|p| norm(p.x, p.y)).collect();
        if pts.is_empty()
            && let Some(pt) = target_pt
        {
            pts.push(pt);
        }
        let start = pts.first().copied().unwrap_or([0.45, 0.45]);
        let end = pts.last().copied().unwrap_or(start);
        ev.rubber_band_from = Some(start);
        ev.x = end[0];
        ev.y = end[1];
        ev.look_at = Some(end);
        if pts.len() >= 2 {
            ev.path = pts;
            ev.path_duration_ms = Some(action.duration_ms.unwrap_or(420).clamp(160, 2_500) as u32);
        }
        ev.tool = SwarmCursorTool::Drag;
        ev.mood = Some(SwarmGoopMood::Work);
        ev.verb = Some("Dragging".into());
        ev.thought = Some(pick_micro_thought(&[
            "Sliding into place",
            "Dragging across",
            "Pulling smoothly",
        ]));
        ev.signal = Some(SwarmSignalSlot {
            domain: SwarmSignalDomain::Generic,
            impression: SwarmCursorImpression::Drag,
            ..SwarmSignalSlot::default()
        });
    } else if matches!(
        act,
        "click" | "double_click" | "right_click" | "middle_click"
    ) {
        let pt = target_pt.unwrap_or([0.5, 0.45]);
        // Keep companion gracefully perched near target (or safe zone) and fire a laser ray!
        ev.x = (pt[0] - 0.055).clamp(0.06, 0.94);
        ev.y = (pt[1] - 0.055).clamp(0.06, 0.94);
        ev.look_at = Some(pt);
        ev.click_ray_target = Some(pt);
        ev.tool = SwarmCursorTool::Pointer;
        ev.mood = Some(SwarmGoopMood::Work);
        ev.effect = SwarmCursorEffect::Pulse;
        let (verb, thought) = match (act, action.button.as_deref()) {
            ("double_click", _) => (
                "Double-click",
                pick_micro_thought(&["Double-tapping!", "Opening this up"]),
            ),
            ("right_click", _) | (_, Some("right")) => (
                "Right-click",
                pick_micro_thought(&["Peeking context menu", "Right-clicking here"]),
            ),
            _ => (
                "Click",
                pick_micro_thought(&["Locked on!", "Tapping here", "Hitting that"]),
            ),
        };
        ev.verb = Some(verb.into());
        ev.thought = Some(thought);
        ev.signal = Some(SwarmSignalSlot {
            domain: SwarmSignalDomain::Generic,
            impression: SwarmCursorImpression::Click,
            ..SwarmSignalSlot::default()
        });
    } else if matches!(act, "move" | "mouse_move" | "hover") {
        let pt = target_pt.unwrap_or([0.5, 0.5]);
        ev.x = pt[0];
        ev.y = pt[1];
        ev.look_at = Some(pt);
        if action.path.len() >= 2 {
            ev.path = action.path.iter().map(|p| norm(p.x, p.y)).collect();
            ev.path_duration_ms = Some(action.duration_ms.unwrap_or(360).clamp(120, 2_000) as u32);
        }
        ev.tool = SwarmCursorTool::Pointer;
        ev.mood = Some(SwarmGoopMood::Look);
        ev.verb = Some("Moving".into());
        ev.signal = Some(SwarmSignalSlot {
            domain: SwarmSignalDomain::Generic,
            impression: SwarmCursorImpression::Pointer,
            ..SwarmSignalSlot::default()
        });
    } else if act == "mouse_up" {
        let pt = target_pt.unwrap_or([0.5, 0.5]);
        ev.x = pt[0];
        ev.y = pt[1];
        ev.mood = Some(SwarmGoopMood::Happy);
        ev.effect = SwarmCursorEffect::Pulse;
        ev.verb = Some("Released".into());
        ev.signal = Some(SwarmSignalSlot {
            domain: SwarmSignalDomain::Generic,
            impression: SwarmCursorImpression::Done,
            ..SwarmSignalSlot::default()
        });
    } else if matches!(
        act,
        "type"
            | "type_text"
            | "set_text"
            | "set_value"
            | "key"
            | "press_key"
            | "key_sequence"
            | "keyboard_shortcut"
    ) {
        if let Some(pt) = target_pt {
            ev.x = (pt[0] - 0.05).clamp(0.06, 0.94);
            ev.y = (pt[1] - 0.04).clamp(0.06, 0.94);
            ev.look_at = Some(pt);
        } else {
            ev.x = 0.5;
            ev.y = 0.07;
            ev.latch_anchor = Some([0.5, 0.0]);
        }
        ev.tool = SwarmCursorTool::Type;
        ev.mood = Some(SwarmGoopMood::Work);
        let is_shortcut = !action.keys.is_empty() || !action.modifiers.is_empty();
        if is_shortcut {
            let mut combo: Vec<String> = action.modifiers.iter().take(3).cloned().collect();
            combo.extend(action.keys.iter().take(3).cloned());
            ev.keys = combo;
            ev.effect = SwarmCursorEffect::KeyCombo;
            ev.verb = Some("Shortcut".into());
            ev.thought = Some(pick_micro_thought(&["Firing hotkey!", "Quick combo"]));
        } else {
            ev.effect = SwarmCursorEffect::Pulse;
            ev.verb = Some("Typing".into());
            ev.thought = Some(pick_micro_thought(&[
                "Typing away…",
                "Keying it in…",
                "Composing text…",
            ]));
        }
        ev.signal = Some(SwarmSignalSlot {
            domain: SwarmSignalDomain::Generic,
            impression: SwarmCursorImpression::Type,
            ..SwarmSignalSlot::default()
        });
    } else if act == "scroll" {
        if let Some(pt) = target_pt {
            ev.x = pt[0];
            ev.y = pt[1];
            ev.look_at = Some(pt);
        }
        ev.tool = SwarmCursorTool::Pointer;
        ev.mood = Some(SwarmGoopMood::Work);
        ev.verb = Some("Scrolling".into());
        ev.thought = Some(pick_micro_thought(&[
            "Scanning the view…",
            "Scrolling through",
            "Exploring further",
        ]));
        ev.signal = Some(SwarmSignalSlot {
            domain: SwarmSignalDomain::Generic,
            impression: SwarmCursorImpression::Scroll,
            ..SwarmSignalSlot::default()
        });
    } else {
        return;
    }

    banner.push_companion_event(ev);
}
