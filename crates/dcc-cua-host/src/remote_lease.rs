//! Read-only continuity checks for multi-step remote desktop sessions.

use dcc_cua_core::{ComputerUseError, ComputerUseErrorCode};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum DesktopLeaseReason {
    SessionRefresh,
    DesktopOwnershipMismatch,
    RootOverlap,
    TargetNotForeground,
    StaleHwnd,
}

impl DesktopLeaseReason {
    fn as_str(self) -> &'static str {
        match self {
            Self::SessionRefresh => "session_refresh",
            Self::DesktopOwnershipMismatch => "desktop_ownership_mismatch",
            Self::RootOverlap => "root_overlap",
            Self::TargetNotForeground => "target_not_foreground",
            Self::StaleHwnd => "stale_hwnd",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct DesktopLeaseFingerprint {
    pub(crate) session_state: Option<Value>,
    pub(crate) interactive_session: Option<Value>,
    pub(crate) window_station: Option<Value>,
    pub(crate) desktop: Option<Value>,
    pub(crate) input_desktop: Option<Value>,
    pub(crate) input_surface_ready: Option<Value>,
    pub(crate) input_ready: Option<Value>,
    pub(crate) probe_success: Option<Value>,
    pub(crate) receives_input: Option<Value>,
    pub(crate) process_id: Option<Value>,
    pub(crate) process_creation_time_100ns: Option<Value>,
    pub(crate) native_instance: Option<Value>,
    pub(crate) window_handle: Option<Value>,
    pub(crate) foreground: Option<Value>,
    pub(crate) occlusion: Option<Value>,
    pub(crate) root_overlap: Option<Value>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct DesktopLeasePolicy {
    pub(crate) check_foreground: bool,
    pub(crate) check_root_overlap: bool,
}

impl DesktopLeasePolicy {
    pub(crate) fn merge(self, other: Self) -> Self {
        Self {
            check_foreground: self.check_foreground || other.check_foreground,
            check_root_overlap: self.check_root_overlap || other.check_root_overlap,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct DesktopLease {
    pub(crate) fingerprint: DesktopLeaseFingerprint,
    pub(crate) transition_sequence: u64,
    pub(crate) observation_id: String,
}

impl DesktopLeaseFingerprint {
    pub(crate) fn from_probe(probe: &Value, state: &Value) -> Self {
        let probe_path = |path: &[&str]| {
            path.iter()
                .try_fold(probe, |value, key| value.get(*key))
                .cloned()
        };
        let state_path = |path: &[&str]| {
            path.iter()
                .try_fold(state, |value, key| value.get(*key))
                .cloned()
        };
        let value = |key: &str| probe.get(key).cloned();
        let state_value = |key: &str| state.get(key).cloned();
        let provenance = state.get("capture_provenance").unwrap_or(&Value::Null);
        let provenance_value = |key: &str| provenance.get(key).cloned();
        Self {
            session_state: value("session_state")
                .or_else(|| value("code"))
                .or_else(|| state_value("session_state")),
            // A WTS state (e.g. zero for active) is shared by sessions. Keep
            // missing Windows identity distinct from a non-Windows probe.
            interactive_session: value("interactive_session_id")
                .or_else(|| probe.get("session_state_code").map(|_| Value::Null)),
            window_station: probe_path(&["execution_context", "window_station", "name"]),
            desktop: probe_path(&["execution_context", "thread_desktop", "name"]),
            input_desktop: value("input_desktop"),
            input_surface_ready: value("input_surface_ready"),
            input_ready: value("input_ready"),
            probe_success: value("success"),
            receives_input: probe_path(&["execution_context", "thread_desktop", "receives_input"]),
            process_id: state_value("process_id").or_else(|| state_value("pid")),
            process_creation_time_100ns: state_path(&[
                "native_instance",
                "process_creation_time_100ns",
            ])
            .or_else(|| {
                state_path(&[
                    "capture_provenance",
                    "native_instance",
                    "process_creation_time_100ns",
                ])
            })
            .or_else(|| state_value("process_creation_time_100ns"))
            .or_else(|| provenance_value("process_creation_time_100ns")),
            native_instance: state_value("native_instance")
                .or_else(|| state_path(&["capture_provenance", "native_instance"])),
            window_handle: state_value("window_handle").or_else(|| state_value("window_id")),
            foreground: state_value("foreground")
                .or_else(|| state_value("is_foreground"))
                .or_else(|| provenance_value("actual_foreground")),
            occlusion: state_value("occlusion").or_else(|| provenance_value("occlusion")),
            root_overlap: state_value("root_overlap").or_else(|| provenance_value("root_overlap")),
        }
    }

    fn probe_ownership_unready(&self) -> bool {
        // Neither the service session nor the current-session sentinel
        // identifies a concrete interactive desktop.
        self.interactive_session.as_ref().is_some_and(|id| {
            !id.as_u64()
                .is_some_and(|id| id > 0 && id < u64::from(u32::MAX))
        }) || self.probe_success == Some(Value::Bool(false))
            || self.input_ready == Some(Value::Bool(false))
            || self.receives_input == Some(Value::Bool(false))
            || self.input_surface_ready == Some(Value::Bool(false))
    }

    fn desktop_matches(&self, current: &Self) -> bool {
        self.session_state == current.session_state
            && self.interactive_session == current.interactive_session
            && self.window_station == current.window_station
            && self.desktop == current.desktop
            && self.input_desktop == current.input_desktop
            && self.input_surface_ready == current.input_surface_ready
            && self.input_ready == current.input_ready
            && self.probe_success == current.probe_success
            && self.receives_input == current.receives_input
    }

    fn is_root_overlap(&self) -> bool {
        self.root_overlap == Some(Value::Bool(true))
            || self.occlusion == Some(Value::String("root_overlap".into()))
    }

    fn drift_reason(
        &self,
        current: &Self,
        policy: DesktopLeasePolicy,
    ) -> Option<DesktopLeaseReason> {
        if self.session_state != current.session_state {
            return Some(DesktopLeaseReason::SessionRefresh);
        }
        if !self.desktop_matches(current) || current.probe_ownership_unready() {
            return Some(DesktopLeaseReason::DesktopOwnershipMismatch);
        }
        if self.process_id != current.process_id
            || self.process_creation_time_100ns != current.process_creation_time_100ns
            || self.native_instance != current.native_instance
            || self.window_handle != current.window_handle
        {
            return Some(DesktopLeaseReason::StaleHwnd);
        }
        if policy.check_root_overlap && !self.is_root_overlap() && current.is_root_overlap() {
            return Some(DesktopLeaseReason::RootOverlap);
        }
        if policy.check_foreground
            && self.foreground == Some(Value::Bool(true))
            && current.foreground == Some(Value::Bool(false))
        {
            return Some(DesktopLeaseReason::TargetNotForeground);
        }
        None
    }
}

impl DesktopLease {
    pub(crate) fn new(probe: &Value, state: &Value, observation_id: String) -> Self {
        Self {
            fingerprint: DesktopLeaseFingerprint::from_probe(probe, state),
            transition_sequence: 1,
            observation_id,
        }
    }

    pub(crate) fn rebind(&mut self, probe: &Value, state: &Value, observation_id: String) {
        self.fingerprint = DesktopLeaseFingerprint::from_probe(probe, state);
        self.transition_sequence = self.transition_sequence.saturating_add(1);
        self.observation_id = observation_id;
    }

    pub(crate) fn preflight_with_policy(
        &self,
        probe: &Value,
        state: &Value,
        policy: DesktopLeasePolicy,
    ) -> Result<Value, ComputerUseError> {
        let current = DesktopLeaseFingerprint::from_probe(probe, state);
        if let Some(reason) = self.fingerprint.drift_reason(&current, policy) {
            return Err(self.drift_error(reason));
        }
        Ok(self.ready_response())
    }

    pub(crate) fn stale_target_error(&self) -> ComputerUseError {
        self.drift_error(DesktopLeaseReason::StaleHwnd)
    }

    pub(crate) fn preflight_desktop(&self, probe: &Value) -> Result<Value, ComputerUseError> {
        let current = DesktopLeaseFingerprint::from_probe(probe, &Value::Null);
        if self.fingerprint.desktop_matches(&current) && !current.probe_ownership_unready() {
            return Ok(self.ready_response());
        }
        let reason = if self.fingerprint.session_state != current.session_state {
            DesktopLeaseReason::SessionRefresh
        } else {
            DesktopLeaseReason::DesktopOwnershipMismatch
        };
        Err(self.drift_error(reason))
    }

    fn ready_response(&self) -> Value {
        json!({
            "status": "ready",
            "lease_transition_sequence": self.transition_sequence,
            "observation_id": self.observation_id,
            "fresh_observation_required": false,
        })
    }

    fn drift_error(&self, reason: DesktopLeaseReason) -> ComputerUseError {
        ComputerUseError::new(
            ComputerUseErrorCode::FreshObservationRequired,
            format!("fresh-observation-required: {}", reason.as_str()),
        )
        .with_details(dcc_cua_core::ComputerUseErrorDetails {
            action_attempted: Some(false),
            input_sent: Some(dcc_cua_core::ComputerUseInputState::NotSent),
            fresh_observation_required: Some(true),
            automatic_rebind: Some(false),
            explicit_rebind_required: Some(true),
            recovery_reason: Some(reason.as_str().into()),
            session_remains_active: Some(true),
            ..Default::default()
        })
    }
}
