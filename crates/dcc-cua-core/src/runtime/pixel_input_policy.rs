use super::*;

pub(super) fn validate_pixel_interrupt(
    started: u64,
    current: u64,
    latched: bool,
) -> ComputerUseResult<()> {
    if latched || dcc_cua_interrupt::interrupt_generation_changed(started, current) {
        return Err(ComputerUseError::new(
            ComputerUseErrorCode::UserInterrupted,
            "pixel input was interrupted before native dispatch",
        )
        .with_details(ComputerUseErrorDetails {
            phase: Some(ComputerUseErrorPhase::PreDispatch),
            action_attempted: Some(false),
            input_sent: Some(ComputerUseInputState::NotSent),
            completion: Some(ComputerUseCompletionState::Known),
            effect_unknown: Some(false),
            blind_retry: Some(false),
            fresh_observation_required: Some(true),
            ..Default::default()
        }));
    }
    Ok(())
}

/// Only one Shift modifier is allowed for a Windows guarded left-button drag;
/// other drag modifier combinations are rejected before any native input.
pub(super) fn guarded_shift_drag_modifier(action: &ComputerUseAction) -> Option<&str> {
    (cfg!(windows)
        && action.action == "drag"
        && action.button.as_deref().unwrap_or("left") == "left"
        && action.modifiers.len() == 1
        && action.modifiers[0].eq_ignore_ascii_case("shift"))
    .then_some("shift")
}

pub(super) fn validate_pixel_action(action: &ComputerUseAction) -> ComputerUseResult<()> {
    let guarded_shift_drag = guarded_shift_drag_modifier(action).is_some();
    let scroll = cfg!(windows) && action.action == "scroll";
    if scroll {
        let axes = (
            action.scroll_x.unwrap_or_default(),
            action.scroll_y.unwrap_or_default(),
        );
        let bounded = matches!(axes,(n,0)|(0,n) if (1..=12).contains(&n.unsigned_abs()));
        if !bounded
            || action.x.is_none()
            || action.y.is_none()
            || action.button.is_some()
            || action.duration_ms.is_some()
            || !action.modifiers.is_empty()
            || !action.keys.is_empty()
            || action
                .scroll_by
                .as_deref()
                .is_some_and(|unit| unit != "line")
        {
            return Err(ComputerUseError::new(
                ComputerUseErrorCode::InvalidAction,
                "pixel scroll requires an observed point and 1..12 unmodified line steps on one axis",
            ));
        }
    }
    let supported = scroll
        || matches!(
            action.action.as_str(),
            "click"
                | "double_click"
                | "right_click"
                | "toggle"
                | "drag"
                | "key_sequence"
                | "keypress"
                | "keyboard_shortcut"
                | "type"
                | "type_chars"
        )
        || cfg!(any(target_os = "linux", target_os = "macos")) && action.action == "move";
    if !supported
        || action.element_index.is_some()
        || action.element_token.is_some()
        || action.input_backend_id.is_some()
        || action
            .delivery_mode
            .as_deref()
            .is_some_and(|mode| mode != "foreground")
        || (action.action != "drag" && !action.path.is_empty())
        || (!scroll
            && (action.scroll_x.is_some()
                || action.scroll_y.is_some()
                || action.scroll_by.is_some()))
        || (action.action != "drag" && action.steps.is_some())
        || (!(action.action == "key_sequence"
            || (cfg!(target_os = "windows")
                && matches!(action.action.as_str(), "type" | "type_chars")))
            && action.delay_ms.is_some_and(|delay| delay != 0))
        || (cfg!(target_os = "windows")
            && matches!(action.action.as_str(), "type" | "type_chars")
            && action.delay_ms.is_some_and(|delay| delay > 200))
    {
        return Err(ComputerUseError::new(
            ComputerUseErrorCode::InvalidAction,
            "pixels_only requires a covered foreground pointer, keypress or text action without semantic selectors or alternate input backends",
        ));
    }
    let click = matches!(
        action.action.as_str(),
        "click" | "double_click" | "right_click" | "toggle"
    );
    let drag = action.action == "drag";
    if drag
        && (action.path.len() < 2
            || action.path.len() > MAX_DRAG_STEPS as usize + 1
            || action.x.is_some()
            || action.y.is_some()
            || !action.keys.is_empty()
            || (!action.modifiers.is_empty() && !guarded_shift_drag)
            || action.text.is_some()
            || action.type_chars_only
            || action
                .duration_ms
                .is_some_and(|duration| duration == 0 || duration > MAX_DRAG_DURATION_MS)
            || action
                .steps
                .is_some_and(|steps| !(1..=MAX_DRAG_STEPS).contains(&steps))
            || (action.path.len() > 2 && action.steps.is_some())
            || action
                .path
                .iter()
                .any(|point| !point.x.is_finite() || !point.y.is_finite()))
    {
        return Err(ComputerUseError::new(
            ComputerUseErrorCode::InvalidAction,
            format!(
                "pixels_only drag accepts 2..={} path points, duration 1..={MAX_DRAG_DURATION_MS} ms, no keys or semantic fields, and on Windows only a single Shift modifier on a left drag; only two-point paths can specify steps",
                MAX_DRAG_STEPS + 1
            ),
        ));
    }
    if click && (action.duration_ms.is_some() || action.x.is_none() || action.y.is_none()) {
        return Err(ComputerUseError::new(
            ComputerUseErrorCode::InvalidAction,
            "pixels_only clicks require screenshot coordinates and do not support held buttons",
        ));
    }
    let movement = action.action == "move";
    if movement
        && (action.x.is_none()
            || action.y.is_none()
            || action.button.is_some()
            || !action.modifiers.is_empty()
            || !action.keys.is_empty()
            || action.duration_ms.is_some())
    {
        return Err(ComputerUseError::new(
            ComputerUseErrorCode::InvalidAction,
            "pixel move requires an unmodified window-local point",
        ));
    }
    if !click
        && !drag
        && !movement
        && !scroll
        && (action.x.is_some() || action.y.is_some() || action.button.is_some())
    {
        return Err(ComputerUseError::new(
            ComputerUseErrorCode::InvalidAction,
            "pixels_only keypress and text actions use the existing exact foreground focus",
        ));
    }
    let text = matches!(action.action.as_str(), "type" | "type_chars");
    if (text
        && (!action.keys.is_empty()
            || !action.modifiers.is_empty()
            || action.duration_ms.is_some()))
        || (!text && (action.text.is_some() || action.type_chars_only))
        || (click && !action.keys.is_empty())
    {
        return Err(ComputerUseError::new(
            ComputerUseErrorCode::InvalidAction,
            "pixel input fields must belong to the requested physical operation",
        ));
    }
    Ok(())
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
pub(super) fn pointer_samples<T>(
    action: &ComputerUseAction,
    point: impl Fn(f64, f64) -> ComputerUseResult<T>,
) -> ComputerUseResult<Vec<T>> {
    let invalid =
        |message: &str| ComputerUseError::new(ComputerUseErrorCode::InvalidAction, message);
    if action.action != "drag" {
        return Ok(vec![point(
            action.x.ok_or_else(|| invalid("missing x"))?,
            action.y.ok_or_else(|| invalid("missing y"))?,
        )?]);
    }
    if let [a, b] = action.path.as_slice() {
        let steps = action.steps.unwrap_or(20);
        return (0..=steps)
            .map(|i| {
                let t = f64::from(i) / f64::from(steps);
                point(a.x + (b.x - a.x) * t, a.y + (b.y - a.y) * t)
            })
            .collect();
    }
    if action.steps.is_some() || !(2..=MAX_DRAG_STEPS as usize + 1).contains(&action.path.len()) {
        return Err(invalid("pixel drag requires a bounded path"));
    }
    action.path.iter().map(|p| point(p.x, p.y)).collect()
}
