//! A hover owns one cursor placement, never a press or release.
use super::{
    InputBackend, Reason, Transaction, UiaError, WindowsGuardedInputError,
    WindowsGuardedInputOperation, WindowsGuardedInputOutcome, WindowsPhysicalInputFence,
    with_native_backend,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, VK_LBUTTON, VK_MBUTTON, VK_RBUTTON, VK_XBUTTON1, VK_XBUTTON2,
};

pub(super) fn run_move<B: InputBackend>(
    backend: &mut B,
    fence: WindowsPhysicalInputFence,
    point: (i32, i32),
    at_destination: impl FnOnce() -> bool,
) -> Result<WindowsGuardedInputOutcome, WindowsGuardedInputError> {
    let mut tx = Transaction {
        backend,
        fence,
        point: Some(point),
        outcome: WindowsGuardedInputOutcome::new(WindowsGuardedInputOperation::Move),
        pending_releases: Vec::new(),
        pending_modifier_keys: Vec::new(),
    };
    let result = tx.mutate(&[], Some(point)).and_then(|()| {
        // Cursor clipping or user intervention can change the actual destination.
        if !at_destination() {
            return Err(Reason::InjectionIncomplete);
        }
        tx.note_batch();
        Ok(())
    });
    tx.finish(result)
}

/// Move only to a fresh, exact foreground point. Never convert an existing
/// physical press into a drag, re-activate a window, or retry a lost position.
pub fn send_guarded_move(
    fence: WindowsPhysicalInputFence,
    point: (i32, i32),
    mut input_available: impl FnMut() -> Result<(), UiaError>,
    interrupted: impl FnMut() -> bool,
) -> Result<WindowsGuardedInputOutcome, WindowsGuardedInputError> {
    let gate = || {
        input_available()?;
        for button in [VK_LBUTTON, VK_MBUTTON, VK_RBUTTON, VK_XBUTTON1, VK_XBUTTON2] {
            // SAFETY: query the pressed bit only for the five mouse buttons.
            if unsafe { GetAsyncKeyState(i32::from(button)) } < 0 {
                return Err(UiaError::PermissionDenied(
                    "release the pressed mouse button before hovering".into(),
                ));
            }
        }
        Ok(())
    };
    with_native_backend(
        WindowsGuardedInputOperation::Move,
        gate,
        interrupted,
        |backend| {
            run_move(backend, fence, point, || {
                crate::input::cursor_position() == Ok(point)
            })
        },
    )
}
