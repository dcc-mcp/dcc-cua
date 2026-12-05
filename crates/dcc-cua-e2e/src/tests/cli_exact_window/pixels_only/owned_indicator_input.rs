//! Real foreground input only in the existing exclusive, owned CI fixture.
use dcc_cua_core::{
    ComputerUseAction, ComputerUseDriver, ComputerUseInputState, ComputerUseTargetScope,
};
#[allow(unused_imports)]
use rstest::rstest;
use windows_sys::Win32::Foundation::{HWND, RECT};
use windows_sys::Win32::UI::HiDpi::GetDpiForWindow;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

use super::{ComputerUseErrorCode, Duration, Instant};
use super::{bounded_session, native_fixture::Fixture};

#[path = "../../../../../dcc-cua-core/src/tests/fixtures/pixel_keypress.rs"]
mod fixture_keypress;
#[path = "owned_presenter.rs"]
mod owned_presenter;

async fn wait_for(mut predicate: impl FnMut() -> bool, reason: &str) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while !predicate() {
        assert!(Instant::now() < deadline, "{reason}");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

fn family(before: &[owned_presenter::Root]) -> (Vec<u64>, Vec<u64>) {
    let pid = std::process::id();
    let after = owned_presenter::snapshot(pid);
    owned_presenter::new_family(pid, before, &after)
        .expect("one complete, newly owned execution-frame instance")
}

fn any_visible(windows: &[u64]) -> bool {
    windows
        .iter()
        .any(|raw| unsafe { IsWindowVisible(*raw as usize as HWND) } != 0)
}

fn assert_blocked_by(target: u64, expected_roots: &[u64]) {
    let evidence =
        dcc_cua_platform_windows::exact_window_pixel_evidence(std::process::id(), target).unwrap();
    assert!(!evidence.unobscured);
    let failure = evidence
        .visibility_failure
        .expect("native failed-proof diagnostic");
    assert_eq!(
        failure.reason,
        dcc_cua_platform_windows::VisibleWindowCaptureReason::RootOverlap
    );
    assert_eq!(failure.blocker_process_id, Some(std::process::id()));
    let blocker = failure
        .blocker_window_handle
        .expect("exact native blocking root");
    assert!(
        expected_roots.contains(&blocker),
        "unexpected blocking root {blocker}: {failure:?}"
    );
}

pub(super) async fn verify(fixture: &Fixture, driver: &ComputerUseDriver) {
    let pid = std::process::id();
    let target = fixture.target as usize as HWND;
    let dpi = unsafe { GetDpiForWindow(target) };
    assert!(dpi > 0, "owned fixture DPI must be available");
    let width = (820_u64 * u64::from(dpi)).div_ceil(96) as i32;
    let height = (520_u64 * u64::from(dpi)).div_ceil(96) as i32;
    let screen = unsafe { (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN)) };
    assert!(
        width + 48 < screen.0 && height + 80 < screen.1,
        "visible execution-frame fixture requires room: dpi={dpi} size={width}x{height} screen={screen:?}"
    );
    fixture.resize_input_roots(RECT {
        left: 16,
        top: 16,
        right: 16 + width,
        bottom: 16 + height,
    });
    fixture.focus_target();
    wait_for(
        || super::foreground() == target as usize,
        "owned fixture did not acquire foreground",
    )
    .await;
    eprintln!(
        "provider=dcc-cua runtime={} target_pid={pid} target_hwnd={} owned-input native fixture dpi={dpi}",
        env!("CARGO_PKG_VERSION"),
        fixture.target
    );
    let initial =
        dcc_cua_platform_windows::exact_window_pixel_evidence(pid, fixture.target).unwrap();
    eprintln!("owned-input initial native evidence: {initial:?}");
    assert!(
        initial.unobscured,
        "owned fixture starts with an unrelated blocking root: {:?}",
        initial.visibility_failure
    );
    let mut session = driver
        .session(
            ComputerUseTargetScope {
                process_id: Some(pid),
                window_handle: Some(fixture.target),
                window_title: None,
            },
            "owned native input fixture",
            "owned-execution-fence-input",
        )
        .unwrap();
    let before_own = owned_presenter::snapshot(pid);
    let started = bounded_session(session.start_pixels_only()).await.unwrap();
    assert_eq!(started["banner"]["managed_by"], "dcc-buddy");
    assert_eq!(started["banner"]["stop_key"], "Escape");

    let (own_family, own_frames) = family(&before_own);
    assert_eq!(
        own_family.len(),
        1,
        "exterior execution frame must be created for the active session"
    );
    wait_for(
        || any_visible(&own_frames),
        "owned exterior execution frame never became visible",
    )
    .await;
    // The relocated exterior execution frame stays behind/outside the target
    // rectangle and must never occlude the target window itself.
    let with_frame =
        dcc_cua_platform_windows::exact_window_pixel_evidence(pid, fixture.target).unwrap();
    assert!(
        with_frame.unobscured,
        "exterior execution frame occluded target window: {:?}",
        with_frame.visibility_failure
    );

    let baseline = fixture.target_key_events();
    let screenshot = bounded_session(session.screenshot_pixels_only())
        .await
        .unwrap();
    wait_for(
        || any_visible(&own_frames),
        "owned execution frame did not remain visible after screenshot",
    )
    .await;
    let action = fixture_keypress::request(screenshot.observation.observation_id);
    let delivered = bounded_session(session.perform_action(&action))
        .await
        .expect("exterior execution frame must permit guarded native input");
    assert_eq!(delivered.value["delivery"]["delivery_completed"], true);
    assert_eq!(delivered.value["delivery"]["post_dispatch_validated"], true);
    wait_for(
        || fixture.target_key_events().len() >= baseline.len() + 2,
        "fixture did not read actual key down/up",
    )
    .await;
    assert_eq!(
        &fixture.target_key_events()[baseline.len()..],
        &[(WM_KEYDOWN, 0x77), (WM_KEYUP, 0x77)]
    );
    wait_for(
        || any_visible(&own_frames),
        "owned execution frame did not restore after native postcheck",
    )
    .await;

    let screenshot = bounded_session(session.screenshot_pixels_only())
        .await
        .unwrap();
    fixture.block_capture(true);
    assert_blocked_by(fixture.target, &[fixture.blocker]);
    let foreign_baseline = fixture.target_key_events();
    let action = ComputerUseAction {
        observation_id: Some(screenshot.observation.observation_id),
        ..action
    };
    let refused = bounded_session(session.perform_action(&action))
        .await
        .expect_err("foreign root must still refuse");
    assert_eq!(refused.code, ComputerUseErrorCode::TargetUnavailable);
    assert!(refused.message.contains("TargetOccluded"), "{refused}");
    let details = refused.details.unwrap();
    assert_eq!(details.action_attempted, Some(false));
    assert_eq!(details.input_sent, Some(ComputerUseInputState::NotSent));
    assert_eq!(fixture.target_key_events(), foreign_baseline);
    assert_ne!(
        unsafe { IsWindowVisible(fixture.blocker as usize as HWND) },
        0,
        "foreign blocker was hidden"
    );
    fixture.block_capture(false);
    let stopped = bounded_session(session.stop()).await.unwrap();
    assert!(stopped.success && !stopped.active && !stopped.cleanup_pending);
    assert!(
        own_family
            .iter()
            .all(|raw| unsafe { IsWindow(*raw as usize as HWND) } == 0)
    );
    eprintln!(
        "owned execution-frame native input: real F8 down/up delivered; foreign root refused with zero events; execution-frame lifecycle passed"
    );
}
