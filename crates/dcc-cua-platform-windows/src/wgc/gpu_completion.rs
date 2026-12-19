//! Optional D3D11.3 completion for the single in-flight staging copy.
//! The owner never hands a mapped pointer, source frame or context to a worker.
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::time::Duration;
use windows::Win32::{
    Foundation::HANDLE,
    Graphics::Direct3D11::{D3D11_CONTEXT_TYPE_ALL, ID3D11DeviceContext, ID3D11DeviceContext3},
};
use windows::core::Interface;
use windows_sys::Win32::{
    Foundation::{WAIT_OBJECT_0, WAIT_TIMEOUT},
    System::Threading::{CreateEventW, ResetEvent, WaitForSingleObject},
};

pub(super) struct Completion {
    context: ID3D11DeviceContext3,
    event: OwnedHandle,
}

impl Completion {
    pub(super) fn new(context: &ID3D11DeviceContext) -> Option<Self> {
        let context = context.cast().ok()?;
        // SAFETY: private auto-reset event, non-inheritable and initially clear.
        let raw = unsafe { CreateEventW(std::ptr::null(), 0, 0, std::ptr::null()) };
        if raw.is_null() {
            return None;
        }
        // SAFETY: CreateEventW transfers one handle to this owner.
        let event = unsafe { OwnedHandle::from_raw_handle(raw) };
        Some(Self { context, event })
    }

    pub(super) fn submit(&self) -> bool {
        let event = self.event.as_raw_handle();
        // SAFETY: event belongs to this immediate context's capture owner.
        // A late signal can only wake the next Map, never validate its data.
        unsafe {
            if ResetEvent(event) == 0 {
                return false;
            }
            self.context.Flush1(D3D11_CONTEXT_TYPE_ALL, HANDLE(event));
        }
        true
    }

    pub(super) fn wait(&self, delay: Duration) -> bool {
        let millis = delay.as_millis();
        if millis == 0 {
            return false;
        }
        // SAFETY: the event remains owned throughout the bounded wait.
        matches!(
            unsafe { WaitForSingleObject(self.event.as_raw_handle(), millis.min(4) as u32) },
            WAIT_OBJECT_0 | WAIT_TIMEOUT
        )
    }
}
