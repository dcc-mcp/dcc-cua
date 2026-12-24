//! Read-only Windows process command-line verification for launched fixtures.
//!
//! Official Driver 0.85.0's `CuaTestHarness.Wpf` no longer embeds `--file` into
//! its window title, so argument-boundary verification inspects the launched
//! process's actual OS-recorded `Win32_Process.CommandLine` and parses it with
//! Win32 `CommandLineToArgvW` / MSVC CRT rules.

#[cfg(any(test, all(windows, feature = "gui-e2e")))]
pub(super) fn parse_windows_command_line(command_line: &str) -> Vec<String> {
    let chars: Vec<char> = command_line.chars().collect();
    let len = chars.len();
    let mut index = 0;
    let mut args = Vec::new();

    while index < len && matches!(chars[index], ' ' | '\t') {
        index += 1;
    }
    if index >= len {
        return args;
    }

    // Parse argv[0] using Win32 CommandLineToArgvW program-name rules: quotes
    // toggle grouping and backslashes are never escape characters.
    let mut program = String::new();
    if chars[index] == '"' {
        index += 1;
        while index < len && chars[index] != '"' {
            program.push(chars[index]);
            index += 1;
        }
        if index < len && chars[index] == '"' {
            index += 1;
        }
    } else {
        while index < len && !matches!(chars[index], ' ' | '\t') {
            program.push(chars[index]);
            index += 1;
        }
    }
    args.push(program);

    // Parse argv[1..] using MSVC CRT / CommandLineToArgvW rules.
    while index < len {
        while index < len && matches!(chars[index], ' ' | '\t') {
            index += 1;
        }
        if index >= len {
            break;
        }
        let mut arg = String::new();
        let mut in_quotes = false;
        while index < len {
            if !in_quotes && matches!(chars[index], ' ' | '\t') {
                break;
            }
            if chars[index] == '\\' {
                let mut slashes = 0usize;
                while index < len && chars[index] == '\\' {
                    slashes += 1;
                    index += 1;
                }
                if index < len && chars[index] == '"' {
                    for _ in 0..(slashes / 2) {
                        arg.push('\\');
                    }
                    if slashes % 2 == 1 {
                        arg.push('"');
                        index += 1;
                    } else if in_quotes && index + 1 < len && chars[index + 1] == '"' {
                        arg.push('"');
                        index += 2;
                    } else {
                        in_quotes = !in_quotes;
                        index += 1;
                    }
                } else {
                    for _ in 0..slashes {
                        arg.push('\\');
                    }
                }
            } else if chars[index] == '"' {
                if in_quotes && index + 1 < len && chars[index + 1] == '"' {
                    arg.push('"');
                    index += 2;
                } else {
                    in_quotes = !in_quotes;
                    index += 1;
                }
            } else {
                arg.push(chars[index]);
                index += 1;
            }
        }
        args.push(arg);
    }

    args
}

#[cfg(any(test, all(windows, feature = "gui-e2e")))]
pub(super) fn verify_document_command_line(
    command_line: &str,
    expected_executable: &std::path::Path,
    expected_document: &std::path::Path,
) {
    let argv = parse_windows_command_line(command_line);
    let expected_name = expected_executable
        .file_name()
        .and_then(|name| name.to_str())
        .expect("expected executable file name");
    assert_eq!(
        argv.len(),
        3,
        "launched command line did not preserve exact 3-token argv boundaries: raw={command_line:?} parsed={argv:?}"
    );
    let actual_name = std::path::Path::new(&argv[0])
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or_default();
    assert!(
        actual_name.eq_ignore_ascii_case(expected_name),
        "launched argv[0] {argv:?} did not match executable {expected_name:?} (raw={command_line:?})"
    );
    assert_eq!(
        argv[1], "--file",
        "launched argv[1] lost --file boundary: raw={command_line:?} parsed={argv:?}"
    );
    assert_eq!(
        argv[2],
        expected_document.to_string_lossy(),
        "launched argv[2] lost document path boundary: raw={command_line:?} parsed={argv:?}"
    );
}

#[cfg(all(windows, feature = "gui-e2e"))]
pub(super) fn assert_document_command_line(
    pid: u32,
    expected_executable: &std::path::Path,
    expected_document: &std::path::Path,
) {
    use std::process::Command;
    use std::time::{Duration, Instant};

    let script = format!(
        "[Console]::OutputEncoding = [System.Text.UTF8Encoding]::new($false); \
         (Get-CimInstance Win32_Process -Filter 'ProcessId = {pid}').CommandLine"
    );
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let output = Command::new("powershell.exe")
            .args(["-NoProfile", "-NonInteractive", "-Command", &script])
            .output()
            .expect("query Win32_Process.CommandLine");
        let stdout = String::from_utf8_lossy(&output.stdout).trim().to_owned();
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_owned();
        if output.status.success() && !stdout.is_empty() {
            verify_document_command_line(&stdout, expected_executable, expected_document);
            return;
        }
        assert!(
            Instant::now() < deadline,
            "failed to read Win32_Process.CommandLine for pid {pid}: stdout={stdout:?} stderr={stderr:?}"
        );
        std::thread::sleep(Duration::from_millis(100));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rstest::rstest;
    use std::path::Path;

    #[rstest]
    fn parses_plain_and_spaced_windows_document_command_lines() {
        let plain = Path::new(r"C:\Users\RUNNER~1\AppData\Local\Temp\.tmp1\plain.ma");
        let spaced = Path::new(
            r"C:\Users\RUNNER~1\AppData\Local\Temp\.tmp1\multi component folder\scene alpha.ma",
        );
        let exe = Path::new(r"C:\test-apps\harness-wpf\CuaTestHarness.Wpf.exe");

        let plain_cmd = format!(r#""{}" --file {}"#, exe.display(), plain.display());
        verify_document_command_line(&plain_cmd, exe, plain);

        let spaced_cmd = format!(r#""{}" --file "{}""#, exe.display(), spaced.display());
        verify_document_command_line(&spaced_cmd, exe, spaced);
    }

    #[rstest]
    fn rejects_unquoted_spaced_argument_splitting() {
        let exe = Path::new(r"C:\test-apps\harness-wpf\CuaTestHarness.Wpf.exe");
        let spaced = Path::new(r"C:\tmp\multi component folder\scene alpha.ma");
        let broken_cmd = format!(r#""{}" --file {}"#, exe.display(), spaced.display());
        assert!(
            std::panic::catch_unwind(|| verify_document_command_line(&broken_cmd, exe, spaced))
                .is_err()
        );
    }

    #[rstest]
    fn handles_escaped_quotes_and_trailing_backslashes() {
        let parsed = parse_windows_command_line(
            r#""C:\Program Files\App\app.exe" --file "C:\dir with space\\" "a \"quoted\" name""#,
        );
        assert_eq!(
            parsed,
            vec![
                r"C:\Program Files\App\app.exe",
                "--file",
                r"C:\dir with space\",
                r#"a "quoted" name"#,
            ]
        );
    }
}
