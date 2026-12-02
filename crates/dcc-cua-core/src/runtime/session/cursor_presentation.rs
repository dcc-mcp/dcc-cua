use super::*;

fn safe_cursor_label_char(character: char) -> bool {
    !character.is_control()
        && !matches!(
            character,
            '\u{2028}'
                | '\u{2029}'
                | '\u{200e}'
                | '\u{200f}'
                | '\u{202a}'..='\u{202e}'
                | '\u{2066}'..='\u{2069}'
        )
}

pub(super) fn validate_cursor_presentation_label(label: Option<&str>) -> ComputerUseResult<()> {
    if label.is_some_and(|label| {
        label.trim() != label
            || label.is_empty()
            || label.chars().count() > 48
            || label
                .chars()
                .any(|character| !safe_cursor_label_char(character))
    }) {
        return Err(ComputerUseError::new(
            ComputerUseErrorCode::InvalidAction,
            "cursor presentation label must be 1..48 printable characters without surrounding whitespace",
        ));
    }
    Ok(())
}

pub(super) fn ensure_cursor_presentation_enabled(visible: bool) -> ComputerUseResult<()> {
    if visible {
        return Ok(());
    }
    Err(ComputerUseError::new(
        ComputerUseErrorCode::BackendUnavailable,
        "agent cursor is disabled for this exact session",
    ))
}

pub(super) fn cursor_presentation_screen_rect(
    target_bounds: [i32; 4],
    x: f64,
    y: f64,
    width: f64,
    height: f64,
) -> ComputerUseResult<[f64; 4]> {
    if ![x, y, width, height].iter().all(|value| value.is_finite())
        || x < 0.0
        || y < 0.0
        || width <= 0.0
        || height <= 0.0
        || x + width > 1.000_001
        || y + height > 1.000_001
    {
        return Err(ComputerUseError::new(
            ComputerUseErrorCode::InvalidAction,
            "cursor presentation requires normalized x/y/width/height inside the exact target",
        ));
    }
    let [left, top, target_width, target_height] = target_bounds;
    Ok([
        f64::from(left) + x * f64::from(target_width),
        f64::from(top) + y * f64::from(target_height),
        width * f64::from(target_width),
        height * f64::from(target_height),
    ])
}

pub(super) fn cursor_presentation_highlight(screen_rect: [f64; 4]) -> Value {
    #[cfg(windows)]
    {
        json!({
            "kind": "target_glow",
            "rect": screen_rect
        })
    }
    #[cfg(not(windows))]
    {
        let _ = screen_rect;
        json!({
            "kind": "none",
            "unsupported_reason": "upstream cursor move exposes only a point outside Windows"
        })
    }
}

pub(super) fn attach_cursor_presentation_state(
    state: &mut Value,
    agent_name: &str,
    session_id: &str,
    presentation: Option<&Value>,
) {
    if let Some(object) = state.as_object_mut() {
        object.insert("agent_name".into(), json!(agent_name));
        object.insert("session_id".into(), json!(session_id));
        object.insert(
            "presentation".into(),
            presentation.cloned().unwrap_or(Value::Null),
        );
    }
}

impl ComputerUseSession {
    fn cursor_presentation_label(&self, action_label: Option<&str>) -> String {
        action_label
            .map(str::trim)
            .filter(|label| !label.is_empty())
            .map_or_else(
                || self.marker.label.clone(),
                |label| format!("{} · {label}", self.agent_name),
            )
    }

    /// Move only the observer-visible agent cursor to a normalized target
    /// rectangle. This never injects physical input and needs no screenshot.
    pub async fn cursor_presentation(
        &mut self,
        x: f64,
        y: f64,
        width: f64,
        height: f64,
        action_label: Option<&str>,
    ) -> ComputerUseResult<Value> {
        validate_cursor_presentation_label(action_label)?;
        self.ensure_active()?;
        ensure_cursor_presentation_enabled(self.marker.visible)?;
        let target = self.revalidate_observed_target().await?;
        #[cfg(not(windows))]
        let target_width = target.bounds[2];
        #[cfg(not(windows))]
        let target_height = target.bounds[3];
        let screen_rect = cursor_presentation_screen_rect(target.bounds, x, y, width, height)?;
        let cursor_x = screen_rect[0] + screen_rect[2] / 2.0;
        let cursor_y = screen_rect[1] + screen_rect[3] / 2.0;
        let label = self.cursor_presentation_label(action_label);
        let highlight = cursor_presentation_highlight(screen_rect);
        let animation_timed_out;
        #[cfg(windows)]
        {
            dcc_cua_platform_windows::send_overlay_command(
                self.session_id.clone(),
                dcc_cua_platform_windows::WindowsOverlayCommand::PinAbove(target.window_id),
            );
            dcc_cua_platform_windows::send_overlay_command(
                self.session_id.clone(),
                dcc_cua_platform_windows::WindowsOverlayCommand::SetSessionLabel(label.clone()),
            );
            let animated = tokio::time::timeout(
                std::time::Duration::from_millis(CURSOR_GLIDE_MS + 70),
                dcc_cua_platform_windows::animate_cursor_to_target(
                    self.session_id.clone(),
                    cursor_x,
                    cursor_y,
                    Some(screen_rect),
                ),
            )
            .await;
            if animated.is_err() {
                dcc_cua_platform_windows::send_overlay_command(
                    self.session_id.clone(),
                    dcc_cua_platform_windows::WindowsOverlayCommand::SnapTo {
                        x: cursor_x,
                        y: cursor_y,
                        heading: std::f64::consts::FRAC_PI_4,
                    },
                );
            }
            animation_timed_out = animated.is_err();
        }
        #[cfg(not(windows))]
        {
            self.call_bound_tool_value_without_refresh(
                "move_cursor",
                json!({
                    "x": f64::from(target_width) * (x + width / 2.0),
                    "y": f64::from(target_height) * (y + height / 2.0),
                    "target": {
                        "kind": "window",
                        "pid": target.pid,
                        "window_id": target.window_id
                    }
                }),
            )
            .await?;
        }
        #[cfg(not(windows))]
        {
            animation_timed_out = false;
        }
        self.cursor_presentation_sequence = self.cursor_presentation_sequence.saturating_add(1);
        let presentation = json!({
            "sequence": self.cursor_presentation_sequence,
            "success": true,
            "session": self.session_id,
            "agent_name": self.agent_name,
            "cursor": {"x": cursor_x, "y": cursor_y},
            "target_rect": screen_rect,
            "label": label,
            "display_label_updated": cfg!(windows),
            "animation_timed_out": animation_timed_out,
            "highlight": highlight,
            "physical_input_sent": false
        });
        self.last_cursor_presentation = Some(presentation.clone());
        Ok(presentation)
    }
}

#[cfg(test)]
mod tests;
