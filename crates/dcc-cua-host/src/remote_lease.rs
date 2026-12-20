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
    pub(crate) interactive_session: Option<Value>,
    pub(crate) window_station: Option<Value>,
    pub(crate) desktop: Option<Value>,
    pub(crate) input_desktop: Option<Value>,
    pub(crate) input_surface_ready: Option<Value>,
    pub(crate) process_id: Option<Value>,
    pub(crate) process_creation_time_100ns: Option<Value>,
    pub(crate) window_handle: Option<Value>,
    pub(crate) foreground: Option<Value>,
    pub(crate) occlusion: Option<Value>,
    pub(crate) root_overlap: Option<Value>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct DesktopLease {
    pub(crate) fingerprint: DesktopLeaseFingerprint,
    pub(crate) transition_sequence: u64,
    pub(crate) observation_id: String,
}

impl DesktopLeaseFingerprint {
    pub(crate) fn from_probe(probe: &Value, state: &Value) -> Self {
        let value = |key: &str| probe.get(key).or_else(|| state.get(key)).cloned();
        let state_value = |key: &str| state.get(key).cloned();
        Self {
            interactive_session: value("session_id").or_else(|| value("interactive_session")),
            window_station: value("window_station"),
            desktop: value("desktop").or_else(|| value("desktop_name")),
            input_desktop: value("input_desktop"),
            input_surface_ready: value("input_surface_ready"),
            process_id: state_value("process_id").or_else(|| state_value("pid")),
            process_creation_time_100ns: state_value("process_creation_time_100ns"),
            window_handle: state_value("window_handle").or_else(|| state_value("window_id")),
            foreground: state_value("foreground")
                .or_else(|| state_value("is_foreground"))
                .or_else(|| probe.get("foreground_present").cloned()),
            occlusion: state_value("occlusion"),
            root_overlap: state_value("root_overlap"),
        }
    }

    fn reason_for_change(&self, current: &Self) -> DesktopLeaseReason {
        if self.interactive_session != current.interactive_session
            || self.window_station != current.window_station
            || self.desktop != current.desktop
            || self.input_desktop != current.input_desktop
            || self.input_surface_ready != current.input_surface_ready
        {
            return DesktopLeaseReason::DesktopOwnershipMismatch;
        }
        if current.root_overlap == Some(Value::Bool(true))
            || current.occlusion == Some(Value::String("root_overlap".into()))
        {
            return DesktopLeaseReason::RootOverlap;
        }
        if current.foreground == Some(Value::Bool(false)) {
            return DesktopLeaseReason::TargetNotForeground;
        }
        if self.process_id != current.process_id
            || self.process_creation_time_100ns != current.process_creation_time_100ns
            || self.window_handle != current.window_handle
        {
            return DesktopLeaseReason::StaleHwnd;
        }
        DesktopLeaseReason::SessionRefresh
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

    pub(crate) fn preflight(&self, probe: &Value) -> Result<Value, ComputerUseError> {
        let mut current = self.fingerprint.clone();
        for (slot, key) in [
            (&mut current.interactive_session, "session_id"),
            (&mut current.window_station, "window_station"),
            (&mut current.desktop, "desktop"),
            (&mut current.input_desktop, "input_desktop"),
            (&mut current.input_surface_ready, "input_surface_ready"),
        ] {
            if let Some(value) = probe.get(key) {
                *slot = Some(value.clone());
            }
        }
        if let Some(value) = probe.get("desktop_name") {
            current.desktop = Some(value.clone());
        }
        if self.fingerprint == current {
            return Ok(json!({
                "status": "ready",
                "lease_transition_sequence": self.transition_sequence,
                "observation_id": self.observation_id,
                "fresh_observation_required": false,
            }));
        }
        let reason = self.fingerprint.reason_for_change(&current);
        Err(ComputerUseError::new(
            ComputerUseErrorCode::StaleObservation,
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
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn probe() -> Value {
        json!({
            "session_id": "42",
            "window_station": "WinSta0",
            "desktop": "Default",
            "input_desktop": "Default",
            "input_surface_ready": true
        })
    }

    fn state() -> Value {
        json!({
            "pid": 7,
            "window_id": 11,
            "process_creation_time_100ns": 99,
            "is_foreground": true
        })
    }

    #[test]
    fn lease_renews_and_advances_transition_sequence() {
        let mut lease = DesktopLease::new(&probe(), &state(), "obs-1".into());
        assert_eq!(lease.transition_sequence, 1);
        lease.rebind(&probe(), &state(), "obs-2".into());
        assert_eq!(lease.transition_sequence, 2);
        assert_eq!(lease.observation_id, "obs-2");
    }

    #[test]
    fn desktop_drift_requires_fresh_observation_and_reports_reason() {
        let lease = DesktopLease::new(&probe(), &state(), "obs-1".into());
        let mut changed = probe();
        changed["input_desktop"] = json!("Other");
        let error = lease.preflight(&changed).unwrap_err();
        assert_eq!(error.code, ComputerUseErrorCode::StaleObservation);
        assert_eq!(
            error.details.unwrap().recovery_reason.as_deref(),
            Some("desktop_ownership_mismatch")
        );
    }

    #[test]
    fn five_step_remote_sequence_keeps_one_lease_until_rebind() {
        let mut lease = DesktopLease::new(&probe(), &state(), "observe-1".into());
        for observation in ["click-1", "observe-2", "type-1", "observe-3"] {
            assert!(lease.preflight(&probe()).is_ok());
            lease.rebind(&probe(), &state(), observation.into());
        }
        assert_eq!(lease.transition_sequence, 5);
    }
}
