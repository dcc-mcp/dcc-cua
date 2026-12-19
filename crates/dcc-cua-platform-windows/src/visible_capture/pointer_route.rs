//! Input-only proof for layered, mouse-transparent overlays. Window styles
//! alone never prove delivery. Capture, keyboard input and redaction keep
//! their original full-visibility checks.
use super::{
    CompositedRoots, ExactWindowPixelEvidence, ExactWindowPointEvidence, VisibleWindowCaptureReason,
};
use windows_sys::Win32::{
    Foundation::{HWND, POINT},
    UI::WindowsAndMessaging::{
        GA_ROOT, GUITHREADINFO, GWL_EXSTYLE, GWL_STYLE, GetAncestor, GetForegroundWindow,
        GetGUIThreadInfo, GetWindowLongPtrW, GetWindowThreadProcessId, IsChild, IsWindow,
        IsWindowVisible, WS_DISABLED, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TRANSPARENT,
        WindowFromPoint,
    },
};

const PASS_THROUGH: u32 = WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE;

fn covers(rect: [i32; 4], (x, y): (i32, i32)) -> bool {
    crate::occlusion::point_visible((x, y), rect, &[])
}

fn passive_style(style: u32, extended: u32) -> bool {
    style != 0 && style & WS_DISABLED == 0 && extended & PASS_THROUGH == PASS_THROUGH
}

/// Require a complete traversal to the owner and independent evidence for
/// every root covering the physical point, even underneath another overlay.
fn all_pass_through(
    target: u64,
    point: (i32, i32),
    roots: &CompositedRoots,
    mut inspect: impl FnMut(u64) -> bool,
) -> bool {
    let mut found = false;
    for &(id, bounds, visible) in roots {
        if id == target {
            return found && visible && covers(bounds, point);
        }
        if visible && covers(bounds, point) {
            if !inspect(id) {
                return false;
            }
            found = true;
        }
    }
    false
}

fn passive_root(handle: u64, target_pid: u32) -> bool {
    let hwnd = handle as usize as HWND;
    let mut pid = 0;
    unsafe {
        let thread = GetWindowThreadProcessId(hwnd, &mut pid);
        if thread == 0
            || pid == 0
            || pid == target_pid
            || IsWindowVisible(hwnd) == 0
            || GetAncestor(hwnd, GA_ROOT) != hwnd
        {
            return false;
        }
        let style = GetWindowLongPtrW(hwnd, GWL_STYLE) as u32;
        let extended = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32;
        if !passive_style(style, extended) {
            return false;
        }
        let mut gui = GUITHREADINFO {
            cbSize: std::mem::size_of::<GUITHREADINFO>() as u32,
            ..Default::default()
        };
        // An inactive GUI thread can retain its own active and focus HWND.
        // Only the foreground queue below identifies the live recipient.
        GetGUIThreadInfo(thread, &mut gui) != 0
            && gui.hwndCapture.is_null()
            && gui.hwndMenuOwner.is_null()
            && gui.hwndMoveSize.is_null()
            && GetForegroundWindow() != hwnd
            && IsWindow(hwnd) != 0
            && GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32 == extended
    }
}

fn recipient_is_bound_window(
    process_id: u32,
    window: u64,
    hit: Option<u64>,
    hit_pid: Option<u32>,
    root: Option<u64>,
    child_or_self: bool,
) -> bool {
    child_or_self
        && hit.is_some_and(|h| h != 0)
        && hit_pid == Some(process_id)
        && root == Some(window)
}

pub(super) fn confirmed(
    target: &ExactWindowPixelEvidence,
    hit: &ExactWindowPointEvidence,
    point: (i32, i32),
    roots: &CompositedRoots,
) -> bool {
    if !target
        .visibility_failure
        .is_some_and(|failure| failure.reason == VisibleWindowCaptureReason::RootOverlap)
        || !recipient_is_bound_window(
            target.process_id,
            target.window_handle,
            hit.hit_window_handle,
            hit.hit_process_id,
            hit.hit_root_window_handle,
            hit.hit_is_target_or_child,
        )
        || !all_pass_through(target.window_handle, point, roots, |id| {
            passive_root(id, target.process_id)
        })
    {
        return false;
    }
    let hwnd = target.window_handle as usize as HWND;
    let mut gui = GUITHREADINFO {
        cbSize: std::mem::size_of::<GUITHREADINFO>() as u32,
        ..Default::default()
    };
    unsafe {
        if GetGUIThreadInfo(0, &mut gui) == 0
            || gui.hwndActive != hwnd
            || GetForegroundWindow() != hwnd
            || !gui.hwndMenuOwner.is_null()
            || !gui.hwndMoveSize.is_null()
        {
            return false;
        }
        for recipient in [gui.hwndCapture, gui.hwndFocus] {
            if recipient.is_null() {
                continue;
            }
            let mut pid = 0;
            if GetWindowThreadProcessId(recipient, &mut pid) == 0
                || pid != target.process_id
                || (recipient != hwnd && IsChild(hwnd, recipient) == 0)
            {
                return false;
            }
        }
        // A transient panel may have become interactive during inspection.
        let current = WindowFromPoint(POINT {
            x: point.0,
            y: point.1,
        });
        let mut pid = 0;
        !current.is_null()
            && (gui.hwndCapture.is_null() || gui.hwndCapture == current)
            && Some(current as usize as u64) == hit.hit_window_handle
            && GetWindowThreadProcessId(current, &mut pid) != 0
            && pid == target.process_id
            && GetAncestor(current, GA_ROOT) == hwnd
            && (current == hwnd || IsChild(hwnd, current) != 0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rejects_incomplete_or_interactive_covering_stacks() {
        let r = [-100, 20, 300, 200];
        let roots = vec![(11, r, true), (12, r, true), (33, r, true)];
        assert!(all_pass_through(33, (3, 88), &roots, |_| true));
        assert!(!all_pass_through(33, (3, 88), &roots, |id| id == 11));
        assert!(!all_pass_through(44, (3, 88), &roots, |_| true));
        assert!(!all_pass_through(33, (201, 88), &roots, |_| true));
        assert!(!all_pass_through(33, (3, 88), &vec![(33, r, true)], |_| {
            true
        }));
    }
    #[test]
    fn style_and_actual_recipient_are_independent_requirements() {
        let visible = 0x10000000;
        assert!(passive_style(visible, PASS_THROUGH));
        for flag in [WS_EX_LAYERED, WS_EX_TRANSPARENT, WS_EX_NOACTIVATE] {
            assert!(!passive_style(visible, PASS_THROUGH & !flag));
        }
        assert!(!passive_style(visible | WS_DISABLED, PASS_THROUGH));
        assert!(!passive_style(0, PASS_THROUGH));
        assert!(recipient_is_bound_window(
            5,
            7,
            Some(9),
            Some(5),
            Some(7),
            true
        ));
        for (hit, pid, root, child) in [
            (None, Some(5), Some(7), true),
            (Some(9), Some(6), Some(7), true),
            (Some(9), Some(5), Some(11), true),
            (Some(9), Some(5), Some(7), false),
        ] {
            assert!(!recipient_is_bound_window(5, 7, hit, pid, root, child));
        }
    }
}
