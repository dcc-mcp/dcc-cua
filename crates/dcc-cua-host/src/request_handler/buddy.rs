//! Non-blocking `dcc-buddy-client` lifecycle, capture-yield, and interaction hooks.
//!
//! When no `dcc-buddy-daemon` is connected (`!buddy.is_connected()`), every
//! helper reduces to an inline atomic load (`< 2 ns`) with zero heap allocation
//! and zero blocking I/O.

use std::time::Duration;

use dcc_buddy_client::BuddyClient;
use dcc_buddy_protocol::{
    BuddyEvent, BuddyRole, BuddyStatus, DEFAULT_QUERY_TIMEOUT_MS, InteractionKind,
    InteractionPhase, OravPhase, ScreenPoint, ScreenRect, TargetRef,
};
use dcc_cua_browser::{BrowserClickRequest, BrowserPointerRequest};
use dcc_cua_core::ComputerUseAction;
use serde_json::Value;

use crate::{HostSession, TaskObservationMode};

pub(crate) fn target_ref_from_window(pid: u32, hwnd: u64, target: Option<&Value>) -> TargetRef {
    let app = target
        .and_then(|value| value.get("app_name").and_then(Value::as_str))
        .filter(|value| !value.trim().is_empty())
        .map(str::to_owned);
    let label = target
        .and_then(|value| value.get("title").and_then(Value::as_str))
        .filter(|value| !value.trim().is_empty())
        .map(str::to_owned);
    let rect = target
        .and_then(|value| value.get("bounds"))
        .and_then(|bounds| serde_json::from_value::<[i32; 4]>(bounds.clone()).ok())
        .map(|[x, y, width, height]| ScreenRect {
            x: f64::from(x),
            y: f64::from(y),
            width: f64::from(width.max(0)),
            height: f64::from(height.max(0)),
        });
    TargetRef {
        pid: (pid != 0).then_some(pid),
        hwnd: (hwnd != 0).then_some(hwnd),
        app,
        rect,
        element_ref: None,
        label,
    }
}

pub(crate) fn host_target_ref(host: &HostSession) -> TargetRef {
    TargetRef {
        pid: (host.target_process_id != 0).then_some(host.target_process_id),
        hwnd: (host.target_window_handle != 0).then_some(host.target_window_handle),
        app: None,
        rect: None,
        element_ref: None,
        label: None,
    }
}

pub(crate) fn clear_trusted_overlay_pid(connection_id: &str) {
    #[cfg(windows)]
    dcc_cua_core::set_connection_trusted_buddy_overlay_pid(connection_id, None);
    #[cfg(not(windows))]
    let _ = connection_id;
}

pub(crate) fn clear_trusted_overlay_pid_if_disconnected(buddy: &BuddyClient, connection_id: &str) {
    if !buddy.is_connected() {
        clear_trusted_overlay_pid(connection_id);
    }
}

fn confirm_trusted_buddy_overlay_pid(buddy: &BuddyClient, connection_id: &str, ok: bool) -> bool {
    if !ok {
        clear_trusted_overlay_pid(connection_id);
        return false;
    }
    let Some(ack) = buddy.ping_default() else {
        clear_trusted_overlay_pid(connection_id);
        return false;
    };
    #[cfg(windows)]
    {
        if ack.pid == 0 {
            clear_trusted_overlay_pid(connection_id);
            return false;
        }
        dcc_cua_core::set_connection_trusted_buddy_overlay_pid(connection_id, Some(ack.pid));
    }
    let _ = (connection_id, ack.pid);
    true
}

pub(crate) fn emit_window_session_start(
    buddy: &BuddyClient,
    connection_id: &str,
    session_id: &str,
    pid: u32,
    hwnd: u64,
    app_name: &str,
    target: &Value,
) -> bool {
    if !buddy.is_connected() {
        clear_trusted_overlay_pid(connection_id);
        return false;
    }
    let target_ref = target_ref_from_window(pid, hwnd, Some(target));
    let label = target_ref
        .label
        .as_deref()
        .or(target_ref.app.as_deref())
        .filter(|s| !s.is_empty())
        .unwrap_or(app_name);
    let ok = buddy.emit_sync(
        BuddyEvent::SessionStart {
            session: session_id.to_owned(),
            role: BuddyRole::Lead,
            parent: None,
            label: format!("CUA: {label}"),
            dcc_type: None,
            target: Some(target_ref),
        },
        Duration::from_millis(DEFAULT_QUERY_TIMEOUT_MS),
    );
    confirm_trusted_buddy_overlay_pid(buddy, connection_id, ok)
}

pub(crate) fn emit_desktop_session_start(
    buddy: &BuddyClient,
    connection_id: &str,
    session_id: &str,
) -> bool {
    if !buddy.is_connected() {
        clear_trusted_overlay_pid(connection_id);
        return false;
    }
    let ok = buddy.emit_sync(
        BuddyEvent::SessionStart {
            session: session_id.to_owned(),
            role: BuddyRole::Lead,
            parent: None,
            label: "CUA: Desktop".to_owned(),
            dcc_type: None,
            target: None,
        },
        Duration::from_millis(DEFAULT_QUERY_TIMEOUT_MS),
    );
    confirm_trusted_buddy_overlay_pid(buddy, connection_id, ok)
}

pub(crate) fn emit_session_end(buddy: &BuddyClient, connection_id: &str, session_id: &str) {
    if !buddy.is_connected() {
        clear_trusted_overlay_pid(connection_id);
        return;
    }
    let _ = buddy.session_end(session_id);
}

/// RAII capture-yield fence: hides companion overlays for up to 15 ms before a
/// `pixels_only` screenshot and restores them immediately when dropped.
pub(crate) struct OverlayYieldGuard<'a> {
    buddy: &'a BuddyClient,
    token: Option<u64>,
}

impl<'a> OverlayYieldGuard<'a> {
    pub(crate) fn yield_if_pixels_only(
        buddy: &'a BuddyClient,
        observation_mode: TaskObservationMode,
        hwnd: u64,
    ) -> Option<Self> {
        if observation_mode != TaskObservationMode::PixelsOnly {
            return None;
        }
        Self::yield_target(buddy, (hwnd != 0).then_some(hwnd))
    }

    pub(crate) fn yield_desktop(buddy: &'a BuddyClient) -> Option<Self> {
        Self::yield_target(buddy, None)
    }

    fn yield_target(buddy: &'a BuddyClient, hwnd: Option<u64>) -> Option<Self> {
        if !buddy.is_connected() {
            return None;
        }
        let ack = buddy.yield_overlay_default(hwnd);
        ack.yielded.then_some(Self {
            buddy,
            token: Some(ack.token),
        })
    }
}

impl Drop for OverlayYieldGuard<'_> {
    fn drop(&mut self) {
        if let Some(token) = self.token.take() {
            let _ = self.buddy.restore_overlay(token);
        }
    }
}

/// RAII snapshot/observe guard: emits `Status(Capture)` + `Orav(Observe)` on
/// start and settles with `Done`/`Failed` when finished or dropped early.
pub(crate) struct ObserveGuard<'a> {
    buddy: &'a BuddyClient,
    session_id: String,
    target: Option<TargetRef>,
    finished: bool,
}

impl<'a> ObserveGuard<'a> {
    pub(crate) fn begin(
        buddy: &'a BuddyClient,
        session_id: &str,
        target: Option<TargetRef>,
    ) -> Option<Self> {
        if !buddy.is_connected() {
            return None;
        }
        let _ = buddy.status(
            session_id,
            BuddyStatus::Capture,
            Some("snapshot"),
            None,
            target.clone(),
        );
        let _ = buddy.orav(session_id, OravPhase::Observe, None, None, target.clone());
        Some(Self {
            buddy,
            session_id: session_id.to_owned(),
            target,
            finished: false,
        })
    }

    pub(crate) fn finish(mut self, ok: bool) {
        self.emit_terminal(ok);
        self.finished = true;
    }

    fn emit_terminal(&self, ok: bool) {
        let status = if ok {
            BuddyStatus::Done
        } else {
            BuddyStatus::Failed
        };
        let _ = self.buddy.orav(
            &self.session_id,
            OravPhase::Observe,
            Some(ok),
            None,
            self.target.clone(),
        );
        let _ = self
            .buddy
            .status(&self.session_id, status, None, None, self.target.clone());
    }
}

impl Drop for ObserveGuard<'_> {
    fn drop(&mut self) {
        if !self.finished {
            self.emit_terminal(false);
        }
    }
}

/// RAII input interaction guard: emits `Interaction(Begin)` before dispatch and
/// `Interaction(End | Cancel)` afterwards.
pub(crate) struct InteractionGuard<'a> {
    buddy: &'a BuddyClient,
    session_id: String,
    kind: InteractionKind,
    target: TargetRef,
    finished: bool,
}

impl<'a> InteractionGuard<'a> {
    pub(crate) fn begin(
        buddy: &'a BuddyClient,
        session_id: &str,
        kind: InteractionKind,
        target: TargetRef,
    ) -> Option<Self> {
        if !buddy.is_connected() {
            return None;
        }
        let _ = buddy.interaction(
            session_id,
            kind.clone(),
            target.clone(),
            InteractionPhase::Begin,
        );
        Some(Self {
            buddy,
            session_id: session_id.to_owned(),
            kind,
            target,
            finished: false,
        })
    }

    pub(crate) fn begin_action(
        buddy: &'a BuddyClient,
        session_id: &str,
        target: TargetRef,
        action: &ComputerUseAction,
    ) -> Option<Self> {
        if !buddy.is_connected() {
            return None;
        }
        Self::begin(
            buddy,
            session_id,
            interaction_kind_from_action(action),
            target,
        )
    }

    pub(crate) fn begin_browser_click(
        buddy: &'a BuddyClient,
        session_id: &str,
        mut target: TargetRef,
        request: &BrowserClickRequest,
    ) -> Option<Self> {
        if !buddy.is_connected() {
            return None;
        }
        target.element_ref = request.element_ref.clone();
        Self::begin(
            buddy,
            session_id,
            InteractionKind::Click {
                button: "left".into(),
            },
            target,
        )
    }

    pub(crate) fn begin_browser_type(
        buddy: &'a BuddyClient,
        session_id: &str,
        mut target: TargetRef,
        element_ref: String,
        text_len: usize,
    ) -> Option<Self> {
        if !buddy.is_connected() {
            return None;
        }
        target.element_ref = Some(element_ref);
        Self::begin(
            buddy,
            session_id,
            InteractionKind::Type { text_len },
            target,
        )
    }

    pub(crate) fn begin_browser_pointer(
        buddy: &'a BuddyClient,
        session_id: &str,
        mut target: TargetRef,
        request: &BrowserPointerRequest,
    ) -> Option<Self> {
        if !buddy.is_connected() {
            return None;
        }
        target.element_ref = request.element_ref.clone();
        let kind = match request.action.as_str() {
            "drag" => InteractionKind::Drag {
                from: ScreenPoint { x: 0.0, y: 0.0 },
                to: ScreenPoint {
                    x: request.delta_x.unwrap_or(0.0),
                    y: request.delta_y.unwrap_or(0.0),
                },
            },
            "scroll" | "wheel" => InteractionKind::Scrub {
                value: request.delta_y.or(request.delta_x).unwrap_or(0.0),
            },
            _ => InteractionKind::Click {
                button: "left".into(),
            },
        };
        Self::begin(buddy, session_id, kind, target)
    }

    pub(crate) fn finish(mut self, ok: bool) {
        let phase = if ok {
            InteractionPhase::End
        } else {
            InteractionPhase::Cancel
        };
        let _ = self.buddy.interaction(
            &self.session_id,
            self.kind.clone(),
            self.target.clone(),
            phase,
        );
        self.finished = true;
    }
}

impl Drop for InteractionGuard<'_> {
    fn drop(&mut self) {
        if !self.finished {
            let _ = self.buddy.interaction(
                &self.session_id,
                self.kind.clone(),
                self.target.clone(),
                InteractionPhase::Cancel,
            );
        }
    }
}

fn interaction_kind_from_action(action: &ComputerUseAction) -> InteractionKind {
    match action.action.as_str() {
        "type" | "type_chars" | "set_text" | "set_value" => InteractionKind::Type {
            text_len: action.text.as_deref().map_or(0, |s| s.chars().count()),
        },
        "keypress" | "keyboard_shortcut" | "key_sequence" => InteractionKind::Type {
            text_len: action.keys.len().max(1),
        },
        "drag" => {
            let from = action
                .path
                .first()
                .map(|p| ScreenPoint { x: p.x, y: p.y })
                .unwrap_or(ScreenPoint {
                    x: action.x.unwrap_or(0.0),
                    y: action.y.unwrap_or(0.0),
                });
            let to = action
                .path
                .last()
                .map(|p| ScreenPoint { x: p.x, y: p.y })
                .unwrap_or(ScreenPoint {
                    x: action.x.unwrap_or(0.0),
                    y: action.y.unwrap_or(0.0),
                });
            InteractionKind::Drag { from, to }
        }
        "scroll" => InteractionKind::Scrub {
            value: f64::from(action.scroll_y.or(action.scroll_x).unwrap_or(0)),
        },
        "long_press" => InteractionKind::LongPress {
            hold_ms: action.duration_ms.unwrap_or(500),
        },
        _ => {
            if let Some(hold_ms) = action.duration_ms.filter(|&ms| ms >= 350) {
                InteractionKind::LongPress { hold_ms }
            } else {
                InteractionKind::Click {
                    button: action.button.clone().unwrap_or_else(|| "left".to_owned()),
                }
            }
        }
    }
}
