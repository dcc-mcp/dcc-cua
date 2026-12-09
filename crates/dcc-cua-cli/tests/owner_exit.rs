//! Owner-exit regression with a real process tree and a held-open stdin pipe:
//! no in-memory stream, so a blocked runtime read would keep the process alive.
//! The CLI's stdout is a pipe that the test stops reading, so a blocking write
//! must also release on owner exit.

use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, mpsc};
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

/// Drains exactly `DRAIN_LIMIT` bytes of the CLI's stdout, reports the
/// readiness line over `line_tx`, then holds the read end open but unread.
/// Because the batch response is far larger than the drain limit plus any OS
/// pipe buffer, the writer is guaranteed to block on real backpressure once
/// `stopped_tx` fires. `drained_bytes` lets the test confirm the writer really
/// started before the drain stopped.
fn drain_stdout<R: BufRead>(
    mut reader: R,
    drained_bytes: Arc<AtomicUsize>,
    line_tx: mpsc::Sender<String>,
    stopped_tx: mpsc::Sender<()>,
    release_rx: mpsc::Receiver<()>,
) {
    let mut first_line = String::new();
    let _ = reader.read_line(&mut first_line);
    let _ = line_tx.send(first_line);
    let mut buffer = [0u8; 8192];
    let mut remaining = DRAIN_LIMIT;
    while remaining > 0 {
        let want = buffer.len().min(remaining);
        match reader.read(&mut buffer[..want]) {
            Ok(0) | Err(_) => break,
            Ok(count) => {
                drained_bytes.fetch_add(count, Ordering::Relaxed);
                remaining -= count;
            }
        }
    }
    let _ = stopped_tx.send(());
    // Hold the read end open until the test releases us; never read again, so
    // a stalled write cannot fail with EPIPE and must block on backpressure.
    let _ = release_rx.recv();
}

/// Waits until the connection reports its response write still pending while
/// no more bytes are being drained. Combined with the deterministic drain
/// limit (the response dwarfs the pipe buffer), this proves the writer is
/// genuinely blocked on OS pipe backpressure before the owner is killed.
fn wait_until_write_blocked(diagnostics: &Path, deadline: Duration) -> bool {
    let started = Instant::now();
    loop {
        if write_pending(diagnostics) {
            // Confirm the flag is stable across two observations: the writer
            // cannot have finished while the pipe read end is held closed.
            std::thread::sleep(Duration::from_millis(100));
            if write_pending(diagnostics) {
                return true;
            }
        }
        if started.elapsed() >= deadline {
            return false;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
}

/// Reads a connection record's `write_pending` observation from the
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

/// A single ping response is small; the batch below produces far more bytes
/// than this drain limit plus any OS pipe buffer, so the writer must block.
const DRAIN_LIMIT: usize = 16 * 1024;

fn large_ping_batch() -> String {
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
    batch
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
    // The reader drains a fixed prefix of stdout, then holds the read end open
    // but unread. Holding the end open (rather than closing it) means a stalled
    // write must block on backpressure, never fail with EPIPE.
    let drained_bytes = Arc::new(AtomicUsize::new(0));
    let (line_sender, line_receiver) = mpsc::channel::<String>();
    let (stopped_sender, stopped_receiver) = mpsc::channel::<()>();
    let (release_sender, release_receiver) = mpsc::channel::<()>();
    let reader_bytes = Arc::clone(&drained_bytes);
    let reader_thread = std::thread::spawn(move || {
        drain_stdout(
            BufReader::new(stdout),
            reader_bytes,
            line_sender,
            stopped_sender,
            release_receiver,
        )
    });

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
    // exists, leaving the held-open stdin pipe running forever. `recv_timeout`
    // bounds the wait so a live-but-silent CLI cannot strand the test.
    stdin
        .write_all(b"{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"ping\"}\n")
        .unwrap();
    stdin.flush().unwrap();
    let line = line_receiver
        .recv_timeout(Duration::from_secs(10))
        .expect("CLI must answer the readiness ping within the deadline");
    let response: Value = serde_json::from_str(line.trim()).expect("JSON-RPC response");
    assert_eq!(response["id"], 1, "readiness ping must be answered");
    assert!(
        wait_until(child_pid, Duration::from_secs(10), true),
        "CLI child must be alive before the owner exits"
    );

    // Send a batch whose response dwarfs the drain limit plus any OS pipe
    // buffer. Wait for the reader to drain its fixed prefix and stop, so the
    // pipe read end is held open but unread and the writer must stall against
    // real OS backpressure. Only then kill the owner. Unlike a diagnostic-flag
    // trigger that can fire before the first write, this proves the CLI is
    // escaping a write genuinely blocked on the pipe.
    let batch = large_ping_batch();
    stdin.write_all(batch.as_bytes()).unwrap();
    stdin.flush().unwrap();
    stopped_receiver
        .recv_timeout(Duration::from_secs(10))
        .expect("stdout reader must drain the fixed prefix");
    assert!(
        drained_bytes.load(Ordering::Relaxed) >= DRAIN_LIMIT,
        "writer must have produced enough bytes to fill the pipe"
    );
    assert!(
        wait_until_write_blocked(&diagnostics, Duration::from_secs(10)),
        "write must remain pending against the full pipe before the owner exits"
    );

    // Kill the owner (the fixture). Both stdin and the unread stdout pipe stay
    // held by this test; only the readiness response was consumed.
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
    // Release the helper thread so it closes the stdout read end and joins.
    let _ = release_sender.send(());
    let _ = reader_thread.join();
}
