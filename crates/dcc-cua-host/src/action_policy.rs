use serde_json::{Value, json};

use super::HostAction;

impl HostAction {
    /// Content-free guidance for a hard-denied semantic action.
    ///
    /// Semantic authorization is derived from the observed element's published
    /// `policy_tier`, never from the caller-supplied `authorization_category`.
    /// When that evidence is missing or unknown the action fails closed (ADR
    /// 0017); this helper turns the generic refusal into an actionable one
    /// without echoing any observed text, coordinates or private state.
    pub(super) fn semantic_denial_guidance(
        &self,
        accessibility_root: Option<&Value>,
    ) -> Option<Value> {
        if self.input_kind != "semantic" {
            return None;
        }
        let element = accessibility_root.and_then(|root| self.semantic_element(root));
        let reason = if element.is_none() {
            "the action element_index/element_token is not present in the latest accessibility state"
        } else if element
            .and_then(|element| element["policy_tier"].as_str())
            .is_none()
        {
            "the observed semantic element publishes no closed policy_tier"
        } else {
            "the observed semantic element publishes an unknown policy_tier"
        };
        Some(json!({
            "reason": reason,
            "effective_authorization_category": self.authorization_category(accessibility_root),
            "suggestions": [
                "Browser tasks: click and type with the browser_click and browser_type methods using refs from a fresh browser_snapshot; those are granted by semantic/external_effect and semantic/content_change scopes.",
                "Window tasks: take a fresh accessibility_snapshot and act on an element whose policy_tier is published as task_grant or a reviewable sensitive tier.",
                "Otherwise grant a task-granted raw_input scope and act with exact coordinates from a fresh snapshot; authorization_category alone never sets the action tier."
            ]
        }))
    }

    /// Route-aware policy for the guarded pixels-only Shift + left drag. Only a
    /// bound Windows pixels-only exact-window session can enforce the fenced
    /// Shift hold; desktop and other routes still require confirmation.
    pub(super) fn safety_tier_for_route(
        &self,
        accessibility_root: Option<&Value>,
        observation_mode: Option<crate::TaskObservationMode>,
    ) -> HostActionSafetyTier {
        let pixels_shift_drag = self.is_guarded_shift_left_drag()
            && cfg!(windows)
            && observation_mode == Some(crate::TaskObservationMode::PixelsOnly);
        let keyboard_tier = || {
            if self.input_kind == "raw_input" && self.is_task_granted_keyboard_input() {
                HostActionSafetyTier::TaskGrant
            } else {
                HostActionSafetyTier::ActionConfirmation
            }
        };
        let base_tier = if self.uses_physical_keyboard() && !pixels_shift_drag {
            keyboard_tier()
        } else if self.is_guarded_shift_left_drag()
            && observation_mode != Some(crate::TaskObservationMode::PixelsOnly)
        {
            HostActionSafetyTier::ActionConfirmation
        } else if pixels_shift_drag {
            HostActionSafetyTier::TaskGrant
        } else if self.input_kind == "semantic" {
            accessibility_root
                .and_then(|root| self.semantic_element(root))
                .and_then(|element| element["policy_tier"].as_str())
                .map_or(
                    HostActionSafetyTier::HardDeny,
                    HostActionSafetyTier::from_wire,
                )
        } else if self.input_kind == "raw_input" {
            match self.action.as_str() {
                "move" | "scroll" => HostActionSafetyTier::TaskGrant,
                "click" | "double_click" | "right_click" | "toggle" | "drag"
                    if self.is_task_granted_pointer_input() =>
                {
                    HostActionSafetyTier::TaskGrant
                }
                "type" | "type_chars" if self.is_task_granted_text_input() => {
                    HostActionSafetyTier::TaskGrant
                }
                "click" | "double_click" | "right_click" | "toggle" | "drag" | "type"
                | "type_chars" | "set_text" | "set_value" | "set_checked" => {
                    HostActionSafetyTier::ActionConfirmation
                }
                _ => HostActionSafetyTier::HardDeny,
            }
        } else {
            HostActionSafetyTier::HardDeny
        };
        if self.secret_handle.is_some() && base_tier != HostActionSafetyTier::HardDeny {
            HostActionSafetyTier::ActionConfirmation
        } else {
            base_tier
        }
    }

    pub(super) fn needs_input_turn(&self) -> bool {
        self.input_kind == "raw_input"
            || self.uses_physical_keyboard()
            || self.delivery_mode.as_deref() == Some("foreground")
    }

    /// Background semantic UIA actions do not depend on foreground ownership or
    /// unobscured pixels; keep desktop-ownership and exact-target identity
    /// checks active for every action while applying foreground/overlap gates
    /// only when the action can depend on them.
    pub(super) fn requires_foreground_lease(&self) -> bool {
        self.needs_input_turn() || self.delivery_mode.as_deref() != Some("background")
    }

    /// Coordinate-targeted raw pointer actions undergo per-point occlusion and
    /// pass-through overlay verification (`pointer_route`) inside the core input
    /// fence; skip the coarse whole-window `root_overlap` preflight check for
    /// those actions so pass-through overlays do not cause false rejections
    /// before the point proof runs.
    pub(super) fn uses_exact_pointer_route(&self) -> bool {
        self.input_kind == "raw_input"
            && matches!(
                self.action.as_str(),
                "click" | "double_click" | "right_click" | "toggle" | "move" | "scroll" | "drag"
            )
            && ((self.x.is_some() && self.y.is_some()) || !self.path.is_empty())
    }

    pub(super) fn lease_policy(&self) -> crate::remote_lease::DesktopLeasePolicy {
        let foreground = self.requires_foreground_lease();
        crate::remote_lease::DesktopLeasePolicy {
            check_foreground: foreground,
            check_root_overlap: foreground && !self.uses_exact_pointer_route(),
        }
    }

    fn is_guarded_shift_left_drag(&self) -> bool {
        self.input_kind == "raw_input"
            && self.action == "drag"
            && self.button.as_deref().unwrap_or("left") == "left"
            && self.modifiers.len() == 1
            && self.modifiers[0].eq_ignore_ascii_case("shift")
    }

    pub(super) fn uses_physical_keyboard(&self) -> bool {
        matches!(
            self.action.as_str(),
            "keypress" | "press" | "press_key" | "keyboard_shortcut" | "hotkey"
        ) || !self.keys.is_empty()
            || (!self.modifiers.is_empty() && !self.is_guarded_shift_left_drag())
    }

    fn is_task_granted_text_input(&self) -> bool {
        if self.intent != "ordinary_edit"
            || self.delivery_mode.as_deref() != Some("foreground")
            || self.secret_handle.is_some()
            || self.input_backend_id.is_some()
            || self.element_index.is_some()
            || self.element_token.is_some()
            || self.x.is_some()
            || self.y.is_some()
            || self.button.is_some()
            || self.scroll_x.is_some()
            || self.scroll_y.is_some()
            || self.scroll_by.is_some()
            || !self.path.is_empty()
            || !self.keys.is_empty()
            || !self.modifiers.is_empty()
            || self.duration_ms.is_some()
            || self.delay_ms.is_some_and(|delay| delay > 200)
            || self.checked.is_some()
            || self.steps.is_some()
        {
            return false;
        }
        self.text
            .as_deref()
            .is_some_and(|text| !text.is_empty() && text.encode_utf16().count() <= 4096)
    }

    fn is_task_granted_pointer_input(&self) -> bool {
        if !matches!(self.intent.as_str(), "navigate" | "ordinary_edit")
            || self.delivery_mode.as_deref() != Some("foreground")
            || self.text.is_some()
            || self.secret_handle.is_some()
            || (!self.modifiers.is_empty() && !self.is_guarded_shift_left_drag())
        {
            return false;
        }
        match self.action.as_str() {
            "click" | "double_click" | "right_click" | "toggle" => {
                self.x.is_some() && self.y.is_some() && self.keys.is_empty()
            }
            "drag" => self.path.len() >= 2 && self.keys.is_empty(),
            _ => false,
        }
    }

    fn is_task_granted_keyboard_input(&self) -> bool {
        if !matches!(self.intent.as_str(), "navigate" | "ordinary_edit")
            || self.delivery_mode.as_deref() != Some("foreground")
            || self.text.is_some()
            || self.secret_handle.is_some()
            || self.input_backend_id.is_some()
            || self.element_index.is_some()
            || self.element_token.is_some()
            || self.x.is_some()
            || self.y.is_some()
            || self.button.is_some()
            || self.scroll_x.is_some()
            || self.scroll_y.is_some()
            || self.scroll_by.is_some()
            || !self.path.is_empty()
            || self.keys.is_empty()
            || !self.modifiers.is_empty()
            || self.delay_ms.is_some()
            || self.type_chars_only
            || self.checked.is_some()
            || self.steps.is_some()
        {
            return false;
        }
        if let Some(duration_ms) = self.duration_ms {
            return (1..=10_000).contains(&duration_ms)
                && matches!(self.action.as_str(), "keypress" | "press" | "press_key")
                && self.keys.len() <= 2
                && self.keys.iter().all(|key| is_safe_movement_key(key))
                && self.keys.iter().enumerate().all(|(index, key)| {
                    self.keys[..index]
                        .iter()
                        .all(|previous| !previous.trim().eq_ignore_ascii_case(key.trim()))
                });
        }
        self.keys.len() == 1 && is_safe_unmodified_key(&self.keys[0])
    }
}

fn is_safe_unmodified_key(key: &str) -> bool {
    let normalized = key.trim().to_ascii_uppercase();
    (normalized.len() == 1 && normalized.as_bytes()[0].is_ascii_alphanumeric())
        || matches!(
            normalized.as_str(),
            "ENTER"
                | "RETURN"
                | "TAB"
                | "ESCAPE"
                | "ESC"
                | "SPACE"
                | "UP"
                | "DOWN"
                | "LEFT"
                | "RIGHT"
                | "HOME"
                | "END"
                | "PAGEUP"
                | "PGUP"
                | "PAGEDOWN"
                | "PGDN"
        )
}

fn is_safe_movement_key(key: &str) -> bool {
    matches!(
        key.trim().to_ascii_uppercase().as_str(),
        "W" | "A" | "S" | "D" | "UP" | "DOWN" | "LEFT" | "RIGHT"
    )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum HostActionSafetyTier {
    HardDeny,
    ActionConfirmation,
    PreApproval,
    TaskGrant,
}

impl HostActionSafetyTier {
    fn from_wire(value: &str) -> Self {
        match value {
            "hard_deny" => Self::HardDeny,
            "action_confirmation" => Self::ActionConfirmation,
            "pre_approval" => Self::PreApproval,
            "task_grant" => Self::TaskGrant,
            _ => Self::HardDeny,
        }
    }

    pub(super) const fn wire_label(self) -> &'static str {
        match self {
            Self::HardDeny => "hard_deny",
            Self::ActionConfirmation => "action_confirmation",
            Self::PreApproval => "pre_approval",
            Self::TaskGrant => "task_grant",
        }
    }

    pub(super) const fn requires_confirmation(self) -> bool {
        matches!(self, Self::ActionConfirmation | Self::PreApproval)
    }

    pub(super) const fn rejection(self) -> Option<(&'static str, &'static str, &'static str)> {
        match self {
            Self::HardDeny => Some((
                "hard_deny",
                "hard_denied",
                "the host policy denies this Computer Use action",
            )),
            _ => None,
        }
    }
}
