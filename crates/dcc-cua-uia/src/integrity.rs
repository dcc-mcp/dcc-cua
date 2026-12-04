use serde::{Deserialize, Serialize};

/// Windows Mandatory Integrity Control (MIC) levels relevant to UIPI.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IntegrityLevel {
    Untrusted = 0,
    Low = 1,
    Medium = 2,
    MediumPlus = 3,
    High = 4,
    System = 5,
}

impl IntegrityLevel {
    /// Maps a Windows `SECURITY_MANDATORY_*_RID` sub-authority value to an
    /// `IntegrityLevel`.
    pub fn from_windows_rid(rid: u32) -> Option<Self> {
        match rid {
            0x0000..=0x0FFF => Some(Self::Untrusted),
            0x1000..=0x1FFF => Some(Self::Low),
            0x2000..=0x20FF => Some(Self::Medium),
            0x2100..=0x2FFF => Some(Self::MediumPlus),
            0x3000..=0x3FFF => Some(Self::High),
            0x4000..=0x4FFF => Some(Self::System),
            _ => None,
        }
    }
}

/// Result of inspecting a process's integrity level.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status", content = "level", rename_all = "snake_case")]
pub enum IntegrityProbe {
    Known(IntegrityLevel),
    AccessDenied,
    NotFound,
    Unavailable,
}

/// Deterministic UIPI routing decision for a target process.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "route", rename_all = "snake_case")]
pub enum UipiRoutingDecision {
    /// Target integrity does not exceed current process; standard-user input is permitted.
    Direct,
    /// Target integrity exceeds current process (or access was denied due to elevation)
    /// and a UIAccess worker is ready.
    RouteViaUiaWorker,
    /// Target requires UIAccess but no ready UIAccess worker is installed. Fail closed.
    RefuseRequiresUiaWorker { reason: String },
    /// Target process could not be located or platform integrity inspection is unavailable.
    RefuseTargetUnavailable { reason: String },
}

/// Evaluates whether actions against a target process may execute directly or
/// must route through `dcc-cua-uia.exe`.
pub fn evaluate_uipi_routing(
    current: IntegrityLevel,
    target: IntegrityProbe,
    worker_ready: bool,
) -> UipiRoutingDecision {
    match target {
        IntegrityProbe::Known(target_level) if target_level <= current => {
            UipiRoutingDecision::Direct
        }
        IntegrityProbe::Known(target_level) => {
            if worker_ready {
                UipiRoutingDecision::RouteViaUiaWorker
            } else {
                UipiRoutingDecision::RefuseRequiresUiaWorker {
                    reason: format!(
                        "target integrity ({target_level:?}) exceeds current process ({current:?}); install signed dcc-cua-uia.exe in a trusted Windows directory"
                    ),
                }
            }
        }
        IntegrityProbe::AccessDenied => {
            if worker_ready {
                UipiRoutingDecision::RouteViaUiaWorker
            } else {
                UipiRoutingDecision::RefuseRequiresUiaWorker {
                    reason: "target process token query returned access denied (likely elevated); install signed dcc-cua-uia.exe in a trusted Windows directory".to_owned(),
                }
            }
        }
        IntegrityProbe::NotFound => UipiRoutingDecision::RefuseTargetUnavailable {
            reason: "target process does not exist or has already exited".to_owned(),
        },
        IntegrityProbe::Unavailable => UipiRoutingDecision::RefuseTargetUnavailable {
            reason: "process integrity inspection is unavailable on this platform".to_owned(),
        },
    }
}

#[cfg(windows)]
pub fn query_current_process_integrity() -> IntegrityProbe {
    query_process_integrity(std::process::id())
}

#[cfg(not(windows))]
pub fn query_current_process_integrity() -> IntegrityProbe {
    IntegrityProbe::Unavailable
}

#[cfg(windows)]
pub fn query_process_integrity(pid: u32) -> IntegrityProbe {
    use windows_sys::Win32::Foundation::{
        CloseHandle, ERROR_ACCESS_DENIED, ERROR_INVALID_PARAMETER, GetLastError, HANDLE,
    };
    use windows_sys::Win32::Security::{
        GetSidSubAuthority, GetSidSubAuthorityCount, GetTokenInformation, TOKEN_MANDATORY_LABEL,
        TOKEN_QUERY, TokenIntegrityLevel,
    };
    use windows_sys::Win32::System::Threading::{
        OpenProcess, OpenProcessToken, PROCESS_QUERY_LIMITED_INFORMATION,
    };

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

    if pid == 0 {
        return IntegrityProbe::NotFound;
    }

    // SAFETY: Opening the process with query-limited access to inspect its token integrity level.
    let process = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
    if process.is_null() {
        // SAFETY: Reading last Win32 error immediately after failed OpenProcess.
        return match unsafe { GetLastError() } {
            ERROR_ACCESS_DENIED => IntegrityProbe::AccessDenied,
            ERROR_INVALID_PARAMETER => IntegrityProbe::NotFound,
            _ => IntegrityProbe::Unavailable,
        };
    }
    let process_guard = OwnedHandle(process);

    let mut token: HANDLE = std::ptr::null_mut();
    // SAFETY: `process_guard.0` is a valid process handle.
    let opened = unsafe { OpenProcessToken(process_guard.0, TOKEN_QUERY, &mut token) };
    if opened == 0 || token.is_null() {
        // SAFETY: Reading last Win32 error immediately after failed OpenProcessToken.
        return match unsafe { GetLastError() } {
            ERROR_ACCESS_DENIED => IntegrityProbe::AccessDenied,
            _ => IntegrityProbe::Unavailable,
        };
    }
    let token_guard = OwnedHandle(token);

    let mut required = 0u32;
    // SAFETY: Querying required buffer length for TokenIntegrityLevel.
    unsafe {
        let _ = GetTokenInformation(
            token_guard.0,
            TokenIntegrityLevel,
            std::ptr::null_mut(),
            0,
            &mut required,
        );
    }
    if required == 0 {
        return IntegrityProbe::Unavailable;
    }

    let mut buffer = vec![0u8; required as usize];
    // SAFETY: `buffer` has length `required` for `TOKEN_MANDATORY_LABEL`.
    let ok = unsafe {
        GetTokenInformation(
            token_guard.0,
            TokenIntegrityLevel,
            buffer.as_mut_ptr().cast(),
            required,
            &mut required,
        )
    };
    if ok == 0 {
        return IntegrityProbe::Unavailable;
    }

    // SAFETY: `buffer` holds a valid `TOKEN_MANDATORY_LABEL` populated by Windows.
    let label =
        unsafe { std::ptr::read_unaligned(buffer.as_ptr().cast::<TOKEN_MANDATORY_LABEL>()) };
    if label.Label.Sid.is_null() {
        return IntegrityProbe::Unavailable;
    }
    // SAFETY: `label.Label.Sid` points into `buffer` which remains alive.
    let count_ptr = unsafe { GetSidSubAuthorityCount(label.Label.Sid) };
    if count_ptr.is_null() {
        return IntegrityProbe::Unavailable;
    }
    // SAFETY: `count_ptr` is non-null and points to the sub-authority count byte.
    let count = unsafe { *count_ptr };
    if count == 0 {
        return IntegrityProbe::Unavailable;
    }
    // SAFETY: `count - 1` is a valid sub-authority index for `label.Label.Sid`.
    let rid_ptr = unsafe { GetSidSubAuthority(label.Label.Sid, u32::from(count - 1)) };
    if rid_ptr.is_null() {
        return IntegrityProbe::Unavailable;
    }
    // SAFETY: `rid_ptr` is non-null and points to the integrity RID u32.
    let rid = unsafe { *rid_ptr };
    match IntegrityLevel::from_windows_rid(rid) {
        Some(level) => IntegrityProbe::Known(level),
        None => IntegrityProbe::Unavailable,
    }
}

#[cfg(not(windows))]
pub fn query_process_integrity(_pid: u32) -> IntegrityProbe {
    IntegrityProbe::Unavailable
}
