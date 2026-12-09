use std::fs;

use rstest::rstest;
use serde_json::json;
use tempfile::TempDir;

use super::*;

fn build() -> RuntimeBuildIdentity {
    RuntimeBuildIdentity {
        runtime_version: "test-version".into(),
        source_revision: Some("0123456789abcdef".into()),
        source_dirty: Some(false),
        build_profile: Some("test".into()),
        target: Some("test-target".into()),
    }
}

fn directory() -> (TempDir, PathBuf) {
    let temporary = tempfile::tempdir().unwrap();
    let path = temporary.path().canonicalize().unwrap().join("connections");
    (temporary, path)
}

#[rstest]
fn captures_actual_process_instance_and_embedded_host_identity() {
    let (_temporary, path) = directory();
    let diagnostics = ConnectionDiagnostics::new(build(), Some(path));
    let record = diagnostics.snapshot();
    assert_eq!(record.bridge.pid, std::process::id());
    assert_eq!(
        record.runtime.source_revision.as_deref(),
        Some("0123456789abcdef")
    );
    #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
    {
        assert!(record.bridge.creation_id.is_some());
        assert!(record.bridge.creation_time_unix_ms.is_some());
        assert_eq!(record.process_status, ProcessStatus::Live);
        assert!(record.bridge.is_live());
    }
    assert_eq!(
        AssociatedHost::embedded(Some("connection-1".into())).process,
        record.bridge
    );
}

#[cfg(target_os = "macos")]
#[rstest]
fn macos_creation_identity_retains_native_microseconds() {
    let process = process_identity::current_process();
    let mut info = std::mem::MaybeUninit::<libc::proc_bsdinfo>::uninit();
    let size = std::mem::size_of::<libc::proc_bsdinfo>() as libc::c_int;
    // SAFETY: this reads current-process metadata into one correctly sized
    // local buffer, whose full initialization is checked before use.
    let read = unsafe {
        libc::proc_pidinfo(
            std::process::id() as libc::pid_t,
            libc::PROC_PIDTBSDINFO,
            0,
            info.as_mut_ptr().cast(),
            size,
        )
    };
    assert_eq!(read, size);
    // SAFETY: the native call returned the full typed result.
    let info = unsafe { info.assume_init() };
    assert_eq!(
        process.creation_id,
        Some(format!(
            "macos-start-time:{}:{}",
            info.pbi_start_tvsec, info.pbi_start_tvusec
        ))
    );
    assert!(process.is_live());
}

#[rstest]
fn initialize_records_only_allowlisted_client_metadata_and_binds_once() {
    let (_temporary, path) = directory();
    let mut diagnostics = ConnectionDiagnostics::new(build(), Some(path.clone()));
    diagnostics.initialized(&json!({
        "clientInfo": {"name":"Codex Desktop", "version":"1.2.3", "token":"do-not-copy"},
        "capabilities": {"credentials":"do-not-copy"},
        "_meta": {"dcc-cua": {"chat_id":"chat-123", "task_id":"task:456", "secret":"do-not-copy"}}
    }));
    let record = diagnostics.snapshot();
    assert_eq!(record.state, ConnectionState::Initialized);
    assert_eq!(
        record.client_info.unwrap().name.as_deref(),
        Some("Codex Desktop")
    );
    assert_eq!(record.client_metadata.chat_id.as_deref(), Some("chat-123"));
    assert_eq!(record.client_metadata.source, "client_supplied");
    let report = list_connections(Some(path));
    assert_eq!(report.connections.len(), 1);
    let published = &report.connections[0];
    assert_eq!(published.state, ConnectionState::Initialized);
    assert_eq!(
        published.initialized_at_unix_ms,
        record.initialized_at_unix_ms
    );
    assert!(published.initialized_at_unix_ms.is_some());
    let client = published.client_info.as_ref().unwrap();
    assert_eq!(client.name.as_deref(), Some("Codex Desktop"));
    assert_eq!(client.version.as_deref(), Some("1.2.3"));
    assert_eq!(
        published.client_metadata.chat_id.as_deref(),
        Some("chat-123")
    );
    assert_eq!(
        published.client_metadata.task_id.as_deref(),
        Some("task:456")
    );
    assert_eq!(published.client_metadata.source, "client_supplied");
    let text = serde_json::to_string(&report).unwrap();
    assert!(!text.contains("do-not-copy"));
    diagnostics.initialized(&json!({"clientInfo":{"name":"Substitution"}}));
    assert_eq!(
        diagnostics.snapshot().client_info.unwrap().name.as_deref(),
        Some("Codex Desktop")
    );
}

#[rstest]
fn malformed_metadata_stays_unknown_and_does_not_copy_urls_or_controls() {
    let (_temporary, path) = directory();
    let mut diagnostics = ConnectionDiagnostics::new(build(), Some(path));
    diagnostics.initialized(&json!({
        "clientInfo": {"name":"https://user:password@example.test", "version":"1\nsecret"},
        "_meta": {"dcc-cua": {"chat_id":"https://example.test/chat", "task_id":42}}
    }));
    let record = diagnostics.snapshot();
    assert!(record.client_info.is_none());
    assert!(record.client_metadata.chat_id.is_none());
    assert_eq!(record.client_metadata.source, "unknown");
}

#[rstest]
fn transport_close_cannot_attest_cleanup_and_legacy_records_remain_unknown() {
    let (_temporary, path) = directory();
    let mut diagnostics = ConnectionDiagnostics::new(build(), Some(path.clone()));
    diagnostics.close(CloseReason::StdinEof);
    assert_eq!(
        diagnostics.snapshot().shutdown.cleanup_status,
        CleanupStatus::Pending
    );
    let mut old = serde_json::to_value(diagnostics.snapshot()).unwrap();
    old.as_object_mut().unwrap().remove("shutdown");
    let legacy: ConnectionRecord = serde_json::from_value(old).unwrap();
    assert_eq!(legacy.shutdown.cleanup_status, CleanupStatus::Unknown);
    assert!(legacy.shutdown.cleanup_finished_at_unix_ms.is_none());
    diagnostics.cleanup_finished(0);
    assert_eq!(
        diagnostics.snapshot().shutdown.cleanup_status,
        CleanupStatus::Completed
    );
    drop(diagnostics);
    let record = list_connections(Some(path)).connections.remove(0);
    assert_eq!(record.shutdown.cleanup_status, CleanupStatus::Completed);
    assert_eq!(record.close_reason, Some(CloseReason::StdinEof));
}

#[rstest]
fn interrupted_cleanup_stays_unknown_even_after_transport_eof() {
    let (_temporary, path) = directory();
    let mut diagnostics = ConnectionDiagnostics::new(build(), Some(path.clone()));
    diagnostics.close(CloseReason::StdinEof);
    drop(diagnostics);
    let record = list_connections(Some(path)).connections.remove(0);
    assert_eq!(record.close_reason, Some(CloseReason::StdinEof));
    assert_eq!(record.shutdown.cleanup_status, CleanupStatus::Unknown);
    assert!(record.shutdown.failed_tasks.is_none());
    assert!(record.shutdown.cleanup_finished_at_unix_ms.is_none());
}

#[rstest]
fn ended_writer_cannot_leave_cleanup_looking_in_progress() {
    let (_temporary, path) = directory();
    let mut diagnostics = ConnectionDiagnostics::new(build(), Some(path.clone()));
    diagnostics.close(CloseReason::StdinEof);
    let mut record = diagnostics.snapshot();
    record.bridge.creation_id = Some("previous-process-instance".into());
    registry::publish(&path, &record).unwrap();
    let observed = list_connections(Some(path)).connections.remove(0);
    if observed.process_status == ProcessStatus::Ended {
        assert_eq!(observed.shutdown.cleanup_status, CleanupStatus::Unknown);
        assert_eq!(observed.close_reason, Some(CloseReason::StdinEof));
        assert!(observed.shutdown.cleanup_finished_at_unix_ms.is_none());
    }
}

#[rstest]
fn unavailable_registry_preserves_current_resource_without_touching_transport() {
    let temporary = tempfile::tempdir().unwrap();
    let file = temporary.path().join("not-a-directory");
    fs::write(&file, b"untouched").unwrap();
    let mut diagnostics = ConnectionDiagnostics::new(build(), Some(file.clone()));
    diagnostics.initialized(&json!({"clientInfo":{"name":"test"}}));
    diagnostics.set_request_in_flight(true);
    let record = diagnostics.snapshot();
    assert!(!record.registry_available);
    assert_eq!(record.state, ConnectionState::Initialized);
    assert!(record.request_in_flight);
    assert_eq!(fs::read(file).unwrap(), b"untouched");
}

#[rstest]
fn write_pending_is_published_and_cleared_on_close() {
    let (_temporary, path) = directory();
    let mut diagnostics = ConnectionDiagnostics::new(build(), Some(path.clone()));
    assert!(!list_connections(Some(path.clone())).connections[0].write_pending);
    diagnostics.set_write_pending(true);
    assert!(list_connections(Some(path.clone())).connections[0].write_pending);
    diagnostics.set_write_pending(false);
    assert!(!list_connections(Some(path.clone())).connections[0].write_pending);
    diagnostics.set_write_pending(true);
    diagnostics.close(CloseReason::ProcessExited);
    assert!(!list_connections(Some(path)).connections[0].write_pending);
}

#[rstest]
fn querying_absent_registry_is_read_only_and_returns_an_explicit_limit() {
    let (_temporary, path) = directory();
    let report = list_connections(Some(path.clone()));
    assert!(!report.registry_available);
    assert!(report.connections.is_empty());
    assert!(!path.exists());
    assert!(
        report
            .limitations
            .iter()
            .any(|limit| limit.contains("older bridges"))
    );
}

#[rstest]
fn close_is_observed_idempotent_and_clears_in_flight() {
    let (_temporary, path) = directory();
    let mut diagnostics = ConnectionDiagnostics::new(build(), Some(path.clone()));
    diagnostics.set_request_in_flight(true);
    diagnostics.close(CloseReason::StdinEof);
    let first_closed = diagnostics.snapshot().closed_at_unix_ms;
    diagnostics.close(CloseReason::OutputError);
    let record = list_connections(Some(path)).connections.remove(0);
    assert_eq!(record.state, ConnectionState::Closed);
    assert_eq!(record.close_reason, Some(CloseReason::StdinEof));
    assert_eq!(record.close_reason_source.as_deref(), Some("observed"));
    assert_eq!(record.closed_at_unix_ms, first_closed);
    assert!(!record.request_in_flight);
}

#[rstest]
fn reused_pid_is_ended_without_fabricating_stdin_eof_or_exit_time() {
    let (_temporary, path) = directory();
    let diagnostics = ConnectionDiagnostics::new(build(), Some(path.clone()));
    let mut record = diagnostics.snapshot();
    record.bridge.creation_id = Some("previous-process-instance".into());
    registry::publish(&path, &record).unwrap();
    let observed = list_connections(Some(path)).connections.remove(0);
    #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
    {
        assert_eq!(observed.process_status, ProcessStatus::Ended);
        assert_eq!(observed.state, ConnectionState::Closed);
        assert_eq!(observed.close_reason, Some(CloseReason::ProcessExited));
        assert_eq!(observed.close_reason_source.as_deref(), Some("inferred"));
        assert!(observed.closed_at_unix_ms.is_none());
    }
    #[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
    assert_eq!(observed.process_status, ProcessStatus::Unknown);
}

#[rstest]
fn missing_creation_identity_is_unknown_even_for_an_existing_pid() {
    let process = ProcessIdentity {
        pid: std::process::id(),
        creation_time_unix_ms: None,
        creation_id: None,
    };
    assert_eq!(process_identity::status(&process), ProcessStatus::Unknown);
}

#[rstest]
fn parent_pid_reuse_does_not_attach_a_newer_process_identity() {
    let child = ProcessIdentity {
        pid: 1,
        creation_time_unix_ms: Some(100),
        creation_id: Some("child".into()),
    };
    let parent = ProcessIdentity {
        pid: 2,
        creation_time_unix_ms: Some(101),
        creation_id: Some("reused-parent".into()),
    };
    let fenced = process_identity::fence_parent_identity(parent, &child);
    assert_eq!(fenced.pid, 2);
    assert!(fenced.creation_id.is_none());
    assert!(fenced.creation_time_unix_ms.is_none());
}

#[rstest]
fn bounded_reader_ignores_foreign_malformed_and_oversized_files() {
    let (_temporary, path) = directory();
    let diagnostics = ConnectionDiagnostics::new(build(), Some(path.clone()));
    fs::write(path.join("foreign.json"), b"sensitive arbitrary content").unwrap();
    fs::write(
        path.join(format!("mcp-connection-{}.json", Uuid::new_v4())),
        b"invalid JSON",
    )
    .unwrap();
    fs::write(
        path.join(format!("mcp-connection-{}.json", Uuid::new_v4())),
        vec![b' '; 65 * 1024],
    )
    .unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        for entry in fs::read_dir(&path).unwrap() {
            fs::set_permissions(entry.unwrap().path(), fs::Permissions::from_mode(0o600)).unwrap();
        }
    }
    let report = list_connections(Some(path));
    assert_eq!(report.connections.len(), 1);
    assert_eq!(
        report.connections[0].connection_id,
        diagnostics.snapshot().connection_id
    );
}

#[rstest]
fn report_limit_does_not_disable_terminal_retention() {
    let (_temporary, path) = directory();
    let diagnostics = ConnectionDiagnostics::new(build(), Some(path.clone()));
    let mut record = diagnostics.snapshot();
    record.state = ConnectionState::Closed;
    record.close_reason = Some(CloseReason::StdinEof);
    for index in 0..300 {
        record.connection_id = format!("mcp-connection-{}", Uuid::new_v4());
        record.closed_at_unix_ms = Some(index);
        registry::publish(&path, &record).unwrap();
    }
    let report = list_connections(Some(path.clone()));
    assert!(report.scan_truncated);
    assert_eq!(report.connections.len(), 256);
    registry::retain_recent_terminal_records(&path);
    let report = list_connections(Some(path));
    assert!(!report.scan_truncated);
    assert_eq!(
        report.connections.len(),
        129,
        "128 terminal records plus this valid live connection"
    );
}

#[rstest]
fn truncated_scan_prunes_only_confirmed_terminal_history() {
    let (_temporary, path) = directory();
    let diagnostics = ConnectionDiagnostics::new(build(), Some(path.clone()));
    let live_path = path.join(format!("{}.json", diagnostics.snapshot().connection_id));
    let mut record = diagnostics.snapshot();
    record.connection_id = format!("mcp-connection-{}", Uuid::new_v4());
    record.bridge.creation_id = None;
    registry::publish(&path, &record).unwrap();
    let unknown_path = path.join(format!("{}.json", record.connection_id));
    let unrelated = (0..32)
        .map(|index| {
            let unrelated_path = path.join(format!("unrelated-{index}.txt"));
            fs::write(&unrelated_path, b"untouched").unwrap();
            unrelated_path
        })
        .collect::<Vec<_>>();

    record = diagnostics.snapshot();
    record.state = ConnectionState::Closed;
    record.close_reason = Some(CloseReason::StdinEof);
    let terminal = (0..1100)
        .map(|index| {
            record.connection_id = format!("mcp-connection-{}", Uuid::new_v4());
            record.closed_at_unix_ms = Some(index);
            registry::publish(&path, &record).unwrap();
            (path.join(format!("{}.json", record.connection_id)), index)
        })
        .collect::<Vec<_>>();
    let (available, truncated, scanned) = registry::read_records(&path);
    assert!(available && truncated);
    // Whichever order the OS chooses, 1100 terminal files and only 34 other
    // entries guarantee a truncated subset with more than 128 terminals.
    assert!(
        scanned
            .iter()
            .filter(|record| record.state == ConnectionState::Closed)
            .count()
            > 128
    );

    registry::retain_recent_terminal_records(&path);
    let (remaining, removed): (Vec<_>, Vec<_>) =
        terminal.iter().partition(|(path, _)| path.exists());
    assert!(
        !removed.is_empty(),
        "truncation must not disable all retention"
    );
    for (_, removed_at) in removed {
        assert!(
            remaining
                .iter()
                .filter(|(_, retained_at)| retained_at > removed_at)
                .count()
                >= 128
        );
    }
    assert!(live_path.exists());
    assert!(unknown_path.exists());
    for unrelated_path in unrelated {
        assert_eq!(fs::read(unrelated_path).unwrap(), b"untouched");
    }
}

#[rstest]
fn atomic_updates_do_not_expose_partial_records_to_concurrent_readers() {
    let (_temporary, path) = directory();
    let mut diagnostics = ConnectionDiagnostics::new(build(), Some(path.clone()));
    let reader = std::thread::spawn(move || {
        for _ in 0..50 {
            let report = list_connections(Some(path.clone()));
            assert!(report.registry_available);
            assert_eq!(report.connections.len(), 1);
        }
    });
    for _ in 0..50 {
        diagnostics.set_request_in_flight(true);
        diagnostics.set_request_in_flight(false);
    }
    reader.join().unwrap();
}

#[cfg(unix)]
#[rstest]
fn registry_requires_private_owned_directory_and_refuses_links() {
    use std::os::unix::fs::{PermissionsExt, symlink};
    let temporary = tempfile::tempdir().unwrap();
    let public = temporary.path().join("public");
    fs::create_dir(&public).unwrap();
    fs::set_permissions(&public, fs::Permissions::from_mode(0o755)).unwrap();
    let diagnostics = ConnectionDiagnostics::new(build(), Some(public));
    assert!(!diagnostics.snapshot().registry_available);
    let destination = temporary.path().join("private");
    let linked = temporary.path().join("linked");
    fs::create_dir(&destination).unwrap();
    symlink(&destination, &linked).unwrap();
    let diagnostics = ConnectionDiagnostics::new(build(), Some(linked));
    assert!(!diagnostics.snapshot().registry_available);
    assert_eq!(fs::read_dir(destination).unwrap().count(), 0);
}
