use std::ffi::c_void;
use std::os::windows::io::AsRawHandle;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use cua_driver_sdk::CuaDriver;
use serde_json::{Value, json};
use thiserror::Error;
use tokio::io::{AsyncRead, AsyncWrite, BufReader};
use tokio::net::windows::named_pipe::ServerOptions;
use tokio::sync::Notify;
use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, LocalFree, WAIT_OBJECT_0};
use windows_sys::Win32::Security::Authorization::{
    ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
};
use windows_sys::Win32::Security::{
    GetTokenInformation, PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES, TOKEN_QUERY, TOKEN_USER,
    TokenUser,
};
use windows_sys::Win32::System::Pipes::GetNamedPipeClientProcessId;
use windows_sys::Win32::System::Threading::{
    GetCurrentProcess, INFINITE, OpenProcess, OpenProcessToken, PROCESS_QUERY_LIMITED_INFORMATION,
    PROCESS_SYNCHRONIZE, WaitForSingleObject,
};

use crate::auth::{
    AuthError, WorkerLaunchArgs, client_identity_is_authorized, current_user_pipe_sddl,
};
use crate::protocol::{
    MAX_LINE_BYTES, ProtocolError, WORKER_PROTOCOL_VERSION, WorkerErrorCode, WorkerRequest,
    WorkerResponse, read_bounded_line, write_json_line,
};

#[derive(Debug, Error)]
pub enum ServerError {
    #[error("authorization error: {0}")]
    Auth(#[from] AuthError),
    #[error("failed to resolve current Windows user SID")]
    MissingOwnerSid,
    #[error("failed to build SDDL security descriptor for UIAccess named pipe")]
    SecurityDescriptor,
    #[error("failed to attach parent-process exit watchdog for pid {0}")]
    ParentWatchdog(u32),
    #[error("failed to initialize embedded CUA driver: {0}")]
    DriverInit(String),
    #[error("named pipe I/O error: {0}")]
    Io(#[from] std::io::Error),
}

struct OwnedHandle(HANDLE);

impl Drop for OwnedHandle {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: `OwnedHandle` exclusively owns a valid Win32 handle.
            unsafe {
                let _ = CloseHandle(self.0);
            }
        }
    }
}

struct OwnedSecurityDescriptor {
    raw: PSECURITY_DESCRIPTOR,
    attrs: SECURITY_ATTRIBUTES,
}

// SAFETY: The Windows security descriptor is immutable after creation and freed on drop.
unsafe impl Send for OwnedSecurityDescriptor {}
// SAFETY: Shared read-only access to the immutable SECURITY_ATTRIBUTES is thread-safe.
unsafe impl Sync for OwnedSecurityDescriptor {}

impl OwnedSecurityDescriptor {
    fn from_sddl(sddl: &str) -> Option<Self> {
        let wide: Vec<u16> = sddl.encode_utf16().chain(std::iter::once(0)).collect();
        let mut descriptor: PSECURITY_DESCRIPTOR = std::ptr::null_mut();
        let mut size = 0u32;
        // SAFETY: `wide` is NUL-terminated; Windows allocates `descriptor` via LocalAlloc.
        let ok = unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                wide.as_ptr(),
                SDDL_REVISION_1,
                &mut descriptor,
                &mut size,
            )
        };
        if ok == 0 || descriptor.is_null() {
            return None;
        }
        let attrs = SECURITY_ATTRIBUTES {
            nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: descriptor,
            bInheritHandle: 0,
        };
        Some(Self {
            raw: descriptor,
            attrs,
        })
    }

    fn as_ptr(&self) -> *mut c_void {
        (&self.attrs as *const SECURITY_ATTRIBUTES)
            .cast_mut()
            .cast()
    }
}

impl Drop for OwnedSecurityDescriptor {
    fn drop(&mut self) {
        if !self.raw.is_null() {
            // SAFETY: `self.raw` was allocated by ConvertStringSecurityDescriptorToSecurityDescriptorW.
            unsafe {
                let _ = LocalFree(self.raw);
            }
        }
    }
}

fn token_user_sid(token: OwnedHandle) -> Option<String> {
    let mut required = 0u32;
    // SAFETY: Querying required buffer length with null output buffer is standard Win32 usage.
    unsafe {
        let _ = GetTokenInformation(token.0, TokenUser, std::ptr::null_mut(), 0, &mut required);
    }
    if required == 0 {
        return None;
    }
    let mut buffer = vec![0u8; required as usize];
    // SAFETY: `buffer` has length `required` for `TOKEN_USER`.
    let ok = unsafe {
        GetTokenInformation(
            token.0,
            TokenUser,
            buffer.as_mut_ptr().cast(),
            required,
            &mut required,
        )
    };
    if ok == 0 {
        return None;
    }
    // SAFETY: `buffer` holds a valid `TOKEN_USER` structure populated by `GetTokenInformation`.
    let token_user = unsafe { std::ptr::read_unaligned(buffer.as_ptr().cast::<TOKEN_USER>()) };
    let mut string_sid: *mut u16 = std::ptr::null_mut();
    // SAFETY: `token_user.User.Sid` points into `buffer`, which remains alive across this call.
    let converted = unsafe { ConvertSidToStringSidW(token_user.User.Sid, &mut string_sid) };
    if converted == 0 || string_sid.is_null() {
        return None;
    }
    // SAFETY: `string_sid` is a NUL-terminated UTF-16 buffer allocated by Windows.
    let sid = unsafe {
        let mut len = 0usize;
        while *string_sid.add(len) != 0 {
            len += 1;
        }
        let slice = std::slice::from_raw_parts(string_sid, len);
        let value = String::from_utf16_lossy(slice);
        let _ = LocalFree(string_sid.cast());
        value
    };
    (!sid.is_empty()).then_some(sid)
}

pub fn current_user_sid_string() -> Option<String> {
    let mut token: HANDLE = std::ptr::null_mut();
    // SAFETY: Opening the current process token with TOKEN_QUERY is safe.
    let ok = unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) };
    if ok == 0 || token.is_null() {
        return None;
    }
    token_user_sid(OwnedHandle(token))
}

fn named_pipe_client_identity(pipe: HANDLE) -> Option<(u32, String)> {
    let mut client_pid = 0u32;
    // SAFETY: `pipe` is an active connected named-pipe handle.
    let ok = unsafe { GetNamedPipeClientProcessId(pipe, &mut client_pid) };
    if ok == 0 || client_pid == 0 {
        return None;
    }
    // SAFETY: Opening the peer process with query-limited access to inspect its token SID.
    let process = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, client_pid) };
    if process.is_null() {
        return None;
    }
    let process_guard = OwnedHandle(process);
    let mut token: HANDLE = std::ptr::null_mut();
    // SAFETY: `process_guard.0` is a valid process handle.
    let opened = unsafe { OpenProcessToken(process_guard.0, TOKEN_QUERY, &mut token) };
    if opened == 0 || token.is_null() {
        return None;
    }
    token_user_sid(OwnedHandle(token)).map(|sid| (client_pid, sid))
}

pub fn spawn_parent_exit_watchdog(authorized_parent_pid: u32) -> Result<(), ServerError> {
    // SAFETY: Opening the parent process with PROCESS_SYNCHRONIZE to observe process exit.
    let parent = unsafe { OpenProcess(PROCESS_SYNCHRONIZE, 0, authorized_parent_pid) };
    if parent.is_null() {
        return Err(ServerError::ParentWatchdog(authorized_parent_pid));
    }
    let raw_handle = parent as usize;
    std::thread::spawn(move || {
        let handle = OwnedHandle(raw_handle as HANDLE);
        // SAFETY: Waiting on a valid process handle owned by `handle`.
        let wait = unsafe { WaitForSingleObject(handle.0, INFINITE) };
        // A failed wait also means the parent binding is lost. Fail closed.
        std::process::exit(if wait == WAIT_OBJECT_0 { 0 } else { 1 });
    });
    Ok(())
}

pub async fn run_server(args: WorkerLaunchArgs) -> Result<(), ServerError> {
    spawn_parent_exit_watchdog(args.authorized_parent_pid)?;

    let owner_sid = current_user_sid_string().ok_or(ServerError::MissingOwnerSid)?;
    let sddl = current_user_pipe_sddl(&owner_sid)?;
    let descriptor =
        Arc::new(OwnedSecurityDescriptor::from_sddl(&sddl).ok_or(ServerError::SecurityDescriptor)?);

    let driver =
        CuaDriver::create(None).map_err(|error| ServerError::DriverInit(error.to_string()))?;

    let shutdown_flag = Arc::new(AtomicBool::new(false));
    let shutdown_notify = Arc::new(Notify::new());
    let mut first_instance = true;

    loop {
        if shutdown_flag.load(Ordering::SeqCst) {
            break;
        }
        // SAFETY: `descriptor` stays alive for the lifetime of the created pipe server instance.
        let server = unsafe {
            ServerOptions::new()
                .first_pipe_instance(first_instance)
                .create_with_security_attributes_raw(&args.pipe_name, descriptor.as_ptr())?
        };
        first_instance = false;

        tokio::select! {
            _ = shutdown_notify.notified() => {
                break;
            }
            connect_result = server.connect() => {
                connect_result?;
            }
        }

        let peer_identity = named_pipe_client_identity(server.as_raw_handle());
        if !client_identity_is_authorized(
            peer_identity
                .as_ref()
                .map(|(pid, sid)| (*pid, sid.as_str())),
            args.authorized_parent_pid,
            &owner_sid,
        ) {
            let _ = server.disconnect();
            continue;
        }

        let driver_clone = Arc::clone(&driver);
        let flag_clone = Arc::clone(&shutdown_flag);
        let notify_clone = Arc::clone(&shutdown_notify);
        tokio::spawn(async move {
            let _ = serve_stream(server, driver_clone, flag_clone, notify_clone).await;
        });
    }

    let _ = driver.shutdown().await;
    Ok(())
}

async fn serve_stream<S: AsyncRead + AsyncWrite + Unpin>(
    stream: S,
    driver: Arc<CuaDriver>,
    shutdown_flag: Arc<AtomicBool>,
    shutdown_notify: Arc<Notify>,
) -> Result<(), ProtocolError> {
    let mut reader = BufReader::new(stream);
    while let Some(line) = read_bounded_line(&mut reader, MAX_LINE_BYTES).await? {
        let response = match serde_json::from_str::<WorkerRequest>(&line) {
            Ok(request) => handle_request(&driver, request, &shutdown_flag).await,
            Err(error) => WorkerResponse::err(
                WorkerErrorCode::InvalidRequest,
                format!("invalid JSON request: {error}"),
            ),
        };
        write_json_line(reader.get_mut(), &response, MAX_LINE_BYTES).await?;
        if shutdown_flag.load(Ordering::SeqCst) {
            shutdown_notify.notify_one();
            break;
        }
    }
    Ok(())
}

async fn handle_request(
    driver: &CuaDriver,
    request: WorkerRequest,
    shutdown_flag: &AtomicBool,
) -> WorkerResponse {
    match request {
        WorkerRequest::Ping => WorkerResponse::ok(json!({
            "pid": std::process::id(),
            "protocol_version": WORKER_PROTOCOL_VERSION,
            "ui_access_worker": true,
        })),
        WorkerRequest::ListTools => match driver.list_tools_json().await {
            Ok(raw) => match serde_json::from_str::<Value>(&raw) {
                Ok(parsed) => WorkerResponse::ok(parsed),
                Err(error) => WorkerResponse::err(
                    WorkerErrorCode::ExecutionFailed,
                    format!("failed to decode tools inventory: {error}"),
                ),
            },
            Err(error) => WorkerResponse::err(WorkerErrorCode::ExecutionFailed, error.to_string()),
        },
        WorkerRequest::InvokeTool { name, arguments } => {
            let arguments_json = match serde_json::to_string(&arguments) {
                Ok(text) => text,
                Err(error) => {
                    return WorkerResponse::err(
                        WorkerErrorCode::InvalidRequest,
                        format!("failed to serialize tool arguments: {error}"),
                    );
                }
            };
            match driver.call_tool(name, arguments_json).await {
                Ok(result) => {
                    let raw = serde_json::from_str::<Value>(&result.raw_json)
                        .unwrap_or(Value::String(result.raw_json));
                    WorkerResponse::ok(json!({
                        "text": result.text,
                        "is_error": result.is_error,
                        "error_code": result.error_code,
                        "degraded": result.degraded,
                        "raw": raw,
                    }))
                }
                Err(error) => {
                    WorkerResponse::err(WorkerErrorCode::ExecutionFailed, error.to_string())
                }
            }
        }
        WorkerRequest::Shutdown => {
            shutdown_flag.store(true, Ordering::SeqCst);
            WorkerResponse::ok(json!({ "shutdown": true }))
        }
    }
}
