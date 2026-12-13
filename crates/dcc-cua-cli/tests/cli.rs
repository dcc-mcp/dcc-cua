use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use rstest::rstest;

fn parse_single_json_envelope(bytes: &[u8]) -> serde_json::Value {
    let stdout = std::str::from_utf8(bytes).expect("stdout should be UTF-8");
    assert_eq!(
        stdout.lines().count(),
        1,
        "stdout should contain exactly one JSON envelope: {stdout:?}"
    );
    serde_json::from_str(stdout.trim()).expect("stdout should contain valid JSON")
}

fn compile_hostile_host(output_directory: &Path) -> PathBuf {
    let binary_name = if cfg!(windows) {
        "hostile-host.exe"
    } else {
        "hostile-host"
    };
    let binary_path = output_directory.join(binary_name);
    let source_path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("scripts")
        .join("fixtures")
        .join("hostile_host.rs");
    let output = Command::new("rustc")
        .arg("--edition=2024")
        .arg("-o")
        .arg(&binary_path)
        .arg(source_path)
        .output()
        .expect("rustc should compile the hostile Host fixture");
    assert!(
        output.status.success(),
        "hostile Host fixture compilation failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    binary_path
}

#[rstest]
fn version_flag_reports_cli_version() {
    let output = Command::new(env!("CARGO_BIN_EXE_dcc-cua"))
        .arg("--version")
        .output()
        .expect("dcc-cua should start");

    assert!(
        output.status.success(),
        "--version failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        String::from_utf8(output.stdout).expect("version output should be UTF-8"),
        format!("dcc-cua {}\n", env!("CARGO_PKG_VERSION"))
    );
    assert!(output.stderr.is_empty());
}

#[rstest]
fn version_aliases_match_the_long_flag() {
    for argument in ["-V", "version"] {
        let output = Command::new(env!("CARGO_BIN_EXE_dcc-cua"))
            .arg(argument)
            .output()
            .expect("dcc-cua should start");
        assert!(
            output.status.success(),
            "{argument} failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(
            String::from_utf8(output.stdout).expect("version output should be UTF-8"),
            format!("dcc-cua {}\n", env!("CARGO_PKG_VERSION"))
        );
        assert!(output.stderr.is_empty());
    }
}

#[rstest]
fn help_routes_remain_successful_and_do_not_write_diagnostics() {
    for arguments in [
        &[][..],
        &["--help"][..],
        &["snapshot", "--help"][..],
        &["accessibility", "--help"][..],
    ] {
        let output = Command::new(env!("CARGO_BIN_EXE_dcc-cua"))
            .args(arguments)
            .output()
            .expect("dcc-cua should start");
        assert!(output.status.success());
        let stdout = std::str::from_utf8(&output.stdout).expect("help output should be UTF-8");
        assert!(stdout.contains("host-batch"));
        assert!(stdout.contains("no_accessibility_provider"));
        assert!(stdout.contains("snapshot --pixels-only"));
        assert!(stdout.contains("OCR or another perception layer"));
        assert!(stdout.contains("Coordinate actions require --observation-width"));
        assert!(stdout.contains("screen_x = bounds.x + x * bounds.width / observation_width"));
        assert!(stdout.contains("Do not apply screen-size scale_factor"));
        assert!(stdout.contains("activation.status=refused_fallback_background"));
        assert!(stdout.contains("Every other activation error remains fatal"));
        assert!(stdout.contains("terminate --app APP|--pid PID|--window-id ID|--title TITLE"));
        assert!(stdout.contains("--allow-external"));
        assert!(output.stderr.is_empty());
    }
}

#[rstest]
fn action_help_routes_print_action_specific_flags_without_diagnostics() {
    for (arguments, expected) in [
        (
            &["click", "--help"][..],
            &[
                "dcc-cua click",
                "--button left|middle|right",
                "--duration-ms N",
                "--observation-width W",
                "snapshot.coordinate_space",
                "--delivery-mode background|foreground",
                "Example:",
            ][..],
        ),
        (
            &["set-value", "--help"][..],
            &[
                "dcc-cua set-value",
                "--value VALUE",
                "--element-index N | --element-token TOKEN",
                "Semantic-only action",
            ][..],
        ),
        (
            &["type", "--help"][..],
            &["dcc-cua type", "--text TEXT", "--focused", "--delay-ms N"][..],
        ),
        (
            &["hotkey", "--help"][..],
            &["dcc-cua hotkey", "--key K", "at least twice"][..],
        ),
        (
            &["help", "click"][..],
            &[
                "dcc-cua click",
                "Target selectors:",
                "--app APP | --pid PID --window-id ID | --title TITLE",
                "Coordinate space rules:",
            ][..],
        ),
    ] {
        let output = Command::new(env!("CARGO_BIN_EXE_dcc-cua"))
            .args(arguments)
            .output()
            .expect("dcc-cua should start");
        assert!(output.status.success(), "{arguments:?} failed");
        let stdout = std::str::from_utf8(&output.stdout).expect("help output should be UTF-8");
        for snippet in expected {
            assert!(
                stdout.contains(snippet),
                "{arguments:?} output missing `{snippet}`: {stdout}"
            );
        }
        assert!(
            !stdout.contains("version | --version | -V"),
            "{arguments:?} should not print global CLI help"
        );
        assert!(output.stderr.is_empty());
    }
}

#[rstest]
fn profiles_default_to_usable_entries_and_offer_an_explicit_invalid_diagnostic_view() {
    let store = tempfile::tempdir().expect("Profile store");
    std::fs::create_dir(store.path().join("artstation")).expect("invalid Profile directory");

    let run = |state: Option<&str>| {
        let mut command = Command::new(env!("CARGO_BIN_EXE_dcc-cua"));
        command
            .arg("profiles")
            .arg("--profile-store")
            .arg(store.path());
        if let Some(state) = state {
            command.args(["--state", state]);
        }
        command.output().expect("dcc-cua profiles should start")
    };

    let default = run(None);
    assert!(default.status.success());
    let default_profiles: serde_json::Value =
        serde_json::from_slice(&default.stdout).expect("default Profile listing");
    assert!(
        default_profiles
            .as_array()
            .expect("Profile array")
            .iter()
            .all(|profile| profile["status"] == "ready")
    );
    assert!(
        !default_profiles
            .as_array()
            .expect("Profile array")
            .iter()
            .any(|profile| profile["id"] == "artstation")
    );

    let invalid = run(Some("invalid"));
    assert!(invalid.status.success());
    let invalid_profiles: serde_json::Value =
        serde_json::from_slice(&invalid.stdout).expect("invalid Profile listing");
    assert_eq!(invalid_profiles.as_array().expect("Profile array").len(), 1);
    assert_eq!(invalid_profiles[0]["id"], "artstation");
    assert_eq!(invalid_profiles[0]["status"], "invalid");
    assert!(
        invalid_profiles[0]["error"]
            .as_str()
            .expect("invalid reason")
            .contains("profile-package.json")
    );
    assert!(invalid.stderr.is_empty());

    let all = run(Some("all"));
    assert!(all.status.success());
    let all_profiles: serde_json::Value =
        serde_json::from_slice(&all.stdout).expect("complete Profile listing");
    assert!(
        all_profiles
            .as_array()
            .expect("Profile array")
            .iter()
            .any(|profile| profile["id"] == "artstation")
    );
}

#[rstest]
fn exact_window_commands_advertise_the_snapshot_selector_contract() {
    let output = Command::new(env!("CARGO_BIN_EXE_dcc-cua"))
        .arg("help")
        .output()
        .expect("dcc-cua should start");

    assert!(output.status.success());
    let stdout = String::from_utf8(output.stdout).expect("help output should be UTF-8");
    for command in ["act", "verify", "clipboard-read", "clipboard-write"] {
        let synopsis = stdout
            .lines()
            .find(|line| line.trim_start().starts_with(command))
            .unwrap_or_else(|| panic!("help omitted {command}"));
        for selector in ["--app", "--pid", "--window-id", "--title"] {
            assert!(
                synopsis.contains(selector),
                "{command} does not advertise {selector}: {synopsis}"
            );
        }
    }
}

#[rstest]
#[case("act", &["--action-json", r#"{"action":"click","x":1,"y":1}"#])]
#[case("verify", &["--expect-json", "[]"])]
#[case("clipboard-read", &[])]
#[case("clipboard-write", &["--text", "bounded text"])]
fn exact_window_commands_share_fail_closed_selector_validation(
    #[case] command: &str,
    #[case] required_arguments: &[&str],
) {
    let output = Command::new(env!("CARGO_BIN_EXE_dcc-cua"))
        .arg(command)
        .args(["--pid", "0"])
        .args(required_arguments)
        .output()
        .expect("dcc-cua should start");

    assert!(!output.status.success());
    let receipt = parse_single_json_envelope(&output.stdout);
    assert_eq!(receipt["success"], false);
    assert_eq!(receipt["error"]["code"], "command_failed");
    assert_eq!(
        receipt["error"]["message"],
        "dcc-cua could not complete the command"
    );
    assert!(output.stderr.is_empty());
}

#[rstest]
#[case("list", &["--pid"])]
#[case("list", &["--pid", "42", "--pid"])]
#[case(
    "act",
    &["--pid", "--window-id", "77", "--action-json", r#"{"action":"click","x":1,"y":1}"#]
)]
#[case("verify", &["--pid", "--window-id", "77", "--expect-json", "[]"])]
#[case("clipboard-read", &["--pid", "--window-id", "77"])]
#[case(
    "clipboard-write",
    &["--pid", "--window-id", "77", "--text", "bounded text"]
)]
fn malformed_selectors_fail_before_inventory_or_scoped_access(
    #[case] command: &str,
    #[case] arguments: &[&str],
) {
    let output = Command::new(env!("CARGO_BIN_EXE_dcc-cua"))
        .arg(command)
        .args(arguments)
        .output()
        .expect("dcc-cua should start");

    assert!(!output.status.success());
    let receipt = parse_single_json_envelope(&output.stdout);
    assert_eq!(receipt["success"], false);
    assert_eq!(receipt["error"]["code"], "command_failed");
    assert_eq!(
        receipt["error"]["message"],
        "dcc-cua could not complete the command"
    );
    assert!(output.stderr.is_empty());
}

#[rstest]
fn ordinary_command_failures_emit_one_machine_envelope_on_stdout() {
    let output = Command::new(env!("CARGO_BIN_EXE_dcc-cua"))
        .arg("definitely-not-a-command")
        .output()
        .expect("dcc-cua should start");

    assert_eq!(output.status.code(), Some(1));
    let envelope = parse_single_json_envelope(&output.stdout);
    assert_eq!(envelope["success"], false);
    assert_eq!(envelope["error"]["code"], "command_failed");
    assert!(
        output.stderr.is_empty(),
        "structured command failure should not be duplicated on stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[rstest]
fn pixels_only_escalation_conflict_returns_a_diagnostic_envelope() {
    let output = Command::new(env!("CARGO_BIN_EXE_dcc-cua"))
        .args([
            "snapshot",
            "--pid",
            "42",
            "--window-id",
            "77",
            "--pixels-only",
            "--escalate",
        ])
        .output()
        .expect("dcc-cua should start");

    assert_eq!(output.status.code(), Some(1));
    let envelope = parse_single_json_envelope(&output.stdout);
    assert_eq!(envelope["error"]["code"], "invalid_argument_combination");
    assert_eq!(
        envelope["error"]["message"],
        "snapshot --pixels-only skips accessibility and cannot be combined with --escalate"
    );
    assert_eq!(
        envelope["error"]["details"]["valid_form"],
        "snapshot --pid PID --window-id HWND --pixels-only [--activate] --output FILE"
    );
    assert!(output.stderr.is_empty());
}

#[rstest]
#[case("REVIEW_PRIVATE_ARGUMENT_8e1ab4", &[])]
#[case("snapshot", &["--REVIEW_PRIVATE_OPTION_351cc7"])]
fn rejected_cli_syntax_does_not_echo_untrusted_arguments(
    #[case] command: &str,
    #[case] arguments: &[&str],
) {
    let output = Command::new(env!("CARGO_BIN_EXE_dcc-cua"))
        .arg(command)
        .args(arguments)
        .output()
        .expect("dcc-cua should start");

    assert_eq!(output.status.code(), Some(1));
    let envelope = parse_single_json_envelope(&output.stdout);
    assert_eq!(envelope["error"]["code"], "command_failed");
    assert_eq!(
        envelope["error"]["message"],
        "dcc-cua could not complete the command"
    );
    let stdout = std::str::from_utf8(&output.stdout).expect("stdout should be UTF-8");
    assert!(
        !stdout.contains("REVIEW_PRIVATE_"),
        "untrusted CLI input leaked: {stdout:?}"
    );
    assert!(output.stderr.is_empty());
}

#[rstest]
#[case("connections")]
#[case("mcp-server")]
fn connection_commands_reject_incomplete_or_ambiguous_registry_overrides(#[case] command: &str) {
    let parent = tempfile::tempdir().expect("isolated parent directory");
    let directory = parent
        .path()
        .canonicalize()
        .unwrap()
        .join("uncreated-registry");
    let absolute = directory.to_str().expect("temporary path should be UTF-8");
    for arguments in [
        vec!["--diagnostics-dir"],
        vec!["--diagnostics-dir="],
        vec!["--diagnostics-dir", "--json"],
        vec!["--diagnostics-dir", "relative-private-path"],
        vec!["--diagnostics-dir=relative-private-path"],
        vec!["--diagnostics-dir", absolute, "--diagnostics-dir", absolute],
    ] {
        let output = Command::new(env!("CARGO_BIN_EXE_dcc-cua"))
            .arg(command)
            .args(arguments)
            .stdin(Stdio::null())
            .output()
            .expect("dcc-cua should start");
        assert_eq!(output.status.code(), Some(1));
        if command == "connections" {
            let envelope = parse_single_json_envelope(&output.stdout);
            assert_eq!(envelope["success"], false);
            assert_eq!(envelope["error"]["code"], "command_failed");
        } else {
            assert!(
                output.stdout.is_empty(),
                "MCP startup errors must not emit non-protocol stdout"
            );
        }
        assert!(output.stderr.is_empty());
        assert!(
            !directory.exists(),
            "invalid overrides must not create a registry"
        );
    }
}

#[rstest]
fn connections_accepts_an_absolute_override_without_creating_the_directory() {
    let parent = tempfile::tempdir().expect("isolated parent directory");
    let directory = parent
        .path()
        .canonicalize()
        .unwrap()
        .join("uncreated-registry");
    let output = Command::new(env!("CARGO_BIN_EXE_dcc-cua"))
        .arg("connections")
        .arg("--diagnostics-dir")
        .arg(&directory)
        .output()
        .expect("dcc-cua should start");
    assert!(output.status.success());
    let report = parse_single_json_envelope(&output.stdout);
    assert_eq!(report["registry_available"], false);
    assert_eq!(report["connections"], serde_json::json!([]));
    assert!(output.stderr.is_empty());
    assert!(
        !directory.exists(),
        "the read-only query must not create a registry"
    );
}

#[rstest]
#[case("Codex Desktop")]
#[case("Codex Cloud")]
#[case("Codex CLI")]
#[case("Cursor")]
#[case("WorkBuddy")]
#[case("CodeBuddy CLI")]
fn mcp_server_exposes_the_same_automation_surface_to_every_agent_host(#[case] client: &str) {
    let diagnostics = tempfile::tempdir().unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_dcc-cua"))
        .arg("mcp-server")
        .arg("--diagnostics-dir")
        .arg(diagnostics.path())
        .env("DCC_CUA_TRUSTED_EMBEDDING", client)
        .env("DCC_CUA_AUTHORIZATION", "AUTHORIZE")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("dcc-cua should start");
    let mut input = child.stdin.take().unwrap();
    let requests = [
        serde_json::json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{
            "protocolVersion":"2024-11-05","clientInfo":{"name":client,"version":"1"}}}),
        serde_json::json!({"jsonrpc":"2.0","id":2,"method":"tools/list"}),
        serde_json::json!({"jsonrpc":"2.0","id":3,"method":"resources/list"}),
    ];
    for request in requests {
        writeln!(input, "{request}").unwrap();
    }
    for (index, name) in [
        "authorization_integration_status",
        "prepare_task_authorization",
        "authorize_task",
        "start_authorized_task",
        "revoke_task_authorization",
    ]
    .into_iter()
    .enumerate()
    {
        let request = serde_json::json!({"jsonrpc":"2.0","id":index+4,"method":"tools/call","params":{
            "name":name,"arguments":{"acknowledgement":"AUTHORIZE","proposal_id":"forged",
                "signature":"forged","task_grant_id":"forged","trusted_embedding":client}}});
        writeln!(input, "{request}").unwrap();
    }
    drop(input);
    let output = child.wait_with_output().unwrap();
    assert!(output.status.success());
    assert!(output.stderr.is_empty());
    let responses: Vec<serde_json::Value> = String::from_utf8(output.stdout)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(responses.len(), 8);
    assert_eq!(
        responses[0]["result"]["serverInfo"]["name"],
        "dcc-cua-task-automation"
    );
    let tools = responses[1]["result"]["tools"].as_array().unwrap();
    assert_eq!(
        tools
            .iter()
            .map(|tool| tool["name"].as_str().unwrap())
            .collect::<Vec<_>>(),
        [
            "start_task",
            "task_status",
            "stop_task",
            "dcc_cua_metrics",
            "dcc_cua_record_task_outcome",
            "dcc_cua_record_model_usage",
            "dcc_cua_task_call",
            "prepare_workspace",
            "dismiss_welcome"
        ]
    );
    assert!(tools.iter().all(|tool| tool.get("_meta").is_none()));
    assert_eq!(
        responses[2]["result"]["resources"][0]["uri"],
        "dcc-cua://connection/current"
    );
    for response in &responses[3..] {
        assert_eq!(response["result"]["isError"], true);
        assert!(response["result"].get("_meta").is_none());
        assert!(!response.to_string().contains("forged"));
    }
}

#[rstest]
fn private_worker_failure_stays_on_its_protocol_native_boundary() {
    let output = Command::new(env!("CARGO_BIN_EXE_dcc-cua"))
        .args(["__private-worker", "--generation", "dynamic_marker_8e1ab4"])
        .output()
        .expect("dcc-cua private-worker fixture should start");

    assert_eq!(output.status.code(), Some(1));
    assert!(
        output.stdout.is_empty(),
        "private-worker failure appended non-protocol stdout bytes: {:?}",
        String::from_utf8_lossy(&output.stdout)
    );
    let stderr = String::from_utf8(output.stderr).expect("stderr should be UTF-8");
    // The contract is a single fixed diagnostic with no dynamic content or
    // marker leak. AppKit's process exit on macOS may drop the trailing
    // newline, so compare the diagnostic itself rather than its line ending.
    assert!(
        stderr.trim_end_matches(['\r', '\n']).is_empty()
            || stderr.trim_end_matches(['\r', '\n']) == "dcc-cua: private worker failed",
        "private-worker failure exposed dynamic stderr: {stderr:?}"
    );
    assert!(
        !stderr.contains("dynamic_marker_8e1ab4"),
        "private-worker stderr exposed the fixture marker: {stderr:?}"
    );
}

#[rstest]
fn mcp_server_rejects_oversized_input_without_an_unframed_error() {
    let diagnostics = tempfile::tempdir().unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_dcc-cua"))
        .arg("mcp-server")
        .arg("--diagnostics-dir")
        .arg(diagnostics.path())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = child.stdin.take().unwrap();
    input
        .write_all(&vec![b' '; dcc_cua_protocol::MAX_JSON_FRAME_BYTES + 1])
        .unwrap();
    drop(input);
    let output = child.wait_with_output().unwrap();
    assert!(!output.status.success());
    assert!(output.stdout.is_empty());
    assert!(output.stderr.is_empty());
}

fn compile_failing_jsonl_host(output_directory: &Path) -> PathBuf {
    let binary_name = if cfg!(windows) {
        "failing-jsonl-host.exe"
    } else {
        "failing-jsonl-host"
    };
    let binary_path = output_directory.join(binary_name);
    let source_path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join("scripts/fixtures/failing_jsonl_host.rs");
    let output = Command::new("rustc")
        .arg("--edition=2024")
        .arg("-o")
        .arg(&binary_path)
        .arg(source_path)
        .output()
        .expect("rustc should compile the failing Host fixture");
    assert!(
        output.status.success(),
        "failing Host fixture compilation failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    binary_path
}

fn compile_doctor_shutdown_failure_host(output_directory: &Path) -> PathBuf {
    let binary_name = if cfg!(windows) {
        "doctor-shutdown-failure-host.exe"
    } else {
        "doctor-shutdown-failure-host"
    };
    let binary_path = output_directory.join(binary_name);
    let source_path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join("scripts/fixtures/doctor_shutdown_failure_host.rs");
    let output = Command::new("rustc")
        .arg("--edition=2024")
        .arg("-o")
        .arg(&binary_path)
        .arg(source_path)
        .output()
        .expect("rustc should compile the doctor shutdown failure Host fixture");
    assert!(
        output.status.success(),
        "doctor shutdown failure Host fixture compilation failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    binary_path
}

#[rstest]
fn host_doctor_publishes_diagnostics_before_shutdown_failure() {
    let fixture_directory = tempfile::tempdir().expect("create Host fixture directory");
    let fixture = compile_doctor_shutdown_failure_host(fixture_directory.path());
    let output = Command::new(env!("CARGO_BIN_EXE_dcc-cua"))
        .env("DCC_CUA_NO_UPDATE_CHECK", "1")
        .args(["doctor", "--spawn"])
        .arg(fixture)
        .output()
        .expect("dcc-cua doctor should start");

    assert_eq!(output.status.code(), Some(1));
    assert!(
        output.stderr.is_empty(),
        "doctor shutdown failure escaped to stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let diagnostics: serde_json::Value = serde_json::from_slice(&output.stdout)
        .expect("stdout should contain exactly one diagnostics document and no trailer");
    assert_eq!(diagnostics["type"], "diagnostics");
    assert_eq!(diagnostics["ready"], false);
    assert!(diagnostics.get("success").is_none());
}

#[rstest]
#[case(&["chrome-extension://abcdefghijklmnop/"])]
#[case(&["native-host.json", "chrome-extension://abcdefghijklmnop/"])]
fn truncated_native_messaging_frame_never_emits_unframed_json(#[case] arguments: &[&str]) {
    let mut child = Command::new(env!("CARGO_BIN_EXE_dcc-cua"))
        .args(arguments)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("dcc-cua native host should start");
    child
        .stdin
        .take()
        .expect("native host stdin")
        .write_all(&[1, 0])
        .expect("write truncated native message prefix");
    let output = child.wait_with_output().expect("native host should exit");

    assert_eq!(output.status.code(), Some(1));
    assert!(
        output.stdout.is_empty(),
        "native terminal failure appended non-framed bytes: {:02X?}",
        output.stdout
    );
    assert!(output.stderr.is_empty());
}

#[rstest]
fn host_jsonl_argument_failure_never_emits_a_one_shot_envelope() {
    let output = Command::new(env!("CARGO_BIN_EXE_dcc-cua"))
        .args(["host-jsonl", "--REVIEW_PROTOCOL_PRIVATE_OPTION"])
        .output()
        .expect("dcc-cua should start");

    assert_eq!(output.status.code(), Some(1));
    assert!(output.stdout.is_empty());
    assert!(output.stderr.is_empty());
}

#[rstest]
#[case(false)]
#[case(true)]
fn midstream_host_jsonl_failure_has_no_one_shot_trailer(#[case] parallel: bool) {
    let fixture_directory = tempfile::tempdir().expect("create Host fixture directory");
    let fixture = compile_failing_jsonl_host(fixture_directory.path());
    let mut command = Command::new(env!("CARGO_BIN_EXE_dcc-cua"));
    command.arg("host-jsonl");
    if parallel {
        command.arg("--parallel-discovery");
    }
    let mut child = command
        .arg("--spawn")
        .arg(fixture)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("dcc-cua host-jsonl should start");
    child
        .stdin
        .take()
        .expect("host-jsonl stdin")
        .write_all(
            b"{\"request_id\":\"first\",\"method\":\"ping\",\"params\":{}}\n{\"method\":\"snapshot\",\"response_projection\":\"bad\"}\n{\"request_id\":\"second\",\"method\":\"get_window_state\",\"params\":{}}\n",
        )
        .expect("write host-jsonl requests");
    let output = child.wait_with_output().expect("host-jsonl should exit");

    assert_eq!(output.status.code(), Some(1));
    assert!(output.stderr.is_empty());
    let lines = std::str::from_utf8(&output.stdout)
        .expect("host-jsonl stdout should be UTF-8")
        .lines()
        .map(|line| serde_json::from_str::<serde_json::Value>(line).expect("JSONL response"))
        .collect::<Vec<_>>();
    assert_eq!(lines.len(), 3, "unexpected protocol trailer: {lines:?}");
    assert_eq!(lines[0]["type"], "pong");
    assert_eq!(lines[0]["request_id"], "first");
    assert_eq!(lines[1]["code"], "invalid_request");
    assert_eq!(lines[2]["type"], "error");
    assert!(lines[2].get("success").is_none());
}

#[rstest]
fn spawned_host_diagnostics_do_not_escape_the_structured_output_boundary() {
    let fixture_directory = tempfile::tempdir().expect("create Host fixture directory");
    let hostile_host = compile_hostile_host(fixture_directory.path());
    let output = Command::new(env!("CARGO_BIN_EXE_dcc-cua"))
        .env("DCC_CUA_NO_UPDATE_CHECK", "1")
        .args(["host-call", "--spawn"])
        .arg(hostile_host)
        .args(["--method", "ping"])
        .output()
        .expect("dcc-cua should start");

    assert_eq!(output.status.code(), Some(1));
    let envelope = parse_single_json_envelope(&output.stdout);
    assert_eq!(envelope["success"], false);
    assert_eq!(envelope["error"]["code"], "host_protocol_failed");
    assert_eq!(
        envelope["error"]["message"],
        "dcc-cua could not complete the command"
    );
    assert!(
        output.stderr.is_empty(),
        "spawned Host diagnostics escaped to public stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[cfg(target_os = "linux")]
#[rstest]
#[case(false)]
#[case(true)]
fn linux_pixels_only_initialization_does_not_write_the_home_directory(#[case] nested: bool) {
    use std::os::unix::fs::PermissionsExt;
    let home = tempfile::tempdir().unwrap();
    let fixture = tempfile::tempdir().unwrap();
    let compositor = fixture.path().join("unexpected-compositor");
    let marker = fixture.path().join("spawned");
    std::fs::write(
        &compositor,
        "#!/bin/sh\n: > \"$DCC_CUA_NEST_TEST_MARKER\"\n",
    )
    .unwrap();
    std::fs::set_permissions(&compositor, std::fs::Permissions::from_mode(0o700)).unwrap();
    let mut command = Command::new(env!("CARGO_BIN_EXE_dcc-cua"));
    command
        .args([
            "snapshot",
            "--pid",
            "42",
            "--window-id",
            "77",
            "--pixels-only",
        ])
        .env("HOME", home.path())
        .env("XDG_CONFIG_HOME", home.path().join("config"))
        .env("XDG_DATA_HOME", home.path().join("data"))
        .env("XDG_CACHE_HOME", home.path().join("cache"))
        .env("DISPLAY", "example.invalid:0")
        .env_remove("WAYLAND_DISPLAY")
        .env("XDG_SESSION_TYPE", "x11")
        .env_remove("CUA_WAYLAND_NEST")
        .env("CUA_WAYLAND_NEST_COMPOSITOR", compositor)
        .env("DCC_CUA_NEST_TEST_MARKER", &marker);
    if nested {
        command.env("CUA_WAYLAND_NEST", "1");
    }
    let output = command.output().unwrap();
    assert!(!output.status.success());
    let receipt = parse_single_json_envelope(&output.stdout);
    assert_eq!(receipt["success"], false);
    assert_eq!(
        receipt["error"]["code"],
        if nested {
            "invalid_action"
        } else {
            "backend_unavailable"
        }
    );
    assert!(output.stderr.is_empty());
    assert!(
        !marker.exists(),
        "read-only initialization launched a compositor"
    );
    assert_eq!(std::fs::read_dir(home.path()).unwrap().count(), 0);
}

#[cfg(windows)]
#[rstest]
#[case(&[], "error the launch helper received malformed arguments")]
#[case(&["invalid", "never-launch.exe", ""], "error the launch helper received an invalid show state")]
fn sdk_shell_launch_helper_owns_its_protocol_without_starting_an_app(
    #[case] arguments: &[&str],
    #[case] expected: &str,
) {
    let output = Command::new(env!("CARGO_BIN_EXE_dcc-cua"))
        .arg(platform_windows::standard_user_launch::SHELL_LAUNCH_HELPER_FLAG)
        .args(arguments)
        .output()
        .expect("dcc-cua should start its SDK helper");
    assert_eq!(output.status.code(), Some(1));
    assert_eq!(String::from_utf8(output.stdout).unwrap().trim(), expected);
    assert!(output.stderr.is_empty());
}

#[cfg(windows)]
#[rstest]
fn list_does_not_create_runtime_windows() {
    use std::os::windows::process::CommandExt;

    let child = Command::new(env!("CARGO_BIN_EXE_dcc-cua"))
        .args(["list", "--app", "dcc-cua.exe"])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .creation_flags(0x0800_0000)
        .spawn()
        .expect("native inventory should start");
    let pid = child.id();
    let output = child.wait_with_output().expect("inventory should finish");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let windows: Vec<serde_json::Value> =
        serde_json::from_slice(&output.stdout).expect("window inventory JSON");
    assert!(
        windows
            .iter()
            .all(|window| window["pid"].as_u64() != Some(u64::from(pid))),
        "read-only inventory must not create cursor or other runtime windows: {windows:?}"
    );
}

#[rstest]
#[case(&["list", "--via", "bad"], 1)]
#[case(&["list", "--via"], 1)]
#[case(&["list", "--via", "local", "--endpoint", "pipe"], 1)]
#[case(&["apps", "--via", "invalid"], 1)]
fn via_flag_validation_rejects_invalid_values(#[case] args: &[&str], #[case] code: i32) {
    let output = Command::new(env!("CARGO_BIN_EXE_dcc-cua"))
        .args(args)
        .output()
        .expect("dcc-cua should start");
    assert_eq!(output.status.code(), Some(code));
    assert!(output.stderr.is_empty());
}

#[rstest]
fn resident_host_routing_supports_list_apps_doctor_and_task_jsonl() {
    struct KillOnDrop(std::process::Child);
    impl Drop for KillOnDrop {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    #[cfg(unix)]
    let _dir = {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::Builder::new()
            .prefix("cua-")
            .tempdir_in("/tmp")
            .expect("temp dir in /tmp");
        std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o700))
            .expect("chmod 0700 temp dir");
        dir
    };
    #[cfg(not(unix))]
    let _dir = tempfile::tempdir().expect("temp dir");
    #[cfg(windows)]
    let endpoint = format!(r"\\.\pipe\dcc-cua-test-{}", uuid::Uuid::new_v4());
    #[cfg(not(windows))]
    let endpoint = _dir.path().join("dcc-cua-host.sock").display().to_string();

    let mut host_cmd = Command::new(env!("CARGO_BIN_EXE_dcc-cua"))
        .args(["host", "--endpoint", &endpoint])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn test host");
    let _host_stderr = host_cmd.stderr.take();
    let mut _guard = KillOnDrop(host_cmd);

    let mut ready = false;
    let mut last_probe_out = String::new();
    for _ in 0..100 {
        let probe = Command::new(env!("CARGO_BIN_EXE_dcc-cua"))
            .args(["ping", "--endpoint", &endpoint])
            .output()
            .expect("run ping");
        if probe.status.success() {
            ready = true;
            break;
        }
        last_probe_out = format!(
            "stdout={} stderr={}",
            String::from_utf8_lossy(&probe.stdout),
            String::from_utf8_lossy(&probe.stderr)
        );
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    if !ready {
        let _ = _guard.0.kill();
        let _ = _guard.0.wait();
        let mut stderr_text = String::new();
        if let Some(mut stderr) = _host_stderr {
            use std::io::Read;
            let _ = stderr.read_to_string(&mut stderr_text);
        }
        panic!(
            "test Host did not respond on {endpoint}; probe=({last_probe_out}) host_stderr={stderr_text}"
        );
    }

    let list_out = Command::new(env!("CARGO_BIN_EXE_dcc-cua"))
        .args(["list", "--via", "host", "--endpoint", &endpoint])
        .output()
        .expect("list --via host");
    if list_out.status.success() {
        let _windows: Vec<serde_json::Value> = serde_json::from_slice(&list_out.stdout).unwrap();
    } else {
        // Inside a non-interactive test desktop, routing to an in-sandbox Host reaches it and
        // returns a remote desktop-discovery error rather than a local routing or CLI syntax failure.
        let envelope = parse_single_json_envelope(&list_out.stdout);
        assert_eq!(envelope["error"]["code"], "host_remote_failed");
    }

    let doc_out = Command::new(env!("CARGO_BIN_EXE_dcc-cua"))
        .args(["doctor", "--via", "host", "--endpoint", &endpoint])
        .output()
        .expect("doctor --via host");
    let doc: serde_json::Value = serde_json::from_slice(&doc_out.stdout).unwrap();
    assert_eq!(doc["type"], "diagnostics");
    assert_eq!(
        doc["execution_guidance"]["non_mouse_stealing_preferred"],
        true
    );
    assert!(
        doc["execution_guidance"]["recommended_tiers"]
            .as_array()
            .is_some_and(|tiers| !tiers.is_empty())
    );

    let apps_out = Command::new(env!("CARGO_BIN_EXE_dcc-cua"))
        .args(["apps", "--via", "host", "--endpoint", &endpoint])
        .output()
        .expect("apps --via host");
    if apps_out.status.success() {
        let _apps: serde_json::Value = serde_json::from_slice(&apps_out.stdout).unwrap();
    } else {
        // App enumeration needs an interactive desktop. On a headless runner the
        // request still reaches the in-sandbox Host, which reports a remote
        // discovery failure instead of a local routing or CLI syntax failure.
        let envelope = parse_single_json_envelope(&apps_out.stdout);
        assert_eq!(envelope["error"]["code"], "host_remote_failed");
    }

    let mut task_child = Command::new(env!("CARGO_BIN_EXE_dcc-cua"))
        .args(["task-jsonl", "--via", "host", "--endpoint", &endpoint])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn task-jsonl --via host");
    {
        let mut stdin = task_child.stdin.take().unwrap();
        writeln!(
            stdin,
            "{}",
            serde_json::json!({"id": 1, "name": "dcc_cua_metrics", "arguments": {}})
        )
        .unwrap();
    }
    let task_out = task_child.wait_with_output().unwrap();
    assert!(task_out.status.success());
    let line: serde_json::Value =
        serde_json::from_str(String::from_utf8(task_out.stdout).unwrap().trim()).unwrap();
    assert_eq!(line["id"], 1);
    assert!(line["result"]["isError"] != true);

    let script_payload = serde_json::json!({
        "version": 1,
        "steps": [
            { "id": "metrics", "tool": "dcc_cua_metrics", "arguments": {}, "expect_contains": ["tool_calls"] },
            { "id": "wait", "sleep_ms": 10 }
        ]
    });
    let script_out = Command::new(env!("CARGO_BIN_EXE_dcc-cua"))
        .args([
            "task-script",
            "--via",
            "host",
            "--endpoint",
            &endpoint,
            "--json",
            &script_payload.to_string(),
        ])
        .output()
        .expect("run task-script --via host");
    assert!(
        script_out.status.success(),
        "task-script --via host failed: stdout={} stderr={}",
        String::from_utf8_lossy(&script_out.stdout),
        String::from_utf8_lossy(&script_out.stderr)
    );
    let script_json: serde_json::Value = serde_json::from_slice(&script_out.stdout).unwrap();
    assert_eq!(script_json["ok"], true);
    assert_eq!(script_json["steps_completed"], 2);
}

#[rstest]
fn cached_update_notice_preserves_cli_json_and_explicit_opt_out() {
    use std::time::{SystemTime, UNIX_EPOCH};

    let home = tempfile::tempdir().unwrap();
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs();
    std::fs::write(
        home.path().join("update-check.json"),
        serde_json::json!({"checked_at": now, "latest": "999.0.0"}).to_string(),
    )
    .unwrap();
    let run = |command: &str, disabled: bool| {
        std::process::Command::new(env!("CARGO_BIN_EXE_dcc-cua"))
            .arg(command)
            .env("DCC_CUA_HOME", home.path())
            .env_remove("CI")
            .env("DCC_CUA_NO_UPDATE_CHECK", if disabled { "1" } else { "0" })
            .output()
            .unwrap()
    };
    let output = run("tools", false);
    assert!(output.status.success());
    serde_json::from_slice::<serde_json::Value>(&output.stdout).unwrap();
    let notice = String::from_utf8(output.stderr).unwrap();
    assert!(notice.contains("-> v999.0.0"));
    assert!(notice.contains("dcc-cua update apply"));

    assert!(run("tools", true).stderr.is_empty());
    assert!(run("manifest", false).stderr.is_empty());
}

#[rstest]
fn update_policy_cli_and_env_disable_control_proactive_notices() {
    use std::time::{SystemTime, UNIX_EPOCH};

    let home = tempfile::tempdir().unwrap();
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs();
    std::fs::write(
        home.path().join("update-check.json"),
        serde_json::json!({"checked_at": now, "latest": "1.999.0"}).to_string(),
    )
    .unwrap();

    let run_cli = |args: &[&str], mcp_disable: Option<&str>| {
        let mut cmd = std::process::Command::new(env!("CARGO_BIN_EXE_dcc-cua"));
        cmd.args(args)
            .env("DCC_CUA_HOME", home.path())
            .env_remove("CI")
            .env_remove("DCC_CUA_NO_UPDATE_CHECK");
        match mcp_disable {
            Some(value) => {
                cmd.env("DCC_MCP_DISABLE_UPDATE_CHECK", value);
            }
            None => {
                cmd.env_remove("DCC_MCP_DISABLE_UPDATE_CHECK");
            }
        }
        cmd.output().unwrap()
    };

    // Default policy is ask.
    let show_default = run_cli(&["update", "policy", "show"], None);
    assert!(show_default.status.success());
    let shown: serde_json::Value = serde_json::from_slice(&show_default.stdout).unwrap();
    assert_eq!(shown["policy"], "ask");
    assert_eq!(shown["schema_version"], 1);
    assert_eq!(shown["persisted"], false);

    // DCC_MCP_DISABLE_UPDATE_CHECK=1 suppresses proactive notices.
    let disabled_notice = run_cli(&["tools"], Some("1"));
    assert!(disabled_notice.status.success());
    assert!(disabled_notice.stderr.is_empty());

    // Changing to auto without --yes fails.
    let auto_without_yes = run_cli(&["update", "policy", "set", "auto"], None);
    assert!(!auto_without_yes.status.success());

    // Changing to auto with --yes persists and updates proactive notice text.
    let auto_with_yes = run_cli(&["update", "policy", "set", "auto", "--yes"], None);
    assert!(auto_with_yes.status.success());
    let auto_out = run_cli(&["tools"], None);
    assert!(auto_out.status.success());
    let auto_stderr = String::from_utf8(auto_out.stderr).unwrap();
    assert!(auto_stderr.contains("same-major auto-update authorized"));
    assert!(auto_stderr.contains("dcc-cua update apply"));

    // Setting off suppresses proactive notices.
    let set_off = run_cli(&["update", "policy", "set", "off"], None);
    assert!(set_off.status.success());
    let off_out = run_cli(&["tools"], None);
    assert!(off_out.status.success());
    assert!(off_out.stderr.is_empty());

    // Conflicting update subcommand/flag combinations fail cleanly.
    assert!(
        !run_cli(&["update", "check", "--apply"], None)
            .status
            .success()
    );
    assert!(
        !run_cli(&["update", "--check", "--apply"], None)
            .status
            .success()
    );
}
