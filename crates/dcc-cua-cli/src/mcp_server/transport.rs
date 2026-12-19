//! Bounded JSON-RPC byte transport; task cleanup remains owned by the connection.
use std::error::Error;
use std::io;
use std::time::Instant;

use serde_json::Value;
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncReadExt, AsyncWrite, AsyncWriteExt};

use super::{CloseReason, Framing, TaskAuthorizationServer, rpc_error};

async fn read_frame<R: AsyncBufRead + Unpin>(
    input: &mut R,
    line: &mut Vec<u8>,
) -> io::Result<usize> {
    (&mut *input)
        .take(dcc_cua_protocol::MAX_JSON_FRAME_BYTES as u64 + 1)
        .read_until(b'\n', line)
        .await
}

/// Reserve the image bytes plus room for the envelope. Otherwise appending
/// the closing quote after a large base64 fragment can double the allocation.
/// Keep serde_json responsible for escaping every field, including image data.
pub(super) fn response_line(response: &Value) -> String {
    use std::fmt::Write as _;

    let image_bytes: usize = response["result"]["content"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|block| block["type"] == "image")
        .filter_map(|block| block["data"].as_str())
        .map(str::len)
        .sum();
    let mut line = String::with_capacity(if image_bytes == 0 {
        0
    } else {
        image_bytes + 16 * 1024
    });
    writeln!(line, "{response}").expect("formatting JSON into a String cannot fail");
    line
}

/// Writes one framed response. A stdout pipe with no reader can block forever;
/// the owner-exit signal releases that block so ordered cleanup still runs.
/// The write branch is polled first so a response that can be written right
/// away is never dropped, even when the owner exited while its handler ran.
/// Returns `false` when the owner signal aborted the write.
async fn write_response<W: AsyncWrite + Unpin>(
    output: &mut W,
    encoded: &str,
    owner_signal: Option<&sidecarkit::ShutdownSignal>,
) -> io::Result<bool> {
    let write = async {
        output.write_all(encoded.as_bytes()).await?;
        output.flush().await
    };
    match owner_signal {
        Some(signal) => {
            tokio::select! {
                biased;
                result = write => { result?; Ok(true) }
                _ = signal.wait() => { Ok(false) }
            }
        }
        None => {
            write.await?;
            Ok(true)
        }
    }
}

/// Writes one response while publishing whether the write is still pending.
/// A readerless stdout pipe leaves the write awaiting the detached writer's
/// ack; the diagnostics flag makes that state observable to a process-level
/// test without a fixed sleep.
async fn write_response_tracked<W: AsyncWrite + Unpin>(
    server: &mut TaskAuthorizationServer,
    output: &mut W,
    encoded: &str,
    response: &Value,
    owner_signal: Option<&sidecarkit::ShutdownSignal>,
) -> io::Result<bool> {
    if let Some(diagnostics) = server.diagnostics.as_mut() {
        diagnostics.set_write_pending(true);
    }
    let result = write_response(output, encoded, owner_signal).await;
    if let Some(diagnostics) = server.diagnostics.as_mut() {
        diagnostics.set_write_pending(false);
    }
    let written = result?;
    if written {
        server
            .performance
            .record_transport_output(encoded.len(), response);
    }
    Ok(written)
}

/// Runs the JSON-RPC loop. The owner-exit signal interrupts only the *next*
/// read: a frame already being handled is awaited to completion and its
/// response written before the drain begins. Cancelling `handle_rpc` here would
/// abandon an owned-browser rollback mid-operation and lose its acknowledgement.
pub(super) async fn run_transport<R: AsyncBufRead + Unpin, W: AsyncWrite + Unpin>(
    server: &mut TaskAuthorizationServer,
    input: &mut R,
    output: &mut W,
    reason: &mut CloseReason,
    framing: Framing,
    owner_signal: Option<&sidecarkit::ShutdownSignal>,
) -> Result<(), Box<dyn Error>> {
    loop {
        if owner_signal.is_some_and(|signal| signal.is_triggered()) {
            *reason = CloseReason::ProcessExited;
            break;
        }
        *reason = CloseReason::InputError;
        let mut line = Vec::new();
        let count = match owner_signal {
            Some(signal) => {
                tokio::select! {
                    biased;
                    _ = signal.wait() => {
                        *reason = CloseReason::ProcessExited;
                        break;
                    }
                    result = read_frame(input, &mut line) => result?,
                }
            }
            None => read_frame(input, &mut line).await?,
        };
        if count == 0 {
            *reason = CloseReason::StdinEof;
            break;
        }
        if let Some(diagnostics) = server.diagnostics.as_mut() {
            diagnostics.activity();
        }
        if count > dcc_cua_protocol::MAX_JSON_FRAME_BYTES {
            *reason = CloseReason::FrameLimit;
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "MCP request exceeds frame limit",
            )
            .into());
        }
        server.performance.record_transport_input(count);
        if line.iter().all(u8::is_ascii_whitespace) {
            continue;
        }
        let decoded = match serde_json::from_slice(&line)
            .map_err(|_| rpc_error(Value::Null, -32700, "Parse error"))
            .and_then(|value| framing.decode(value))
        {
            Ok(value) => value,
            Err(error) => {
                *reason = CloseReason::OutputError;
                let response = framing.encode(error);
                let encoded = format!("{response}\n");
                // Parse errors take the same cancellable write path as regular
                // responses: a readerless stdout must not bypass the owner-exit
                // signal and strand shutdown.
                if !write_response_tracked(server, output, &encoded, &response, owner_signal)
                    .await?
                {
                    *reason = CloseReason::ProcessExited;
                    break;
                }
                continue;
            }
        };
        if let Some(diagnostics) = server.diagnostics.as_mut() {
            diagnostics.set_request_in_flight(true);
        }
        let request_started = Instant::now();
        let mut responses = Vec::new();
        if let Some(batch) = decoded.as_array() {
            for message in batch {
                if let Some(response) = server.handle_rpc(message.clone()).await {
                    responses.push(response);
                }
            }
        } else if let Some(response) = server.handle_rpc(decoded).await {
            responses.push(response);
        }
        server
            .performance
            .record_transport_latency(request_started.elapsed());
        server.update_diagnostics();
        if let Some(diagnostics) = server.diagnostics.as_mut() {
            diagnostics.set_request_in_flight(false);
        }
        if responses.is_empty() {
            continue;
        }
        let response = if responses.len() == 1 {
            responses.remove(0)
        } else {
            Value::Array(responses)
        };
        *reason = CloseReason::OutputError;
        let response = framing.encode(response);
        let encoded = response_line(&response);
        if !write_response_tracked(server, output, &encoded, &response, owner_signal).await? {
            // The owner exited while the response was blocked on a readerless
            // stdout pipe. Stop the loop so ordered shutdown can still run.
            *reason = CloseReason::ProcessExited;
            break;
        }
    }
    Ok(())
}
