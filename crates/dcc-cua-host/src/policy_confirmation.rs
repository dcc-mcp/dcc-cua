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
    apply_env_override: bool,
    fallback: Option<Arc<dyn TrustedActionConfirmationHost>>,
}

impl PolicyBackedConfirmationHost {
    /// Load policy from `$DCC_CUA_HOME/policy.json` (or `~/.dcc-cua/policy.json`) on each check.
    #[must_use]
    pub fn from_default_location(fallback: Option<Arc<dyn TrustedActionConfirmationHost>>) -> Self {
        Self {
            policy_path: None,
            apply_env_override: true,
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
            apply_env_override: true,
            fallback,
        }
    }

    /// Load policy from an explicit file without inheriting process environment overrides.
    #[must_use]
    pub fn from_policy_file_strict(
        path: impl Into<PathBuf>,
        fallback: Option<Arc<dyn TrustedActionConfirmationHost>>,
    ) -> Self {
        Self {
            policy_path: Some(path.into()),
            apply_env_override: false,
            fallback,
        }
    }

    fn load_engine(&self) -> Result<UserPolicyEngine, TrustedActionConfirmationHostError> {
        match &self.policy_path {
            Some(path) if self.apply_env_override => UserPolicyEngine::from_json_file(path)
                .map_err(|err| TrustedActionConfirmationHostError {
                    reason: format!("failed to load user policy file: {err}"),
                }),
            Some(path) => {
                let config = dcc_cua_protocol::user_policy::UserPolicyConfig::load_json_file(path)
                    .map_err(|err| TrustedActionConfirmationHostError {
                        reason: format!("failed to load user policy file: {err}"),
                    })?;
                Ok(UserPolicyEngine::new(config))
            }
            None => UserPolicyEngine::from_default_location().map_err(|err| {
                TrustedActionConfirmationHostError {
                    reason: format!("failed to load default user policy: {err}"),
                }
            }),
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
        // Never populate `title` from caller-controlled `request.intent` (prevents spoofing
        // `title_contains` rules). Only trusted observed metadata may populate `app` / `title`.
        PolicyRequest {
            app: None,
            origin,
            title: None,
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
        let policy_request = Self::request_to_policy(&request);
        let eval = engine.evaluate_now(&policy_request);
        // A generic saved Allow cannot stand in for exact plug-in trust confirmation.
        let decision = if policy_request.category == "plugin_trust"
            && eval.decision == PolicyDecision::Allow
        {
            PolicyDecision::Ask
        } else {
            eval.decision
        };
        match decision {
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
