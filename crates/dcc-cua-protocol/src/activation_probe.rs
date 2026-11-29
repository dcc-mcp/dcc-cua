//! Content-free measurements of one failed native activation queue probe.
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ActivationProbeRole {
    Target,
    Foreground,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ActivationProbePhase {
    BeforeInputAttachment,
    FinalSynchronization,
}

/// Observations only. No window identity, content, or input authority is conveyed.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ActivationProbeDiagnostic {
    pub role: ActivationProbeRole,
    pub phase: ActivationProbePhase,
    pub elapsed_micros: u64,
    pub timeout_ms: u32,
    /// GetLastError immediately after the failed call, cleared before dispatch.
    /// Zero means Windows supplied no extended error.
    pub os_error: u32,
}

#[cfg(test)]
mod tests;
