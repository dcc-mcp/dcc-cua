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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CompanionMode {
    Native,
    Attach,
    Managed,
}

fn select_mode(disabled: bool, cursor: Option<&str>, endpoint: Option<&str>) -> CompanionMode {
    if disabled {
        return CompanionMode::Native;
    }
    match cursor.map(str::trim) {
        Some("buddy") => CompanionMode::Managed,
        None | Some("") if endpoint.is_some_and(|s| !s.trim().is_empty()) => CompanionMode::Attach,
        _ => CompanionMode::Native,
    }
}

fn pinned_endpoint() -> Option<String> {
    ["AGENT_BUDDY_ENDPOINT", "DCC_BUDDY_ENDPOINT"]
        .iter()
        .filter_map(|key| env::var(key).ok())
        .find(|s| !s.trim().is_empty())
}

fn mode() -> CompanionMode {
    select_mode(
        disabled(),
        env::var("DCC_CUA_WINDOW_CURSOR").ok().as_deref(),
        pinned_endpoint().as_deref(),
    )
}

pub(super) fn selected() -> bool {
    mode() != CompanionMode::Native
}

struct LegacySuppressionEnv<'a, E: sidecarkit::EnvSource>(&'a E);

impl<E: sidecarkit::EnvSource> sidecarkit::EnvSource for LegacySuppressionEnv<'_, E> {
    fn get(&self, key: &str) -> Option<String> {
        self.0.get(key).or_else(|| {
            let suffix = key.strip_prefix("AGENT_BUDDY_")?;
            matches!(suffix, "MODE" | "FORCE_SHOW" | "DISABLE" | "HEADLESS")
                .then(|| self.0.get(&format!("DCC_BUDDY_{suffix}")))
                .flatten()
        })
    }

    fn current_exe_str(&self) -> Option<String> {
        self.0.current_exe_str()
    }

    fn is_headless_os_session(&self) -> Option<String> {
        self.0.is_headless_os_session()
    }
}

fn suppressed_for_task_ui() -> bool {
    let report = sidecarkit::evaluate_suppression_with(
        Some("AGENT_BUDDY"),
        &LegacySuppressionEnv(&sidecarkit::ProcessEnv),
    );
    !report.allow_ui
}

fn parse_cli_version(stdout: &str) -> Option<(u64, u64, u64)> {
    let token = stdout.split_whitespace().last()?.trim_start_matches('v');
    let core = token.split(['-', '+']).next()?;
    let mut parts = core.split('.');
    let major = parts.next()?.parse::<u64>().ok()?;
    let minor = parts.next()?.parse::<u64>().ok()?;
    let patch = parts.next()?.parse::<u64>().ok()?;
    if parts.next().is_some() {
        return None;
    }
    Some((major, minor, patch))
}

fn should_upgrade_running_daemon(installed: Option<&str>, running: &str, takeover: bool) -> bool {
    if takeover {
        return true;
    }
    match (
        installed.and_then(parse_cli_version),
        parse_cli_version(running),
    ) {
        (Some(cand), Some(live)) => cand > live,
        _ => false,
    }
}

fn takeover_requested() -> bool {
    flag("AGENT_BUDDY_TAKEOVER") || flag("AGENT_BUDDY_DEV_TAKEOVER")
}

async fn query_installed_cli_version(cli: &std::path::Path) -> Option<String> {
    let mut cmd = Command::new(cli);
    cmd.arg("--version")
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    #[cfg(windows)]
    cmd.creation_flags(0x0800_0000);
    let out = cmd.output().await.ok()?;
    if !out.status.success() {
        return None;
    }
    let stdout = String::from_utf8_lossy(&out.stdout);
    let (maj, min, pat) = parse_cli_version(&stdout)?;
    Some(format!("{maj}.{min}.{pat}"))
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

fn installed_companion_cli() -> Option<PathBuf> {
    let mut dirs = Vec::new();
    if let Ok(executable) = env::current_exe()
        && let Some(directory) = executable.parent()
    {
        dirs.push(directory.to_path_buf());
    }
    #[cfg(windows)]
    if let Some(local) = env::var_os("LOCALAPPDATA") {
        dirs.push(PathBuf::from(local).join("dcc-mcp/bin"));
    }
    dirs.push(agent_buddy_protocol::resolve_runtime_dir().join("bin"));
    installed_cli(dirs)
}

fn reported_owner(json: &[u8], pinned: Option<&str>) -> Option<(String, u32)> {
    #[derive(serde::Deserialize)]
    struct Receipt {
        running: bool,
        endpoint: String,
        pid: u32,
    }
    let receipt: Receipt = serde_json::from_slice(json).ok()?;
    if !receipt.running || receipt.pid == 0 || pinned.is_some_and(|p| p != receipt.endpoint) {
        return None;
    }
    #[cfg(windows)]
    let local = receipt.endpoint.starts_with(r"\\.\pipe\");
    #[cfg(not(windows))]
    let local = std::path::Path::new(&receipt.endpoint).is_absolute();
    local.then_some((receipt.endpoint, receipt.pid))
}

async fn connect_for_task() -> BuddyClient {
    if mode() != CompanionMode::Managed
        || flag("AGENT_BUDDY_HEADLESS")
        || flag("DCC_BUDDY_HEADLESS")
        || suppressed_for_task_ui()
    {
        return BuddyClient::noop();
    }
    #[cfg(target_os = "linux")]
    if ["DISPLAY", "WAYLAND_DISPLAY"]
        .iter()
        .all(|name| env::var_os(name).is_none_or(|v| v.is_empty()))
    {
        return BuddyClient::noop();
    }
    timeout(START_BUDGET, async {
        let _guard = STARTING.lock().await;
        let existing = connect();
        let cli_opt = installed_companion_cli();
        if existing.is_connected() {
            let takeover = takeover_requested();
            let needs_upgrade = if let Some(ref cli) = cli_opt
                && let Some(pong) = existing.ping(Duration::from_millis(120))
            {
                let installed = query_installed_cli_version(cli).await;
                should_upgrade_running_daemon(installed.as_deref(), &pong.version, takeover)
            } else {
                false
            };
            if !needs_upgrade {
                return existing;
            }
        }
        let Some(cli) = cli_opt else {
            return if existing.is_connected() {
                existing
            } else {
                BuddyClient::noop()
            };
        };
        let mut cmd = Command::new(&cli);
        cmd.args(["ensure", "--json"]);
        // Both CLI generations understand this option, including a legacy CLI
        // running with only the canonical AGENT_BUDDY_ENDPOINT configured.
        let pinned = pinned_endpoint();
        let pinned = pinned.as_deref().map(str::trim);
        if let Some(endpoint) = pinned {
            cmd.args(["--endpoint", endpoint]);
        }
        cmd.current_dir(cli.parent().expect("installed CLI has a directory"))
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true);
        #[cfg(windows)]
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
        let result = cmd.output().await;
        let client = connect();
        if client.is_connected() {
            return client;
        }
        // Older owners on a custom endpoint may only be discoverable through ensure.
        let Some((endpoint, pid)) = result
            .ok()
            .filter(|r| r.status.success())
            .and_then(|r| reported_owner(&r.stdout, pinned))
        else {
            return BuddyClient::noop();
        };
        let owner = BuddyClient::try_connect_to(endpoint);
        if owner.is_connected()
            && owner.ping(Duration::from_millis(150)).is_some_and(|pong| {
                pong.pid == pid && pong.protocol_version == agent_buddy_protocol::PROTOCOL_VERSION
            })
        {
            owner
        } else {
            BuddyClient::noop()
        }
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
    context: Option<crate::AgentContext>,
) -> Result<(bool, Option<super::CliBuddySession>), crate::HostError> {
    if task_authorized && connection.allow_buddy_reconnect && !connection.buddy.is_connected() {
        connection.buddy = connect_for_task().await;
        if connection.buddy.is_connected() {
            crate::request_handler::request_timing::replay_connected_sessions(connection).await;
        }
    }
    let client = &connection.buddy;
    let id = &connection.connection_id;
    let mut actor = context.map(|context| {
        // A cloned BuddyClient shares its IPC stream. Each attachment needs its
        // own native connection so closing one task cannot release another.
        let client = client
            .endpoint()
            .map(BuddyClient::try_connect_to)
            .unwrap_or_else(BuddyClient::noop);
        super::CliBuddySession::with_context(client, context)
    });
    let registered = if let Some(actor) = actor.as_mut() {
        actor.start_window(Some(target), &connection.agent_name)
    } else {
        super::emit_window_session_start(
            client,
            id,
            &input.session_id,
            input.process_id,
            input.window_handle,
            &connection.agent_name,
            target,
        )
    };
    if registered {
        if session.delegate_upstream_cursor_marker().await.is_ok() {
            return Ok((true, actor));
        }
        if let Some(actor) = actor.as_mut() {
            actor.finish_inner();
        } else {
            super::emit_session_end(client, id, &input.session_id);
        }
    }
    if let Err(error) = session.restore_upstream_cursor_marker().await {
        let _ = session.stop().await;
        return Err(error.into());
    }
    Ok((false, actor))
}

#[cfg(test)]
mod tests;
