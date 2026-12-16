use std::error::Error;

use serde_json::{Value, json};
use tokio::io::{AsyncBufRead, AsyncWrite, BufReader, BufWriter};

use super::super::connection_diagnostics::{
    CloseReason, ConnectionDiagnostics, RuntimeBuildIdentity,
};
use super::framing::Framing;
use super::stdin_reader::StdinReader;
use super::stdout_writer::StdoutWriter;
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
    // Protect the transport before any task can launch a long-lived helper.
    crate::stdio_inheritance::protect(crate::stdio_inheritance::Handles::Pipes)?;
    let mut server = TaskAuthorizationServer::automatic();
    server.host_route = host_route;
    server.workflows = workflows::startup_policy()?;
    server.diagnostics = Some(ConnectionDiagnostics::new(runtime_build(), diagnostics_dir));
    // Read stdin on a detached thread: Tokio's `io::stdin()` blocks a runtime
    // worker that cannot be cancelled, so a held-open pipe would keep the process
    // alive after the owner exits and ordered cleanup has finished.
    let mut input = BufReader::new(StdinReader::spawn());
    // Write stdout on a detached thread: a readerless stdout pipe can block a
    // runtime worker forever, preventing ordered shutdown after the owner
    // exits. The async adapter makes each write cancellable by owner exit.
    let mut output = BufWriter::new(StdoutWriter::spawn());
    // Keep the watch handle alive until connection shutdown completes. The
    // transport drains in-flight work when the signal fires instead of
    // cancelling the RPC mid-rollback.
    let parent = sidecarkit::watch_parent("DCC_CUA");
    run_connection_with_owner_exit(
        server,
        &mut input,
        &mut output,
        framing,
        Some(parent.signal()),
    )
    .await
}

#[allow(dead_code)]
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
    owner_signal: Option<sidecarkit::ShutdownSignal>,
) -> Result<(), Box<dyn Error>> {
    #[cfg(windows)]
    {
        server.owner_exit = owner_signal.clone();
    }
    let mut reason = CloseReason::InputError;
    if framing == Framing::Terminal {
        server.source = super::coordination::Source::Jsonl;
        server.initialize_client(&json!({"clientInfo": {
            "name": "dcc-cua-task-jsonl", "title": "DCC-CUA CLI", "version": env!("CARGO_PKG_VERSION")
        }}));
    }
    // The owner signal only interrupts the transport's next frame read. An
    // in-flight `handle_rpc` runs to completion and its response is written
    // before the drain; ordered shutdown (task revoke, owned-host session stop
    // and acknowledgement) then runs in full before this function returns.
    let result = run_transport(
        &mut server,
        input,
        output,
        &mut reason,
        framing,
        owner_signal.as_ref(),
    )
    .await;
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
        server.source = super::coordination::Source::Script;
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

    pub(crate) fn checked_window(
        &mut self,
        pid: u32,
        hwnd: u64,
        steps: usize,
        elapsed_us: u64,
        waited: bool,
    ) {
        self.server.source = super::coordination::Source::Checked {
            pid,
            hwnd,
            steps,
            elapsed_us,
            waited,
        };
    }

    pub(crate) fn checked_outcome(&mut self, result: &Value) {
        for p in self.server.proposals.values_mut().filter(|p| !p.revoked) {
            p.trace.checked_outcome(result);
        }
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

#[cfg(test)]
mod tests;
