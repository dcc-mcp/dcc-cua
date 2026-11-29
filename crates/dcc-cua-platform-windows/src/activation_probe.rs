use std::time::Instant;

use dcc_cua_protocol::activation_probe::{
    ActivationProbeDiagnostic, ActivationProbePhase, ActivationProbeRole,
};
use windows_sys::Win32::{
    Foundation::{GetLastError, HWND, SetLastError},
    UI::WindowsAndMessaging::{SMTO_ABORTIFHUNG, SendMessageTimeoutW, WM_NULL},
};

use crate::UiaError;

const ACTIVATION_INPUT_SYNC_TIMEOUT_MS: u32 = 1_000;

/// Call before merging input queues. A responsive probe does not prevent a later OS hang.
pub(crate) fn probe_activation_input_queue(
    window: HWND,
    role: ActivationProbeRole,
    phase: ActivationProbePhase,
) -> Result<(), UiaError> {
    probe(window, role, phase, ACTIVATION_INPUT_SYNC_TIMEOUT_MS)
}

fn probe(
    window: HWND,
    role: ActivationProbeRole,
    phase: ActivationProbePhase,
    timeout_ms: u32,
) -> Result<(), UiaError> {
    let mut message_result = 0;
    let started = Instant::now();
    let (synchronized, os_error) = unsafe {
        SetLastError(0);
        let result = SendMessageTimeoutW(
            window,
            WM_NULL,
            0,
            0,
            SMTO_ABORTIFHUNG,
            timeout_ms,
            &mut message_result,
        );
        (result, GetLastError())
    };
    if synchronized == 0 {
        return Err(UiaError::ActivationProbeFailed(ActivationProbeDiagnostic {
            role,
            phase,
            elapsed_micros: started.elapsed().as_micros().min(u128::from(u64::MAX)) as u64,
            timeout_ms,
            os_error,
        }));
    }
    Ok(())
}

#[cfg(test)]
mod tests;
