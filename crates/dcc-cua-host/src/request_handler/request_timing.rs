//! Content-free request classification and the outer Host handling boundary.
use super::*;
use crate::timing::{HostTimingRequestKind as Kind, measure_request};

pub(crate) async fn handle_request_with_security_services(
    driver: &ComputerUseDriver,
    security_services: &HostSecurityServices,
    sessions: &mut ConnectionSessions,
    snapshot_transport: &mut Option<SnapshotTransport>,
    desktop_shared_image: &mut Option<SharedImage>,
    cancellation_registry: &CancellationRegistry,
    request: Request,
) -> Result<(Value, Option<Vec<u8>>), HostError> {
    let kind = match &request {
        Request::Hello(_) => Kind::Handshake,
        Request::OpenSession { .. } | Request::OpenDesktopSession { .. } => Kind::OpenSession,
        Request::Snapshot { .. }
        | Request::AccessibilitySnapshot { .. }
        | Request::DesktopSessionSnapshot { .. } => Kind::Snapshot,
        Request::ExecuteAction { .. }
        | Request::ExecuteActionSequence(_)
        | Request::ExecuteDesktopAction { .. } => Kind::ExecuteAction,
        Request::WaitFor { .. } | Request::WaitForWindow(_) => Kind::Wait,
        Request::VerifyState { .. } => Kind::Verification,
        Request::StopSession { .. } | Request::StopDesktopSession { .. } => Kind::StopSession,
        _ => Kind::Other,
    };
    measure_request(security_services.timing_observer.clone(), kind, async {
        // At session-open boundaries, probe/reconnect the daemon before the
        // trusted-overlay PID scope is read. A stale `is_connected` flag after
        // a daemon restart would otherwise scope the request with a PID from
        // the dead connection and drop the first session's events.
        let buddy_boundary = matches!(
            request,
            Request::OpenSession { .. }
                | Request::OpenDesktopSession { .. }
                | Request::DesktopSnapshot {}
                | Request::LaunchApp { .. }
        );
        let feedback_request = matches!(
            request,
            Request::Snapshot { .. }
                | Request::AccessibilitySnapshot { .. }
                | Request::ExecuteAction { .. }
                | Request::ExecuteActionSequence(_)
                | Request::ExecuteDesktopAction { .. }
        );
        let reconnected = (buddy_boundary || feedback_request) && sessions.ensure_buddy_connected();
        if reconnected {
            for (id, host) in &mut sessions.windows {
                let Some(target) = host.session.target() else {
                    continue;
                };
                if buddy::emit_window_session_start(
                    &sessions.buddy,
                    &sessions.connection_id,
                    id,
                    host.target_process_id,
                    host.target_window_handle,
                    &sessions.agent_name,
                    &target,
                ) {
                    host.session.delegate_upstream_cursor_marker().await?;
                } else {
                    host.session.restore_upstream_cursor_marker().await?;
                }
            }
            for (id, host) in &mut sessions.desktops {
                if buddy::emit_desktop_session_start(&sessions.buddy, &sessions.connection_id, id) {
                    host.session.delegate_upstream_cursor_marker().await?;
                } else {
                    host.session.restore_upstream_cursor_marker().await?;
                }
            }
        }
        if feedback_request && !sessions.buddy.is_connected() {
            // A dead companion must not leave an active session without its
            // normal CUA cursor. This changes presentation, never authority.
            for host in sessions.windows.values_mut() {
                host.session.restore_upstream_cursor_marker().await?;
            }
            for host in sessions.desktops.values_mut() {
                host.session.restore_upstream_cursor_marker().await?;
            }
        }
        buddy::clear_trusted_overlay_pid_if_disconnected(&sessions.buddy, &sessions.connection_id);
        #[cfg(windows)]
        let scoped_buddy_pid = if sessions.buddy.is_connected() {
            dcc_cua_core::trusted_buddy_overlay_pid_for_connection(&sessions.connection_id)
        } else {
            None
        };
        let evidence_route = window_evidence_epoch_route(&request);
        prepare_window_evidence_request(sessions, evidence_route.as_ref());
        // Bound the inline state of both enabled and disabled timing wrappers.
        let inner = Box::pin(handle_request_inner(
            driver,
            security_services,
            sessions,
            snapshot_transport,
            desktop_shared_image,
            cancellation_registry,
            request,
        ));
        #[cfg(windows)]
        let result = dcc_cua_core::scope_trusted_buddy_overlay_pid(scoped_buddy_pid, inner).await;
        #[cfg(not(windows))]
        let result = inner.await;
        finish_window_evidence_request(sessions, evidence_route, result)
    })
    .await
}
