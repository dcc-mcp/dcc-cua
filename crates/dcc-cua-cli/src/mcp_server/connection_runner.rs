use std::error::Error;

use serde_json::{Value, json};
use tokio::io::{AsyncBufRead, AsyncWrite, BufReader, BufWriter};

use super::super::connection_diagnostics::{
    CloseReason, ConnectionDiagnostics, RuntimeBuildIdentity,
};
use super::framing::Framing;
use super::stdin_reader::StdinReader;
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
    // Read stdin on a detached thread: Tokio's `io::stdin()` blocks a runtime
    // worker that cannot be cancelled, so a held-open pipe would keep the process
    // alive after the owner exits and ordered cleanup has finished.
    let mut input = BufReader::new(StdinReader::spawn());
    let mut output = BufWriter::new(tokio::io::stdout());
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
    owner_signal: Option<sidecarkit::ShutdownSignal>,
) -> Result<(), Box<dyn Error>> {
    let mut reason = CloseReason::InputError;
    if framing == Framing::Terminal {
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

#[cfg(test)]
mod tests {
    use super::*;

    /// An owner-exit signal that fires before the waiter is created must still
    /// end the connection cleanly, and shutdown must complete instead of the
    /// process exiting mid-cleanup. Uses a duplex stream that never produces a
    /// frame, so completion can only come from the owner-exit branch.
    #[tokio::test]
    async fn owner_exit_finishes_transport_and_runs_ordered_shutdown() {
        let temporary = tempfile::tempdir().unwrap();
        let diagnostics_dir = temporary.path().join("connections");
        std::fs::create_dir_all(&diagnostics_dir).unwrap();
        let mut server = TaskAuthorizationServer::automatic();
        server.diagnostics = Some(ConnectionDiagnostics::new(
            runtime_build(),
            Some(diagnostics_dir.clone()),
        ));

        // Trigger before creating the connection: an early notification must
        // be observed by the waker-based shutdown signal at the first read.
        let signal = sidecarkit::ShutdownSignal::new();
        signal.trigger(sidecarkit::identity::ShutdownReason::AdminStop);

        let (_client, stream) = tokio::io::duplex(64);
        let mut input = BufReader::new(stream);
        let mut output = Vec::new();
        tokio::time::timeout(
            std::time::Duration::from_secs(2),
            run_connection_with_owner_exit(
                server,
                &mut input,
                &mut output,
                Framing::Mcp,
                Some(signal),
            ),
        )
        .await
        .expect("owner exit must end the transport")
        .expect("cleanup must succeed");

        let record = serde_json::to_value(
            crate::connection_diagnostics::list_connections(Some(diagnostics_dir)),
        )
        .unwrap();
        let record = record["connections"][0].clone();
        assert_eq!(record["close_reason"], "process_exited");
        assert_eq!(record["shutdown"]["cleanup_status"], "completed");
        assert_eq!(record["tasks"]["active"], 0);
    }

    /// The owner may exit while an RPC is being handled. The in-flight request
    /// must finish and write its response before the transport drains; only
    /// then is ordered shutdown allowed to run. A cancelled `handle_rpc` would
    /// lose the acknowledgement (e.g. a browser session rollback).
    #[tokio::test]
    async fn owner_exit_during_rpc_lets_in_flight_response_finish_before_drain() {
        let temporary = tempfile::tempdir().unwrap();
        let diagnostics_dir = temporary.path().join("connections");
        std::fs::create_dir_all(&diagnostics_dir).unwrap();
        let mut server = TaskAuthorizationServer::automatic();
        server.diagnostics = Some(ConnectionDiagnostics::new(
            runtime_build(),
            Some(diagnostics_dir.clone()),
        ));

        let signal = sidecarkit::ShutdownSignal::new();
        // Deliver one ping frame and immediately simulate the owner exiting,
        // as if it died while the handler runs. The connection must still emit
        // the ping response before it drains.
        let first = b"{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"ping\"}\n".to_vec();
        let input = SignalAfterFirstFrame {
            frame: Some(first),
            signal: signal.clone(),
        };
        let mut input = BufReader::new(input);
        let mut output = Vec::new();
        tokio::time::timeout(
            std::time::Duration::from_secs(2),
            run_connection_with_owner_exit(
                server,
                &mut input,
                &mut output,
                Framing::Mcp,
                Some(signal),
            ),
        )
        .await
        .expect("owner exit must end the transport")
        .expect("cleanup must succeed");

        let responses: Vec<Value> = std::str::from_utf8(&output)
            .unwrap()
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect();
        assert_eq!(responses.len(), 1, "in-flight response must be written");
        assert_eq!(responses[0]["id"], 1);
        assert_eq!(responses[0]["result"], json!({}));
        let record = serde_json::to_value(
            crate::connection_diagnostics::list_connections(Some(diagnostics_dir)),
        )
        .unwrap();
        assert_eq!(record["connections"][0]["close_reason"], "process_exited");
    }

    /// Async reader that yields one frame and triggers the owner-exit signal
    /// at that moment, modelling an owner that dies while the frame is handled.
    struct SignalAfterFirstFrame {
        frame: Option<Vec<u8>>,
        signal: sidecarkit::ShutdownSignal,
    }

    impl tokio::io::AsyncRead for SignalAfterFirstFrame {
        fn poll_read(
            mut self: std::pin::Pin<&mut Self>,
            _cx: &mut std::task::Context<'_>,
            buf: &mut tokio::io::ReadBuf<'_>,
        ) -> std::task::Poll<std::io::Result<()>> {
            if let Some(frame) = self.frame.take() {
                buf.put_slice(&frame);
                self.signal
                    .trigger(sidecarkit::identity::ShutdownReason::AdminStop);
            }
            std::task::Poll::Ready(Ok(()))
        }
    }
}
