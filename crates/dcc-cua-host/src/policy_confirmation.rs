//! Constructor-owned [`TrustedActionConfirmationHost`] backed by a user-editable
//! `dcc-cua.policy.v1` JSON file and environment enforcement toggle.
//!
//! When an action matches a user `allow` rule (or `enforcement` is set to
//! `audit_only` / `disabled`), it is approved automatically without code changes.
//! Otherwise, `ask` delegates to an optional interactive fallback host (such as
//! DCC-MCP Desktop), or fails closed as `approval_required` if none is attached.

use std::path::PathBuf;
use std::sync::Arc;

use async_trait::async_trait;
use dcc_cua_protocol::user_policy::{PolicyDecision, PolicyRequest, UserPolicyEngine};

use crate::{
    TrustedActionConfirmationAction, TrustedActionConfirmationDecision,
    TrustedActionConfirmationHost, TrustedActionConfirmationHostError,
    TrustedActionConfirmationRequest,
};

pub struct PolicyBackedConfirmationHost {
    policy_path: Option<PathBuf>,
    fallback: Option<Arc<dyn TrustedActionConfirmationHost>>,
}

impl PolicyBackedConfirmationHost {
    /// Load policy from `$DCC_CUA_HOME/policy.json` (or `~/.dcc-cua/policy.json`) on each check.
    #[must_use]
    pub fn from_default_location(fallback: Option<Arc<dyn TrustedActionConfirmationHost>>) -> Self {
        Self {
            policy_path: None,
            fallback,
        }
    }

    /// Load policy from an explicit user-owned JSON file on each check (supports hot edits).
    #[must_use]
    pub fn from_policy_file(
        path: impl Into<PathBuf>,
        fallback: Option<Arc<dyn TrustedActionConfirmationHost>>,
    ) -> Self {
        Self {
            policy_path: Some(path.into()),
            fallback,
        }
    }

    fn load_engine(&self) -> Result<UserPolicyEngine, TrustedActionConfirmationHostError> {
        match &self.policy_path {
            Some(path) => UserPolicyEngine::from_json_file(path).map_err(|err| {
                TrustedActionConfirmationHostError {
                    reason: format!("failed to load user policy file: {err}"),
                }
            }),
            None => Ok(UserPolicyEngine::from_default_location()),
        }
    }

    fn request_to_policy(request: &TrustedActionConfirmationRequest) -> PolicyRequest {
        let action_name = request
            .action
            .get("action")
            .and_then(|v| v.as_str())
            .unwrap_or("unknown")
            .to_owned();
        let category = request
            .action
            .get("authorization_category")
            .and_then(|v| v.as_str())
            .or_else(|| request.action.get("input_kind").and_then(|v| v.as_str()))
            .unwrap_or("action_confirmation")
            .to_owned();
        let origin = request
            .action
            .get("browser_origin")
            .and_then(|v| v.as_str())
            .map(str::to_owned);
        PolicyRequest {
            app: None,
            origin,
            title: Some(request.intent.clone()),
            category,
            action: action_name,
        }
    }
}

#[async_trait]
impl TrustedActionConfirmationHost for PolicyBackedConfirmationHost {
    async fn confirm(
        &self,
        request: TrustedActionConfirmationRequest,
    ) -> Result<TrustedActionConfirmationDecision, TrustedActionConfirmationHostError> {
        let engine = self.load_engine()?;
        let eval = engine.evaluate_now(&Self::request_to_policy(&request));
        match eval.decision {
            PolicyDecision::Allow => Ok(TrustedActionConfirmationDecision {
                request_digest: request.request_digest,
                action: TrustedActionConfirmationAction::Allow,
            }),
            PolicyDecision::Deny => Ok(TrustedActionConfirmationDecision {
                request_digest: request.request_digest,
                action: TrustedActionConfirmationAction::Deny,
            }),
            PolicyDecision::Ask => {
                if let Some(fallback) = &self.fallback {
                    fallback.confirm(request).await
                } else {
                    Err(TrustedActionConfirmationHostError {
                        reason: "action requires interactive user approval".to_owned(),
                    })
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::action_confirmation::{ActionConfirmationOutcome, authorize_action_confirmation};
    use serde_json::json;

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
                "authorization_category": "publishing"
            }),
            request_digest: "digest-abc".to_owned(),
        }
    }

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
                            "title_contains": "dcc-mcp",
                            "categories": ["publishing"],
                            "actions": ["click"]
                        },
                        "decision": "allow"
                    }
                ]
            }"#,
        )
        .expect("write policy");

        let host = PolicyBackedConfirmationHost::from_policy_file(&policy_path, None);

        let allowed =
            authorize_action_confirmation(Some(&host), true, sample_request("click")).await;
        assert_eq!(allowed, ActionConfirmationOutcome::Allowed);

        let requires_approval =
            authorize_action_confirmation(Some(&host), true, sample_request("delete")).await;
        assert_eq!(requires_approval, ActionConfirmationOutcome::Required);
    }
}
