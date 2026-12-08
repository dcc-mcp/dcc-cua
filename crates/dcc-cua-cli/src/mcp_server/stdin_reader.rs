//! Cancellable stdin adapter for the stdio MCP transport.
//!
//! `tokio::io::stdin()` performs an uncancellable blocking read on a runtime
//! worker. When the owner exits and the runtime shuts down, that worker keeps
//! the process alive if another process still holds the stdin write end.
//! Reading on a detached thread instead lets the process exit as soon as the
//! connection has finished its ordered cleanup.

use std::io::{self, Read};
use std::pin::Pin;
use std::task::{Context, Poll};

use tokio::io::{AsyncRead, ReadBuf};

const READ_CHUNK_BYTES: usize = 8 * 1024;
/// Bounded queue so a slow consumer cannot let the reader buffer unbounded
/// input: the detached reader blocks on `blocking_send` until a slot frees.
const QUEUE_CAPACITY: usize = 4;

pub(super) struct StdinReader {
    receiver: tokio::sync::mpsc::Receiver<io::Result<Vec<u8>>>,
    pending: Vec<u8>,
    offset: usize,
    eof: bool,
}

impl StdinReader {
    pub(super) fn spawn() -> Self {
        Self::spawn_from(io::stdin())
    }

    fn spawn_from<R: Read + Send + 'static>(mut source: R) -> Self {
        let (sender, receiver) = tokio::sync::mpsc::channel(QUEUE_CAPACITY);
        std::thread::Builder::new()
            .name("dcc-cua-stdin-reader".into())
            .spawn(move || {
                let mut buffer = [0u8; READ_CHUNK_BYTES];
                loop {
                    match source.read(&mut buffer) {
                        Ok(0) => {
                            let _ = sender.blocking_send(Ok(Vec::new()));
                            break;
                        }
                        Ok(count) => {
                            if sender.blocking_send(Ok(buffer[..count].to_vec())).is_err() {
                                break;
                            }
                        }
                        Err(error) => {
                            let _ = sender.blocking_send(Err(error));
                            break;
                        }
                    }
                }
            })
            .expect("spawn stdin reader thread");
        Self {
            receiver,
            pending: Vec::new(),
            offset: 0,
            eof: false,
        }
    }
}

impl AsyncRead for StdinReader {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        loop {
            let this = self.as_mut().get_mut();
            if this.offset < this.pending.len() {
                let chunk = &this.pending[this.offset..];
                let count = chunk.len().min(buf.remaining());
                buf.put_slice(&chunk[..count]);
                this.offset += count;
                return Poll::Ready(Ok(()));
            }
            if this.eof {
                return Poll::Ready(Ok(()));
            }
            match this.receiver.poll_recv(cx) {
                Poll::Ready(Some(Ok(chunk))) if chunk.is_empty() => {
                    this.eof = true;
                    return Poll::Ready(Ok(()));
                }
                Poll::Ready(Some(Ok(chunk))) => {
                    this.pending = chunk;
                    this.offset = 0;
                }
                Poll::Ready(Some(Err(error))) => {
                    this.eof = true;
                    return Poll::Ready(Err(error));
                }
                Poll::Ready(None) => {
                    this.eof = true;
                    return Poll::Ready(Ok(()));
                }
                Poll::Pending => return Poll::Pending,
            }
        }
    }
}

#[cfg(test)]
mod tests;
