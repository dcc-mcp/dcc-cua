use std::path::{Path, PathBuf};

use tokio::io::{AsyncRead, AsyncWrite, BufReader};

use crate::auth::{AuthError, default_pipe_name};
use crate::protocol::{
    MAX_LINE_BYTES, ProtocolError, WorkerRequest, WorkerResponse, read_bounded_line,
    write_json_line,
};

pub const WORKER_BINARY_NAME: &str = "dcc-cua-uia.exe";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UiaWorkerLaunchSpec {
    pub executable: PathBuf,
    pub authorized_parent_pid: u32,
    pub pipe_name: String,
}

impl UiaWorkerLaunchSpec {
    pub fn for_parent(
        executable: PathBuf,
        authorized_parent_pid: u32,
        nonce: &str,
    ) -> Result<Self, AuthError> {
        let pipe_name = default_pipe_name(authorized_parent_pid, nonce)?;
        Ok(Self {
            executable,
            authorized_parent_pid,
            pipe_name,
        })
    }

    pub fn cli_args(&self) -> Vec<String> {
        vec![
            "--authorized-parent-pid".to_owned(),
            self.authorized_parent_pid.to_string(),
            "--pipe".to_owned(),
            self.pipe_name.clone(),
        ]
    }
}

/// Resolves a sibling `dcc-cua-uia.exe` colocated beside the parent executable
/// (e.g. `dcc-cua.exe`). Returns `None` if no sibling worker binary is installed.
pub fn discover_sibling_worker(parent_executable: &Path) -> Option<PathBuf> {
    let candidate = parent_executable.parent()?.join(WORKER_BINARY_NAME);
    candidate.is_file().then_some(candidate)
}

/// Framed JSONL client channel over any bidirectional async stream (Windows
/// named pipe in production, `tokio::io::DuplexStream` in cross-platform tests).
///
/// If any `send` fails or is cancelled mid-exchange, the channel becomes
/// poisoned and rejects further calls so a stale or partial frame can never be
/// paired with a later request. Callers must drop the channel and reconnect.
pub struct UiaWorkerChannel<S> {
    stream: BufReader<S>,
    max_line_bytes: usize,
    poisoned: bool,
}

impl<S: AsyncRead + AsyncWrite + Unpin> UiaWorkerChannel<S> {
    pub fn new(stream: S) -> Self {
        Self {
            stream: BufReader::new(stream),
            max_line_bytes: MAX_LINE_BYTES,
            poisoned: false,
        }
    }

    pub fn with_max_line_bytes(stream: S, max_line_bytes: usize) -> Self {
        Self {
            stream: BufReader::new(stream),
            max_line_bytes,
            poisoned: false,
        }
    }

    pub fn is_poisoned(&self) -> bool {
        self.poisoned
    }

    pub async fn send(&mut self, request: &WorkerRequest) -> Result<WorkerResponse, ProtocolError> {
        if self.poisoned {
            return Err(ProtocolError::ChannelPoisoned);
        }
        self.poisoned = true;
        write_json_line(self.stream.get_mut(), request, self.max_line_bytes).await?;
        let line = read_bounded_line(&mut self.stream, self.max_line_bytes)
            .await?
            .ok_or(ProtocolError::UnexpectedEof)?;
        let response = serde_json::from_str(&line)?;
        self.poisoned = false;
        Ok(response)
    }

    pub async fn ping(&mut self) -> Result<WorkerResponse, ProtocolError> {
        self.send(&WorkerRequest::Ping).await
    }

    pub async fn list_tools(&mut self) -> Result<WorkerResponse, ProtocolError> {
        self.send(&WorkerRequest::ListTools).await
    }

    pub async fn invoke_tool(
        &mut self,
        name: impl Into<String>,
        arguments: serde_json::Value,
    ) -> Result<WorkerResponse, ProtocolError> {
        self.send(&WorkerRequest::InvokeTool {
            name: name.into(),
            arguments,
        })
        .await
    }

    pub async fn shutdown(&mut self) -> Result<WorkerResponse, ProtocolError> {
        self.send(&WorkerRequest::Shutdown).await
    }
}

#[cfg(windows)]
pub async fn connect_named_pipe(
    pipe_name: &str,
    timeout: std::time::Duration,
) -> std::io::Result<UiaWorkerChannel<tokio::net::windows::named_pipe::NamedPipeClient>> {
    const ERROR_PIPE_BUSY: i32 = 231;
    let deadline = tokio::time::Instant::now() + timeout;
    let mut backoff = std::time::Duration::from_millis(10);

    loop {
        match tokio::net::windows::named_pipe::ClientOptions::new().open(pipe_name) {
            Ok(client) => return Ok(UiaWorkerChannel::new(client)),
            Err(error)
                if (error.kind() == std::io::ErrorKind::NotFound
                    || error.raw_os_error() == Some(ERROR_PIPE_BUSY))
                    && tokio::time::Instant::now() < deadline =>
            {
                let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
                tokio::time::sleep(backoff.min(remaining)).await;
                backoff = (backoff * 2).min(std::time::Duration::from_millis(100));
            }
            Err(error) => return Err(error),
        }
    }
}
