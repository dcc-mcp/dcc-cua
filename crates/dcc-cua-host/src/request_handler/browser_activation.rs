use super::*;

pub(super) async fn activate_tab(
    sessions: &mut HashMap<String, HostSession>,
    session_id: String,
    task_grant_id: String,
    window_capability: String,
    request: dcc_cua_browser::BrowserActivateTabRequest,
    mode: SnapshotTransport,
) -> Result<(Value, Option<Vec<u8>>), HostError> {
    let host =
        authorized_session(sessions, &session_id, &task_grant_id, &window_capability).await?;
    if !host.allow_browser_input {
        return Err(denied(
            HostProtocolErrorCode::BrowserInputNotGranted,
            "browser tab activation",
        ));
    }
    host.require_current_browser_evidence_epoch()?;
    host.require_current_allowed_browser_origin()?;
    if let Some(authorization) = host.task_authorization.as_ref() {
        let origin = host.browser.latest_origin();
        if !authorization
            .allowed_actions
            .iter()
            .any(|scope| scope.allows_browser_tab_activation(origin))
        {
            return Err(denied(
                HostProtocolErrorCode::TaskAuthorizationDenied,
                "browser tab activation requires its exact-origin task action scope",
            ));
        }
    }
    let _input_turn = acquire_raw_input_turn(true).await?;
    revalidate_queued_window_mutation(host).await?;
    let result = host.browser.activate_tab(&mut host.session, request).await;
    let result = host.finish_observation_sensitive_attempt(result)?;
    browser_response(
        "browser_tab_activated",
        session_id,
        result,
        mode,
        &mut host.latest_shared_image,
    )
}
