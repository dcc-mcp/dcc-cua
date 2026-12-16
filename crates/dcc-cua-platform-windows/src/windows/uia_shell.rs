//! Resolve only system-managed hosts, never a shell in the current project.
//! No action or observation is sent during selection or replayed on error.

use std::ffi::OsString;
use std::os::windows::ffi::OsStringExt;
use std::path::{Path, PathBuf};

use windows_sys::Win32::UI::Shell::{
    CSIDL_PROGRAM_FILES, CSIDL_SYSTEM, SHGFP_TYPE_CURRENT, SHGetFolderPathW,
};

use crate::UiaError;

fn system_folder(folder: u32) -> Option<PathBuf> {
    let mut result = [0_u16; 260];
    // SAFETY: SHGetFolderPathW expects a writable MAX_PATH buffer. It is
    // called without a UI owner or impersonation token, never creating folders.
    let status = unsafe {
        SHGetFolderPathW(
            std::ptr::null_mut(),
            folder as i32,
            std::ptr::null_mut(),
            SHGFP_TYPE_CURRENT as u32,
            result.as_mut_ptr(),
        )
    };
    if status != 0 {
        return None;
    }
    let end = result.iter().position(|&c| c == 0)?;
    let directory = PathBuf::from(OsString::from_wide(&result[..end]));
    directory.is_absolute().then_some(directory)
}

fn desktop_host(program_files: &Path) -> Option<PathBuf> {
    let root = program_files.join(r"PowerShell\7");
    let required = [
        "pwsh.exe",
        "UIAutomationClient.dll",
        "UIAutomationClientSideProviders.dll",
        "UIAutomationTypes.dll",
        "WindowsBase.dll",
    ];
    (root.is_absolute() && required.iter().all(|name| root.join(name).is_file()))
        .then(|| root.join("pwsh.exe"))
}

pub(super) fn command() -> Result<PathBuf, UiaError> {
    // The compatibility switch is a fixed choice, never an executable path.
    let mode = std::env::var("DCC_CUA_UIA_SHELL").unwrap_or_default();
    if !matches!(mode.as_str(), "" | "auto" | "windows" | "pwsh") {
        return Err(UiaError::BackendUnavailable(
            "DCC_CUA_UIA_SHELL must be auto, windows or pwsh".into(),
        ));
    }
    if mode != "windows" {
        if let Some(path) = system_folder(CSIDL_PROGRAM_FILES).and_then(|root| desktop_host(&root))
        {
            return Ok(path);
        }
        if mode == "pwsh" {
            return Err(UiaError::BackendUnavailable(
                "PowerShell 7 with Windows UI Automation is unavailable".into(),
            ));
        }
    }
    system_folder(CSIDL_SYSTEM)
        .map(|dir| dir.join(r"WindowsPowerShell\v1.0\powershell.exe"))
        .filter(|path| path.is_file())
        .ok_or_else(|| UiaError::BackendUnavailable("Windows PowerShell is unavailable".into()))
}
