use rstest::rstest;
use serde_json::{Value, json};

use super::super::{
    normalize_unix_pixels_lease_error, resolve_windows_lease_target, select_bound_target_for_lease,
};
use crate::window_target::WindowTarget;
use crate::{ComputerUseError, ComputerUseErrorCode, ComputerUseTargetScope};

fn bound_target() -> WindowTarget {
    WindowTarget {
        pid: 42,
        window_id: 77,
        title: "DCC".into(),
        app_name: "dcc".into(),
        bounds: [0, 0, 800, 600],
        is_on_screen: true,
        is_minimized: false,
        z_index: Some(2),
        is_foreground: true,
    }
}

fn window_row(pid: u32, window_id: u64, is_foreground: bool, z_index: Option<i32>) -> Value {
    let mut row = json!({
        "pid": pid,
        "window_id": window_id,
        "title": "Window",
        "app_name": "app",
        "bounds": {"x": 0, "y": 0, "width": 800, "height": 600},
        "is_foreground": is_foreground,
        "minimized": false,
        "is_on_screen": true,
    });
    if let Some(z_index) = z_index {
        row["z_index"] = json!(z_index);
    }
    row
}

#[rstest]
fn lease_target_selection_reports_foreground_loss_from_explicit_flag() {
    let rows = vec![
        window_row(42, 77, false, Some(1)),
        window_row(99, 88, true, Some(2)),
    ];

    let target = select_bound_target_for_lease(&bound_target(), rows)
        .expect("bound window should still resolve");

    assert!(!target.is_foreground);
    assert_eq!(target.pid, 42);
    assert_eq!(target.window_id, 77);
}

#[rstest]
fn lease_target_selection_uses_full_inventory_for_z_index_fallback() {
    let rows = vec![
        window_row(42, 77, false, Some(1)),
        window_row(99, 88, false, Some(5)),
    ];

    let target = select_bound_target_for_lease(&bound_target(), rows)
        .expect("bound window should still resolve");

    assert!(!target.is_foreground);
}

#[rstest]
fn lease_target_selection_returns_target_unavailable_when_window_closed() {
    let rows = vec![window_row(99, 88, true, Some(2))];

    let error = select_bound_target_for_lease(&bound_target(), rows)
        .expect_err("closed bound window must fail lease inspection");

    assert_eq!(error.code, ComputerUseErrorCode::TargetUnavailable);
}

#[rstest]
fn lease_target_selection_fails_closed_on_incomplete_target_metadata() {
    let rows = vec![json!({
        "pid": 42,
        "window_id": 77,
        "metadata_complete": false,
        "metadata_errors": ["native probe unavailable"],
    })];

    let error = select_bound_target_for_lease(&bound_target(), rows)
        .expect_err("incomplete target metadata must fail closed");

    assert_eq!(error.code, ComputerUseErrorCode::TargetUnavailable);
}

#[rstest]
#[case("the bound Linux process instance changed")]
#[case("XID does not advertise the explicitly selected PID")]
#[case("the bound X11 window was destroyed or its owner changed; explicitly bind a new session")]
#[case("X11 pixel binding is no longer usable")]
#[case("the retained macOS process instance changed")]
fn normalize_unix_pixels_lease_error_maps_identity_drift_to_target_unavailable(
    #[case] message: &str,
) {
    let error = ComputerUseError::new(ComputerUseErrorCode::InvalidTarget, message);
    let normalized = normalize_unix_pixels_lease_error(error);

    assert_eq!(normalized.code, ComputerUseErrorCode::TargetUnavailable);
    assert_eq!(normalized.message, message);
}

#[rstest]
#[case(ComputerUseErrorCode::InvalidTarget, "authorization denied for target")]
#[case(
    ComputerUseErrorCode::BackendUnavailable,
    "the bound Linux process instance changed"
)]
fn normalize_unix_pixels_lease_error_preserves_unrelated_errors(
    #[case] code: ComputerUseErrorCode,
    #[case] message: &str,
) {
    let error = ComputerUseError::new(code, message);
    let normalized = normalize_unix_pixels_lease_error(error);

    assert_eq!(normalized.code, code);
    assert_eq!(normalized.message, message);
}

#[rstest]
#[case(None, None, true, Some((42, 77)))]
#[case(Some(42), None, true, Some((42, 77)))]
#[case(Some(99), Some(88), true, Some((99, 88)))]
#[case(Some(42), None, false, None)]
#[case(None, None, false, None)]
fn resolve_windows_lease_target_falls_back_to_bound_target_after_discovery(
    #[case] scope_pid: Option<u32>,
    #[case] scope_hwnd: Option<u64>,
    #[case] has_target: bool,
    #[case] expected: Option<(u32, u64)>,
) {
    let scope = ComputerUseTargetScope {
        process_id: scope_pid,
        window_handle: scope_hwnd,
        ..Default::default()
    };
    let target = has_target.then(bound_target);
    assert_eq!(
        resolve_windows_lease_target(&scope, target.as_ref()),
        expected
    );
}
