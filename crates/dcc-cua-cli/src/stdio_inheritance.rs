//! Keep the protocol connection private to the CLI on Windows.
//!
//! Redirecting a child's own stdout is insufficient: an inheritable copy of
//! the parent's pipe can outlive the CLI in a long-running companion. Even
//! after the last response, the reader then waits for EOF until timeout.

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Handles {
    Pipes,
    All,
}

#[cfg(windows)]
pub(crate) fn protect(scope: Handles) -> std::io::Result<()> {
    use windows_sys::Win32::Foundation::{
        HANDLE_FLAG_INHERIT, INVALID_HANDLE_VALUE, SetHandleInformation,
    };
    use windows_sys::Win32::Storage::FileSystem::{FILE_TYPE_PIPE, GetFileType};
    use windows_sys::Win32::System::Console::{
        GetStdHandle, STD_ERROR_HANDLE, STD_INPUT_HANDLE, STD_OUTPUT_HANDLE,
    };

    for kind in [STD_INPUT_HANDLE, STD_OUTPUT_HANDLE, STD_ERROR_HANDLE] {
        // SAFETY: these handles are borrowed from the current process. Only
        // the inheritance bit changes, never the stream, lifetime, or owner.
        let handle = unsafe { GetStdHandle(kind) };
        if handle.is_null() || handle == INVALID_HANDLE_VALUE {
            continue;
        }
        if scope == Handles::Pipes && unsafe { GetFileType(handle) } != FILE_TYPE_PIPE {
            continue;
        }
        if unsafe { SetHandleInformation(handle, HANDLE_FLAG_INHERIT, 0) } == 0 {
            return Err(std::io::Error::last_os_error());
        }
    }
    Ok(())
}

#[cfg(not(windows))]
pub(crate) fn protect(_scope: Handles) -> std::io::Result<()> {
    Ok(())
}
