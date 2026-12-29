//! Snapshot orchestration for independently authorized secondary roots.
use crate::request_handler::buddy::BuddyClient;

use super::buddy::{self, ObserveGuard, OverlayYieldGuard};
use super::*;

pub(super) async fn capture_snapshot(
    host: &mut HostSession,
    session_id: &str,
    selected: &[u64],
    capture_diagnostics: bool,
    max_nodes: u32,
    max_depth: u32,
    buddy_client: &BuddyClient,
) -> Result<(ComputerUseScreenshot, Vec<ComputerUseScreenshot>, Value), HostError> {
    timed(
        Phase::Snapshot,
        capture_snapshot_inner(
            host,
            session_id,
            selected,
            capture_diagnostics,
            max_nodes,
            max_depth,
            buddy_client,
        ),
    )
    .await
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
