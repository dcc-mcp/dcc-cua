//! Native messages stay serialized; a pairing can never migrate between MCP owners.
use std::io::Read;
use std::path::Path;
use std::time::Duration;

use base64::Engine as _;
use dcc_cua_client::HostClient;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tokio::sync::{mpsc, oneshot, watch};
use tokio::task::JoinSet;

use super::{read_native_message, write_native_message};

/// Raw chunk size for Native Messaging uploads (512 KiB raw -> 699,052 chars base64),
/// safely below Chrome/Edge/Firefox's 1 MiB host-to-extension message limit.
const UPLOAD_CHUNK_RAW_BYTES: usize = 512 * 1024;

struct Command {
    owner: String,
    deadline: u64,
    body: Value,
    reply: oneshot::Sender<Value>,
}

enum RelayTarget {
    TaskEndpoint(Box<crate::connection_diagnostics::ConnectionRecord>),
    ResidentHost { endpoint: String },
}

impl RelayTarget {
    fn owner_prefix(&self) -> &str {
        match self {
            Self::TaskEndpoint(record) => &record.connection_id,
            Self::ResidentHost { .. } => "resident-host",
        }
    }
}

pub(super) async fn run(
    hello: Value,
    origin: String,
    browser_pid: u32,
    browser_window: u64,
) -> Result<(), Box<dyn std::error::Error>> {
    let (tx, mut commands) = mpsc::channel::<Command>(16);
    let (native_tx, mut native_rx) = mpsc::channel(1);
    let mut workers = JoinSet::new();
    let (shutdown, _) = watch::channel(false);
    let mut selected = false;
    let mut paired_owner: Option<String> = None;
    let reader = tokio::spawn(async move {
        loop {
            let message = read_native_message(&mut tokio::io::stdin()).await.ok();
            let ended = message.is_none();
            if native_tx.send(message).await.is_err() || ended {
                break;
            }
        }
    });
    let mut output = tokio::io::stdout();
    let mut discover = tokio::time::interval(Duration::from_secs(2));
    let result = async {
        loop {
            tokio::select! {
                _ = discover.tick() => {
                    if selected { continue; }
                    let mut endpoints = Vec::new();
                    for record in crate::extension_transport::candidates()? {
                        let connected = tokio::time::timeout(Duration::from_millis(500), async {
                            let mut client = crate::extension_transport::connect(&record).await?;
                            let binding = client.request("browser_extension_transport_binding", json!({})).await.map_err(|error| error.to_string())?;
                            Ok::<_, String>((client, binding.value))
                        }).await;
                        if let Ok(Ok((client, binding))) = connected
                            && binding["process_id"].as_u64() == Some(u64::from(browser_pid)) && binding["window_handle"].as_u64() == Some(browser_window) {
                                endpoints.push((RelayTarget::TaskEndpoint(Box::new(record)), client));
                        }
                    }
                    if endpoints.is_empty() {
                        let resident_endpoint = HostClient::default_endpoint();
                        let resident = tokio::time::timeout(Duration::from_millis(500), async {
                            let mut client = HostClient::connect(&resident_endpoint, "dcc-cua-extension-native-transport")
                                .await
                                .map_err(|error| error.to_string())?;
                            let binding = client
                                .request(
                                    "browser_extension_resident_binding",
                                    json!({
                                        "browser_process_id": browser_pid,
                                        "browser_window_handle": browser_window,
                                    }),
                                )
                                .await
                                .map_err(|error| error.to_string())?;
                            Ok::<_, String>((client, binding.value))
                        })
                        .await;
                        if let Ok(Ok((client, binding))) = resident
                            && binding["matched"].as_bool() == Some(true)
                            && binding["process_id"].as_u64() == Some(u64::from(browser_pid))
                            && binding["window_handle"].as_u64() == Some(browser_window)
                        {
                            endpoints.push((
                                RelayTarget::ResidentHost {
                                    endpoint: resident_endpoint,
                                },
                                client,
                            ));
                        }
                    }
                    if endpoints.len() > 1 {
                        return Err(std::io::Error::other("multiple matching extension tasks; revoke ambiguity and pair again").into());
                    }
                    if let Some((target, client)) = endpoints.pop() {
                        selected = true;
                        let (tx, hello, origin) = (tx.clone(), hello.clone(), origin.clone());
                        let stopped = shutdown.subscribe();
                        workers.spawn(async move {
                            let _ = worker(client, &target, hello, origin, (browser_pid, browser_window), tx, stopped).await;
                        });
                    }
                }
                _ = workers.join_next(), if selected => {
                    return Err(std::io::Error::other("paired task disconnected; pair the tab again").into());
                }
                message = native_rx.recv() => {
                    if message.flatten().is_none() { return Ok(()); }
                    return Err(std::io::Error::other("unsolicited native response").into());
                }
                Some(command) = commands.recv() => {
                    if matches!(command.body["method"].as_str(), Some("click" | "type" | "navigate" | "set_input_files"))
                        && super::current_browser_window(browser_pid).await.ok() != Some(browser_window) {
                        let _ = command.reply.send(json!({"schema":"dcc-cua.browser-extension.v1","type":"response","request_id":command.body["request_id"],"ok":false,"error":{"code":"target_not_foreground","message":"paired native window is no longer foreground; take a fresh observation"}}));
                        continue;
                    }
                    dispatch(command, &mut paired_owner, &mut output, &mut native_rx).await?;
                }
            }
        }
    }.await;
    reader.abort();
    commands.close();
    while commands.try_recv().is_ok() {}
    let _ = shutdown.send(true);
    let _ = tokio::time::timeout(Duration::from_secs(1), async {
        while workers.join_next().await.is_some() {}
    })
    .await;
    workers.abort_all();
    while workers.join_next().await.is_some() {}
    result
}

async fn worker(
    mut client: HostClient,
    target: &RelayTarget,
    hello: Value,
    origin: String,
    browser: (u32, u64),
    commands: mpsc::Sender<Command>,
    mut stopped: watch::Receiver<bool>,
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let supports_task_tabs = hello["capabilities"]
        .as_array()
        .is_some_and(|items| items.iter().any(|item| item == "task_tab_cleanup_v1"));
    let registered = client
        .request(
            "register_browser_extension",
            json!({"hello":hello,"invocation_origin":origin,"browser_process_id":browser.0,"browser_window_handle":browser.1}),
        )
        .await?;
    let provider_id = registered.value["provider_id"]
        .as_str()
        .ok_or("missing provider id")?
        .to_owned();
    let secret = registered.value["provider_secret"]
        .as_str()
        .ok_or("missing provider secret")?
        .to_owned();
    let result = tokio::select! {
        _ = stopped.changed() => Ok(()),
        result = async {
    loop {
        let next = client
            .request(
                "browser_extension_next",
                json!({"provider_id":provider_id,"provider_secret":secret,"timeout_ms":1000}),
            )
            .await?;
        let mut body = next.value["command"].clone();
        if body.is_null() {
            continue;
        }
        let task_owner = body
            .as_object_mut()
            .and_then(|body| body.remove("_dcc_task_owner"))
            .and_then(|value| value.as_str().map(str::to_owned))
            .ok_or("missing task owner binding")?;
        let deadline = body
            .as_object_mut()
            .and_then(|body| body.remove("_dcc_deadline_unix_ms"))
            .and_then(|value| value.as_u64())
            .ok_or("missing command deadline")?;
        let owner = format!("{}:{task_owner}", target.owner_prefix());
        if supports_task_tabs {
            body.as_object_mut()
                .ok_or("missing native command object")?
                .insert("task_scope".into(), Value::String(task_owner));
        }
        let (reply, receive) = oneshot::channel();
        commands
            .send(Command {
                owner,
                deadline,
                body,
                reply,
            })
            .await?;
        let response = receive.await?;
        client
            .request(
                "complete_browser_extension",
                json!({"provider_id":provider_id,"provider_secret":secret,"response":response}),
            )
            .await?;
    }
        #[allow(unreachable_code)]
        Ok::<(), Box<dyn std::error::Error + Send + Sync>>(())
        } => result,
    };
    let _ = unregister(target, &provider_id, &secret).await;
    result
}

async fn unregister(
    target: &RelayTarget,
    provider_id: &str,
    secret: &str,
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    // Cancelling a poll invalidates its framed connection. Cleanup must prove
    // the same endpoint's OS peer and full birth again on a fresh connection.
    tokio::time::timeout(Duration::from_millis(500), async {
        let mut cleanup = match target {
            RelayTarget::TaskEndpoint(record) => {
                crate::extension_transport::connect(record).await?
            }
            RelayTarget::ResidentHost { endpoint } => {
                HostClient::connect(endpoint, "dcc-cua-extension-native-transport")
                    .await
                    .map_err(|error| error.to_string())?
            }
        };
        cleanup
            .request(
                "unregister_browser_extension",
                json!({"provider_id":provider_id,"provider_secret":secret}),
            )
            .await?;
        Ok::<(), Box<dyn std::error::Error + Send + Sync>>(())
    })
    .await??;
    Ok(())
}

async fn dispatch<W: tokio::io::AsyncWrite + Unpin>(
    command: Command,
    owner: &mut Option<String>,
    output: &mut W,
    responses: &mut mpsc::Receiver<Option<Value>>,
) -> Result<(), Box<dyn std::error::Error>> {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)?
        .as_millis() as u64;
    if command.deadline <= now {
        let _ = command.reply.send(json!({"schema":"dcc-cua.browser-extension.v1","type":"response","request_id":command.body["request_id"],"ok":false,"error":{"code":"command_expired","message":"expired command was not dispatched; take a fresh observation"}}));
        return Ok(());
    }
    if owner.as_ref().is_some_and(|owner| owner != &command.owner) {
        let _ = command.reply.send(json!({"schema":"dcc-cua.browser-extension.v1","type":"response","request_id":command.body["request_id"],"ok":false,"error":{"code":"pairing_owned","message":"pairing belongs to another task; pair the tab again to change owner"}}));
        return Ok(());
    }
    owner.get_or_insert(command.owner.clone());
    let deadline =
        tokio::time::Instant::now() + Duration::from_millis((command.deadline - now).min(30_000));
    if command.body["method"].as_str() == Some("set_input_files") {
        return dispatch_set_input_files(command, deadline, output, responses).await;
    }
    let response = exchange_native_message(&command.body, deadline, output, responses).await?;
    let _ = command.reply.send(response);
    Ok(())
}

async fn exchange_native_message<W: tokio::io::AsyncWrite + Unpin>(
    body: &Value,
    deadline: tokio::time::Instant,
    output: &mut W,
    responses: &mut mpsc::Receiver<Option<Value>>,
) -> Result<Value, Box<dyn std::error::Error>> {
    tokio::time::timeout_at(deadline, write_native_message(output, body))
        .await
        .map_err(|_| {
            std::io::Error::other("native write timeout; outcome unknown; do not retry")
        })??;
    let response = tokio::time::timeout_at(deadline, responses.recv())
        .await
        .map_err(|_| {
            std::io::Error::other("extension response timeout; outcome unknown; do not retry")
        })?
        .flatten()
        .ok_or_else(|| std::io::Error::other("extension disconnected; outcome unknown"))?;
    if response["request_id"] != body["request_id"] {
        return Err(
            std::io::Error::other("native response correlation mismatch; outcome unknown").into(),
        );
    }
    Ok(response)
}

fn relay_error_response(request_id: &Value, code: &str, message: &str) -> Value {
    json!({
        "schema": "dcc-cua.browser-extension.v1",
        "type": "response",
        "request_id": request_id,
        "ok": false,
        "error": {
            "code": code,
            "message": message,
        }
    })
}

async fn dispatch_set_input_files<W: tokio::io::AsyncWrite + Unpin>(
    mut command: Command,
    deadline: tokio::time::Instant,
    output: &mut W,
    responses: &mut mpsc::Receiver<Option<Value>>,
) -> Result<(), Box<dyn std::error::Error>> {
    let request_id = command.body["request_id"].clone();
    let upload_files = command
        .body
        .as_object_mut()
        .and_then(|object| object.remove("_dcc_upload_files"))
        .and_then(|value| value.as_array().cloned());
    let Some(upload_files) = upload_files.filter(|files| !files.is_empty()) else {
        let _ = command.reply.send(relay_error_response(
            &request_id,
            "invalid_request",
            "missing host-validated upload file metadata",
        ));
        return Ok(());
    };
    let Some(session_nonce) = command.body["session_nonce"].as_str().map(str::to_owned) else {
        let _ = command.reply.send(relay_error_response(
            &request_id,
            "invalid_request",
            "missing session_nonce for set_input_files",
        ));
        return Ok(());
    };
    let Some(tab_id) = command.body["tab_id"].as_u64() else {
        let _ = command.reply.send(relay_error_response(
            &request_id,
            "invalid_request",
            "missing tab_id for set_input_files",
        ));
        return Ok(());
    };
    let Some(upload_id) = command.body["upload_id"].as_str().map(str::to_owned) else {
        let _ = command.reply.send(relay_error_response(
            &request_id,
            "invalid_request",
            "missing upload_id for set_input_files",
        ));
        return Ok(());
    };

    for (file_index, entry) in upload_files.iter().enumerate() {
        let Some(path_str) = entry["path"].as_str().map(str::to_owned) else {
            let _ = command.reply.send(relay_error_response(
                &request_id,
                "invalid_request",
                "upload file descriptor omitted path",
            ));
            return Ok(());
        };
        let Some(expected_size) = entry["size"].as_u64() else {
            let _ = command.reply.send(relay_error_response(
                &request_id,
                "invalid_request",
                "upload file descriptor omitted size",
            ));
            return Ok(());
        };
        let Some(expected_sha256) = entry["sha256"].as_str().map(str::to_owned) else {
            let _ = command.reply.send(relay_error_response(
                &request_id,
                "invalid_request",
                "upload file descriptor omitted sha256",
            ));
            return Ok(());
        };
        let total_chunks = if expected_size == 0 {
            1_usize
        } else {
            usize::try_from(expected_size.div_ceil(UPLOAD_CHUNK_RAW_BYTES as u64)).unwrap_or(0)
        };
        if total_chunks == 0 || total_chunks > 256 {
            let _ = command.reply.send(relay_error_response(
                &request_id,
                "upload_size_exceeded",
                "upload file exceeds chunk count bound",
            ));
            return Ok(());
        }
        let open_path = path_str.clone();
        let file = match tokio::task::spawn_blocking(move || -> Result<std::fs::File, String> {
            let path = Path::new(&open_path);
            let metadata = std::fs::symlink_metadata(path)
                .map_err(|_| "authorized upload file is no longer accessible".to_owned())?;
            if metadata.file_type().is_symlink() || !metadata.is_file() {
                return Err("authorized upload path is no longer a regular file".into());
            }
            if metadata.len() != expected_size {
                return Err("authorized upload file changed size before staging".into());
            }
            std::fs::File::open(path)
                .map_err(|_| "authorized upload file could not be opened".to_owned())
        })
        .await
        {
            Ok(Ok(file)) => file,
            Ok(Err(message)) => {
                let _ = command.reply.send(relay_error_response(
                    &request_id,
                    "upload_source_changed",
                    &message,
                ));
                return Ok(());
            }
            Err(_) => {
                let _ = command.reply.send(relay_error_response(
                    &request_id,
                    "upload_source_changed",
                    "upload file staging worker failed",
                ));
                return Ok(());
            }
        };

        let mut file_opt = Some(file);
        let mut hasher = Sha256::new();
        let mut streamed_bytes: u64 = 0;
        for chunk_index in 0..total_chunks {
            let mut active_file = file_opt.take().expect("file handle present");
            let read_result = tokio::task::spawn_blocking(move || {
                let mut buffer = vec![0_u8; UPLOAD_CHUNK_RAW_BYTES];
                let mut filled = 0_usize;
                while filled < buffer.len() {
                    match active_file.read(&mut buffer[filled..]) {
                        Ok(0) => break,
                        Ok(n) => filled += n,
                        Err(error) => return Err((active_file, error.to_string())),
                    }
                }
                buffer.truncate(filled);
                Ok((active_file, buffer))
            })
            .await;
            let bytes = match read_result {
                Ok(Ok((returned_file, bytes))) => {
                    file_opt = Some(returned_file);
                    bytes
                }
                Ok(Err(_)) | Err(_) => {
                    let _ = command.reply.send(relay_error_response(
                        &request_id,
                        "upload_read_failed",
                        "failed reading authorized upload chunk",
                    ));
                    return Ok(());
                }
            };
            hasher.update(&bytes);
            streamed_bytes = streamed_bytes.saturating_add(bytes.len() as u64);
            let encoded = base64::engine::general_purpose::STANDARD.encode(&bytes);
            let chunk_request = json!({
                "schema": "dcc-cua.browser-extension.v1",
                "request_id": format!("{upload_id}-f{file_index}-c{chunk_index}"),
                "method": "upload_chunk",
                "session_nonce": session_nonce,
                "tab_id": tab_id,
                "upload_id": upload_id,
                "file_index": file_index,
                "chunk_index": chunk_index,
                "total_chunks": total_chunks,
                "data_base64": encoded,
            });
            let chunk_response =
                exchange_native_message(&chunk_request, deadline, output, responses).await?;
            if chunk_response["ok"] != true {
                let code = chunk_response["error"]["code"]
                    .as_str()
                    .unwrap_or("upload_chunk_failed");
                let message = chunk_response["error"]["message"]
                    .as_str()
                    .unwrap_or("extension rejected upload chunk");
                let _ = command
                    .reply
                    .send(relay_error_response(&request_id, code, message));
                return Ok(());
            }
        }
        let trailing_bytes = if let Some(mut remaining_file) = file_opt.take() {
            tokio::task::spawn_blocking(move || {
                let mut probe = [0_u8; 1];
                remaining_file.read(&mut probe).unwrap_or(1)
            })
            .await
            .unwrap_or(1)
        } else {
            0
        };
        let actual_sha256 = format!("{:x}", hasher.finalize());
        if trailing_bytes != 0
            || streamed_bytes != expected_size
            || actual_sha256 != expected_sha256
        {
            let _ = command.reply.send(relay_error_response(
                &request_id,
                "upload_digest_mismatch",
                "authorized file changed on disk before upload commit",
            ));
            return Ok(());
        }
    }

    let final_response =
        exchange_native_message(&command.body, deadline, output, responses).await?;
    let _ = command.reply.send(final_response);
    Ok(())
}

#[cfg(test)]
mod tests;
