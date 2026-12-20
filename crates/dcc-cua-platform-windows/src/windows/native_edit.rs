//! Native Edit fallback for a single authorized background action. The UIA
//! worker validates the current tree but never receives the requested text.
use super::{ElementFence, UiaAction, UiaError, UiaTarget, is_stable_control_id};
use serde_json::{Value, json};
use windows_sys::Win32::{
    Foundation::HWND,
    UI::{
        Input::KeyboardAndMouse::IsWindowEnabled,
        WindowsAndMessaging::{
            ES_PASSWORD, ES_READONLY, GA_ROOT, GWL_STYLE, GetAncestor, GetClassNameW,
            GetWindowLongW, GetWindowThreadProcessId, IsWindowVisible, SMTO_ABORTIFHUNG,
            SMTO_BLOCK, SMTO_ERRORONEXIT, SendMessageTimeoutW, WM_SETTEXT,
        },
    },
};
use zeroize::Zeroizing;

pub(super) fn eligible(target: UiaTarget, fence: &ElementFence, action: &UiaAction) -> bool {
    action.action == "set_text"
        && action.delivery_mode.as_deref() == Some("background")
        && action.expected_file_path.is_none()
        && action.expected_filter.is_none()
        && action.text.as_ref().is_some_and(|s| !s.contains('\0'))
        && fence.policy_tier == "task_grant"
        && fence.policy_category == "ordinary"
        && !fence.is_password
        && fence.class_name == "Edit"
        && is_stable_control_id(&fence.control_id)
        && fence.process_id == i64::from(target.process_id)
        && fence.native_window_handle > 0
        && fence.native_window_handle as u64 != target.window_handle
        // Only match the handle-backed runtime ID used by the Win32 proxy.
        && fence.identity == format!("42.{}", fence.native_window_handle)
}

fn same_window_thread(
    target: UiaTarget,
    ancestor: u64,
    root: (u32, u32),
    edit: (u32, u32),
) -> bool {
    ancestor == target.window_handle && root.0 == target.process_id && root.1 != 0 && edit == root
}

// Related popup edits stay on the normal UIA route. Re-query at dispatch
// because a control can be reparented during the UIA policy check.
pub(super) fn shares_root(target: UiaTarget, edit: HWND) -> bool {
    let root = target.window_handle as HWND;
    let (mut root_pid, mut pid) = (0, 0);
    // SAFETY: all calls query borrowed handles and write to local PID slots.
    unsafe {
        let thread = GetWindowThreadProcessId(edit, &mut pid);
        let root_thread = GetWindowThreadProcessId(root, &mut root_pid);
        same_window_thread(
            target,
            GetAncestor(edit, GA_ROOT) as u64,
            (root_pid, root_thread),
            (pid, thread),
        )
    }
}

pub(super) fn preflight(target: UiaTarget, edit: HWND) -> bool {
    validate_hwnd(target, edit).is_ok()
}

fn validate_hwnd(target: UiaTarget, edit: HWND) -> Result<(), UiaError> {
    let root = target.window_handle as HWND;
    let mut name = [0u16; 32];
    // SAFETY: borrowed handles are queried only. Each out pointer is valid
    // for the entire synchronous call. Reject failed queries and reparenting.
    unsafe {
        let style = GetWindowLongW(edit, GWL_STYLE);
        if !shares_root(target, edit)
            || IsWindowVisible(edit) == 0
            || IsWindowEnabled(edit) == 0
            || IsWindowEnabled(root) == 0
            || GetClassNameW(edit, name.as_mut_ptr(), name.len() as i32) != 4
            || !name[..4].iter().copied().eq("Edit".encode_utf16())
            || style == 0
            || style & (ES_PASSWORD | ES_READONLY) != 0
        {
            return Err(UiaError::StaleSnapshot("native Edit target changed".into()));
        }
    }
    Ok(())
}

pub(super) fn dispatch(
    target: UiaTarget,
    fence: &ElementFence,
    text: &str,
    proof: &Value,
    gate: impl FnOnce() -> Result<(), UiaError>,
) -> Result<Value, UiaError> {
    if proof["route"] != "native_edit"
        || proof["ok"] != true
        || proof["handle"] != fence.native_window_handle
        || proof["pid"] != target.process_id
    {
        return Err(UiaError::StaleSnapshot("native Edit proof mismatch".into()));
    }
    let edit = fence.native_window_handle as HWND;
    let buffer = Zeroizing::new(text.encode_utf16().chain([0]).collect::<Vec<_>>());
    let mut result = 0;
    gate()?;
    validate_hwnd(target, edit)?;
    // SAFETY: WM_SETTEXT is a system-marshalled message. Its NUL-terminated
    // input remains live for the call. Dispatch once, never replay on timeout.
    let sent = unsafe {
        SendMessageTimeoutW(
            edit,
            WM_SETTEXT,
            0,
            buffer.as_ptr() as isize,
            SMTO_ABORTIFHUNG | SMTO_BLOCK | SMTO_ERRORONEXIT,
            15000,
            &mut result,
        )
    };
    if sent == 0 || result == 0 {
        return Err(UiaError::CompletionUnknown(
            "native Edit delivery unconfirmed".into(),
        ));
    }
    Ok(json!({"ok":true,"message":"set native edit text"}))
}

#[cfg(test)]
mod tests;
