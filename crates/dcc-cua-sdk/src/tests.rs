use std::ffi::c_void;
use std::sync::{Arc, Condvar, Mutex};

use rstest::rstest;
use serde_json::{Value, json};

use crate::abi::{
    DccCuaAbiVersion, DccCuaBuffer, DccCuaHandle, DccCuaOperation, DccCuaStatus,
    dcc_cua_abi_is_compatible_v1, dcc_cua_abi_version_v1, dcc_cua_buffer_free_v1,
    dcc_cua_create_v1, dcc_cua_destroy_v1, dcc_cua_invoke_async_v1, dcc_cua_is_available_v1,
    dcc_cua_list_profiles_json_v1, dcc_cua_match_profile_json_v1, dcc_cua_metadata_json_v1,
    dcc_cua_operation_cancel_v1, dcc_cua_operation_release_v1, dcc_cua_shutdown_v1,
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
    assert_eq!(version.minor, 0);
    assert!(dcc_cua_abi_is_compatible_v1(1, 0));
    assert!(!dcc_cua_abi_is_compatible_v1(1, 1));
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
    assert!(metadata["profile_count"].as_u64().unwrap_or(0) > 0);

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
