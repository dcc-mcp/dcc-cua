//! The standalone Host never attaches an overlay or publishes feedback.
//! Hooks report absence, so native cursor ownership and input checks stay
//! with the driver. A consumer requiring a companion still fails closed.
use crate::{HostAction, HostSession, TaskObservationMode};
use dcc_cua_browser::{BrowserClickRequest, BrowserPointerRequest};
use dcc_cua_core::{ComputerUseAction, ComputerUseToolResult};
use serde_json::Value;

#[derive(Clone, Copy)]
pub(crate) struct BuddyClient;

impl BuddyClient {
    pub(crate) fn noop() -> Self {
        Self
    }
    pub(crate) fn is_connected(&self) -> bool {
        false
    }
    pub(crate) fn ping_default(&self) -> Option<()> {
        None
    }
}

pub(crate) fn connect() -> BuddyClient {
    BuddyClient::noop()
}
pub(crate) fn connection_feedback_enabled() -> bool {
    false
}

pub(crate) enum BuddyStatus {
    Connecting,
}
#[derive(Default)]
pub(crate) struct TargetRef {}
pub(crate) fn host_target_ref(_: &HostSession) -> TargetRef {
    TargetRef::default()
}

// A native-only session cannot acquire an actor or issue an overlay grant.
pub(crate) enum CliBuddySession {}
impl CliBuddySession {
    pub(crate) fn lease_alive(&self) -> bool {
        match *self {}
    }
    #[cfg(windows)]
    pub(crate) fn trusted_overlay_pid(&self) -> Option<u32> {
        match *self {}
    }
    pub(crate) fn activity(&self) -> (BuddyClient, String) {
        match *self {}
    }
}
tokio::task_local! {
    pub(crate) static DISPATCHED_FEEDBACK: (BuddyClient, String);
}

pub(super) async fn attach_open_window(
    _: &mut crate::ConnectionSessions,
    _: &mut dcc_cua_core::ComputerUseSession,
    _: &dcc_cua_core::ComputerUseInputTarget,
    _: &Value,
    _: bool,
    _: Option<crate::AgentContext>,
) -> Result<(bool, Option<CliBuddySession>), crate::HostError> {
    Ok((false, None))
}
pub(crate) async fn reattach_actor(_: &mut HostSession, _: &BuddyClient, _: &str) {}
pub(crate) fn clear_trusted_overlay_pid(_: &str) {}
pub(crate) fn clear_trusted_overlay_pid_if_disconnected(_: &BuddyClient, _: &str) {}

pub(crate) fn emit_window_session_start(
    _: &BuddyClient,
    _: &str,
    _: &str,
    _: u32,
    _: u64,
    _: &str,
    _: &Value,
) -> bool {
    false
}
pub(crate) fn emit_desktop_session_start(_: &BuddyClient, _: &str, _: &str) -> bool {
    false
}
pub(crate) fn emit_launch_progress(
    _: &BuddyClient,
    _: &str,
    _: &str,
    _: Option<u32>,
    _: BuddyStatus,
    _: &str,
) {
}
pub(crate) fn emit_launch_failed(_: &BuddyClient, _: &str, _: &str, _: &str) {}
pub(crate) fn emit_session_end(_: &BuddyClient, _: &str, _: &str) {}

#[derive(Clone, Copy)]
pub(crate) enum FeedbackIntent {}
impl FeedbackIntent {
    pub(crate) fn authorized(_: &HostAction) -> Option<Self> {
        None
    }
}

// The capture path explicitly releases this guard before returning evidence.
// Keep the same RAII boundary in both builds. Native mode never yields a guard.
pub(crate) enum OverlayYieldGuard {}
impl Drop for OverlayYieldGuard {
    fn drop(&mut self) {
        match *self {}
    }
}
impl OverlayYieldGuard {
    pub(crate) fn yield_if_pixels_only(
        _: &BuddyClient,
        _: TaskObservationMode,
        _: u64,
    ) -> Option<Self> {
        None
    }
    pub(crate) fn yield_desktop(_: &BuddyClient) -> Option<Self> {
        None
    }
}
pub(crate) enum ObserveGuard {}
impl ObserveGuard {
    pub(crate) fn begin(_: &BuddyClient, _: &str, _: Option<TargetRef>) -> Option<Self> {
        None
    }
    pub(crate) fn begin_semantic(_: &BuddyClient, _: &str, _: Option<TargetRef>) -> Option<Self> {
        None
    }
    pub(crate) fn begin_wait(_: &BuddyClient, _: &str, _: Option<TargetRef>) -> Option<Self> {
        None
    }

    pub(crate) fn finish(self, _: bool) {
        match self {}
    }
}
pub(crate) enum InteractionGuard {}
impl InteractionGuard {
    pub(crate) fn begin_window_action(
        _: &BuddyClient,
        _: &str,
        _: &HostSession,
        _: &ComputerUseAction,
        _: Option<FeedbackIntent>,
    ) -> Option<Self> {
        None
    }
    pub(crate) fn begin_action(
        _: &BuddyClient,
        _: &str,
        _: TargetRef,
        _: &ComputerUseAction,
    ) -> Option<Self> {
        None
    }
    pub(crate) fn begin_browser_click(
        _: &BuddyClient,
        _: &str,
        _: TargetRef,
        _: &BrowserClickRequest,
    ) -> Option<Self> {
        None
    }
    pub(crate) fn begin_browser_type(
        _: &BuddyClient,
        _: &str,
        _: TargetRef,
        _: String,
        _: usize,
    ) -> Option<Self> {
        None
    }
    pub(crate) fn begin_browser_pointer(
        _: &BuddyClient,
        _: &str,
        _: TargetRef,
        _: &BrowserPointerRequest,
    ) -> Option<Self> {
        None
    }
    pub(crate) fn begin_browser_navigate(
        _: &BuddyClient,
        _: &str,
        _: TargetRef,
        _: &str,
    ) -> Option<Self> {
        None
    }
    pub(crate) fn begin_browser_extension_call(
        _: &BuddyClient,
        _: &str,
        _: TargetRef,
        _: &str,
        _: &Value,
    ) -> Option<Self> {
        None
    }

    pub(crate) fn finish(self, _: bool) {
        match self {}
    }
    pub(crate) fn finish_window_action(self, _: &HostSession, _: Option<&ComputerUseToolResult>) {
        match self {}
    }
}
