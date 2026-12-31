use std::ffi::c_void;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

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
                            json!({"error_code": error.code, "message": error.message}).to_string(),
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

/* ---------------- Native In-Process Session API (ABI v1.1+) ---------------- */

pub const DCC_CUA_FRAME_FORMAT_BGRA8: u32 = 0;
pub const DCC_CUA_FRAME_FORMAT_JPEG: u32 = 1;

pub struct DccCuaSession {
    inner: std::sync::Mutex<crate::native::NativeSession>,
    human_interrupted: Arc<AtomicBool>,
    self_escape_held: Arc<AtomicUsize>,
    closing: AtomicBool,
}

/// Acquire a strong `Arc<DccCuaSession>` reference from a raw caller pointer
/// without transferring ownership away from the caller.
///
/// # Safety
/// `session` must be null or a valid pointer produced by `Arc::into_raw` in
/// `dcc_cua_session_open_v1` that has not yet had its caller reference freed.
unsafe fn borrow_session_arc(session: *mut DccCuaSession) -> Option<Arc<DccCuaSession>> {
    if session.is_null() {
        return None;
    }
    // SAFETY: Caller guarantees the pointer retains at least one live `Arc` count.
    unsafe {
        Arc::increment_strong_count(session);
        Some(Arc::from_raw(session))
    }
}

#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct DccCuaFrame {
    pub width: u32,
    pub height: u32,
    pub bounds_x: i32,
    pub bounds_y: i32,
    pub bounds_w: i32,
    pub bounds_h: i32,
    pub dpi: u32,
    pub format: u32,
    pub sequence: u64,
    pub capture_ms: u64,
    pub reused_cached: bool,
    pub data: DccCuaBuffer,
}

impl DccCuaFrame {
    pub const fn empty() -> Self {
        Self {
            width: 0,
            height: 0,
            bounds_x: 0,
            bounds_y: 0,
            bounds_w: 0,
            bounds_h: 0,
            dpi: 96,
            format: DCC_CUA_FRAME_FORMAT_BGRA8,
            sequence: 0,
            capture_ms: 0,
            reused_cached: false,
            data: DccCuaBuffer::empty(),
        }
    }
}

pub type DccCuaTrajectoryEvent = crate::native::TrajectoryEvent;

pub type DccCuaTrajectoryCallbackV1 =
    extern "C" fn(context: *mut c_void, event: *const DccCuaTrajectoryEvent);

/// Enumerates visible top-level windows directly in-process.
///
/// # Safety
/// `out_json` and `out_error`, when non-null, must point to writable `DccCuaBuffer` memory.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn dcc_cua_list_windows_json_v1(
    filter_pid: u32,
    filter_hwnd: u64,
    out_json: *mut DccCuaBuffer,
    out_error: *mut DccCuaBuffer,
) -> DccCuaStatus {
    clear_buffer_out(out_json);
    clear_buffer_out(out_error);
    ffi_guard(out_error, || {
        if out_json.is_null() {
            write_error_out(out_error, "null_pointer", "out_json must not be null");
            return DccCuaStatus::NullPointer;
        }
        let windows = crate::native::list_visible_windows(
            (filter_pid != 0).then_some(filter_pid),
            (filter_hwnd != 0).then_some(filter_hwnd),
        );
        write_json_out(out_json, &json!({ "windows": windows }))
    })
}

/// Activates the exact `(pid, hwnd)` window directly in-process.
///
/// # Safety
/// `out_foreground` and `out_error`, when non-null, must be valid writable pointers.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn dcc_cua_activate_window_v1(
    pid: u32,
    hwnd: u64,
    out_foreground: *mut bool,
    out_error: *mut DccCuaBuffer,
) -> DccCuaStatus {
    clear_buffer_out(out_error);
    ffi_guard(out_error, || {
        if out_foreground.is_null() {
            write_error_out(out_error, "null_pointer", "out_foreground must not be null");
            return DccCuaStatus::NullPointer;
        }
        match crate::native::activate_window_by_id(pid, hwnd) {
            Ok(fg) => {
                // SAFETY: `out_foreground` was validated non-null.
                unsafe {
                    *out_foreground = fg;
                }
                DccCuaStatus::Ok
            }
            Err(err) => {
                write_error_out(out_error, "activate_failed", err.to_string());
                DccCuaStatus::InvalidArgument
            }
        }
    })
}

/// Opens an in-process native CUA session bound to `(pid, hwnd)`.
///
/// # Safety
/// `config_json` must be valid for `config_len` bytes when `config_len > 0`.
/// `out_session` and `out_error`, when non-null, must be valid writable pointers.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn dcc_cua_session_open_v1(
    pid: u32,
    hwnd: u64,
    config_json: *const u8,
    config_len: usize,
    out_session: *mut *mut DccCuaSession,
    out_error: *mut DccCuaBuffer,
) -> DccCuaStatus {
    clear_buffer_out(out_error);
    ffi_guard(out_error, || {
        if !out_session.is_null() {
            // SAFETY: Clear out_session up front.
            unsafe {
                *out_session = std::ptr::null_mut();
            }
        }
        if out_session.is_null() {
            write_error_out(out_error, "null_pointer", "out_session must not be null");
            return DccCuaStatus::NullPointer;
        }
        let cfg_text = match read_utf8_arg(config_json, config_len) {
            Ok(text) => text,
            Err((status, msg)) => {
                write_error_out(out_error, "invalid_argument", msg);
                return status;
            }
        };
        let config: crate::native::NativeSessionConfig = if cfg_text.trim().is_empty() {
            crate::native::NativeSessionConfig::default()
        } else {
            match serde_json::from_str(cfg_text) {
                Ok(parsed) => parsed,
                Err(err) => {
                    write_error_out(
                        out_error,
                        "invalid_argument",
                        format!("invalid NativeSessionConfig JSON: {err}"),
                    );
                    return DccCuaStatus::InvalidArgument;
                }
            }
        };
        match crate::native::NativeSession::open(pid, hwnd, config) {
            Ok(session) => {
                let human_interrupted = session.human_interrupted_flag();
                let self_escape_held = session.self_escape_held_flag();
                let arc = Arc::new(DccCuaSession {
                    inner: std::sync::Mutex::new(session),
                    human_interrupted,
                    self_escape_held,
                    closing: AtomicBool::new(false),
                });
                // SAFETY: `out_session` was checked non-null.
                unsafe {
                    *out_session = Arc::into_raw(arc) as *mut DccCuaSession;
                }
                DccCuaStatus::Ok
            }
            Err(err) => {
                write_error_out(out_error, "session_open_failed", err.to_string());
                DccCuaStatus::InvalidArgument
            }
        }
    })
}

/// Closes and frees a `DccCuaSession` handle. Repeated calls are harmless.
///
/// # Safety
/// `session`, when non-null, must point to a handle created by `dcc_cua_session_open_v1` or null.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn dcc_cua_session_close_v1(session: *mut *mut DccCuaSession) {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        if session.is_null() {
            return;
        }
        // SAFETY: Caller passes pointer to a live session handle.
        let ptr = unsafe { *session };
        if ptr.is_null() {
            return;
        }
        // SAFETY: Clear caller pointer before dropping its Arc reference so
        // concurrent/re-entrant callbacks holding a clone never see UAF.
        unsafe {
            *session = std::ptr::null_mut();
            let arc = Arc::from_raw(ptr);
            arc.closing.store(true, Ordering::Release);
            drop(arc);
        }
    }));
}

/// Registers a trusted companion overlay PID/HWND on `session`.
///
/// # Safety
/// `session` must be a live handle; `out_error`, when non-null, must be writable.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn dcc_cua_session_register_overlay_v1(
    session: *mut DccCuaSession,
    overlay_pid: u32,
    overlay_hwnd: u64,
    out_error: *mut DccCuaBuffer,
) -> DccCuaStatus {
    clear_buffer_out(out_error);
    ffi_guard(out_error, || {
        let Some(sess_arc) = (unsafe { borrow_session_arc(session) }) else {
            write_error_out(out_error, "null_pointer", "session must not be null");
            return DccCuaStatus::NullPointer;
        };
        if sess_arc.closing.load(Ordering::Acquire) {
            write_error_out(out_error, "shutdown", "session is closing or closed");
            return DccCuaStatus::Shutdown;
        }
        let Ok(mut sess) = sess_arc.inner.lock() else {
            write_error_out(out_error, "internal", "session lock poisoned");
            return DccCuaStatus::Internal;
        };
        if overlay_pid != 0 {
            sess.register_trusted_overlay_pid(overlay_pid);
        }
        if overlay_hwnd != 0 {
            sess.register_trusted_overlay_hwnd(overlay_hwnd);
        }
        DccCuaStatus::Ok
    })
}

/// Grabs one zero-copy BGRA8 or SIMD WIC JPEG frame from `session`.
///
/// # Safety
/// `session` must be a live handle; `out_frame` and `out_error` must be writable when non-null.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn dcc_cua_session_grab_frame_v1(
    session: *mut DccCuaSession,
    timeout_ms: u32,
    jpeg_quality: f32,
    out_frame: *mut DccCuaFrame,
    out_error: *mut DccCuaBuffer,
) -> DccCuaStatus {
    clear_buffer_out(out_error);
    ffi_guard(out_error, || {
        if !out_frame.is_null() {
            // SAFETY: Clear out_frame up front.
            unsafe {
                *out_frame = DccCuaFrame::empty();
            }
        }
        if session.is_null() || out_frame.is_null() {
            write_error_out(
                out_error,
                "null_pointer",
                "session and out_frame must not be null",
            );
            return DccCuaStatus::NullPointer;
        }
        let Some(sess_arc) = (unsafe { borrow_session_arc(session) }) else {
            write_error_out(
                out_error,
                "null_pointer",
                "session and out_frame must not be null",
            );
            return DccCuaStatus::NullPointer;
        };
        if sess_arc.closing.load(Ordering::Acquire) {
            write_error_out(out_error, "shutdown", "session is closing or closed");
            return DccCuaStatus::Shutdown;
        }
        let Ok(mut sess) = sess_arc.inner.lock() else {
            write_error_out(out_error, "internal", "session lock poisoned");
            return DccCuaStatus::Internal;
        };
        let frame = match sess.grab_frame(timeout_ms) {
            Ok(frame) => frame,
            Err(err) => {
                write_error_out(out_error, "capture_failed", err.to_string());
                return DccCuaStatus::RuntimeUnavailable;
            }
        };
        let (format, bytes) = if jpeg_quality > 0.0 {
            match frame.encode_jpeg(jpeg_quality.clamp(0.1, 1.0)) {
                Ok(jpeg) => (DCC_CUA_FRAME_FORMAT_JPEG, jpeg),
                Err(err) => {
                    write_error_out(out_error, "encode_failed", err);
                    return DccCuaStatus::Internal;
                }
            }
        } else {
            (
                DCC_CUA_FRAME_FORMAT_BGRA8,
                std::sync::Arc::unwrap_or_clone(frame.bgra),
            )
        };
        // SAFETY: `out_frame` was checked non-null.
        unsafe {
            *out_frame = DccCuaFrame {
                width: frame.width,
                height: frame.height,
                bounds_x: frame.bounds[0],
                bounds_y: frame.bounds[1],
                bounds_w: frame.bounds[2],
                bounds_h: frame.bounds[3],
                dpi: frame.dpi,
                format,
                sequence: frame.sequence,
                capture_ms: frame.capture_ms,
                reused_cached: frame.reused_cached,
                data: DccCuaBuffer::from_vec(bytes),
            };
        }
        DccCuaStatus::Ok
    })
}

/// Frees and clears a `DccCuaFrame` returned by `dcc_cua_session_grab_frame_v1`.
///
/// # Safety
/// `frame`, when non-null, must point to a `DccCuaFrame` returned by this ABI or zeroed.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn dcc_cua_frame_free_v1(frame: *mut DccCuaFrame) {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        if frame.is_null() {
            return;
        }
        // SAFETY: `frame` was checked non-null.
        unsafe {
            dcc_cua_buffer_free_v1(&raw mut (*frame).data);
            *frame = DccCuaFrame::empty();
        }
    }));
}

/// Executes one declarative `NativeAction` JSON payload on `session`.
///
/// # Safety
/// `session` must be a live handle; `action_json` must be valid for `action_len` bytes;
/// `out_result_json` and `out_error`, when non-null, must be writable.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn dcc_cua_session_execute_json_v1(
    session: *mut DccCuaSession,
    action_json: *const u8,
    action_len: usize,
    callback: Option<DccCuaTrajectoryCallbackV1>,
    context: *mut c_void,
    out_result_json: *mut DccCuaBuffer,
    out_error: *mut DccCuaBuffer,
) -> DccCuaStatus {
    clear_buffer_out(out_result_json);
    clear_buffer_out(out_error);
    ffi_guard(out_error, || {
        if session.is_null() || out_result_json.is_null() {
            write_error_out(
                out_error,
                "null_pointer",
                "session and out_result_json must not be null",
            );
            return DccCuaStatus::NullPointer;
        }
        let text = match read_utf8_arg(action_json, action_len) {
            Ok(t) => t,
            Err((status, msg)) => {
                write_error_out(out_error, "invalid_argument", msg);
                return status;
            }
        };
        let action: crate::native::NativeAction = match serde_json::from_str(text) {
            Ok(a) => a,
            Err(err) => {
                write_error_out(
                    out_error,
                    "invalid_argument",
                    format!("invalid NativeAction JSON: {err}"),
                );
                return DccCuaStatus::InvalidArgument;
            }
        };
        // Retain a strong Arc clone for the full execute call so a callback
        // calling `dcc_cua_session_close_v1` defers deallocation until return.
        let Some(sess_arc) = (unsafe { borrow_session_arc(session) }) else {
            write_error_out(
                out_error,
                "null_pointer",
                "session and out_result_json must not be null",
            );
            return DccCuaStatus::NullPointer;
        };
        if sess_arc.closing.load(Ordering::Acquire) {
            write_error_out(out_error, "shutdown", "session is closing or closed");
            return DccCuaStatus::Shutdown;
        }
        let mut sess = match sess_arc.inner.try_lock() {
            Ok(guard) => guard,
            Err(std::sync::TryLockError::WouldBlock) => {
                write_error_out(
                    out_error,
                    "invalid_argument",
                    "session is busy (re-entrant execute is not supported)",
                );
                return DccCuaStatus::InvalidArgument;
            }
            Err(std::sync::TryLockError::Poisoned(_)) => {
                write_error_out(out_error, "internal", "session lock poisoned");
                return DccCuaStatus::Internal;
            }
        };
        let mut trampoline = |ev: DccCuaTrajectoryEvent| {
            if let Some(cb) = callback {
                cb(context, &raw const ev);
            }
        };
        let sink: Option<&mut dyn FnMut(DccCuaTrajectoryEvent)> =
            callback.map(|_| &mut trampoline as &mut dyn FnMut(DccCuaTrajectoryEvent));
        match sess.execute(&action, sink) {
            Ok(result) => {
                let value =
                    serde_json::to_value(&result).unwrap_or_else(|_| json!({ "ok": false }));
                write_json_out(out_result_json, &value)
            }
            Err(err) => {
                write_error_out(out_error, "execute_failed", err.to_string());
                DccCuaStatus::RuntimeUnavailable
            }
        }
    })
}

/// Checks whether human takeover or Escape interrupted `session`.
///
/// # Safety
/// `session` must be a live handle; `out_interrupted` and `out_error` must be writable.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn dcc_cua_session_human_interrupted_v1(
    session: *mut DccCuaSession,
    out_interrupted: *mut bool,
    out_error: *mut DccCuaBuffer,
) -> DccCuaStatus {
    clear_buffer_out(out_error);
    ffi_guard(out_error, || {
        if session.is_null() || out_interrupted.is_null() {
            write_error_out(
                out_error,
                "null_pointer",
                "session and out_interrupted must not be null",
            );
            return DccCuaStatus::NullPointer;
        }
        let Some(sess_arc) = (unsafe { borrow_session_arc(session) }) else {
            write_error_out(
                out_error,
                "null_pointer",
                "session and out_interrupted must not be null",
            );
            return DccCuaStatus::NullPointer;
        };
        // Lock-free read matching `NativeSession::human_interrupted()` so
        // trajectory callbacks can poll both pointer takeover and physical Escape.
        let interrupted = sess_arc.human_interrupted.load(Ordering::Acquire)
            || (sess_arc.self_escape_held.load(Ordering::Acquire) == 0
                && crate::native::escape_pressed_now());
        // SAFETY: `out_interrupted` was checked non-null.
        unsafe {
            *out_interrupted = interrupted;
        }
        DccCuaStatus::Ok
    })
}

/// Clears the latched human-interrupted state on `session`.
///
/// # Safety
/// `session` must be a live handle; `out_error`, when non-null, must be writable.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn dcc_cua_session_reset_interrupt_v1(
    session: *mut DccCuaSession,
    out_error: *mut DccCuaBuffer,
) -> DccCuaStatus {
    clear_buffer_out(out_error);
    ffi_guard(out_error, || {
        if session.is_null() {
            write_error_out(out_error, "null_pointer", "session must not be null");
            return DccCuaStatus::NullPointer;
        }
        let Some(sess_arc) = (unsafe { borrow_session_arc(session) }) else {
            write_error_out(out_error, "null_pointer", "session must not be null");
            return DccCuaStatus::NullPointer;
        };
        // Lock-free reset so trajectory callbacks can clear interruption without deadlocking.
        sess_arc.human_interrupted.store(false, Ordering::Release);
        DccCuaStatus::Ok
    })
}

/* ---------------- Installed Apps, Launch, Wait & GPU Capabilities (ABI v1.2+) ---------------- */

/// Enumerate installed desktop applications in-process, returning the warm
/// cache (`< 1 ms`) when `use_warm_cache` is true and fresh, or scanning
/// directly and refreshing the shared cache with zero `dcc-cua.exe` spawn.
///
/// # Safety
/// `out_json` and `out_error`, when non-null, must point to writable `DccCuaBuffer`s.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn dcc_cua_list_installed_apps_json_v1(
    use_warm_cache: bool,
    out_json: *mut DccCuaBuffer,
    out_error: *mut DccCuaBuffer,
) -> DccCuaStatus {
    clear_buffer_out(out_json);
    clear_buffer_out(out_error);
    ffi_guard(out_error, || {
        if out_json.is_null() {
            write_error_out(out_error, "null_pointer", "out_json must not be null");
            return DccCuaStatus::NullPointer;
        }
        let catalog = crate::native::list_installed_apps(use_warm_cache);
        let value = serde_json::to_value(&catalog).unwrap_or_else(|_| json!({ "apps": [] }));
        write_json_out(out_json, &value)
    })
}

/// Launch an application directly in-process via platform APIs (zero sidecar spawn).
///
/// # Safety
/// `request_json` must be valid for `request_len` bytes; output pointers must be writable.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn dcc_cua_launch_app_json_v1(
    request_json: *const u8,
    request_len: usize,
    out_json: *mut DccCuaBuffer,
    out_error: *mut DccCuaBuffer,
) -> DccCuaStatus {
    clear_buffer_out(out_json);
    clear_buffer_out(out_error);
    ffi_guard(out_error, || {
        if out_json.is_null() {
            write_error_out(out_error, "null_pointer", "out_json must not be null");
            return DccCuaStatus::NullPointer;
        }
        let text = match read_utf8_arg(request_json, request_len) {
            Ok(t) => t,
            Err((status, msg)) => {
                write_error_out(out_error, "invalid_argument", msg);
                return status;
            }
        };
        let req: crate::native::LaunchAppRequest = match serde_json::from_str(text) {
            Ok(r) => r,
            Err(err) => {
                write_error_out(
                    out_error,
                    "invalid_argument",
                    format!("invalid LaunchAppRequest JSON: {err}"),
                );
                return DccCuaStatus::InvalidArgument;
            }
        };
        match crate::native::launch_app(&req) {
            Ok(res) => {
                let value = serde_json::to_value(&res).unwrap_or_else(|_| json!({ "ok": true }));
                write_json_out(out_json, &value)
            }
            Err(err) => {
                write_error_out(out_error, "launch_failed", err);
                DccCuaStatus::RuntimeUnavailable
            }
        }
    })
}

/// Wait in-process for a visible top-level window matching `WaitForWindowQuery` JSON.
///
/// # Safety
/// `query_json` must be valid for `query_len` bytes; output pointers must be writable.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn dcc_cua_wait_for_window_json_v1(
    query_json: *const u8,
    query_len: usize,
    out_json: *mut DccCuaBuffer,
    out_error: *mut DccCuaBuffer,
) -> DccCuaStatus {
    clear_buffer_out(out_json);
    clear_buffer_out(out_error);
    ffi_guard(out_error, || {
        if out_json.is_null() {
            write_error_out(out_error, "null_pointer", "out_json must not be null");
            return DccCuaStatus::NullPointer;
        }
        let text = match read_utf8_arg(query_json, query_len) {
            Ok(t) => t,
            Err((status, msg)) => {
                write_error_out(out_error, "invalid_argument", msg);
                return status;
            }
        };
        let query: crate::native::WaitForWindowQuery = match serde_json::from_str(text) {
            Ok(q) => q,
            Err(err) => {
                write_error_out(
                    out_error,
                    "invalid_argument",
                    format!("invalid WaitForWindowQuery JSON: {err}"),
                );
                return DccCuaStatus::InvalidArgument;
            }
        };
        let found = crate::native::wait_for_window(&query);
        let value = json!({
            "found": found.is_some(),
            "window": found,
        });
        write_json_out(out_json, &value)
    })
}

/// Inspect platform GPU hardware encoder inventory (Media Foundation NVENC/QSV/AMF),
/// WGC/WIC availability, and shared warm-cache / resident-host readiness.
///
/// # Safety
/// `out_json` and `out_error`, when non-null, must point to writable `DccCuaBuffer`s.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn dcc_cua_runtime_capabilities_json_v1(
    out_json: *mut DccCuaBuffer,
    out_error: *mut DccCuaBuffer,
) -> DccCuaStatus {
    clear_buffer_out(out_json);
    clear_buffer_out(out_error);
    ffi_guard(out_error, || {
        if out_json.is_null() {
            write_error_out(out_error, "null_pointer", "out_json must not be null");
            return DccCuaStatus::NullPointer;
        }
        let caps = crate::native::probe_runtime_capabilities();
        let value = serde_json::to_value(&caps).unwrap_or_else(|_| json!({}));
        write_json_out(out_json, &value)
    })
}

/// Open a validated `http://` or `https://` URL directly in the user's default
/// browser in-process (zero sidecar or shell spawn).
///
/// # Safety
/// `url_ptr` must be valid UTF-8 for `url_len` bytes; `out_error` must be writable when non-null.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn dcc_cua_open_url_v1(
    url_ptr: *const u8,
    url_len: usize,
    out_error: *mut DccCuaBuffer,
) -> DccCuaStatus {
    clear_buffer_out(out_error);
    ffi_guard(out_error, || {
        let url = match read_utf8_arg(url_ptr, url_len) {
            Ok(t) => t,
            Err((status, msg)) => {
                write_error_out(out_error, "invalid_argument", msg);
                return status;
            }
        };
        match crate::native::open_url(url) {
            Ok(()) => DccCuaStatus::Ok,
            Err(err) => {
                let is_runtime_err = err.contains("ShellExecuteW")
                    || err.contains("currently implemented for Windows");
                if is_runtime_err {
                    write_error_out(out_error, "open_url_failed", err);
                    DccCuaStatus::RuntimeUnavailable
                } else {
                    write_error_out(out_error, "invalid_argument", err);
                    DccCuaStatus::InvalidArgument
                }
            }
        }
    })
}

/// Snapshot compact interactive UI Automation controls (`#1..#N`) for `(pid, hwnd)`
/// directly in-process with password/credential fields redacted.
///
/// # Safety
/// `out_json` and `out_error`, when non-null, must point to writable `DccCuaBuffer`s.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn dcc_cua_snapshot_ui_elements_json_v1(
    pid: u32,
    hwnd: u64,
    max_nodes: u32,
    max_depth: u32,
    out_json: *mut DccCuaBuffer,
    out_error: *mut DccCuaBuffer,
) -> DccCuaStatus {
    clear_buffer_out(out_json);
    clear_buffer_out(out_error);
    ffi_guard(out_error, || {
        if out_json.is_null() {
            write_error_out(out_error, "null_pointer", "out_json must not be null");
            return DccCuaStatus::NullPointer;
        }
        match crate::native::snapshot_ui_elements(pid, hwnd, max_nodes, max_depth) {
            Ok(snap) => {
                let value = serde_json::to_value(&snap).unwrap_or_else(|_| json!({}));
                write_json_out(out_json, &value)
            }
            Err(err) => {
                write_error_out(out_error, "uia_snapshot_failed", err);
                DccCuaStatus::RuntimeUnavailable
            }
        }
    })
}

/// Capture the primary monitor directly in-process as BGRA8 or JPEG.
///
/// # Safety
/// `out_frame` and `out_error`, when non-null, must point to writable memory.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn dcc_cua_capture_desktop_frame_v1(
    jpeg_quality: f32,
    out_frame: *mut DccCuaFrame,
    out_error: *mut DccCuaBuffer,
) -> DccCuaStatus {
    clear_buffer_out(out_error);
    ffi_guard(out_error, || {
        if out_frame.is_null() {
            write_error_out(out_error, "null_pointer", "out_frame must not be null");
            return DccCuaStatus::NullPointer;
        }
        // SAFETY: `out_frame` was validated non-null.
        unsafe {
            *out_frame = DccCuaFrame::empty();
        }
        let frame = match crate::native::capture_desktop_frame() {
            Ok(f) => f,
            Err(err) => {
                write_error_out(out_error, "capture_failed", err);
                return DccCuaStatus::RuntimeUnavailable;
            }
        };
        let (format, bytes) = if jpeg_quality > 0.0 {
            match frame.encode_jpeg(jpeg_quality.clamp(0.1, 1.0)) {
                Ok(jpeg) => (DCC_CUA_FRAME_FORMAT_JPEG, jpeg),
                Err(err) => {
                    write_error_out(out_error, "encode_failed", err);
                    return DccCuaStatus::Internal;
                }
            }
        } else {
            (
                DCC_CUA_FRAME_FORMAT_BGRA8,
                std::sync::Arc::unwrap_or_clone(frame.bgra),
            )
        };
        // SAFETY: `out_frame` was validated non-null.
        unsafe {
            *out_frame = DccCuaFrame {
                width: frame.width,
                height: frame.height,
                bounds_x: frame.bounds[0],
                bounds_y: frame.bounds[1],
                bounds_w: frame.bounds[2],
                bounds_h: frame.bounds[3],
                dpi: frame.dpi,
                format,
                sequence: frame.sequence,
                capture_ms: frame.capture_ms,
                reused_cached: frame.reused_cached,
                data: DccCuaBuffer::from_vec(bytes),
            };
        }
        DccCuaStatus::Ok
    })
}

/// Unhide and restore a running system-tray-hidden main window matching any
/// comma-separated executable stem in `process_names` (e.g. `"weixin,wechat"`).
/// Writes the woken `NativeWindowInfo` JSON (or `null` if none matched) to `out_json`.
///
/// # Safety
/// `names_ptr` must be valid UTF-8 for `names_len` bytes; `out_json` and
/// `out_error` must be writable when non-null.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn dcc_cua_wake_tray_window_json_v1(
    names_ptr: *const u8,
    names_len: usize,
    out_json: *mut DccCuaBuffer,
    out_error: *mut DccCuaBuffer,
) -> DccCuaStatus {
    clear_buffer_out(out_json);
    clear_buffer_out(out_error);
    ffi_guard(out_error, || {
        if out_json.is_null() {
            write_error_out(out_error, "null_pointer", "out_json must not be null");
            return DccCuaStatus::NullPointer;
        }
        let raw = match read_utf8_arg(names_ptr, names_len) {
            Ok(t) => t,
            Err((status, msg)) => {
                write_error_out(out_error, "invalid_argument", msg);
                return status;
            }
        };
        let names: Vec<&str> = raw
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .collect();
        let woken = crate::native::wake_tray_window(&names);
        let value = serde_json::to_value(&woken).unwrap_or(serde_json::Value::Null);
        write_json_out(out_json, &value)
    })
}
