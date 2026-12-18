//! Optional child-HWND topology. Never open another process or query a child provider.
use super::{ExactWindowNativeState, exact_window_native_state};
use windows_sys::Win32::{
    Foundation::{HWND, LPARAM},
    UI::WindowsAndMessaging::{EnumChildWindows, GetWindowThreadProcessId, IsChild},
};

#[derive(Default, Debug, PartialEq, Eq, serde::Serialize)]
pub struct HostDiagnostics {
    has_same_process_child: bool,
    has_other_process_child: bool,
}

impl HostDiagnostics {
    fn record(&mut self, root: u32, child: u32) -> bool {
        if root == 0 || child == 0 {
            return false;
        }
        self.has_same_process_child |= child == root;
        self.has_other_process_child |= child != root;
        true
    }
}

struct Scan {
    root: HWND,
    pid: u32,
    count: u16,
    valid: bool,
    result: HostDiagnostics,
}

unsafe extern "system" fn visit(child: HWND, data: LPARAM) -> i32 {
    // SAFETY: EnumChildWindows runs this callback synchronously on the same
    // thread. The stack-owned scan lives for the whole call.
    let scan = unsafe { &mut *(data as *mut Scan) };
    let mut pid = 0;
    if scan.count >= 512
        || unsafe { IsChild(scan.root, child) } == 0
        || unsafe { GetWindowThreadProcessId(child, &mut pid) } == 0
        || !scan.result.record(scan.pid, pid)
    {
        scan.valid = false;
        return 0;
    }
    scan.count += 1;
    i32::from(!(scan.result.has_same_process_child && scan.result.has_other_process_child))
}

pub fn host_diagnostics(
    state: ExactWindowNativeState,
    active: impl Fn() -> bool,
) -> Option<HostDiagnostics> {
    let root = usize::try_from(state.window_handle).ok()? as HWND;
    // A null parent would enumerate the desktop. Reject it before any Win32 call.
    if root.is_null()
        || state.process_id == 0
        || !state.foreground
        || !state.visible
        || state.minimized
    {
        return None;
    }
    let current = || {
        active()
            && exact_window_native_state(state.process_id, state.window_handle).ok() == Some(state)
    };
    if !current() {
        return None;
    }
    let mut scan = Scan {
        root,
        pid: state.process_id,
        count: 0,
        valid: true,
        result: HostDiagnostics::default(),
    };
    // SAFETY: validated non-null root. No control names, text, handles or PIDs are retained.
    unsafe {
        EnumChildWindows(root, Some(visit), std::ptr::from_mut(&mut scan) as LPARAM);
    }
    (scan.valid && current()).then_some(scan.result)
}

#[cfg(test)]
mod tests;
