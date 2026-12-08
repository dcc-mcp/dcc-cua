//! Owner-exit regression with a real process tree and a held-open stdin pipe:
//! no in-memory stream, so a blocked runtime read would keep the process alive.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use rstest::rstest;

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

#[rstest]
fn owner_exit_exits_mcp_server_while_stdin_pipe_stays_open() {
    let directory = tempfile::tempdir().unwrap();
    // The registry rejects symlinked ancestor paths. On macOS the temp root
    // sits under /var (a symlink to /private/var), so canonicalize before
    // passing the diagnostics path to the spawned CLI.
    let root = directory.path().canonicalize().unwrap();
    let fixture = compile_parent_fixture(&root);
    let pid_file = root.join("child.pid");
    let diagnostics = root.join("diagnostics");

    // The fixture is the CLI's parent. Its stdin is inherited by the CLI, and
    // this test holds the write end open, so stdin never reaches EOF.
    let mut parent = Command::new(&fixture)
        .arg("--cli")
        .arg(env!("CARGO_BIN_EXE_dcc-cua"))
        .arg("--pid-file")
        .arg(&pid_file)
        .arg("--diagnostics-dir")
        .arg(&diagnostics)
        .env("DCC_CUA_DISABLE_OWNER_WATCHDOG", "0")
        .env("DCC_CUA_NO_UPDATE_CHECK", "1")
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn parent fixture");

    // Keep the stdin write end open for the whole test; never send EOF.
    let mut stdin = parent.stdin.take().unwrap();
    stdin.write_all(b"").unwrap();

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
    assert!(
        wait_until(child_pid, Duration::from_secs(10), true),
        "CLI child must be alive before the owner exits"
    );

    // Kill the parent (the owner). The CLI's stdin pipe stays open.
    parent.kill().expect("kill owner process");
    let _ = parent.wait();

    assert!(
        wait_until(child_pid, Duration::from_secs(5), false),
        "CLI must exit after its owner dies even with stdin still writable"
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
}
