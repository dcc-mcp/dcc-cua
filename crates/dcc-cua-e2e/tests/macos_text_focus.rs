#![cfg(all(feature = "gui-e2e", target_os = "macos"))]

use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::Duration;

use cua_driver_testkit::{ChildReaper, ax::element_index_by_id, harness_app, spawn_in_job};
use dcc_cua_core::{
    ComputerUseAction, ComputerUseDriver, ComputerUseTargetScope, ComputerUseWindowQuery,
    ComputerUseWindowWaitRequest, ConfiguredDriverOptions, PrivateWorkerOptions,
    RuntimeAuthorizationOptions, SessionPermissionMode,
};
use rstest::rstest;
use serde_json::Value;

fn field<'a>(snapshot: &'a Value, identifier: &str) -> &'a Value {
    let index = element_index_by_id(
        snapshot["tree_markdown"].as_str().expect("native AX tree"),
        identifier,
    )
    .unwrap_or_else(|| panic!("missing {identifier} in {snapshot}"));
    snapshot["elements"]
        .as_array()
        .expect("native AX elements")
        .iter()
        .find(|element| element["element_index"].as_u64() == Some(index))
        .expect("AX field matches its tree index")
}

// Exercise exact-target and fresh-observation guards through the DCC runtime.
#[rstest]
#[tokio::test]
async fn exact_macos_text_click_focuses_each_field() {
    tokio::time::timeout(Duration::from_secs(90), text_focus_round_trip())
        .await
        .expect("text focus regression exceeded its bounded deadline");
}

async fn text_focus_round_trip() {
    let binary = std::env::var_os("DCC_CUA_E2E_BINARY")
        .map(PathBuf::from)
        .expect("DCC_CUA_E2E_BINARY must point to the packaged DCC executable");
    assert!(binary.is_file(), "DCC private worker binary is missing");
    let fixture = harness_app(
        "harness-appkit",
        "CuaTestHarness.AppKit.app/Contents/MacOS/CuaTestHarness.AppKit",
    );
    assert!(fixture.is_file(), "official AppKit fixture is missing");
    let state_dir = tempfile::tempdir().expect("AppKit task state directory");
    let mut command = Command::new(fixture);
    command
        .env("CUA_APPKIT_TASK_STATE", state_dir.path().join("state.json"))
        .stdout(Stdio::null())
        .stderr(Stdio::inherit());
    let child = spawn_in_job(&mut command).expect("launch AppKit text fields");
    let pid = child.id();
    let mut reaper = ChildReaper::new();
    reaper.push(child);

    let driver = ComputerUseDriver::create_private_worker(PrivateWorkerOptions {
        binary_path: binary.to_string_lossy().into_owned(),
        host_bundle_id: "com.dcc-cua.host".into(),
        startup_timeout_ms: Some(30_000),
        shutdown_timeout_ms: Some(5_000),
        configured_driver: ConfiguredDriverOptions {
            claude_code_compatibility: false,
            authorization: RuntimeAuthorizationOptions {
                allowed_modes: vec![SessionPermissionMode::Standard],
                compatibility_mode: SessionPermissionMode::Standard,
                compatibility_capability_manifest_path: None,
                compatibility_bounded_manifest_path: None,
                unrestricted_acknowledged: false,
                max_session_ttl_seconds: 120,
                max_idle_ttl_seconds: 90,
            },
        },
        environment: Vec::new(),
        inherit_stderr: false,
    })
    .expect("start packaged DCC private worker");
    let ready = driver
        .wait_for_window(&ComputerUseWindowWaitRequest {
            query: ComputerUseWindowQuery {
                process_id: Some(pid),
                on_screen_only: true,
                ..Default::default()
            },
            timeout_ms: Some(30_000),
            interval_ms: Some(100),
        })
        .await
        .expect("wait for exact AppKit process window");
    let windows = ready["windows"].as_array().expect("native windows");
    assert_eq!(windows.len(), 1, "ambiguous fixture window: {ready}");
    let window_id = windows[0]["window_id"].as_u64().expect("window id");
    let title = windows[0]["title"].as_str().expect("window title");
    eprintln!(
        "provider=dcc-cua runtime={} sdk=0.68.1 target_pid={pid} target_hwnd={window_id}",
        env!("CARGO_PKG_VERSION")
    );
    let mut session = driver
        .session(
            ComputerUseTargetScope {
                process_id: Some(pid),
                window_handle: Some(window_id),
                window_title: Some(title.into()),
            },
            "AppKit Test Harness",
            "macos-text-focus",
        )
        .expect("bind exact DCC runtime session");
    session.start().await.expect("start exact-window session");

    for (identifier, text) in [("txt-note", "note-cua"), ("txt-input", "focus-cua")] {
        let before = session.screenshot().await.expect("fresh bound AX snapshot");
        assert_eq!(before.observation.process_id, pid);
        assert_eq!(before.observation.window_handle, window_id);
        let element = field(&before.accessibility, identifier);
        assert_eq!(element["role"], "AXTextField");
        let token = element["element_token"].as_str().expect("bound AX token");
        let clicked = session
            .perform_action(&ComputerUseAction {
                action: "click".into(),
                observation_id: Some(before.observation.observation_id),
                element_token: Some(token.into()),
                delivery_mode: Some("background".into()),
                ..Default::default()
            })
            .await
            .expect("click text role through exact DCC session");
        assert_eq!(clicked.value["success"], true, "{}", clicked.value);
        assert_eq!(
            clicked.value["cua"]["structuredContent"]["effect"], "confirmed",
            "text focus requires positive native readback: {}",
            clicked.value
        );
        let focused = session
            .screenshot()
            .await
            .expect("fresh typing observation");
        let typed = session
            .perform_action(&ComputerUseAction {
                action: "type_chars".into(),
                observation_id: Some(focused.observation.observation_id),
                text: Some(text.into()),
                type_chars_only: true,
                delivery_mode: Some("background".into()),
                ..Default::default()
            })
            .await
            .expect("type into the clicked field without a selector");
        assert_eq!(typed.value["success"], true, "{}", typed.value);
    }
    let after = session
        .screenshot()
        .await
        .expect("final native field readback");
    assert_eq!(after.observation.process_id, pid);
    assert_eq!(after.observation.window_handle, window_id);
    assert_eq!(field(&after.accessibility, "txt-note")["value"], "note-cua");
    assert_eq!(
        field(&after.accessibility, "txt-input")["value"],
        "focus-cua"
    );
    eprintln!("exact_macos_text_click_focuses_each_field passed two-field AX readback");
    session.stop().await.expect("stop exact-window session");
}
