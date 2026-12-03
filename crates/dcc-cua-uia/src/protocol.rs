use serde::{Deserialize, Serialize};
use serde_json::Value;
use thiserror::Error;
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncWrite, AsyncWriteExt};

pub const WORKER_PROTOCOL_VERSION: u32 = 1;
pub const MAX_LINE_BYTES: usize = 16 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "method", rename_all = "snake_case")]
pub enum WorkerRequest {
    Ping,
    ListTools,
    InvokeTool {
        name: String,
        #[serde(default)]
        arguments: Value,
    },
    Shutdown,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WorkerErrorCode {
    InvalidRequest,
    Unauthorized,
    UnknownTool,
    ExecutionFailed,
    BackendUnavailable,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkerResponse {
    pub protocol_version: u32,
    pub ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub result: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error_code: Option<WorkerErrorCode>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

impl WorkerResponse {
    pub fn ok(result: Value) -> Self {
        Self {
            protocol_version: WORKER_PROTOCOL_VERSION,
            ok: true,
            result: Some(result),
            error_code: None,
            error: None,
        }
    }

    pub fn err(code: WorkerErrorCode, message: impl Into<String>) -> Self {
        Self {
            protocol_version: WORKER_PROTOCOL_VERSION,
            ok: false,
            result: None,
            error_code: Some(code),
            error: Some(message.into()),
        }
    }
}

#[derive(Debug, Error)]
pub enum ProtocolError {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("JSON serialization error: {0}")]
    Json(#[from] serde_json::Error),
    #[error("JSONL frame exceeded maximum allowed size of {limit} bytes")]
    FrameTooLarge { limit: usize },
    #[error("unexpected EOF before receiving response")]
    UnexpectedEof,
    #[error("worker channel is poisoned after a failed or cancelled exchange; drop and reconnect")]
    ChannelPoisoned,
}

pub async fn read_bounded_line<R: AsyncBufRead + Unpin>(
    reader: &mut R,
    max_bytes: usize,
) -> Result<Option<String>, ProtocolError> {
    let mut buffer = Vec::new();
    loop {
        let available = reader.fill_buf().await?;
        if available.is_empty() {
            if buffer.is_empty() {
                return Ok(None);
            }
            break;
        }
        if let Some(pos) = available.iter().position(|&byte| byte == b'\n') {
            let chunk_len = pos + 1;
            if buffer.len() + chunk_len > max_bytes {
                reader.consume(chunk_len);
                return Err(ProtocolError::FrameTooLarge { limit: max_bytes });
            }
            buffer.extend_from_slice(&available[..pos]);
            reader.consume(chunk_len);
            break;
        }
        if buffer.len() + available.len() > max_bytes {
            return Err(ProtocolError::FrameTooLarge { limit: max_bytes });
        }
        buffer.extend_from_slice(available);
        let consumed = available.len();
        reader.consume(consumed);
    }

    if buffer.last() == Some(&b'\r') {
        buffer.pop();
    }
    let line = String::from_utf8(buffer).map_err(|error| {
        ProtocolError::Io(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            error.to_string(),
        ))
    })?;
    Ok(Some(line))
}

pub async fn write_json_line<W: AsyncWrite + Unpin, T: Serialize>(
    writer: &mut W,
    value: &T,
    max_bytes: usize,
) -> Result<(), ProtocolError> {
    let mut encoded = serde_json::to_vec(value)?;
    encoded.push(b'\n');
    if encoded.len() > max_bytes {
        return Err(ProtocolError::FrameTooLarge { limit: max_bytes });
    }
    writer.write_all(&encoded).await?;
    writer.flush().await?;
    Ok(())
}
