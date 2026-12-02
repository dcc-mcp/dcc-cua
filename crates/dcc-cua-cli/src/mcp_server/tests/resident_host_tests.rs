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
