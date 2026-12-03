use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::client::{WORKER_BINARY_NAME, discover_sibling_worker};

/// Read-only readiness summary for the dedicated Windows UIAccess worker.
///
/// Checking readiness never launches a process or triggers UAC.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UiaWorkerReadiness {
    pub platform_supported: bool,
    pub binary_name: String,
    pub sibling_installed: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub executable_path: Option<PathBuf>,
    pub secure_install_location: bool,
    pub authenticode_required_by_os: bool,
    pub ready_for_uiaccess: bool,
}

#[derive(Debug, Error)]
pub enum LaunchError {
    #[error("worker executable `{0}` does not exist or is not a regular file")]
    MissingExecutable(PathBuf),
    #[error("ShellExecuteExW failed to launch dcc-cua-uia.exe (os error {0})")]
    ShellExecuteFailed(i32),
    #[error("ShellExecuteExW succeeded but did not return a process handle")]
    MissingProcessHandle,
    #[error("failed to confirm termination of dcc-cua-uia.exe (os error {0})")]
    TerminateFailed(i32),
    #[error("dcc-cua-uia launcher is only supported on Windows")]
    UnsupportedPlatform,
}

/// Inspects whether `dcc-cua-uia.exe` is installed beside `parent_executable`
/// and resides in a Windows trusted secure location (`Program Files`,
/// `Program Files (x86)`, or `System32`) required for `uiAccess="true"`.
pub fn probe_worker_readiness(parent_executable: &Path) -> UiaWorkerReadiness {
    let platform_supported = cfg!(windows);
    let executable_path = discover_sibling_worker(parent_executable);
    let sibling_installed = executable_path.is_some();
    let secure_install_location = executable_path
        .as_deref()
        .is_some_and(is_windows_secure_install_path);

    UiaWorkerReadiness {
        platform_supported,
        binary_name: WORKER_BINARY_NAME.to_owned(),
        sibling_installed,
        executable_path,
        secure_install_location,
        authenticode_required_by_os: true,
        ready_for_uiaccess: platform_supported && sibling_installed && secure_install_location,
    }
}

/// Checks whether `path` is inside one of the Windows trusted locations where
/// the Application Information Service (AIS) honors `uiAccess="true"`.
pub fn is_windows_secure_install_path(path: &Path) -> bool {
    let trusted_roots = windows_trusted_install_roots();
    is_path_under_any_root(path, &trusted_roots)
}

pub(crate) fn is_path_under_any_root(path: &Path, trusted_roots: &[String]) -> bool {
    let normalized_path = normalize_windows_path(path);
    if normalized_path.is_empty() {
        return false;
    }
    trusted_roots.iter().any(|root| {
        let normalized_root = normalize_windows_str(root);
        if normalized_root.is_empty() {
            return false;
        }
        normalized_path == normalized_root
            || normalized_path
                .strip_prefix(&normalized_root)
                .is_some_and(|rest| rest.starts_with('\\'))
    })
}

fn windows_trusted_install_roots() -> Vec<String> {
    let mut roots = Vec::new();
    for var in ["ProgramFiles", "ProgramFiles(x86)"] {
        if let Ok(value) = std::env::var(var)
            && !value.trim().is_empty()
        {
            roots.push(value);
        }
    }
    if let Ok(system_root) = std::env::var("SystemRoot")
        && !system_root.trim().is_empty()
    {
        roots.push(format!("{system_root}\\System32"));
    }
    roots
}

fn normalize_windows_path(path: &Path) -> String {
    let resolved = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    normalize_windows_str(&resolved.to_string_lossy())
}

fn normalize_windows_str(raw: &str) -> String {
    let replaced = raw.trim().replace('/', "\\");
    let stripped = replaced
        .strip_prefix(r"\\?\")
        .unwrap_or(&replaced)
        .trim_end_matches('\\');
    if stripped
        .split('\\')
        .any(|segment| segment == "." || segment == "..")
    {
        return String::new();
    }
    stripped.to_ascii_lowercase()
}

/// Formats CLI arguments into a single Windows parameter string following
/// Microsoft `CommandLineToArgvW` quoting rules for `ShellExecuteExW`.
pub fn format_windows_command_line(args: &[String]) -> String {
    args.iter()
        .map(|arg| quote_windows_arg(arg))
        .collect::<Vec<_>>()
        .join(" ")
}

fn quote_windows_arg(arg: &str) -> String {
    if !arg.is_empty()
        && !arg
            .bytes()
            .any(|byte| matches!(byte, b' ' | b'\t' | b'\n' | b'\r' | b'"'))
    {
        return arg.to_owned();
    }
    let mut out = String::with_capacity(arg.len() + 2);
    out.push('"');
    let mut backslashes = 0usize;
    for ch in arg.chars() {
        match ch {
            '\\' => backslashes += 1,
            '"' => {
                for _ in 0..(backslashes * 2 + 1) {
                    out.push('\\');
                }
                out.push('"');
                backslashes = 0;
            }
            other => {
                for _ in 0..backslashes {
                    out.push('\\');
                }
                backslashes = 0;
                out.push(other);
            }
        }
    }
    for _ in 0..(backslashes * 2) {
        out.push('\\');
    }
    out.push('"');
    out
}

#[cfg(windows)]
pub mod windows_launcher {
    use std::time::Duration;

    use tokio::net::windows::named_pipe::NamedPipeClient;
    use windows_sys::Win32::Foundation::{CloseHandle, GetLastError, HANDLE, WAIT_OBJECT_0};
    use windows_sys::Win32::System::Threading::{
        GetProcessId, TerminateProcess, WaitForSingleObject,
    };
    use windows_sys::Win32::UI::Shell::{
        SEE_MASK_NOASYNC, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW, ShellExecuteExW,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::SW_HIDE;

    use super::{LaunchError, format_windows_command_line};
    use crate::client::{UiaWorkerChannel, UiaWorkerLaunchSpec, connect_named_pipe};

    /// Owned handle to a `dcc-cua-uia.exe` worker launched via `ShellExecuteExW`.
    ///
    /// Dropping `UiaWorkerProcess` terminates the worker if it has not already
    /// exited, ensuring no orphaned UIAccess worker survives a parent failure.
    pub struct UiaWorkerProcess {
        handle: HANDLE,
        worker_pid: u32,
        pipe_name: String,
        terminated: bool,
    }

    // SAFETY: Win32 process HANDLEs are process-global kernel handles safe to send across threads.
    unsafe impl Send for UiaWorkerProcess {}

    impl UiaWorkerProcess {
        /// Launches `dcc-cua-uia.exe` via `ShellExecuteExW` with `SW_HIDE` so
        /// Windows Application Information Service (AIS) can honor
        /// `uiAccess="true"` without flashing a console window on pre-24H2 Windows.
        pub fn launch_via_shell_execute(spec: &UiaWorkerLaunchSpec) -> Result<Self, LaunchError> {
            if !spec.executable.is_file() {
                return Err(LaunchError::MissingExecutable(spec.executable.clone()));
            }
            let verb: Vec<u16> = "open\0".encode_utf16().collect();
            let file: Vec<u16> = spec
                .executable
                .to_string_lossy()
                .encode_utf16()
                .chain(std::iter::once(0))
                .collect();
            let params_text = format_windows_command_line(&spec.cli_args());
            let params: Vec<u16> = params_text
                .encode_utf16()
                .chain(std::iter::once(0))
                .collect();

            let mut info: SHELLEXECUTEINFOW = unsafe { std::mem::zeroed() };
            info.cbSize = std::mem::size_of::<SHELLEXECUTEINFOW>() as u32;
            info.fMask = SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC;
            info.lpVerb = verb.as_ptr();
            info.lpFile = file.as_ptr();
            info.lpParameters = params.as_ptr();
            info.nShow = SW_HIDE;

            // SAFETY: All pointers in `info` point to NUL-terminated UTF-16 buffers alive for this call.
            let ok = unsafe { ShellExecuteExW(&mut info) };
            if ok == 0 {
                // SAFETY: Reading the thread-local last Win32 error immediately after a failed Win32 call.
                let code = unsafe { GetLastError() } as i32;
                return Err(LaunchError::ShellExecuteFailed(code));
            }
            if info.hProcess.is_null() {
                return Err(LaunchError::MissingProcessHandle);
            }
            // SAFETY: `info.hProcess` is a valid process handle owned by `Self`.
            let worker_pid = unsafe { GetProcessId(info.hProcess) };
            Ok(Self {
                handle: info.hProcess,
                worker_pid,
                pipe_name: spec.pipe_name.clone(),
                terminated: false,
            })
        }

        pub fn worker_pid(&self) -> u32 {
            self.worker_pid
        }

        pub fn pipe_name(&self) -> &str {
            &self.pipe_name
        }

        pub async fn connect(
            &self,
            timeout: Duration,
        ) -> std::io::Result<UiaWorkerChannel<NamedPipeClient>> {
            connect_named_pipe(&self.pipe_name, timeout).await
        }

        /// Requests a graceful shutdown over the named pipe and waits within
        /// one shared `timeout` deadline for process exit, falling back to
        /// `TerminateProcess` and confirming process signaling before returning.
        pub async fn shutdown_and_wait(mut self, timeout: Duration) -> Result<(), LaunchError> {
            let deadline = tokio::time::Instant::now() + timeout;
            let connect_budget = deadline.saturating_duration_since(tokio::time::Instant::now());
            if let Ok(mut channel) = connect_named_pipe(&self.pipe_name, connect_budget).await {
                let shutdown_budget =
                    deadline.saturating_duration_since(tokio::time::Instant::now());
                let _ = tokio::time::timeout(shutdown_budget, channel.shutdown()).await;
            }
            let wait_budget = deadline.saturating_duration_since(tokio::time::Instant::now());
            let wait_ms = u32::try_from(wait_budget.as_millis()).unwrap_or(u32::MAX - 1);
            // SAFETY: Waiting on a valid process handle owned by `self`.
            let wait = unsafe { WaitForSingleObject(self.handle, wait_ms) };
            if wait == WAIT_OBJECT_0 {
                self.terminated = true;
                return Ok(());
            }
            // SAFETY: Terminating an unresponsive child worker owned by `self`.
            let terminated_ok = unsafe { TerminateProcess(self.handle, 1) };
            if terminated_ok == 0 {
                // SAFETY: Re-checking liveness in case the process exited concurrently.
                let exited = unsafe { WaitForSingleObject(self.handle, 0) };
                if exited == WAIT_OBJECT_0 {
                    self.terminated = true;
                    return Ok(());
                }
                let code = unsafe { GetLastError() } as i32;
                return Err(LaunchError::TerminateFailed(code));
            }
            // SAFETY: Waiting up to 5 seconds to confirm forced termination completed.
            let confirm = unsafe { WaitForSingleObject(self.handle, 5_000) };
            if confirm != WAIT_OBJECT_0 {
                let code = unsafe { GetLastError() } as i32;
                return Err(LaunchError::TerminateFailed(code));
            }
            self.terminated = true;
            Ok(())
        }
    }

    impl Drop for UiaWorkerProcess {
        fn drop(&mut self) {
            if !self.handle.is_null() {
                if !self.terminated {
                    // SAFETY: Non-blocking liveness probe before terminating an unstopped child.
                    let wait = unsafe { WaitForSingleObject(self.handle, 0) };
                    if wait != WAIT_OBJECT_0 {
                        unsafe {
                            let _ = TerminateProcess(self.handle, 1);
                        }
                    }
                }
                // SAFETY: Closing the exclusively owned Win32 process handle.
                unsafe {
                    let _ = CloseHandle(self.handle);
                }
                self.handle = std::ptr::null_mut();
            }
        }
    }
}
