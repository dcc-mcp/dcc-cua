//! Dispatch attribution for companion feedback. Native authority is bound separately.
use agent_buddy_protocol::BuddyRole;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(try_from = "DispatchContext")]
pub struct AgentContext {
    pub session_id: String,
    pub parent_session_id: Option<String>,
    pub role: BuddyRole,
    pub label: Option<String>,
}

#[derive(Deserialize)]
struct DispatchContext {
    session_id: String,
    parent_session_id: Option<String>,
    role: Option<BuddyRole>,
    label: Option<String>,
}

impl TryFrom<DispatchContext> for AgentContext {
    type Error = &'static str;

    fn try_from(context: DispatchContext) -> Result<Self, Self::Error> {
        fn field(value: String) -> Result<String, &'static str> {
            let value = value.trim();
            if value.is_empty() || value.len() > 128 || value.chars().any(char::is_control) {
                return Err("invalid agent context field");
            }
            Ok(value.to_owned())
        }
        let session_id = field(context.session_id)?;
        let parent_session_id = context.parent_session_id.map(field).transpose()?;
        if parent_session_id.as_ref() == Some(&session_id) {
            return Err("agent context cannot parent itself");
        }
        Ok(Self {
            session_id,
            parent_session_id,
            role: context.role.unwrap_or_default(),
            label: context.label.map(field).transpose()?,
        })
    }
}

impl AgentContext {
    /// An implicit CLI attachment has no dispatch id. Use a stable, opaque
    /// per-thread/per-window presentation key instead of a fresh UUID per call.
    /// Never send the host thread id to the daemon, or use it for authorization.
    pub fn window_feedback(thread: &str, pid: u32, hwnd: u64) -> Option<Self> {
        use sha2::{Digest, Sha256};
        let thread = thread.trim();
        if thread.is_empty()
            || thread.len() > 256
            || thread.chars().any(char::is_control)
            || pid == 0
            || hwnd == 0
        {
            return None;
        }
        let digest = Sha256::new()
            .chain_update(b"dcc-buddy/window/v1")
            .chain_update(pid.to_le_bytes())
            .chain_update(hwnd.to_le_bytes())
            .chain_update(thread.as_bytes())
            .finalize();
        Some(Self {
            session_id: format!("cua-{digest:x}"),
            role: BuddyRole::Lead,
            parent_session_id: None,
            label: None,
        })
    }

    pub fn resolve(metadata: Option<&serde_json::Value>) -> Result<Option<Self>, String> {
        Self::resolve_with(metadata, |key| std::env::var(key).ok())
    }

    fn resolve_with(
        metadata: Option<&serde_json::Value>,
        env: impl Fn(&str) -> Option<String>,
    ) -> Result<Option<Self>, String> {
        let mut fields = match metadata {
            Some(value) => value
                .as_object()
                .ok_or("agent context must be an object")?
                .clone(),
            None => serde_json::Map::new(),
        };
        let session = env("DCC_MCP_AGENT_SESSION_ID");
        if let (Some(id), Some(inherited)) = (fields.get("session_id"), session.as_ref())
            && id.as_str().map(str::trim) != Some(inherited.trim())
        {
            return Err("agent context session_id conflicts with DCC_MCP_AGENT_SESSION_ID".into());
        }
        if !fields.contains_key("session_id") {
            match session {
                Some(id) => {
                    fields.insert("session_id".into(), id.into());
                }
                None if metadata.is_none() => return Ok(None),
                None => return Err("agent context requires session_id".into()),
            }
        }
        for (key, variable) in [
            ("parent_session_id", "DCC_MCP_AGENT_PARENT_SESSION_ID"),
            ("role", "DCC_MCP_AGENT_ROLE"),
            ("label", "DCC_MCP_AGENT_LABEL"),
        ] {
            if !fields.contains_key(key)
                && let Some(value) = env(variable)
            {
                fields.insert(key.into(), value.into());
            }
        }
        serde_json::from_value(fields.into())
            .map(Some)
            .map_err(|error| format!("invalid agent context: {error}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn feedback_follows_logical_thread_and_exact_window_only() {
        let key = |thread, pid, hwnd| {
            AgentContext::window_feedback(thread, pid, hwnd)
                .unwrap()
                .session_id
        };
        let owner = key("opaque-thread", 2, 3);
        assert_eq!(owner, key(" opaque-thread ", 2, 3));
        assert_ne!(owner, key("different", 2, 3));
        assert_ne!(owner, key("opaque-thread", 4, 3));
        assert_ne!(owner, key("opaque-thread", 2, 4));
        assert!(!owner.contains("opaque-thread"));
        assert!(AgentContext::window_feedback("", 2, 3).is_none());
        assert!(AgentContext::window_feedback("x", 0, 3).is_none());
    }
}
