//! Owner-exit regression with a real process tree and a held-open stdin pipe:
//! no in-memory stream, so a blocked runtime read would keep the process alive.
//! The CLI's stdout is a pipe that the test stops reading, so a blocking write
//! must also release on owner exit.

use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use rstest::rstest;
use serde_json::Value;

fn compile_parent_fixture(output_directory: &Path) -> PathBuf {
    let binary_name = if cfg!(windows) {
        "parent-process-spawner.exe"
    } else {
        "parent-process-spawner"
    };
    let binary_path = output_directory.join(binary_name);
    let source_path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join("scripts/fixtures/parent_process_spawner.rs");
    let output = Command::new("rustc")
        .arg("--edition=2024")
        .arg("-o")
        .arg(&binary_path)
        .arg(source_path)
        .output()
        .expect("rustc should compile the parent fixture");
    assert!(
        output.status.success(),
        "parent fixture compilation failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    binary_path
}

fn wait_until(pid: u32, deadline: Duration, alive: bool) -> bool {
    let started = Instant::now();
    while started.elapsed() < deadline {
        if sidecarkit::is_pid_alive(pid) == alive {
            return true;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    sidecarkit::is_pid_alive(pid) == alive
}

/// Reads a single connection record's `write_pending` observation from the
/// diagnostics directory. Atomic record replacement means a reader always
/// sees a complete snapshot, never a partially written file.
fn write_pending(diagnostics: &Path) -> bool {
    fs::read_dir(diagnostics)
        .ok()
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .filter(|entry| entry.path().extension().is_some_and(|ext| ext == "json"))
        .filter_map(|entry| fs::read_to_string(entry.path()).ok())
        .filter_map(|text| serde_json::from_str::<Value>(&text).ok())
        .any(|record| record["write_pending"].as_bool() == Some(true))
}

/// Polls the write-pending observation until it matches `expected` or the
/// deadline expires. Replacing a fixed sleep ties the owner kill to the
/// actual blocked-write state, so a slow machine cannot trip the kill early.
fn wait_until_write_pending(diagnostics: &Path, deadline: Duration, expected: bool) -> bool {
    let started = Instant::now();
    loop {
        if write_pending(diagnostics) == expected {
            return true;
        }
        if started.elapsed() >= deadline {
            return false;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
}

/// Kills and reaps the owner fixture even when an assertion panics, so a
/// failed test never leaves a process sleeping in its parent loop behind.
struct OwnerGuard(Child);

impl Drop for OwnerGuard {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[rstest]
fn owner_exit_exits_mcp_server_while_stdin_and_stdout_pipes_are_held() {
    let directory = tempfile::tempdir().unwrap();
    // The registry rejects symlinked ancestor paths. On macOS the temp root
    // sits under /var (a symlink to /private/var), so canonicalize before
    // passing the diagnostics path to the spawned CLI.
    let root = directory.path().canonicalize().unwrap();
    let fixture = compile_parent_fixture(&root);
    let pid_file = root.join("child.pid");
    let diagnostics = root.join("diagnostics");

    // The fixture is the CLI's parent. Stdin and stdout are inherited by the
    // CLI; this test holds stdin open and, after the readiness ping, stops
    // reading stdout, so neither pipe signals EOF while the owner dies.
    let parent = Command::new(&fixture)
        .arg("--cli")
        .arg(env!("CARGO_BIN_EXE_dcc-cua"))
        .arg("--pid-file")
        .arg(&pid_file)
        .arg("--diagnostics-dir")
        .arg(&diagnostics)
        .env("DCC_CUA_DISABLE_OWNER_WATCHDOG", "0")
        .env("DCC_CUA_NO_UPDATE_CHECK", "1")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn parent fixture");
    let mut parent = OwnerGuard(parent);
    let mut stdin = parent.0.stdin.take().unwrap();
    let stdout = parent.0.stdout.take().unwrap();
    // Keep the reader alive for the whole test: after the readiness line it is
    // intentionally not read again, so the stdout pipe stays open but undrained.
    let stdout = BufReader::new(stdout);
    // Keeps the helper thread (and with it the stdout read end) alive until the
    // test explicitly releases it, so the pipe stays open but unread.
    let (keepalive_sender, keepalive_receiver) = mpsc::channel::<()>();

    // Wait for the grandchild CLI to publish its connection record.
    let started = Instant::now();
    let child_pid = loop {
        if let Ok(text) = fs::read_to_string(&pid_file)
            && let Ok(pid) = text.trim().parse::<u32>()
        {
            break pid;
        }
        assert!(
            started.elapsed() < Duration::from_secs(10),
            "CLI child did not start"
        );
        std::thread::sleep(Duration::from_millis(25));
    };

    // Readiness handshake: a ping response proves the CLI reached the
    // transport, which is after `watch_parent` installed the owner watcher.
    // Waiting only for the PID file could kill the owner before the watcher
    // exists, leaving the held-open stdin pipe running forever. The blocking
    // read runs on a helper thread so the handshake has a hard deadline: a
    // live-but-silent CLI can never strand the test or skip owner cleanup.
    let (line_sender, line_receiver) = mpsc::channel();
    let mut reader = stdout;
    std::thread::spawn(move || {
        let mut line = String::new();
        let result = reader.read_line(&mut line).map(|_| line);
        let _ = line_sender.send(result);
        // Hold the read end open (unread) until the test is done with the pipe.
        let _ = keepalive_receiver.recv();
    });
    stdin
        .write_all(b"{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"ping\"}\n")
        .unwrap();
    stdin.flush().unwrap();
    let line = line_receiver
        .recv_timeout(Duration::from_secs(10))
        .expect("CLI must answer the readiness ping within the deadline")
        .expect("read readiness response from CLI stdout");
    let response: Value = serde_json::from_str(line.trim()).expect("JSON-RPC response");
    assert_eq!(response["id"], 1, "readiness ping must be answered");
    assert!(
        wait_until(child_pid, Duration::from_secs(10), true),
        "CLI child must be alive before the owner exits"
    );
    // The readiness response's own write may still be settling; let it clear
    // so the pending observation below can only come from the blocked batch.
    assert!(
        wait_until_write_pending(&diagnostics, Duration::from_secs(10), false),
        "readiness write must settle before the blocked-write check"
    );

    // Send a batch whose response is far larger than the OS pipe buffer. With
    // nobody draining stdout, the detached writer thread must block on the
    // pipe; owner exit releases the async wait so shutdown still completes.
    let mut batch = String::from("[");
    for id in 1..=5_000 {
        if id > 1 {
            batch.push(',');
        }
        batch.push_str(&format!(
            "{{\"jsonrpc\":\"2.0\",\"id\":{id},\"method\":\"ping\"}}"
        ));
    }
    batch.push_str("]\n");
    stdin.write_all(batch.as_bytes()).unwrap();
    stdin.flush().unwrap();
    // Wait until the CLI reports its response write is pending on the readerless
    // pipe. This observation replaces a fixed sleep, so a slow machine cannot
    // kill the owner before the writer actually blocks.
    assert!(
        wait_until_write_pending(&diagnostics, Duration::from_secs(10), true),
        "CLI must report a pending stdout write before the owner exits"
    );

    // Kill the owner (the fixture). Both stdin and the unread stdout pipe stay
    // held by this test; only the readiness line was consumed.
    let _ = parent.0.kill();
    let _ = parent.0.wait();

    assert!(
        wait_until(child_pid, Duration::from_secs(5), false),
        "CLI must exit after its owner dies even with stdin and stdout held"
    );

    // Clean shutdown writes a process_exited record; a hard kill would not.
    let report = Command::new(env!("CARGO_BIN_EXE_dcc-cua"))
        .arg("connections")
        .arg("--diagnostics-dir")
        .arg(&diagnostics)
        .output()
        .expect("read connection diagnostics");
    assert!(report.status.success());
    let report: serde_json::Value = serde_json::from_slice(&report.stdout).unwrap();
    let closes: Vec<_> = report["connections"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|record| record["close_reason"] == "process_exited")
        .collect();
    assert!(
        !closes.is_empty(),
        "CLI must finish ordered shutdown with process_exited"
    );
    assert!(
        closes
            .iter()
            .all(|record| record["shutdown"]["cleanup_status"] == "completed"),
        "ordered shutdown must complete"
    );
    // Release the helper thread so it closes the stdout read end on exit.
    drop(keepalive_sender);
}
