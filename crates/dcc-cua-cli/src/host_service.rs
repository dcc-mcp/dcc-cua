//! Cross-platform logon auto-start management for the Resident Host.
//!
//! `dcc-cua host-install` registers the current `dcc-cua` executable to run
//! `host --keep-awake` in the user's interactive logon session so sandboxed
//! agents (`WinSta0\exebox-*`, WSL, Codex CLI, IDE terminals) can always reach
//! the Resident Host named pipe / socket without manual startup.

use crate::cli_args::{flag_value, has_flag};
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

#[cfg(any(target_os = "windows", test))]
pub(crate) fn build_windows_schtasks_create_args(
    exe: &Path,
    endpoint: Option<&str>,
) -> Vec<String> {
    let mut tr = format!("\"{}\" host --keep-awake", exe.display());
    if let Some(ep) = endpoint {
        tr.push_str(&format!(" --endpoint \"{}\"", ep));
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

pub(crate) fn install(flags: &[String]) -> Result<Value, Box<dyn Error>> {
    let exe = std::env::current_exe()?;
    let endpoint = flag_value(flags, "--endpoint");
    let start_now = !has_flag(flags, "--no-start");

    #[cfg(target_os = "windows")]
    {
        let args = build_windows_schtasks_create_args(&exe, endpoint.as_deref());
        let output = Command::new("schtasks").args(&args).output()?;
        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            let stdout = String::from_utf8_lossy(&output.stdout);
            return Err(format!(
                "schtasks /Create failed ({}): {} {}",
                output.status,
                stdout.trim(),
                stderr.trim()
            )
            .into());
        }
        let mut started = false;
        if start_now {
            let run_out = Command::new("schtasks")
                .args(["/Run", "/TN", WINDOWS_TASK_NAME])
                .output()?;
            started = run_out.status.success();
        }
        Ok(json!({
            "type": "host_service_installed",
            "platform": "windows",
            "backend": "schtasks",
            "service_name": WINDOWS_TASK_NAME,
            "executable": exe.display().to_string(),
            "endpoint": endpoint,
            "started": started,
        }))
    }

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
            let _ = Command::new("launchctl")
                .args(["unload", &plist_path.display().to_string()])
                .output();
            let load = Command::new("launchctl")
                .args(["load", "-w", &plist_path.display().to_string()])
                .output()?;
            started = load.status.success();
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
        std::fs::write(&unit_path, build_linux_systemd_unit(&exe, endpoint.as_deref()))?;
        let _ = Command::new("systemctl")
            .args(["--user", "daemon-reload"])
            .output();
        let mut started = false;
        if start_now {
            let enable = Command::new("systemctl")
                .args(["--user", "enable", "--now", LINUX_SYSTEMD_UNIT])
                .output()?;
            started = enable.status.success();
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
        let _ = Command::new("schtasks")
            .args(["/End", "/TN", WINDOWS_TASK_NAME])
            .output();
        let output = Command::new("schtasks")
            .args(["/Delete", "/TN", WINDOWS_TASK_NAME, "/F"])
            .output()?;
        Ok(json!({
            "type": "host_service_uninstalled",
            "platform": "windows",
            "service_name": WINDOWS_TASK_NAME,
            "removed": output.status.success(),
        }))
    }

    #[cfg(target_os = "macos")]
    {
        let home = std::env::var("HOME")?;
        let plist_path =
            Path::new(&home).join(format!("Library/LaunchAgents/{MACOS_LAUNCH_AGENT_LABEL}.plist"));
        let _ = Command::new("launchctl")
            .args(["unload", "-w", &plist_path.display().to_string()])
            .output();
        let removed = if plist_path.exists() {
            std::fs::remove_file(&plist_path)?;
            true
        } else {
            false
        };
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
        let _ = Command::new("systemctl")
            .args(["--user", "disable", "--now", LINUX_SYSTEMD_UNIT])
            .output();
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn windows_schtasks_args_include_onlogon_and_keep_awake() {
        let exe = PathBuf::from(r"C:\Program Files\dcc-cua\dcc-cua.exe");
        let args = build_windows_schtasks_create_args(&exe, None);
        assert!(args.contains(&"ONLOGON".to_string()));
        assert!(args.contains(&WINDOWS_TASK_NAME.to_string()));
        let tr = args.iter().find(|arg| arg.contains("host --keep-awake"));
        assert!(tr.is_some());
    }

    #[test]
    fn macos_plist_and_linux_unit_contain_keep_awake_and_endpoint() {
        let exe = PathBuf::from("/usr/local/bin/dcc-cua");
        let plist = build_macos_launch_agent_plist(&exe, Some("/tmp/cua.sock"));
        assert!(plist.contains(MACOS_LAUNCH_AGENT_LABEL));
        assert!(plist.contains("--keep-awake"));
        assert!(plist.contains("/tmp/cua.sock"));

        let unit = build_linux_systemd_unit(&exe, Some("/tmp/cua.sock"));
        assert!(unit.contains("ExecStart=\"/usr/local/bin/dcc-cua\" host --keep-awake --endpoint \"/tmp/cua.sock\""));
        assert!(unit.contains("Restart=on-failure"));
        assert!(!LINUX_SYSTEMD_UNIT.is_empty());
    }
}
