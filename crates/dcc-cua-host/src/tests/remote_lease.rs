use crate::remote_lease::DesktopLease;
use dcc_cua_core::ComputerUseErrorCode;
use rstest::rstest;
use serde_json::json;

fn probe() -> serde_json::Value {
    json!({
        "interactive_session_id": 42,
        "execution_context": {
            "window_station": {"name": "WinSta0"},
            "thread_desktop": {"name": "Default", "receives_input": true}
        },
        "input_desktop": "Default",
        "input_surface_ready": true
    })
}

fn state() -> serde_json::Value {
    json!({
        "pid": 7,
        "window_id": 11,
        "process_creation_time_100ns": 99,
        "is_foreground": true
    })
}

#[rstest]
fn lease_renews_and_advances_transition_sequence() {
    let mut lease = DesktopLease::new(&probe(), &state(), "obs-1".into());
    assert_eq!(lease.transition_sequence, 1);
    lease.rebind(&probe(), &state(), "obs-2".into());
    assert_eq!(lease.transition_sequence, 2);
    assert_eq!(lease.observation_id, "obs-2");
}

#[rstest]
fn desktop_drift_requires_fresh_observation_and_reports_reason() {
    let lease = DesktopLease::new(&probe(), &state(), "obs-1".into());
    let mut changed = probe();
    changed["input_desktop"] = json!("Other");
    let error = lease.preflight(&changed, &state()).unwrap_err();
    assert_eq!(error.code, ComputerUseErrorCode::FreshObservationRequired);
    assert_eq!(
        error.details.unwrap().recovery_reason.as_deref(),
        Some("desktop_ownership_mismatch")
    );
}

#[rstest]
fn five_step_remote_sequence_keeps_one_lease_until_rebind() {
    let mut lease = DesktopLease::new(&probe(), &state(), "observe-1".into());
    for observation in ["click-1", "observe-2", "type-1", "observe-3"] {
        assert!(lease.preflight(&probe(), &state()).is_ok());
        lease.rebind(&probe(), &state(), observation.into());
    }
    assert_eq!(lease.transition_sequence, 5);
}

#[rstest]
#[case(json!({"session_state": "refresh"}), "session_refresh")]
#[case(json!({"root_overlap": true}), "root_overlap")]
#[case(json!({"is_foreground": false}), "target_not_foreground")]
#[case(json!({"pid": 8}), "stale_hwnd")]
fn drift_classification_is_recoverable_and_does_not_send_input(
    #[case] changed_state: serde_json::Value,
    #[case] expected_reason: &str,
) {
    let lease = DesktopLease::new(&probe(), &state(), "obs-1".into());
    let error = lease.preflight(&probe(), &changed_state).unwrap_err();
    assert_eq!(
        error.details.unwrap().recovery_reason.as_deref(),
        Some(expected_reason)
    );
}
