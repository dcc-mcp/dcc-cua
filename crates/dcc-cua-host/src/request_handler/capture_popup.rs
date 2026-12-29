//! Snapshot orchestration for independently authorized secondary roots.
use crate::request_handler::buddy::BuddyClient;

use super::buddy::{self, ObserveGuard, OverlayYieldGuard};
use super::*;

pub(crate) type CapturedSnapshot = (ComputerUseScreenshot, Vec<ComputerUseScreenshot>, Value);

pub(crate) struct CaptureRequest<'a> {
    pub host: &'a mut HostSession,
    pub session_id: &'a str,
    pub selected: &'a [u64],
    pub capture_diagnostics: bool,
    pub max_nodes: u32,
    pub max_depth: u32,
    pub buddy_client: &'a BuddyClient,
}

// Only frame acquisition varies. Admission, evidence renewal and final
// authorization always run inside the same request handler.
pub(crate) trait SnapshotSource {
    async fn capture(self, request: CaptureRequest<'_>) -> Result<CapturedSnapshot, HostError>;
}

pub(super) struct WindowCapture;

impl SnapshotSource for WindowCapture {
    async fn capture(self, request: CaptureRequest<'_>) -> Result<CapturedSnapshot, HostError> {
        timed(
            Phase::Snapshot,
            capture_snapshot_inner(
                request.host,
                request.session_id,
                request.selected,
                request.capture_diagnostics,
                request.max_nodes,
                request.max_depth,
                request.buddy_client,
            ),
        )
        .await
    }
}

async fn capture_snapshot_inner(
    host: &mut HostSession,
    session_id: &str,
    selected: &[u64],
    capture_diagnostics: bool,
    max_nodes: u32,
    max_depth: u32,
    buddy_client: &BuddyClient,
) -> Result<(ComputerUseScreenshot, Vec<ComputerUseScreenshot>, Value), HostError> {
    let observe = ObserveGuard::begin(buddy_client, session_id, Some(buddy::host_target_ref(host)));
    let _yield_guard = OverlayYieldGuard::yield_if_pixels_only(
        buddy_client,
        host.observation_mode,
        host.target_window_handle,
    );
    let screenshots = if !selected.is_empty() {
        let expires = host.require_native_capture_popup_keyboard_grant(session_id)?;
        let deadline = std::time::Instant::now()
            + std::time::Duration::from_millis(
                expires.saturating_sub(crate::task_authorization::unix_time_millis()),
            );
        host.session
            .screenshot_native_capture_popups(selected, capture_diagnostics, deadline)
            .await
    } else if host.observation_mode == TaskObservationMode::PixelsOnly {
        host.session
            .screenshot_pixels_only_with_diagnostics(capture_diagnostics)
            .await
            .map(|root| (root, Vec::new(), Value::Null))
    } else {
        host.session
            .screenshot_with_bounds(max_nodes, max_depth)
            .await
            .map(|root| (root, Vec::new(), Value::Null))
    };
    let result = host.finish_observation_sensitive_attempt(screenshots);
    if let Some(guard) = observe {
        guard.finish(result.is_ok());
    }
    Ok(result?)
}
