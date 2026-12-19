//! End-only feedback for admitted native actions. A receipt proves delivery,
//! never the application effect. No event hooks or input text are involved.
use std::num::NonZeroU64;

use dcc_cua_core::{ComputerUseAction, ComputerUseToolResult, ComputerUseToolStatus};
use serde_json::Value;

use super::{HostSession, InteractionGuard, TaskObservationMode, action_target};
use crate::HostAction;

#[derive(Clone, Copy)]
pub(crate) enum FeedbackIntent {
    Pointer,
    Shortcut,
}

impl FeedbackIntent {
    /// Preserve a closed opt-in across HostAction conversion. This never
    /// authorizes input or establishes the active editor/tool context.
    pub(crate) fn authorized(action: &HostAction) -> Option<Self> {
        if action.input_kind != "raw_input"
            || action.delivery_mode.as_deref() != Some("foreground")
            || action.text.is_some()
            || action.secret_handle.is_some()
            || action.type_chars_only
            || action.checked.is_some()
            || action.element_index.is_some()
            || action.element_token.is_some()
            || action.input_backend_id.is_some()
        {
            return None;
        }
        match (action.intent.as_str(), action.action.as_str()) {
            ("navigate" | "non_text_control", "click" | "right_click" | "drag")
                if action.keys.is_empty() && action.modifiers.is_empty() =>
            {
                Some(Self::Pointer)
            }
            ("tool_shortcut" | "non_text_control", "keypress" | "keyboard_shortcut")
                if action.duration_ms.is_none() =>
            {
                Some(Self::Shortcut)
            }
            _ => None,
        }
    }
}

fn shortcut(action: &ComputerUseAction) -> Option<(&'static str, u64)> {
    let mut keys = action
        .modifiers
        .iter()
        .chain(&action.keys)
        .map(String::as_str);
    let first = keys.next()?;
    if first.eq_ignore_ascii_case("ctrl") || first.eq_ignore_ascii_case("control") {
        return (keys.next()?.eq_ignore_ascii_case("shift")
            && keys.next()?.eq_ignore_ascii_case("s")
            && keys.next().is_none())
        .then_some(("delivered.key.tap:ctrl+shift+s", 6));
    }
    if keys.next().is_some() || !action.modifiers.is_empty() {
        return None;
    }
    let anchor = match first {
        "w" | "W" => "delivered.key.tap:w",
        "s" | "S" => "delivered.key.tap:s",
        key if key.eq_ignore_ascii_case("left") => "delivered.key.tap:left",
        key if key.eq_ignore_ascii_case("right") => "delivered.key.tap:right",
        key if key.eq_ignore_ascii_case("up") => "delivered.key.tap:up",
        key if key.eq_ignore_ascii_case("down") => "delivered.key.tap:down",
        _ => return None,
    };
    Some((anchor, 2))
}

fn tool_epoch(host: &HostSession, observation_id: &str) -> Option<NonZeroU64> {
    host.task_authorization_host
        .as_ref()?
        .non_text_tool_epoch(host.task_authorization.as_ref()?, observation_id)
}

pub(super) struct Pending {
    operation: &'static str,
    anchor: &'static str,
    events: Option<u64>,
    tool: Option<(String, NonZeroU64)>,
    instance: [u64; 4],
}

fn native_instance(value: &Value) -> Option<[u64; 4]> {
    let id = [
        value["process_creation_time_100ns"].as_u64()?,
        value["window_thread_id"].as_u64()?,
        value["window_class_hash"].as_u64()?,
        value["owner_window_handle"].as_u64()?,
    ];
    (!id[..3].contains(&0)).then_some(id)
}

impl Pending {
    pub(super) fn bind(
        host: &HostSession,
        action: &ComputerUseAction,
        intent: FeedbackIntent,
    ) -> Option<Self> {
        if host.observation_mode != TaskObservationMode::PixelsOnly || !host.allow_raw_input {
            return None;
        }
        let observed = action_target::matching_observation(
            host.target_process_id,
            host.target_window_handle,
            action,
            host.session.latest_observation(),
        )?;
        let instance = &observed.capture_provenance["native_instance"];
        Self::prepare(action, intent, instance, &observed.observation_id, |id| {
            tool_epoch(host, id)
        })
    }

    fn prepare(
        action: &ComputerUseAction,
        intent: FeedbackIntent,
        instance: &Value,
        observation_id: &str,
        epoch: impl FnOnce(&str) -> Option<NonZeroU64>,
    ) -> Option<Self> {
        let (operation, anchor, events, tool) = match intent {
            FeedbackIntent::Shortcut => {
                let context = epoch(observation_id)?;
                let (anchor, count) = shortcut(action)?;
                (
                    "keypress",
                    anchor,
                    Some(count),
                    Some((observation_id.to_owned(), context)),
                )
            }
            FeedbackIntent::Pointer => {
                let drag = action.action == "drag";
                let default = if action.action == "right_click" {
                    "right"
                } else {
                    "left"
                };
                let anchor = match (drag, action.button.as_deref().unwrap_or(default)) {
                    (false, "left") => "delivered.mouse.tap:left",
                    (false, "middle") => "delivered.mouse.tap:middle",
                    (false, "right") => "delivered.mouse.tap:right",
                    (true, "left") => "delivered.mouse.drag:left",
                    (true, "middle") => "delivered.mouse.drag:middle",
                    (true, "right") => "delivered.mouse.drag:right",
                    _ => return None,
                };
                (
                    if drag { "drag" } else { "click" },
                    anchor,
                    (!drag).then_some(3),
                    None,
                )
            }
        };
        Some(Self {
            operation,
            anchor,
            events,
            tool,
            instance: native_instance(instance)?,
        })
    }

    fn confirmed(&self, target: &agent_buddy_protocol::TargetRef, value: &Value) -> bool {
        let delivery = &value["delivery"];
        let count = delivery["requested_events"].as_u64();
        value["success"] == true
            && value["route"] == "windows_exact_pixel_final_input"
            && target
                .pid
                .is_some_and(|pid| pid != 0 && value["target"]["process_id"] == pid)
            && target
                .hwnd
                .is_some_and(|hwnd| hwnd != 0 && value["target"]["window_handle"] == hwnd)
            && native_instance(&value["native_instance"]) == Some(self.instance)
            && delivery["operation"] == self.operation
            && delivery["mutation_attempted"] == true
            && delivery["delivery_completed"] == true
            && delivery["post_dispatch_validated"] == true
            && count.is_some_and(|n| self.events.map_or(n >= 3, |expected| n == expected))
            && delivery["inserted_events"].as_u64() == count
            && delivery["cleanup_requested_events"] == 0
            && delivery["cleanup_inserted_events"] == 0
    }
}

impl InteractionGuard<'_> {
    pub(crate) fn finish_window_action(
        self,
        host: &HostSession,
        result: Option<&ComputerUseToolResult>,
    ) {
        self.finish_receipt(result, |id| tool_epoch(host, id));
    }

    fn finish_receipt(
        mut self,
        result: Option<&ComputerUseToolResult>,
        epoch: impl FnOnce(&str) -> Option<NonZeroU64>,
    ) {
        let Some(result) = result.filter(|r| r.status == ComputerUseToolStatus::Succeeded) else {
            return self.finish(false);
        };
        if let Some(pending) = self.pending.take() {
            if result.degraded || !pending.confirmed(&self.target, &result.value) {
                return self.finish(false);
            }
            // Losing the tool context withholds the hint without changing
            // the lifecycle of a successfully delivered action.
            if pending
                .tool
                .as_ref()
                .is_none_or(|(id, expected)| epoch(id) == Some(*expected))
            {
                self.target.anchor = Some(pending.anchor.to_owned());
            }
        }
        self.finish(true);
    }
}

#[cfg(test)]
mod tests;
