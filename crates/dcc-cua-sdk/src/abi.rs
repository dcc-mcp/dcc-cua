use std::ffi::c_void;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use serde_json::json;

use crate::runtime::{
    ABI_MAJOR, ABI_MINOR, ABI_PATCH, CreateOptions, MatchProfileRequest, SdkRuntime,
};

const MAX_FFI_INPUT_BYTES: usize = 4 * 1024 * 1024;

#[repr(i32)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DccCuaStatus {
    Ok = 0,
    InvalidArgument = 1,
    NullPointer = 2,
    RuntimeUnavailable = 3,
    Shutdown = 4,
    Cancelled = 5,
    Internal = 6,
    Panic = 7,
    Unauthorized = 8,
    CapabilityUnavailable = 9,
    ProtocolError = 10,
}

#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DccCuaAbiVersion {
    pub struct_size: u32,
    pub major: u16,
    pub minor: u16,
    pub patch: u16,
    pub reserved: u16,
}

#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct DccCuaBuffer {
    pub data: *mut u8,
    pub len: usize,
    pub capacity: usize,
}

impl DccCuaBuffer {
    pub const fn empty() -> Self {
        Self {
            data: std::ptr::null_mut(),
            len: 0,
            capacity: 0,
        }
    }

    pub fn from_vec(mut bytes: Vec<u8>) -> Self {
        if bytes.is_empty() {
            return Self::empty();
        }
        let data = bytes.as_mut_ptr();
        let len = bytes.len();
        let capacity = bytes.capacity();
        std::mem::forget(bytes);
        Self {
            data,
            len,
            capacity,
        }
    }

    pub fn from_string(text: String) -> Self {
        Self::from_vec(text.into_bytes())
    }
}

pub type DccCuaCompletionV1 = extern "C" fn(
    context: *mut c_void,
    status: DccCuaStatus,
    result: DccCuaBuffer,
    error: DccCuaBuffer,
);

pub struct DccCuaHandle {
    runtime: SdkRuntime,
}

pub struct DccCuaOperation {
    cancelled: Arc<AtomicBool>,
}

struct SendContext(*mut c_void);

// SAFETY: C FFI completion callbacks explicitly own thread-safety of their opaque `void* context`.
unsafe impl Send for SendContext {}

fn clear_buffer_out(out: *mut DccCuaBuffer) {
    if !out.is_null() {
        // SAFETY: Caller provided a writable `DccCuaBuffer` out-pointer.
        unsafe {
            *out = DccCuaBuffer::empty();
        }
    }
}

fn write_error_out(out: *mut DccCuaBuffer, code: &str, message: impl Into<String>) {
    if !out.is_null() {
        let payload = json!({
            "error_code": code,
            "message": message.into(),
        })
        .to_string();
        // SAFETY: Caller provided a writable `DccCuaBuffer` out-pointer.
        unsafe {
            *out = DccCuaBuffer::from_string(payload);
        }
    }
}

fn write_json_out(out: *mut DccCuaBuffer, value: &serde_json::Value) -> DccCuaStatus {
    match serde_json::to_string(value) {
        Ok(text) => {
            // SAFETY: Caller validated `out` is non-null.
            unsafe {
                *out = DccCuaBuffer::from_string(text);
            }
            DccCuaStatus::Ok
        }
        Err(_) => DccCuaStatus::Internal,
    }
}

fn read_utf8_arg<'a>(ptr: *const u8, len: usize) -> Result<&'a str, (DccCuaStatus, &'static str)> {
    if len == 0 {
        return Ok("");
    }
    if ptr.is_null() {
        return Err((
            DccCuaStatus::NullPointer,
            "non-zero length with null buffer",
        ));
    }
    if len > MAX_FFI_INPUT_BYTES {
        return Err((
            DccCuaStatus::InvalidArgument,
            "input buffer exceeds maximum FFI size limit",
        ));
    }
    // SAFETY: Caller guarantees `ptr` is valid for `len` bytes for the duration of the FFI call.
    let bytes = unsafe { std::slice::from_raw_parts(ptr, len) };
    std::str::from_utf8(bytes).map_err(|_| (DccCuaStatus::InvalidArgument, "invalid UTF-8 input"))
}

fn ffi_guard(out_error: *mut DccCuaBuffer, body: impl FnOnce() -> DccCuaStatus) -> DccCuaStatus {
    match catch_unwind(AssertUnwindSafe(body)) {
        Ok(status) => status,
        Err(_) => {
            write_error_out(out_error, "panic", "internal panic across dcc-cua C ABI");
            DccCuaStatus::Panic
        }
    }
}

/// Reads the runtime ABI version into `out_version`.
///
/// # Safety
/// `out_version`, when non-null, must point to writable memory aligned for `DccCuaAbiVersion`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn dcc_cua_abi_version_v1(
    out_version: *mut DccCuaAbiVersion,
) -> DccCuaStatus {
    ffi_guard(std::ptr::null_mut(), || {
        if out_version.is_null() {
            return DccCuaStatus::NullPointer;
        }
        // SAFETY: Caller provided a valid writable `DccCuaAbiVersion` pointer.
        unsafe {
            *out_version = DccCuaAbiVersion {
                struct_size: std::mem::size_of::<DccCuaAbiVersion>() as u32,
                major: ABI_MAJOR,
                minor: ABI_MINOR,
                patch: ABI_PATCH,
                reserved: 0,
            };
        }
        DccCuaStatus::Ok
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn dcc_cua_abi_is_compatible_v1(major: u16, minor: u16) -> bool {
    catch_unwind(|| major == ABI_MAJOR && minor <= ABI_MINOR).unwrap_or(false)
}

/// Frees and clears a buffer allocated by this ABI.
///
/// # Safety
/// `buffer`, when non-null, must point to a `DccCuaBuffer` returned by this ABI or zeroed.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn dcc_cua_buffer_free_v1(buffer: *mut DccCuaBuffer) {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        if buffer.is_null() {
            return;
        }
        // SAFETY: Caller owns `buffer` and passed a valid pointer allocated by this ABI.
        let current = unsafe { *buffer };
        if !current.data.is_null() && current.capacity > 0 {
            // SAFETY: `current` was produced by `DccCuaBuffer::from_vec`.
            unsafe {
                let _ = Vec::from_raw_parts(current.data, current.len, current.capacity);
            }
        }
        // SAFETY: Zeroing the buffer makes repeated frees harmless.
        unsafe {
            *buffer = DccCuaBuffer::empty();
        }
    }));
}

/// Creates an in-process SDK handle.
///
/// # Safety
/// `options_json` must be valid for `options_len` readable bytes when `options_len > 0`.
/// `out_handle` and `out_error`, when non-null, must be valid writable pointers.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn dcc_cua_create_v1(
    options_json: *const u8,
    options_len: usize,
    out_handle: *mut *mut DccCuaHandle,
    out_error: *mut DccCuaBuffer,
) -> DccCuaStatus {
    clear_buffer_out(out_error);
    ffi_guard(out_error, || {
        if out_handle.is_null() {
            write_error_out(out_error, "null_pointer", "out_handle must not be null");
            return DccCuaStatus::NullPointer;
        }
        // SAFETY: `out_handle` is non-null.
        unsafe {
            *out_handle = std::ptr::null_mut();
        }
        let raw_options = match read_utf8_arg(options_json, options_len) {
            Ok(text) => text,
            Err((status, message)) => {
                write_error_out(out_error, "invalid_argument", message);
                return status;
            }
        };
        let options: CreateOptions = if raw_options.trim().is_empty() {
            CreateOptions::default()
        } else {
            let value: serde_json::Value = match serde_json::from_str(raw_options) {
                Ok(parsed) => parsed,
                Err(error) => {
                    write_error_out(
                        out_error,
                        "invalid_argument",
                        format!("invalid options_json: {error}"),
                    );
                    return DccCuaStatus::InvalidArgument;
                }
            };
            if !value.is_object() {
                write_error_out(
                    out_error,
                    "invalid_argument",
                    "options_json must be a JSON object",
                );
                return DccCuaStatus::InvalidArgument;
            }
            match serde_json::from_value(value) {
                Ok(parsed) => parsed,
                Err(error) => {
                    write_error_out(
                        out_error,
                        "invalid_argument",
                        format!("invalid options_json: {error}"),
                    );
                    return DccCuaStatus::InvalidArgument;
                }
            }
        };
        match SdkRuntime::create(options) {
            Ok(runtime) => {
                let boxed = Box::new(DccCuaHandle { runtime });
                // SAFETY: `out_handle` is non-null and transfers ownership to the caller.
                unsafe {
                    *out_handle = Box::into_raw(boxed);
                }
                DccCuaStatus::Ok
            }
            Err(error) => {
                write_error_out(out_error, "runtime_unavailable", error);
                DccCuaStatus::RuntimeUnavailable
            }
        }
    })
}

/// Destroys and clears an SDK handle.
///
/// # Safety
/// `handle`, when non-null, must point to a handle created by `dcc_cua_create_v1` or null,
/// and no concurrent calls may still be dereferencing that handle.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn dcc_cua_destroy_v1(handle: *mut *mut DccCuaHandle) {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        if handle.is_null() {
            return;
        }
        // SAFETY: Caller passes pointer to a handle created by `dcc_cua_create_v1`.
        let ptr = unsafe { *handle };
        if ptr.is_null() {
            return;
        }
        // SAFETY: Clearing caller pointer before dropping prevents double-destroy.
        unsafe {
            *handle = std::ptr::null_mut();
            let boxed = Box::from_raw(ptr);
            boxed.runtime.state.mark_shutdown();
        }
    }));
}

/// Reports whether the SDK handle still accepts operations.
///
/// # Safety
/// `handle` must be a live handle from `dcc_cua_create_v1` or null; `out_available` and
/// `out_error`, when non-null, must be valid writable pointers.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn dcc_cua_is_available_v1(
    handle: *mut DccCuaHandle,
    out_available: *mut bool,
    out_error: *mut DccCuaBuffer,
) -> DccCuaStatus {
    clear_buffer_out(out_error);
    ffi_guard(out_error, || {
        if handle.is_null() || out_available.is_null() {
            write_error_out(
                out_error,
                "null_pointer",
                "handle and out_available must not be null",
            );
            return DccCuaStatus::NullPointer;
        }
        // SAFETY: Both pointers were checked non-null.
        let available = unsafe { (*handle).runtime.state.is_available() };
        // SAFETY: `out_available` is non-null.
        unsafe {
            *out_available = available;
        }
        DccCuaStatus::Ok
    })
}

/// Returns runtime metadata as caller-owned UTF-8 JSON.
///
/// # Safety
/// `handle` must be a live handle from `dcc_cua_create_v1` or null; `out_json` and
/// `out_error`, when non-null, must be valid writable pointers.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn dcc_cua_metadata_json_v1(
    handle: *mut DccCuaHandle,
    out_json: *mut DccCuaBuffer,
    out_error: *mut DccCuaBuffer,
) -> DccCuaStatus {
    clear_buffer_out(out_json);
    clear_buffer_out(out_error);
    ffi_guard(out_error, || {
        if handle.is_null() || out_json.is_null() {
            write_error_out(
                out_error,
                "null_pointer",
                "handle and out_json must not be null",
            );
            return DccCuaStatus::NullPointer;
        }
        // SAFETY: `handle` is non-null.
        let state = unsafe { &(*handle).runtime.state };
        if !state.is_available() {
            write_error_out(out_error, "shutdown", "SDK runtime has been shut down");
            return DccCuaStatus::Shutdown;
        }
        write_json_out(out_json, &state.metadata_json())
    })
}

/// Returns the versioned SDK feature manifest and isolation boundaries as caller-owned UTF-8 JSON.
///
/// # Safety
/// `handle` must be a live handle from `dcc_cua_create_v1` or null; `out_json` and
/// `out_error`, when non-null, must be valid writable pointers.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn dcc_cua_feature_manifest_json_v1(
    handle: *mut DccCuaHandle,
    out_json: *mut DccCuaBuffer,
    out_error: *mut DccCuaBuffer,
) -> DccCuaStatus {
    clear_buffer_out(out_json);
    clear_buffer_out(out_error);
    ffi_guard(out_error, || {
        if handle.is_null() || out_json.is_null() {
            write_error_out(
                out_error,
                "null_pointer",
                "handle and out_json must not be null",
            );
            return DccCuaStatus::NullPointer;
        }
        // SAFETY: `handle` is non-null.
        let state = unsafe { &(*handle).runtime.state };
        if !state.is_available() {
            write_error_out(out_error, "shutdown", "SDK runtime has been shut down");
            return DccCuaStatus::Shutdown;
        }
        write_json_out(out_json, &state.feature_manifest_json())
    })
}

/// Lists ready semantic profiles as caller-owned UTF-8 JSON.
///
/// # Safety
/// `handle` must be a live handle from `dcc_cua_create_v1` or null; `out_json` and
/// `out_error`, when non-null, must be valid writable pointers.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn dcc_cua_list_profiles_json_v1(
    handle: *mut DccCuaHandle,
    out_json: *mut DccCuaBuffer,
    out_error: *mut DccCuaBuffer,
) -> DccCuaStatus {
    clear_buffer_out(out_json);
    clear_buffer_out(out_error);
    ffi_guard(out_error, || {
        if handle.is_null() || out_json.is_null() {
            write_error_out(
                out_error,
                "null_pointer",
                "handle and out_json must not be null",
            );
            return DccCuaStatus::NullPointer;
        }
        // SAFETY: `handle` is non-null.
        let state = unsafe { &(*handle).runtime.state };
        if !state.is_available() {
            write_error_out(out_error, "shutdown", "SDK runtime has been shut down");
            return DccCuaStatus::Shutdown;
        }
        write_json_out(out_json, &state.list_profiles_json())
    })
}

/// Matches a window descriptor against the in-process profile catalog.
///
/// # Safety
/// `handle` must be a live handle or null; `request_json` must be valid for `request_len`
/// readable bytes when `request_len > 0`; `out_json` and `out_error`, when non-null, must be
/// valid writable pointers.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn dcc_cua_match_profile_json_v1(
    handle: *mut DccCuaHandle,
    request_json: *const u8,
    request_len: usize,
    out_json: *mut DccCuaBuffer,
    out_error: *mut DccCuaBuffer,
) -> DccCuaStatus {
    clear_buffer_out(out_json);
    clear_buffer_out(out_error);
    ffi_guard(out_error, || {
        if handle.is_null() || out_json.is_null() {
            write_error_out(
                out_error,
                "null_pointer",
                "handle and out_json must not be null",
            );
            return DccCuaStatus::NullPointer;
        }
        // SAFETY: `handle` is non-null.
        let state = unsafe { &(*handle).runtime.state };
        if !state.is_available() {
            write_error_out(out_error, "shutdown", "SDK runtime has been shut down");
            return DccCuaStatus::Shutdown;
        }
        let raw_request = match read_utf8_arg(request_json, request_len) {
            Ok(text) if !text.trim().is_empty() => text,
            Ok(_) => {
                write_error_out(
                    out_error,
                    "invalid_argument",
                    "request_json must not be empty",
                );
                return DccCuaStatus::InvalidArgument;
            }
            Err((status, message)) => {
                write_error_out(out_error, "invalid_argument", message);
                return status;
            }
        };
        let value: serde_json::Value = match serde_json::from_str(raw_request) {
            Ok(parsed) => parsed,
            Err(error) => {
                write_error_out(
                    out_error,
                    "invalid_argument",
                    format!("invalid match_profile request: {error}"),
                );
                return DccCuaStatus::InvalidArgument;
            }
        };
        if !value.is_object() {
            write_error_out(
                out_error,
                "invalid_argument",
                "match_profile request must be a JSON object",
            );
            return DccCuaStatus::InvalidArgument;
        }
        let request: MatchProfileRequest = match serde_json::from_value(value) {
            Ok(parsed) => parsed,
            Err(error) => {
                write_error_out(
                    out_error,
                    "invalid_argument",
                    format!("invalid match_profile request: {error}"),
                );
                return DccCuaStatus::InvalidArgument;
            }
        };
        write_json_out(out_json, &state.match_profile_json(&request))
    })
}

/// Invokes an SDK method asynchronously on the handle's runtime.
///
/// # Safety
/// `handle` must be a live handle or null; `method`/`params_json` must be valid for their
/// respective lengths when non-zero; `context` must remain valid until `callback` finishes;
/// `out_operation` and `out_error`, when non-null, must be valid writable pointers.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn dcc_cua_invoke_async_v1(
    handle: *mut DccCuaHandle,
    method: *const u8,
    method_len: usize,
    params_json: *const u8,
    params_len: usize,
    callback: Option<DccCuaCompletionV1>,
    context: *mut c_void,
    out_operation: *mut *mut DccCuaOperation,
    out_error: *mut DccCuaBuffer,
) -> DccCuaStatus {
    clear_buffer_out(out_error);
    ffi_guard(out_error, || {
        if !out_operation.is_null() {
            // SAFETY: Clearing out_operation up front on every path.
            unsafe {
                *out_operation = std::ptr::null_mut();
            }
        }
        let Some(callback) = callback else {
            write_error_out(out_error, "null_pointer", "callback must not be null");
            return DccCuaStatus::NullPointer;
        };
        if handle.is_null() || out_operation.is_null() {
            write_error_out(
                out_error,
                "null_pointer",
                "handle and out_operation must not be null",
            );
            return DccCuaStatus::NullPointer;
        }
        // SAFETY: `handle` is non-null.
        let runtime = unsafe { &(*handle).runtime };
        let state = Arc::clone(&runtime.state);
        if !state.is_available() {
            write_error_out(out_error, "shutdown", "SDK runtime has been shut down");
            return DccCuaStatus::Shutdown;
        }
        let method_name = match read_utf8_arg(method, method_len) {
            Ok(text) if !text.trim().is_empty() => text.to_owned(),
            Ok(_) => {
                write_error_out(out_error, "invalid_argument", "method must not be empty");
                return DccCuaStatus::InvalidArgument;
            }
            Err((status, message)) => {
                write_error_out(out_error, "invalid_argument", message);
                return status;
            }
        };
        let params_text = match read_utf8_arg(params_json, params_len) {
            Ok(text) => text.to_owned(),
            Err((status, message)) => {
                write_error_out(out_error, "invalid_argument", message);
                return status;
            }
        };

        let cancelled = Arc::new(AtomicBool::new(false));
        let op = Box::new(DccCuaOperation {
            cancelled: Arc::clone(&cancelled),
        });
        // SAFETY: `out_operation` is non-null.
        unsafe {
            *out_operation = Box::into_raw(op);
        }

        let in_flight_guard = state.track_in_flight();
        let send_ctx = SendContext(context);
        runtime.tokio.spawn(async move {
            let _guard = in_flight_guard;
            let ctx = send_ctx;
            if cancelled.load(Ordering::SeqCst) {
                callback(
                    ctx.0,
                    DccCuaStatus::Cancelled,
                    DccCuaBuffer::empty(),
                    DccCuaBuffer::from_string(
                        json!({"error_code": "cancelled", "message": "operation cancelled"})
                            .to_string(),
                    ),
                );
                return;
            }
            match state
                .dispatch_method_async(&method_name, &params_text, Arc::clone(&cancelled))
                .await
            {
                Ok(value) => {
                    if cancelled.load(Ordering::SeqCst) {
                        callback(
                            ctx.0,
                            DccCuaStatus::Cancelled,
                            DccCuaBuffer::empty(),
                            DccCuaBuffer::from_string(
                                json!({"error_code": "cancelled", "message": "operation cancelled"})
                                    .to_string(),
                            ),
                        );
                    } else {
                        callback(
                            ctx.0,
                            DccCuaStatus::Ok,
                            DccCuaBuffer::from_string(value.to_string()),
                            DccCuaBuffer::empty(),
                        );
                    }
                }
                Err(error) => {
                    callback(
                        ctx.0,
                        error.status,
                        DccCuaBuffer::empty(),
                        DccCuaBuffer::from_string(
                            json!({"error_code": error.code, "message": error.message})
                                .to_string(),
                        ),
                    );
                }
            }
        });
        DccCuaStatus::Ok
    })
}

/// Stops admission on `handle` and notifies `callback` asynchronously.
///
/// # Safety
/// `handle` must be a live handle or null; `context` must remain valid until `callback`
/// finishes; `out_operation` and `out_error`, when non-null, must be valid writable pointers.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn dcc_cua_shutdown_v1(
    handle: *mut DccCuaHandle,
    callback: Option<DccCuaCompletionV1>,
    context: *mut c_void,
    out_operation: *mut *mut DccCuaOperation,
    out_error: *mut DccCuaBuffer,
) -> DccCuaStatus {
    clear_buffer_out(out_error);
    ffi_guard(out_error, || {
        if !out_operation.is_null() {
            // SAFETY: Clearing out_operation up front.
            unsafe {
                *out_operation = std::ptr::null_mut();
            }
        }
        let Some(callback) = callback else {
            write_error_out(out_error, "null_pointer", "callback must not be null");
            return DccCuaStatus::NullPointer;
        };
        if handle.is_null() || out_operation.is_null() {
            write_error_out(
                out_error,
                "null_pointer",
                "handle and out_operation must not be null",
            );
            return DccCuaStatus::NullPointer;
        }
        // SAFETY: `handle` is non-null.
        let runtime = unsafe { &(*handle).runtime };
        let state = Arc::clone(&runtime.state);
        state.mark_shutdown();

        let cancelled = Arc::new(AtomicBool::new(false));
        let op = Box::new(DccCuaOperation {
            cancelled: Arc::clone(&cancelled),
        });
        // SAFETY: `out_operation` is non-null.
        unsafe {
            *out_operation = Box::into_raw(op);
        }

        let send_ctx = SendContext(context);
        runtime.tokio.spawn(async move {
            let ctx = send_ctx;
            state.wait_drained().await;
            state.sessions.close_all().await;
            callback(
                ctx.0,
                DccCuaStatus::Ok,
                DccCuaBuffer::from_string(json!({ "shutdown": true }).to_string()),
                DccCuaBuffer::empty(),
            );
        });
        DccCuaStatus::Ok
    })
}

/// Requests cooperative cancellation of an asynchronous operation.
///
/// # Safety
/// `operation`, when non-null, must be a live token returned by this ABI.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn dcc_cua_operation_cancel_v1(operation: *mut DccCuaOperation) {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        if operation.is_null() {
            return;
        }
        // SAFETY: Caller passes a live operation handle.
        unsafe {
            (*operation).cancelled.store(true, Ordering::SeqCst);
        }
    }));
}

/// Releases and clears an operation token.
///
/// # Safety
/// `operation`, when non-null, must point to a token created by this ABI or null.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn dcc_cua_operation_release_v1(operation: *mut *mut DccCuaOperation) {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        if operation.is_null() {
            return;
        }
        // SAFETY: Caller passes pointer to an operation handle created by this ABI.
        let ptr = unsafe { *operation };
        if ptr.is_null() {
            return;
        }
        // SAFETY: Clearing caller pointer before dropping prevents double-release.
        unsafe {
            *operation = std::ptr::null_mut();
            let _ = Box::from_raw(ptr);
        }
    }));
}
