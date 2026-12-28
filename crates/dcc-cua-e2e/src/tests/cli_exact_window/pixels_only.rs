//! Public-route coverage: native execution is opt-in controlled Windows CI only.
use std::io::Read;
use std::path::Path;
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

use dcc_cua_core::{ComputerUseDriver, ComputerUseErrorCode, ComputerUseTargetScope};
use rstest::rstest;
use serde_json::{Value, json};

mod inventory;
mod native_fixture;
mod native_menu_dismiss;
mod owned_indicator_input;
mod snapshot_latency;
mod window_layout;
use native_fixture::{Fixture, cursor_position, foreground, visible_windows_for};

fn pixel_arguments(pid: u32, hwnd: u64, output: &Path) -> Vec<String> {
    vec![
        "--pid".into(),
        pid.to_string(),
        "--window-id".into(),
        hwnd.to_string(),
        "--pixels-only".into(),
        "--session".into(),
        "pixels-only-cli-fixture".into(),
        "--output".into(),
        output.to_string_lossy().into_owned(),
    ]
}

struct ReapedCli(std::process::Child);

impl Drop for ReapedCli {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn bounded_cli(binary: &Path, arguments: &[String]) -> Output {
    let mut owner = ReapedCli(
        Command::new(binary)
            .arg("snapshot")
            .args(arguments)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("external snapshot"),
    );
    let child = &mut owner.0;
    let pid = child.id();
    let read = |pipe: Box<dyn Read + Send>| {
        std::thread::spawn(move || {
            let mut bytes = Vec::new();
            pipe.take(1_048_577)
                .read_to_end(&mut bytes)
                .expect("bounded CLI output");
            bytes
        })
    };
    let stdout = read(Box::new(child.stdout.take().unwrap()));
    let stderr = read(Box::new(child.stderr.take().unwrap()));
    let deadline = Instant::now() + Duration::from_secs(30);
    let (status, timed_out) = loop {
        if let Some(status) = child.try_wait().expect("poll external snapshot") {
            break (status, false);
        }
        if Instant::now() >= deadline {
            child.kill().expect("terminate timed-out CLI fixture");
            break (child.wait().expect("reap timed-out CLI fixture"), true);
        }
        std::thread::sleep(Duration::from_millis(10));
    };
    let output = Output {
        status,
        stdout: stdout.join().expect("stdout reader"),
        stderr: stderr.join().expect("stderr reader"),
    };
    assert_eq!(
        visible_windows_for(pid),
        0,
        "CLI left a session/overlay window"
    );
    assert!(
        !timed_out,
        "CLI exceeded its fixture budget; child reaped: {output:?}"
    );
    assert!(output.stdout.len() <= 1_048_576 && output.stderr.len() <= 1_048_576);
    output
}

fn receipt(stdout: &[u8], stderr: &[u8]) -> Result<Value, String> {
    if !stderr.is_empty() {
        return Err("stderr must remain empty".into());
    }
    // from_slice rejects a second receipt or arbitrary trailing stdout.
    serde_json::from_slice(stdout).map_err(|error| error.to_string())
}

fn validate_pixels(value: &Value, pid: u32, hwnd: u64) -> Result<(), &'static str> {
    let observation = &value["observation"];
    let provenance = &observation["capture_provenance"];
    if value["success"] != true
        || value["observation_mode"] != "pixels_only"
        || !value["activation"].is_null()
        || value["node_count"] != 0
        || observation["process_id"] != pid
        || observation["window_handle"] != hwnd
        || provenance["process_id"] != pid
        || provenance["window_handle"] != hwnd
        || provenance["observation_mode"] != "pixels_only"
        || provenance["accessibility_available"] != false
        || provenance["degraded"] != false
        || provenance["pixels_captured"] != true
        || provenance["scope"] != "window"
        || provenance["whole_desktop_capture"] != false
        || value["accessibility"]["observation_mode"] != "pixels_only"
        || value["accessibility"]["accessibility_available"] != false
    {
        return Err("not an exact provider-free pixel receipt");
    }
    Ok(())
}

fn validate_png(path: &Path, value: &Value, redacted: bool) {
    let data = std::fs::read(path).expect("published PNG");
    validate_pixel_data(&data, &value["observation"], redacted);
}

fn validate_pixel_data(data: &[u8], observation: &Value, redacted: bool) {
    let mut reader = png::Decoder::new(data)
        .read_info()
        .expect("valid PNG header");
    let mut pixels = vec![0; reader.output_buffer_size()];
    let info = reader.next_frame(&mut pixels).expect("complete PNG pixels");
    assert_eq!(observation["width"], info.width);
    assert_eq!(observation["height"], info.height);
    assert!(info.width > 100 && info.height > 100);
    let channels = info.color_type.samples();
    let center =
        (info.height as usize / 2 * info.width as usize + info.width as usize / 2) * channels;
    assert!(
        pixels[center..center + 3].iter().all(|value| *value >= 240),
        "custom target's white center must survive capture without an overlay"
    );
    if redacted {
        let covered = (10 * info.width as usize + 10) * channels;
        assert_eq!(
            &pixels[covered..covered + 3],
            &[0, 0, 0],
            "covered pixels must be opaque-black redactions"
        );
    }
}

fn validate_covered_content(observation: &Value, pid: u32, hwnd: u64, data: &[u8]) {
    assert_eq!(observation["process_id"], pid);
    assert_eq!(observation["window_handle"], hwnd);
    assert!(matches!(
        observation["capture_backend"].as_str(),
        Some("dcc-cua-wgc-exact-window" | "dcc-cua-print-window-exact-window")
    ));
    let proof = &observation["capture_provenance"];
    assert_eq!(proof["capture_mode"], "window_content");
    assert_eq!(proof["whole_desktop_capture"], false);
    // The blocker is black. Only the exact target has a white center.
    validate_pixel_data(data, observation, false);
}

async fn bounded_session<T>(future: impl std::future::Future<Output = T>) -> T {
    tokio::time::timeout(Duration::from_secs(10), future)
        .await
        .expect("public session operation exceeded its fixture budget")
}

fn assert_failure_receipt(output: &Output, path: &Path, expected: Value) {
    assert!(
        !output.status.success(),
        "capture/identity failure must fail closed"
    );
    assert_eq!(
        receipt(&output.stdout, &output.stderr).expect("single redacted failure"),
        expected
    );
    assert_eq!(
        std::str::from_utf8(&output.stdout).unwrap().lines().count(),
        1
    );
    assert!(!path.exists(), "failed capture published PNG bytes");
}

fn assert_failure(output: &Output, path: &Path, expected_code: &str) {
    assert_failure_receipt(
        output,
        path,
        json!({"success":false, "error":{
            "code":expected_code, "message":"dcc-cua could not complete the command"
        }}),
    );
}

#[rstest]
fn pixels_only_failure_receipts_require_the_exact_case_code() {
    use std::os::windows::process::ExitStatusExt;

    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("unpublished.png");
    // Generic failures, including wrong-owner, require the exact redacted envelope.
    for actual_code in ["target_unavailable", "invalid_target"] {
        let output = Output {
            status: std::process::ExitStatus::from_raw(1),
            stdout: format!(
                "{{\"success\":false,\"error\":{{\"code\":\"{actual_code}\",\"message\":\"dcc-cua could not complete the command\"}}}}\n"
            )
            .into_bytes(),
            stderr: Vec::new(),
        };
        for expected_code in ["target_unavailable", "invalid_target", "command_failed"] {
            let accepted = std::panic::catch_unwind(|| {
                assert_failure(&output, &path, expected_code);
            })
            .is_ok();
            assert_eq!(accepted, actual_code == expected_code);
        }
    }
}

#[rstest]
fn pixels_only_receipt_controls_detect_output_and_wrong_route_mutations() {
    let good = json!({
        "success":true, "observation_mode":"pixels_only", "activation":null, "node_count":0,
        "observation":{"process_id":42,"window_handle":77,"capture_provenance":{
            "process_id":42,"window_handle":77,"observation_mode":"pixels_only",
            "accessibility_available":false,"degraded":false,"pixels_captured":true,
            "scope":"window","whole_desktop_capture":false
        }},
        "accessibility":{"observation_mode":"pixels_only","accessibility_available":false}
    });
    assert!(validate_pixels(&good, 42, 77).is_ok());
    for (pointer, replacement) in [
        ("/observation_mode", json!("accessibility_preferred")),
        (
            "/observation/capture_provenance/observation_mode",
            json!("accessibility_unavailable_degraded"),
        ),
        ("/observation/capture_provenance/process_id", json!(43)),
        ("/observation/window_handle", json!(78)),
        (
            "/observation/capture_provenance/whole_desktop_capture",
            json!(true),
        ),
        ("/activation", json!({"success":true})),
    ] {
        let mut mutated = good.clone();
        *mutated.pointer_mut(pointer).unwrap() = replacement;
        assert!(validate_pixels(&mutated, 42, 77).is_err(), "{pointer}");
    }
    let bytes = serde_json::to_vec(&good).unwrap();
    assert!(receipt(&bytes, &[]).is_ok());
    assert!(receipt(&[bytes.as_slice(), b"\n{}"].concat(), &[]).is_err());
    assert!(receipt(&bytes, b"private diagnostic").is_err());
}

#[rstest]
#[tokio::test]
async fn external_pixels_only_cli_covers_provider_free_capture_failure_and_cleanup() {
    let binary = std::path::PathBuf::from(
        std::env::var_os("DCC_CUA_E2E_BINARY").expect("CI-built external CLI"),
    );
    let fixture = Fixture::new();
    let pid = std::process::id();
    eprintln!(
        "provider=dcc-cua runtime={} target_pid={pid} target_hwnd={} decoy_hwnd={}",
        env!("CARGO_PKG_VERSION"),
        fixture.target,
        fixture.decoy
    );
    assert_eq!(
        dcc_cua_platform_windows::exact_window_capture_route(pid, fixture.target).unwrap(),
        dcc_cua_platform_windows::ExactWindowCaptureRoute::VerifiedVisible,
        "two custom roots force independently fenced visible pixels"
    );
    let before = (fixture.counters(), foreground(), cursor_position());
    let initial = inventory::read(pid, "fixture-ready");
    let fixtures = [
        (fixture.target, "pixels-only custom target", true),
        (fixture.decoy, "pixels-only custom decoy", true),
        (fixture.blocker, "pixels-only capture blocker", false),
    ]
    .map(|(hwnd, title, visible)| {
        let window = initial
            .iter()
            .find(|window| window.identity.hwnd == hwnd)
            .expect("exact fixture root")
            .clone();
        assert_eq!(window.identity.class, "DccCuaPixelsOnlyFixture");
        assert_eq!(window.identity.title, title);
        assert_eq!(window.visible, visible);
        window
    });
    let directory = tempfile::tempdir().expect("scoped PNG outputs");
    let image_path = directory.path().join("pixels-only.png");

    // Real executable dispatch -> start_pixels_only -> screenshot_pixels_only -> stop -> output.
    let arguments = pixel_arguments(pid, fixture.target, &image_path);
    let output = bounded_cli(&binary, &arguments);
    assert!(
        output.status.success(),
        "public pixels-only route: {output:?}"
    );
    let value = receipt(&output.stdout, &output.stderr).expect("single success JSON");
    validate_pixels(&value, pid, fixture.target).expect("truthful explicit route");
    assert_eq!(
        value["observation"]["capture_backend"],
        "dcc-cua-visible-exact-window"
    );
    assert_eq!(
        value["observation"]["capture_provenance"]["fallback"],
        "same_executable_multi_window_exact_visible_proof"
    );
    assert_eq!(
        value["observation"]["source_rect"],
        value["observation"]["capture_provenance"]["desktop_crop_bounds"]
    );
    assert_eq!(value["output"], image_path.to_string_lossy().as_ref());
    validate_png(&image_path, &value, false);
    assert_eq!(
        (fixture.counters(), foreground(), cursor_position()),
        before,
        "explicit capture entered a provider or changed activation/input"
    );

    let wrong_path = directory.path().join("wrong-owner.png");
    let wrong = bounded_cli(
        &binary,
        &pixel_arguments(pid.wrapping_add(1), fixture.target, &wrong_path),
    );
    assert_failure(&wrong, &wrong_path, "target_unavailable");

    fixture.block_capture(true);
    let blocked_path = directory.path().join("blocked.png");
    let blocked = bounded_cli(
        &binary,
        &pixel_arguments(pid, fixture.target, &blocked_path),
    );
    let target_bounds: [i32; 4] =
        serde_json::from_value(value["observation"]["source_rect"].clone())
            .expect("validated physical target rectangle");
    assert!(target_bounds[2] > 100 && target_bounds[3] > 100);
    // Target and blocker are frameless roots with the same fixture rectangle.
    let blocked_capture = json!({
        "stage":"visible_desktop_proof", "reason":"root_overlap",
        "target_process_id":pid, "target_window_handle":fixture.target,
        "target_bounds":target_bounds,
        "blocker_process_id":pid, "blocker_window_handle":fixture.blocker,
        "blocker_bounds":target_bounds, "cloaked":0
    });
    if blocked.status.success() {
        let value = receipt(&blocked.stdout, &blocked.stderr).expect("single content receipt");
        validate_pixels(&value, pid, fixture.target).expect("exact content");
        validate_covered_content(
            &value["observation"],
            pid,
            fixture.target,
            &std::fs::read(&blocked_path).unwrap(),
        );
    } else {
        let actual = receipt(&blocked.stdout, &blocked.stderr).expect("single refused receipt");
        let root_overlap = json!({"success":false, "error":{
            "code":"capture_failed",
            "message":"Exact-window capture was refused; see the content-free native proof details.",
            "details":{"capture":blocked_capture, "whole_desktop_fallback":false}
        }});
        let is_safe_target_not_visible = actual["success"] == false
            && actual["error"]["code"] == "capture_failed"
            && actual["error"]["message"]
                == "Exact-window capture was refused; see the content-free native proof details."
            && actual["error"]["details"]["whole_desktop_fallback"] == false
            && actual["error"]["details"]
                .as_object()
                .is_some_and(|details| details.len() == 2)
            && is_valid_target_not_visible_capture(
                &actual["error"]["details"]["capture"],
                pid,
                fixture.target,
                target_bounds,
            );
        assert!(
            actual == root_overlap || is_safe_target_not_visible,
            "unexpected safe capture refusal: {actual}"
        );
        assert_eq!(
            std::str::from_utf8(&blocked.stdout)
                .unwrap()
                .lines()
                .count(),
            1
        );
        assert!(!blocked_path.exists(), "failed capture published PNG bytes");
    }
    fixture.resize_blocker(windows_sys::Win32::Foundation::RECT {
        left: target_bounds[0],
        top: target_bounds[1],
        right: target_bounds[0] + 40,
        bottom: target_bounds[1] + 40,
    });
    let partial_path = directory.path().join("partial.png");
    let partial = bounded_cli(
        &binary,
        &pixel_arguments(pid, fixture.target, &partial_path),
    );
    assert!(
        partial.status.success(),
        "partial target capture: {partial:?}"
    );
    let partial =
        receipt(&partial.stdout, &partial.stderr).expect("single partial-capture receipt");
    validate_pixels(&partial, pid, fixture.target).expect("exact target under partial occlusion");
    let proof = &partial["observation"]["capture_provenance"];
    assert_eq!(proof["capture_mode"], "redacted_desktop_crop");
    assert_eq!(
        proof["visibility"]["redacted_rectangles"],
        json!([[target_bounds[0], target_bounds[1], 40, 40]])
    );
    validate_png(&partial_path, &partial, true);
    eprintln!("pixels-only external success, wrong-owner and occluded-capture receipts passed");
    fixture.block_capture(false);
    assert_eq!(
        (fixture.counters(), foreground(), cursor_position()),
        before
    );

    // Exercise the same public session methods with the owner still alive, so
    // cleanup cannot be satisfied merely by OS teardown of the CLI process.
    let renderer_id = dcc_cua_core::register_cursor_renderer_id(format!(
        "pixels-only-{}",
        directory.path().file_name().unwrap().to_string_lossy()
    ));
    // The existing API's ACTUAL returned token is what driver_factory adopts.
    let mut ownership = inventory::Contract::new(fixtures, &renderer_id);
    ownership
        .check_native(pid, "before-driver", inventory::Phase::Fixture, false)
        .expect("fixture roots survived external calls and blocker was hidden");
    let driver = ComputerUseDriver::create().expect("controlled embedded driver");
    assert!(driver.upstream_cursor_renderer_enabled());
    ownership
        .check_native(pid, "before-session-start", inventory::Phase::Driver, false)
        .expect("only the configured driver cursor may join the fixture roots");
    let mut session = driver
        .session(
            ComputerUseTargetScope {
                process_id: Some(pid),
                window_handle: Some(fixture.target),
                window_title: None,
            },
            "custom pixel fixture",
            "pixels-only-session-fixture",
        )
        .unwrap();
    let started = bounded_session(session.start_pixels_only())
        .await
        .expect("explicit session start");
    assert_eq!(started["success"], true);
    assert_eq!(started["upstream_session"]["state"], "visual_only");
    let active_status = session.status();
    for guarded in [false, true] {
        let error = if guarded {
            bounded_session(session.start_with_request(&Default::default())).await
        } else {
            bounded_session(session.start()).await
        }
        .expect_err("repeated startup must reject without changing the active pixel route");
        assert_eq!(error.code, ComputerUseErrorCode::InvalidAction);
        let status = session.status();
        assert_eq!(status["active"], true);
        for field in [
            "target",
            "upstream_session",
            "session_id",
            "latest_observation_id",
        ] {
            assert_eq!(
                status[field], active_status[field],
                "rejected startup changed {field}"
            );
        }
        assert_eq!(
            (fixture.counters(), foreground(), cursor_position()),
            before
        );
    }
    assert_eq!(started["banner"]["managed_by"], "dcc-cua");
    assert_eq!(started["banner"]["stop_key"], "Escape");
    let label = started["marker"]["label"]
        .as_str()
        .expect("exact session marker label");
    ownership
        .check_native(
            pid,
            "success-session-active",
            inventory::Phase::Active(label),
            false,
        )
        .expect("exact session resources and configured cursor");
    let screenshot = bounded_session(session.screenshot_pixels_only())
        .await
        .expect("explicit session pixels");
    assert_eq!(
        screenshot.observation.capture_provenance["observation_mode"],
        "pixels_only"
    );
    assert_eq!(screenshot.observation.process_id, pid);
    assert_eq!(screenshot.observation.window_handle, fixture.target);
    assert_eq!(screenshot.observation.capture_provenance["degraded"], false);
    assert_eq!(
        screenshot.observation.capture_provenance["accessibility_available"],
        false
    );
    eprintln!(
        "pixels-only repeated start and guarded start rejected with InvalidAction; subsequent exact screenshot retained nondegraded pixels_only provenance"
    );
    ownership
        .check_native(
            pid,
            "success-before-stop",
            inventory::Phase::Active(label),
            false,
        )
        .expect("bind resources before stop, never by post-stop allowance");
    let stopped = bounded_session(session.stop())
        .await
        .expect("stop after success");
    assert!(stopped.success && !stopped.active && !stopped.marker.visible);
    ownership.check_native(pid, "success-after-stop", inventory::Phase::Stopped, false)
        .expect("success stop must remove every session resource and preserve exact driver/fixture roots");
    let restarted = bounded_session(session.start_pixels_only())
        .await
        .expect("restart same exact session");
    fixture.block_capture(true);
    assert_eq!(restarted["banner"]["managed_by"], "dcc-cua");
    let label = restarted["marker"]["label"]
        .as_str()
        .expect("exact restarted session marker label");
    ownership
        .check_native(
            pid,
            "blocked-session-active",
            inventory::Phase::Active(label),
            true,
        )
        .expect("exact blocker and restarted session resources");
    match bounded_session(session.screenshot_pixels_only()).await {
        Ok(screenshot) => validate_covered_content(
            &serde_json::to_value(screenshot.observation).unwrap(),
            pid,
            fixture.target,
            &screenshot.data,
        ),
        Err(error) => {
            assert_eq!(error.code, ComputerUseErrorCode::CaptureFailed);
            let capture = error
                .details
                .as_ref()
                .and_then(|details| details.capture.as_ref())
                .expect("same-proof blocked-capture diagnostic");
            let actual = serde_json::to_value(capture).unwrap();
            assert!(
                actual == blocked_capture
                    || is_valid_target_not_visible_capture(
                        &actual,
                        pid,
                        fixture.target,
                        target_bounds
                    ),
                "unexpected safe session capture refusal: {actual}"
            );
        }
    }
    let stopped = bounded_session(session.stop())
        .await
        .expect("stop after capture failure");
    assert!(stopped.success && !stopped.active && !stopped.cleanup_pending);
    assert!(stopped.cleanup_issues.is_empty() && !stopped.marker.visible);
    ownership
        .check_native(pid, "error-after-stop", inventory::Phase::Stopped, true)
        .expect(
            "error stop must remove every session resource while owner and blocker remain alive",
        );
    assert!(
        bounded_session(session.screenshot_pixels_only())
            .await
            .is_err(),
        "stopped session cannot capture"
    );
    fixture.block_capture(false);
    ownership
        .check_native(pid, "error-after-unblock", inventory::Phase::Stopped, false)
        .expect("exact fixture restoration, no retained/new session resources");
    assert_eq!(
        (fixture.counters(), foreground(), cursor_position()),
        before
    );

    // Positive detector control / wrong-dispatch sensitivity: the ordinary
    // external route actually enters accessibility, unlike --pixels-only.
    let ordinary_path = directory.path().join("ordinary-control.png");
    let mut ordinary = pixel_arguments(pid, fixture.target, &ordinary_path);
    ordinary.retain(|arg| arg != "--pixels-only");
    let ordinary_output = bounded_cli(&binary, &ordinary);
    assert!(
        fixture.counters().0 > before.0.0,
        "provider request detector was never exercised"
    );
    eprintln!(
        "pixels-only public session success/error cleanup passed; ordinary-route provider detector requests={}",
        fixture.counters().0 - before.0.0
    );
    if ordinary_output.status.success() {
        let value = receipt(&ordinary_output.stdout, &ordinary_output.stderr).unwrap();
        assert!(
            validate_pixels(&value, pid, fixture.target).is_err(),
            "ordinary dispatch must not pass explicit-pixels postconditions"
        );
    }
    // Reuse this test's disposable roots and exclusive desktop allocation.
    // All earlier provider-free inventory checks have already completed.
    owned_indicator_input::verify(&fixture, &driver).await;
    window_layout::verify(&fixture, &driver).await;
    native_menu_dismiss::verify(&binary, &fixture);
}

fn is_valid_target_not_visible_capture(
    capture: &Value,
    pid: u32,
    target: u64,
    expected_bounds: [i32; 4],
) -> bool {
    let Some(object) = capture.as_object() else {
        return false;
    };
    let allowed_keys = [
        "stage",
        "reason",
        "target_process_id",
        "target_window_handle",
        "cloaked",
        "target_bounds",
        "desktop_target_failure",
    ];
    if object
        .keys()
        .any(|key| !allowed_keys.contains(&key.as_str()))
    {
        return false;
    }
    if object.get("stage").and_then(Value::as_str) != Some("visible_desktop_proof")
        || object.get("reason").and_then(Value::as_str) != Some("target_not_visible")
        || object.get("target_process_id").and_then(Value::as_u64) != Some(u64::from(pid))
        || object.get("target_window_handle").and_then(Value::as_u64) != Some(target)
    {
        return false;
    }
    if let Some(cloaked) = object.get("cloaked")
        && cloaked.as_u64() != Some(0)
    {
        return false;
    }
    if let Some(bounds) = object.get("target_bounds")
        && *bounds != json!(expected_bounds)
    {
        return false;
    }
    if let Some(detail_value) = object.get("desktop_target_failure") {
        let Some(detail) = detail_value.as_object() else {
            return false;
        };
        let allowed_detail_keys = [
            "phase",
            "target_visible",
            "target_minimized",
            "target_cloaked",
            "target_is_foreground",
            "foreground_same_process",
            "root_occlusion_check",
            "redacted_region_count",
            "thread_dpi_context",
            "target_dpi",
            "virtual_desktop",
            "target_bounds",
            "target_inside_virtual_desktop",
            "probe_points_tested",
            "target_or_child_hits",
            "null_hits",
            "same_process_other_window_hits",
            "foreign_process_window_hits",
            "owner_unavailable_hits",
            "sample_point",
            "sample_hit_class",
            "authorizes_capture_or_input",
            "readback_hit_test_required",
        ];
        if detail
            .keys()
            .any(|key| !allowed_detail_keys.contains(&key.as_str()))
        {
            return false;
        }
        let Ok(parsed) = serde_json::from_value::<
            dcc_cua_core::ComputerUseDesktopTargetFailureDiagnostic,
        >(detail_value.clone()) else {
            return false;
        };
        let sum = u16::from(parsed.null_hits)
            + u16::from(parsed.same_process_other_window_hits)
            + u16::from(parsed.foreign_process_window_hits)
            + u16::from(parsed.owner_unavailable_hits);
        if parsed.probe_points_tested == 0
            || parsed.probe_points_tested > 9
            || u16::from(parsed.probe_points_tested) != sum
            || parsed.target_or_child_hits != 0
            || parsed.target_bounds != expected_bounds
            || parsed.authorizes_capture_or_input
            || !parsed.readback_hit_test_required
        {
            return false;
        }
    }
    true
}

#[rstest]
fn target_not_visible_capture_validator_enforces_closed_schema_and_probe_bound() {
    let bounds = [80, 100, 280, 220];
    let without_detail = json!({
        "stage": "visible_desktop_proof",
        "reason": "target_not_visible",
        "target_process_id": 7480,
        "target_window_handle": 327792
    });
    assert!(is_valid_target_not_visible_capture(
        &without_detail,
        7480,
        327792,
        bounds
    ));

    let valid_detail = json!({
        "phase": "before_readback",
        "target_visible": true,
        "target_minimized": false,
        "target_cloaked": 0,
        "target_is_foreground": false,
        "foreground_same_process": false,
        "root_occlusion_check": "redacted_regions_present",
        "redacted_region_count": 1,
        "thread_dpi_context": "per_monitor_aware_v2",
        "target_dpi": 96,
        "virtual_desktop": [0, 0, 1024, 768],
        "target_bounds": bounds,
        "target_inside_virtual_desktop": true,
        "probe_points_tested": 9,
        "target_or_child_hits": 0,
        "null_hits": 0,
        "same_process_other_window_hits": 8,
        "foreign_process_window_hits": 0,
        "owner_unavailable_hits": 1,
        "sample_point": [220, 210],
        "sample_hit_class": "same_process_other_window",
        "authorizes_capture_or_input": false,
        "readback_hit_test_required": true
    });
    let with_detail = json!({
        "stage": "visible_desktop_proof",
        "reason": "target_not_visible",
        "target_process_id": 7480,
        "target_window_handle": 327792,
        "cloaked": 0,
        "target_bounds": bounds,
        "desktop_target_failure": valid_detail
    });
    assert!(is_valid_target_not_visible_capture(
        &with_detail,
        7480,
        327792,
        bounds
    ));

    let mut extra_content = with_detail.clone();
    extra_content["desktop_target_failure"]["pixels"] = json!([1, 2, 3]);
    assert!(!is_valid_target_not_visible_capture(
        &extra_content,
        7480,
        327792,
        bounds
    ));

    let mut invalid_hit_class = with_detail.clone();
    invalid_hit_class["desktop_target_failure"]["sample_hit_class"] = json!("PRIVATE_TITLE");
    assert!(!is_valid_target_not_visible_capture(
        &invalid_hit_class,
        7480,
        327792,
        bounds
    ));

    let mut inflated_probes = with_detail;
    inflated_probes["desktop_target_failure"]["probe_points_tested"] = json!(10);
    inflated_probes["desktop_target_failure"]["same_process_other_window_hits"] = json!(9);
    assert!(!is_valid_target_not_visible_capture(
        &inflated_probes,
        7480,
        327792,
        bounds
    ));
}
