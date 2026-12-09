use rstest::rstest;
use serde_json::{Value, json};
use tokio::io::BufReader;

use super::*;

/// An owner-exit signal that fires before the waiter is created must still
/// end the connection cleanly, and shutdown must complete instead of the
/// process exiting mid-cleanup. Uses a duplex stream that never produces a
/// frame, so completion can only come from the owner-exit branch.
#[rstest]
#[tokio::test]
async fn owner_exit_finishes_transport_and_runs_ordered_shutdown() {
    let temporary = tempfile::tempdir().unwrap();
    // Canonicalize so the registry's symlink guard accepts the path: on macOS
    // the tempdir root lives under `/var`, a symlink to `/private/var`.
    // Do not pre-create `diagnostics_dir`: `ConnectionDiagnostics::new`
    // creates it with private `0o700` permissions on Unix as required by
    // `connection_diagnostics::registry::read_records`.
    let diagnostics_dir = temporary.path().canonicalize().unwrap().join("connections");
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
        run_connection_with_owner_exit(server, &mut input, &mut output, Framing::Mcp, Some(signal)),
    )
    .await
    .expect("owner exit must end the transport")
    .expect("cleanup must succeed");

    let record = serde_json::to_value(crate::connection_diagnostics::list_connections(Some(
        diagnostics_dir,
    )))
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
#[rstest]
#[tokio::test]
async fn owner_exit_during_rpc_lets_in_flight_response_finish_before_drain() {
    let temporary = tempfile::tempdir().unwrap();
    let diagnostics_dir = temporary.path().canonicalize().unwrap().join("connections");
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
        run_connection_with_owner_exit(server, &mut input, &mut output, Framing::Mcp, Some(signal)),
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
    let record = serde_json::to_value(crate::connection_diagnostics::list_connections(Some(
        diagnostics_dir,
    )))
    .unwrap();
    assert_eq!(record["connections"][0]["close_reason"], "process_exited");
}

/// A response write blocked on a stdout pipe with no reader must release on
/// owner exit, so ordered shutdown still runs and the connection is recorded
/// as process_exited instead of hanging forever.
#[rstest]
#[tokio::test]
async fn owner_exit_unblocks_a_stalled_response_write() {
    let temporary = tempfile::tempdir().unwrap();
    let diagnostics_dir = temporary.path().canonicalize().unwrap().join("connections");
    let mut server = TaskAuthorizationServer::automatic();
    server.diagnostics = Some(ConnectionDiagnostics::new(
        runtime_build(),
        Some(diagnostics_dir.clone()),
    ));

    let signal = sidecarkit::ShutdownSignal::new();
    // The reader delivers a ping and triggers owner exit while it is handled.
    let first = b"{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"ping\"}\n".to_vec();
    let input = SignalAfterFirstFrame {
        frame: Some(first),
        signal: signal.clone(),
    };
    let mut input = BufReader::new(input);
    // The writer blocks forever, modelling a readerless stdout pipe.
    let mut output = BlockedWrite;

    tokio::time::timeout(
        std::time::Duration::from_secs(2),
        run_connection_with_owner_exit(server, &mut input, &mut output, Framing::Mcp, Some(signal)),
    )
    .await
    .expect("owner exit must release the stalled write")
    .expect("cleanup must succeed");

    let record = serde_json::to_value(crate::connection_diagnostics::list_connections(Some(
        diagnostics_dir,
    )))
    .unwrap();
    assert_eq!(record["connections"][0]["close_reason"], "process_exited");
    assert_eq!(
        record["connections"][0]["shutdown"]["cleanup_status"],
        "completed"
    );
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

/// Async writer that never completes, modelling a stdout pipe whose read end
/// is open but not drained.
struct BlockedWrite;

impl tokio::io::AsyncWrite for BlockedWrite {
    fn poll_write(
        self: std::pin::Pin<&mut Self>,
        _cx: &mut std::task::Context<'_>,
        _buf: &[u8],
    ) -> std::task::Poll<std::io::Result<usize>> {
        std::task::Poll::Pending
    }

    fn poll_flush(
        self: std::pin::Pin<&mut Self>,
        _cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<std::io::Result<()>> {
        std::task::Poll::Pending
    }

    fn poll_shutdown(
        self: std::pin::Pin<&mut Self>,
        _cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<std::io::Result<()>> {
        std::task::Poll::Ready(Ok(()))
    }
}
