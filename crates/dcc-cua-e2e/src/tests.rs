#[cfg(feature = "gui-e2e")]
use std::net::TcpListener;
#[cfg(feature = "gui-e2e")]
use std::path::PathBuf;
#[cfg(feature = "gui-e2e")]
use std::process::{Command, Stdio};
#[cfg(feature = "gui-e2e")]
use std::time::{Duration, Instant};

#[cfg(feature = "gui-e2e")]
use cua_driver_testkit::{
    BrowserFixtureServer, ChildReaper, FixtureJournal, harness_app, spawn_in_job,
};
mod fixture_output;
#[cfg(feature = "gui-e2e")]
use dcc_cua_client::{HostClient, HostClientError, HostProcess, HostResponse, SnapshotTransport};
#[cfg(feature = "gui-e2e")]
use rstest::rstest;
#[cfg(feature = "gui-e2e")]
use serde_json::{Value, json};

#[cfg(feature = "gui-e2e")]
mod browser_refresh;
#[cfg(all(feature = "gui-e2e", windows))]
mod cli_exact_window;
#[cfg(feature = "gui-e2e")]
mod snapshot_readiness;
#[cfg(all(feature = "gui-e2e", windows))]
mod windows_activation;
#[cfg(all(feature = "gui-e2e", windows))]
mod windows_background;
#[cfg(all(feature = "gui-e2e", windows))]
mod windows_fixture_layout;
#[cfg(feature = "gui-e2e")]
use browser_refresh::{
    browser_mutation_with_pre_dispatch_refresh_recovery, safe_pre_dispatch_refresh_error,
};

#[cfg(feature = "gui-e2e")]
const FIXTURE_TITLE: &str = "CuaTestHarness Electron";
#[cfg(feature = "gui-e2e")]
const FIXTURE_MARKER: &str = "WEB_HARNESS_MARKER_v1";
#[cfg(feature = "gui-e2e")]
const SESSION_ID: &str = "controlled-gui-e2e";
#[cfg(feature = "gui-e2e")]
const GRANT_ID: &str = "controlled-gui-e2e-grant";
#[cfg(feature = "gui-e2e")]
const BROWSER_COMPLETENESS_HTML: &str = r#"<!doctype html>
<html><head><meta charset="utf-8"><title>CUA browser completeness</title></head>
<body>
  <p data-cua-id="page-marker">BROWSER_COMPLETENESS_MARKER_v1</p>
  <label data-cua-id="upload-chooser" for="upload" aria-label="standalone-upload">Choose upload</label>
  <input data-cua-id="upload" id="upload" aria-label="standalone-upload" type="file" hidden>
  <span data-cua-id="upload-state" id="upload-state">upload=0</span>
  <a data-cua-id="download" aria-label="standalone-download" href="/download" download>Download fixture</a>
  <script>
    const publish = () => {
      const state = {};
      document.querySelectorAll('[data-cua-id]').forEach(element => {
        const entry = { text: (element.textContent || '').trim() };
        if ('value' in element) entry.value = element.value;
        state[element.dataset.cuaId] = entry;
      });
      fetch(window.__CUA_E2E_FIXTURE_JOURNAL_URL, {
        method: 'POST', headers: {'Content-Type': 'text/plain'}, body: JSON.stringify(state)
      }).catch(() => {});
    };
    document.getElementById('upload').addEventListener('change', event => {
      const names = Array.from(event.target.files).map(file => file.name).join(',');
      document.getElementById('upload-state').textContent = `upload=${event.target.files.length}:${names}`;
      publish();
    });
    new MutationObserver(publish).observe(document.body, {subtree:true, childList:true, characterData:true});
    window.addEventListener('load', publish, {once:true});
  </script>
</body></html>"#;

#[cfg(feature = "gui-e2e")]
fn fixture() -> (PathBuf, &'static [&'static str]) {
    #[cfg(target_os = "windows")]
    {
        (
            harness_app("harness-electron", "CuaTestHarness.Electron.exe"),
            &[
                "--no-sandbox",
                "--disable-gpu",
                "--force-renderer-accessibility",
            ],
        )
    }
    #[cfg(target_os = "macos")]
    {
        (
            harness_app(
                "harness-electron",
                "CuaTestHarness.Electron.app/Contents/MacOS/Electron",
            ),
            &["--force-renderer-accessibility"],
        )
    }
    #[cfg(target_os = "linux")]
    {
        (
            harness_app("harness-electron", "CuaTestHarness.Electron"),
            &[
                "--no-sandbox",
                "--disable-gpu",
                "--force-renderer-accessibility",
            ],
        )
    }
}

#[cfg(all(feature = "gui-e2e", windows))]
fn wpf_fixture() -> PathBuf {
    harness_app("harness-wpf", "CuaTestHarness.Wpf.exe")
}

#[cfg(feature = "gui-e2e")]
fn native_menu_fixture() -> (PathBuf, &'static str) {
    #[cfg(target_os = "windows")]
    {
        (wpf_fixture(), "WPF Test Harness")
    }
    #[cfg(target_os = "macos")]
    {
        (
            harness_app(
                "harness-appkit",
                "CuaTestHarness.AppKit.app/Contents/MacOS/CuaTestHarness.AppKit",
            ),
            "AppKit Test Harness",
        )
    }
    #[cfg(target_os = "linux")]
    {
        (
            harness_app("harness-gtk3", "CuaTestHarness.Gtk3"),
            "GTK3 Test Harness",
        )
    }
}

#[cfg(feature = "gui-e2e")]
fn first_window(response: &Value) -> &Value {
    response["result"]["windows"]
        .as_array()
        .and_then(|windows| windows.first())
        .expect("the fixture must expose one scoped window")
}

#[cfg(feature = "gui-e2e")]
fn semantic_locator(element: &Value) -> Value {
    if let Some(token) = element["element_token"].as_str() {
        return json!({"element_token": token});
    }
    let index = element["element_index"]
        .as_u64()
        .or_else(|| element["index"].as_u64())
        .expect("the semantic match must expose an element locator");
    json!({"element_index": index})
}

#[cfg(feature = "gui-e2e")]
fn screenshot_point(snapshot: &Value, element: &Value) -> (f64, f64) {
    screenshot_point_at(snapshot, element, 0.5)
}

#[cfg(feature = "gui-e2e")]
fn screenshot_point_at(snapshot: &Value, element: &Value, horizontal_fraction: f64) -> (f64, f64) {
    assert!((0.0..=1.0).contains(&horizontal_fraction));
    let (frame, width_key, height_key) = if element["frame"].is_object() {
        (&element["frame"], "w", "h")
    } else {
        (&element["bounds"], "width", "height")
    };
    let center_x = frame["x"].as_f64().expect("element frame x")
        + frame[width_key].as_f64().expect("element frame width") * horizontal_fraction;
    let center_y = frame["y"].as_f64().expect("element frame y")
        + frame[height_key].as_f64().expect("element frame height") / 2.0;
    let source = snapshot["observation"]["source_rect"]
        .as_array()
        .expect("snapshot source rect");
    let image_width = snapshot["observation"]["width"]
        .as_f64()
        .expect("snapshot width");
    let image_height = snapshot["observation"]["height"]
        .as_f64()
        .expect("snapshot height");
    let x = (center_x - source[0].as_f64().expect("source x")) * image_width
        / source[2].as_f64().expect("source width");
    let y = (center_y - source[1].as_f64().expect("source y")) * image_height
        / source[3].as_f64().expect("source height");
    eprintln!(
        "raw-input target frame={frame} source={} image={image_width}x{image_height} point=({x}, {y})",
        snapshot["observation"]["source_rect"]
    );
    assert!(
        x >= 0.0 && x < image_width && y >= 0.0 && y < image_height,
        "element center ({x}, {y}) is outside the exact-window snapshot ({image_width}x{image_height})"
    );
    (x, y)
}

#[cfg(feature = "gui-e2e")]
fn assert_png(image: &[u8]) {
    assert!(
        image.len() > 8 && image.starts_with(b"\x89PNG\r\n\x1a\n"),
        "the Host must return captured PNG pixels"
    );
}

#[cfg(feature = "gui-e2e")]
fn allocate_loopback_port() -> u16 {
    TcpListener::bind(("127.0.0.1", 0))
        .expect("allocate Electron CDP port")
        .local_addr()
        .expect("read Electron CDP port")
        .port()
}

#[cfg(feature = "gui-e2e")]
fn browser_ref_by_text(snapshot: &Value, text: &str) -> String {
    let structured = &snapshot["result"]["structuredContent"];
    structured["refs"]
        .as_array()
        .into_iter()
        .flat_map(|refs| refs.iter())
        .filter(|entry| {
            entry["label"]
                .as_str()
                .or_else(|| entry["name"].as_str())
                .is_some_and(|label| label.contains(text))
        })
        .find_map(|entry| entry["ref"].as_str().map(str::to_owned))
        .unwrap_or_else(|| panic!("browser snapshot is missing ref text {text:?}: {snapshot}"))
}

#[cfg(feature = "gui-e2e")]
fn browser_snapshot_id(snapshot: &Value) -> String {
    let structured = &snapshot["result"]["structuredContent"];
    structured["snapshot_id"]
        .as_str()
        .or_else(|| structured["snapshot"]["id"].as_str())
        .expect("browser snapshot id")
        .to_owned()
}

#[cfg(feature = "gui-e2e")]
fn assert_exact_browser_origin(
    snapshot: &Value,
    target_id: &str,
    tab_id: &str,
    expected_url: &str,
) {
    let structured = &snapshot["result"]["structuredContent"];
    assert_eq!(structured["target_id"], target_id, "{structured}");
    let tab = structured["tabs"].as_array().and_then(|tabs| {
        tabs.iter()
            .find(|candidate| candidate["tab_id"].as_str() == Some(tab_id))
    });
    assert!(
        structured["tab_id"].as_str() == Some(tab_id) || tab.is_some(),
        "exact browser tab is missing: {structured}"
    );
    let actual_url = structured["url"]
        .as_str()
        .or_else(|| structured["snapshot"]["url"].as_str())
        .or_else(|| structured["page"]["url"].as_str())
        .or_else(|| tab.and_then(|tab| tab["url"].as_str()))
        .unwrap_or_else(|| panic!("exact browser tab omitted its URL: {structured}"));
    assert_eq!(
        http_origin(actual_url),
        http_origin(expected_url),
        "browser snapshot escaped the controlled fixture origin: {structured}"
    );
}

#[cfg(feature = "gui-e2e")]
fn http_origin(url: &str) -> &str {
    let scheme_end = url
        .find("://")
        .unwrap_or_else(|| panic!("browser URL omitted an HTTP(S) scheme: {url}"));
    let path_start = url[scheme_end + 3..]
        .find('/')
        .map_or(url.len(), |index| scheme_end + 3 + index);
    &url[..path_start]
}

#[cfg(feature = "gui-e2e")]
fn wait_for_journal(journal: &FixtureJournal, id: &str, expected: &str) {
    let deadline = Instant::now() + Duration::from_secs(15);
    while journal.text(id).as_deref() != Some(expected) {
        assert!(
            Instant::now() < deadline,
            "fixture state {id:?} did not reach {expected:?}: {}",
            journal.snapshot()
        );
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[cfg(feature = "gui-e2e")]
fn wait_for_browser_fixture(server: &BrowserFixtureServer, id: &str, expected: &str) {
    let deadline = Instant::now() + Duration::from_secs(15);
    while server.text(id).as_deref() != Some(expected) {
        assert!(
            Instant::now() < deadline,
            "browser fixture state {id:?} did not reach {expected:?}: {}",
            server.snapshot()
        );
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[cfg(all(feature = "gui-e2e", windows))]
fn wait_for_fixture_file(path: &std::path::Path, id: &str, expected: &str) {
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        let state = std::fs::read(path)
            .ok()
            .and_then(|body| serde_json::from_slice::<Value>(&body).ok());
        if state.as_ref().and_then(|state| state[id]["text"].as_str()) == Some(expected) {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "fixture file state {id:?} did not reach {expected:?}: {}",
            state.unwrap_or(Value::Null)
        );
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[cfg(feature = "gui-e2e")]
async fn host_request(host: &mut HostProcess, method: &str, params: Value) -> HostResponse {
    client_request(host.client_mut(), method, params).await
}

#[cfg(feature = "gui-e2e")]
async fn host_request_with_pre_dispatch_refresh_recovery(
    host: &mut HostProcess,
    method: &str,
    params: Value,
    window_capability: &str,
) -> HostResponse {
    assert!(
        matches!(method, "browser_prepare" | "browser_navigate"),
        "refresh recovery must not replay requests carrying snapshot-bound refs"
    );
    let response = tokio::time::timeout(
        Duration::from_secs(90),
        host.client_mut().request(method, params.clone()),
    )
    .await
    .unwrap_or_else(|_| panic!("Host request {method:?} exceeded 90 seconds"));
    match response {
        Ok(response) => response,
        Err(HostClientError::Remote {
            code,
            message,
            response,
        }) if code == "session_refresh_required" => {
            assert!(
                safe_pre_dispatch_refresh_error(&message, &response),
                "{response}"
            );
            let refreshed = host_request(
                host,
                "accessibility_snapshot",
                json!({
                    "session_id": SESSION_ID,
                    "task_grant_id": GRANT_ID,
                    "window_capability": window_capability,
                    "max_nodes": 1_000,
                    "max_depth": 20
                }),
            )
            .await;
            assert!(refreshed.value["observation_id"].is_string());
            assert!(refreshed.value["accessibility_state_id"].is_string());
            host_request(host, method, params).await
        }
        Err(error) => panic!("Host request {method:?} failed: {error:?}"),
    }
}

#[cfg(feature = "gui-e2e")]
async fn client_request(client: &mut HostClient, method: &str, params: Value) -> HostResponse {
    let started = Instant::now();
    let response = tokio::time::timeout(Duration::from_secs(90), client.request(method, params))
        .await
        .unwrap_or_else(|_| panic!("Host request {method:?} exceeded 90 seconds"))
        .unwrap_or_else(|error| panic!("Host request {method:?} failed: {error:?}"));
    eprintln!(
        "Host request {method:?} completed in {:?}",
        started.elapsed()
    );
    response
}

#[cfg(feature = "gui-e2e")]
async fn expect_user_interrupted(client: &mut HostClient, params: Value) {
    let error = tokio::time::timeout(
        Duration::from_secs(90),
        client.request("get_session_state", params),
    )
    .await
    .expect("interrupted Host request exceeded 90 seconds")
    .expect_err("the second endpoint session must observe the shared stop");
    assert!(
        matches!(error, HostClientError::Remote { ref code, .. } if code == "user_interrupted"),
        "unexpected shared-stop response: {error:?}"
    );
}

#[cfg(feature = "gui-e2e")]
async fn start_endpoint_clients(
    binary: &std::path::Path,
    reaper: &mut ChildReaper,
    client_name: &str,
) -> (Vec<HostClient>, Option<tempfile::TempDir>) {
    #[cfg(windows)]
    let (endpoint, endpoint_directory) = (
        format!(
            r"\\.\pipe\dcc-cua-gui-e2e-{}-{client_name}",
            std::process::id()
        ),
        None,
    );
    #[cfg(unix)]
    let (endpoint, endpoint_directory) = {
        use std::os::unix::fs::PermissionsExt;

        let directory = tempfile::Builder::new()
            .permissions(std::fs::Permissions::from_mode(0o700))
            .tempdir()
            .expect("create private Host endpoint directory");
        (
            directory
                .path()
                .join("host.sock")
                .to_string_lossy()
                .into_owned(),
            Some(directory),
        )
    };
    let mut host_command = Command::new(binary);
    host_command
        .args(["host", "--endpoint"])
        .arg(&endpoint)
        .stdout(Stdio::null())
        .stderr(Stdio::inherit());
    dcc_cua_client::configure_spawned_host(&mut host_command);
    reaper
        .spawn(&mut host_command)
        .expect("launch endpoint dcc-cua Host");

    let mut clients = Vec::new();
    for index in 0..2 {
        let deadline = Instant::now() + Duration::from_secs(15);
        let client = loop {
            match HostClient::connect_with_transport(
                endpoint.clone(),
                format!("{client_name}-{index}"),
                SnapshotTransport::SharedMemory,
            )
            .await
            {
                Ok(client) => break client,
                Err(error) => {
                    assert!(
                        Instant::now() < deadline,
                        "endpoint Host did not accept client {index}: {error:?}"
                    );
                    tokio::time::sleep(Duration::from_millis(100)).await;
                }
            }
        };
        clients.push(client);
    }
    (clients, endpoint_directory)
}

#[cfg(feature = "gui-e2e")]
#[rstest]
#[tokio::test]
async fn controlled_electron_round_trip() {
    let binary = std::env::var_os("DCC_CUA_E2E_BINARY")
        .map(PathBuf::from)
        .expect("DCC_CUA_E2E_BINARY must point to dcc-cua");
    assert!(
        binary.is_file(),
        "Host binary is missing: {}",
        binary.display()
    );

    let (fixture_path, fixture_args) = fixture();
    assert!(
        fixture_path.is_file(),
        "official CUA Electron fixture is missing: {}",
        fixture_path.display()
    );
    let journal = FixtureJournal::start();
    let cdp_port = allocate_loopback_port();
    // Declared before the reaper: its failure tail is read after the child is reaped.
    let fixture_output = fixture_output::FixtureOutput::new();
    let mut fixture_command = Command::new(&fixture_path);
    fixture_command
        .args(fixture_args)
        .env("CUA_E2E_FIXTURE_JOURNAL_URL", journal.url())
        .env("CUA_ELECTRON_CDP_PORT", cdp_port.to_string())
        .stdout(fixture_output.stdout())
        .stderr(Stdio::inherit());
    let fixture_child = spawn_in_job(&mut fixture_command).expect("launch official CUA fixture");
    let fixture_pid = fixture_child.id();
    let mut fixture_reaper = ChildReaper::new();
    fixture_reaper.push(fixture_child);

    let mut host = HostProcess::spawn_with_host_args(
        &binary,
        "controlled-gui-e2e",
        SnapshotTransport::BinaryFrame,
        &["--grant", "existing-profile"],
    )
    .await
    .expect("launch dcc-cua Host");
    let doctor = host_request(&mut host, "doctor", json!({})).await;
    assert_eq!(
        doctor.value["checks"]["driver"]["success"], true,
        "Host driver is unavailable: {}",
        doctor.value
    );
    assert_eq!(
        doctor.value["checks"]["health"]["success"], true,
        "Host health check failed: {}",
        doctor.value
    );

    let ready = host_request(
        &mut host,
        "wait_for_window",
        json!({
            "query": {"process_id": fixture_pid, "on_screen_only": true},
            "timeout_ms": 30_000,
            "interval_ms": 100
        }),
    )
    .await;
    let window = first_window(&ready.value);
    let window_id = window["window_id"].as_u64().expect("window id");
    let window_title = window["title"].as_str().expect("window title");
    eprintln!(
        "provider=dcc-cua runtime={} target_pid={fixture_pid} target_hwnd={window_id} browser_endpoint=127.0.0.1:{cdp_port}",
        env!("CARGO_PKG_VERSION")
    );
    assert!(
        window_title.starts_with(FIXTURE_TITLE),
        "unexpected fixture title: {window_title}"
    );

    wait_for_journal(&journal, "page-marker", FIXTURE_MARKER);
    let opened = host_request(
        &mut host,
        "open_session",
        json!({
            "session_id": SESSION_ID,
            "grant": {
                "task_grant_id": GRANT_ID,
                "application_label": "Electron",
                "process_id": fixture_pid,
                "window_handle": window_id,
                "window_title": window_title,
                "allow_raw_input": true,
                "allow_browser_input": true,
                "allow_browser_prepare": true,
                "allow_browser_download": true,
                "allow_session_escalation": true
            }
        }),
    )
    .await;
    let capability = opened.value["window_capability"]
        .as_str()
        .expect("window capability")
        .to_owned();
    host_request(
        &mut host,
        "escalate_session",
        json!({
            "session_id": SESSION_ID,
            "task_grant_id": GRANT_ID,
            "window_capability": capability,
            "reason": "ax_tree_pixel_mismatch",
            "detail": "controlled GUI E2E permits exact-window pixel fallback"
        }),
    )
    .await;
    assert_eq!(opened.value["marker"]["visible"], true);
    assert_eq!(opened.value["banner"]["managed_by"], "dcc-cua");
    // The exterior execution frame is a live fence state: the worker exposes it
    // only while the exact target is foreground, after session_opened is built.
    // session_opened therefore reports the stable contract fields, not a frame
    // snapshot; raw-input/session-state checks below fence the live frame.
    assert!(opened.value["banner"]["target_frame_visible"].is_boolean());
    assert_eq!(opened.value["banner"]["stop_key"], "Escape");
    assert!(opened.value["banner"]["motion"].is_object());
    assert_eq!(opened.value["cursor"]["visible"], true);
    assert_eq!(opened.value["cursor"]["shape"], "mouse_pointer");
    assert_eq!(opened.value["cursor"]["theme"], "default");
    assert_eq!(opened.value["cursor"]["render_backend"], "cua-driver-sdk");

    if opened.value["cursor"]["render_backend"] != "unavailable" {
        host_request(
            &mut host,
            "cursor_tool",
            json!({
                "session_id": SESSION_ID,
                "task_grant_id": GRANT_ID,
                "window_capability": capability,
                "tool": "move_cursor",
                "arguments": {"x": 64, "y": 64}
            }),
        )
        .await;
        let cursor_state = host_request(
            &mut host,
            "cursor_tool",
            json!({
                "session_id": SESSION_ID,
                "task_grant_id": GRANT_ID,
                "window_capability": capability,
                "tool": "get_agent_cursor_state",
                "arguments": {}
            }),
        )
        .await;
        let state = &cursor_state.value["result"]["structuredContent"];
        assert_eq!(state["session"], SESSION_ID);
        assert_eq!(state["enabled"], true);
        assert!(state["badge"]["show_session_label"].is_boolean());
    }

    let bound = |name: &str| {
        window["bounds"][name]
            .as_f64()
            .unwrap_or_else(|| panic!("fixture window omitted numeric {name} bound: {window}"))
    };
    let initial_x = bound("x");
    let initial_y = bound("y");
    let requested = [
        if initial_x > 32.0 {
            initial_x - 16.0
        } else {
            initial_x + 16.0
        },
        if initial_y > 32.0 {
            initial_y - 16.0
        } else {
            initial_y + 16.0
        },
        bound("width"),
        bound("height"),
    ];
    let frame = host_request(
        &mut host,
        "set_window_frame",
        json!({
            "session_id": SESSION_ID,
            "task_grant_id": GRANT_ID,
            "window_capability": capability,
            "frame": {
                "x": requested[0],
                "y": requested[1],
                "width": requested[2],
                "height": requested[3]
            }
        }),
    )
    .await;
    assert_confirmed_window_frame(&frame.value, requested);

    // DOM load is journaled before macOS necessarily exposes the renderer's AX
    // tree. Observe this same bound session until that tree is ready for input.
    // Both the page marker and the editable field must appear in the same AX
    // observation: `find` reads the cached snapshot root, and on slower hosts
    // the field can enter the tree after the marker.
    let snapshot = snapshot_readiness::wait_for_markers(
        async || {
            let snapshot = host_request(
                &mut host,
                "snapshot",
                json!({
                    "session_id": SESSION_ID,
                    "task_grant_id": GRANT_ID,
                    "window_capability": capability,
                    "max_nodes": 1_000,
                    "max_depth": 20
                }),
            )
            .await;
            assert_png(
                snapshot
                    .binary_attachment
                    .as_deref()
                    .expect("snapshot PNG attachment"),
            );
            snapshot
        },
        &[FIXTURE_MARKER, "txt-input"],
        Duration::from_secs(10),
        Duration::from_millis(100),
    )
    .await
    .expect("fixture accessibility tree must become ready");
    assert!(snapshot.value["root"].to_string().contains(FIXTURE_MARKER));
    let observation_id = snapshot.value["observation_id"]
        .as_str()
        .expect("observation id")
        .to_owned();
    let accessibility_state_id = snapshot.value["accessibility_state_id"]
        .as_str()
        .expect("accessibility state id")
        .to_owned();

    let found = host_request(
        &mut host,
        "find",
        json!({
            "session_id": SESSION_ID,
            "task_grant_id": GRANT_ID,
            "window_capability": capability,
            "query": {"text": "txt-input", "max_results": 1}
        }),
    )
    .await;
    let input = found.value["matches"]
        .as_array()
        .and_then(|matches| matches.first())
        .expect("semantic text input match");
    let locator = semantic_locator(input);
    let expected = "host-ipc-e2e";
    let mut action = json!({
        "action": if cfg!(target_os = "linux") { "type" } else { "set_text" },
        "input_kind": "semantic",
        "intent": "ordinary_edit",
        "delivery_mode": if cfg!(target_os = "linux") { "foreground" } else { "background" },
        "text": expected
    });
    action
        .as_object_mut()
        .expect("action object")
        .extend(locator.as_object().expect("locator object").clone());

    let completed = host_request(
        &mut host,
        "execute_action",
        json!({
            "session_id": SESSION_ID,
            "task_grant_id": GRANT_ID,
            "window_capability": capability,
            "observation_id": observation_id,
            "accessibility_state_id": accessibility_state_id,
            "action": action,
            "capture_after": true,
            "post_snapshot_max_nodes": 1_000,
            "post_snapshot_max_depth": 20
        }),
    )
    .await;
    if cfg!(windows) {
        assert_eq!(
            completed.value["success"], true,
            "action failed: {}",
            completed.value
        );
        assert_png(
            completed
                .binary_attachment
                .as_deref()
                .expect("post-action PNG attachment"),
        );

        let verified = host_request(
            &mut host,
            "wait_for",
            json!({
                "session_id": SESSION_ID,
                "task_grant_id": GRANT_ID,
                "window_capability": capability,
                "condition": {
                    "kind": "text_contains",
                    "text": format!("mirror={expected}"),
                    "timeout_ms": 30_000,
                    "interval_ms": 100
                }
            }),
        )
        .await;
        assert_eq!(
            verified.value["success"], true,
            "semantic verification failed: {}",
            verified.value
        );
        wait_for_journal(&journal, "lbl-input-mirror", &format!("mirror={expected}"));
    } else {
        assert_eq!(completed.value["success"], false, "{}", completed.value);
        assert_eq!(completed.value["error"], "hard_denied");
        assert_eq!(completed.value["policy_tier"], "hard_deny");
        assert!(completed.binary_attachment.is_none());
    }

    let raw_snapshot = host_request(
        &mut host,
        "snapshot",
        json!({
            "session_id": SESSION_ID,
            "task_grant_id": GRANT_ID,
            "window_capability": capability,
            "max_nodes": 1_000,
            "max_depth": 20
        }),
    )
    .await;
    let raw_target = host_request(
        &mut host,
        "find",
        json!({
            "session_id": SESSION_ID,
            "task_grant_id": GRANT_ID,
            "window_capability": capability,
            "query": {"text": "Increment", "max_results": 1}
        }),
    )
    .await;
    let raw_target = raw_target.value["matches"]
        .as_array()
        .and_then(|matches| matches.first())
        .expect("raw-input click target");
    let (x, y) = screenshot_point(&raw_snapshot.value, raw_target);
    #[cfg(windows)]
    windows_activation::physically_focus_exact_window(fixture_pid, window_id);
    let raw_moved = host_request(
        &mut host,
        "execute_action",
        json!({
            "session_id": SESSION_ID,
            "task_grant_id": GRANT_ID,
            "window_capability": capability,
            "observation_id": raw_snapshot.value["observation_id"],
            "accessibility_state_id": raw_snapshot.value["accessibility_state_id"],
            "action": {
                "action": "move",
                "input_kind": "raw_input",
                "intent": "navigate",
                "delivery_mode": "foreground",
                "x": x,
                "y": y
            },
            "capture_after": true,
            "post_snapshot_max_nodes": 1_000,
            "post_snapshot_max_depth": 20
        }),
    )
    .await;
    assert_eq!(
        raw_moved.value["success"], true,
        "raw-input move failed: {}",
        raw_moved.value
    );
    wait_for_journal(&journal, "lbl-counter", "counter=0");

    let browser_prepare_params = json!({
        "session_id": SESSION_ID,
        "task_grant_id": GRANT_ID,
        "window_capability": capability,
        "request": {
            "allow_launch": false,
            "strategy": {"kind": "existing_profile"}
        }
    });
    let prepared = host_request_with_pre_dispatch_refresh_recovery(
        &mut host,
        "browser_prepare",
        browser_prepare_params,
        &capability,
    )
    .await;
    assert_eq!(
        prepared.value["result"]["structuredContent"]["prepared"], true,
        "browser_prepare failed: {}",
        prepared.value
    );

    let bound = host_request(
        &mut host,
        "browser_snapshot",
        json!({
            "session_id": SESSION_ID,
            "task_grant_id": GRANT_ID,
            "window_capability": capability,
            "request": {"snapshot_format": "semantic_v2"}
        }),
    )
    .await;
    let browser_state = &bound.value["result"]["structuredContent"];
    assert_eq!(browser_state["binding_quality"], "exact");
    let target_id = browser_state["target_id"]
        .as_str()
        .expect("browser target id")
        .to_owned();
    let tab_id = browser_state["tabs"]
        .as_array()
        .and_then(|tabs| tabs.iter().find(|tab| tab["active"] == true))
        .and_then(|tab| tab["tab_id"].as_str())
        .expect("active browser tab id")
        .to_owned();

    browser_mutation_with_pre_dispatch_refresh_recovery(
        &mut host,
        "browser_click",
        &target_id,
        &tab_id,
        &capability,
        "Increment",
        json!({}),
    )
    .await;
    wait_for_journal(&journal, "lbl-counter", "counter=1");

    let browser_expected = "browser-host-ipc-e2e";
    browser_mutation_with_pre_dispatch_refresh_recovery(
        &mut host,
        "browser_type",
        &target_id,
        &tab_id,
        &capability,
        "txt-input",
        json!({
            "text": browser_expected,
            "replace": true
        }),
    )
    .await;
    wait_for_journal(
        &journal,
        "lbl-input-mirror",
        &format!("mirror={browser_expected}"),
    );

    browser_mutation_with_pre_dispatch_refresh_recovery(
        &mut host,
        "browser_pointer",
        &target_id,
        &tab_id,
        &capability,
        "Click target",
        json!({
            "action": "double_click",
            "input_route": "dom_event"
        }),
    )
    .await;
    wait_for_journal(&journal, "lbl-last-action", "last_action=double_click");

    let browser_fixture = BrowserFixtureServer::start(BROWSER_COMPLETENESS_HTML);
    let foreground_navigation = host_request_with_pre_dispatch_refresh_recovery(
        &mut host,
        "browser_navigate",
        json!({
            "session_id": SESSION_ID,
            "task_grant_id": GRANT_ID,
            "window_capability": capability,
            "request": {
                "target_id": target_id,
                "tab_id": tab_id,
                "url": browser_fixture.page_url(),
                "delivery_mode": "foreground"
            }
        }),
        &capability,
    )
    .await;
    let foreground_state = &foreground_navigation.value["result"]["structuredContent"];
    assert_eq!(
        foreground_state["target_id"], target_id,
        "{foreground_state}"
    );
    assert_eq!(foreground_state["tab_id"], tab_id, "{foreground_state}");
    assert_eq!(foreground_state["status"], "error", "{foreground_state}");
    assert_eq!(foreground_state["dispatched"], true, "{foreground_state}");
    assert_eq!(foreground_state["activated"], false, "{foreground_state}");
    assert_eq!(foreground_state["activation_state"], "unverified");
    assert_eq!(
        foreground_state["error_code"],
        "foreground_tab_activation_unverified"
    );
    assert_eq!(foreground_state["blind_retry"], false);
    assert_eq!(foreground_state["fresh_observation_required"], true);
    assert_eq!(foreground_state["readback_state"], "not_provided");
    assert_eq!(foreground_state["refs_invalidated"], true);
    wait_for_browser_fixture(
        &browser_fixture,
        "page-marker",
        "BROWSER_COMPLETENESS_MARKER_v1",
    );
    let origin_snapshot = host_request(
        &mut host,
        "browser_snapshot",
        json!({
            "session_id": SESSION_ID,
            "task_grant_id": GRANT_ID,
            "window_capability": capability,
            "request": {
                "target_id": target_id,
                "tab_id": tab_id,
                "snapshot_format": "semantic_v2"
            }
        }),
    )
    .await;
    assert_exact_browser_origin(
        &origin_snapshot.value,
        &target_id,
        &tab_id,
        browser_fixture.page_url(),
    );
    let activation = host_request(
        &mut host,
        "browser_activate_tab",
        json!({
            "session_id": SESSION_ID,
            "task_grant_id": GRANT_ID,
            "window_capability": capability,
            "request": {
                "target_id": target_id,
                "tab_id": tab_id,
                "snapshot_id": browser_snapshot_id(&origin_snapshot.value),
            }
        }),
    )
    .await;
    let activation_state = &activation.value["result"]["structuredContent"];
    assert_eq!(activation_state["status"], "ok", "{activation_state}");
    assert_eq!(activation_state["activated"], true, "{activation_state}");
    assert_eq!(
        activation_state["visibility_state"], "visible",
        "{activation_state}"
    );
    assert_eq!(activation_state["fresh_observation_required"], true);
    eprintln!(
        "provider=dcc-cua runtime={} target_pid={fixture_pid} target_hwnd={window_id} browser_origin={}",
        env!("CARGO_PKG_VERSION"),
        http_origin(browser_fixture.page_url())
    );

    let upload_directory = tempfile::tempdir().expect("create browser upload directory");
    let upload_path = upload_directory.path().join("fixture-upload.txt");
    std::fs::write(&upload_path, b"fixture upload payload").expect("write browser upload file");
    let upload_path = std::fs::canonicalize(upload_path).expect("canonical browser upload file");
    // Driver 0.85.0 removed browser_set_input_files and hidden file-input ref
    // stamping; address the page's live semantic ref to verify snapshot
    // binding, typed refusal, and local-path non-leakage.
    let uploaded = browser_mutation_with_pre_dispatch_refresh_recovery(
        &mut host,
        "browser_set_input_files",
        &target_id,
        &tab_id,
        &capability,
        "standalone-download",
        json!({"files": [upload_path]}),
    )
    .await;
    let upload_state = &uploaded.value["result"]["structuredContent"];
    assert_eq!(upload_state["status"], "refused", "{upload_state}");
    assert_eq!(
        upload_state["refusal"]["code"], "browser_input_files_unavailable",
        "{upload_state}"
    );
    assert!(
        !uploaded.value.to_string().contains("fixture-upload.txt"),
        "browser upload response leaked a local path: {}",
        uploaded.value
    );
    wait_for_browser_fixture(&browser_fixture, "upload-state", "upload=0");

    let dialog_result = host_request(
        &mut host,
        "browser_dialog",
        json!({
            "session_id": SESSION_ID,
            "task_grant_id": GRANT_ID,
            "window_capability": capability,
            "request": {
                "target_id": target_id,
                "tab_id": tab_id,
                "action": "inspect"
            }
        }),
    )
    .await;
    assert_eq!(
        dialog_result.value["result"]["structuredContent"]["refusal"]["code"],
        "browser_dialog_unavailable"
    );

    let download_directory = tempfile::tempdir().expect("create browser download directory");
    let downloaded = browser_mutation_with_pre_dispatch_refresh_recovery(
        &mut host,
        "browser_download",
        &target_id,
        &tab_id,
        &capability,
        "standalone-download",
        json!({
            "destination_root": download_directory.path()
        }),
    )
    .await;
    let download_state = &downloaded.value["result"]["structuredContent"];
    assert_eq!(download_state["status"], "refused", "{download_state}");
    assert_eq!(
        download_state["refusal"]["code"], "browser_download_unavailable",
        "{download_state}"
    );
    let downloads = std::fs::read_dir(download_directory.path())
        .expect("read browser download directory")
        .collect::<Result<Vec<_>, _>>()
        .expect("enumerate browser downloads");
    assert!(
        downloads.is_empty(),
        "Driver 0.85.0 does not support browser downloads"
    );

    host_request(&mut host, "stop_session", json!({"session_id": SESSION_ID})).await;
    let status = host.shutdown().await.expect("stop Host process");
    assert!(status.success(), "Host exited unsuccessfully: {status}");
    drop(fixture_reaper);
}

#[cfg(feature = "gui-e2e")]
fn assert_confirmed_window_frame(frame: &Value, requested: [f64; 4]) {
    assert_eq!(frame["result"]["success"], true, "{}", frame);
    assert_eq!(frame["result"]["effect"], "confirmed");
    let actual = frame["result"]["target"]["bounds"]
        .as_array()
        .expect("revalidated window bounds")
        .iter()
        .map(|value| value.as_f64().expect("numeric revalidated bound"))
        .collect::<Vec<_>>();
    assert_eq!(actual.len(), requested.len());
    for (actual, requested) in actual.iter().zip(requested) {
        assert!(
            (actual - requested).abs() <= 2.0,
            "CUA confirmed a frame without matching independent readback: {}",
            frame
        );
    }
}

// Both Electron instances otherwise open at (120, 120). Keep the two targets
// disjoint even on a 1024x768 runner with space for the menu bar and Dock.
#[cfg(feature = "gui-e2e")]
const PARALLEL_MAC_FRAMES: [[f64; 4]; 2] =
    [[24.0, 64.0, 456.0, 600.0], [520.0, 64.0, 456.0, 600.0]];

#[cfg(feature = "gui-e2e")]
#[rstest]
fn parallel_mac_frames_leave_room_for_independent_hover_points() {
    let [left, right] = PARALLEL_MAC_FRAMES;
    for [x, y, width, height] in PARALLEL_MAC_FRAMES {
        assert!(x >= 16.0 && y >= 48.0);
        assert!(x + width <= 1024.0 && y + height <= 704.0);
        assert!(width > 57.0 && height > 137.0);
    }
    // Each origin and width can differ from the request by two points.
    assert!(left[0] + left[2] + 4.0 < right[0] - 2.0);
}

#[cfg(all(feature = "gui-e2e", not(windows)))]
#[rstest]
#[tokio::test]
async fn independent_endpoint_clients_serialize_scoped_raw_input() {
    let binary = std::env::var_os("DCC_CUA_E2E_BINARY")
        .map(PathBuf::from)
        .expect("DCC_CUA_E2E_BINARY must point to dcc-cua");
    assert!(
        binary.is_file(),
        "Host binary is missing: {}",
        binary.display()
    );

    let (fixture_path, fixture_args) = fixture();
    assert!(
        fixture_path.is_file(),
        "official CUA Electron fixture is missing: {}",
        fixture_path.display()
    );
    let mut journals = Vec::new();
    let mut fixture_reaper = ChildReaper::new();
    let mut fixture_pids = Vec::new();
    let mut fixture_profiles = Vec::new();
    for _ in 0..2 {
        let journal = FixtureJournal::start();
        let cdp_port = allocate_loopback_port();
        let profile = tempfile::tempdir().expect("create isolated Electron profile");
        let mut command = Command::new(&fixture_path);
        command
            .args(fixture_args)
            .arg(format!("--user-data-dir={}", profile.path().display()))
            .env("CUA_E2E_FIXTURE_JOURNAL_URL", journal.url())
            .env("CUA_ELECTRON_CDP_PORT", cdp_port.to_string())
            .stdout(Stdio::null())
            .stderr(Stdio::inherit());
        let child = spawn_in_job(&mut command).expect("launch official CUA fixture");
        fixture_pids.push(child.id());
        fixture_reaper.push(child);
        journals.push(journal);
        fixture_profiles.push(profile);
    }

    let (mut clients, endpoint_directory) = start_endpoint_clients(
        &binary,
        &mut fixture_reaper,
        "concurrent-controlled-gui-e2e",
    )
    .await;
    for journal in &journals {
        wait_for_journal(journal, "page-marker", FIXTURE_MARKER);
    }

    let mut sessions = Vec::new();
    for (index, pid) in fixture_pids.iter().copied().enumerate() {
        let client = &mut clients[index];
        let ready = client_request(
            client,
            "wait_for_window",
            json!({
                "query": {"process_id": pid, "on_screen_only": true},
                "timeout_ms": 30_000,
                "interval_ms": 100
            }),
        )
        .await;
        let window = first_window(&ready.value);
        let window_id = window["window_id"].as_u64().expect("window id");
        let window_title = window["title"].as_str().expect("window title");
        assert!(window_title.starts_with(FIXTURE_TITLE));
        let session_id = "shared-public-session".to_owned();
        let grant_id = format!("concurrent-gui-grant-{index}");
        let opened = client_request(
            client,
            "open_session",
            json!({
                "session_id": session_id,
                "grant": {
                    "task_grant_id": grant_id,
                    "application_label": "Electron",
                    "process_id": pid,
                    "window_handle": window_id,
                    "window_title": window_title,
                    "allow_raw_input": true,
                    "allow_session_escalation": true
                }
            }),
        )
        .await;
        assert_eq!(opened.value["marker"]["visible"], true);
        assert_eq!(opened.value["cursor"]["visible"], true);
        let capability = opened.value["window_capability"]
            .as_str()
            .expect("window capability")
            .to_owned();
        #[cfg(target_os = "macos")]
        {
            let requested = PARALLEL_MAC_FRAMES[index];
            let [x, y, width, height] = requested;
            let frame = client_request(
                client,
                "set_window_frame",
                json!({
                    "session_id": session_id,
                    "task_grant_id": grant_id,
                    "window_capability": capability,
                    "frame": {"x": x, "y": y, "width": width, "height": height}
                }),
            )
            .await;
            assert_confirmed_window_frame(&frame.value, requested);
        }
        client_request(
            client,
            "escalate_session",
            json!({
                "session_id": session_id,
                "task_grant_id": grant_id,
                "window_capability": capability,
                "reason": "ax_tree_pixel_mismatch",
                "detail": "controlled concurrent E2E permits exact-window pixel fallback"
            }),
        )
        .await;
        sessions.push((session_id, grant_id, capability));
    }

    assert_eq!(sessions[0].0, sessions[1].0);
    assert_ne!(sessions[0].2, sessions[1].2);
    for (index, (session_id, grant_id, capability)) in sessions.iter().enumerate() {
        let state = client_request(
            &mut clients[index],
            "get_session_state",
            json!({
                "session_id": session_id,
                "task_grant_id": grant_id,
                "window_capability": capability
            }),
        )
        .await;
        assert_eq!(
            state.value["state"]["structuredContent"]["session"],
            session_id.as_str(),
            "unexpected session state response: {}",
            state.value
        );
        assert_eq!(
            state.value["state"]["structuredContent"]["effective_scope"],
            "window"
        );
    }
    let mut raw_input_requests = Vec::new();
    for (index, (session_id, grant_id, capability)) in sessions.iter().enumerate() {
        let client = &mut clients[index];
        let snapshot = snapshot_readiness::wait_for_marker(
            async || {
                let snapshot = client_request(
                    client,
                    "snapshot",
                    json!({
                        "session_id": session_id,
                        "task_grant_id": grant_id,
                        "window_capability": capability,
                        "max_nodes": 1_000,
                        "max_depth": 20
                    }),
                )
                .await;
                assert_eq!(
                    snapshot.value["image"]["encoding"], "shared_memory",
                    "parallel snapshot must use the negotiated shared-memory transport: {}",
                    snapshot.value
                );
                snapshot
            },
            FIXTURE_MARKER,
            Duration::from_secs(10),
            Duration::from_millis(100),
        )
        .await
        .expect("parallel fixture accessibility tree must become ready");
        assert!(snapshot.value["root"].to_string().contains(FIXTURE_MARKER));
        let observation_id = snapshot.value["observation_id"]
            .as_str()
            .expect("parallel observation id")
            .to_owned();
        let accessibility_state_id = snapshot.value["accessibility_state_id"]
            .as_str()
            .expect("parallel accessibility state id")
            .to_owned();
        let found = client_request(
            client,
            "find",
            json!({
                "session_id": session_id,
                "task_grant_id": grant_id,
                "window_capability": capability,
                "query": {"text": "Increment", "max_results": 1}
            }),
        )
        .await;
        let target = found.value["matches"]
            .as_array()
            .and_then(|matches| matches.first())
            .expect("parallel raw-input target");
        let (x, y) = screenshot_point(&snapshot.value, target);
        raw_input_requests.push(json!({
            "session_id": session_id,
            "task_grant_id": grant_id,
            "window_capability": capability,
            "observation_id": observation_id,
            "accessibility_state_id": accessibility_state_id,
            "action": {
                "action": "move",
                "input_kind": "raw_input",
                "intent": "navigate",
                "delivery_mode": "foreground",
                "x": x,
                "y": y
            },
            "capture_after": true,
            "post_snapshot_max_nodes": 1_000,
            "post_snapshot_max_depth": 20
        }));
    }
    let (first_clients, second_clients) = clients.split_at_mut(1);
    let first = client_request(
        &mut first_clients[0],
        "execute_action",
        raw_input_requests.remove(0),
    );
    let second = client_request(
        &mut second_clients[0],
        "execute_action",
        raw_input_requests.remove(0),
    );
    let (first, second) = tokio::join!(first, second);
    assert_eq!(first.value["success"], true, "{}", first.value);
    assert_eq!(second.value["success"], true, "{}", second.value);
    for journal in &journals {
        wait_for_journal(journal, "lbl-counter", "counter=0");
    }
    let stopped = client_request(
        &mut clients[0],
        "stop_session",
        json!({"session_id": sessions[0].0}),
    )
    .await;
    assert_eq!(stopped.value["type"], "session_stopped");
    let still_active = client_request(
        &mut clients[1],
        "snapshot",
        json!({
            "session_id": sessions[1].0,
            "task_grant_id": sessions[1].1,
            "window_capability": sessions[1].2,
            "max_nodes": 1_000,
            "max_depth": 20
        }),
    )
    .await;
    assert!(
        still_active.value["root"]
            .to_string()
            .contains(FIXTURE_MARKER),
        "stopping the same public id on another connection must not end this runtime session: {}",
        still_active.value
    );
    let interrupted = client_request(&mut clients[0], "interrupt_all", json!({})).await;
    assert_eq!(interrupted.value["scope"], "host_process");
    assert_eq!(interrupted.value["stopped_window_sessions"], 0);
    expect_user_interrupted(
        &mut clients[1],
        json!({
            "session_id": sessions[1].0,
            "task_grant_id": sessions[1].1,
            "window_capability": sessions[1].2,
        }),
    )
    .await;
    drop(clients);
    drop(fixture_reaper);
    drop(endpoint_directory);
}

#[cfg(feature = "gui-e2e")]
#[rstest]
#[tokio::test]
async fn controlled_native_menu_round_trip() {
    let binary = std::env::var_os("DCC_CUA_E2E_BINARY")
        .map(PathBuf::from)
        .expect("DCC_CUA_E2E_BINARY must point to dcc-cua");
    let (fixture_path, application_label) = native_menu_fixture();
    assert!(
        fixture_path.is_file(),
        "official CUA native fixture is missing: {}",
        fixture_path.display()
    );

    let mut command = Command::new(&fixture_path);
    #[cfg(windows)]
    let fixture_state_dir = tempfile::tempdir().expect("create native fixture state directory");
    #[cfg(windows)]
    let fixture_state_path = fixture_state_dir.path().join("state.json");
    #[cfg(windows)]
    command.env("CUA_E2E_FIXTURE_STATE_PATH", &fixture_state_path);
    command.stdout(Stdio::null()).stderr(Stdio::inherit());
    let fixture_child = spawn_in_job(&mut command).expect("launch official CUA native fixture");
    let fixture_pid = fixture_child.id();
    let mut fixture_reaper = ChildReaper::new();
    fixture_reaper.push(fixture_child);
    #[cfg(windows)]
    wait_for_fixture_file(&fixture_state_path, "page-marker", "WPF_HARNESS_MARKER_v1");

    let mut host = HostProcess::spawn(
        &binary,
        "controlled-native-menu-e2e",
        SnapshotTransport::BinaryFrame,
    )
    .await
    .expect("launch dcc-cua Host");
    let ready = host_request(
        &mut host,
        "wait_for_window",
        json!({
            "query": {"process_id": fixture_pid, "on_screen_only": true},
            "timeout_ms": 30_000,
            "interval_ms": 100
        }),
    )
    .await;
    let window = first_window(&ready.value);
    let window_id = window["window_id"].as_u64().expect("window id");
    let window_title = window["title"].as_str().expect("window title");
    eprintln!(
        "provider=dcc-cua runtime={} target_pid={fixture_pid} target_hwnd={window_id}",
        env!("CARGO_PKG_VERSION")
    );
    let opened = host_request(
        &mut host,
        "open_session",
        json!({
            "session_id": "controlled-native-menu-e2e",
            "grant": {
                "task_grant_id": "controlled-native-menu-e2e-grant",
                "application_label": application_label,
                "process_id": fixture_pid,
                "window_handle": window_id,
                "window_title": window_title,
                "allow_menu_invoke": true
            }
        }),
    )
    .await;
    let capability = opened.value["window_capability"]
        .as_str()
        .expect("window capability")
        .to_owned();
    let initial = host_request(
        &mut host,
        "accessibility_snapshot",
        json!({
            "session_id": "controlled-native-menu-e2e",
            "task_grant_id": "controlled-native-menu-e2e-grant",
            "window_capability": capability,
            "max_nodes": 1_000,
            "max_depth": 20
        }),
    )
    .await;
    assert!(
        initial.value["root"]
            .to_string()
            .contains("menu_action=none"),
        "native fixture initial menu state is missing: {}",
        initial.value
    );
    #[cfg(windows)]
    windows_activation::physically_focus_exact_window(fixture_pid, window_id);

    let invoked = host_request(
        &mut host,
        "invoke_menu",
        json!({
            "session_id": "controlled-native-menu-e2e",
            "task_grant_id": "controlled-native-menu-e2e-grant",
            "window_capability": capability,
            "request": {"path": ["Window", "Arrange", "Left"]}
        }),
    )
    .await;
    assert_eq!(invoked.value["result"]["success"], true);
    assert_eq!(invoked.value["result"]["effect"], "unverifiable");
    assert_eq!(invoked.value["result"]["verification_required"], true);

    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        let post = host_request(
            &mut host,
            "accessibility_snapshot",
            json!({
                "session_id": "controlled-native-menu-e2e",
                "task_grant_id": "controlled-native-menu-e2e-grant",
                "window_capability": capability,
                "max_nodes": 1_000,
                "max_depth": 20
            }),
        )
        .await;
        if post.value["root"]
            .to_string()
            .contains("menu_action=window_arrange_left")
        {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "native menu post-state did not update: {}",
            post.value
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    host_request(
        &mut host,
        "stop_session",
        json!({"session_id": "controlled-native-menu-e2e"}),
    )
    .await;
    let status = host.shutdown().await.expect("stop Host process");
    assert!(status.success(), "Host exited unsuccessfully: {status}");
    drop(fixture_reaper);
}

#[cfg(all(feature = "gui-e2e", windows))]
fn launch_wpf_fixture(
    path: &std::path::Path,
    reaper: &mut ChildReaper,
) -> (u32, tempfile::TempDir) {
    let directory = tempfile::tempdir().expect("create WPF fixture state directory");
    let state = directory.path().join("state.json");
    let child = spawn_in_job(
        Command::new(path)
            .env("CUA_E2E_FIXTURE_STATE_PATH", &state)
            .stdout(Stdio::null())
            .stderr(Stdio::inherit()),
    )
    .expect("launch official CUA WPF fixture");
    let pid = child.id();
    reaper.push(child);
    wait_for_fixture_file(&state, "page-marker", "WPF_HARNESS_MARKER_v1");
    (pid, directory)
}

#[cfg(all(feature = "gui-e2e", windows))]
#[rstest]
#[tokio::test]
async fn windows_endpoint_sessions_keep_background_uia_and_use_task_granted_raw_input() {
    let binary = std::env::var_os("DCC_CUA_E2E_BINARY")
        .map(PathBuf::from)
        .expect("DCC_CUA_E2E_BINARY must point to dcc-cua");
    let fixture_path = wpf_fixture();
    assert!(
        fixture_path.is_file(),
        "official CUA WPF fixture is missing: {}",
        fixture_path.display()
    );

    let mut fixture_reaper = ChildReaper::new();
    let mut fixture_pids = Vec::new();
    let mut fixture_state_dirs = Vec::new();
    for _ in 0..2 {
        let (pid, state_dir) = launch_wpf_fixture(&fixture_path, &mut fixture_reaper);
        fixture_pids.push(pid);
        fixture_state_dirs.push(state_dir);
    }

    let (mut clients, endpoint_directory) =
        start_endpoint_clients(&binary, &mut fixture_reaper, "windows-background-uia-e2e").await;
    let mut window_targets = Vec::new();
    for (index, &pid) in fixture_pids.iter().enumerate() {
        let ready = client_request(
            &mut clients[index],
            "wait_for_window",
            json!({
                "query": {"process_id": pid, "on_screen_only": true},
                "timeout_ms": 30_000,
                "interval_ms": 100
            }),
        )
        .await;
        let window = first_window(&ready.value);
        let window_handle = window["window_id"].as_u64().expect("window id");
        eprintln!(
            "provider=dcc-cua runtime={} target_pid={pid} target_hwnd={window_handle}",
            env!("CARGO_PKG_VERSION")
        );
        window_targets.push((
            pid,
            window_handle,
            window["title"].as_str().expect("window title").to_owned(),
            window["app_name"]
                .as_str()
                .expect("window application")
                .to_owned(),
        ));
    }

    let foreground = unsafe { windows_sys::Win32::UI::WindowsAndMessaging::GetForegroundWindow() }
        as usize as u64;
    window_targets.sort_by_key(|(_, window_handle, _, _)| *window_handle == foreground);
    assert_ne!(
        window_targets[0].1, foreground,
        "two WPF windows must include one non-foreground target"
    );
    for (process_id, window_handle, _, _) in &window_targets {
        assert_eq!(
            dcc_cua_platform_windows::exact_window_capture_route(*process_id, *window_handle)
                .expect("classify exact-window capture identity"),
            dcc_cua_platform_windows::ExactWindowCaptureRoute::VerifiedVisible,
            "separate instances of one executable must not publish unattested WGC pixels"
        );
    }

    let mut sessions = Vec::new();
    for (index, (pid, window_handle, window_title, _)) in window_targets.iter().enumerate() {
        let session_id = "shared-windows-public-session".to_owned();
        let grant_id = format!("windows-background-uia-grant-{index}");
        let opened = client_request(
            &mut clients[index],
            "open_session",
            json!({
                "session_id": session_id,
                "grant": {
                    "task_grant_id": grant_id,
                    "application_label": "WPF",
                    "process_id": pid,
                    "window_handle": window_handle,
                    "window_title": window_title,
                    "allow_raw_input": true,
                    "allow_session_escalation": true
                }
            }),
        )
        .await;
        windows_fixture_layout::assert_banner_visible(&opened.value);
        sessions.push((
            index,
            session_id,
            grant_id,
            opened.value["window_capability"]
                .as_str()
                .expect("window capability")
                .to_owned(),
            *window_handle,
        ));
    }
    assert_eq!(sessions[0].1, sessions[1].1);
    assert_ne!(sessions[0].3, sessions[1].3);
    windows_fixture_layout::arrange_and_assert_cross_host_pixels(
        &mut clients,
        &sessions,
        &window_targets,
    )
    .await;
    // `arrange_and_assert_cross_host_pixels` invokes `focus_exact_window` from
    // the separate test-runner process, which can trigger human pointer
    // takeover on the Host subprocess before the background UIA loop starts.
    let first_client_index = sessions[0].0;
    windows_activation::confirm_resume_after_runner_focus(
        &mut clients,
        &sessions,
        first_client_index,
    )
    .await;
    for (index, (client_index, session_id, grant_id, capability, window_handle)) in
        sessions.iter().enumerate()
    {
        let scope = json!({
            "session_id": session_id,
            "task_grant_id": grant_id,
            "window_capability": capability,
        });
        let before_focus = client_request(
            &mut clients[*client_index],
            "get_window_state",
            scope.clone(),
        )
        .await;
        let (foreground_process_id, foreground_before) = window_targets
            .iter()
            .find(|(_, candidate, _, _)| candidate != window_handle)
            .map(|(process_id, window_handle, _, _)| (*process_id, *window_handle))
            .expect("controlled competing WPF fixture");

        // Establish the competing foreground before collecting action evidence.
        // The external focus transition can invalidate a previous observation;
        // it is not part of the intended background semantic action.
        windows_activation::physically_focus_exact_window(foreground_process_id, foreground_before);
        let after_focus = client_request(
            &mut clients[*client_index],
            "get_window_state",
            scope.clone(),
        )
        .await;
        assert_eq!(after_focus.value["state"]["foreground"], false);
        eprintln!(
            "background fixture={index} target_foreground_before={} target_foreground_after={}",
            before_focus.value["state"]["foreground"], after_focus.value["state"]["foreground"]
        );
        windows_activation::confirm_resume_after_runner_focus(
            &mut clients,
            &sessions,
            *client_index,
        )
        .await;
        windows_activation::assert_exact_foreground_window(
            foreground_process_id,
            foreground_before,
        );

        let client = &mut clients[*client_index];
        let mut observe = scope.clone();
        observe["max_nodes"] = json!(1_000);
        observe["max_depth"] = json!(20);
        // A second explicit observation supersedes the first even with the
        // foreground held steady, providing a deterministic freshness negative.
        let older = client_request(client, "accessibility_snapshot", observe.clone()).await;
        let snapshot = client_request(client, "accessibility_snapshot", observe).await;
        assert_eq!(snapshot.value["root"]["backend"], "windows_uia");
        assert!(older.value["observation_id"].is_string());
        assert!(snapshot.value["observation_id"].is_string());
        assert_ne!(
            older.value["observation_id"],
            snapshot.value["observation_id"]
        );
        let mut find = scope.clone();
        find["query"] = json!({"text": "txt-input", "max_results": 1});
        let found = client_request(client, "find", find).await;
        assert_eq!(
            found.value["accessibility_state_id"], snapshot.value["accessibility_state_id"],
            "find must return the state ID of the current observation"
        );
        let input = found.value["matches"]
            .as_array()
            .and_then(|matches| matches.first())
            .expect("WPF UIA input match");
        let target_pid = window_targets
            .iter()
            .find(|(_, handle, _, _)| handle == window_handle)
            .expect("controlled background target")
            .0;
        let launch_index = fixture_pids
            .iter()
            .position(|pid| *pid == target_pid)
            .expect("fixture launch identity");
        let state_path = fixture_state_dirs[launch_index].path().join("state.json");
        wait_for_fixture_file(&state_path, "txt-input", "");

        let expected = format!("windows-background-uia-e2e-{index}");
        let mut action = json!({
            "action": "set_text",
            "input_kind": "semantic",
            "intent": "ordinary_edit",
            "delivery_mode": "background",
            "text": expected
        });
        action.as_object_mut().expect("action object").extend(
            semantic_locator(input)
                .as_object()
                .expect("locator object")
                .clone(),
        );
        let mut stale_action = action.clone();
        stale_action["text"] = json!("stale-observation-must-not-edit");
        let mut stale_request = scope.clone();
        stale_request["observation_id"] = older.value["observation_id"].clone();
        stale_request["accessibility_state_id"] = older.value["accessibility_state_id"].clone();
        stale_request["action"] = stale_action;
        stale_request["capture_after"] = json!(false);
        let refused = tokio::time::timeout(
            Duration::from_secs(90),
            client.request("execute_action", stale_request),
        )
        .await
        .expect("stale request must settle");
        assert!(
            matches!(&refused, Err(HostClientError::Remote { code, message, .. })
                if code == "stale_observation" && message.contains("latest host snapshot")),
            "superseded observation must be refused before dispatch: {refused:?}"
        );
        wait_for_fixture_file(&state_path, "txt-input", "");
        eprintln!(
            "background fixture={index} observation_superseded=true stale_refused=true unchanged=true"
        );
        windows_activation::assert_exact_foreground_window(
            foreground_process_id,
            foreground_before,
        );

        let mut request = scope;
        request["observation_id"] = snapshot.value["observation_id"].clone();
        request["accessibility_state_id"] = found.value["accessibility_state_id"].clone();
        request["action"] = action;
        request["capture_after"] = json!(false);
        let completed = client_request(client, "execute_action", request).await;
        assert_eq!(completed.value["success"], true);
        windows_activation::assert_exact_foreground_window(
            foreground_process_id,
            foreground_before,
        );
        wait_for_fixture_file(&state_path, "txt-input", &expected);
        let updated = client_request(
            client,
            "accessibility_snapshot",
            json!({
                "session_id": session_id,
                "task_grant_id": grant_id,
                "window_capability": capability,
                "max_nodes": 1_000,
                "max_depth": 20
            }),
        )
        .await;
        assert!(
            updated.value["root"]
                .to_string()
                .contains(&format!("windows-background-uia-e2e-{index}")),
            "background UIA post-state is missing: {}",
            updated.value
        );
    }

    let (active_client, first_session_id, first_grant_id, first_capability, window_handle) =
        sessions
            .iter()
            .find(|(client_index, ..)| *client_index == 0)
            .expect("first endpoint client session");
    let active_text_index = sessions
        .iter()
        .position(|(client_index, ..)| *client_index == 0)
        .expect("first endpoint UIA text index");
    let active_client = *active_client;
    // The test runner's external `focus_exact_window` click is intentionally
    // untrusted by the separate Host subprocess and can pause input on the
    // leased target until a fresh observation and explicit `resume_session`
    // confirmation are recorded.
    let process_id = windows_fixture_layout::focus_exact_window(&window_targets, *window_handle);
    let _ = client_request(
        &mut clients[active_client],
        "accessibility_snapshot",
        json!({
            "session_id": first_session_id,
            "task_grant_id": first_grant_id,
            "window_capability": first_capability,
            "max_nodes": 1_000,
            "max_depth": 20
        }),
    )
    .await;
    windows_activation::confirm_resume_after_runner_focus(&mut clients, &sessions, active_client)
        .await;
    let bootstrap_activation = clients[active_client]
        .request(
            "change_window_state",
            json!({
                "session_id": first_session_id,
                "task_grant_id": first_grant_id,
                "window_capability": first_capability,
                "operation": "activate"
            }),
        )
        .await;
    let bootstrap_activation = match bootstrap_activation {
        Err(HostClientError::Remote { ref code, .. }) if code == "user_interrupted" => {
            // The human-takeover contract now pauses this session until the
            // same connection explicitly resumes it. The fixture uses a
            // controlled focus handoff above, so resume and retry the exact
            // activation once before treating another refusal as a failure.
            client_request(
                &mut clients[active_client],
                "resume_session",
                json!({
                    "session_id": first_session_id,
                    "task_grant_id": first_grant_id,
                    "window_capability": first_capability,
                }),
            )
            .await;
            clients[active_client]
                .request(
                    "change_window_state",
                    json!({
                        "session_id": first_session_id,
                        "task_grant_id": first_grant_id,
                        "window_capability": first_capability,
                        "operation": "activate"
                    }),
                )
                .await
        }
        other => other,
    };
    assert!(
        bootstrap_activation.is_ok()
            || bootstrap_activation
                .as_ref()
                .is_err_and(windows_activation::is_safe_foreground_refusal),
        "unexpected bootstrap activation result: {bootstrap_activation:?}"
    );
    windows_fixture_layout::focus_exact_window(&window_targets, *window_handle);
    windows_activation::confirm_resume_after_runner_focus(&mut clients, &sessions, active_client)
        .await;
    client_request(
        &mut clients[active_client],
        "escalate_session",
        json!({
            "session_id": first_session_id,
            "task_grant_id": first_grant_id,
            "window_capability": first_capability,
            "reason": "ax_tree_pixel_mismatch",
            "detail": "controlled Escape E2E permits an exact-window pixel observation"
        }),
    )
    .await;
    let escape_snapshot = client_request(
        &mut clients[active_client],
        "snapshot",
        json!({
            "session_id": first_session_id,
            "task_grant_id": first_grant_id,
            "window_capability": first_capability,
            "max_nodes": 1_000,
            "max_depth": 20,
        }),
    )
    .await;

    let expected_raw_text = format!("mirror=windows-background-uia-e2e-{active_text_index}9");
    windows_fixture_layout::assert_descendant_focus_survives_exact_focus_fence(
        &mut clients[active_client],
        &window_targets,
        windows_fixture_layout::DescendantFocusCase {
            process_id,
            window_handle: *window_handle,
            session_id: first_session_id,
            grant_id: first_grant_id,
            capability: first_capability,
            initial_snapshot: &escape_snapshot,
            automation_id: "txt-input",
            key: "9",
            expected_text: &expected_raw_text,
        },
    )
    .await;

    let second_focus_snapshot = client_request(
        &mut clients[active_client],
        "snapshot",
        json!({
            "session_id": first_session_id,
            "task_grant_id": first_grant_id,
            "window_capability": first_capability,
            "max_nodes": 1_000,
            "max_depth": 20,
        }),
    )
    .await;
    windows_fixture_layout::assert_descendant_focus_survives_exact_focus_fence(
        &mut clients[active_client],
        &window_targets,
        windows_fixture_layout::DescendantFocusCase {
            process_id,
            window_handle: *window_handle,
            session_id: first_session_id,
            grant_id: first_grant_id,
            capability: first_capability,
            initial_snapshot: &second_focus_snapshot,
            automation_id: "txt-deferred-input",
            key: "8",
            expected_text: "deferred_mirror=8",
        },
    )
    .await;

    windows_fixture_layout::focus_exact_window(&window_targets, *window_handle);
    windows_activation::confirm_resume_after_runner_focus(&mut clients, &sessions, active_client)
        .await;
    let escape_snapshot = client_request(
        &mut clients[active_client],
        "snapshot",
        json!({
            "session_id": first_session_id,
            "task_grant_id": first_grant_id,
            "window_capability": first_capability,
            "max_nodes": 1_000,
            "max_depth": 20,
        }),
    )
    .await;
    let pressed = client_request(
        &mut clients[active_client],
        "execute_action",
        json!({
            "session_id": first_session_id,
            "task_grant_id": first_grant_id,
            "window_capability": first_capability,
            "observation_id": escape_snapshot.value["observation_id"],
            "accessibility_state_id": escape_snapshot.value["accessibility_state_id"],
            "action": {
                "action": "keypress",
                "input_kind": "raw_input",
                "intent": "navigate",
                "delivery_mode": "foreground",
                "keys": ["ESC"]
            },
            "capture_after": false
        }),
    )
    .await;
    assert_eq!(pressed.value["success"], true, "{}", pressed.value);
    assert_eq!(pressed.value["policy_tier"], "task_grant");
    windows_activation::assert_exact_foreground_window(process_id, *window_handle);
    for (client_index, session_id, grant_id, capability, _) in &sessions {
        let alive = client_request(
            &mut clients[*client_index],
            "get_session_state",
            json!({
                "session_id": session_id,
                "task_grant_id": grant_id,
                "window_capability": capability,
            }),
        )
        .await;
        assert_eq!(
            alive.value["state"]["structuredContent"]["session"],
            session_id.as_str(),
            "an accepted raw Escape must not interrupt Host sessions: {}",
            alive.value
        );
    }

    let (
        competing_client,
        competing_session,
        competing_grant,
        competing_capability,
        competing_hwnd,
    ) = sessions
        .iter()
        .find(|(client_index, ..)| *client_index != active_client)
        .expect("competing WPF session");
    let competing_process_id = window_targets
        .iter()
        .find(|(_, candidate, _, _)| candidate == competing_hwnd)
        .map(|(process_id, _, _, _)| *process_id)
        .expect("competing WPF process identity");
    // The test runner's external `focus_exact_window` click is intentionally
    // untrusted by the separate Host subprocess and can advance its human
    // takeover cycle. Refresh each session's observation before activating.
    let _ = client_request(
        &mut clients[*competing_client],
        "accessibility_snapshot",
        json!({
            "session_id": competing_session,
            "task_grant_id": competing_grant,
            "window_capability": competing_capability,
            "max_depth": 10,
            "max_nodes": 100
        }),
    )
    .await;
    let competing_activation = clients[*competing_client]
        .request(
            "change_window_state",
            json!({
                "session_id": competing_session,
                "task_grant_id": competing_grant,
                "window_capability": competing_capability,
                "operation": "activate"
            }),
        )
        .await;
    match competing_activation {
        Ok(response) => {
            assert_eq!(
                response.value["result"]["success"], true,
                "{}",
                response.value
            );
            windows_activation::assert_exact_foreground_window(
                competing_process_id,
                *competing_hwnd,
            );
            let _ = client_request(
                &mut clients[active_client],
                "accessibility_snapshot",
                json!({
                    "session_id": first_session_id,
                    "task_grant_id": first_grant_id,
                    "window_capability": first_capability,
                    "max_depth": 10,
                    "max_nodes": 100
                }),
            )
            .await;
            let activation = clients[active_client]
                .request(
                    "change_window_state",
                    json!({
                        "session_id": first_session_id,
                        "task_grant_id": first_grant_id,
                        "window_capability": first_capability,
                        "operation": "activate"
                    }),
                )
                .await;
            match activation {
                Ok(response) => {
                    assert_eq!(
                        response.value["result"]["success"], true,
                        "{}",
                        response.value
                    );
                    windows_activation::assert_exact_foreground_window(process_id, *window_handle);
                }
                Err(error) if windows_activation::is_safe_foreground_refusal(&error) => {
                    windows_activation::assert_exact_foreground_window(
                        competing_process_id,
                        *competing_hwnd,
                    );
                }
                Err(error) => panic!("unexpected exact-window activation error: {error:?}"),
            }
        }
        Err(error) if windows_activation::is_safe_foreground_refusal(&error) => {
            windows_activation::assert_exact_foreground_window(process_id, *window_handle);
        }
        Err(error) => panic!("unexpected competing activation error: {error:?}"),
    }

    let interrupted = client_request(&mut clients[active_client], "interrupt_all", json!({})).await;
    assert_eq!(interrupted.value["scope"], "host_process");
    assert_eq!(interrupted.value["stopped_window_sessions"], 1);
    let interrupted_client = 1 - active_client;
    let (_, session_id, grant_id, capability, _) = sessions
        .iter()
        .find(|(client_index, ..)| *client_index == interrupted_client)
        .expect("other endpoint client session");
    expect_user_interrupted(
        &mut clients[interrupted_client],
        json!({
            "session_id": session_id,
            "task_grant_id": grant_id,
            "window_capability": capability,
        }),
    )
    .await;

    drop(clients);
    drop(fixture_reaper);
    drop(endpoint_directory);
}
