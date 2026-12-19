//! Non-blocking `dcc-buddy-client` lifecycle, capture-yield, and interaction hooks.
//!
//! When no `dcc-buddy-daemon` is connected (`!buddy.is_connected()`), every
//! helper reduces to an inline atomic load (`< 2 ns`) with zero heap allocation
//! and zero blocking I/O.

use crate::AgentContext;
use std::borrow::Cow;
use std::time::Duration;

use agent_buddy_client::BuddyClient;
use agent_buddy_protocol::{
    BuddyEvent, BuddyRole, BuddyStatus, DEFAULT_QUERY_TIMEOUT_MS, InteractionKind,
    InteractionPhase, OravPhase, ScreenPoint, ScreenRect, TargetRef,
};
use dcc_cua_browser::{BrowserClickRequest, BrowserPointerRequest};
use dcc_cua_core::ComputerUseAction;
use serde_json::Value;

use crate::{HostSession, TaskObservationMode};

// A Host request may cross await points and share its executor with other agents.
tokio::task_local! {
    pub(crate) static DISPATCHED_FEEDBACK: (BuddyClient, String);
}

#[derive(Clone, Copy)]
enum Delivery {
    Queued,
    Sync,
    Owned,
}

pub(super) fn feedback_connected(client: &BuddyClient) -> bool {
    DISPATCHED_FEEDBACK
        .try_with(|(actor, _)| actor.is_connected())
        .unwrap_or_else(|_| client.is_connected())
}

fn feedback_route<'a>(
    client: &'a BuddyClient,
    session: &str,
    delivery: Delivery,
) -> Option<(Cow<'a, BuddyClient>, String, Delivery)> {
    DISPATCHED_FEEDBACK
        .try_with(|(actor, id)| {
            actor
                .is_connected()
                .then(|| (Cow::Owned(actor.clone()), id.clone(), Delivery::Owned))
        })
        .unwrap_or_else(|_| {
            client
                .is_connected()
                .then(|| (Cow::Borrowed(client), session.to_owned(), delivery))
        })
}

mod action_target;
mod startup;
#[cfg(test)]
pub(crate) use action_target::{observed_action_feedback, observed_action_target};
pub(super) use startup::attach_open_window;

/// Attach to either published v2 endpoint without starting a companion.
/// An explicit endpoint is exclusive: it must not fall through to another
/// user's daemon when the requested service is unavailable.
pub(crate) fn connect() -> BuddyClient {
    if startup::disabled() {
        return BuddyClient::noop();
    }
    let endpoints = companion_endpoints(
        std::env::var("AGENT_BUDDY_ENDPOINT").ok().as_deref(),
        std::env::var("DCC_BUDDY_ENDPOINT").ok().as_deref(),
    );
    for endpoint in endpoints {
        let client = BuddyClient::try_connect_to(agent_buddy_protocol::expand_tilde(&endpoint));
        if client.is_connected() {
            return client;
        }
    }
    BuddyClient::noop()
}

pub(crate) fn companion_endpoints(agent: Option<&str>, legacy: Option<&str>) -> Vec<String> {
    if let Some(endpoint) = agent
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .or_else(|| legacy.map(str::trim).filter(|value| !value.is_empty()))
    {
        return vec![endpoint.to_owned()];
    }
    #[cfg(windows)]
    return vec![
        agent_buddy_protocol::DEFAULT_ENDPOINT.to_owned(),
        r"\\.\pipe\dcc-buddy-v1".to_owned(),
    ];
    #[cfg(not(windows))]
    vec![
        agent_buddy_protocol::DEFAULT_ENDPOINT.to_owned(),
        "~/.dcc-buddy/dcc-buddy-v1.sock".to_owned(),
    ]
}

/// Distinguishes a confirmed CUA session start from the additional overlay-PID
/// probe. A timed-out PID probe must not suppress the matching `SessionEnd`.
#[derive(Debug, Clone, Copy)]
pub(crate) struct SessionStartAck {
    // Separating barrier confirmation from the overlay-PID probe is part of
    // the lifecycle contract; tests assert it, while production only consumes
    // `overlay_pid_confirmed` and the emitted-frame flag on the session struct.
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) session_confirmed: bool,
    pub(crate) overlay_pid_confirmed: bool,
}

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
        ..Default::default()
    }
}

pub(crate) async fn reattach_actor(host: &mut HostSession, client: &BuddyClient, name: &str) {
    if let (Some(actor), Some(target)) = (host.agent_buddy.as_mut(), host.session.target()) {
        let registered = actor.reconnect_window(client, &target, name);
        if !registered
            || host
                .session
                .delegate_upstream_cursor_marker()
                .await
                .is_err()
        {
            actor.finish_inner();
            let _ = host.session.restore_upstream_cursor_marker().await;
        }
    }
}

pub(crate) fn host_target_ref(host: &HostSession) -> TargetRef {
    TargetRef {
        pid: (host.target_process_id != 0).then_some(host.target_process_id),
        hwnd: (host.target_window_handle != 0).then_some(host.target_window_handle),
        ..Default::default()
    }
}

/// Reduce a navigation URL to its HTTP(S) origin so Buddy session snapshots
/// never retain paths, queries or fragments that may carry secrets.
fn navigation_label(value: &str) -> String {
    url::Url::parse(value)
        .ok()
        .filter(|url| matches!(url.scheme(), "http" | "https"))
        .map(|url| url.origin().ascii_serialization())
        .unwrap_or_else(|| "Browser".to_owned())
}

/// Emit a Buddy event either on the fast async queue (Host request path) or on
/// the ordered, barrier-confirmed sync transport (short-lived CLI path). The
/// sync mode is required so `SessionEnd` cannot race ahead of queued frames.
fn emit_event(buddy: &BuddyClient, event: BuddyEvent, delivery: Delivery) {
    let timeout = Duration::from_millis(DEFAULT_QUERY_TIMEOUT_MS);
    match delivery {
        Delivery::Queued => buddy.emit(event),
        Delivery::Sync => buddy.emit_sync(event, timeout),
        Delivery::Owned => buddy.emit_owned_sync(event, timeout),
    };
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
    // A zero PID means the daemon could not attribute the overlay, so the
    // probe is unconfirmed on every platform. Only the trust-scope write is
    // Windows-specific; the confirmation result must not be.
    if ack.pid == 0 {
        clear_trusted_overlay_pid(connection_id);
        return false;
    }
    #[cfg(windows)]
    dcc_cua_core::set_connection_trusted_buddy_overlay_pid(connection_id, Some(ack.pid));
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
    emit_window_session_start_detail(
        buddy,
        connection_id,
        session_id,
        pid,
        hwnd,
        app_name,
        target,
    )
    .overlay_pid_confirmed
}

pub(crate) fn emit_window_session_start_detail(
    buddy: &BuddyClient,
    connection_id: &str,
    session_id: &str,
    pid: u32,
    hwnd: u64,
    app_name: &str,
    target: &Value,
) -> SessionStartAck {
    if !buddy.is_connected() {
        clear_trusted_overlay_pid(connection_id);
        return SessionStartAck {
            session_confirmed: false,
            overlay_pid_confirmed: false,
        };
    }
    let target_ref = target_ref_from_window(pid, hwnd, Some(target));
    let label = target_ref
        .label
        .as_deref()
        .or(target_ref.app.as_deref())
        .filter(|s| !s.is_empty())
        .unwrap_or(app_name)
        .to_owned();
    start_feedback(
        buddy,
        connection_id,
        session_id,
        None,
        label,
        Some(target_ref),
    )
}

fn start_feedback(
    buddy: &BuddyClient,
    connection_id: &str,
    session_id: &str,
    context: Option<&AgentContext>,
    label: String,
    target_ref: Option<TargetRef>,
) -> SessionStartAck {
    let event = BuddyEvent::SessionStart {
        session: session_id.to_owned(),
        role: context.map(|c| c.role).unwrap_or(BuddyRole::Lead),
        parent: context.and_then(|c| c.parent_session_id.clone()),
        label: context.and_then(|c| c.label.clone()).unwrap_or(label),
        dcc_type: None,
        target: target_ref,
    };
    let timeout = Duration::from_millis(DEFAULT_QUERY_TIMEOUT_MS);
    let session_confirmed = if context.is_some() {
        buddy.emit_owned_sync(event, timeout)
    } else {
        buddy.emit_sync(event, timeout)
    };
    let overlay_pid_confirmed =
        confirm_trusted_buddy_overlay_pid(buddy, connection_id, session_confirmed);
    SessionStartAck {
        session_confirmed,
        overlay_pid_confirmed,
    }
}

pub(crate) fn emit_desktop_session_start(
    buddy: &BuddyClient,
    connection_id: &str,
    session_id: &str,
) -> bool {
    emit_desktop_session_start_detail(buddy, connection_id, session_id).overlay_pid_confirmed
}

pub(crate) fn emit_desktop_session_start_detail(
    buddy: &BuddyClient,
    connection_id: &str,
    session_id: &str,
) -> SessionStartAck {
    if !buddy.is_connected() {
        clear_trusted_overlay_pid(connection_id);
        return SessionStartAck {
            session_confirmed: false,
            overlay_pid_confirmed: false,
        };
    }
    let session_confirmed = buddy.emit_sync(
        BuddyEvent::SessionStart {
            session: session_id.to_owned(),
            role: BuddyRole::Lead,
            parent: None,
            label: "Desktop".to_owned(),
            dcc_type: None,
            target: None,
        },
        Duration::from_millis(DEFAULT_QUERY_TIMEOUT_MS),
    );
    let overlay_pid_confirmed =
        confirm_trusted_buddy_overlay_pid(buddy, connection_id, session_confirmed);
    SessionStartAck {
        session_confirmed,
        overlay_pid_confirmed,
    }
}

pub(crate) fn emit_session_end(buddy: &BuddyClient, connection_id: &str, session_id: &str) {
    if !buddy.is_connected() {
        clear_trusted_overlay_pid(connection_id);
        return;
    }
    let _ = buddy.session_end(session_id);
}

/// Publish launch progress without retaining command lines or executable paths.
pub(crate) fn emit_launch_progress(
    buddy: &BuddyClient,
    session: &str,
    label: &str,
    pid: Option<u32>,
    status: BuddyStatus,
    detail: &str,
) {
    if !buddy.is_connected() {
        return;
    }
    let target = pid.map(|pid| TargetRef {
        pid: Some(pid),
        ..Default::default()
    });
    emit_event(
        buddy,
        BuddyEvent::SessionStart {
            session: session.to_owned(),
            role: BuddyRole::Lead,
            parent: None,
            label: label.to_owned(),
            dcc_type: None,
            target: target.clone(),
        },
        Delivery::Sync,
    );
    emit_event(
        buddy,
        BuddyEvent::Status {
            session: session.to_owned(),
            status,
            detail: Some(detail.to_owned()),
            progress: None,
            target,
        },
        Delivery::Sync,
    );
}

/// Report a failed launch and close its companion session without leaking the
/// failure into the request's error payload.
pub(crate) fn emit_launch_failed(
    buddy: &BuddyClient,
    connection_id: &str,
    session_id: &str,
    label: &str,
) {
    emit_launch_progress(
        buddy,
        session_id,
        label,
        None,
        BuddyStatus::Failed,
        "Application launch failed",
    );
    emit_session_end(buddy, connection_id, session_id);
}

/// Wait for the companion to acknowledge a bounded capture yield. Restore
/// on drop. An acknowledgement never substitutes for the native pixel proof.
pub struct OverlayYieldGuard<'a> {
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
        #[cfg(windows)]
        if buddy.is_connected() && dcc_cua_core::buddy_layer_is_already_excluded(hwnd) {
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
        // A busy multi-window presenter can take more than one vsync to
        // hide its last patch. A timeout races the capture with restoration.
        // This is an upper bound on the handshake, never a fixed sleep.
        let ack = buddy.yield_overlay(hwnd, Duration::from_millis(160));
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

/// Report observation intent separately from completion. A control-tree read
/// uses Search (Seek), while requests for pixels use Capture (Scan).
pub struct ObserveGuard<'a> {
    buddy: Cow<'a, BuddyClient>,
    session_id: String,
    target: Option<TargetRef>,
    finished: bool,
    delivery: Delivery,
    phase: OravPhase,
}

impl<'a> ObserveGuard<'a> {
    pub(crate) fn begin(
        buddy: &'a BuddyClient,
        session_id: &str,
        target: Option<TargetRef>,
    ) -> Option<Self> {
        Self::begin_with(buddy, session_id, target, Delivery::Queued)
    }

    fn begin_with(
        buddy: &'a BuddyClient,
        session_id: &str,
        target: Option<TargetRef>,
        delivery: Delivery,
    ) -> Option<Self> {
        Self::begin_kind(
            buddy,
            session_id,
            target,
            delivery,
            OravPhase::Observe,
            BuddyStatus::Capture,
            "snapshot",
        )
    }

    pub(crate) fn begin_semantic(
        buddy: &'a BuddyClient,
        session_id: &str,
        target: Option<TargetRef>,
    ) -> Option<Self> {
        Self::semantic_with(buddy, session_id, target, Delivery::Queued)
    }

    fn semantic_with(
        buddy: &'a BuddyClient,
        session_id: &str,
        target: Option<TargetRef>,
        delivery: Delivery,
    ) -> Option<Self> {
        Self::begin_kind(
            buddy,
            session_id,
            target,
            delivery,
            OravPhase::Observe,
            BuddyStatus::Search,
            "Reading controls",
        )
    }

    pub(crate) fn begin_wait(
        buddy: &'a BuddyClient,
        session_id: &str,
        target: Option<TargetRef>,
    ) -> Option<Self> {
        Self::begin_kind(
            buddy,
            session_id,
            target,
            Delivery::Queued,
            OravPhase::Verify,
            BuddyStatus::Busy,
            "Waiting for application",
        )
    }

    fn begin_kind(
        buddy: &'a BuddyClient,
        session_id: &str,
        target: Option<TargetRef>,
        delivery: Delivery,
        phase: OravPhase,
        status: BuddyStatus,
        detail: &str,
    ) -> Option<Self> {
        let (buddy, session_id, delivery) = feedback_route(buddy, session_id, delivery)?;
        emit_event(
            &buddy,
            BuddyEvent::Status {
                session: session_id.to_owned(),
                status,
                detail: Some(detail.to_owned()),
                progress: None,
                target: target.clone(),
            },
            delivery,
        );
        emit_event(
            &buddy,
            BuddyEvent::Orav {
                session: session_id.to_owned(),
                phase,
                ok: None,
                detail: None,
                target: target.clone(),
            },
            delivery,
        );
        Some(Self {
            buddy,
            session_id,
            target,
            finished: false,
            delivery,
            phase,
        })
    }

    pub fn finish(mut self, ok: bool) {
        self.emit_terminal(ok);
        self.finished = true;
    }

    fn emit_terminal(&self, ok: bool) {
        let status = if ok {
            BuddyStatus::Done
        } else {
            BuddyStatus::Failed
        };
        emit_event(
            &self.buddy,
            BuddyEvent::Orav {
                session: self.session_id.clone(),
                phase: self.phase,
                ok: Some(ok),
                detail: None,
                target: self.target.clone(),
            },
            self.delivery,
        );
        emit_event(
            &self.buddy,
            BuddyEvent::Status {
                session: self.session_id.clone(),
                status,
                detail: None,
                progress: None,
                target: self.target.clone(),
            },
            self.delivery,
        );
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
pub struct InteractionGuard<'a> {
    buddy: Cow<'a, BuddyClient>,
    session_id: String,
    kind: InteractionKind,
    target: TargetRef,
    finished: bool,
    delivery: Delivery,
}

impl<'a> InteractionGuard<'a> {
    pub(crate) fn begin(
        buddy: &'a BuddyClient,
        session_id: &str,
        kind: InteractionKind,
        target: TargetRef,
    ) -> Option<Self> {
        Self::begin_with(buddy, session_id, kind, target, Delivery::Queued)
    }

    fn begin_with(
        buddy: &'a BuddyClient,
        session_id: &str,
        kind: InteractionKind,
        mut target: TargetRef,
        delivery: Delivery,
    ) -> Option<Self> {
        let (buddy, session_id, delivery) = feedback_route(buddy, session_id, delivery)?;
        if let InteractionKind::Type { text_len } = &kind
            && target.rect.is_none()
        {
            target.rect = resolve_focused_typing_rect(target.hwnd, *text_len);
        }
        emit_event(
            &buddy,
            BuddyEvent::Interaction {
                session: session_id.to_owned(),
                kind: kind.clone(),
                target: target.clone(),
                phase: InteractionPhase::Begin,
            },
            delivery,
        );
        Some(Self {
            buddy,
            session_id,
            kind,
            target,
            finished: false,
            delivery,
        })
    }

    pub(crate) fn begin_window_action(
        buddy: &'a BuddyClient,
        session_id: &str,
        host: &HostSession,
        action: &ComputerUseAction,
    ) -> Option<Self> {
        if !feedback_connected(buddy) {
            return None;
        }
        let (kind, target) = action_target::observed_action_feedback(
            host.target_process_id,
            host.target_window_handle,
            action,
            host.latest_accessibility_root.as_ref(),
            host.session.latest_observation(),
        )?;
        Self::begin_with(buddy, session_id, kind, target, Delivery::Queued)
    }

    pub(crate) fn begin_action(
        buddy: &'a BuddyClient,
        session_id: &str,
        target: TargetRef,
        action: &ComputerUseAction,
    ) -> Option<Self> {
        Self::begin_action_with(buddy, session_id, target, action, Delivery::Queued)
    }

    fn begin_action_with(
        buddy: &'a BuddyClient,
        session_id: &str,
        target: TargetRef,
        action: &ComputerUseAction,
        delivery: Delivery,
    ) -> Option<Self> {
        if !feedback_connected(buddy) {
            return None;
        }
        Self::begin_with(
            buddy,
            session_id,
            interaction_kind_from_action(action),
            target,
            delivery,
        )
    }

    pub(crate) fn begin_browser_click(
        buddy: &'a BuddyClient,
        session_id: &str,
        mut target: TargetRef,
        request: &BrowserClickRequest,
    ) -> Option<Self> {
        if !feedback_connected(buddy) {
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
        if !feedback_connected(buddy) {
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
        if !feedback_connected(buddy) {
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

    pub(crate) fn begin_browser_navigate(
        buddy: &'a BuddyClient,
        session_id: &str,
        mut target: TargetRef,
        url: &str,
    ) -> Option<Self> {
        if !feedback_connected(buddy) {
            return None;
        }
        if !url.trim().is_empty() {
            target.label = Some(navigation_label(url));
        }
        Self::begin(
            buddy,
            session_id,
            InteractionKind::Click {
                button: "left".into(),
            },
            target,
        )
    }

    pub(crate) fn begin_browser_extension_call(
        buddy: &'a BuddyClient,
        session_id: &str,
        mut target: TargetRef,
        method: &str,
        params: &Value,
    ) -> Option<Self> {
        if !feedback_connected(buddy) {
            return None;
        }
        // Match the field the Host actually dispatches: extension_input.rs
        // validates and routes on `ref`. An explicit `element_ref: null` must
        // not shadow a valid `ref`.
        if let Some(element_ref) = params
            .get("ref")
            .and_then(Value::as_str)
            .filter(|value| !value.trim().is_empty())
        {
            target.element_ref = Some(element_ref.to_owned());
        }
        if let Some(url) = params
            .get("url")
            .and_then(Value::as_str)
            .filter(|value| !value.trim().is_empty())
        {
            target.label = Some(navigation_label(url));
        }
        let kind = match method {
            "type" => InteractionKind::Type {
                text_len: params
                    .get("text")
                    .and_then(Value::as_str)
                    .map_or(0, |text| text.chars().count()),
            },
            _ => InteractionKind::Click {
                button: "left".into(),
            },
        };
        Self::begin(buddy, session_id, kind, target)
    }

    pub fn finish(mut self, ok: bool) {
        let phase = if ok {
            InteractionPhase::End
        } else {
            InteractionPhase::Cancel
        };
        emit_event(
            &self.buddy,
            BuddyEvent::Interaction {
                session: self.session_id.clone(),
                kind: self.kind.clone(),
                target: self.target.clone(),
                phase,
            },
            self.delivery,
        );
        self.finished = true;
    }
}

impl Drop for InteractionGuard<'_> {
    fn drop(&mut self) {
        if !self.finished {
            emit_event(
                &self.buddy,
                BuddyEvent::Interaction {
                    session: self.session_id.clone(),
                    kind: self.kind.clone(),
                    target: self.target.clone(),
                    phase: InteractionPhase::Cancel,
                },
                self.delivery,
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

/// Derive a screen-space typing highlight [`ScreenRect`] for `dcc-buddy`'s
/// `.afield` box from Win32 `GetGUIThreadInfo` caret and focused-control rects.
///
/// - When a real caret (`caret_screen_rect`) is present inside a compact
///   single-line control, uses the control's full bounds.
/// - When a real caret is present inside a multiline editor (e.g. Notepad,
///   Maya Script Editor, Houdini Python Shell), snaps a crisp active-line box
///   onto the caret's Y line clamped horizontally inside the control.
/// - When no native Win32 caret is exposed (e.g. Chromium / VS Code / custom
///   Qt widgets), falls back to the focused control's window rect.
#[cfg(any(windows, test))]
pub(crate) fn typing_rect_from_gui_info(
    caret_screen_rect: Option<[i32; 4]>,
    caret_window_rect: Option<[i32; 4]>,
    focus_window_rect: Option<[i32; 4]>,
    text_len: usize,
) -> Option<ScreenRect> {
    let valid_rect = |r: [i32; 4]| (r[2] > r[0] && r[3] > r[1]).then_some(r);
    let container = caret_window_rect
        .and_then(valid_rect)
        .or_else(|| focus_window_rect.and_then(valid_rect));

    if let Some([cl, ct, cr, cb]) = caret_screen_rect {
        let caret_w = cr.saturating_sub(cl);
        let caret_h = cb.saturating_sub(ct);
        if caret_h > 0 {
            if let Some([rl, rt, rr, rb]) = container {
                let ctrl_w = rr.saturating_sub(rl);
                let ctrl_h = rb.saturating_sub(rt);
                let single_line_limit = caret_h.saturating_mul(3).clamp(44, 72);
                if ctrl_h <= single_line_limit {
                    return Some(ScreenRect {
                        x: f64::from(rl),
                        y: f64::from(rt),
                        width: f64::from(ctrl_w),
                        height: f64::from(ctrl_h),
                    });
                }
            }

            const PAD_Y: i32 = 6;
            const PAD_X: i32 = 12;
            let mut line_h = caret_h.saturating_add(PAD_Y * 2).clamp(26, 56);
            let mut line_y = ct.saturating_sub(line_h.saturating_sub(caret_h) / 2);
            let est_chars = i32::try_from(text_len.min(64)).unwrap_or(64);
            let desired_w = (est_chars * 10 + 96).clamp(180, 460);
            let mut box_w = desired_w.max(caret_w.saturating_add(PAD_X * 2));
            let mut box_x = cl.saturating_sub(PAD_X);

            if let Some([rl, rt, rr, rb]) = container {
                let inner_l = rl.saturating_add(4);
                let inner_r = rr.saturating_sub(4);
                if inner_r > inner_l {
                    let avail_w = inner_r.saturating_sub(inner_l);
                    box_w = box_w.min(avail_w);
                    let max_x = inner_r.saturating_sub(box_w).max(inner_l);
                    box_x = box_x.clamp(inner_l, max_x);
                }
                let avail_h = rb.saturating_sub(rt);
                if avail_h > 0 {
                    line_h = line_h.min(avail_h);
                    let max_y = rb.saturating_sub(line_h).max(rt);
                    line_y = line_y.clamp(rt, max_y);
                }
            }

            return Some(ScreenRect {
                x: f64::from(box_x),
                y: f64::from(line_y),
                width: f64::from(box_w),
                height: f64::from(line_h),
            });
        }
    }

    focus_window_rect
        .and_then(valid_rect)
        .or_else(|| caret_window_rect.and_then(valid_rect))
        .map(|[rl, rt, rr, rb]| ScreenRect {
            x: f64::from(rl),
            y: f64::from(rt),
            width: f64::from(rr.saturating_sub(rl)),
            height: f64::from(rb.saturating_sub(rt)),
        })
}

#[cfg(windows)]
fn resolve_focused_typing_rect(target_hwnd: Option<u64>, text_len: usize) -> Option<ScreenRect> {
    use windows_sys::Win32::Foundation::{HWND, POINT, RECT};
    use windows_sys::Win32::Graphics::Gdi::ClientToScreen;
    use windows_sys::Win32::UI::HiDpi::{
        DPI_AWARENESS_CONTEXT, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
        SetThreadDpiAwarenessContext,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GUITHREADINFO, GetGUIThreadInfo, GetWindowRect, GetWindowThreadProcessId, IsWindow,
    };

    struct ThreadDpiGuard(DPI_AWARENESS_CONTEXT);
    impl Drop for ThreadDpiGuard {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe {
                    SetThreadDpiAwarenessContext(self.0);
                }
            }
        }
    }

    let _dpi_guard = ThreadDpiGuard(unsafe {
        SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2)
    });

    let matches_pid = |hwnd: HWND, expected_pid: Option<u32>| -> bool {
        if hwnd.is_null() || unsafe { IsWindow(hwnd) } == 0 {
            return false;
        }
        match expected_pid {
            None => true,
            Some(expected) => {
                let mut pid = 0_u32;
                unsafe { GetWindowThreadProcessId(hwnd, &mut pid) };
                pid == expected
            }
        }
    };

    let window_rect = |hwnd: HWND, expected_pid: Option<u32>| -> Option<[i32; 4]> {
        if !matches_pid(hwnd, expected_pid) {
            return None;
        }
        let mut rect = RECT::default();
        (unsafe { GetWindowRect(hwnd, &mut rect) } != 0).then_some([
            rect.left,
            rect.top,
            rect.right,
            rect.bottom,
        ])
    };

    let query_thread = |thread_id: u32, expected_pid: Option<u32>| -> Option<ScreenRect> {
        let mut gui: GUITHREADINFO = unsafe { std::mem::zeroed() };
        gui.cbSize = std::mem::size_of::<GUITHREADINFO>() as u32;
        if unsafe { GetGUIThreadInfo(thread_id, &mut gui) } == 0 {
            return None;
        }

        let caret_screen_rect = if matches_pid(gui.hwndCaret, expected_pid)
            && (gui.rcCaret.bottom > gui.rcCaret.top || gui.rcCaret.right > gui.rcCaret.left)
        {
            let mut tl = POINT {
                x: gui.rcCaret.left,
                y: gui.rcCaret.top,
            };
            let mut br = POINT {
                x: gui.rcCaret.right,
                y: gui.rcCaret.bottom,
            };
            let ok_tl = unsafe { ClientToScreen(gui.hwndCaret, &mut tl) } != 0;
            let ok_br = unsafe { ClientToScreen(gui.hwndCaret, &mut br) } != 0;
            (ok_tl && ok_br).then_some([tl.x, tl.y, br.x, br.y])
        } else {
            None
        };

        let caret_window_rect = window_rect(gui.hwndCaret, expected_pid);
        let focus_window_rect = window_rect(gui.hwndFocus, expected_pid);
        typing_rect_from_gui_info(
            caret_screen_rect,
            caret_window_rect,
            focus_window_rect,
            text_len,
        )
    };

    match target_hwnd.filter(|&raw| raw != 0) {
        Some(raw) => {
            let hwnd = raw as HWND;
            if unsafe { IsWindow(hwnd) } == 0 {
                return None;
            }
            let mut pid = 0_u32;
            let thread_id = unsafe { GetWindowThreadProcessId(hwnd, &mut pid) };
            if thread_id == 0 || pid == 0 {
                return None;
            }
            query_thread(thread_id, None).or_else(|| query_thread(0, Some(pid)))
        }
        None => query_thread(0, None),
    }
}

#[cfg(not(windows))]
fn resolve_focused_typing_rect(_target_hwnd: Option<u64>, _text_len: usize) -> Option<ScreenRect> {
    None
}

/// Non-blocking `dcc-buddy-daemon` session lifecycle wrapper for direct CLI CUA commands.
///
/// Mirrors the host's `BuddyClient` hooks (session start, trusted overlay PID
/// confirmation, capture yield, observe/interaction guards, and synchronous
/// session-end flush) while degrading to a `< 2 ns` no-op when no daemon is
/// running or `DCC_BUDDY_DISABLE=1` is set.
pub struct CliBuddySession {
    client: BuddyClient,
    endpoint: Option<String>,
    context: Option<AgentContext>,
    connection_id: String,
    session_id: String,
    /// A SessionStart frame was written to the sync transport. The confirming
    /// pong may still time out while the daemon has already created the
    /// session, so this (not the barrier result) gates the best-effort end.
    start_emitted: bool,
    overlay_pid_confirmed: bool,
    finished: bool,
}

/// Derive a per-invocation Buddy session ID from a logical CLI session name.
/// The logical name is only a readable prefix; the random suffix keeps
/// concurrent default commands from merging into one daemon session record.
pub(crate) fn invocation_session_id(logical: &str) -> String {
    if logical.trim().is_empty() {
        format!("cli-{}", uuid::Uuid::new_v4())
    } else {
        format!("{logical}-{}", uuid::Uuid::new_v4())
    }
}

impl CliBuddySession {
    pub fn connect(session_id: impl Into<String>) -> Self {
        let logical = session_id.into();
        Self::with_client(connect(), invocation_session_id(&logical))
    }

    pub fn connect_dispatched(logical: &str, context: Option<AgentContext>) -> Self {
        match context {
            Some(context) => Self::with_context(connect(), context),
            None => Self::connect(logical),
        }
    }

    pub(crate) fn with_context(client: BuddyClient, context: AgentContext) -> Self {
        let mut attachment = Self::with_client(client, context.session_id.clone());
        attachment.context = Some(context);
        attachment
    }

    pub(crate) fn lease_alive(&self) -> bool {
        self.start_emitted
            && !self.finished
            && self.overlay_pid_confirmed
            && self.client.ping_default().is_some()
    }

    pub(super) fn reconnect_window(
        &mut self,
        buddy: &BuddyClient,
        target: &Value,
        app: &str,
    ) -> bool {
        self.finish_inner();
        self.client = buddy
            .endpoint()
            .map(BuddyClient::try_connect_to)
            .unwrap_or_else(BuddyClient::noop);
        self.endpoint = self
            .client
            .endpoint()
            .filter(|ep| !ep.contains("://"))
            .map(str::to_owned);
        self.finished = false;
        self.start_emitted = false;
        self.overlay_pid_confirmed = false;
        self.start_window(Some(target), app)
    }

    pub(crate) fn activity(&self) -> (BuddyClient, String) {
        let client = if self.start_emitted && !self.finished {
            self.client.clone()
        } else {
            BuddyClient::noop()
        };
        (client, self.session_id.clone())
    }

    pub(crate) fn with_client(client: BuddyClient, session_id: impl Into<String>) -> Self {
        let endpoint = client
            .endpoint()
            .filter(|ep| !ep.contains("://"))
            .map(str::to_owned);
        Self {
            client,
            endpoint,
            context: None,
            connection_id: format!("cli-buddy-{}", uuid::Uuid::new_v4()),
            session_id: session_id.into(),
            start_emitted: false,
            overlay_pid_confirmed: false,
            finished: false,
        }
    }

    #[inline(always)]
    pub fn is_connected(&self) -> bool {
        self.client.is_connected()
    }

    pub fn start_window(&mut self, target: Option<&Value>, app_name: &str) -> bool {
        if !self.client.is_connected() {
            clear_trusted_overlay_pid(&self.connection_id);
            return false;
        }
        // A SessionStart frame may reach the daemon even when the confirming
        // barrier pong times out. Mark the start as emitted so `finish` can
        // best-effort end the possibly-created session.
        self.start_emitted = true;
        let (pid, hwnd) = target_pid_hwnd(target);
        if let Some(context) = self.context.as_ref() {
            let target = target_ref_from_window(pid, hwnd, target);
            let ack = start_feedback(
                &self.client,
                &self.connection_id,
                &self.session_id,
                Some(context),
                app_name.to_owned(),
                Some(target),
            );
            self.overlay_pid_confirmed = ack.overlay_pid_confirmed;
            return ack.overlay_pid_confirmed;
        }
        let empty = Value::Null;
        let ack = emit_window_session_start_detail(
            &self.client,
            &self.connection_id,
            &self.session_id,
            pid,
            hwnd,
            app_name,
            target.unwrap_or(&empty),
        );
        self.overlay_pid_confirmed = ack.overlay_pid_confirmed;
        ack.overlay_pid_confirmed
    }

    pub fn start_desktop(&mut self) -> bool {
        if !self.client.is_connected() {
            clear_trusted_overlay_pid(&self.connection_id);
            return false;
        }
        // As with the window path, a barrier timeout may still have created the
        // daemon session; track the emission so it can be ended on finish.
        self.start_emitted = true;
        let ack = match self.context.as_ref() {
            Some(context) => start_feedback(
                &self.client,
                &self.connection_id,
                &self.session_id,
                Some(context),
                "Desktop".into(),
                None,
            ),
            None => emit_desktop_session_start_detail(
                &self.client,
                &self.connection_id,
                &self.session_id,
            ),
        };
        self.overlay_pid_confirmed = ack.overlay_pid_confirmed;
        ack.overlay_pid_confirmed
    }

    pub fn trusted_overlay_pid(&self) -> Option<u32> {
        #[cfg(windows)]
        {
            dcc_cua_core::trusted_buddy_overlay_pid_for_connection(&self.connection_id)
        }
        #[cfg(not(windows))]
        {
            None
        }
    }

    pub async fn scope_trusted_overlay<F>(&self, future: F) -> F::Output
    where
        F: std::future::Future,
    {
        #[cfg(windows)]
        {
            dcc_cua_core::scope_trusted_buddy_overlay_pid(self.trusted_overlay_pid(), future).await
        }
        #[cfg(not(windows))]
        {
            future.await
        }
    }

    fn delivery(&self) -> Delivery {
        if self.context.is_some() {
            Delivery::Owned
        } else {
            Delivery::Sync
        }
    }

    pub fn begin_observe(&self, target: Option<&Value>) -> Option<ObserveGuard<'_>> {
        let target_ref = target.map(target_ref_from_value);
        ObserveGuard::begin_with(&self.client, &self.session_id, target_ref, self.delivery())
    }

    pub fn begin_semantic(&self, target: Option<&Value>) -> Option<ObserveGuard<'_>> {
        ObserveGuard::semantic_with(
            &self.client,
            &self.session_id,
            target.map(target_ref_from_value),
            self.delivery(),
        )
    }

    pub fn yield_if_pixels_only(
        &self,
        pixels_only: bool,
        hwnd: u64,
    ) -> Option<OverlayYieldGuard<'_>> {
        let mode = if pixels_only {
            TaskObservationMode::PixelsOnly
        } else {
            TaskObservationMode::Semantic
        };
        OverlayYieldGuard::yield_if_pixels_only(&self.client, mode, hwnd)
    }

    pub fn yield_desktop(&self) -> Option<OverlayYieldGuard<'_>> {
        OverlayYieldGuard::yield_desktop(&self.client)
    }

    pub fn begin_action(
        &self,
        target: Option<&Value>,
        action: &ComputerUseAction,
    ) -> Option<InteractionGuard<'_>> {
        let target_ref = target.map(target_ref_from_value).unwrap_or_default();
        InteractionGuard::begin_action_with(
            &self.client,
            &self.session_id,
            target_ref,
            action,
            self.delivery(),
        )
    }

    pub fn finish(mut self) {
        self.finish_inner();
    }

    pub(super) fn finish_inner(&mut self) {
        self.finish_inner_with(|endpoint| BuddyClient::try_connect_to(endpoint));
    }

    pub(crate) fn finish_inner_with(&mut self, reconnect: impl FnOnce(&str) -> BuddyClient) {
        if self.finished {
            return;
        }
        self.finished = true;
        // Gate on whether a SessionStart frame was emitted, not on the barrier
        // pong or the additional overlay-PID probe: `emit_sync` writes the
        // start frame before waiting for its pong, and `agent-buddy-client`
        // retires the desynchronized sync stream on barrier timeout. Detached
        // sessions therefore reconnect once to flush `SessionEnd`, while
        // connection-owned sessions rely on daemon EOF cleanup.
        if self.start_emitted {
            let end_event = BuddyEvent::SessionEnd {
                session: self.session_id.clone(),
            };
            if self.client.is_connected() {
                emit_event(&self.client, end_event, self.delivery());
            } else if self.context.is_none()
                && let Some(endpoint) = self.endpoint.as_deref()
            {
                let replacement = reconnect(endpoint);
                if replacement.is_connected() {
                    emit_event(&replacement, end_event, Delivery::Sync);
                }
            }
        }
        clear_trusted_overlay_pid(&self.connection_id);
    }
}

impl Drop for CliBuddySession {
    fn drop(&mut self) {
        self.finish_inner();
    }
}

/// Resolve an exact-window target using the core's canonical serialized keys
/// (`pid` / `window_id`), tolerating the legacy `process_id` / `window_handle`
/// keys used by older callers. Single source of truth for the Buddy boundary.
fn target_pid_hwnd(target: Option<&Value>) -> (u32, u64) {
    let Some(target) = target else {
        return (0, 0);
    };
    let read = |canonical: &str, legacy: &str| {
        target
            .get(canonical)
            .or_else(|| target.get(legacy))
            .and_then(Value::as_u64)
    };
    let pid = read("pid", "process_id")
        .and_then(|value| u32::try_from(value).ok())
        .unwrap_or(0);
    let hwnd = read("window_id", "window_handle").unwrap_or(0);
    (pid, hwnd)
}

/// Exact-window handle using the same key resolution as Buddy target events.
/// Exposed so the CLI pixel-capture path cannot hand-roll different keys and
/// degrade per-window overlay yield into an all-desktop yield.
pub fn target_hwnd(target: Option<&Value>) -> u64 {
    target_pid_hwnd(target).1
}

fn target_ref_from_value(target: &Value) -> TargetRef {
    let (pid, hwnd) = target_pid_hwnd(Some(target));
    target_ref_from_window(pid, hwnd, Some(target))
}
