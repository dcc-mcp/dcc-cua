use std::path::PathBuf;

use rstest::rstest;
use serde_json::json;
use tokio::io::BufReader;

use crate::auth::{
    AuthError, PIPE_PREFIX, WorkerLaunchArgs, client_identity_is_authorized,
    current_user_pipe_sddl, default_pipe_name, parse_worker_args, validate_pipe_name,
    validate_windows_sid,
};
use crate::client::{UiaWorkerChannel, UiaWorkerLaunchSpec, discover_sibling_worker};
use crate::integrity::{
    IntegrityLevel, IntegrityProbe, UipiRoutingDecision, evaluate_uipi_routing,
    query_current_process_integrity, query_process_integrity,
};
use crate::launcher::{
    format_windows_command_line, is_path_under_any_root, probe_worker_readiness,
};
use crate::protocol::{
    ProtocolError, WORKER_PROTOCOL_VERSION, WorkerErrorCode, WorkerRequest, WorkerResponse,
    read_bounded_line, write_json_line,
};
use crate::supervisor::UiaWorkerSupervisor;

#[rstest]
fn parse_worker_args_accepts_separate_flags() {
    let parsed = parse_worker_args(
        [
            "--authorized-parent-pid",
            "4242",
            "--pipe",
            r"\\.\pipe\dcc-cua-uia-4242-abc_1",
        ],
        9999,
    )
    .expect("valid args");
    assert_eq!(
        parsed,
        WorkerLaunchArgs {
            authorized_parent_pid: 4242,
            pipe_name: r"\\.\pipe\dcc-cua-uia-4242-abc_1".to_owned(),
        }
    );
}

#[rstest]
fn parse_worker_args_accepts_equals_syntax_and_default_pipe() {
    let parsed = parse_worker_args(["--authorized-parent-pid=77"], 9999).expect("valid args");
    assert_eq!(parsed.authorized_parent_pid, 77);
    assert_eq!(parsed.pipe_name, format!("{PIPE_PREFIX}77-default"));
}

#[rstest]
fn parse_worker_args_fails_closed_on_missing_or_invalid_parent_pid() {
    assert_eq!(
        parse_worker_args(Vec::<&str>::new(), 100),
        Err(AuthError::MissingParentPid)
    );
    assert_eq!(
        parse_worker_args(["--authorized-parent-pid", "0"], 100),
        Err(AuthError::InvalidParentPid("0".to_owned()))
    );
    assert_eq!(
        parse_worker_args(["--authorized-parent-pid", "100"], 100),
        Err(AuthError::SelfParentPid(100))
    );
    assert_eq!(
        parse_worker_args(["--unknown-flag"], 100),
        Err(AuthError::UnexpectedArg("--unknown-flag".to_owned()))
    );
}

#[rstest]
#[case(r"\\.\pipe\other-name")]
#[case(r"\\.\pipe\dcc-cua-uia-")]
#[case(r"\\.\pipe\dcc-cua-uia-123\..\escape")]
#[case(r"\\.\pipe\dcc-cua-uia-123 space")]
fn validate_pipe_name_rejects_unsafe_paths(#[case] pipe: &str) {
    assert!(matches!(
        validate_pipe_name(pipe),
        Err(AuthError::InvalidPipeName(_))
    ));
}

#[rstest]
#[case("S-1-5-21-3623811015-3361044348-30300820-1013", true)]
#[case("S-1-5-18", true)]
#[case("S-1-5-21-123)(A;;GA;;;WD", false)]
#[case("S-2-5-18", false)]
#[case("not-a-sid", false)]
#[case("", false)]
fn sid_validation_blocks_sddl_injection(#[case] sid: &str, #[case] expected_ok: bool) {
    assert_eq!(validate_windows_sid(sid).is_ok(), expected_ok);
    let sddl = current_user_pipe_sddl(sid);
    assert_eq!(sddl.is_ok(), expected_ok);
    if let Ok(text) = sddl {
        assert_eq!(text, format!("D:P(A;;GA;;;{sid})S:(ML;;NW;;;ME)"));
    }
}

#[rstest]
#[case(Some((4242, "S-1-5-21-1-2-3-1001")), 4242, "S-1-5-21-1-2-3-1001", true)]
#[case(Some((4243, "S-1-5-21-1-2-3-1001")), 4242, "S-1-5-21-1-2-3-1001", false)]
#[case(Some((4242, "S-1-5-21-1-2-3-1002")), 4242, "S-1-5-21-1-2-3-1001", false)]
#[case(None, 4242, "S-1-5-21-1-2-3-1001", false)]
#[case(Some((0, "S-1-5-21-1-2-3-1001")), 0, "S-1-5-21-1-2-3-1001", false)]
#[case(Some((4242, "invalid")), 4242, "invalid", false)]
fn client_identity_authorization_fails_closed(
    #[case] peer: Option<(u32, &str)>,
    #[case] parent_pid: u32,
    #[case] owner_sid: &str,
    #[case] expected: bool,
) {
    assert_eq!(
        client_identity_is_authorized(peer, parent_pid, owner_sid),
        expected
    );
}

#[rstest]
fn launch_spec_and_sibling_discovery_contract() {
    let spec = UiaWorkerLaunchSpec::for_parent(PathBuf::from("C:/bin/dcc-cua-uia.exe"), 555, "n1")
        .expect("valid launch spec");
    assert_eq!(
        spec.pipe_name,
        default_pipe_name(555, "n1").expect("valid pipe name")
    );
    assert_eq!(
        spec.cli_args(),
        vec![
            "--authorized-parent-pid",
            "555",
            "--pipe",
            r"\\.\pipe\dcc-cua-uia-555-n1",
        ]
    );
    let missing = PathBuf::from("C:/nonexistent-dir-for-dcc-cua-uia/dcc-cua.exe");
    assert!(discover_sibling_worker(&missing).is_none());
}

#[rstest]
#[tokio::test]
async fn duplex_channel_round_trips_ping_invoke_and_shutdown() {
    let (client_stream, server_stream) = tokio::io::duplex(4096);

    let server_task = tokio::spawn(async move {
        let mut reader = BufReader::new(server_stream);
        while let Some(line) = read_bounded_line(&mut reader, 4096).await.expect("read") {
            let req: WorkerRequest = serde_json::from_str(&line).expect("parse request");
            let resp = match req {
                WorkerRequest::Ping => WorkerResponse::ok(json!({ "alive": true })),
                WorkerRequest::ListTools => WorkerResponse::ok(json!({ "tools": ["click"] })),
                WorkerRequest::InvokeTool { name, arguments } => {
                    WorkerResponse::ok(json!({ "tool": name, "args": arguments }))
                }
                WorkerRequest::Shutdown => WorkerResponse::ok(json!({ "shutdown": true })),
            };
            let is_shutdown = resp
                .result
                .as_ref()
                .and_then(|value| value.get("shutdown"))
                .and_then(serde_json::Value::as_bool)
                .unwrap_or(false);
            write_json_line(reader.get_mut(), &resp, 4096)
                .await
                .expect("write");
            if is_shutdown {
                break;
            }
        }
    });

    let mut channel = UiaWorkerChannel::with_max_line_bytes(client_stream, 4096);

    let ping = channel.ping().await.expect("ping response");
    assert!(ping.ok);
    assert_eq!(ping.protocol_version, WORKER_PROTOCOL_VERSION);
    assert_eq!(ping.result, Some(json!({ "alive": true })));

    let tools = channel.list_tools().await.expect("list_tools response");
    assert!(tools.ok);
    assert_eq!(tools.result, Some(json!({ "tools": ["click"] })));

    let invoked = channel
        .invoke_tool("click", json!({ "x": 10, "y": 20 }))
        .await
        .expect("invoke response");
    assert!(invoked.ok);
    assert_eq!(
        invoked.result,
        Some(json!({ "tool": "click", "args": { "x": 10, "y": 20 } }))
    );

    let shutdown = channel.shutdown().await.expect("shutdown response");
    assert!(shutdown.ok);
    assert_eq!(shutdown.result, Some(json!({ "shutdown": true })));

    server_task.await.expect("server task completed");
}

#[rstest]
#[tokio::test]
async fn bounded_line_reader_rejects_oversized_frame() {
    let payload = format!("{{\"method\":\"ping\",\"pad\":\"{}\"}}\n", "a".repeat(256));
    let mut reader = BufReader::new(payload.as_bytes());
    let err = read_bounded_line(&mut reader, 64)
        .await
        .expect_err("oversized line must fail");
    assert!(matches!(err, ProtocolError::FrameTooLarge { limit: 64 }));
}

#[rstest]
fn error_response_serializes_structured_code() {
    let resp = WorkerResponse::err(WorkerErrorCode::Unauthorized, "peer pid mismatch");
    assert!(!resp.ok);
    let encoded = serde_json::to_value(&resp).expect("serialize");
    assert_eq!(encoded["error_code"], "unauthorized");
    assert_eq!(encoded["error"], "peer pid mismatch");
    assert!(encoded.get("result").is_none());
}

#[rstest]
#[tokio::test]
async fn channel_poisons_after_failed_exchange() {
    let (client_stream, server_stream) = tokio::io::duplex(256);
    drop(server_stream);

    let mut channel = UiaWorkerChannel::with_max_line_bytes(client_stream, 256);
    assert!(!channel.is_poisoned());
    let first_err = channel.ping().await.expect_err("closed peer must fail");
    assert!(matches!(
        first_err,
        ProtocolError::UnexpectedEof | ProtocolError::Io(_)
    ));
    assert!(channel.is_poisoned());

    let second_err = channel
        .ping()
        .await
        .expect_err("poisoned channel must reject further requests");
    assert!(matches!(second_err, ProtocolError::ChannelPoisoned));
}

#[rstest]
fn release_manifest_declares_uiaccess_and_per_monitor_dpi() {
    let manifest = include_str!("../windows.manifest");
    assert!(manifest.contains(r#"level="asInvoker" uiAccess="true""#));
    assert!(manifest.contains("permonitorv2"));
    let debug_manifest = include_str!("../windows.debug.manifest");
    assert!(debug_manifest.contains(r#"level="asInvoker" uiAccess="false""#));
}

#[rstest]
#[case(&["--authorized-parent-pid", "4242"], "--authorized-parent-pid 4242")]
#[case(&["--pipe", r"\\.\pipe\dcc-cua-uia-4242-n1"], r"--pipe \\.\pipe\dcc-cua-uia-4242-n1")]
#[case(&["arg with spaces", r#"has "quote""#], r#""arg with spaces" "has \"quote\"""#)]
#[case(&[r"C:\Program Files\dcc-cua\"], r#""C:\Program Files\dcc-cua\\""#)]
#[case(&[""], r#""""#)]
fn windows_command_line_quoting_matches_argv_rules(#[case] input: &[&str], #[case] expected: &str) {
    let args: Vec<String> = input.iter().map(|s| (*s).to_owned()).collect();
    assert_eq!(format_windows_command_line(&args), expected);
}

#[rstest]
#[case(r"C:\Program Files\dcc-cua\dcc-cua-uia.exe", true)]
#[case(r"c:\program files (x86)\dcc-cua\dcc-cua-uia.exe", true)]
#[case(r"\\?\C:\Windows\System32\dcc-cua-uia.exe", true)]
#[case(r"C:\Program Files Evil\dcc-cua-uia.exe", false)]
#[case(r"C:\Program Files\..\Users\alice\dcc-cua-uia.exe", false)]
#[case(r"C:\Users\alice\Downloads\dcc-cua-uia.exe", false)]
fn trusted_install_root_check_enforces_path_boundary(
    #[case] candidate: &str,
    #[case] expected: bool,
) {
    let roots = vec![
        r"C:\Program Files".to_owned(),
        r"C:\Program Files (x86)".to_owned(),
        r"C:\Windows\System32".to_owned(),
    ];
    assert_eq!(
        is_path_under_any_root(std::path::Path::new(candidate), &roots),
        expected
    );
}

#[rstest]
fn probe_worker_readiness_reports_missing_sibling_without_launching() {
    let missing = PathBuf::from("C:/nonexistent-dir-for-dcc-cua-uia/dcc-cua.exe");
    let readiness = probe_worker_readiness(&missing);
    assert!(!readiness.sibling_installed);
    assert!(!readiness.secure_install_location);
    assert!(!readiness.ready_for_uiaccess);
    assert!(readiness.authenticode_required_by_os);
    assert_eq!(readiness.executable_path, None);
}

#[rstest]
#[case(0x0000, Some(IntegrityLevel::Untrusted))]
#[case(0x1000, Some(IntegrityLevel::Low))]
#[case(0x2000, Some(IntegrityLevel::Medium))]
#[case(0x2100, Some(IntegrityLevel::MediumPlus))]
#[case(0x3000, Some(IntegrityLevel::High))]
#[case(0x4000, Some(IntegrityLevel::System))]
#[case(0x9000, None)]
fn windows_rid_maps_to_expected_integrity_level(
    #[case] rid: u32,
    #[case] expected: Option<IntegrityLevel>,
) {
    assert_eq!(IntegrityLevel::from_windows_rid(rid), expected);
}

#[rstest]
fn uipi_routing_policy_enforces_elevation_and_fail_closed_refusal() {
    assert_eq!(
        evaluate_uipi_routing(
            IntegrityLevel::Medium,
            IntegrityProbe::Known(IntegrityLevel::Medium),
            false,
        ),
        UipiRoutingDecision::Direct
    );
    assert_eq!(
        evaluate_uipi_routing(
            IntegrityLevel::Medium,
            IntegrityProbe::Known(IntegrityLevel::High),
            true,
        ),
        UipiRoutingDecision::RouteViaUiaWorker
    );
    assert!(matches!(
        evaluate_uipi_routing(
            IntegrityLevel::Medium,
            IntegrityProbe::Known(IntegrityLevel::High),
            false,
        ),
        UipiRoutingDecision::RefuseRequiresUiaWorker { .. }
    ));
    assert_eq!(
        evaluate_uipi_routing(IntegrityLevel::Medium, IntegrityProbe::AccessDenied, true),
        UipiRoutingDecision::RouteViaUiaWorker
    );
    assert!(matches!(
        evaluate_uipi_routing(IntegrityLevel::Medium, IntegrityProbe::AccessDenied, false),
        UipiRoutingDecision::RefuseRequiresUiaWorker { .. }
    ));
    assert!(matches!(
        evaluate_uipi_routing(IntegrityLevel::Medium, IntegrityProbe::NotFound, true),
        UipiRoutingDecision::RefuseTargetUnavailable { .. }
    ));
}

#[rstest]
fn current_process_integrity_and_supervisor_nonces_work() {
    let current = query_current_process_integrity();
    #[cfg(windows)]
    assert!(matches!(current, IntegrityProbe::Known(_)));
    #[cfg(not(windows))]
    assert_eq!(current, IntegrityProbe::Unavailable);

    assert_eq!(
        query_process_integrity(0),
        if cfg!(windows) {
            IntegrityProbe::NotFound
        } else {
            IntegrityProbe::Unavailable
        }
    );

    let supervisor = UiaWorkerSupervisor::new(PathBuf::from("C:/bin/dcc-cua-uia.exe"), 777);
    let first = supervisor.next_launch_spec().expect("first spec");
    let second = supervisor.next_launch_spec().expect("second spec");
    assert_ne!(first.pipe_name, second.pipe_name);
    assert_eq!(first.authorized_parent_pid, 777);
    assert_eq!(second.authorized_parent_pid, 777);
}
