use super::NativeSessionError;
use crate::contracts::WindowsPointerButton;
use crate::input::keyboard_input;
use crate::pointer_observer::controller_pointer_provenance_tag;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE, KEYBDINPUT, KEYEVENTF_KEYUP, KEYEVENTF_UNICODE,
    MOUSEEVENTF_ABSOLUTE, MOUSEEVENTF_HWHEEL, MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP,
    MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP, MOUSEEVENTF_MOVE, MOUSEEVENTF_MOVE_NOCOALESCE,
    MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP, MOUSEEVENTF_VIRTUALDESK, MOUSEEVENTF_WHEEL,
    MOUSEINPUT, SendInput,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GetSystemMetrics, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN,
};

pub(super) fn send_absolute_move_nocoalesce(x: i32, y: i32) -> Result<u32, NativeSessionError> {
    let _dpi = super::PmV2DpiGuard::enter();
    let vx = unsafe { GetSystemMetrics(SM_XVIRTUALSCREEN) };
    let vy = unsafe { GetSystemMetrics(SM_YVIRTUALSCREEN) };
    let vw = unsafe { GetSystemMetrics(SM_CXVIRTUALSCREEN) }.max(1);
    let vh = unsafe { GetSystemMetrics(SM_CYVIRTUALSCREEN) }.max(1);
    let nx = (((i64::from(x - vx) * 65535) + i64::from(vw / 2))
        / i64::from(vw.saturating_sub(1).max(1)))
    .clamp(0, 65535) as i32;
    let ny = (((i64::from(y - vy) * 65535) + i64::from(vh / 2))
        / i64::from(vh.saturating_sub(1).max(1)))
    .clamp(0, 65535) as i32;
    let input = INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dx: nx,
                dy: ny,
                mouseData: 0,
                dwFlags: MOUSEEVENTF_MOVE
                    | MOUSEEVENTF_ABSOLUTE
                    | MOUSEEVENTF_VIRTUALDESK
                    | MOUSEEVENTF_MOVE_NOCOALESCE,
                time: 0,
                dwExtraInfo: controller_pointer_provenance_tag(),
            },
        },
    };
    send_inputs(&[input])
}

pub(super) fn send_mouse_button(
    button: WindowsPointerButton,
    down: bool,
) -> Result<u32, NativeSessionError> {
    let flags = match (button, down) {
        (WindowsPointerButton::Left, true) => MOUSEEVENTF_LEFTDOWN,
        (WindowsPointerButton::Left, false) => MOUSEEVENTF_LEFTUP,
        (WindowsPointerButton::Right, true) => MOUSEEVENTF_RIGHTDOWN,
        (WindowsPointerButton::Right, false) => MOUSEEVENTF_RIGHTUP,
        (WindowsPointerButton::Middle, true) => MOUSEEVENTF_MIDDLEDOWN,
        (WindowsPointerButton::Middle, false) => MOUSEEVENTF_MIDDLEUP,
    };
    let input = INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dx: 0,
                dy: 0,
                mouseData: 0,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: controller_pointer_provenance_tag(),
            },
        },
    };
    send_inputs(&[input])
}

pub(super) fn send_mouse_wheel(delta: i32, horizontal: bool) -> Result<u32, NativeSessionError> {
    let input = INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dx: 0,
                dy: 0,
                mouseData: delta as u32,
                dwFlags: if horizontal {
                    MOUSEEVENTF_HWHEEL
                } else {
                    MOUSEEVENTF_WHEEL
                },
                time: 0,
                dwExtraInfo: controller_pointer_provenance_tag(),
            },
        },
    };
    send_inputs(&[input])
}

pub(super) fn send_key(vk: u16, up: bool) -> Result<u32, NativeSessionError> {
    let input = keyboard_input(vk, up);
    send_inputs(&[input])
}

pub(super) fn send_unicode_unit(unit: u16) -> Result<u32, NativeSessionError> {
    let down = INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: 0,
                wScan: unit,
                dwFlags: KEYEVENTF_UNICODE,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    };
    let up = INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: 0,
                wScan: unit,
                dwFlags: KEYEVENTF_UNICODE | KEYEVENTF_KEYUP,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    };
    send_inputs(&[down, up])
}

pub(super) fn send_inputs(inputs: &[INPUT]) -> Result<u32, NativeSessionError> {
    let count = u32::try_from(inputs.len()).unwrap_or(u32::MAX);
    let inserted =
        unsafe { SendInput(count, inputs.as_ptr(), std::mem::size_of::<INPUT>() as i32) };
    if inserted == count {
        Ok(inserted)
    } else {
        Err(NativeSessionError::InputFailed(format!(
            "SendInput inserted {inserted}/{count}: {}",
            std::io::Error::last_os_error()
        )))
    }
}
