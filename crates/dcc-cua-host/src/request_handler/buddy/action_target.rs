//! Map the admitted action's observed control to companion coordinates.

use agent_buddy_protocol::{CoordSpace, ScreenRect, TargetRef};
use dcc_cua_core::{ComputerUseAction, ComputerUseObservation};
use serde_json::Value;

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
    let Some(observation) = observation.filter(|observed| {
        observed.process_id == pid
            && observed.window_handle == hwnd
            && action.observation_id.as_deref() == Some(observed.observation_id.as_str())
            && observed.width > 0
            && observed.height > 0
            && observed.source_rect[2] > 0
            && observed.source_rect[3] > 0
    }) else {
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
