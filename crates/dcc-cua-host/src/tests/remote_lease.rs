use super::*;
use crate::remote_lease::{DesktopLease, DesktopLeasePolicy};

const STRICT: DesktopLeasePolicy = DesktopLeasePolicy {
    check_foreground: true,
    check_root_overlap: true,
};
const BACKGROUND: DesktopLeasePolicy = DesktopLeasePolicy {
    check_foreground: false,
    check_root_overlap: false,
};
use dcc_cua_core::{ComputerUseErrorCode, ComputerUseInputState, ComputerUseObservation};
use rstest::rstest;
use serde_json::{Value, json};

fn windows_probe() -> Value {
    json!({
        "success": true,
        "code": "interactive_desktop_ready",
        "session_state": "active",
        "session_state_code": 0,
        "interactive_session_id": 42,
        "input_desktop": "Default",
        "foreground_present": true,
        "observation_ready": true,
        "input_ready": true,
        "input_surface_ready": true,
        "local_inventory_ready": true,
        "execution_context": {
            "source": "current_process_and_thread",
            "window_station": {"name": "WinSta0", "error": null},
            "thread_desktop": {
                "name": "Default",
                "error": null,
                "receives_input": true,
                "receives_input_error": null
            },
            "input_desktop": {"name": "Default", "error": null},
            "process_id": 1000,
            "thread_id": 2000
        }
    })
}

fn windows_window_state(foreground: bool, creation_time: u64, root_overlap: bool) -> Value {
    json!({
        "process_id": 42,
        "window_handle": 77,
        "exists": true,
        "visible": true,
        "minimized": false,
        "maximized": false,
        "foreground": foreground,
        "bounds": [0, 0, 800, 600],
        "visible_bounds": [0, 0, 800, 600],
        "dpi": 96,
        "native_instance": {
            "process_creation_time_100ns": creation_time,
            "window_thread_id": 3001,
            "window_class_hash": 12345,
            "owner_window_handle": 0
        },
        "occlusion": if root_overlap { "root_overlap" } else { "clear" },
        "root_overlap": root_overlap,
        "backend": "windows-exact-native-state"
    })
}

fn observation(id: &str) -> ComputerUseObservation {
    ComputerUseObservation {
        observation_id: id.into(),
        window_handle: 77,
        process_id: 42,
        window_title: "Maya".into(),
        width: 800,
        height: 600,
        source_rect: [0, 0, 800, 600],
        capture_backend: "dcc-cua-wgc-exact-window".into(),
        capture_provenance: json!({
            "process_id": 42,
            "window_handle": 77,
            "native_instance": {
                "process_creation_time_100ns": 99,
                "window_thread_id": 3001,
                "window_class_hash": 12345,
                "owner_window_handle": 0
            }
        }),
        session_id: "session-1".into(),
    }
}

fn assert_drift_error(error: dcc_cua_core::ComputerUseError, expected_reason: &str) {
    assert_eq!(error.code, ComputerUseErrorCode::FreshObservationRequired);
    let details = error.details.expect("drift error must include details");
    assert_eq!(details.recovery_reason.as_deref(), Some(expected_reason));
    assert_eq!(details.action_attempted, Some(false));
    assert_eq!(details.input_sent, Some(ComputerUseInputState::NotSent));
    assert_eq!(details.fresh_observation_required, Some(true));
    assert_eq!(details.automatic_rebind, Some(false));
    assert_eq!(details.explicit_rebind_required, Some(true));
}

#[rstest]
fn background_window_does_not_inherit_desktop_foreground_present() {
    let driver = ComputerUseDriver::create().unwrap();
    let mut host = cached_host_session(&driver);
    let probe = windows_probe();
    assert_eq!(probe["foreground_present"], true);
    let background = windows_window_state(false, 99, false);

    // Snapshot renewal with accessibility lacking foreground must still capture
    // real target foreground=false from window state, never foreground_present=true.
    host.renew_remote_lease_with_state(
        &observation("obs-1"),
        &json!({"elements": []}),
        &probe,
        Some(&background),
    );
    let lease = host.remote_lease.as_ref().expect("lease created");
    assert_eq!(lease.fingerprint.foreground, Some(Value::Bool(false)));
    assert_eq!(
        lease.fingerprint.process_creation_time_100ns,
        Some(json!(99))
    );
    assert!(
        lease
            .preflight_with_policy(&probe, &background, STRICT)
            .is_ok()
    );

    // Even when no live window_state is merged, desktop foreground_present must
    // not be treated as target foreground.
    let obs_only = DesktopLease::new(&probe, &json!({"elements": []}), "obs-only".into());
    assert_eq!(obs_only.fingerprint.foreground, None);
}

#[rstest]
fn ten_action_readbacks_advance_the_sequence_without_retaining_old_authority() {
    let driver = ComputerUseDriver::create().unwrap();
    let mut host = cached_host_session(&driver);
    let probe = windows_probe();
    let state = windows_window_state(true, 99, false);
    for turn in 0..10 {
        for (label, expected) in [("before", 2 * turn + 1), ("after", 2 * turn + 2)] {
            if label == "after" {
                host.invalidate_observations();
                host.invalidate_observations();
                assert!(host.remote_lease.is_none());
                assert!(host.latest_observation_id.is_none());
            }
            let id = format!("{label}-{turn}");
            host.renew_remote_lease_with_state(&observation(&id), &json!({}), &probe, Some(&state));
            let lease = host.remote_lease.as_ref().unwrap();
            assert_eq!(lease.transition_sequence, expected);
            assert_eq!(lease.observation_id, id);
        }
    }
}

#[rstest]
fn five_step_remote_sequence_keeps_one_lease_across_renews() {
    let driver = ComputerUseDriver::create().unwrap();
    let mut host = cached_host_session(&driver);
    let probe = windows_probe();
    let state = windows_window_state(false, 99, false);

    let steps = ["observe-1", "click-1", "observe-2", "type-1", "observe-3"];
    host.renew_remote_lease_with_state(
        &observation(steps[0]),
        &json!({"elements": []}),
        &probe,
        Some(&state),
    );
    for step in &steps[1..] {
        assert!(
            host.remote_lease
                .as_ref()
                .unwrap()
                .preflight_with_policy(&probe, &state, STRICT)
                .is_ok()
        );
        host.renew_remote_lease_with_state(
            &observation(step),
            &json!({"elements": []}),
            &probe,
            Some(&state),
        );
    }
    let lease = host.remote_lease.as_ref().unwrap();
    assert_eq!(lease.transition_sequence, 5);
    assert_eq!(lease.observation_id, "observe-3");
}

#[rstest]
fn nested_native_instance_pid_reuse_and_missing_identity_fail_closed() {
    let probe = windows_probe();
    let initial = windows_window_state(true, 99, false);
    let lease = DesktopLease::new(&probe, &initial, "obs-1".into());

    // PID reuse changes nested native_instance.process_creation_time_100ns.
    let reused = windows_window_state(true, 100, false);
    assert_drift_error(
        lease
            .preflight_with_policy(&probe, &reused, STRICT)
            .unwrap_err(),
        "stale_hwnd",
    );

    // Missing nested identity must never silently backfill from the old lease.
    let mut missing = initial;
    missing["native_instance"]
        .as_object_mut()
        .unwrap()
        .remove("process_creation_time_100ns");
    assert_drift_error(
        lease
            .preflight_with_policy(&probe, &missing, STRICT)
            .unwrap_err(),
        "stale_hwnd",
    );
}

#[rstest]
#[case(None)]
#[case(Some(Value::Null))]
#[case(Some(json!(0)))]
#[case(Some(json!(u32::MAX)))]
#[case(Some(json!("42")))]
fn matching_active_states_cannot_replace_session_identity(#[case] session: Option<Value>) {
    let mut probe = windows_probe();
    match session {
        Some(id) => probe["interactive_session_id"] = id,
        None => {
            probe
                .as_object_mut()
                .unwrap()
                .remove("interactive_session_id");
        }
    }
    let state = windows_window_state(true, 99, false);
    let lease = DesktopLease::new(&probe, &state, "obs".into());
    assert_drift_error(
        lease.preflight_desktop(&probe).unwrap_err(),
        "desktop_ownership_mismatch",
    );
    for policy in [STRICT, BACKGROUND] {
        assert_drift_error(
            lease
                .preflight_with_policy(&probe, &state, policy)
                .unwrap_err(),
            "desktop_ownership_mismatch",
        );
    }
}

#[rstest]
fn an_active_session_switch_requires_new_identity_and_observation() {
    let original = windows_probe();
    let state = windows_window_state(true, 99, false);
    let mut lease = DesktopLease::new(&original, &state, "obs-1".into());
    let mut resumed = original.clone();
    resumed["interactive_session_id"] = json!(43);
    assert_drift_error(
        lease.preflight_desktop(&resumed).unwrap_err(),
        "desktop_ownership_mismatch",
    );
    lease.rebind(&resumed, &state, "obs-2".into());
    let ready = lease
        .preflight_with_policy(&resumed, &state, STRICT)
        .unwrap();
    assert_eq!(ready["lease_transition_sequence"], 2);
    assert_eq!(ready["observation_id"], "obs-2");
    assert_drift_error(
        lease.preflight_desktop(&original).unwrap_err(),
        "desktop_ownership_mismatch",
    );
}

#[rstest]
fn execution_context_mismatch_with_input_surface_ready_is_rejected() {
    let probe = windows_probe();
    let state = windows_window_state(true, 99, false);
    let lease = DesktopLease::new(&probe, &state, "obs-1".into());

    // Mirrors Windows apply_execution_context(): success/input_ready/receives_input
    // become false while input_surface_ready remains true.
    let mut mismatched = probe;
    mismatched["success"] = json!(false);
    mismatched["code"] = json!("interactive_desktop_context_mismatch");
    mismatched["input_ready"] = json!(false);
    mismatched["observation_ready"] = json!(false);
    mismatched["input_surface_ready"] = json!(true);
    mismatched["execution_context"]["thread_desktop"]["receives_input"] = json!(false);
    mismatched["execution_context"]["thread_desktop"]["name"] = json!("ScreenSaver");

    assert_drift_error(
        lease
            .preflight_with_policy(&mismatched, &state, STRICT)
            .unwrap_err(),
        "desktop_ownership_mismatch",
    );
    assert_drift_error(
        lease.preflight_desktop(&mismatched).unwrap_err(),
        "desktop_ownership_mismatch",
    );
}

#[rstest]
fn background_and_occluded_stale_hwnd_are_not_misclassified() {
    let probe = windows_probe();

    // Background target PID change classifies as stale_hwnd, not target_not_foreground.
    let bg_state = windows_window_state(false, 99, false);
    let bg_lease = DesktopLease::new(&probe, &bg_state, "obs-1".into());
    let mut bg_changed_pid = bg_state;
    bg_changed_pid["process_id"] = json!(43);
    assert_drift_error(
        bg_lease
            .preflight_with_policy(&probe, &bg_changed_pid, STRICT)
            .unwrap_err(),
        "stale_hwnd",
    );

    // Already-occluded target PID change classifies as stale_hwnd, not root_overlap.
    let occ_state = windows_window_state(false, 99, true);
    let occ_lease = DesktopLease::new(&probe, &occ_state, "obs-1".into());
    let mut occ_changed_pid = occ_state;
    occ_changed_pid["process_id"] = json!(43);
    assert_drift_error(
        occ_lease
            .preflight_with_policy(&probe, &occ_changed_pid, STRICT)
            .unwrap_err(),
        "stale_hwnd",
    );
}

#[rstest]
fn foreground_loss_and_unrelated_root_overlap_classify_accurately() {
    let probe = windows_probe();
    let initial = windows_window_state(true, 99, false);
    let lease = DesktopLease::new(&probe, &initial, "obs-1".into());

    // Trusted buddy overlay exclusion reports root_overlap=false -> ready.
    let with_buddy_overlay = windows_window_state(true, 99, false);
    assert!(
        lease
            .preflight_with_policy(&probe, &with_buddy_overlay, STRICT)
            .is_ok()
    );

    // Unrelated occluding root reports root_overlap=true -> root_overlap.
    let unrelated_overlap = windows_window_state(true, 99, true);
    assert_drift_error(
        lease
            .preflight_with_policy(&probe, &unrelated_overlap, STRICT)
            .unwrap_err(),
        "root_overlap",
    );

    // Foreground window losing focus -> target_not_foreground.
    let lost_focus = windows_window_state(false, 99, false);
    assert_drift_error(
        lease
            .preflight_with_policy(&probe, &lost_focus, STRICT)
            .unwrap_err(),
        "target_not_foreground",
    );

    // Session state transition -> session_refresh.
    let mut disconnected = probe.clone();
    disconnected["session_state"] = json!("disconnected");
    disconnected["success"] = json!(false);
    assert_drift_error(
        lease
            .preflight_with_policy(&disconnected, &initial, STRICT)
            .unwrap_err(),
        "session_refresh",
    );
}

#[rstest]
#[case("execute_action")]
#[case("execute_batch")]
#[case("execute_action_sequence")]
#[tokio::test]
async fn window_action_entrypoints_reject_drifted_lease_before_dispatch(#[case] method: &str) {
    let payload = match method {
        "execute_action" => json!({
            "method": "execute_action",
            "params": {
                "session_id": "session-1",
                "task_grant_id": "grant-1",
                "window_capability": "capability-1",
                "observation_id": "obs-1",
                "accessibility_state_id": "obs-1",
                "action": {
                    "action": "click",
                    "input_kind": "semantic",
                    "intent": "ordinary_edit",
                    "element_token": "tok-1"
                }
            }
        }),
        _ => json!({
            "method": method,
            "params": {
                "session_id": "session-1",
                "task_grant_id": "grant-1",
                "window_capability": "capability-1",
                "observation_id": "obs-1",
                "actions": [{
                    "action": "click",
                    "input_kind": "semantic",
                    "intent": "ordinary_edit",
                    "element_token": "tok-1"
                }]
            }
        }),
    };
    let driver = ComputerUseDriver::create().unwrap();
    let mut sessions = ConnectionSessions::default();
    let mut host = cached_host_session(&driver);
    host.latest_observation_id = Some("obs-1".into());
    host.latest_accessibility_state_id = Some("obs-1".into());

    let probe = dcc_cua_core::interactive_desktop_diagnostic();
    let initial = windows_window_state(true, 99, false);
    let overlapped = windows_window_state(true, 99, true);
    let expected_reason = if probe["success"] == false
        || probe["input_ready"] == false
        || probe["input_surface_ready"] == false
        || probe.pointer("/execution_context/thread_desktop/receives_input")
            == Some(&Value::Bool(false))
    {
        "desktop_ownership_mismatch"
    } else {
        "root_overlap"
    };
    host.remote_lease = Some(DesktopLease::new(&probe, &initial, "obs-1".into()));
    host.session
        .set_synthetic_remote_lease_window_state(overlapped);
    sessions.windows.insert("session-1".into(), host);

    let mut snapshot_transport = Some(SnapshotTransport::BinaryFrame);
    let mut desktop_shared_image = None;
    let cancellation_registry = Arc::new(Mutex::new(HashMap::new()));

    let error = handle_request(
        &driver,
        &mut sessions,
        &mut snapshot_transport,
        &mut desktop_shared_image,
        &cancellation_registry,
        serde_json::from_value(payload).unwrap(),
    )
    .await
    .unwrap_err();

    let HostError::ComputerUse(error) = error else {
        panic!("expected ComputerUse error, got {error:?}");
    };
    assert_drift_error(error, expected_reason);
}

#[rstest]
fn background_semantic_action_ignores_focus_and_overlap_but_checks_identity() {
    let probe = windows_probe();
    let initial = windows_window_state(true, 99, false);
    let lease = DesktopLease::new(&probe, &initial, "obs-1".into());

    let lost_focus_and_overlapped = windows_window_state(false, 99, true);
    assert!(
        lease
            .preflight_with_policy(&probe, &lost_focus_and_overlapped, BACKGROUND)
            .is_ok()
    );
    assert_drift_error(
        lease
            .preflight_with_policy(&probe, &lost_focus_and_overlapped, STRICT)
            .unwrap_err(),
        "root_overlap",
    );

    let reused_pid = windows_window_state(false, 100, true);
    assert_drift_error(
        lease
            .preflight_with_policy(&probe, &reused_pid, BACKGROUND)
            .unwrap_err(),
        "stale_hwnd",
    );

    let bg_semantic: HostAction = serde_json::from_value(json!({
        "action": "set_text",
        "input_kind": "semantic",
        "intent": "ordinary_edit",
        "delivery_mode": "background",
        "text": "ok"
    }))
    .unwrap();
    assert!(!bg_semantic.requires_foreground_lease());

    let bg_raw: HostAction = serde_json::from_value(json!({
        "action": "click",
        "input_kind": "raw_input",
        "intent": "ordinary_edit",
        "delivery_mode": "background",
        "x": 1,
        "y": 1
    }))
    .unwrap();
    assert!(bg_raw.requires_foreground_lease());
    assert!(bg_raw.uses_exact_pointer_route());
    assert_eq!(
        bg_raw.lease_policy(),
        DesktopLeasePolicy {
            check_foreground: true,
            check_root_overlap: false,
        }
    );

    let bg_key: HostAction = serde_json::from_value(json!({
        "action": "key_sequence",
        "input_kind": "raw_input",
        "intent": "ordinary_edit",
        "delivery_mode": "foreground",
        "keys": ["A"]
    }))
    .unwrap();
    assert_eq!(bg_key.lease_policy(), STRICT);
}

#[rstest]
fn exact_pointer_route_defers_root_overlap_but_checks_foreground_and_identity() {
    let probe = windows_probe();
    let initial = windows_window_state(true, 99, false);
    let lease = DesktopLease::new(&probe, &initial, "obs-1".into());
    let pointer_policy = DesktopLeasePolicy {
        check_foreground: true,
        check_root_overlap: false,
    };

    let overlapped_fg = windows_window_state(true, 99, true);
    assert!(
        lease
            .preflight_with_policy(&probe, &overlapped_fg, pointer_policy)
            .is_ok()
    );

    let lost_focus = windows_window_state(false, 99, true);
    assert_drift_error(
        lease
            .preflight_with_policy(&probe, &lost_focus, pointer_policy)
            .unwrap_err(),
        "target_not_foreground",
    );

    let reused_pid = windows_window_state(true, 100, true);
    assert_drift_error(
        lease
            .preflight_with_policy(&probe, &reused_pid, pointer_policy)
            .unwrap_err(),
        "stale_hwnd",
    );

    assert_drift_error(lease.stale_target_error(), "stale_hwnd");
}

#[rstest]
fn foreground_preflight_allows_transient_occlusion_and_focus_gain() {
    let probe = windows_probe();
    let clear_fg = windows_window_state(true, 99, false);
    let lease = DesktopLease::new(&probe, &clear_fg, "obs-1".into());

    let mut unknown_occ = clear_fg.clone();
    unknown_occ["occlusion"] = json!("unknown");
    unknown_occ["root_overlap"] = Value::Null;
    assert!(
        lease
            .preflight_with_policy(&probe, &unknown_occ, STRICT)
            .is_ok()
    );

    let unknown_lease = DesktopLease::new(&probe, &unknown_occ, "obs-2".into());
    assert!(
        unknown_lease
            .preflight_with_policy(&probe, &clear_fg, STRICT)
            .is_ok()
    );

    let overlapped = windows_window_state(true, 99, true);
    let overlapped_lease = DesktopLease::new(&probe, &overlapped, "obs-3".into());
    assert!(
        overlapped_lease
            .preflight_with_policy(&probe, &clear_fg, STRICT)
            .is_ok()
    );

    let bg = windows_window_state(false, 99, false);
    let bg_lease = DesktopLease::new(&probe, &bg, "obs-4".into());
    assert!(
        bg_lease
            .preflight_with_policy(&probe, &clear_fg, STRICT)
            .is_ok()
    );
}

#[rstest]
fn invalidate_observations_clears_remote_lease() {
    let driver = ComputerUseDriver::create().unwrap();
    let mut host = cached_host_session(&driver);
    let probe = windows_probe();
    let state = windows_window_state(false, 99, false);
    host.remote_lease = Some(DesktopLease::new(&probe, &state, "obs-1".into()));

    host.invalidate_observations();
    assert!(host.remote_lease.is_none());
}

#[rstest]
#[case("keypress")]
#[case("key_sequence")]
#[case("type")]
#[case("type_chars")]
fn raw_non_pointer_actions_with_coordinates_do_not_bypass_root_overlap(#[case] action: &str) {
    let mut payload = json!({
        "action": action,
        "input_kind": "raw_input",
        "intent": "ordinary_edit",
        "delivery_mode": "foreground",
        "x": 1,
        "y": 1
    });
    if action == "keypress" || action == "key_sequence" {
        payload["keys"] = json!(["A"]);
    } else {
        payload["text"] = json!("a");
    }
    let parsed: HostAction = serde_json::from_value(payload).unwrap();
    assert!(!parsed.uses_exact_pointer_route());
    assert_eq!(parsed.lease_policy(), STRICT);

    let with_path: HostAction = serde_json::from_value(json!({
        "action": "keypress",
        "input_kind": "raw_input",
        "intent": "ordinary_edit",
        "delivery_mode": "foreground",
        "keys": ["A"],
        "path": [{"x": 1, "y": 1}]
    }))
    .unwrap();
    assert!(!with_path.uses_exact_pointer_route());
    assert_eq!(with_path.lease_policy(), STRICT);
}

#[rstest]
#[case("click")]
#[case("double_click")]
#[case("right_click")]
#[case("toggle")]
#[case("move")]
#[case("scroll")]
#[case("drag")]
fn raw_pointer_actions_with_coordinates_use_exact_pointer_route(#[case] action: &str) {
    let parsed: HostAction = serde_json::from_value(json!({
        "action": action,
        "input_kind": "raw_input",
        "intent": "ordinary_edit",
        "delivery_mode": "foreground",
        "x": 10,
        "y": 20
    }))
    .unwrap();
    assert!(parsed.uses_exact_pointer_route());
    assert_eq!(
        parsed.lease_policy(),
        DesktopLeasePolicy {
            check_foreground: true,
            check_root_overlap: false,
        }
    );
}

#[rstest]
#[case("window_thread_id", json!(3002))]
#[case("window_class_hash", json!(99999))]
#[case("owner_window_handle", json!(88))]
fn native_instance_field_changes_return_stale_hwnd(#[case] field: &str, #[case] value: Value) {
    let probe = windows_probe();
    let initial = windows_window_state(true, 99, false);
    let lease = DesktopLease::new(&probe, &initial, "obs-1".into());

    let mut replaced = initial.clone();
    replaced["native_instance"][field] = value;
    assert_drift_error(
        lease
            .preflight_with_policy(&probe, &replaced, STRICT)
            .unwrap_err(),
        "stale_hwnd",
    );
}

#[rstest]
fn native_instance_missing_on_current_fails_closed_but_absent_on_both_passes() {
    let probe = windows_probe();
    let initial = windows_window_state(true, 99, false);
    let lease = DesktopLease::new(&probe, &initial, "obs-1".into());

    let mut missing = initial.clone();
    missing.as_object_mut().unwrap().remove("native_instance");
    assert_drift_error(
        lease
            .preflight_with_policy(&probe, &missing, STRICT)
            .unwrap_err(),
        "stale_hwnd",
    );

    let no_instance_lease = DesktopLease::new(&probe, &missing, "obs-2".into());
    assert!(
        no_instance_lease
            .preflight_with_policy(&probe, &missing, STRICT)
            .is_ok()
    );
}

#[rstest]
#[tokio::test]
async fn restored_pre_wait_lease_detects_foreground_drift_after_epoch_clear() {
    let driver = ComputerUseDriver::create().unwrap();
    let mut host = cached_host_session(&driver);
    let probe = dcc_cua_core::interactive_desktop_diagnostic();
    let initial = windows_window_state(true, 99, false);
    let drifted = windows_window_state(false, 99, false);
    let expected_reason = if probe["success"] == false
        || probe["input_ready"] == false
        || probe["input_surface_ready"] == false
        || probe.pointer("/execution_context/thread_desktop/receives_input")
            == Some(&Value::Bool(false))
    {
        "desktop_ownership_mismatch"
    } else {
        "target_not_foreground"
    };

    host.remote_lease = Some(DesktopLease::new(&probe, &initial, "obs-1".into()));
    let lease_before_refresh = host.remote_lease.clone();

    host.session.invalidate_action_observations();
    host.finish_observation_sensitive_attempt(Ok(())).unwrap();
    assert!(host.remote_lease.is_none());

    host.remote_lease = lease_before_refresh.map(|mut lease| {
        lease.observation_id = "obs-2".into();
        lease
    });
    host.session
        .set_synthetic_remote_lease_window_state(drifted);

    let error = host.preflight_remote_lease(STRICT).await.unwrap_err();
    let HostError::ComputerUse(error) = error else {
        panic!("expected ComputerUse error, got {error:?}");
    };
    assert_drift_error(error, expected_reason);
}

#[rstest]
#[case("pid")]
#[case("hwnd")]
#[case("creation_time")]
#[case("thread_id")]
#[case("class_hash")]
#[case("owner_hwnd")]
#[case("missing_instance")]
#[case("null_instance")]
fn renew_remote_lease_rejects_drifted_live_identity_and_preserves_captured_evidence(
    #[case] drift: &str,
) {
    let driver = ComputerUseDriver::create().unwrap();
    let mut host = cached_host_session(&driver);
    let probe = windows_probe();
    let captured = observation("obs-1");
    let matching_live = windows_window_state(true, 99, false);

    host.renew_remote_lease_with_state(
        &captured,
        &json!({"elements": []}),
        &probe,
        Some(&matching_live),
    );
    let expected_instance = captured.capture_provenance["native_instance"].clone();

    let mut drifted_live = windows_window_state(false, 99, true);
    match drift {
        "pid" => drifted_live["process_id"] = json!(43),
        "hwnd" => drifted_live["window_handle"] = json!(78),
        "creation_time" => {
            drifted_live["native_instance"]["process_creation_time_100ns"] = json!(100)
        }
        "thread_id" => drifted_live["native_instance"]["window_thread_id"] = json!(3002),
        "class_hash" => drifted_live["native_instance"]["window_class_hash"] = json!(99999),
        "owner_hwnd" => drifted_live["native_instance"]["owner_window_handle"] = json!(88),
        "missing_instance" => {
            drifted_live
                .as_object_mut()
                .unwrap()
                .remove("native_instance");
        }
        "null_instance" => drifted_live["native_instance"] = Value::Null,
        other => unreachable!("unexpected drift case: {other}"),
    }

    host.renew_remote_lease_with_state(
        &observation("obs-2"),
        &json!({"elements": []}),
        &probe,
        Some(&drifted_live),
    );
    let lease = host.remote_lease.as_ref().expect("lease preserved");
    assert_eq!(lease.observation_id, "obs-2");
    assert_eq!(lease.fingerprint.process_id, Some(json!(42)));
    assert_eq!(lease.fingerprint.window_handle, Some(json!(77)));
    assert_eq!(lease.fingerprint.native_instance, Some(expected_instance));
    assert_eq!(
        lease.fingerprint.process_creation_time_100ns,
        Some(json!(99))
    );
    assert_eq!(lease.fingerprint.foreground, None);
    assert_eq!(lease.fingerprint.root_overlap, None);
    assert_drift_error(
        lease
            .preflight_with_policy(&probe, &drifted_live, STRICT)
            .unwrap_err(),
        "stale_hwnd",
    );
}

#[rstest]
fn renew_remote_lease_merges_matching_live_instance_when_observation_omits_it() {
    let driver = ComputerUseDriver::create().unwrap();
    let mut host = cached_host_session(&driver);
    let probe = windows_probe();
    let mut semantic_obs = observation("obs-semantic");
    semantic_obs.capture_provenance = json!({
        "process_id": 42,
        "window_handle": 77,
    });
    let live = windows_window_state(false, 99, false);

    host.renew_remote_lease_with_state(
        &semantic_obs,
        &json!({"elements": []}),
        &probe,
        Some(&live),
    );
    let lease = host.remote_lease.as_ref().expect("lease created");
    assert_eq!(
        lease.fingerprint.native_instance,
        Some(live["native_instance"].clone())
    );
    assert_eq!(lease.fingerprint.foreground, Some(Value::Bool(false)));
    assert!(lease.preflight_with_policy(&probe, &live, STRICT).is_ok());
}
