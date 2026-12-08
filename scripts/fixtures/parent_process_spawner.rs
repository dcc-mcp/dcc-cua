//! Test fixture: spawns a child process and stays alive as its parent.
//! The child inherits stdin, so an external process can keep the pipe write
//! end open while this parent dies — exercising owner-exit handling with a
//! stdin stream that never reaches EOF.

use std::fs;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::Duration;

fn option_value(name: &str) -> String {
    let arguments = std::env::args().collect::<Vec<_>>();
    let index = arguments
        .iter()
        .position(|argument| argument == name)
        .unwrap_or_else(|| panic!("missing {name}"));
    arguments[index + 1].clone()
}

fn main() {
    let cli = option_value("--cli");
    let pid_file = PathBuf::from(option_value("--pid-file"));
    let diagnostics = option_value("--diagnostics-dir");
    let child = Command::new(cli)
        .arg("mcp-server")
        .arg("--diagnostics-dir")
        .arg(diagnostics)
        .stdin(Stdio::inherit())
        // Inherit stdout so the test can read an RPC response as a readiness
        // signal proving the CLI installed its owner watcher before replying.
        .stdout(Stdio::inherit())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn child CLI");
    fs::write(&pid_file, child.id().to_string()).expect("write child pid");
    loop {
        std::thread::sleep(Duration::from_secs(1));
    }
}
