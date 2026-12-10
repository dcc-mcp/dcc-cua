//! Hidden SDK worker used by the packaged macOS Host.
//!
//! The parent launches the same `dcc-cua` executable with `__private-worker`;
//! no standalone `cua-driver` executable or public endpoint is involved.

use std::collections::HashMap;
use std::io::{self, BufRead, Write};
use std::sync::Arc;

use cua_driver_sdk::worker::{
    ActionCompletion, ChannelRequest, ChannelResponse, PRIVATE_WORKER_PROTOCOL_VERSION,
    WorkerInitialization,
};
use cua_driver_sdk::{CuaDriver, CuaDriverSession, DriverHostOptions};
use serde_json::Value;

use crate::contracts::MOUSE_CURSOR_THEME;
use dcc_cua_protocol::MAX_JSON_FRAME_BYTES;

#[cfg(target_os = "macos")]
const PRIVATE_WORKER_FAILURE_DIAGNOSTIC: &str = "dcc-cua: private worker failed";

struct InitializationSignal(Option<std::sync::mpsc::SyncSender<bool>>);

pub(crate) struct BoundedJsonlReader<R> {
    reader: R,
}

impl<R> BoundedJsonlReader<R> {
    pub(crate) fn new(reader: R) -> Self {
        Self { reader }
    }
}

impl<R: BufRead> BoundedJsonlReader<R> {
    pub(crate) fn next_line(&mut self) -> io::Result<Option<String>> {
        let mut line = Vec::new();
        loop {
            let chunk = self.reader.fill_buf()?;
            if chunk.is_empty() {
                return if line.is_empty() {
                    Ok(None)
                } else {
                    String::from_utf8(line)
                        .map(Some)
                        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))
                };
            }
            let newline = chunk.iter().position(|byte| *byte == b'\n');
            let take = newline.map_or(chunk.len(), |index| index + 1);
            if line.len().saturating_add(take) > MAX_JSON_FRAME_BYTES {
                self.reader.consume(take);
                if newline.is_none() {
                    self.discard_until_newline()?;
                }
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!(
                        "JSONL request exceeds maximum frame size of {MAX_JSON_FRAME_BYTES} bytes"
                    ),
                ));
            }
            line.extend_from_slice(&chunk[..take]);
            self.reader.consume(take);
            if newline.is_some() {
                return String::from_utf8(line)
                    .map(Some)
                    .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error));
            }
        }
    }

    fn discard_until_newline(&mut self) -> io::Result<()> {
        loop {
            let chunk = self.reader.fill_buf()?;
            if chunk.is_empty() {
                return Ok(());
            }
            let chunk_len = chunk.len();
            let take = chunk
                .iter()
                .position(|byte| *byte == b'\n')
                .map_or(chunk_len, |index| index + 1);
            let ends_with_newline = chunk.last() == Some(&b'\n');
            self.reader.consume(take);
            if take < chunk_len || ends_with_newline {
                return Ok(());
            }
        }
    }
}

impl InitializationSignal {
    fn ready(&mut self) {
        if let Some(sender) = self.0.take() {
            let _ = sender.send(true);
        }
    }
}

impl Drop for InitializationSignal {
    fn drop(&mut self) {
        if let Some(sender) = self.0.take() {
            let _ = sender.send(false);
        }
    }
}

/// Run a private worker while reserving the macOS process main thread for
/// AppKit. The protocol runtime owns a background thread and terminates the
/// process after the private channel closes because AppKit is process-long.
#[cfg(target_os = "macos")]
pub fn run_private_worker_with_appkit(generation: String) -> Result<(), String> {
    let (initialized_tx, initialized_rx) = std::sync::mpsc::sync_channel(1);
    std::thread::Builder::new()
        .name("dcc-cua-private-worker".into())
        .spawn(move || {
            let result = tokio::runtime::Builder::new_multi_thread()
                .enable_all()
                .build()
                .map_err(|error| error.to_string())
                .and_then(|runtime| {
                    runtime.block_on(run_private_worker_inner(generation, Some(initialized_tx)))
                });
            if result.is_err() {
                eprintln!("{PRIVATE_WORKER_FAILURE_DIAGNOSTIC}");
            }
            // The worker thread exits the whole process while the main thread
            // runs the AppKit loop. Flush first so the fixed diagnostic is not
            // truncated by an abrupt process exit on macOS.
            let _ = io::stderr().flush();
            std::process::exit(i32::from(result.is_err()));
        })
        .map_err(|error| format!("spawn private worker runtime: {error}"))?;

    if initialized_rx.recv().unwrap_or(false) {
        platform_macos::cursor::overlay::run_on_main_thread();
        Ok(())
    } else {
        Err("private worker runtime did not initialize AppKit".into())
    }
}

/// Serve one parent-owned private-worker generation over inherited stdio.
pub async fn run_private_worker(generation: String) -> Result<(), String> {
    run_private_worker_inner(generation, None).await
}

async fn run_private_worker_inner(
    generation: String,
    initialized: Option<std::sync::mpsc::SyncSender<bool>>,
) -> Result<(), String> {
    let mut initialized = InitializationSignal(initialized);
    if generation.is_empty()
        || generation.len() > 128
        || !generation
            .chars()
            .all(|character| character.is_ascii_alphanumeric() || character == '-')
    {
        return Err("private worker requires one valid --generation value".into());
    }

    let stdin = std::io::stdin();
    let mut lines = BoundedJsonlReader::new(stdin.lock());
    let stdout = std::io::stdout();
    let mut writer = stdout.lock();
    let Some(first_line) = lines.next_line().map_err(|error| error.to_string())? else {
        return Ok(());
    };
    let initialization_request: ChannelRequest =
        serde_json::from_str(&first_line).map_err(|error| error.to_string())?;
    if initialization_request.protocol_version != PRIVATE_WORKER_PROTOCOL_VERSION
        || initialization_request.request_id != 0
        || initialization_request.generation != generation
        || initialization_request.operation != "initialize"
    {
        write_response(
            &mut writer,
            &ChannelResponse::error(
                initialization_request.request_id,
                &generation,
                "invalid_initialization",
                "private worker initialization identity mismatch",
                ActionCompletion::NotStarted,
            ),
        )?;
        return Ok(());
    }
    let initialization: WorkerInitialization = serde_json::from_value(
        initialization_request
            .arguments
            .ok_or("private worker initialization omitted options")?,
    )
    .map_err(|error| error.to_string())?;
    if initialization.host_bundle_id.trim().is_empty() {
        write_response(
            &mut writer,
            &ChannelResponse::error(
                0,
                &generation,
                "invalid_initialization",
                "private worker host identity is empty",
                ActionCompletion::NotStarted,
            ),
        )?;
        return Ok(());
    }

    crate::driver_factory::ensure_bundled_cursor_theme().map_err(|error| error.to_string())?;

    let driver = match CuaDriver::try_create_configured_for_host(
        initialization.configured_driver,
        DriverHostOptions {
            cursor: cursor_overlay::CursorConfig {
                theme_id: MOUSE_CURSOR_THEME.into(),
                ..cursor_overlay::CursorConfig::default()
            },
            host_owns_permission_ux: true,
            host_bundle_id: Some(initialization.host_bundle_id.clone()),
            claude_code_compatibility: false,
            prepare_desktop_environment: true,
            register_host_tools: None,
            authorization_host: None,
            activity_observer: None,
        },
    ) {
        Ok(driver) => driver,
        Err(error) => {
            write_response(
                &mut writer,
                &ChannelResponse::error(
                    0,
                    &generation,
                    "runtime_initialization_failed",
                    error.to_string(),
                    ActionCompletion::NotStarted,
                ),
            )?;
            return Ok(());
        }
    };
    initialized.ready();
    let metadata = driver.metadata().await.map_err(|error| error.to_string())?;
    write_response(
        &mut writer,
        &ChannelResponse::ok(
            0,
            &generation,
            serde_json::json!({
                "ready": true,
                "pid": std::process::id(),
                "host_bundle_id": initialization.host_bundle_id,
                "metadata": metadata,
            }),
        ),
    )?;

    let mut sessions: HashMap<String, Arc<CuaDriverSession>> = HashMap::new();
    loop {
        let line = match lines.next_line() {
            Ok(Some(line)) => line,
            Ok(None) => break,
            Err(error) if error.kind() == io::ErrorKind::InvalidData => {
                write_response(
                    &mut writer,
                    &ChannelResponse::error(
                        0,
                        &generation,
                        "invalid_request",
                        error.to_string(),
                        ActionCompletion::NotStarted,
                    ),
                )?;
                continue;
            }
            Err(_) => break,
        };
        let request: ChannelRequest = match serde_json::from_str(&line) {
            Ok(request) => request,
            Err(error) => {
                write_response(
                    &mut writer,
                    &ChannelResponse::error(
                        0,
                        &generation,
                        "invalid_request",
                        format!("parse private worker request: {error}"),
                        ActionCompletion::NotStarted,
                    ),
                )?;
                continue;
            }
        };
        if request.protocol_version != PRIVATE_WORKER_PROTOCOL_VERSION
            || request.generation != generation
        {
            write_response(
                &mut writer,
                &ChannelResponse::error(
                    request.request_id,
                    &generation,
                    "generation_mismatch",
                    "private worker request belongs to another runtime generation",
                    ActionCompletion::NotStarted,
                ),
            )?;
            continue;
        }

        let response = handle_request(&driver, &mut sessions, &generation, request).await;
        let shutdown = response
            .result
            .as_ref()
            .and_then(|value| value.get("shutdown"))
            .and_then(Value::as_bool)
            .unwrap_or(false);
        write_response(&mut writer, &response)?;
        if shutdown {
            break;
        }
    }

    sessions.clear();
    driver.shutdown().await.map_err(|error| error.to_string())
}

async fn handle_request(
    driver: &Arc<CuaDriver>,
    sessions: &mut HashMap<String, Arc<CuaDriverSession>>,
    generation: &str,
    request: ChannelRequest,
) -> ChannelResponse {
    let request_id = request.request_id;
    let result: Result<Value, String> = match request.operation.as_str() {
        "metadata" => driver
            .metadata()
            .await
            .map_err(|error| error.to_string())
            .and_then(|metadata| serde_json::to_value(metadata).map_err(|error| error.to_string())),
        "list" => driver
            .list_tools_json()
            .await
            .map_err(|error| error.to_string())
            .and_then(|json| serde_json::from_str(&json).map_err(|error| error.to_string())),
        "call" => {
            let name = request.name.as_deref().unwrap_or("");
            let arguments = request
                .arguments
                .unwrap_or_else(|| Value::Object(serde_json::Map::new()));
            let invocation = if let Some(handle) = request.session_handle.as_deref() {
                match sessions.get(handle) {
                    Some(session) => {
                        session
                            .call_tool(name.to_owned(), arguments.to_string())
                            .await
                    }
                    None => {
                        return ChannelResponse::error(
                            request_id,
                            generation,
                            "session_not_bound",
                            "private worker session handle is not live on this channel",
                            ActionCompletion::NotStarted,
                        );
                    }
                }
            } else {
                driver.call_tool_from_trusted_adapter(name, arguments).await
            };
            invocation
                .map_err(|error| error.to_string())
                .and_then(|result| {
                    serde_json::from_str(&result.raw_json).map_err(|error| error.to_string())
                })
        }
        "bind_session" => {
            let options = request
                .arguments
                .ok_or_else(|| "bind_session omitted options".to_owned())
                .and_then(|value| serde_json::from_value(value).map_err(|error| error.to_string()));
            match options {
                Ok(options) => match driver.create_trusted_session(options) {
                    Ok(session) => {
                        let handle = uuid::Uuid::new_v4().to_string();
                        sessions.insert(handle.clone(), session);
                        Ok(serde_json::json!({"session_handle": handle}))
                    }
                    Err(error) => Err(error.to_string()),
                },
                Err(error) => Err(error),
            }
        }
        "close_session" => {
            let Some(handle) = request.session_handle.as_deref() else {
                return ChannelResponse::error(
                    request_id,
                    generation,
                    "invalid_request",
                    "close_session omitted session_handle",
                    ActionCompletion::NotStarted,
                );
            };
            if let Some(session) = sessions.remove(handle) {
                session.close();
            }
            Ok(serde_json::json!({"closed": true}))
        }
        "shutdown" => {
            sessions.clear();
            driver
                .shutdown()
                .await
                .map(|()| serde_json::json!({"shutdown": true}))
                .map_err(|error| error.to_string())
        }
        other => Err(format!("unknown private worker operation: {other}")),
    };

    match result {
        Ok(value) => ChannelResponse::ok(request_id, generation, value),
        Err(error) => ChannelResponse::error(
            request_id,
            generation,
            "worker_request_failed",
            error,
            ActionCompletion::Completed,
        ),
    }
}

fn write_response(writer: &mut impl Write, response: &ChannelResponse) -> Result<(), String> {
    serde_json::to_writer(&mut *writer, response).map_err(|error| error.to_string())?;
    writer.write_all(b"\n").map_err(|error| error.to_string())?;
    writer.flush().map_err(|error| error.to_string())
}
