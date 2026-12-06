//! User-configurable declarative policy engine (`dcc-cua.policy.v1`).
//!
//! Stored in `$DCC_CUA_HOME/policy.json` (default `~/.dcc-cua/policy.json`).
//! Enforcement defaults to [`PolicyEnforcementMode::Enforce`] (enabled) and can be
//! switched to `audit_only` or `disabled` via config or environment variables
//! (`DCC_CUA_POLICY_ENFORCEMENT` / `DCC_MCP_POLICY_ENFORCEMENT` /
//! `CUEMESH_POLICY_ENFORCEMENT`) without code changes.

use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

pub const USER_POLICY_SCHEMA_V1: &str = "dcc-cua.policy.v1";
pub const ENV_DCC_CUA_POLICY_ENFORCEMENT: &str = "DCC_CUA_POLICY_ENFORCEMENT";
pub const ENV_DCC_MCP_POLICY_ENFORCEMENT: &str = "DCC_MCP_POLICY_ENFORCEMENT";
pub const ENV_CUEMESH_POLICY_ENFORCEMENT: &str = "CUEMESH_POLICY_ENFORCEMENT";

/// Global policy enforcement mode. Defaults to [`PolicyEnforcementMode::Enforce`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PolicyEnforcementMode {
    #[default]
    Enforce,
    AuditOnly,
    Disabled,
}

impl PolicyEnforcementMode {
    #[must_use]
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "enforce" | "on" | "true" | "1" => Some(Self::Enforce),
            "audit_only" | "audit" | "permissive" => Some(Self::AuditOnly),
            "disabled" | "off" | "false" | "0" => Some(Self::Disabled),
            _ => None,
        }
    }
}

/// Decision returned by [`UserPolicyEngine::evaluate`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PolicyDecision {
    Allow,
    #[default]
    Ask,
    Deny,
}

/// Match predicates for one [`UserPolicyRule`]. Empty fields act as wildcards.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct UserPolicyMatch {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub app: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub origin: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title_contains: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub categories: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub actions: Vec<String>,
}

/// One user-configured allow/ask/deny rule.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UserPolicyRule {
    pub id: String,
    #[serde(rename = "match")]
    pub matcher: UserPolicyMatch,
    pub decision: PolicyDecision,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at_unix: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

/// Declarative policy configuration loaded from `$DCC_CUA_HOME/policy.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UserPolicyConfig {
    #[serde(default = "default_policy_schema")]
    pub schema: String,
    #[serde(default)]
    pub enforcement: PolicyEnforcementMode,
    #[serde(default)]
    pub default_decision: PolicyDecision,
    #[serde(default)]
    pub rules: Vec<UserPolicyRule>,
}

fn default_policy_schema() -> String {
    USER_POLICY_SCHEMA_V1.to_owned()
}

impl Default for UserPolicyConfig {
    fn default() -> Self {
        Self {
            schema: USER_POLICY_SCHEMA_V1.to_owned(),
            enforcement: PolicyEnforcementMode::Enforce,
            default_decision: PolicyDecision::Ask,
            rules: Vec::new(),
        }
    }
}

impl UserPolicyConfig {
    /// Resolve default user policy path (`$DCC_CUA_HOME/policy.json` or `~/.dcc-cua/policy.json`).
    #[must_use]
    pub fn default_policy_path() -> Option<PathBuf> {
        if let Ok(home) = std::env::var("DCC_CUA_HOME")
            && !home.trim().is_empty()
        {
            return Some(PathBuf::from(home).join("policy.json"));
        }
        let user_home = std::env::var("HOME")
            .ok()
            .or_else(|| std::env::var("USERPROFILE").ok())?;
        if user_home.trim().is_empty() {
            return None;
        }
        Some(
            PathBuf::from(user_home)
                .join(".dcc-cua")
                .join("policy.json"),
        )
    }

    /// Apply `DCC_CUA_POLICY_ENFORCEMENT` / `DCC_MCP_POLICY_ENFORCEMENT` /
    /// `CUEMESH_POLICY_ENFORCEMENT` if set.
    #[must_use]
    pub fn with_env_override(mut self) -> Self {
        let env_val = std::env::var(ENV_DCC_CUA_POLICY_ENFORCEMENT)
            .ok()
            .or_else(|| std::env::var(ENV_DCC_MCP_POLICY_ENFORCEMENT).ok())
            .or_else(|| std::env::var(ENV_CUEMESH_POLICY_ENFORCEMENT).ok());
        if let Some(mode) = env_val.as_deref().and_then(PolicyEnforcementMode::parse) {
            self.enforcement = mode;
        }
        self
    }

    /// Load a JSON policy file, falling back to [`UserPolicyConfig::default`] when absent.
    pub fn load_json_file(path: &Path) -> Result<Self, std::io::Error> {
        match std::fs::read_to_string(path) {
            Ok(raw) => serde_json::from_str(&raw)
                .map_err(|err| std::io::Error::new(std::io::ErrorKind::InvalidData, err)),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(err) => Err(err),
        }
    }
}

/// Request attributes evaluated against [`UserPolicyEngine`].
#[derive(Debug, Clone, Default)]
pub struct PolicyRequest {
    pub app: Option<String>,
    pub origin: Option<String>,
    pub title: Option<String>,
    pub category: String,
    pub action: String,
}

/// Evaluation outcome preserving effective decision, raw decision, and matched rule ID.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PolicyEvaluation {
    pub decision: PolicyDecision,
    pub raw_decision: PolicyDecision,
    pub enforcement: PolicyEnforcementMode,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub matched_rule_id: Option<String>,
}

/// Reusable policy evaluator for `dcc-cua`.
#[derive(Debug, Clone, Default)]
pub struct UserPolicyEngine {
    config: UserPolicyConfig,
}

impl UserPolicyEngine {
    #[must_use]
    pub fn new(config: UserPolicyConfig) -> Self {
        Self { config }
    }

    pub fn from_json_file(path: &Path) -> Result<Self, std::io::Error> {
        Ok(Self::new(
            UserPolicyConfig::load_json_file(path)?.with_env_override(),
        ))
    }

    #[must_use]
    pub fn from_default_location() -> Self {
        let loaded = UserPolicyConfig::default_policy_path()
            .and_then(|path| UserPolicyConfig::load_json_file(&path).ok())
            .unwrap_or_default();
        Self::new(loaded.with_env_override())
    }

    #[must_use]
    pub fn config(&self) -> &UserPolicyConfig {
        &self.config
    }

    #[must_use]
    pub fn evaluate_now(&self, req: &PolicyRequest) -> PolicyEvaluation {
        let now_unix = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        self.evaluate(req, now_unix)
    }

    #[must_use]
    pub fn evaluate(&self, req: &PolicyRequest, now_unix: u64) -> PolicyEvaluation {
        if self.config.enforcement == PolicyEnforcementMode::Disabled {
            return PolicyEvaluation {
                decision: PolicyDecision::Allow,
                raw_decision: PolicyDecision::Allow,
                enforcement: PolicyEnforcementMode::Disabled,
                matched_rule_id: None,
            };
        }

        let mut matched_rule_id = None;
        let mut raw_decision = self.config.default_decision;

        for rule in &self.config.rules {
            if let Some(exp) = rule.expires_at_unix
                && exp < now_unix
            {
                continue;
            }
            if Self::matches(&rule.matcher, req) {
                matched_rule_id = Some(rule.id.clone());
                raw_decision = rule.decision;
                break;
            }
        }

        let decision = match self.config.enforcement {
            PolicyEnforcementMode::Enforce => raw_decision,
            PolicyEnforcementMode::AuditOnly | PolicyEnforcementMode::Disabled => {
                PolicyDecision::Allow
            }
        };

        PolicyEvaluation {
            decision,
            raw_decision,
            enforcement: self.config.enforcement,
            matched_rule_id,
        }
    }

    fn matches(m: &UserPolicyMatch, req: &PolicyRequest) -> bool {
        if let Some(app) = &m.app {
            match &req.app {
                Some(req_app) if req_app.eq_ignore_ascii_case(app) => {}
                _ => return false,
            }
        }
        if let Some(origin) = &m.origin {
            match &req.origin {
                Some(req_origin)
                    if req_origin.eq_ignore_ascii_case(origin)
                        || req_origin
                            .to_ascii_lowercase()
                            .starts_with(&origin.to_ascii_lowercase()) => {}
                _ => return false,
            }
        }
        if let Some(needle) = &m.title_contains {
            match &req.title {
                Some(title)
                    if title
                        .to_ascii_lowercase()
                        .contains(&needle.to_ascii_lowercase()) => {}
                _ => return false,
            }
        }
        if !m.categories.is_empty()
            && !m
                .categories
                .iter()
                .any(|c| c.eq_ignore_ascii_case(&req.category))
        {
            return false;
        }
        if !m.actions.is_empty()
            && !m
                .actions
                .iter()
                .any(|a| a.eq_ignore_ascii_case(&req.action))
        {
            return false;
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_pypi_rule_and_respects_ttl_and_disabled_mode() {
        let now = 1_765_000_000;
        let engine = UserPolicyEngine::new(UserPolicyConfig {
            rules: vec![UserPolicyRule {
                id: "allow-pypi-dcc-mcp".to_owned(),
                matcher: UserPolicyMatch {
                    app: Some("chrome.exe".to_owned()),
                    origin: Some("https://pypi.org".to_owned()),
                    title_contains: Some("dcc-mcp".to_owned()),
                    categories: vec!["publishing".to_owned()],
                    actions: vec!["click".to_owned(), "type".to_owned()],
                },
                decision: PolicyDecision::Allow,
                expires_at_unix: Some(now + 600),
                note: None,
            }],
            ..Default::default()
        });

        let ok = engine.evaluate(
            &PolicyRequest {
                app: Some("chrome.exe".to_owned()),
                origin: Some("https://pypi.org/manage/organization/dcc-mcp/publishing/".to_owned()),
                title: Some("Trusted Publisher Management for 'dcc-mcp' · PyPI".to_owned()),
                category: "publishing".to_owned(),
                action: "click".to_owned(),
            },
            now,
        );
        assert_eq!(ok.decision, PolicyDecision::Allow);

        let expired = engine.evaluate(
            &PolicyRequest {
                app: Some("chrome.exe".to_owned()),
                origin: Some("https://pypi.org/manage/organization/dcc-mcp/publishing/".to_owned()),
                title: Some("Trusted Publisher Management for 'dcc-mcp' · PyPI".to_owned()),
                category: "publishing".to_owned(),
                action: "click".to_owned(),
            },
            now + 601,
        );
        assert_eq!(expired.decision, PolicyDecision::Ask);

        let disabled = UserPolicyEngine::new(UserPolicyConfig {
            enforcement: PolicyEnforcementMode::Disabled,
            default_decision: PolicyDecision::Deny,
            ..Default::default()
        })
        .evaluate(
            &PolicyRequest {
                category: "publishing".to_owned(),
                action: "click".to_owned(),
                ..Default::default()
            },
            now,
        );
        assert_eq!(disabled.decision, PolicyDecision::Allow);
    }
}
