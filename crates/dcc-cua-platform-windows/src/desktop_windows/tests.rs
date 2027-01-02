use super::*;
use rstest::rstest;

#[rstest]
fn process_alive_reports_self_and_rejects_zero() {
    assert!(!process_alive(0));
    assert!(process_alive(std::process::id()));
}

#[rstest]
fn invalid_hwnd_helpers_fail_closed() {
    assert!(inspect_hwnd_target(0).is_none());
    assert!(!surface_hwnd(0));
    assert!(!post_wm_close_nonblocking(0));
}

#[rstest]
fn enumerate_closable_windows_excludes_self_pid() {
    let self_pid = std::process::id();
    let windows = enumerate_closable_windows(self_pid);
    for window in windows {
        assert_ne!(window.hwnd, 0);
        assert_ne!(window.pid, 0);
        assert_ne!(window.pid, self_pid);
        assert!(!window.proc_stem.is_empty());
    }
}

#[rstest]
fn foreground_window_inspection_is_consistent_when_present() {
    if let Some(fg) = foreground_hwnd()
        && let Some(info) = inspect_hwnd_target(fg)
    {
        assert_eq!(info.window_id, fg);
        assert_ne!(info.pid, 0);
        assert!(info.dpi >= 96);
    }
}
