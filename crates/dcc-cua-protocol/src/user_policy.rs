//! User-configurable declarative policy engine (`dcc-cua.policy.v1`).
//!
//! Stored in `$DCC_CUA_HOME/policy.json` (default `~/.dcc-cua/policy.json`).
//! Enforcement defaults to [`PolicyEnforcementMode::Enforce`] (enabled) and can be
//! switched to `audit_only` or `disabled` via config or the CUA-owned
//! `DCC_CUA_POLICY_ENFORCEMENT` environment variable. Consumer-specific
//! configuration must be mapped explicitly by the embedding application.

use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

pub const USER_POLICY_SCHEMA_V1: &str = "dcc-cua.policy.v1";
pub const ENV_DCC_CUA_POLICY_ENFORCEMENT: &str = "DCC_CUA_POLICY_ENFORCEMENT";
/// Legacy consumer variable name, retained for source compatibility.
/// The CUA policy loader does not read this variable.
pub const ENV_DCC_MCP_POLICY_ENFORCEMENT: &str = "DCC_MCP_POLICY_ENFORCEMENT";
/// Legacy consumer variable name, retained for source compatibility.
/// The CUA policy loader does not read this variable.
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
#[serde(deny_unknown_fields)]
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
    ///
    /// On Windows, `USERPROFILE` takes precedence over `HOME` because DCC hosts (Blender, Maya,
    /// Houdini) and Git Bash often override `HOME` (e.g. to `Documents`) while user config lives
    /// under `%USERPROFILE%\.dcc-cua\policy.json`.
    #[must_use]
    pub fn default_policy_path() -> Option<PathBuf> {
        let dcc_cua_home = std::env::var("DCC_CUA_HOME").ok();
        let userprofile = std::env::var("USERPROFILE").ok();
        let home = std::env::var("HOME").ok();
        Self::resolve_default_policy_path(
            dcc_cua_home.as_deref(),
            userprofile.as_deref(),
            home.as_deref(),
        )
    }

    /// Resolve the default policy path from explicit environment values.
    #[must_use]
    pub fn resolve_default_policy_path(
        dcc_cua_home: Option<&str>,
        userprofile: Option<&str>,
        home: Option<&str>,
    ) -> Option<PathBuf> {
        if let Some(dir) = dcc_cua_home.filter(|v| !v.trim().is_empty()) {
            return Some(PathBuf::from(dir).join("policy.json"));
        }
        #[cfg(windows)]
        let user_home = userprofile
            .filter(|v| !v.trim().is_empty())
            .or_else(|| home.filter(|v| !v.trim().is_empty()))?;
        #[cfg(not(windows))]
        let user_home = home
            .filter(|v| !v.trim().is_empty())
            .or_else(|| userprofile.filter(|v| !v.trim().is_empty()))?;
        Some(
            PathBuf::from(user_home)
                .join(".dcc-cua")
                .join("policy.json"),
        )
    }

    /// Apply the explicit CUA-owned environment override, if valid.
    /// Do not inherit another product's enforcement setting.
    #[must_use]
    pub fn with_env_override(mut self) -> Self {
        let env_val = std::env::var(ENV_DCC_CUA_POLICY_ENFORCEMENT).ok();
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

    /// Load from `$DCC_CUA_HOME/policy.json` (or `~/.dcc-cua/policy.json`), propagating
    /// parse/IO errors so invalid configuration fails closed.
    pub fn from_default_location() -> Result<Self, std::io::Error> {
        let config = match UserPolicyConfig::default_policy_path() {
            Some(path) => UserPolicyConfig::load_json_file(&path)?,
            None => UserPolicyConfig::default(),
        };
        Ok(Self::new(config.with_env_override()))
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
                Some(req_origin) if origin_matches(origin, req_origin) => {}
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

fn parse_origin_and_path(raw: &str) -> Option<(String, String, u16, &str)> {
    let (scheme_raw, rest) = raw.trim().split_once("://")?;
    let scheme = scheme_raw.to_ascii_lowercase();
    let default_port = match scheme.as_str() {
        "http" => 80,
        "https" => 443,
        _ => return None,
    };
    let (authority, path) = match rest.find(['/', '?', '#']) {
        Some(idx) => (&rest[..idx], &rest[idx..]),
        None => (rest, ""),
    };
    if authority.is_empty() || authority.contains('@') {
        return None;
    }
    let (host, port) =
        if let Some(bracket_end) = authority.strip_prefix('[').and_then(|s| s.find(']')) {
            let host = &authority[..=bracket_end + 1];
            let after = &authority[bracket_end + 2..];
            let port = if let Some(p) = after.strip_prefix(':') {
                p.parse::<u16>().ok()?
            } else if after.is_empty() {
                default_port
            } else {
                return None;
            };
            (host.to_ascii_lowercase(), port)
        } else if let Some((h, p)) = authority.rsplit_once(':') {
            if h.is_empty() {
                return None;
            }
            (h.to_ascii_lowercase(), p.parse::<u16>().ok()?)
        } else {
            (authority.to_ascii_lowercase(), default_port)
        };
    if host.is_empty() {
        return None;
    }
    Some((scheme, host, port, path))
}

fn origin_matches(rule_origin: &str, req_origin: &str) -> bool {
    let Some((r_scheme, r_host, r_port, r_path)) = parse_origin_and_path(rule_origin) else {
        return false;
    };
    let Some((q_scheme, q_host, q_port, q_path)) = parse_origin_and_path(req_origin) else {
        return false;
    };
    if r_scheme != q_scheme || r_host != q_host || r_port != q_port {
        return false;
    }
    let r_path = r_path.trim_end_matches('/');
    if r_path.is_empty() {
        return true;
    }
    q_path == r_path || q_path.starts_with(&format!("{r_path}/"))
}
