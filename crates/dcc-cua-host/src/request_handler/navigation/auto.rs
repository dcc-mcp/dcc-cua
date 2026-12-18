use super::*;

pub(in crate::request_handler) async fn automatic(
    sessions: &mut HashMap<String, HostSession>,
    security: &HostSecurityServices,
    request: Request,
) -> Reply {
    let (sid, grant, cap, method) = request.window_method_scope().ok_or_else(refused)?;
    let generation = interrupt_generation();
    let host = authorized_session(sessions, sid, grant, cap).await?;
    #[cfg(not(windows))]
    {
        let _ = (host, method, generation, security);
        Err(refused())
    }
    #[cfg(windows)]
    {
        let (scope, lifetime) = permission(host)?;
        let lease = host.task_authorization.as_ref().ok_or_else(refused)?;
        let profile = scope.navigation_profile().ok_or_else(refused)?;
        let inspection = (profile.is_rail() || profile.is_panel())
            && method == "workbench_auto_observe"
            && lease.allowed_host_methods == ["workbench_auto_observe"];
        if !profile.is_auto()
            || lease.allowed_actions.is_empty() != (method == "workbench_auto_probe" || inspection)
        {
            return Err(refused());
        }
        let offer = lease
            .allowed_host_methods
            .iter()
            .any(|m| m == "workbench_auto_confirm");
        let result = async {
            let _turn = acquire_raw_input_turn(method == "workbench_auto_open").await?;
            revalidate_queued_window_mutation(host).await?;
            if generation != interrupt_generation() {
                return Err(refused());
            }
            let value = match &request {
                Request::WorkbenchAutoProbe(_) => {
                    host.session
                        .auto_observe(&scope, lifetime, true, false)
                        .await?
                }
                Request::WorkbenchAutoObserve(_) => {
                    host.session
                        .auto_observe(&scope, lifetime, false, offer)
                        .await?
                }
                Request::WorkbenchAutoConfirm(p) if offer => {
                    host.session
                        .auto_confirm(&scope, &p.proposal_ref, p.cue_hwnd, lifetime)
                        .await?
                }
                Request::WorkbenchAutoPresented(p) => {
                    host.session
                        .auto_presented(&scope, &p.target_ref, p.cue_hwnd, lifetime)
                        .await?
                }
                Request::WorkbenchAutoOpen(p) => {
                    if Uuid::parse_str(&p.target_ref).is_err()
                        || Uuid::parse_str(&p.presentation_ref).is_err()
                    {
                        return Err(refused());
                    }
                    let confirmation =
                        TrustedActionConfirmationRequest::for_bound_window_action_value(
                            ConfirmationBinding::window(
                                sid,
                                grant,
                                cap,
                                ConfirmationWindowIdentity {
                                    process_id: host.target_process_id,
                                    window_handle: host.target_window_handle,
                                },
                                &p.target_ref,
                                None,
                            ),
                            "navigate",
                            json!({
                                "action":profile.action().ok_or_else(refused)?,
                                "input_kind":"navigation",
                                "authorization_category":"navigation",
                                "presentation_ref":p.presentation_ref,
                                "target_ref":p.target_ref
                            }),
                        )?;
                    if crate::task_authorization::authorize_window_confirmation(
                        security,
                        host,
                        confirmation,
                    )
                    .await
                        != ActionConfirmationOutcome::Allowed
                    {
                        return Err(refused());
                    }
                    revalidate_queued_window_mutation(host).await?;
                    if generation != interrupt_generation() {
                        return Err(refused());
                    }
                    let attempt = host
                        .session
                        .auto_open(&scope, &p.target_ref, &p.presentation_ref, lifetime)
                        .await;
                    host.invalidate_observations();
                    host.finish_observation_sensitive_attempt(attempt)?
                }
                _ => return Err(refused()),
            };
            revalidate_queued_window_mutation(host).await?;
            ensure_session_not_interrupted(host).await?;
            Ok((value, None))
        }
        .await;
        if result.is_err() {
            host.session.end_auto_attempt();
        }
        result
    }
}
