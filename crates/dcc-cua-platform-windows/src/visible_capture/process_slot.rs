//! Pin a process handle on the native worker, never a visibility decision.
//! PID reuse and thread-pool reuse both invalidate the slot. Every access
//! still probes liveness and the caller must check the HWND and its owner.
use std::{
    cell::RefCell,
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
};
use windows_sys::Win32::{
    Foundation::{HANDLE, WAIT_TIMEOUT},
    System::Threading::{
        OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE, WaitForSingleObject,
    },
};

#[derive(Default)]
pub(super) struct ProcessSlot(Option<(u32, OwnedHandle)>);

fn reusable(pid: u32, requested: u32, alive: impl FnOnce() -> bool) -> bool {
    requested != 0 && pid == requested && alive()
}

fn open(pid: u32, access: u32) -> Option<OwnedHandle> {
    let raw = unsafe { OpenProcess(access, 0, pid) };
    if raw.is_null() {
        return None;
    }
    // SAFETY: OpenProcess returned a new, non-inheritable handle.
    Some(unsafe { OwnedHandle::from_raw_handle(raw) })
}

impl ProcessSlot {
    fn live(&mut self, pid: u32) -> Option<&OwnedHandle> {
        if !self
            .0
            .as_ref()
            .is_some_and(|(id, h)| reusable(*id, pid, || alive(h)))
        {
            self.0 = None;
            let h = open(pid, PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE)?;
            if !alive(&h) {
                return None;
            }
            self.0 = Some((pid, h));
        }
        self.0.as_ref().map(|(_, h)| h)
    }
}

fn alive(handle: &OwnedHandle) -> bool {
    unsafe { WaitForSingleObject(handle.as_raw_handle(), 0) == WAIT_TIMEOUT }
}

thread_local! {
    static TARGET:RefCell<ProcessSlot>=const {RefCell::new(ProcessSlot(None))};
    static COMPANION:RefCell<ProcessSlot>=const {RefCell::new(ProcessSlot(None))};
}

pub(super) enum Owner {
    Target,
    Companion,
}
pub(super) fn query<R>(
    owner: Owner,
    pid: u32,
    read: impl FnOnce(HANDLE) -> Option<R>,
) -> Option<R> {
    let slot = match owner {
        Owner::Target => &TARGET,
        Owner::Companion => &COMPANION,
    };
    slot.with(|entry| {
        let mut guard = entry.try_borrow_mut().ok();
        if let Some(h) = guard.as_mut().and_then(|s| s.live(pid)) {
            let result = read(h.as_raw_handle());
            if alive(h) {
                return result;
            }
            return None;
        }
        // A restricted target may allow identity queries but deny SYNCHRONIZE.
        // Retain the original one-shot query in this case.
        let h = open(pid, PROCESS_QUERY_LIMITED_INFORMATION)?;
        read(h.as_raw_handle())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_pid_match_without_a_live_handle_is_never_reused() {
        assert!(!reusable(7, 7, || false));
        assert!(!reusable(7, 8, || panic!("unrelated process")));
        assert!(!reusable(0, 0, || true));
        assert!(reusable(7, 7, || true));
    }
    #[test]
    fn reuses_only_the_live_object_on_this_worker() {
        let mut slot = ProcessSlot::default();
        let a = slot.live(std::process::id()).unwrap().as_raw_handle();
        assert_eq!(slot.live(std::process::id()).unwrap().as_raw_handle(), a);
        assert!(slot.live(0).is_none());
        assert!(slot.0.is_none());
    }
}
