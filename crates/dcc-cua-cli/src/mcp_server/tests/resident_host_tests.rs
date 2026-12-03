use rstest::rstest;
use serde_json::json;

use super::*;

#[rstest]
fn resident_host_grant_omits_embedded_authorization_ids_while_keeping_scope() {
    let mut server = test_server();
    let mut task = browser_task();
    task["allowed_methods"] = json!(["browser_snapshot", "browser_prepare"]);
    let prepared = server.prepare_task(task).unwrap();
    let proposal = server
        .proposals
        .get(prepared["task_id"].as_str().unwrap())
        .unwrap();
    let remote = task_session_grant_with_receipt(proposal, None);
    assert!(remote.get("task_authorization_id").is_none());
    assert!(remote.get("task_authorization_window_capability").is_none());
    assert_eq!(remote["allow_browser_input"], true);
    assert_eq!(remote["allow_browser_prepare"], true);
    match proposal.registration.target {
        TrustedTaskAuthorizationTarget::ExactWindow {
            process_id,
            window_handle,
        } => {
            assert_eq!(remote["process_id"], process_id);
            assert_eq!(remote["window_handle"], window_handle);
        }
        TrustedTaskAuthorizationTarget::OwnedBrowser(_) => panic!("expected exact window"),
    }
}

#[rstest]
fn parse_host_route_config_accepts_modes_and_rejects_conflicts() {
    let flags = |items: &[&str]| items.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
    assert_eq!(
        crate::cli_args::parse_host_route_config(&flags(&[])).unwrap(),
        crate::cli_args::HostRouteConfig::default()
    );
    assert_eq!(
        crate::cli_args::parse_host_route_config(&flags(&["--via", "host"]))
            .unwrap()
            .via,
        crate::cli_args::HostRouteMode::Host
    );
    assert_eq!(
        crate::cli_args::parse_host_route_config(&flags(&["--via", "local"]))
            .unwrap()
            .via,
        crate::cli_args::HostRouteMode::Local
    );
    assert!(crate::cli_args::parse_host_route_config(&flags(&["--via", "bad"])).is_err());
    assert!(
        crate::cli_args::parse_host_route_config(&flags(&[
            "--via",
            "local",
            "--endpoint",
            "test-ep"
        ]))
        .is_err()
    );
}

#[rstest]
#[tokio::test]
async fn resident_host_extension_state_handles_status_and_clears_on_revoke() {
    let mut server = test_server();
    let mut task = browser_task();
    task["allowed_methods"] = json!(["browser_extension_status", "browser_extension_call"]);
    task["allowed_browser_origins"] = json!(["https://studio.youtube.com"]);
    task["allowed_actions"] = json!([
        {
            "action": "browser_extension_set_input_files",
            "input_kind": "browser",
            "secret_input": false,
            "authorization_category": "external_effect",
            "browser_origin": "https://studio.youtube.com"
        }
    ]);
    let prepared = server.prepare_task(task).unwrap();
    let task_id = prepared["task_id"].as_str().unwrap().to_owned();
    let receipt = server
        .proposals
        .get(&task_id)
        .unwrap()
        .receipt
        .clone()
        .unwrap();
    let target = server.proposals.get(&task_id).unwrap().registration.target;
    let (process_id, window_handle) = match target {
        TrustedTaskAuthorizationTarget::ExactWindow {
            process_id,
            window_handle,
        } => (process_id, window_handle),
        TrustedTaskAuthorizationTarget::OwnedBrowser(_) => panic!("expected exact window"),
    };
    let proposal_ref = server.proposals.get(&task_id).unwrap();
    let application_label = proposal_ref.registration.application_label.clone();
    let task_grant_id = proposal_ref.registration.task_grant_id.clone();
    let mut ext_state = dcc_cua_host::ResidentBrowserExtensionState::new(
        server.authority.authorization_host.as_ref(),
        "test-resident-connection",
        &receipt.authorization_id,
        task_session_id(&task_id),
        task_grant_id,
        &application_label,
        receipt.window_capability.clone(),
        process_id,
        window_handle,
        true,
        vec!["https://studio.youtube.com".to_owned()],
    )
    .await
    .unwrap();
    let status = ext_state.status().await;
    assert_eq!(status["type"], "browser_extension_status");
    assert_eq!(
        status["window_binding"],
        json!({ "process_id": process_id, "window_handle": window_handle })
    );
    assert!(status["providers"].is_array());

    // Unauthorized origin is rejected before touching any provider.
    let denied = ext_state
        .call(
            server.authority.authorization_host.as_ref(),
            true,
            "missing-provider",
            "https://evil.example",
            "snapshot",
            &json!({}),
            5_000,
        )
        .await;
    assert!(denied.is_err());

    // Bind into proposal as a resident-host session and verify revoke clears it.
    let proposal = server.proposals.get_mut(&task_id).unwrap();
    proposal.uses_resident_host = true;
    proposal.resident_extension = Some(ext_state);
    assert!(proposal.resident_extension.is_some());

    let revoked = server
        .revoke_task(json!({ "task_id": task_id }))
        .await
        .unwrap();
    assert_eq!(revoked["status"], "stopped");
    assert!(
        server
            .proposals
            .get(&task_id)
            .unwrap()
            .resident_extension
            .is_none()
    );
}

#[rstest]
#[tokio::test]
async fn browser_extension_pair_enforces_origin_scope_param_bounds_and_revocation() {
    let mut server = test_server();
    let mut task = browser_task();
    task["allowed_methods"] = json!([
        "browser_extension_pair",
        "browser_extension_status",
        "browser_extension_call"
    ]);
    task["allowed_browser_origins"] = json!(["https://studio.youtube.com"]);
    task["allowed_actions"] = json!([
        {
            "action": "browser_extension_pair",
            "input_kind": "browser",
            "secret_input": false,
            "authorization_category": "external_effect",
            "browser_origin": "https://studio.youtube.com"
        }
    ]);
    let prepared = server.prepare_task(task).unwrap();
    let task_id = prepared["task_id"].as_str().unwrap().to_owned();
    let receipt = server
        .proposals
        .get(&task_id)
        .unwrap()
        .receipt
        .clone()
        .unwrap();
    let proposal_ref = server.proposals.get(&task_id).unwrap();
    let (process_id, window_handle) = match proposal_ref.registration.target {
        TrustedTaskAuthorizationTarget::ExactWindow {
            process_id,
            window_handle,
        } => (process_id, window_handle),
        TrustedTaskAuthorizationTarget::OwnedBrowser(_) => panic!("expected exact window"),
    };
    let ext_state = dcc_cua_host::ResidentBrowserExtensionState::new(
        server.authority.authorization_host.as_ref(),
        "test-pair-connection",
        &receipt.authorization_id,
        task_session_id(&task_id),
        proposal_ref.registration.task_grant_id.clone(),
        &proposal_ref.registration.application_label,
        receipt.window_capability.clone(),
        process_id,
        window_handle,
        true,
        vec!["https://studio.youtube.com".to_owned()],
    )
    .await
    .unwrap();

    // Exact authorized origin passes, unrelated origin fails closed.
    ext_state
        .authorize_pair(
            server.authority.authorization_host.as_ref(),
            "https://studio.youtube.com",
        )
        .await
        .unwrap();
    assert!(
        ext_state
            .authorize_pair(
                server.authority.authorization_host.as_ref(),
                "https://pypi.org",
            )
            .await
            .is_err()
    );

    // Parameter validation rejects unknown fields and out-of-range timeouts.
    assert!(
        validate_task_method_params(
            "browser_extension_pair",
            &json!({"expected_origin": "https://studio.youtube.com", "timeout_ms": 10000})
        )
        .is_ok()
    );
    assert!(
        validate_task_method_params(
            "browser_extension_pair",
            &json!({"expected_origin": "https://studio.youtube.com", "extra": true})
        )
        .is_err()
    );
    assert!(
        validate_task_method_params(
            "browser_extension_pair",
            &json!({"expected_origin": "https://studio.youtube.com", "timeout_ms": 500})
        )
        .is_err()
    );

    // Revoking the task lease immediately denies subsequent pair authorization.
    server
        .revoke_task(json!({ "task_id": task_id }))
        .await
        .unwrap();
    assert!(
        ext_state
            .authorize_pair(
                server.authority.authorization_host.as_ref(),
                "https://studio.youtube.com",
            )
            .await
            .is_err()
    );
}
