//! Preserve the V1 desktop lock for installed peers. A separate event only
//! tells a waiting Host to try again. It can never confer ownership.
use super::{HostError, busy};
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::sync::Arc;
use tokio::time::{Duration, Instant};
use windows_sys::Win32::{
    Foundation::{ERROR_ALREADY_EXISTS, GetLastError, WAIT_OBJECT_0, WAIT_TIMEOUT},
    System::Threading::{
        CreateEventW, EVENT_MODIFY_STATE, OpenEventW, SetEvent, WaitForSingleObject,
    },
};

#[derive(Debug)]
pub(super) struct DesktopTurn {
    owner: Option<OwnedHandle>,
    wake: Vec<u16>,
}

impl Drop for DesktopTurn {
    fn drop(&mut self) {
        // Close the ownership event *before* waking anyone. Other processes
        // may still be opening it, so every wake must retry the atomic open.
        drop(self.owner.take());
        signal_waiter(&self.wake);
    }
}

pub(super) fn release_name(name: &str) -> Vec<u16> {
    format!("{name}-released")
        .encode_utf16()
        .chain([0])
        .collect()
}

pub(super) fn signal_waiter(name: &[u16]) {
    assert_eq!(name.last(), Some(&0));
    // SAFETY: internal names are NUL-terminated and live through the call.
    let raw = unsafe { OpenEventW(EVENT_MODIFY_STATE, 0, name.as_ptr()) };
    if !raw.is_null() {
        // SAFETY: own this new handle exactly once. If a waiter disappeared
        // before the signal, there is no handoff to perform.
        let handle = unsafe { OwnedHandle::from_raw_handle(raw) };
        unsafe { SetEvent(handle.as_raw_handle()) };
    }
}

pub(super) fn create_event(name: &[u16], manual: bool) -> Result<(OwnedHandle, bool), HostError> {
    assert_eq!(name.last(), Some(&0));
    // SAFETY: the name is NUL-terminated, default security, no inheritance.
    // Read the creation status before another OS call can change it.
    let (raw, status) = unsafe {
        let raw = CreateEventW(std::ptr::null(), i32::from(manual), 0, name.as_ptr());
        (raw, GetLastError())
    };
    if raw.is_null() {
        return Err(HostError::Protocol(format!(
            "could not reserve desktop input (Windows error {status})"
        )));
    }
    // SAFETY: a non-null CreateEventW result owns one CloseHandle.
    Ok((
        unsafe { OwnedHandle::from_raw_handle(raw) },
        status != ERROR_ALREADY_EXISTS,
    ))
}

pub(super) async fn lock_desktop(name: &str, queue: bool) -> Result<DesktopTurn, HostError> {
    let wake = release_name(name);
    let name: Vec<_> = name.encode_utf16().chain([0]).collect();
    let deadline = Instant::now() + Duration::from_secs(15);
    let mut waiter: Option<Arc<OwnedHandle>> = None;
    // An old owner will not signal, and a crashing process cannot run Drop.
    // Back off only for recovery. Cooperating peers wake immediately.
    let mut recovery = Duration::from_millis(16);
    loop {
        let (handle, created) = create_event(&name, true)?;
        if created {
            return Ok(DesktopTurn {
                owner: Some(handle),
                wake,
            });
        }
        drop(handle);
        if !queue || Instant::now() >= deadline {
            return Err(busy());
        }
        let Some(ref event) = waiter else {
            waiter = Some(Arc::new(create_event(&wake, false)?.0));
            // Recheck after registering so release in the gap cannot be lost.
            continue;
        };
        let left = deadline.saturating_duration_since(Instant::now());
        let timeout = left.min(recovery).as_millis() as u32;
        let event = Arc::clone(event);
        let result = tokio::task::spawn_blocking(move || {
            // SAFETY: this worker owns a reference until the wait completes.
            // A cancelled future cannot take ownership on this thread.
            unsafe { WaitForSingleObject(event.as_raw_handle(), timeout) }
        })
        .await
        .map_err(|_| busy())?;
        match result {
            WAIT_OBJECT_0 => recovery = Duration::from_millis(16),
            WAIT_TIMEOUT => recovery = (recovery * 2).min(Duration::from_millis(250)),
            _ => return Err(busy()),
        }
        if Instant::now() >= deadline {
            return Err(busy());
        }
    }
}
