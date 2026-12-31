use std::ffi::c_void;
use std::sync::{Arc, Condvar, Mutex};

use rstest::rstest;
use serde_json::{Value, json};

use crate::abi::{
    DccCuaAbiVersion, DccCuaBuffer, DccCuaHandle, DccCuaOperation, DccCuaStatus,
    dcc_cua_abi_is_compatible_v1, dcc_cua_abi_version_v1, dcc_cua_buffer_free_v1,
    dcc_cua_create_v1, dcc_cua_destroy_v1, dcc_cua_feature_manifest_json_v1,
    dcc_cua_invoke_async_v1, dcc_cua_is_available_v1, dcc_cua_list_profiles_json_v1,
    dcc_cua_match_profile_json_v1, dcc_cua_metadata_json_v1, dcc_cua_operation_cancel_v1,
    dcc_cua_operation_release_v1, dcc_cua_shutdown_v1,
};

fn take_buffer_string(buffer: &mut DccCuaBuffer) -> String {
    let text = if buffer.data.is_null() || buffer.len == 0 {
        String::new()
    } else {
        // SAFETY: Buffer was returned by our C ABI and is valid UTF-8.
        let bytes = unsafe { std::slice::from_raw_parts(buffer.data, buffer.len) };
        String::from_utf8(bytes.to_vec()).expect("valid UTF-8 ABI buffer")
    };
    unsafe {
        dcc_cua_buffer_free_v1(buffer);
    }
    assert!(buffer.data.is_null());
    assert_eq!(buffer.len, 0);
    // Double free must be harmless.
    unsafe {
        dcc_cua_buffer_free_v1(buffer);
    }
    text
}

struct CallbackState {
    done: Mutex<Option<(DccCuaStatus, String, String)>>,
    ready: Condvar,
}

extern "C" fn test_completion(
    context: *mut c_void,
    status: DccCuaStatus,
    mut result: DccCuaBuffer,
    mut error: DccCuaBuffer,
) {
    // SAFETY: `context` points to a valid `Arc<CallbackState>` owned by the test.
    let state = unsafe { &*(context as *const CallbackState) };
    let result_text = take_buffer_string(&mut result);
    let error_text = take_buffer_string(&mut error);
    let mut guard = state.done.lock().expect("lock callback state");
    *guard = Some((status, result_text, error_text));
    state.ready.notify_one();
}

#[rstest]
fn abi_version_and_compatibility_contract() {
    assert_eq!(
        unsafe { dcc_cua_abi_version_v1(std::ptr::null_mut()) },
        DccCuaStatus::NullPointer
    );
    let mut version = DccCuaAbiVersion {
        struct_size: 0,
        major: 0,
        minor: 0,
        patch: 0,
        reserved: 0,
    };
    assert_eq!(
        unsafe { dcc_cua_abi_version_v1(&mut version) },
        DccCuaStatus::Ok
    );
    assert_eq!(
        version.struct_size as usize,
        std::mem::size_of::<DccCuaAbiVersion>()
    );
    assert_eq!(version.major, 1);
    assert_eq!(version.minor, 2);
    assert!(dcc_cua_abi_is_compatible_v1(1, 0));
    assert!(dcc_cua_abi_is_compatible_v1(1, 1));
    assert!(dcc_cua_abi_is_compatible_v1(1, 2));
    assert!(!dcc_cua_abi_is_compatible_v1(1, 3));
    assert!(!dcc_cua_abi_is_compatible_v1(2, 0));
}

#[rstest]
fn create_rejects_unknown_options_fields_and_null_out_handle() {
    let mut err = DccCuaBuffer::empty();
    assert_eq!(
        unsafe { dcc_cua_create_v1(std::ptr::null(), 0, std::ptr::null_mut(), &mut err) },
        DccCuaStatus::NullPointer
    );
    assert!(take_buffer_string(&mut err).contains("null_pointer"));

    let bad = br#"{"unknown_option": true}"#;
    let mut handle: *mut DccCuaHandle = std::ptr::null_mut();
    assert_eq!(
        unsafe { dcc_cua_create_v1(bad.as_ptr(), bad.len(), &mut handle, &mut err) },
        DccCuaStatus::InvalidArgument
    );
    assert!(handle.is_null());
    assert!(take_buffer_string(&mut err).contains("invalid_argument"));

    // Positional JSON arrays must also be rejected as non-object options.
    let array_opts = b"[null,null]";
    assert_eq!(
        unsafe { dcc_cua_create_v1(array_opts.as_ptr(), array_opts.len(), &mut handle, &mut err) },
        DccCuaStatus::InvalidArgument
    );
    assert!(handle.is_null());
    assert!(take_buffer_string(&mut err).contains("JSON object"));
}

#[rstest]
fn in_process_metadata_profiles_match_and_shutdown_lifecycle() {
    let temp = tempfile::tempdir().expect("tempdir");
    let opts = json!({
        "profile_store_root": temp.path(),
    })
    .to_string();
    let mut handle: *mut DccCuaHandle = std::ptr::null_mut();
    let mut err = DccCuaBuffer::empty();
    assert_eq!(
        unsafe { dcc_cua_create_v1(opts.as_ptr(), opts.len(), &mut handle, &mut err) },
        DccCuaStatus::Ok
    );
    assert!(!handle.is_null());

    let mut available = false;
    assert_eq!(
        unsafe { dcc_cua_is_available_v1(handle, &mut available, &mut err) },
        DccCuaStatus::Ok
    );
    assert!(available);

    let mut out = DccCuaBuffer::empty();
    assert_eq!(
        unsafe { dcc_cua_metadata_json_v1(handle, &mut out, &mut err) },
        DccCuaStatus::Ok
    );
    let metadata: Value = serde_json::from_str(&take_buffer_string(&mut out)).expect("json");
    assert_eq!(metadata["name"], "dcc-cua-sdk");
    assert_eq!(
        metadata["host_protocol_version"],
        dcc_cua_client::HOST_PROTOCOL_VERSION
    );
    assert!(metadata["profile_count"].as_u64().unwrap_or(0) > 0);

    assert_eq!(
        unsafe { dcc_cua_feature_manifest_json_v1(handle, &mut out, &mut err) },
        DccCuaStatus::Ok
    );
    let manifest: Value = serde_json::from_str(&take_buffer_string(&mut out)).expect("json");
    assert_eq!(manifest["schema"], "dcc-cua-sdk.manifest.v1");
    assert_eq!(manifest["features"]["authorized_session_client"], true);
    assert_eq!(manifest["isolation"]["privileged_execution_in_dll"], false);
    assert_eq!(manifest["isolation"]["local_ipc_only"], true);

    assert_eq!(
        unsafe { dcc_cua_list_profiles_json_v1(handle, &mut out, &mut err) },
        DccCuaStatus::Ok
    );
    let profiles: Value = serde_json::from_str(&take_buffer_string(&mut out)).expect("json");
    assert!(!profiles["profiles"].as_array().expect("array").is_empty());

    let match_req = json!({
        "application_name": "blender.exe",
        "window_title": "Blender 4.3"
    })
    .to_string();
    assert_eq!(
        unsafe {
            dcc_cua_match_profile_json_v1(
                handle,
                match_req.as_ptr(),
                match_req.len(),
                &mut out,
                &mut err,
            )
        },
        DccCuaStatus::Ok
    );
    let matched: Value = serde_json::from_str(&take_buffer_string(&mut out)).expect("json");
    assert_eq!(matched["application_name"], "blender.exe");

    // Async invoke metadata.
    let state = Arc::new(CallbackState {
        done: Mutex::new(None),
        ready: Condvar::new(),
    });
    let mut op: *mut DccCuaOperation = std::ptr::null_mut();
    let method = b"metadata";
    assert_eq!(
        unsafe {
            dcc_cua_invoke_async_v1(
                handle,
                method.as_ptr(),
                method.len(),
                std::ptr::null(),
                0,
                Some(test_completion),
                Arc::as_ptr(&state) as *mut c_void,
                &mut op,
                &mut err,
            )
        },
        DccCuaStatus::Ok
    );
    assert!(!op.is_null());
    {
        let mut guard = state.done.lock().expect("lock");
        while guard.is_none() {
            guard = state.ready.wait(guard).expect("wait");
        }
        let (status, result_text, _) = guard.take().expect("result");
        assert_eq!(status, DccCuaStatus::Ok);
        let parsed: Value = serde_json::from_str(&result_text).expect("json");
        assert_eq!(parsed["name"], "dcc-cua-sdk");
    }
    unsafe {
        dcc_cua_operation_cancel_v1(op);
        dcc_cua_operation_release_v1(&mut op);
    }
    assert!(op.is_null());

    // Parameterless method rejects unknown fields fail-closed.
    let bad_params_state = Arc::new(CallbackState {
        done: Mutex::new(None),
        ready: Condvar::new(),
    });
    let mut bad_op: *mut DccCuaOperation = std::ptr::null_mut();
    let bad_params = br#"{"unknown":true}"#;
    assert_eq!(
        unsafe {
            dcc_cua_invoke_async_v1(
                handle,
                method.as_ptr(),
                method.len(),
                bad_params.as_ptr(),
                bad_params.len(),
                Some(test_completion),
                Arc::as_ptr(&bad_params_state) as *mut c_void,
                &mut bad_op,
                &mut err,
            )
        },
        DccCuaStatus::Ok
    );
    {
        let mut guard = bad_params_state.done.lock().expect("lock");
        while guard.is_none() {
            guard = bad_params_state.ready.wait(guard).expect("wait");
        }
        let (status, _, error_text) = guard.take().expect("error result");
        assert_eq!(status, DccCuaStatus::InvalidArgument);
        assert!(error_text.contains("no parameters"));
    }
    unsafe {
        dcc_cua_operation_release_v1(&mut bad_op);
    }

    // Async invoke uipi_routing for current PID.
    let uipi_state = Arc::new(CallbackState {
        done: Mutex::new(None),
        ready: Condvar::new(),
    });
    let mut uipi_op: *mut DccCuaOperation = std::ptr::null_mut();
    let uipi_method = b"uipi_routing";
    let uipi_params = json!({ "target_pid": std::process::id() }).to_string();
    assert_eq!(
        unsafe {
            dcc_cua_invoke_async_v1(
                handle,
                uipi_method.as_ptr(),
                uipi_method.len(),
                uipi_params.as_ptr(),
                uipi_params.len(),
                Some(test_completion),
                Arc::as_ptr(&uipi_state) as *mut c_void,
                &mut uipi_op,
                &mut err,
            )
        },
        DccCuaStatus::Ok
    );
    {
        let mut guard = uipi_state.done.lock().expect("lock");
        while guard.is_none() {
            guard = uipi_state.ready.wait(guard).expect("wait");
        }
        let (status, result_text, _) = guard.take().expect("uipi result");
        assert_eq!(status, DccCuaStatus::Ok);
        let parsed: Value = serde_json::from_str(&result_text).expect("json");
        assert_eq!(parsed["target_pid"], std::process::id());
        #[cfg(windows)]
        assert_eq!(parsed["decision"]["route"], "direct");
    }
    unsafe {
        dcc_cua_operation_release_v1(&mut uipi_op);
    }

    // Shutdown stops admission.
    let shutdown_state = Arc::new(CallbackState {
        done: Mutex::new(None),
        ready: Condvar::new(),
    });
    let mut shutdown_op: *mut DccCuaOperation = std::ptr::null_mut();
    assert_eq!(
        unsafe {
            dcc_cua_shutdown_v1(
                handle,
                Some(test_completion),
                Arc::as_ptr(&shutdown_state) as *mut c_void,
                &mut shutdown_op,
                &mut err,
            )
        },
        DccCuaStatus::Ok
    );
    {
        let mut guard = shutdown_state.done.lock().expect("lock");
        while guard.is_none() {
            guard = shutdown_state.ready.wait(guard).expect("wait");
        }
        let (status, result_text, _) = guard.take().expect("shutdown result");
        assert_eq!(status, DccCuaStatus::Ok);
        assert!(result_text.contains("\"shutdown\":true"));
    }
    unsafe {
        dcc_cua_operation_release_v1(&mut shutdown_op);
    }

    assert_eq!(
        unsafe { dcc_cua_is_available_v1(handle, &mut available, &mut err) },
        DccCuaStatus::Ok
    );
    assert!(!available);
    assert_eq!(
        unsafe { dcc_cua_metadata_json_v1(handle, &mut out, &mut err) },
        DccCuaStatus::Shutdown
    );
    let _ = take_buffer_string(&mut err);

    unsafe {
        dcc_cua_destroy_v1(&mut handle);
    }
    assert!(handle.is_null());
    // Double destroy must be harmless.
    unsafe {
        dcc_cua_destroy_v1(&mut handle);
    }
}

#[rstest]
fn c_header_declares_every_exported_abi_symbol() {
    let header = include_str!("../include/dcc_cua_abi.h");
    for symbol in [
        "dcc_cua_abi_version_v1",
        "dcc_cua_abi_is_compatible_v1",
        "dcc_cua_buffer_free_v1",
        "dcc_cua_create_v1",
        "dcc_cua_destroy_v1",
        "dcc_cua_is_available_v1",
        "dcc_cua_metadata_json_v1",
        "dcc_cua_feature_manifest_json_v1",
        "dcc_cua_list_profiles_json_v1",
        "dcc_cua_match_profile_json_v1",
        "dcc_cua_invoke_async_v1",
        "dcc_cua_shutdown_v1",
        "dcc_cua_operation_cancel_v1",
        "dcc_cua_operation_release_v1",
    ] {
        assert!(
            header.contains(symbol),
            "include/dcc_cua_abi.h is missing declaration for {symbol}"
        );
    }
}

fn invoke_async_blocking(
    handle: *mut DccCuaHandle,
    method: &str,
    params: &Value,
) -> (DccCuaStatus, String, String) {
    let state = Arc::new(CallbackState {
        done: Mutex::new(None),
        ready: Condvar::new(),
    });
    let mut op: *mut DccCuaOperation = std::ptr::null_mut();
    let mut err = DccCuaBuffer::empty();
    let params_str = params.to_string();
    let status = unsafe {
        dcc_cua_invoke_async_v1(
            handle,
            method.as_ptr(),
            method.len(),
            params_str.as_ptr(),
            params_str.len(),
            Some(test_completion),
            Arc::as_ptr(&state) as *mut c_void,
            &mut op,
            &mut err,
        )
    };
    assert_eq!(
        status,
        DccCuaStatus::Ok,
        "invoke_async failed synchronously"
    );
    let mut guard = state.done.lock().expect("lock");
    while guard.is_none() {
        guard = state.ready.wait(guard).expect("wait");
    }
    let result = guard.take().expect("callback result");
    unsafe {
        dcc_cua_operation_release_v1(&mut op);
    }
    result
}

async fn handle_mock_host_stream<S>(stream: S, expected_cap: &'static str)
where
    S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + Send + 'static,
{
    let (mut reader, mut writer) = tokio::io::split(stream);
    while let Ok(Some(bytes)) =
        dcc_cua_protocol::read_frame(&mut reader, dcc_cua_client::MAX_JSON_FRAME_BYTES).await
    {
        let req: Value = serde_json::from_slice(&bytes).expect("valid host request JSON");
        let request_id = req["request_id"].as_str().unwrap_or("").to_owned();
        let method = req["method"].as_str().unwrap_or("");
        let params = &req["params"];

        let resp = match method {
            "hello" => json!({
                "request_id": request_id,
                "type": "hello",
                "protocol_version": dcc_cua_client::HOST_PROTOCOL_VERSION,
                "connection_id": "conn-test-1",
                "capabilities": ["observe", "click", "cancel"],
            }),
            "open_session" => {
                let session_id = params["session_id"].as_str().unwrap_or("");
                json!({
                    "request_id": request_id,
                    "type": "ok",
                    "session_id": session_id,
                    "window_capability": expected_cap,
                    "target": {
                        "process_id": 4242,
                        "window_handle": 9001,
                        "window_title": "Blender 4.3"
                    }
                })
            }
            "observe" => {
                let cap = params["window_capability"].as_str().unwrap_or("");
                let grant_id = params["task_grant_id"].as_str().unwrap_or("");
                if cap != expected_cap || grant_id.is_empty() {
                    json!({
                        "request_id": request_id,
                        "type": "error",
                        "code": "unauthorized",
                        "message": "invalid session credentials",
                    })
                } else {
                    json!({
                        "request_id": request_id,
                        "type": "ok",
                        "observed": true,
                        "target_window_handle": 9001,
                    })
                }
            }
            "slow_observe" => {
                tokio::time::sleep(std::time::Duration::from_secs(5)).await;
                json!({
                    "request_id": request_id,
                    "type": "ok",
                    "observed": true,
                })
            }
            "stop_session" => json!({
                "request_id": request_id,
                "type": "ok",
                "stopped": true,
            }),
            other => json!({
                "request_id": request_id,
                "type": "error",
                "code": "unsupported_method",
                "message": format!("unsupported method {other}"),
            }),
        };
        let encoded = serde_json::to_vec(&resp).expect("serialize response");
        if dcc_cua_protocol::write_frame(
            &mut writer,
            &encoded,
            dcc_cua_client::MAX_JSON_FRAME_BYTES,
        )
        .await
        .is_err()
        {
            break;
        }
    }
}

fn spawn_mock_host_server() -> (String, tokio::runtime::Runtime) {
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .expect("mock host runtime");
    #[cfg(windows)]
    let endpoint = {
        let pipe_name = format!(
            r"\\.\pipe\dcc-cua-sdk-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        );
        let server_pipe_name = pipe_name.clone();
        rt.spawn(async move {
            use tokio::net::windows::named_pipe::ServerOptions;
            let mut first = true;
            loop {
                let server = ServerOptions::new()
                    .first_pipe_instance(first)
                    .create(&server_pipe_name)
                    .expect("create named pipe server");
                first = false;
                if server.connect().await.is_err() {
                    break;
                }
                tokio::spawn(handle_mock_host_stream(server, "wcap-secret-123"));
            }
        });
        pipe_name
    };
    #[cfg(unix)]
    let endpoint = {
        let dir = tempfile::tempdir().expect("tempdir").keep();
        let socket_path = dir.join("host.sock");
        let listener = std::os::unix::net::UnixListener::bind(&socket_path).expect("bind unix");
        listener.set_nonblocking(true).expect("nonblocking");
        let endpoint = socket_path.to_string_lossy().into_owned();
        rt.spawn(async move {
            let listener = tokio::net::UnixListener::from_std(listener).expect("tokio unix");
            loop {
                let Ok((stream, _)) = listener.accept().await else {
                    break;
                };
                tokio::spawn(handle_mock_host_stream(stream, "wcap-secret-123"));
            }
        });
        endpoint
    };
    (endpoint, rt)
}

#[rstest]
fn authorized_session_lifecycle_auth_capability_interrupt_and_close() {
    let (endpoint, _host_rt) = spawn_mock_host_server();
    let temp = tempfile::tempdir().expect("tempdir");
    let opts = json!({ "profile_store_root": temp.path() }).to_string();
    let mut handle: *mut DccCuaHandle = std::ptr::null_mut();
    let mut err = DccCuaBuffer::empty();
    assert_eq!(
        unsafe { dcc_cua_create_v1(opts.as_ptr(), opts.len(), &mut handle, &mut err) },
        DccCuaStatus::Ok
    );

    // 1. Missing task_grant_id fails closed with Unauthorized.
    let (status, _, err_text) = invoke_async_blocking(
        handle,
        "session_open",
        &json!({
            "session_id": "sess-bad",
            "endpoint": endpoint,
            "grant": {},
        }),
    );
    assert_eq!(status, DccCuaStatus::Unauthorized);
    assert!(err_text.contains("task_grant_id"));

    // 2. Missing required capability fails closed with CapabilityUnavailable.
    let (status, _, err_text) = invoke_async_blocking(
        handle,
        "session_open",
        &json!({
            "session_id": "sess-cap",
            "endpoint": endpoint,
            "grant": { "task_grant_id": "grant-1" },
            "required_capabilities": ["nonexistent_cap"],
        }),
    );
    assert_eq!(status, DccCuaStatus::CapabilityUnavailable);
    assert!(err_text.contains("nonexistent_cap"));

    // 3. Valid authorized session open returns exact target identity without leaking window_capability.
    let (status, result_text, err_text) = invoke_async_blocking(
        handle,
        "session_open",
        &json!({
            "session_id": "sess-1",
            "endpoint": endpoint,
            "grant": { "task_grant_id": "grant-1" },
            "required_capabilities": ["observe", "cancel"],
        }),
    );
    assert_eq!(status, DccCuaStatus::Ok, "session_open error: {err_text}");
    assert!(!result_text.contains("wcap-secret-123"));
    let opened: Value = serde_json::from_str(&result_text).expect("json");
    assert_eq!(opened["session_id"], "sess-1");
    assert_eq!(opened["task_grant_id"], "grant-1");
    assert_eq!(opened["target"]["process_id"], 4242);
    assert_eq!(opened["target"]["window_handle"], 9001);
    assert!(opened["startup_latency_ms"].as_u64().is_some());
    assert_eq!(opened["isolation"]["privileged_execution_in_dll"], false);

    // 4. Scoped session request automatically binds credentials and returns receipt.
    let (status, result_text, err_text) = invoke_async_blocking(
        handle,
        "session_request",
        &json!({
            "session_id": "sess-1",
            "method": "observe",
            "params": {},
        }),
    );
    assert_eq!(
        status,
        DccCuaStatus::Ok,
        "session_request error: {err_text}"
    );
    let receipt: Value = serde_json::from_str(&result_text).expect("json");
    assert_eq!(receipt["response"]["observed"], true);
    assert_eq!(receipt["task_grant_id"], "grant-1");
    assert!(receipt["latency_ms"].as_u64().is_some());

    // 5. Conflicting task_grant_id is rejected by LogicalTaskSession credential binding.
    let (status, _, err_text) = invoke_async_blocking(
        handle,
        "session_request",
        &json!({
            "session_id": "sess-1",
            "method": "observe",
            "params": { "task_grant_id": "grant-other" },
        }),
    );
    assert_ne!(status, DccCuaStatus::Ok);
    assert!(!err_text.is_empty());

    // 6. Close session cleanly.
    let (status, result_text, err_text) =
        invoke_async_blocking(handle, "session_close", &json!({ "session_id": "sess-1" }));
    assert_eq!(status, DccCuaStatus::Ok, "session_close error: {err_text}");
    let closed: Value = serde_json::from_str(&result_text).expect("json");
    assert_eq!(closed["closed"], true);

    // 7. Closed session is no longer queryable.
    let (status, _, _) =
        invoke_async_blocking(handle, "session_info", &json!({ "session_id": "sess-1" }));
    assert_eq!(status, DccCuaStatus::InvalidArgument);

    // 8. Interrupting an active slow request cancels it and fails closed.
    let (status, _, err_text) = invoke_async_blocking(
        handle,
        "session_open",
        &json!({
            "session_id": "sess-interrupt",
            "endpoint": endpoint,
            "grant": { "task_grant_id": "grant-2" },
        }),
    );
    assert_eq!(status, DccCuaStatus::Ok, "open error: {err_text}");

    let slow_state = Arc::new(CallbackState {
        done: Mutex::new(None),
        ready: Condvar::new(),
    });
    let mut slow_op: *mut DccCuaOperation = std::ptr::null_mut();
    let method = b"session_request";
    let params = json!({
        "session_id": "sess-interrupt",
        "method": "slow_observe",
        "params": {},
    })
    .to_string();
    assert_eq!(
        unsafe {
            dcc_cua_invoke_async_v1(
                handle,
                method.as_ptr(),
                method.len(),
                params.as_ptr(),
                params.len(),
                Some(test_completion),
                Arc::as_ptr(&slow_state) as *mut c_void,
                &mut slow_op,
                &mut err,
            )
        },
        DccCuaStatus::Ok
    );
    std::thread::sleep(std::time::Duration::from_millis(80));
    let (int_status, int_result, int_err) = invoke_async_blocking(
        handle,
        "session_interrupt",
        &json!({ "session_id": "sess-interrupt" }),
    );
    assert_eq!(int_status, DccCuaStatus::Ok, "interrupt error: {int_err}");
    let int_json: Value = serde_json::from_str(&int_result).expect("json");
    assert_eq!(int_json["interrupted_active_request"], true);

    {
        let mut guard = slow_state.done.lock().expect("lock");
        while guard.is_none() {
            guard = slow_state.ready.wait(guard).expect("wait");
        }
        let (status, _, _) = guard.take().expect("cancelled result");
        assert_eq!(status, DccCuaStatus::Cancelled);
    }
    unsafe {
        dcc_cua_operation_release_v1(&mut slow_op);
        dcc_cua_destroy_v1(&mut handle);
    }
}
