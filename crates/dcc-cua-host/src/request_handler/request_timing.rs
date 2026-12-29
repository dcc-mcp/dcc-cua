//! Content-free request classification and the outer Host handling boundary.
use super::*;
use crate::timing::{HostTimingRequestKind as Kind, measure_request};

/// Requests whose preamble probes/reconnects the optional companion and
/// restores the normal CUA feedback path when it is absent. Desktop-session
/// snapshots are included: the handler captures pixels and must use the same
/// feedback recovery as window snapshots after a companion exit.
pub(crate) fn is_feedback_request(request: &Request) -> bool {
    matches!(
        request,
        Request::Snapshot { .. }
            | Request::WaitFor { .. }
            | Request::AccessibilitySnapshot { .. }
            | Request::DesktopSessionSnapshot { .. }
            | Request::RebindDesktopSession { .. }
            | Request::ExecuteAction { .. }
            | Request::ExecuteBatch(_)
            | Request::ExecuteActionSequence(_)
            | Request::ExecuteDesktopAction { .. }
    )
}

// Optional presentation recovery belongs to activity producers. Diagnostic
// methods must remain usable for an interrupted or expired session.
pub(crate) fn window_actor_activity(request: &Request) -> bool {
    matches!(
        request,
        Request::Snapshot { .. }
            | Request::WaitFor { .. }
            | Request::AccessibilitySnapshot { .. }
            | Request::ExecuteAction { .. }
            | Request::ExecuteBatch(_)
            | Request::ExecuteActionSequence(_)
            | Request::CapturePreparationSnapshot(_)
            | Request::BrowserSnapshot { .. }
            | Request::BrowserNavigate { .. }
            | Request::BrowserCdp { .. }
            | Request::BrowserClick { .. }
            | Request::BrowserType { .. }
            | Request::BrowserPointer { .. }
    )
}

/// Replay a launch tracked while the companion was absent. It publishes the
/// same registration and waiting status as an original launch, using only the
/// stored label and PID (never command lines or executable paths).
pub(crate) fn replay_tracked_launches(sessions: &mut ConnectionSessions) {
    for (id, launch) in &sessions.launches {
        buddy::emit_launch_progress(
            &sessions.buddy,
            id,
            &launch.application_label,
            Some(launch.process_id),
            crate::request_handler::buddy::BuddyStatus::Connecting,
            "Waiting for application window",
        );
    }
}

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
        | Request::DesktopSessionSnapshot { .. }
        | Request::RebindDesktopSession { .. } => Kind::Snapshot,
        Request::ExecuteAction { .. }
        | Request::ExecuteBatch(_)
        | Request::ExecuteActionSequence(_)
        | Request::ExecuteDesktopAction { .. } => Kind::ExecuteAction,
        Request::WaitFor { .. } | Request::WaitForWindow(_) => Kind::Wait,
        Request::VerifyState { .. } => Kind::Verification,
        Request::StopSession { .. } | Request::StopDesktopSession { .. } => Kind::StopSession,
        _ => Kind::Other,
    };
    measure_request(security_services.timing_observer.clone(), kind, async {
        security_services.require_provider_transport_request(&request)?;
        if snapshot_transport.is_some() {
            task_authorization_scope::enforce_task_authorized_method(sessions, &request)?;
        } else if !matches!(request, Request::Hello(_)) {
            return Err(HostError::Protocol(
                "hello is required before stateful requests".into(),
            ));
        }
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
        let feedback_request = is_feedback_request(&request);
        let reconnected = (buddy_boundary || feedback_request) && sessions.ensure_buddy_connected();
        if reconnected {
            replay_connected_sessions(sessions).await;
        }
        if feedback_request && !sessions.buddy.is_connected() {
            // A dead companion must not leave an active session without its
            // normal CUA cursor. This changes presentation, never authority.
            // Isolate each session: one failed restore must not block dispatch
            // for healthy sessions, and the failed session keeps its
            // suppression flag so the next feedback request retries it.
            for host in sessions.windows.values_mut() {
                if host
                    .agent_buddy
                    .as_ref()
                    .is_some_and(|actor| actor.lease_alive())
                {
                    continue;
                }
                let _ = host.session.restore_upstream_cursor_marker().await;
            }
            for host in sessions.desktops.values_mut() {
                let _ = host.session.restore_upstream_cursor_marker().await;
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
        if sessions.allow_buddy_reconnect
            && sessions.buddy.is_connected()
            && window_actor_activity(&request)
            && let Some((id, grant, capability, _)) = request.window_method_scope()
            && sessions
                .windows
                .get(id)
                .and_then(|host| host.agent_buddy.as_ref())
                .is_some_and(|actor| !actor.lease_alive())
        {
            let host = authorized_session(&mut sessions.windows, id, grant, capability).await?;
            buddy::reattach_actor(host, &sessions.buddy, &sessions.agent_name).await;
        }
        #[cfg(windows)]
        if driver.requires_buddy_cursor()
            && matches!(
                &request,
                Request::ExecuteAction { .. }
                    | Request::ExecuteBatch(_)
                    | Request::ExecuteActionSequence(_)
            )
            && !request
                .window_method_scope()
                .and_then(|(id, _, _, _)| sessions.windows.get(id))
                .and_then(|h| h.agent_buddy.as_ref())
                .is_some_and(|c| c.lease_alive())
        {
            return Err(HostError::Protocol(
                "Companion disconnected before input. Reconnect and observe again".into(),
            ));
        }
        let actor = evidence_route
            .as_ref()
            .and_then(|route| sessions.windows.get(&route.session_id))
            .and_then(|host| host.agent_buddy.as_ref());
        #[cfg(windows)]
        let scoped_buddy_pid = actor
            .map(|a| a.trusted_overlay_pid())
            .unwrap_or(scoped_buddy_pid);
        let actor = actor.map(|a| a.activity());
        prepare_window_evidence_request(sessions, evidence_route.as_ref());
        // Bound the inline state of both enabled and disabled timing wrappers.
        let inner = Box::pin(handle_request_inner(
            driver,
            security_services,
            sessions,
            SnapshotIo {
                transport: snapshot_transport,
                source: capture_popup::WindowCapture,
            },
            desktop_shared_image,
            cancellation_registry,
            request,
        ));
        let inner = async move {
            match actor {
                Some(actor) => buddy::DISPATCHED_FEEDBACK.scope(actor, inner).await,
                None => inner.await,
            }
        };
        #[cfg(windows)]
        let result = dcc_cua_core::scope_trusted_buddy_overlay_pid(scoped_buddy_pid, inner).await;
        #[cfg(not(windows))]
        let result = inner.await;
        finish_window_evidence_request(sessions, evidence_route, result)
    })
    .await
}

pub(super) async fn replay_connected_sessions(sessions: &mut ConnectionSessions) {
    // Presentation handoffs are best effort and scoped to one session.
    // A failed cursor update must not end an active upstream session
    // or abort a snapshot/action for a healthy session. The helpers
    // only clear a session's suppression flag after success, so a
    // failed restore stays retryable on a later feedback request.
    for (id, host) in &mut sessions.windows {
        let Some(target) = host.session.target() else {
            continue;
        };
        if host.agent_buddy.is_some() {
            // The next authorized request recovers this independent attachment.
            continue;
        }
        let registered = buddy::emit_window_session_start(
            &sessions.buddy,
            &sessions.connection_id,
            id,
            host.target_process_id,
            host.target_window_handle,
            &sessions.agent_name,
            &target,
        );
        if registered {
            let _ = host.session.delegate_upstream_cursor_marker().await;
        } else {
            let _ = host.session.restore_upstream_cursor_marker().await;
        }
    }
    for (id, host) in &mut sessions.desktops {
        if buddy::emit_desktop_session_start(&sessions.buddy, &sessions.connection_id, id) {
            let _ = host.session.delegate_upstream_cursor_marker().await;
        } else {
            let _ = host.session.restore_upstream_cursor_marker().await;
        }
    }
    // A launch started while the companion was absent never published
    // its registration or waiting status. Replay every tracked launch
    // with its stored label and PID so the reconnected companion can
    // show progress until the process resolves to a window session.
    replay_tracked_launches(sessions);
}
