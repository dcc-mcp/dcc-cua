use crate::action_confirmation::{ActionConfirmationOutcome, authorize_action_confirmation};
use crate::{PolicyBackedConfirmationHost, TrustedActionConfirmationRequest};
use rstest::rstest;
use serde_json::json;
mod maya;

fn sample_request(action: &str) -> TrustedActionConfirmationRequest {
    TrustedActionConfirmationRequest {
        schema: crate::TRUSTED_ACTION_CONFIRMATION_SCHEMA.to_owned(),
        request_id: "req-1".to_owned(),
        session_id: "sess-1".to_owned(),
        task_grant_id: "grant-1".to_owned(),
        window_capability: "cap-1".to_owned(),
        target_process_id: Some(1234),
        target_window_handle: Some(5678),
        observation_id: "obs-1".to_owned(),
        accessibility_state_id: None,
        intent: "Configure PyPI Trusted Publisher for dcc-mcp".to_owned(),
        action: json!({
            "action": action,
            "input_kind": "raw_input",
            "authorization_category": "publishing",
            "browser_origin": "https://pypi.org"
        }),
        request_digest: "digest-abc".to_owned(),
    }
}

#[rstest]
#[tokio::test]
async fn policy_file_allows_matching_action_and_asks_otherwise() {
    let dir = tempfile::tempdir().expect("tempdir");
    let policy_path = dir.path().join("policy.json");
    std::fs::write(
        &policy_path,
        r#"{
            "schema": "dcc-cua.policy.v1",
            "enforcement": "enforce",
            "default_decision": "ask",
            "rules": [
                {
                    "id": "allow-pypi-click",
                    "match": {
                        "origin": "https://pypi.org",
                        "categories": ["publishing"],
                        "actions": ["click"]
                    },
                    "decision": "allow"
                },
                {
                    "id": "title-guarded-delete",
                    "match": {
                        "title_contains": "dcc-mcp",
                        "categories": ["publishing"],
                        "actions": ["delete"]
                    },
                    "decision": "allow"
                }
            ]
        }"#,
    )
    .expect("write policy");

    let host = PolicyBackedConfirmationHost::from_policy_file_strict(&policy_path, None);

    let allowed = authorize_action_confirmation(Some(&host), true, sample_request("click")).await;
    assert_eq!(allowed, ActionConfirmationOutcome::Allowed);

    // Caller-controlled `intent` containing "dcc-mcp" must NOT satisfy `title_contains`.
    let requires_approval =
        authorize_action_confirmation(Some(&host), true, sample_request("delete")).await;
    assert_eq!(requires_approval, ActionConfirmationOutcome::Required);
}

#[rstest]
#[case("allow", ActionConfirmationOutcome::Required)]
#[case("deny", ActionConfirmationOutcome::Denied)]
#[tokio::test]
async fn plugin_trust_never_inherits_a_generic_saved_allow(
    #[case] decision: &str,
    #[case] expected: ActionConfirmationOutcome,
) {
    let dir = tempfile::tempdir().expect("tempdir");
    let policy_path = dir.path().join("policy.json");
    std::fs::write(
        &policy_path,
        json!({
            "schema": "dcc-cua.policy.v1",
            "enforcement": "enforce",
            "default_decision": decision
        })
        .to_string(),
    )
    .expect("write policy");
    let host = PolicyBackedConfirmationHost::from_policy_file_strict(&policy_path, None);
    let mut request = sample_request("click");
    request.action = json!({
        "action": "click",
        "input_kind": "semantic",
        "authorization_category": "plugin_trust"
    });
    assert_eq!(
        authorize_action_confirmation(Some(&host), true, request).await,
        expected
    );
}
