//! Same-process owned popup, dialog, and menu (`#32768`) aggregation for
//! window-scoped pixel captures and UI Automation snapshots.

use serde::Serialize;

#[cfg(windows)]
use crate::{
    capture_identity::validate_exact_window_owner,
    visible_capture::{
        MAX_ROOT_WINDOWS, ThreadDpiAwarenessGuard, VisibleWindowCapture, VisibleWindowCaptureError,
        VisibleWindowCaptureReason, bitblt_desktop_region, capture_error, enumerate_target_roots,
        occlusion_regions_excluding, physical_capture_rect, physical_rectangle_within_desktop,
        physical_root_bounds, physical_window_rect, proof_error,
    },
};

pub(crate) const WS_CHILD_BIT: u32 = 0x4000_0000;
#[cfg(windows)]
pub(crate) const MAX_RELATED_POPUPS: usize = 16;

const EXCLUDED_SHELL_CLASSES: &[&str] = &[
    "shell_traywnd",
    "shell_secondarytraywnd",
    "progman",
    "workerw",
    "dv2controlhost",
    "notifyiconoverflowwindow",
    "toplevelwindowforoverflowxamlisland",
    "tasklistthumbnailwnd",
    "taskmanagerwindow",
    "multitaskingviewframe",
];

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct RelatedPopupCandidate {
    pub window_handle: u64,
    pub owner_window_handle: u64,
    pub process_id: u32,
    pub resolved_process_id: u32,
    pub style: u32,
    pub class_name: String,
    pub bounds: [i32; 4],
    pub visible: bool,
    pub minimized: bool,
    pub cloaked: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct RelatedPopupSnapshotRegion {
    pub target_process_id: u32,
    pub target_window_handle: u64,
    pub resolved_process_id: u32,
    pub target_bounds: [i32; 4],
    pub union_bounds: [i32; 4],
    pub related_popups: Vec<RelatedPopupCandidate>,
}

/// Returns true when `class_name` identifies a Windows OS shell surface that
/// must never be aggregated into application snapshots.
#[must_use]
pub fn is_excluded_shell_class(class_name: &str) -> bool {
    let normalized = class_name.trim().to_ascii_lowercase();
    EXCLUDED_SHELL_CLASSES.contains(&normalized.as_str())
}

#[must_use]
fn rects_intersect(a: [i32; 4], b: [i32; 4]) -> bool {
    if a[2] <= 0 || a[3] <= 0 || b[2] <= 0 || b[3] <= 0 {
        return false;
    }
    let a_right = i64::from(a[0]) + i64::from(a[2]);
    let a_bottom = i64::from(a[1]) + i64::from(a[3]);
    let b_right = i64::from(b[0]) + i64::from(b[2]);
    let b_bottom = i64::from(b[1]) + i64::from(b[3]);
    i64::from(a[0]) < b_right
        && a_right > i64::from(b[0])
        && i64::from(a[1]) < b_bottom
        && a_bottom > i64::from(b[1])
}

/// Returns true only when `candidate` is an active same-process owned popup or
/// dialog (`GW_OWNER == target_hwnd`), or an overlapping `#32768` menu
/// belonging to the bound target process. Unowned non-menu `WS_POPUP` sibling
/// windows are excluded so independent app windows/occluders are never merged.
#[must_use]
pub fn is_related_popup(
    target_hwnd: u64,
    target_resolved_pid: u32,
    target_bounds: [i32; 4],
    candidate: &RelatedPopupCandidate,
) -> bool {
    if target_hwnd == 0
        || target_resolved_pid == 0
        || candidate.window_handle == 0
        || candidate.window_handle == target_hwnd
        || !candidate.visible
        || candidate.minimized
        || candidate.cloaked
        || candidate.bounds[2] <= 0
        || candidate.bounds[3] <= 0
        || (candidate.style & WS_CHILD_BIT) != 0
        || is_excluded_shell_class(&candidate.class_name)
    {
        return false;
    }
    if candidate.resolved_process_id != target_resolved_pid {
        return false;
    }
    if candidate.owner_window_handle == target_hwnd {
        return true;
    }
    let is_standard_menu = candidate.class_name.trim() == "#32768";
    is_standard_menu && rects_intersect(target_bounds, candidate.bounds)
}

/// Compute the bounding union of `target_bounds` and all `related` popups,
/// clamped to `virtual_desktop` (`[x, y, width, height]`).
#[must_use]
pub fn compute_clamped_union_bounds(
    target_bounds: [i32; 4],
    related: &[RelatedPopupCandidate],
    virtual_desktop: [i32; 4],
) -> [i32; 4] {
    let mut left = i64::from(target_bounds[0]);
    let mut top = i64::from(target_bounds[1]);
    let mut right = i64::from(target_bounds[0]) + i64::from(target_bounds[2]);
    let mut bottom = i64::from(target_bounds[1]) + i64::from(target_bounds[3]);

    for candidate in related {
        if candidate.bounds[2] <= 0 || candidate.bounds[3] <= 0 {
            continue;
        }
        left = left.min(i64::from(candidate.bounds[0]));
        top = top.min(i64::from(candidate.bounds[1]));
        right = right.max(i64::from(candidate.bounds[0]) + i64::from(candidate.bounds[2]));
        bottom = bottom.max(i64::from(candidate.bounds[1]) + i64::from(candidate.bounds[3]));
    }

    if virtual_desktop[2] > 0 && virtual_desktop[3] > 0 {
        let v_left = i64::from(virtual_desktop[0]);
        let v_top = i64::from(virtual_desktop[1]);
        let v_right = v_left + i64::from(virtual_desktop[2]);
        let v_bottom = v_top + i64::from(virtual_desktop[3]);
        left = left.max(v_left);
        top = top.max(v_top);
        right = right.min(v_right);
        bottom = bottom.min(v_bottom);
    }

    let width = (right - left).max(0).min(i64::from(i32::MAX)) as i32;
    let height = (bottom - top).max(0).min(i64::from(i32::MAX)) as i32;
    [
        left.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32,
        top.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32,
        width,
        height,
    ]
}

#[cfg(windows)]
fn window_class_name(hwnd: windows::Win32::Foundation::HWND) -> String {
    use windows::Win32::UI::WindowsAndMessaging::GetClassNameW;

    let mut buffer = [0_u16; 256];
    let len = unsafe { GetClassNameW(hwnd, &mut buffer) };
    if len <= 0 {
        return String::new();
    }
    String::from_utf16_lossy(&buffer[..len as usize])
}

#[cfg(windows)]
struct CoreWindowPidSearch {
    host_pid: u32,
    core_pid: Option<u32>,
}

#[cfg(windows)]
unsafe extern "system" fn find_core_window_child_pid(
    hwnd: windows::Win32::Foundation::HWND,
    lparam: windows::Win32::Foundation::LPARAM,
) -> windows::Win32::Foundation::BOOL {
    use windows::Win32::Foundation::BOOL;
    use windows::Win32::UI::WindowsAndMessaging::GetWindowThreadProcessId;

    let search = unsafe { &mut *(lparam.0 as *mut CoreWindowPidSearch) };
    if window_class_name(hwnd) == "Windows.UI.Core.CoreWindow" {
        let mut child_pid = 0_u32;
        unsafe { GetWindowThreadProcessId(hwnd, Some(&mut child_pid)) };
        if child_pid != 0 && child_pid != search.host_pid {
            search.core_pid = Some(child_pid);
            return BOOL(0);
        }
    }
    BOOL(1)
}

#[cfg(windows)]
pub(crate) fn resolve_real_window_pid(hwnd: windows::Win32::Foundation::HWND) -> u32 {
    use windows::Win32::Foundation::LPARAM;
    use windows::Win32::UI::WindowsAndMessaging::{EnumChildWindows, GetWindowThreadProcessId};

    let mut pid = 0_u32;
    unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
    if pid == 0 {
        return 0;
    }
    if window_class_name(hwnd) == "ApplicationFrameWindow" {
        let mut search = CoreWindowPidSearch {
            host_pid: pid,
            core_pid: None,
        };
        let _ = unsafe {
            EnumChildWindows(
                hwnd,
                Some(find_core_window_child_pid),
                LPARAM(&mut search as *mut CoreWindowPidSearch as isize),
            )
        };
        if let Some(core_pid) = search.core_pid {
            return core_pid;
        }
    }
    pid
}

#[cfg(windows)]
struct RelatedPopupEnumState {
    target_hwnd: u64,
    target_resolved_pid: u32,
    target_bounds: [i32; 4],
    scanned: usize,
    popups: Vec<RelatedPopupCandidate>,
}

#[cfg(windows)]
unsafe extern "system" fn collect_related_popup_candidate(
    hwnd: windows::Win32::Foundation::HWND,
    lparam: windows::Win32::Foundation::LPARAM,
) -> windows::Win32::Foundation::BOOL {
    use windows::Win32::Foundation::BOOL;
    use windows::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute};
    use windows::Win32::UI::WindowsAndMessaging::{
        GW_OWNER, GWL_STYLE, GetWindow, GetWindowLongW, GetWindowThreadProcessId, IsIconic,
        IsWindowVisible,
    };

    let state = unsafe { &mut *(lparam.0 as *mut RelatedPopupEnumState) };
    state.scanned += 1;
    if state.scanned > MAX_ROOT_WINDOWS || state.popups.len() >= MAX_RELATED_POPUPS {
        return BOOL(0);
    }

    let handle = hwnd.0 as usize as u64;
    if handle == 0 || handle == state.target_hwnd {
        return BOOL(1);
    }
    let visible = unsafe { IsWindowVisible(hwnd) }.as_bool();
    if !visible {
        return BOOL(1);
    }
    let minimized = unsafe { IsIconic(hwnd) }.as_bool();
    if minimized {
        return BOOL(1);
    }

    let mut process_id = 0_u32;
    unsafe { GetWindowThreadProcessId(hwnd, Some(&mut process_id)) };
    if process_id == 0 {
        return BOOL(1);
    }
    let resolved_process_id = resolve_real_window_pid(hwnd);
    if resolved_process_id != state.target_resolved_pid {
        return BOOL(1);
    }

    let class_name = window_class_name(hwnd);
    if is_excluded_shell_class(&class_name) {
        return BOOL(1);
    }

    let style = unsafe { GetWindowLongW(hwnd, GWL_STYLE) } as u32;
    let owner = unsafe { GetWindow(hwnd, GW_OWNER) }
        .map(|owner_hwnd| owner_hwnd.0 as usize as u64)
        .unwrap_or(0);

    let mut cloaked_val = 0_u32;
    let cloaked = unsafe {
        DwmGetWindowAttribute(
            hwnd,
            DWMWA_CLOAKED,
            (&mut cloaked_val as *mut u32).cast(),
            std::mem::size_of::<u32>() as u32,
        )
    }
    .is_ok()
        && cloaked_val != 0;
    if cloaked {
        return BOOL(1);
    }

    let bounds = match physical_window_rect(hwnd) {
        Ok(rect) => physical_root_bounds(rect).unwrap_or_default(),
        Err(_) => return BOOL(1),
    };

    let candidate = RelatedPopupCandidate {
        window_handle: handle,
        owner_window_handle: owner,
        process_id,
        resolved_process_id,
        style,
        class_name,
        bounds,
        visible,
        minimized,
        cloaked,
    };

    if is_related_popup(
        state.target_hwnd,
        state.target_resolved_pid,
        state.target_bounds,
        &candidate,
    ) {
        state.popups.push(candidate);
    }

    BOOL(1)
}

#[cfg(windows)]
fn virtual_desktop_bounds() -> [i32; 4] {
    use windows::Win32::UI::WindowsAndMessaging::{
        GetSystemMetrics, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN,
        SM_YVIRTUALSCREEN,
    };
    unsafe {
        [
            GetSystemMetrics(SM_XVIRTUALSCREEN),
            GetSystemMetrics(SM_YVIRTUALSCREEN),
            GetSystemMetrics(SM_CXVIRTUALSCREEN),
            GetSystemMetrics(SM_CYVIRTUALSCREEN),
        ]
    }
}

/// Enumerate bounded visible same-process owned popups, dialogs, and `#32768`
/// menus related to `window_handle` and compute their clamped union bounds.
#[cfg(windows)]
pub fn enumerate_related_popups(
    process_id: u32,
    window_handle: u64,
) -> Result<RelatedPopupSnapshotRegion, VisibleWindowCaptureError> {
    use windows::Win32::Foundation::{HWND, LPARAM};
    use windows::Win32::UI::WindowsAndMessaging::{
        EnumWindows, IsIconic, IsWindow, IsWindowVisible,
    };

    let _dpi_scope = ThreadDpiAwarenessGuard::per_monitor_v2()?;
    validate_exact_window_owner(process_id, window_handle)
        .map_err(|error| capture_error(error.to_string()))?;
    let raw = usize::try_from(window_handle)
        .map_err(|error| capture_error(format!("convert window handle: {error}")))?;
    let hwnd = HWND(raw as *mut _);
    if hwnd.0.is_null() || !unsafe { IsWindow(hwnd) }.as_bool() {
        return Err(proof_error(
            VisibleWindowCaptureReason::TargetUnavailable,
            "the exact HWND no longer exists",
        ));
    }
    if unsafe { IsIconic(hwnd) }.as_bool() {
        return Err(proof_error(
            VisibleWindowCaptureReason::TargetMinimized,
            "the exact HWND is minimized",
        ));
    }
    if !unsafe { IsWindowVisible(hwnd) }.as_bool() {
        return Err(proof_error(
            VisibleWindowCaptureReason::TargetNotVisible,
            "the exact HWND is hidden",
        ));
    }

    let rect = physical_capture_rect(physical_window_rect(hwnd)?)?;
    let target_bounds = physical_root_bounds(rect).ok_or_else(|| {
        proof_error(
            VisibleWindowCaptureReason::TargetBoundsInvalid,
            "the exact HWND physical desktop rectangle is invalid",
        )
    })?;
    let resolved_process_id = resolve_real_window_pid(hwnd);
    let mut state = RelatedPopupEnumState {
        target_hwnd: window_handle,
        target_resolved_pid: if resolved_process_id != 0 {
            resolved_process_id
        } else {
            process_id
        },
        target_bounds,
        scanned: 0,
        popups: Vec::new(),
    };
    let _ = unsafe {
        EnumWindows(
            Some(collect_related_popup_candidate),
            LPARAM(&mut state as *mut RelatedPopupEnumState as isize),
        )
    };
    let desktop = virtual_desktop_bounds();
    let union_bounds = compute_clamped_union_bounds(target_bounds, &state.popups, desktop);

    Ok(RelatedPopupSnapshotRegion {
        target_process_id: process_id,
        target_window_handle: window_handle,
        resolved_process_id: state.target_resolved_pid,
        target_bounds,
        union_bounds,
        related_popups: state.popups,
    })
}

/// Compute pixels inside `union_bounds` not covered by `target_bounds` or any
/// included popup surface so gap pixels cannot expose unrelated desktop windows.
#[cfg(any(windows, test))]
#[must_use]
pub(crate) fn uncovered_union_regions(
    target_bounds: [i32; 4],
    union_bounds: [i32; 4],
    popups: &[RelatedPopupCandidate],
) -> Vec<[i32; 4]> {
    let mut covered = Vec::with_capacity(1 + popups.len());
    covered.push(target_bounds);
    covered.extend(popups.iter().map(|popup| popup.bounds));
    crate::occlusion::subtract_rects(union_bounds, &covered)
}

/// Verify that every included popup surface is visible above `target_window_handle`
/// in the measured root z-order with identical bounds.
#[cfg(windows)]
pub(crate) fn validate_included_popups_in_z_order(
    target_window_handle: u64,
    popups: &[RelatedPopupCandidate],
    roots: &[(u64, [i32; 4], bool)],
) -> Result<(), VisibleWindowCaptureError> {
    let Some(target_pos) = roots
        .iter()
        .position(|&(handle, _, _)| handle == target_window_handle)
    else {
        return Err(proof_error(
            VisibleWindowCaptureReason::TargetNotReached,
            "the exact target was not reached in the complete root-window z-order",
        ));
    };
    let above_target = &roots[..target_pos];
    for popup in popups {
        let verified = above_target.iter().any(|&(handle, bounds, visible)| {
            handle == popup.window_handle && visible && bounds == popup.bounds
        });
        if !verified {
            return Err(proof_error(
                VisibleWindowCaptureReason::RootOverlap,
                "related popup surface changed or was not verified above target; pixels were discarded",
            ));
        }
    }
    Ok(())
}

/// Capture `window_handle` expanded to include any same-process owned popups
/// and `#32768` menus (clamped to the virtual desktop), redacting any unrelated
/// higher z-order windows.
#[cfg(windows)]
pub fn capture_visible_window_with_related_popups(
    process_id: u32,
    window_handle: u64,
) -> Result<(VisibleWindowCapture, RelatedPopupSnapshotRegion), VisibleWindowCaptureError> {
    use windows::Win32::Foundation::{HWND, RECT};

    let _dpi_scope = ThreadDpiAwarenessGuard::per_monitor_v2()?;
    let region = enumerate_related_popups(process_id, window_handle)?;
    let desktop = virtual_desktop_bounds();
    if !physical_rectangle_within_desktop(region.union_bounds, desktop) {
        let mut error = proof_error(
            VisibleWindowCaptureReason::TargetOutsideDesktop,
            "the aggregated window and popup capture rectangle falls outside the virtual desktop",
        );
        error.diagnostic.target_bounds = Some(region.union_bounds);
        return Err(error);
    }

    let raw = usize::try_from(window_handle)
        .map_err(|error| capture_error(format!("convert window handle: {error}")))?;
    let hwnd = HWND(raw as *mut _);
    let target_rect = RECT {
        left: region.target_bounds[0],
        top: region.target_bounds[1],
        right: region.target_bounds[0] + region.target_bounds[2],
        bottom: region.target_bounds[1] + region.target_bounds[3],
    };
    let union_rect = RECT {
        left: region.union_bounds[0],
        top: region.union_bounds[1],
        right: region.union_bounds[0] + region.union_bounds[2],
        bottom: region.union_bounds[1] + region.union_bounds[3],
    };
    let excluded_handles: Vec<u64> = region
        .related_popups
        .iter()
        .map(|popup| popup.window_handle)
        .collect();
    let (before_roots_res, _) = unsafe { enumerate_target_roots(hwnd, target_rect, false) };
    let before_roots = before_roots_res?;
    validate_included_popups_in_z_order(window_handle, &region.related_popups, &before_roots)?;
    let mut before_occlusion = occlusion_regions_excluding(
        window_handle,
        region.target_bounds,
        region.union_bounds,
        &before_roots,
        &excluded_handles,
    )?;
    before_occlusion.sort_unstable();
    before_occlusion.dedup();
    let gap_regions = uncovered_union_regions(
        region.target_bounds,
        region.union_bounds,
        &region.related_popups,
    );
    let mut combined_redactions = before_occlusion.clone();
    combined_redactions.extend(gap_regions);
    combined_redactions.sort_unstable();
    combined_redactions.dedup();

    let capture =
        bitblt_desktop_region(process_id, window_handle, union_rect, combined_redactions)?;
    let after_region = enumerate_related_popups(process_id, window_handle)?;
    if after_region != region {
        return Err(proof_error(
            VisibleWindowCaptureReason::RootOverlap,
            "related popup surfaces changed during capture; pixels were discarded",
        ));
    }
    let (after_roots_res, _) = unsafe { enumerate_target_roots(hwnd, target_rect, false) };
    let after_roots = after_roots_res?;
    validate_included_popups_in_z_order(window_handle, &region.related_popups, &after_roots)?;
    let mut after_occlusion = occlusion_regions_excluding(
        window_handle,
        region.target_bounds,
        region.union_bounds,
        &after_roots,
        &excluded_handles,
    )?;
    after_occlusion.sort_unstable();
    after_occlusion.dedup();
    if after_occlusion != before_occlusion {
        return Err(proof_error(
            VisibleWindowCaptureReason::RootOverlap,
            "root occlusion changed during capture; pixels were discarded",
        ));
    }
    Ok((capture, region))
}

#[cfg(test)]
mod tests;
