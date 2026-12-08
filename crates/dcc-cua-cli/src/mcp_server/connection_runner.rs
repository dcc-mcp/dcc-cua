use std::error::Error;

use serde_json::{Value, json};
use tokio::io::{AsyncBufRead, AsyncWrite, BufReader, BufWriter};

use super::super::connection_diagnostics::{
    CloseReason, ConnectionDiagnostics, RuntimeBuildIdentity,
};
use super::framing::Framing;
use super::transport::run_transport;
use super::{TaskAuthorizationServer, workflows};

pub(super) fn runtime_build() -> RuntimeBuildIdentity {
    RuntimeBuildIdentity {
        runtime_version: env!("CARGO_PKG_VERSION").to_owned(),
        source_revision: option_env!("CUA_BUILD_SOURCE_REVISION").map(str::to_owned),
        source_dirty: option_env!("CUA_BUILD_SOURCE_DIRTY").and_then(|value| value.parse().ok()),
        build_profile: option_env!("CUA_BUILD_PROFILE").map(str::to_owned),
        target: option_env!("CUA_BUILD_TARGET").map(str::to_owned),
    }
}

pub(crate) async fn run(
    diagnostics_dir: Option<std::path::PathBuf>,
    framing: Framing,
    host_route: crate::cli_args::HostRouteConfig,
) -> Result<(), Box<dyn Error>> {
    let mut server = TaskAuthorizationServer::automatic();
    server.host_route = host_route;
    server.workflows = workflows::startup_policy()?;
    server.diagnostics = Some(ConnectionDiagnostics::new(runtime_build(), diagnostics_dir));
    let mut input = BufReader::new(tokio::io::stdin());
    let mut output = BufWriter::new(tokio::io::stdout());

    let owner_exited = std::sync::Arc::new(tokio::sync::Notify::new());
    let _owner_watchdog = if std::env::var("DCC_CUA_DISABLE_OWNER_WATCHDOG")
        .map(|v| v.trim() == "1" || v.trim().eq_ignore_ascii_case("true"))
        .unwrap_or(false)
    {
        None
    } else {
        sidecarkit::current_parent_pid().map(|ppid| {
            let notify = std::sync::Arc::clone(&owner_exited);
            sidecarkit::OwnerWatchdog::watch_pid_with_callback(
                ppid,
                sidecarkit::ShutdownSignal::new(),
                std::time::Duration::from_millis(200),
                Some(Box::new(move |_| notify.notify_waiters())),
            )
        })
    };

    run_connection_with_owner_exit(server, &mut input, &mut output, framing, Some(owner_exited))
        .await
}

#[cfg(test)]
pub(super) async fn run_connection<R: AsyncBufRead + Unpin, W: AsyncWrite + Unpin>(
    server: TaskAuthorizationServer,
    input: &mut R,
    output: &mut W,
    framing: Framing,
) -> Result<(), Box<dyn Error>> {
    run_connection_with_owner_exit(server, input, output, framing, None).await
}

async fn run_connection_with_owner_exit<R: AsyncBufRead + Unpin, W: AsyncWrite + Unpin>(
    mut server: TaskAuthorizationServer,
    input: &mut R,
    output: &mut W,
    framing: Framing,
    owner_exited: Option<std::sync::Arc<tokio::sync::Notify>>,
) -> Result<(), Box<dyn Error>> {
    let mut reason = CloseReason::InputError;
    if framing == Framing::Terminal {
        server.initialize_client(&json!({"clientInfo": {
            "name": "dcc-cua-task-jsonl", "title": "DCC-CUA CLI", "version": env!("CARGO_PKG_VERSION")
        }}));
    }
    let mut exited_due_to_owner = false;
    let result = match owner_exited {
        Some(notify) => {
            tokio::select! {
                res = run_transport(&mut server, input, output, &mut reason, framing) => res,
                () = notify.notified() => {
                    reason = CloseReason::ProcessExited;
                    exited_due_to_owner = true;
                    Ok(())
                }
            }
        }
        None => run_transport(&mut server, input, output, &mut reason, framing).await,
    };
    server.update_diagnostics();
    if let Some(diagnostics) = server.diagnostics.as_mut() {
        diagnostics.close(reason);
    }
    let cleanup_failures = server.shutdown_tasks().await;
    let workflow_cleanup = server.workflows.stop_all();
    if let Some(diagnostics) = server.diagnostics.as_mut() {
        diagnostics.cleanup_finished(cleanup_failures.len());
    }
    server.proposals.clear();
    if exited_due_to_owner {
        // Exit explicitly so a blocked Windows `tokio::io::stdin()` reader thread
        // never keeps an orphaned `dcc-cua mcp-server` process alive.
        std::process::exit(0);
    }
    if cleanup_failures.is_empty() && workflow_cleanup["success"] != false {
        result
    } else {
        Err(std::io::Error::other(format!(
            "MCP shutdown cleanup failed: {}; transport: {}",
            Value::Array(cleanup_failures),
            result
                .err()
                .map(|error| error.to_string())
                .unwrap_or_else(|| "closed".into())
        ))
        .into())
    }
}

pub(crate) struct ScriptServerSession {
    server: TaskAuthorizationServer,
}

impl ScriptServerSession {
    pub(crate) fn new(
        diagnostics_dir: Option<std::path::PathBuf>,
        host_route: crate::cli_args::HostRouteConfig,
    ) -> Result<Self, Box<dyn Error>> {
        let mut server = TaskAuthorizationServer::automatic();
        server.host_route = host_route;
        server.workflows = workflows::startup_policy()?;
        server.diagnostics = Some(ConnectionDiagnostics::new(runtime_build(), diagnostics_dir));
        server.initialize_client(&json!({"clientInfo": {
            "name": "dcc-cua-task-script",
            "title": "DCC-CUA Task Script",
            "version": env!("CARGO_PKG_VERSION")
        }}));
        Ok(Self { server })
    }

    pub(crate) async fn call_tool(
        &mut self,
        name: &str,
        arguments: Value,
    ) -> Result<Value, String> {
        self.server
            .call_tool(json!({"name": name, "arguments": arguments}))
            .await
    }

    pub(crate) async fn shutdown(mut self) -> Vec<Value> {
        let cleanup_failures = self.server.shutdown_tasks().await;
        let _ = self.server.workflows.stop_all();
        self.server.proposals.clear();
        cleanup_failures
    }
}
