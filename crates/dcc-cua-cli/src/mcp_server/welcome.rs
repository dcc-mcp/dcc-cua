//! Bounded startup-screen recovery on an existing closed exact-window task.
use super::*;
#[cfg(any(windows, test))]
mod recognition;
#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub(super) use recognition::Screen;
#[cfg(test)]
mod tests;

impl TaskAuthorizationServer {
    pub(super) async fn prepare_workspace(&mut self, arguments: Value) -> Result<Value, String> {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Input {
            task_id: String,
        }
        let Input { task_id } = serde_json::from_value(arguments)
            .map_err(|e| format!("invalid workspace request: {e}"))?;
        let proposal = self
            .proposals
            .get(&task_id)
            .ok_or(crate::lifetime_diagnostics::TASK_NOT_FOUND)?;
        if proposal.revoked {
            return Err(crate::lifetime_diagnostics::TASK_STOPPED.into());
        }
        if proposal.surface != TaskSurface::Window
            || !proposal
                .allowed_methods
                .iter()
                .any(|v| v == "execute_action")
            || !proposal
                .registration
                .allowed_actions
                .iter()
                .any(|a| matches!(a.action.as_str(), "click" | "keypress"))
        {
            return Ok(json!({"ok":true,"status":"not_interactive","actions":[],"verified":false}));
        }
        #[cfg(not(windows))]
        return Ok(
            json!({"ok":true,"status":"unsupported_platform","actions":[],"verified":false}),
        );
        #[cfg(windows)]
        {
            let TrustedTaskAuthorizationTarget::ExactWindow {
                process_id,
                window_handle,
            } = proposal.registration.target
            else {
                return Err("workspace preparation requires an exact target".into());
            };
            let title = proposal
                .session
                .as_ref()
                .and_then(|s| s.target().get("window_title"))
                .and_then(Value::as_str)
                .unwrap_or_default();
            let Some(app) = windows::application_name(process_id, window_handle) else {
                return Err("native window binding unavailable".into());
            };
            let Some(profile) = supported_profile(&app, title) else {
                return Ok(
                    json!({"ok":true,"status":"unsupported_application","actions":[],"verified":false}),
                );
            };
            // The attested caller retains its own foreground policy. This route
            // observes passively and never activates an arbitrary foreground window.
            self.dismiss_welcome(json!({"task_id":task_id,"profile":profile}))
                .await
        }
    }

    #[cfg(not(windows))]
    pub(super) async fn dismiss_welcome(&mut self, _arguments: Value) -> Result<Value, String> {
        Err("native startup-screen recognition requires Windows OCR".into())
    }

    #[cfg(windows)]
    pub(super) async fn dismiss_welcome(&mut self, arguments: Value) -> Result<Value, String> {
        use base64::{Engine, engine::general_purpose::STANDARD};
        use recognition::{Gesture, next};

        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Input {
            task_id: String,
            profile: String,
        }
        let Input { task_id, profile } = serde_json::from_value(arguments)
            .map_err(|e| format!("invalid welcome request: {e}"))?;
        let policy = dcc_cua_semantic_profiles::builtin_profile(&profile)
            .filter(|p| matches!(p.id.as_str(), "blender" | "maya" | "houdini" | "ue"))
            .ok_or("unsupported welcome profile")?;
        let proposal = self
            .proposals
            .get(&task_id)
            .ok_or(crate::lifetime_diagnostics::TASK_NOT_FOUND)?;
        if proposal.surface != TaskSurface::Window {
            return Err("welcome recovery requires an open window task".into());
        }
        let semantic = proposal.observation_mode == TaskObservationMode::Semantic;
        let TrustedTaskAuthorizationTarget::ExactWindow {
            process_id,
            window_handle,
        } = proposal.registration.target
        else {
            return Err("welcome recovery requires an exact native target".into());
        };
        let _slot = windows::WelcomeSlot::acquire()?;
        let mut actions = Vec::<Value>::new();
        let mut readback_retries = 0;
        let mut original_title = None;
        for _ in 0..5 {
            let state = self
                .welcome_call(&task_id, "get_window_state", json!({}))
                .await?;
            let state = &state["structuredContent"]["state"];
            if state["process_id"] != process_id
                || state["window_handle"] != window_handle
                || state["visible"] != true
                || state["minimized"] != false
            {
                return Err("exact task window must be visible and restored".into());
            }
            let app = windows::application_name(process_id, window_handle)
                .ok_or("native window binding unavailable")?;
            let snapshot = self
                .welcome_call(&task_id, "snapshot", json!({"activate_before":false}))
                .await?;
            let data = &snapshot["structuredContent"];
            let obs = &data["observation"];
            let proof = &obs["capture_provenance"];
            if obs["process_id"] != process_id
                || obs["window_handle"] != window_handle
                || proof["pixels_captured"] != true
                || proof["degraded"] != false
                || proof["whole_desktop_capture"] != false
            {
                return Err("incomplete exact-window capture proof".into());
            }
            let title = obs["window_title"]
                .as_str()
                .or_else(|| {
                    data.pointer("/task_context/target/window_title")
                        .and_then(Value::as_str)
                })
                .ok_or("missing exact-window title")?;
            if !policy.matches_window(&app, title)
                || original_title.as_deref().is_some_and(|old| old != title)
            {
                return Err("bound application or document differs from startup profile".into());
            }
            original_title.get_or_insert_with(|| title.to_owned());
            let observation = data["observation_id"]
                .as_str()
                .ok_or("missing observation fence")?;
            let png = snapshot["content"]
                .as_array()
                .and_then(|v| {
                    v.iter()
                        .find(|b| b["type"] == "image" && b["mimeType"] == "image/png")
                })
                .and_then(|b| b["data"].as_str())
                .ok_or("missing observed PNG")?;
            let bytes = STANDARD.decode(png).map_err(|_| "invalid observed PNG")?;
            let image = tokio::task::spawn_blocking(move || windows::image_text(&bytes))
                .await
                .map_err(|_| "OCR task interrupted")?
                .map_err(|_| "Windows OCR unavailable for this image")?;
            if obs["width"] != image.width || obs["height"] != image.height {
                return Err("OCR geometry differs from observation coordinates".into());
            }
            let decision = image.decide(&policy.id);
            let proposal = self
                .proposals
                .get_mut(&task_id)
                .ok_or(crate::lifetime_diagnostics::TASK_NOT_FOUND)?;
            let pending = proposal.welcome_pending;
            let status = match next(decision, pending, actions.len()) {
                Err("transition_unverified") if !actions.is_empty() && readback_retries < 2 => {
                    readback_retries += 1;
                    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
                    continue;
                }
                Err(status) => {
                    if matches!(status, "dismissed" | "workspace_observed") {
                        proposal.welcome_pending = None;
                    }
                    status
                }
                Ok((screen, gesture)) => {
                    let mut action_params =
                        json!({"observation_id":observation,"capture_after":false});
                    let action = match gesture {
                        Gesture::Click(..) if semantic => {
                            let labels: &[&str] = match screen {
                                Screen::BlenderSetup => &["Continue"],
                                Screen::MayaHome => &["Go to Maya", "转到 Maya"],
                                Screen::HoudiniStart => &["Close"],
                                _ => &[],
                            };
                            let Some(token) = semantic_button(data, labels) else {
                                return Ok(
                                    json!({"ok":true,"status":"requires_operator","verified":false,"actions":actions,"observation_id":observation}),
                                );
                            };
                            action_params["accessibility_state_id"] =
                                data["accessibility_state_id"].clone();
                            json!({"action":"click","element_token":token,"input_kind":"semantic","delivery_mode":"background",
                                "intent":"Dismiss the recognized startup screen"})
                        }
                        Gesture::Click(x, y) => {
                            json!({"action":"click","button":"left","x":x,"y":y,"delivery_mode":"foreground",
                            "input_kind":"raw_input","intent":"Dismiss the recognized startup screen"})
                        }
                        Gesture::TutorialClose => {
                            let Some(token) = semantic_button(data, &["Close this Message"]) else {
                                return Ok(
                                    json!({"ok":true,"status":"requires_operator","verified":false,"actions":actions,"observation_id":observation}),
                                );
                            };
                            action_params["accessibility_state_id"] =
                                data["accessibility_state_id"].clone();
                            json!({"action":"click","element_token":token,"input_kind":"semantic","delivery_mode":"background",
                                "intent":"Close the recognized introductory tutorial"})
                        }
                        Gesture::Escape => {
                            json!({"action":"keypress","keys":["ESC"],"delivery_mode":"foreground",
                            "input_kind":"raw_input","intent":"Dismiss the recognized startup screen"})
                        }
                    };
                    if action["input_kind"] == "raw_input" && state["foreground"] != true {
                        // No dispatch, no consumed gesture. Require a new observation
                        // after the caller obtains the foreground through its own grant.
                        return Ok(json!({
                            "ok":true, "status":"foreground_required", "verified":false,
                            "actions":actions, "observation_id":observation, "input_sent":"not_sent"
                        }));
                    }
                    // Keep uncertain effects fenced across calls on this task. Only a fresh
                    // transition to another recognized screen or workspace releases the guard.
                    proposal.welcome_pending = Some(screen);
                    action_params["action"] = action;
                    let reply = self
                        .welcome_call(&task_id, "execute_action", action_params)
                        .await?;
                    let performed = &reply["structuredContent"];
                    if performed["status"] != "succeeded" {
                        return Err("startup action was not confirmed by the Host".into());
                    }
                    actions.push(json!({"screen":screen.name(),"observation_id":observation,"action_id":performed["action_id"]}));
                    continue;
                }
            };
            return Ok(
                json!({"ok":true,"status":status,"actions":actions,"observation_id":observation,
                "verified":matches!(status,"dismissed"|"workspace_observed")}),
            );
        }
        Err("startup observation budget exhausted".into())
    }

    #[cfg(windows)]
    async fn welcome_call(
        &mut self,
        task: &str,
        method: &str,
        params: Value,
    ) -> Result<Value, String> {
        let result = self
            .task_call(json!({"task_id":task,"method":method,"params":params}))
            .await?;
        if result["isError"] == true {
            return Err(result
                .pointer("/structuredContent/error")
                .and_then(Value::as_str)
                .unwrap_or("scoped startup operation refused")
                .to_owned());
        }
        Ok(result)
    }
}

#[cfg(any(windows, test))]
fn semantic_button<'a>(data: &'a Value, names: &[&str]) -> Option<&'a str> {
    data["accessibility_state_id"]
        .as_str()
        .filter(|id| !id.is_empty())?;
    let mut matching = data
        .pointer("/root/elements")?
        .as_array()?
        .iter()
        .filter(|e| {
            e["role"]
                .as_str()
                .is_some_and(|r| r.eq_ignore_ascii_case("button"))
                && e["name"]
                    .as_str()
                    .is_some_and(|n| names.iter().any(|name| n.eq_ignore_ascii_case(name)))
                && e["enabled"] == true
                && e["offscreen"] != true
        });
    let token = matching.next()?["element_token"].as_str()?;
    (matching.next().is_none() && !token.is_empty()).then_some(token)
}

#[cfg(any(windows, test))]
fn supported_profile(app: &str, title: &str) -> Option<&'static str> {
    ["blender", "maya", "houdini", "ue"].into_iter().find(|id| {
        dcc_cua_semantic_profiles::builtin_profile(id).is_some_and(|p| p.matches_window(app, title))
    })
}
