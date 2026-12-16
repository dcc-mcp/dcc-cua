//! One idle device per exact-window task. Never cache a frame, capture
//! subscription, WinRT item, texture, immediate context or grant.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use super::{ID3D11Device, PersistentWgcCapture, PersistentWgcFrame, WgcCaptureError};

struct IdleDevice {
    target: (u32, u64),
    device: ID3D11Device,
    software: bool,
}

/// One-shot snapshots still create an independent subscription for each
/// validation and publication. An outstanding worker has exclusive use of
/// the device's immediate context, including on task cancellation.
#[derive(Clone, Default)]
pub struct SnapshotDevice(Arc<Mutex<Option<IdleDevice>>>);

impl SnapshotDevice {
    fn checkout(&self, target: (u32, u64)) -> Option<(ID3D11Device, bool)> {
        let idle = self.0.lock().ok().and_then(|mut device| device.take());
        idle.filter(|idle| {
            idle.target == target && {
                // SAFETY: the device was exclusively taken out of its one slot.
                unsafe { idle.device.GetDeviceRemovedReason() }.is_ok()
            }
        })
        .map(|idle| (idle.device, idle.software))
    }

    pub fn capture(
        &self,
        pid: u32,
        hwnd: u64,
        timeout: Duration,
    ) -> Result<PersistentWgcFrame, WgcCaptureError> {
        let target = (pid, hwnd);
        let reusable = self.checkout(target);
        let mut capture = PersistentWgcCapture::from_device(pid, hwnd, reusable)?;
        let frame = capture.next_measured_frame(timeout)?;
        // Close this exact capture completely. No pixel or subscription is
        // shared with the next request, even when it is for the same HWND.
        if capture.subscription.close() {
            let device = IdleDevice {
                target,
                device: capture.d3d_device.clone(),
                software: capture.software_renderer,
            };
            // SAFETY: no other capture has this immediate context. Clear its
            // bindings and release all frame resources before handing it back.
            unsafe {
                capture.d3d_context.ClearState();
                capture.d3d_context.Flush();
            }
            drop(capture);
            if let Ok(mut slot) = self.0.lock()
                && slot.is_none()
            {
                *slot = Some(device);
            }
        }
        Ok(frame)
    }
}
