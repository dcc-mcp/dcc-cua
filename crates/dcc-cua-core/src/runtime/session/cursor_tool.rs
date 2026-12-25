use super::*;

impl ComputerUseSession {
    /// Control or inspect the visible CUA mouse marker for this session.
    pub async fn cursor_tool(&mut self, name: &str, arguments: Value) -> ComputerUseResult<Value> {
        if !cursor_tool_allowed(name) {
            return Err(ComputerUseError::new(
                ComputerUseErrorCode::InvalidAction,
                format!("cursor tool {name:?} is not exposed by this host"),
            ));
        }
        validate_native_tool_request(name, &arguments)?;
        let object = arguments.as_object().cloned().ok_or_else(|| {
            ComputerUseError::new(
                ComputerUseErrorCode::InvalidAction,
                "cursor tool arguments must be a JSON object",
            )
        })?;
        if object.contains_key("session") {
            return Err(ComputerUseError::new(
                ComputerUseErrorCode::InvalidAction,
                "cursor tool session is host-owned",
            ));
        }
        let moves_cursor = name == "move_cursor";
        if moves_cursor {
            validate_window_cursor_move(&object)?;
        }
        let enabled = match name {
            "set_agent_cursor_enabled" => Some(
                object
                    .get("enabled")
                    .and_then(Value::as_bool)
                    .ok_or_else(|| {
                        ComputerUseError::new(
                            ComputerUseErrorCode::InvalidAction,
                            "set_agent_cursor_enabled requires enabled",
                        )
                    })?,
            ),
            "set_agent_cursor" => object.get("enabled").and_then(Value::as_bool),
            _ => None,
        };
        let (driver_tool, driver_object) = match name {
            "set_agent_cursor_enabled" => ("set_agent_cursor", object),
            "set_agent_cursor_motion" => (
                "set_agent_cursor",
                serde_json::Map::from_iter([("motion".into(), Value::Object(object))]),
            ),
            "set_agent_cursor_theme" => (
                "set_agent_cursor",
                serde_json::Map::from_iter([("theme".into(), Value::Object(object))]),
            ),
            _ => (name, object),
        };
        self.ensure_active()?;
        let input_availability = if moves_cursor {
            self.require_observed_input_available()
        } else {
            Ok(())
        };
        gated_cursor_operation(
            moves_cursor,
            || input_availability,
            || async move {
                let target = if moves_cursor {
                    self.preflight_mutating_bound_tool().await?
                } else {
                    self.revalidate_observed_target().await?
                };
                let result = if moves_cursor {
                    let x = driver_object["x"].as_f64().expect("validated cursor x");
                    let y = driver_object["y"].as_f64().expect("validated cursor y");
                    let [_, _, width, height] = target.bounds;
                    if x >= f64::from(width) || y >= f64::from(height) {
                        return Err(ComputerUseError::new(
                            ComputerUseErrorCode::InvalidAction,
                            "move_cursor coordinates must stay inside the target window",
                        ));
                    }
                    // Driver 0.86.0 retired move_cursor in favor of hover via click(button="none").
                    let hover_args = json!({
                        "pid": target.pid,
                        "window_id": target.window_id,
                        "x": x,
                        "y": y,
                        "button": "none",
                        "delivery_mode": "background",
                    });
                    let result = self
                        .call_mutating_bound_tool_without_refresh("click", hover_args)
                        .await;
                    let result = self.finish_observation_sensitive_attempt(result)?;
                    self.require_observed_target_available().await?;
                    if let Err(error) = self.require_observed_input_available() {
                        return Err(interactive_desktop::mark_post_dispatch_known_error(error));
                    }
                    serde_json::from_str(&result.raw_json).map_err(|error| {
                        ComputerUseError::new(
                            ComputerUseErrorCode::BackendUnavailable,
                            format!("CUA {name} returned invalid JSON: {error}"),
                        )
                    })?
                } else {
                    self.call_bound_tool_value(driver_tool, Value::Object(driver_object))
                        .await?
                };
                if let Some(enabled) = enabled {
                    self.marker.visible = enabled;
                }
                Ok(result)
            },
        )
        .await
    }
}
