//! Optional installed companion for an authorized task. The companion CLI owns
//! daemon election and keepalive. CUA only waits for readiness at task open.
use super::{BuddyClient, Duration, connect};
use std::{env, path::PathBuf, process::Stdio};
use tokio::{process::Command, sync::Mutex, time::timeout};

static STARTING: Mutex<()> = Mutex::const_new(());
const START_BUDGET: Duration = Duration::from_secs(4);

fn flag(name: &str) -> bool {
    env::var(name).is_ok_and(|v| {
        matches!(
            v.trim().to_ascii_lowercase().as_str(),
            "1" | "true" | "yes" | "on"
        )
    })
}

pub(super) fn disabled() -> bool {
    flag("AGENT_BUDDY_DISABLE") || flag("DCC_BUDDY_DISABLE")
}

fn installed_cli(dirs: impl IntoIterator<Item = PathBuf>) -> Option<PathBuf> {
    // Resolve an absolute executable ourselves; Windows' bare-name lookup
    // would also search the current project directory.
    let dirs: Vec<_> = dirs.into_iter().filter(|dir| dir.is_absolute()).collect();
    for name in ["agent-buddy", "dcc-buddy"] {
        let name = format!("{name}{}", env::consts::EXE_SUFFIX);
        for dir in &dirs {
            let path = dir.join(&name);
            if path.is_file() {
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    if !path
                        .metadata()
                        .is_ok_and(|m| m.permissions().mode() & 0o111 != 0)
                    {
                        continue;
                    }
                }
                return Some(path);
            }
        }
    }
    None
}

async fn connect_for_task() -> BuddyClient {
    if disabled() || flag("AGENT_BUDDY_HEADLESS") || flag("DCC_BUDDY_HEADLESS") {
        return BuddyClient::noop();
    }
    #[cfg(target_os = "linux")]
    if ["DISPLAY", "WAYLAND_DISPLAY"]
        .iter()
        .all(|name| env::var_os(name).is_none_or(|v| v.is_empty()))
    {
        return BuddyClient::noop();
    }
    let path = env::var_os("PATH").unwrap_or_default();
    let sibling = env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(PathBuf::from));
    let Some(cli) = installed_cli(sibling.into_iter().chain(env::split_paths(&path))) else {
        return BuddyClient::noop();
    };
    timeout(START_BUDGET, async {
        let _guard = STARTING.lock().await;
        let existing = connect();
        if existing.is_connected() {
            return existing;
        }
        let mut cmd = Command::new(&cli);
        cmd.args(["ensure", "--json"]);
        // Both CLI generations understand this option, including a legacy CLI
        // running with only the canonical AGENT_BUDDY_ENDPOINT configured.
        if let Some(endpoint) = ["AGENT_BUDDY_ENDPOINT", "DCC_BUDDY_ENDPOINT"]
            .iter()
            .filter_map(|key| env::var(key).ok())
            .find(|s| !s.trim().is_empty())
        {
            cmd.args(["--endpoint", endpoint.trim()]);
        }
        cmd.current_dir(cli.parent().expect("installed CLI has a directory"))
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .kill_on_drop(true);
        #[cfg(windows)]
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
        let _ = cmd.status().await;
        connect()
    })
    .await
    .unwrap_or_else(|_| BuddyClient::noop())
}

pub(in crate::request_handler) async fn attach_open_window(
    connection: &mut crate::ConnectionSessions,
    session: &mut dcc_cua_core::ComputerUseSession,
    input: &dcc_cua_core::ComputerUseInputTarget,
    target: &serde_json::Value,
    task_authorized: bool,
) -> Result<bool, crate::HostError> {
    let was_connected = connection.buddy.is_connected();
    if task_authorized && connection.allow_buddy_reconnect && !was_connected {
        connection.buddy = connect_for_task().await;
        if connection.buddy.is_connected() {
            crate::request_handler::request_timing::replay_connected_sessions(connection).await;
        }
    }
    let client = &connection.buddy;
    let id = &connection.connection_id;
    if !client.is_connected() {
        super::clear_trusted_overlay_pid_if_disconnected(client, id);
        return Ok(false);
    }
    let registered = super::emit_window_session_start(
        client,
        id,
        &input.session_id,
        input.process_id,
        input.window_handle,
        &connection.agent_name,
        target,
    );
    if registered {
        if was_connected || session.delegate_upstream_cursor_marker().await.is_ok() {
            return Ok(true);
        }
        super::emit_session_end(client, id, &input.session_id);
    }
    if let Err(error) = session.restore_upstream_cursor_marker().await {
        let _ = session.stop().await;
        return Err(error.into());
    }
    Ok(false)
}

#[cfg(test)]
mod tests;
