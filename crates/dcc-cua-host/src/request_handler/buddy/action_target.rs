//! Map the admitted action's observed control to companion coordinates.

use agent_buddy_protocol::{CoordSpace, InteractionKind, ScreenPoint, ScreenRect, TargetRef};
use dcc_cua_core::{ComputerUseAction, ComputerUseObservation};
use serde_json::Value;

pub(super) fn matching_observation<'a>(
    pid: u32,
    hwnd: u64,
    action: &ComputerUseAction,
    observation: Option<&'a ComputerUseObservation>,
) -> Option<&'a ComputerUseObservation> {
    observation.filter(|observed| {
        observed.process_id == pid
            && observed.window_handle == hwnd
            && action.observation_id.as_deref() == Some(observed.observation_id.as_str())
            && observed.width > 0
            && observed.height > 0
            && observed.source_rect[2] > 0
            && observed.source_rect[3] > 0
    })
}

// A drag carries only its endpoints on the shared wire. Preserve the input
// gesture separately, without sending arbitrary key names or control text.
fn gesture_anchor(action: &ComputerUseAction) -> Option<&'static str> {
    let button = action.button.as_deref().unwrap_or("left");
    let modifier = match action.modifiers.as_slice() {
        [] => "",
        [value] if value.eq_ignore_ascii_case("alt") => "alt",
        [value] if value.eq_ignore_ascii_case("shift") => "shift",
        [value] if value.eq_ignore_ascii_case("ctrl") || value.eq_ignore_ascii_case("control") => {
            "ctrl"
        }
        _ => return None,
    };
    match (action.action.as_str(), modifier, button) {
        ("drag", "", "left") => Some("drag.left"),
        ("drag", "", "middle") => Some("drag.middle"),
        ("drag", "", "right") => Some("drag.right"),
        ("drag", "alt", "left") => Some("drag.alt.left"),
        ("drag", "alt", "middle") => Some("drag.alt.middle"),
        ("drag", "alt", "right") => Some("drag.alt.right"),
        ("drag", "shift", "middle") => Some("drag.shift.middle"),
        ("drag", "ctrl", "middle") => Some("drag.ctrl.middle"),
        ("double_click", "", "left") => Some("click.double"),
        ("scroll", "", _) => Some("wheel"),
        _ => None,
    }
}

/// Only the feedback copy is projected. Native input keeps its observed path
/// and must still pass the original authorization and visibility fences.
pub(crate) fn observed_action_feedback(
    pid: u32,
    hwnd: u64,
    action: &ComputerUseAction,
    root: Option<&Value>,
    observation: Option<&ComputerUseObservation>,
) -> Option<(InteractionKind, TargetRef)> {
    let mut kind = super::interaction_kind_from_action(action);
    let mut target = observed_action_target(pid, hwnd, action, root, observation);
    if let InteractionKind::Drag { from, to } = &mut kind {
        let observed = matching_observation(pid, hwnd, action, observation)?;
        let [left, top, w, h] = observed.source_rect;
        for point in [from, to] {
            let (width, height) = (f64::from(observed.width), f64::from(observed.height));
            if !(0.0..width).contains(&point.x) || !(0.0..height).contains(&point.y) {
                return None;
            }
            *point = ScreenPoint {
                x: f64::from(left) + point.x * f64::from(w) / width,
                y: f64::from(top) + point.y * f64::from(h) / height,
            };
        }
        target.coord_space = Some(CoordSpace::ScreenPhysical);
    }
    if action.delivery_mode.as_deref() == Some("background") {
        if action.action == "click" {
            target.anchor = Some("activate.semantic".to_owned());
        }
    } else if matching_observation(pid, hwnd, action, observation).is_some() {
        target.anchor = gesture_anchor(action).map(str::to_owned);
    }
    Some((kind, target))
}

pub(crate) fn observed_action_target(
    pid: u32,
    hwnd: u64,
    action: &ComputerUseAction,
    root: Option<&Value>,
    observation: Option<&ComputerUseObservation>,
) -> TargetRef {
    let mut target = TargetRef {
        pid: Some(pid),
        hwnd: Some(hwnd),
        ..Default::default()
    };
    let Some(observation) = matching_observation(pid, hwnd, action, observation) else {
        return target;
    };
    let element = root
        .and_then(|value| value["elements"].as_array())
        .and_then(|elements| {
            elements.iter().find(|element| {
                (action.element_index.is_some() || action.element_token.is_some())
                    && action.element_index.is_none_or(|index| {
                        element["element_index"].as_u64() == Some(u64::from(index))
                    })
                    && action
                        .element_token
                        .as_deref()
                        .is_none_or(|token| element["element_token"].as_str() == Some(token))
                    && element["offscreen"] != true
            })
        });
    let pixels = element
        .and_then(|element| {
            let bounds = &element["bounds_observation"];
            Some([
                bounds["x"].as_f64()?,
                bounds["y"].as_f64()?,
                bounds["width"].as_f64()?,
                bounds["height"].as_f64()?,
            ])
        })
        .or_else(|| Some([action.x?, action.y?, 1.0, 1.0]));
    let Some([x, y, width, height]) = pixels.filter(|pixels| {
        pixels.iter().all(|value| value.is_finite())
            && pixels[0] >= 0.0
            && pixels[1] >= 0.0
            && pixels[2] > 0.0
            && pixels[3] > 0.0
            && pixels[0] + pixels[2] <= f64::from(observation.width) + 1.0
            && pixels[1] + pixels[3] <= f64::from(observation.height) + 1.0
    }) else {
        return target;
    };
    let sx = f64::from(observation.source_rect[2]) / f64::from(observation.width);
    let sy = f64::from(observation.source_rect[3]) / f64::from(observation.height);
    target.rect = Some(ScreenRect {
        x: f64::from(observation.source_rect[0]) + x * sx,
        y: f64::from(observation.source_rect[1]) + y * sy,
        width: width * sx,
        height: height * sy,
    });
    target.coord_space = Some(CoordSpace::ScreenPhysical);
    target.element_ref = action.element_token.clone();
    // Captions identify the control, never the entered text or a field value.
    target.label = element
        .filter(|element| element["is_password"] != true)
        .and_then(|element| element["name"].as_str())
        .filter(|name| {
            !name.is_empty() && name.chars().count() <= 80 && !name.chars().any(char::is_control)
        })
        .map(str::to_owned);
    target
}
