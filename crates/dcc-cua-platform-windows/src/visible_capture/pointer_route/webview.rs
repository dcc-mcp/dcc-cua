//! A native child can belong to the app's WebView2 browser process.
//! Never extend a grant to an arbitrary child HWND or a detached browser.
use super::super::{
    ExactWindowPixelEvidence, ExactWindowPixelInstanceEvidence, exact_window_instance_evidence,
};
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use windows_sys::Win32::{
    Foundation::{HANDLE, HWND, INVALID_HANDLE_VALUE, WAIT_TIMEOUT},
    Security::{
        GetTokenInformation, TOKEN_QUERY, TOKEN_STATISTICS, TokenSessionId, TokenStatistics,
    },
    System::{
        Diagnostics::ToolHelp::{
            CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW,
            TH32CS_SNAPPROCESS,
        },
        Threading::{
            OpenProcess, OpenProcessToken, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE,
            QueryFullProcessImageNameW, WaitForSingleObject,
        },
    },
    UI::WindowsAndMessaging::{
        GA_ROOT, GWL_STYLE, GetAncestor, GetWindowLongPtrW, IsChild, IsWindowVisible, WS_CHILD,
    },
};

fn process(pid: u32) -> Option<OwnedHandle> {
    // SAFETY: OpenProcess returns a new, non-inheritable handle or NULL.
    let raw = unsafe {
        OpenProcess(
            PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE,
            0,
            pid,
        )
    };
    (!raw.is_null()).then(|| unsafe { OwnedHandle::from_raw_handle(raw) })
}

fn logon(process: HANDLE) -> Option<(i32, u32, u32)> {
    let mut token = std::ptr::null_mut();
    // SAFETY: all output pointers refer to live storage of the requested type.
    unsafe {
        if OpenProcessToken(process, TOKEN_QUERY, &mut token) == 0 {
            return None;
        }
        let token = OwnedHandle::from_raw_handle(token);
        let mut stats = TOKEN_STATISTICS::default();
        let mut session = 0_u32;
        let mut written = 0;
        if GetTokenInformation(
            token.as_raw_handle(),
            TokenStatistics,
            (&raw mut stats).cast(),
            size_of::<TOKEN_STATISTICS>() as u32,
            &mut written,
        ) == 0
            || written as usize != size_of::<TOKEN_STATISTICS>()
            || GetTokenInformation(
                token.as_raw_handle(),
                TokenSessionId,
                (&raw mut session).cast(),
                size_of::<u32>() as u32,
                &mut written,
            ) == 0
            || written as usize != size_of::<u32>()
        {
            return None;
        }
        Some((
            stats.AuthenticationId.HighPart,
            stats.AuthenticationId.LowPart,
            session,
        ))
    }
}

fn direct_parent(pid: u32) -> Option<u32> {
    // SAFETY: the snapshot is owned until enumeration finishes. Return only
    // the parent of the candidate process. No names or command lines escape.
    unsafe {
        let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snapshot == INVALID_HANDLE_VALUE || snapshot.is_null() {
            return None;
        }
        let snapshot = OwnedHandle::from_raw_handle(snapshot);
        let mut entry = PROCESSENTRY32W {
            dwSize: size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        let mut more = Process32FirstW(snapshot.as_raw_handle(), &mut entry);
        while more != 0 {
            if entry.th32ProcessID == pid {
                return Some(entry.th32ParentProcessID);
            }
            more = Process32NextW(snapshot.as_raw_handle(), &mut entry);
        }
    }
    None
}

fn browser_image(process: HANDLE) -> bool {
    let mut buf = [0u16; 1024];
    let mut len = buf.len() as u32;
    // SAFETY: length is in WCHARs and the returned length excludes the NUL.
    if unsafe { QueryFullProcessImageNameW(process, 0, buf.as_mut_ptr(), &mut len) } == 0 {
        return false;
    }
    let Some(path) = buf
        .get(..len as usize)
        .and_then(|s| String::from_utf16(s).ok())
    else {
        return false;
    };
    path.rsplit_once('\\')
        .is_some_and(|(_, file)| file.eq_ignore_ascii_case("msedgewebview2.exe"))
}

pub(super) struct BrowserChild {
    process: OwnedHandle,
    handle: u64,
    pid: u32,
    instance: ExactWindowPixelInstanceEvidence,
}

fn belongs_to_host(
    host: u32,
    parent: Option<u32>,
    host_birth: u64,
    child_birth: u64,
    same_logon: bool,
    browser: bool,
) -> bool {
    host != 0
        && parent == Some(host)
        && host_birth != 0
        && child_birth > host_birth
        && same_logon
        && browser
}

impl BrowserChild {
    pub(super) fn bind(target: &ExactWindowPixelEvidence, handle: u64, pid: u32) -> Option<Self> {
        if pid == 0 || pid == target.process_id || handle == 0 || handle == target.window_handle {
            return None;
        }
        let host = process(target.process_id)?;
        let child = process(pid)?;
        let instance = exact_window_instance_evidence(pid, handle).ok()?;
        if !belongs_to_host(
            target.process_id,
            direct_parent(pid),
            target.instance.process_creation_time_100ns,
            instance.process_creation_time_100ns,
            logon(host.as_raw_handle())? == logon(child.as_raw_handle())?,
            browser_image(child.as_raw_handle()),
        ) || exact_window_instance_evidence(target.process_id, target.window_handle).ok()?
            != target.instance
        {
            return None;
        }
        let bound = Self {
            process: child,
            handle,
            pid,
            instance,
        };
        bound
            .matches(target.window_handle, handle, pid)
            .then_some(bound)
    }

    pub(super) fn matches(&self, root: u64, handle: u64, pid: u32) -> bool {
        if self.handle != handle || self.pid != pid || root == handle {
            return false;
        }
        let hwnd = handle as usize as HWND;
        let root = root as usize as HWND;
        // SAFETY: these are non-mutating Win32 queries. Failed queries,
        // process exit and changed ownership invalidate the recipient.
        unsafe {
            WaitForSingleObject(self.process.as_raw_handle(), 0) == WAIT_TIMEOUT
                && IsWindowVisible(hwnd) != 0
                && GetWindowLongPtrW(hwnd, GWL_STYLE) as u32 & WS_CHILD != 0
                && GetAncestor(hwnd, GA_ROOT) == root
                && IsChild(root, hwnd) != 0
                && exact_window_instance_evidence(pid, handle).ok() == Some(self.instance)
        }
    }
}

#[cfg(test)]
mod tests;
