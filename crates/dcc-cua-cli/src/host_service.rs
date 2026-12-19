//! Cross-platform logon auto-start management for the Resident Host.
//!
//! `dcc-cua host-install` registers the current `dcc-cua` executable to run
//! `host --keep-awake` in the user's interactive logon session so sandboxed
//! agents (`WinSta0\exebox-*`, WSL, Codex CLI, IDE terminals) can always reach
//! the Resident Host named pipe / socket without manual startup.

use crate::cli_args::has_flag;
use serde_json::{Value, json};
use std::error::Error;
use std::path::Path;
use std::process::Command;

#[cfg(any(target_os = "windows", test))]
pub(crate) const WINDOWS_TASK_NAME: &str = "DccCuaResidentHost";
#[cfg(any(target_os = "macos", test))]
pub(crate) const MACOS_LAUNCH_AGENT_LABEL: &str = "com.dcc-mcp.dcc-cua-host";
#[cfg(any(target_os = "linux", test))]
pub(crate) const LINUX_SYSTEMD_UNIT: &str = "dcc-cua-host.service";

/// Build a persistent task from the installed entry point and original host-install
/// flags. An updater must pass the destination captured before self-replacement,
/// never the worker's current_exe or the endpoint used to probe the old host.
#[cfg(any(target_os = "windows", test))]
pub(crate) struct WindowsRegistration<'a> {
    executable: &'a Path,
    endpoint: Option<String>,
    start_now: bool,
}

#[cfg(any(target_os = "windows", test))]
impl<'a> WindowsRegistration<'a> {
    pub(crate) fn from_install_flags(
        installed_exe: &'a Path,
        flags: &[String],
    ) -> Result<Self, String> {
        // A renamed updater (e.g. dcc-cua-next.exe) may disappear after handoff.
        // Never guess a sibling executable or silently switch installations.
        if !installed_exe.is_absolute()
            || !installed_exe
                .file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.eq_ignore_ascii_case("dcc-cua.exe"))
        {
            return Err(
                "host-install requires the absolute path of the installed dcc-cua.exe".into(),
            );
        }
        let mut endpoints = crate::cli_args::checked_flag_values(flags, "--endpoint")?;
        if endpoints.len() > 1 {
            return Err("--endpoint must be supplied at most once".into());
        }
        // Only an explicit override survives logon. Even a session-shaped pipe
        // can be deliberate, so never infer provenance from the pipe name.
        let endpoint = endpoints.pop();
        if let Some(value) = &endpoint
            && (value.trim().is_empty() || value.contains(['"', '\r', '\n']))
        {
            return Err("invalid --endpoint for a Windows scheduled task".into());
        }
        Ok(Self {
            executable: installed_exe,
            endpoint,
            start_now: !has_flag(flags, "--no-start"),
        })
    }

    pub(crate) fn run_args(&self) -> Option<[&'static str; 3]> {
        self.start_now.then_some(["/Run", "/TN", WINDOWS_TASK_NAME])
    }

    pub(crate) fn create_args(&self) -> Vec<String> {
        let mut tr = format!("\"{}\" host --keep-awake", self.executable.display());
        if let Some(ep) = &self.endpoint {
            tr.push_str(&format!(" --endpoint \"{ep}\""));
        }
        vec![
            "/Create".into(),
            "/SC".into(),
            "ONLOGON".into(),
            "/TN".into(),
            WINDOWS_TASK_NAME.into(),
            "/TR".into(),
            tr,
            "/F".into(),
        ]
    }
}

#[cfg(any(target_os = "macos", test))]
pub(crate) fn build_macos_launch_agent_plist(exe: &Path, endpoint: Option<&str>) -> String {
    let mut args = vec![
        exe.display().to_string(),
        "host".to_string(),
        "--keep-awake".to_string(),
    ];
    if let Some(ep) = endpoint {
        args.push("--endpoint".to_string());
        args.push(ep.to_string());
    }
    let program_args = args
        .iter()
        .map(|arg| format!("    <string>{}</string>", xml_escape(arg)))
        .collect::<Vec<_>>()
        .join("\n");
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>Label</key>
  <string>{MACOS_LAUNCH_AGENT_LABEL}</string>
  <key>ProgramArguments</key>
  <array>
{program_args}
  </array>
  <key>RunAtLoad</key>
  <true/>
  <key>KeepAlive</key>
  <true/>
</dict>
</plist>
"#
    )
}

#[cfg(any(target_os = "linux", test))]
pub(crate) fn build_linux_systemd_unit(exe: &Path, endpoint: Option<&str>) -> String {
    let mut exec_start = format!("\"{}\" host --keep-awake", exe.display());
    if let Some(ep) = endpoint {
        exec_start.push_str(&format!(" --endpoint \"{}\"", ep));
    }
    format!(
        "[Unit]\nDescription=DCC-CUA Resident Host\nAfter=graphical-session.target\n\n[Service]\nType=simple\nExecStart={exec_start}\nRestart=on-failure\nRestartSec=3\n\n[Install]\nWantedBy=default.target\n"
    )
}

#[cfg(any(target_os = "macos", test))]
fn xml_escape(input: &str) -> String {
    input
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

fn format_command_failure(context: &str, output: &std::process::Output) -> String {
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    format!(
        "{context} failed ({}): {} {}",
        output.status,
        stdout.trim(),
        stderr.trim()
    )
}

pub(crate) fn is_ignorable_teardown_error(stdout: &str, stderr: &str) -> bool {
    let combined = format!("{stdout} {stderr}").to_ascii_lowercase();
    [
        "not loaded",
        "does not exist",
        "cannot find",
        "no such file",
        "not found",
        "not currently running",
        "could not find specified service",
        "not running",
        "unit file",
    ]
    .iter()
    .any(|needle| combined.contains(needle))
}

#[cfg(target_os = "windows")]
impl WindowsRegistration<'_> {
    pub(crate) fn register(self) -> std::io::Result<Value> {
        let output = Command::new("schtasks").args(self.create_args()).output()?;
        if !output.status.success() {
            return Err(std::io::Error::other(format_command_failure(
                "schtasks /Create",
                &output,
            )));
        }
        if let Some(args) = self.run_args() {
            let run_out = Command::new("schtasks").args(args).output()?;
            if !run_out.status.success() {
                return Err(std::io::Error::other(format!(
                    "{} (scheduled task {WINDOWS_TASK_NAME} was registered)",
                    format_command_failure("schtasks /Run", &run_out)
                )));
            }
        }
        Ok(json!({
            "type": "host_service_installed",
            "platform": "windows",
            "backend": "schtasks",
            "service_name": WINDOWS_TASK_NAME,
            "executable": self.executable.display().to_string(),
            "endpoint": self.endpoint,
            "started": self.start_now,
        }))
    }
}

#[cfg(target_os = "windows")]
pub(crate) fn install(flags: &[String]) -> Result<Value, Box<dyn Error>> {
    let exe = std::env::current_exe()?;
    Ok(WindowsRegistration::from_install_flags(&exe, flags)?.register()?)
}

#[cfg(not(target_os = "windows"))]
pub(crate) fn install(flags: &[String]) -> Result<Value, Box<dyn Error>> {
    let exe = std::env::current_exe()?;
    let endpoint = crate::cli_args::flag_value(flags, "--endpoint");
    let start_now = !has_flag(flags, "--no-start");

    #[cfg(target_os = "macos")]
    {
        let home = std::env::var("HOME")?;
        let agents_dir = Path::new(&home).join("Library/LaunchAgents");
        std::fs::create_dir_all(&agents_dir)?;
        let plist_path = agents_dir.join(format!("{MACOS_LAUNCH_AGENT_LABEL}.plist"));
        let plist = build_macos_launch_agent_plist(&exe, endpoint.as_deref());
        std::fs::write(&plist_path, plist)?;
        let mut started = false;
        if start_now {
            let unload = Command::new("launchctl")
                .args(["unload", &plist_path.display().to_string()])
                .output()?;
            if !unload.status.success() {
                let stdout = String::from_utf8_lossy(&unload.stdout);
                let stderr = String::from_utf8_lossy(&unload.stderr);
                if !is_ignorable_teardown_error(&stdout, &stderr) {
                    return Err(format!(
                        "{} (plist written to {})",
                        format_command_failure("launchctl unload", &unload),
                        plist_path.display()
                    )
                    .into());
                }
            }
            let load = Command::new("launchctl")
                .args(["load", "-w", &plist_path.display().to_string()])
                .output()?;
            if !load.status.success() {
                return Err(format!(
                    "{} (plist written to {})",
                    format_command_failure("launchctl load -w", &load),
                    plist_path.display()
                )
                .into());
            }
            started = true;
        }
        Ok(json!({
            "type": "host_service_installed",
            "platform": "macos",
            "backend": "launchd",
            "service_name": MACOS_LAUNCH_AGENT_LABEL,
            "plist_path": plist_path.display().to_string(),
            "executable": exe.display().to_string(),
            "endpoint": endpoint,
            "started": started,
        }))
    }

    #[cfg(target_os = "linux")]
    {
        let home = std::env::var("HOME")?;
        let unit_dir = Path::new(&home).join(".config/systemd/user");
        std::fs::create_dir_all(&unit_dir)?;
        let unit_path = unit_dir.join(LINUX_SYSTEMD_UNIT);
        std::fs::write(
            &unit_path,
            build_linux_systemd_unit(&exe, endpoint.as_deref()),
        )?;
        let reload = Command::new("systemctl")
            .args(["--user", "daemon-reload"])
            .output()?;
        if !reload.status.success() {
            return Err(format!(
                "{} (unit written to {})",
                format_command_failure("systemctl --user daemon-reload", &reload),
                unit_path.display()
            )
            .into());
        }
        let enable = Command::new("systemctl")
            .args(["--user", "enable", LINUX_SYSTEMD_UNIT])
            .output()?;
        if !enable.status.success() {
            return Err(format!(
                "{} (unit written to {})",
                format_command_failure("systemctl --user enable", &enable),
                unit_path.display()
            )
            .into());
        }
        let mut started = false;
        if start_now {
            let restart = Command::new("systemctl")
                .args(["--user", "restart", LINUX_SYSTEMD_UNIT])
                .output()?;
            if !restart.status.success() {
                return Err(format!(
                    "{} (unit enabled at {})",
                    format_command_failure("systemctl --user restart", &restart),
                    unit_path.display()
                )
                .into());
            }
            started = true;
        }
        Ok(json!({
            "type": "host_service_installed",
            "platform": "linux",
            "backend": "systemd_user",
            "service_name": LINUX_SYSTEMD_UNIT,
            "unit_path": unit_path.display().to_string(),
            "executable": exe.display().to_string(),
            "endpoint": endpoint,
            "started": started,
        }))
    }
}

pub(crate) fn uninstall() -> Result<Value, Box<dyn Error>> {
    #[cfg(target_os = "windows")]
    {
        let end = Command::new("schtasks")
            .args(["/End", "/TN", WINDOWS_TASK_NAME])
            .output()?;
        if !end.status.success() {
            let stdout = String::from_utf8_lossy(&end.stdout);
            let stderr = String::from_utf8_lossy(&end.stderr);
            if !is_ignorable_teardown_error(&stdout, &stderr) {
                return Err(format_command_failure("schtasks /End", &end).into());
            }
        }
        let output = Command::new("schtasks")
            .args(["/Delete", "/TN", WINDOWS_TASK_NAME, "/F"])
            .output()?;
        let removed = if output.status.success() {
            true
        } else {
            let stdout = String::from_utf8_lossy(&output.stdout);
            let stderr = String::from_utf8_lossy(&output.stderr);
            if is_ignorable_teardown_error(&stdout, &stderr) {
                false
            } else {
                return Err(format_command_failure("schtasks /Delete", &output).into());
            }
        };
        Ok(json!({
            "type": "host_service_uninstalled",
            "platform": "windows",
            "service_name": WINDOWS_TASK_NAME,
            "removed": removed,
        }))
    }

    #[cfg(target_os = "macos")]
    {
        let home = std::env::var("HOME")?;
        let plist_path = Path::new(&home).join(format!(
            "Library/LaunchAgents/{MACOS_LAUNCH_AGENT_LABEL}.plist"
        ));
        if plist_path.exists() {
            let unload = Command::new("launchctl")
                .args(["unload", "-w", &plist_path.display().to_string()])
                .output()?;
            if !unload.status.success() {
                let stdout = String::from_utf8_lossy(&unload.stdout);
                let stderr = String::from_utf8_lossy(&unload.stderr);
                if !is_ignorable_teardown_error(&stdout, &stderr) {
                    return Err(format_command_failure("launchctl unload -w", &unload).into());
                }
            }
            std::fs::remove_file(&plist_path)?;
        }
        let removed = !plist_path.exists();
        Ok(json!({
            "type": "host_service_uninstalled",
            "platform": "macos",
            "service_name": MACOS_LAUNCH_AGENT_LABEL,
            "removed": removed,
        }))
    }

    #[cfg(target_os = "linux")]
    {
        let home = std::env::var("HOME")?;
        let unit_path = Path::new(&home)
            .join(".config/systemd/user")
            .join(LINUX_SYSTEMD_UNIT);
        let disable = Command::new("systemctl")
            .args(["--user", "disable", "--now", LINUX_SYSTEMD_UNIT])
            .output()?;
        if !disable.status.success() {
            let stdout = String::from_utf8_lossy(&disable.stdout);
            let stderr = String::from_utf8_lossy(&disable.stderr);
            if !is_ignorable_teardown_error(&stdout, &stderr) {
                return Err(
                    format_command_failure("systemctl --user disable --now", &disable).into(),
                );
            }
        }
        let removed = if unit_path.exists() {
            std::fs::remove_file(&unit_path)?;
            true
        } else {
            false
        };
        let _ = Command::new("systemctl")
            .args(["--user", "daemon-reload"])
            .output();
        Ok(json!({
            "type": "host_service_uninstalled",
            "platform": "linux",
            "service_name": LINUX_SYSTEMD_UNIT,
            "removed": removed,
        }))
    }
}
