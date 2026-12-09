//! Cancellable stdout adapter for the stdio MCP transport.
//!
//! Tokio's `stdout()` writes on a runtime worker through a blocking `write(2)`.
//! A stdout pipe with no reader leaves that write blocked forever: dropping the
//! async future cannot cancel the OS-level syscall, and runtime shutdown waits
//! for the worker, so the process hangs. Writing on a detached thread instead
//! keeps the blocking syscall outside the runtime: the connection can finish
//! ordered cleanup and exit while the detached write remains blocked.
//!
//! Each write is acknowledged by the detached thread through a oneshot. Waiting
//! for that acknowledgement is fully async and cancellable, so a response that
//! can be written is still flushed on the normal path, while an owner exit can
//! abandon a stalled write without blocking runtime shutdown.

use std::io::{self, Write};
use std::pin::Pin;
use std::sync::mpsc;
use std::task::{Context, Poll};
use std::thread::JoinHandle;

use tokio::io::AsyncWrite;
use tokio::sync::oneshot;

struct WriteRequest {
    bytes: Vec<u8>,
    ack: oneshot::Sender<io::Result<()>>,
}

/// A stdout writer whose bytes are flushed by a detached OS thread. Dropping
/// it closes the request channel; a write already blocked on the pipe stays on
/// the detached thread and is abandoned when the process exits.
pub(super) struct StdoutWriter {
    sender: Option<mpsc::Sender<WriteRequest>>,
    ack: Option<oneshot::Receiver<io::Result<()>>>,
    worker: Option<JoinHandle<()>>,
}

impl StdoutWriter {
    pub(super) fn spawn() -> Self {
        let (sender, receiver) = mpsc::channel::<WriteRequest>();
        let worker = std::thread::Builder::new()
            .name("dcc-cua-stdout-writer".into())
            .spawn(move || {
                let mut stdout = io::stdout().lock();
                for request in receiver {
                    let result = stdout
                        .write_all(&request.bytes)
                        .and_then(|()| stdout.flush());
                    // The receiver may be gone after an owner exit cancelled
                    // the write; dropping the ack is harmless.
                    let _ = request.ack.send(result);
                }
            })
            .expect("spawn stdout writer thread");
        Self {
            sender: Some(sender),
            ack: None,
            worker: Some(worker),
        }
    }

    fn broken_pipe() -> io::Error {
        io::Error::new(io::ErrorKind::BrokenPipe, "stdout writer stopped")
    }

    fn poll_ack(&mut self, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        let Some(ack) = self.ack.as_mut() else {
            return Poll::Ready(Ok(()));
        };
        match Pin::new(ack).poll(cx) {
            Poll::Ready(Ok(result)) => {
                self.ack = None;
                Poll::Ready(result)
            }
            Poll::Ready(Err(_)) => {
                self.ack = None;
                Poll::Ready(Err(Self::broken_pipe()))
            }
            Poll::Pending => Poll::Pending,
        }
    }
}

impl AsyncWrite for StdoutWriter {
    fn poll_write(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        let this = self.get_mut();
        // The transport awaits `flush` after each frame, so no write is
        // outstanding here; still settle a previous ack if one remains.
        match this.poll_ack(cx) {
            Poll::Ready(Ok(())) => {}
            Poll::Ready(Err(error)) => return Poll::Ready(Err(error)),
            Poll::Pending => return Poll::Pending,
        }
        let (ack, receiver) = oneshot::channel();
        this.sender
            .as_ref()
            .ok_or_else(Self::broken_pipe)?
            .send(WriteRequest {
                bytes: buf.to_vec(),
                ack,
            })
            .map_err(|_| Self::broken_pipe())?;
        this.ack = Some(receiver);
        Poll::Ready(Ok(buf.len()))
    }

    fn poll_flush(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        self.get_mut().poll_ack(cx)
    }

    fn poll_shutdown(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        let this = self.get_mut();
        match this.poll_ack(cx) {
            Poll::Ready(Ok(())) => {
                this.sender.take();
                Poll::Ready(Ok(()))
            }
            other => other,
        }
    }
}

impl Drop for StdoutWriter {
    fn drop(&mut self) {
        // Close the queue so the detached thread exits once pending writes
        // drain. Never join here: a write blocked on a readerless pipe would
        // keep shutdown from completing, which is exactly what we avoid.
        self.sender.take();
        self.ack.take();
        self.worker.take();
    }
}
