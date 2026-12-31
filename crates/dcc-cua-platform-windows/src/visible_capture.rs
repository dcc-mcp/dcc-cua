use crate::capture_identity::validate_exact_window_owner;
use serde::Serialize;
use thiserror::Error;
use windows::Win32::{
    Foundation::{BOOL, HWND, LPARAM, POINT, RECT},
    Graphics::{
        Dwm::{DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS, DwmFlush, DwmGetWindowAttribute},
        Gdi::{
            BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BitBlt, CreateCompatibleBitmap,
            CreateCompatibleDC, DIB_RGB_COLORS, DeleteDC, DeleteObject, GetDC, GetDIBits, RGBQUAD,
            ReleaseDC, SRCCOPY, SelectObject,
        },
    },
    UI::{
        HiDpi::{
            AreDpiAwarenessContextsEqual, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE,
            DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, DPI_AWARENESS_CONTEXT_SYSTEM_AWARE,
            DPI_AWARENESS_CONTEXT_UNAWARE, DPI_AWARENESS_CONTEXT_UNAWARE_GDISCALED,
            GetDpiForWindow, GetThreadDpiAwarenessContext,
        },
        WindowsAndMessaging::{
            EnumWindows, GA_ROOT, GetAncestor, GetForegroundWindow, GetSystemMetrics,
            GetWindowRect, GetWindowThreadProcessId, IsChild, IsIconic, IsWindow, IsWindowVisible,
            SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN,
            WindowFromPoint,
        },
    },
};

pub(crate) mod pointer_route;
mod process_slot;
mod qt_savebits;
mod sample_clip;
mod wgc_overlay;
pub use wgc_overlay::WgcOverlayMask;

pub(super) const MAX_ROOT_WINDOWS: usize = 4_096;

pub(super) struct ThreadDpiAwarenessGuard(windows_sys::Win32::UI::HiDpi::DPI_AWARENESS_CONTEXT);

impl ThreadDpiAwarenessGuard {
    pub(super) fn per_monitor_v2() -> Result<Self, VisibleWindowCaptureError> {
        use windows_sys::Win32::UI::HiDpi::{
            DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetThreadDpiAwarenessContext,
        };

        let previous =
            unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
        if previous.is_null() {
            return Err(capture_error(
                "enter a per-monitor-v2 physical desktop coordinate scope",
            ));
        }
        Ok(Self(previous))
    }
}

impl Drop for ThreadDpiAwarenessGuard {
    fn drop(&mut self) {
        use windows_sys::Win32::UI::HiDpi::SetThreadDpiAwarenessContext;

        unsafe {
            SetThreadDpiAwarenessContext(self.0);
        }
    }
}

#[derive(Debug, Error)]
#[error("visible exact-window capture failed: {message}")]
pub struct VisibleWindowCaptureError {
    message: String,
    pub diagnostic: Box<VisibleWindowCaptureDiagnostic>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum VisibleWindowCaptureReason {
    NativeReadFailed,
    TargetUnavailable,
    TargetNotVisible,
    TargetMinimized,
    TargetBoundsInvalid,
    TargetOutsideDesktop,
    RootCloakingUnavailable,
    RootBoundsUnavailable,
    RootBoundsInvalid,
    RootEnumerationIncomplete,
    TargetNotReached,
    TargetBoundsChanged,
    RootOverlap,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum NativeDpiContext {
    Unavailable,
    Unaware,
    UnawareGdiScaled,
    SystemAware,
    PerMonitorAware,
    PerMonitorAwareV2,
    Other,
}

pub(super) fn dpi_context() -> NativeDpiContext {
    let context = unsafe { GetThreadDpiAwarenessContext() };
    if context.0.is_null() {
        return NativeDpiContext::Unavailable;
    }
    for (known, value) in [
        (DPI_AWARENESS_CONTEXT_UNAWARE, NativeDpiContext::Unaware),
        (
            DPI_AWARENESS_CONTEXT_UNAWARE_GDISCALED,
            NativeDpiContext::UnawareGdiScaled,
        ),
        (
            DPI_AWARENESS_CONTEXT_SYSTEM_AWARE,
            NativeDpiContext::SystemAware,
        ),
        (
            DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE,
            NativeDpiContext::PerMonitorAware,
        ),
        (
            DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
            NativeDpiContext::PerMonitorAwareV2,
        ),
    ] {
        if unsafe { AreDpiAwarenessContextsEqual(context, known) }.as_bool() {
            return value;
        }
    }
    NativeDpiContext::Other
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DesktopTargetVerificationPhase {
    BeforeReadback,
    AfterReadback,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DesktopHitClass {
    Null,
    TargetOrChild,
    SameProcessOtherWindow,
    ForeignProcessWindow,
    OwnerUnavailable,
}

/// Capture-time root occlusion state passed into `verify_desktop_target` before readback.
/// Reflects the pre-readback redaction set rather than a fresh root-window enumeration at
/// the moment of hit-test failure, so a transient occluder appearing during readback can
/// still report `unobscured` in the `after_readback` phase.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DesktopRootOcclusionCheck {
    Unobscured,
    RedactedRegionsPresent,
}

/// Failed desktop hit-test metadata for `visible_desktop_proof / target_not_visible`.
/// Foreign handles and PIDs are read transiently during classification only and are never
/// retained in or serialized with the diagnostic. Window titles and pixels are never read,
/// and this receipt never authorizes capture or input.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct DesktopTargetFailureDiagnostic {
    pub phase: DesktopTargetVerificationPhase,
    pub target_visible: bool,
    pub target_minimized: bool,
    pub target_cloaked: Option<u32>,
    pub target_is_foreground: bool,
    pub foreground_same_process: Option<bool>,
    /// Pre-readback capture-time root occlusion state (not re-enumerated on hit-test failure).
    pub root_occlusion_check: DesktopRootOcclusionCheck,
    pub redacted_region_count: u32,
    pub thread_dpi_context: NativeDpiContext,
    pub target_dpi: u32,
    pub virtual_desktop: [i32; 4],
    pub target_bounds: [i32; 4],
    pub target_inside_virtual_desktop: bool,
    pub probe_points_tested: u8,
    pub target_or_child_hits: u8,
    pub null_hits: u8,
    pub same_process_other_window_hits: u8,
    pub foreign_process_window_hits: u8,
    pub owner_unavailable_hits: u8,
    pub sample_point: [i32; 2],
    pub sample_hit_class: DesktopHitClass,
    pub authorizes_capture_or_input: bool,
    pub readback_hit_test_required: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct VisibleWindowCaptureDiagnostic {
    pub reason: VisibleWindowCaptureReason,
    pub target_bounds: Option<[i32; 4]>,
    pub blocker_process_id: Option<u32>,
    pub blocker_window_handle: Option<u64>,
    pub blocker_bounds: Option<[i32; 4]>,
    pub cloaked: Option<u32>,
    pub os_error: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub root_bounds_failure: Option<RootBoundsFailureDiagnostic>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub desktop_target_failure: Option<DesktopTargetFailureDiagnostic>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RootBoundsRole {
    TargetRoot,
    AboveTargetRoot,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RootBoundsClass {
    Positive,
    ZeroArea,
    Inverted,
    Overflow,
}

/// Failed proof metadata, never an authorization to ignore a root or capture it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct RootBoundsFailureDiagnostic {
    pub root_role: RootBoundsRole,
    pub proof_target_root_window_handle: u64,
    pub dwm_raw_rect_edges: [i32; 4],
    pub dwm_classification: RootBoundsClass,
    pub visible: bool,
    pub cloaked: Option<u32>,
    /// The optional Win32 measurement follows the original DWM rejection; it
    /// does not establish simultaneous or stable geometry.
    pub win32_read_after_dwm_rejection: bool,
    pub win32_raw_rect_edges: Option<[i32; 4]>,
    pub win32_classification: Option<RootBoundsClass>,
    pub win32_os_error: Option<i32>,
    /// Only compares zero-area status for monotone, representable rectangles.
    /// Ordinary Win32/DWM border differences are not a geometry failure.
    pub zero_area_status_mismatch: Option<bool>,
}

impl VisibleWindowCaptureDiagnostic {
    fn new(reason: VisibleWindowCaptureReason) -> Self {
        Self {
            reason,
            target_bounds: None,
            blocker_process_id: None,
            blocker_window_handle: None,
            blocker_bounds: None,
            cloaked: None,
            os_error: None,
            root_bounds_failure: None,
            desktop_target_failure: None,
        }
    }
}

#[derive(Debug)]
pub struct VisibleWindowCapture {
    pub bgra: Vec<u8>,
    pub width: u32,
    pub height: u32,
    pub bounds: [i32; 4],
    /// Opaque-black redactions, in physical desktop coordinates.
    pub redacted_regions: Vec<[i32; 4]>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct ExactWindowPixelInstanceEvidence {
    pub process_creation_time_100ns: u64,
    pub window_thread_id: u32,
    pub window_class_hash: u64,
    pub owner_window_handle: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ExactWindowPixelEvidence {
    pub process_id: u32,
    pub window_handle: u64,
    pub bounds: [i32; 4],
    pub visible_bounds: [i32; 4],
    pub dpi: u32,
    pub visible: bool,
    pub minimized: bool,
    pub unobscured: bool,
    /// Closed diagnostic retained from this evidence sample's failed proof.
    /// None also supports older synthetic evidence; it is not capture authority.
    pub visibility_failure: Option<VisibleWindowCaptureDiagnostic>,
    pub instance: ExactWindowPixelInstanceEvidence,
}

pub(super) fn capture_error(message: impl Into<String>) -> VisibleWindowCaptureError {
    proof_error(VisibleWindowCaptureReason::NativeReadFailed, message)
}

pub(super) fn proof_error(
    reason: VisibleWindowCaptureReason,
    message: impl Into<String>,
) -> VisibleWindowCaptureError {
    VisibleWindowCaptureError {
        message: message.into(),
        diagnostic: Box::new(VisibleWindowCaptureDiagnostic::new(reason)),
    }
}

pub(super) fn exact_window_instance_evidence(
    process_id: u32,
    window_handle: u64,
) -> Result<ExactWindowPixelInstanceEvidence, VisibleWindowCaptureError> {
    use windows_sys::Win32::Foundation::FILETIME;
    use windows_sys::Win32::System::Threading::GetProcessTimes;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GW_OWNER, GetClassNameW, GetWindow, GetWindowThreadProcessId,
    };

    let hwnd = window_handle as *mut core::ffi::c_void;
    let mut observed_pid = 0_u32;
    let window_thread_id = unsafe { GetWindowThreadProcessId(hwnd, &mut observed_pid) };
    if window_thread_id == 0 || observed_pid != process_id {
        return Err(capture_error(
            "the exact HWND thread/process identity is unavailable",
        ));
    }
    let mut creation = FILETIME::default();
    let mut exit = FILETIME::default();
    let mut kernel = FILETIME::default();
    let mut user = FILETIME::default();
    let times_ok = process_slot::query(process_slot::Owner::Target, process_id, |process| {
        (unsafe { GetProcessTimes(process, &mut creation, &mut exit, &mut kernel, &mut user) } != 0)
            .then_some(())
    });
    if times_ok.is_none() {
        return Err(capture_error(
            "the exact process creation time is unavailable",
        ));
    }
    let process_creation_time_100ns =
        (u64::from(creation.dwHighDateTime) << 32) | u64::from(creation.dwLowDateTime);

    let mut class_name = [0_u16; 256];
    let class_len =
        unsafe { GetClassNameW(hwnd, class_name.as_mut_ptr(), class_name.len() as i32) };
    if class_len <= 0 {
        return Err(capture_error(
            "the exact HWND class identity is unavailable",
        ));
    }
    let window_class_hash = class_name[..class_len as usize]
        .iter()
        .fold(0xcbf29ce484222325_u64, |hash, unit| {
            (hash ^ u64::from(*unit)).wrapping_mul(0x100000001b3)
        });
    let owner_window_handle = unsafe { GetWindow(hwnd, GW_OWNER) } as usize as u64;
    Ok(ExactWindowPixelInstanceEvidence {
        process_creation_time_100ns,
        window_thread_id,
        window_class_hash,
        owner_window_handle,
    })
}

fn rectangles_intersect(left: [i32; 4], right: [i32; 4]) -> bool {
    if left[2] <= 0 || left[3] <= 0 || right[2] <= 0 || right[3] <= 0 {
        return false;
    }
    let left_edge = i64::from(left[0]);
    let left_top = i64::from(left[1]);
    let left_right = left_edge + i64::from(left[2]);
    let left_bottom = left_top + i64::from(left[3]);
    let right_edge = i64::from(right[0]);
    let right_top = i64::from(right[1]);
    let right_right = right_edge + i64::from(right[2]);
    let right_bottom = right_top + i64::from(right[3]);
    left_edge < right_right
        && right_edge < left_right
        && left_top < right_bottom
        && right_top < left_bottom
}

pub(super) fn physical_window_rect(window: HWND) -> Result<RECT, VisibleWindowCaptureError> {
    let mut rect = RECT::default();
    unsafe {
        DwmGetWindowAttribute(
            window,
            DWMWA_EXTENDED_FRAME_BOUNDS,
            (&raw mut rect).cast(),
            std::mem::size_of::<RECT>() as u32,
        )
    }
    .map_err(|error| {
        let mut failure = capture_error(format!("read exact physical DWM frame bounds: {error}"));
        failure.diagnostic.os_error = Some(error.code().0);
        failure
    })?;
    Ok(rect)
}

/// Root occluders may be smaller than a usable capture target. Keep every
/// positive-area rectangle in the overlap proof, including one-pixel roots.
pub(crate) fn physical_root_bounds(physical: RECT) -> Option<[i32; 4]> {
    let width = physical.right.checked_sub(physical.left)?;
    let height = physical.bottom.checked_sub(physical.top)?;
    if width <= 0 || height <= 0 {
        return None;
    }
    Some([physical.left, physical.top, width, height])
}

pub(crate) fn classify_root_bounds(physical: RECT) -> RootBoundsClass {
    let (Some(width), Some(height)) = (
        physical.right.checked_sub(physical.left),
        physical.bottom.checked_sub(physical.top),
    ) else {
        return RootBoundsClass::Overflow;
    };
    if width < 0 || height < 0 {
        RootBoundsClass::Inverted
    } else if width == 0 || height == 0 {
        RootBoundsClass::ZeroArea
    } else {
        RootBoundsClass::Positive
    }
}

fn rect_edges(rect: RECT) -> [i32; 4] {
    [rect.left, rect.top, rect.right, rect.bottom]
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct RootGeometrySample {
    pub process_id: u32,
    pub instance: ExactWindowPixelInstanceEvidence,
    pub visible: bool,
    pub cloaked: u32,
    pub dwm_edges: [i32; 4],
    pub win32_edges: [i32; 4],
}

pub(crate) fn stable_empty_root_geometry(
    physical: RECT,
    mut read_sample: impl FnMut() -> Option<RootGeometrySample>,
) -> bool {
    if classify_root_bounds(physical) != RootBoundsClass::ZeroArea {
        return false;
    }
    let Some(first) = read_sample() else {
        return false;
    };
    let Some(second) = read_sample() else {
        return false;
    };
    first == second
        && first.process_id != 0
        && first.visible
        && first.cloaked == 0
        && first.dwm_edges == rect_edges(physical)
        && first.win32_edges == rect_edges(physical)
}

fn read_root_geometry_sample(window: HWND) -> Option<RootGeometrySample> {
    let window_handle = window.0 as usize as u64;
    let mut process_id = 0;
    if unsafe { GetWindowThreadProcessId(window, Some(&mut process_id)) } == 0 {
        return None;
    }
    validate_exact_window_owner(process_id, window_handle).ok()?;
    let instance = exact_window_instance_evidence(process_id, window_handle).ok()?;
    let visible = unsafe { IsWindowVisible(window) }.as_bool();
    let mut cloaked = 0_u32;
    unsafe {
        DwmGetWindowAttribute(
            window,
            DWMWA_CLOAKED,
            (&raw mut cloaked).cast(),
            std::mem::size_of::<u32>() as u32,
        )
    }
    .ok()?;
    let dwm = physical_window_rect(window).ok()?;
    let mut win32 = RECT::default();
    unsafe { GetWindowRect(window, &mut win32) }.ok()?;
    if exact_window_instance_evidence(process_id, window_handle).ok()? != instance {
        return None;
    }
    validate_exact_window_owner(process_id, window_handle).ok()?;
    Some(RootGeometrySample {
        process_id,
        instance,
        visible,
        cloaked,
        dwm_edges: rect_edges(dwm),
        win32_edges: rect_edges(win32),
    })
}

/// Only a stable empty foreign root can omit geometry from the overlap proof.
/// All other invalid rectangles keep the original bounded failure diagnostic.
pub(crate) fn composited_root_entry(
    window_handle: u64,
    proof_target_root_window_handle: u64,
    physical: RECT,
    visible: bool,
    cloaked: Option<u32>,
    read_win32_after_failure: impl FnOnce() -> Result<RECT, i32>,
    confirm_empty_root: impl FnOnce() -> bool,
) -> Result<(u64, [i32; 4], bool), VisibleWindowCaptureError> {
    if window_handle != proof_target_root_window_handle
        && visible
        && cloaked == Some(0)
        && classify_root_bounds(physical) == RootBoundsClass::ZeroArea
        && confirm_empty_root()
    {
        return Ok((window_handle, [0; 4], false));
    }
    root_z_order_entry(window_handle, true, || physical_root_bounds(physical)).ok_or_else(|| {
        let dwm_classification = classify_root_bounds(physical);
        let (win32_raw_rect_edges, win32_classification, win32_os_error) =
            match read_win32_after_failure() {
                Ok(rect) => (
                    Some(rect_edges(rect)),
                    Some(classify_root_bounds(rect)),
                    None,
                ),
                Err(code) => (None, None, Some(code)),
            };
        let zero_area_status_mismatch = match (dwm_classification, win32_classification) {
            (
                RootBoundsClass::Positive | RootBoundsClass::ZeroArea,
                Some(RootBoundsClass::Positive | RootBoundsClass::ZeroArea),
            ) => Some(
                (dwm_classification == RootBoundsClass::ZeroArea)
                    != (win32_classification == Some(RootBoundsClass::ZeroArea)),
            ),
            _ => None,
        };
        let mut error = proof_error(
            VisibleWindowCaptureReason::RootBoundsInvalid,
            "a composited root has empty, inverted, or overflowing physical bounds",
        );
        error.diagnostic.root_bounds_failure = Some(RootBoundsFailureDiagnostic {
            root_role: if window_handle == proof_target_root_window_handle {
                RootBoundsRole::TargetRoot
            } else {
                RootBoundsRole::AboveTargetRoot
            },
            proof_target_root_window_handle,
            dwm_raw_rect_edges: rect_edges(physical),
            dwm_classification,
            visible,
            cloaked,
            win32_read_after_dwm_rejection: true,
            win32_raw_rect_edges,
            win32_classification,
            win32_os_error,
            zero_area_status_mismatch,
        });
        error
    })
}

pub(super) unsafe fn root_or_self(window: HWND) -> HWND {
    let root = unsafe { GetAncestor(window, GA_ROOT) };
    if root.0.is_null() { window } else { root }
}

pub(crate) fn root_z_order_proof(
    target_window_handle: u64,
    target_bounds: [i32; 4],
    roots: &[(u64, [i32; 4], bool)],
) -> Result<(), VisibleWindowCaptureError> {
    let regions = root_occlusion_regions(target_window_handle, target_bounds, roots)?;
    check_root_regions(target_bounds, roots, &regions)
}

fn check_root_regions(
    target_bounds: [i32; 4],
    roots: &[(u64, [i32; 4], bool)],
    regions: &[[i32; 4]],
) -> Result<(), VisibleWindowCaptureError> {
    if let Some(bounds) = regions.first() {
        let mut error = proof_error(
            VisibleWindowCaptureReason::RootOverlap,
            "a higher composited root window overlaps the exact target",
        );
        if let Some((handle, rectangle, _)) = roots.iter().find(|(_, r, visible)| {
            *visible && crate::occlusion::intersection(*r, target_bounds) == Some(*bounds)
        }) {
            error.diagnostic.blocker_bounds = Some(*rectangle);
            error.diagnostic.blocker_window_handle = Some(*handle);
        }
        error.diagnostic.cloaked = Some(0);
        return Err(error);
    }
    Ok(())
}

pub(crate) fn root_occlusion_regions(
    target_window_handle: u64,
    target_bounds: [i32; 4],
    roots: &[(u64, [i32; 4], bool)],
) -> Result<Vec<[i32; 4]>, VisibleWindowCaptureError> {
    occlusion_regions_excluding(
        target_window_handle,
        target_bounds,
        target_bounds,
        roots,
        &[],
    )
}

pub(crate) fn occlusion_regions_excluding(
    target_window_handle: u64,
    target_bounds: [i32; 4],
    capture_bounds: [i32; 4],
    roots: &[(u64, [i32; 4], bool)],
    excluded_handles: &[u64],
) -> Result<Vec<[i32; 4]>, VisibleWindowCaptureError> {
    occlusion_regions_with_helpers(
        target_window_handle,
        target_bounds,
        capture_bounds,
        roots,
        excluded_handles,
        |handle, [left, top, _, _]| {
            let (Some(right), Some(bottom)) = (left.checked_add(1), top.checked_add(1)) else {
                return false;
            };
            qt_savebits::verified_empty(
                HWND(handle as usize as *mut _),
                target_window_handle,
                RECT {
                    left,
                    top,
                    right,
                    bottom,
                },
            )
        },
    )
}

fn occlusion_regions_with_helpers(
    target_window_handle: u64,
    target_bounds: [i32; 4],
    capture_bounds: [i32; 4],
    roots: &[CompositedRoot],
    excluded_handles: &[u64],
    mut verified_empty: impl FnMut(u64, [i32; 4]) -> bool,
) -> Result<Vec<[i32; 4]>, VisibleWindowCaptureError> {
    let mut regions = Vec::new();
    let mut higher_included_bounds: Vec<[i32; 4]> = Vec::new();
    for &(window_handle, bounds, visible) in roots {
        if window_handle == target_window_handle {
            if !visible {
                return Err(proof_error(
                    VisibleWindowCaptureReason::TargetNotVisible,
                    "the exact target is not composited on the visible desktop",
                ));
            }
            return if bounds == target_bounds {
                Ok(regions)
            } else {
                Err(proof_error(
                    VisibleWindowCaptureReason::TargetBoundsChanged,
                    "the exact target bounds changed during root-window enumeration",
                ))
            };
        }
        if !visible {
            continue;
        }
        if excluded_handles.contains(&window_handle) {
            // A real included popup can cover a lower root even at 1x1.
            // Only a positively verified empty surface loses that coverage.
            if !matches!(bounds, [_, _, 1, 1]) || !verified_empty(window_handle, bounds) {
                if let Some(included_clip) = crate::occlusion::intersection(bounds, capture_bounds)
                {
                    higher_included_bounds.push(included_clip);
                }
                continue;
            }
            if rectangles_intersect(bounds, target_bounds) {
                continue;
            }
        }
        if rectangles_intersect(bounds, capture_bounds) {
            let foreign_rect =
                crate::occlusion::intersection(bounds, capture_bounds).ok_or_else(|| {
                    proof_error(
                        VisibleWindowCaptureReason::RootBoundsInvalid,
                        "invalid occluder rectangle",
                    )
                })?;
            if higher_included_bounds.is_empty() {
                // The checked intersection is already the entire redaction.
                regions.push(foreign_rect);
            } else {
                regions.extend(crate::occlusion::subtract_rects(
                    foreign_rect,
                    &higher_included_bounds,
                ));
            }
        }
    }
    Err(proof_error(
        VisibleWindowCaptureReason::TargetNotReached,
        "the exact target was not reached in the complete root-window z-order",
    ))
}

fn read_cloaking(window: HWND) -> Result<u32, i32> {
    let mut cloaked = 0_u32;
    unsafe {
        DwmGetWindowAttribute(
            window,
            DWMWA_CLOAKED,
            (&raw mut cloaked).cast(),
            std::mem::size_of::<u32>() as u32,
        )
    }
    .map(|()| cloaked)
    .map_err(|error| error.code().0)
}

// WS_VISIBLE can remain set after a virtual-desktop switch. Check the
// requested root itself as well as the other roots higher in z order.
pub(crate) fn target_is_composited(window: HWND) -> Result<bool, VisibleWindowCaptureError> {
    root_is_composited(unsafe { IsWindowVisible(window) }.as_bool(), || {
        read_cloaking(window)
    })
}

pub(crate) fn root_is_composited(
    visible: bool,
    read_cloaked: impl FnOnce() -> Result<u32, i32>,
) -> Result<bool, VisibleWindowCaptureError> {
    if !visible {
        return Ok(false);
    }
    match read_cloaked() {
        // A successfully measured cloaked window contributes no desktop pixels.
        // Neither process identity nor transparent/no-activate styles prove this.
        Ok(cloaked) => Ok(cloaked == 0),
        Err(code) => {
            let mut error = proof_error(
                VisibleWindowCaptureReason::RootCloakingUnavailable,
                "DWM could not prove whether a visible root is cloaked",
            );
            error.diagnostic.os_error = Some(code);
            Err(error)
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RootProofDecision {
    Hidden,
    Cloaked,
    Composited,
    Disjoint,
    Empty,
    Overlap,
    TargetReached,
    RejectCloakingQuery,
    RejectBoundsQuery,
    RejectBounds,
}

/// Numeric metadata only. No title, class text, executable path or backend error text.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct RootProofTraceEntry {
    pub window_handle: u64,
    pub process_id: u32,
    pub thread_id: u32,
    pub root_window_handle: u64,
    pub owner_window_handle: u64,
    pub extended_style: i64,
    pub visible: bool,
    pub minimized: bool,
    pub dpi: u32,
    pub win32_bounds: Option<[i32; 4]>,
    pub win32_bounds_error: Option<i32>,
    pub cloaked: Option<u32>,
    pub cloak_query_error: Option<i32>,
    pub dwm_bounds: Option<[i32; 4]>,
    pub dwm_bounds_error: Option<i32>,
    pub decision: RootProofDecision,
}

impl RootProofTraceEntry {
    unsafe fn read(window: HWND, visible: bool) -> Self {
        use windows::Win32::UI::WindowsAndMessaging::{
            GW_OWNER, GWL_EXSTYLE, GetWindow, GetWindowLongPtrW,
        };
        let mut process_id = 0;
        let thread_id = unsafe { GetWindowThreadProcessId(window, Some(&mut process_id)) };
        let mut bounds = RECT::default();
        let bounds_result = unsafe { GetWindowRect(window, &mut bounds) };
        Self {
            window_handle: window.0 as usize as u64,
            process_id,
            thread_id,
            root_window_handle: unsafe { root_or_self(window) }.0 as usize as u64,
            owner_window_handle: unsafe { GetWindow(window, GW_OWNER) }.unwrap_or_default().0
                as usize as u64,
            extended_style: unsafe { GetWindowLongPtrW(window, GWL_EXSTYLE) } as i64,
            visible,
            minimized: unsafe { IsIconic(window) }.as_bool(),
            dpi: unsafe { GetDpiForWindow(window) },
            win32_bounds: bounds_result
                .as_ref()
                .ok()
                .and_then(|_| physical_root_bounds(bounds)),
            win32_bounds_error: bounds_result.err().map(|error| error.code().0),
            cloaked: None,
            cloak_query_error: None,
            dwm_bounds: None,
            dwm_bounds_error: None,
            decision: if visible {
                RootProofDecision::Composited
            } else {
                RootProofDecision::Hidden
            },
        }
    }
}

#[derive(Default)]
pub(super) struct RootZOrderEnumeration {
    target_window_handle: u64,
    target_bounds: [i32; 4],
    purpose: RootPurpose,
    ignored_helper: bool,
    roots: CompositedRoots,
    failure: Option<VisibleWindowCaptureError>,
    pub(super) trace: Option<Vec<RootProofTraceEntry>>,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum RootPurpose {
    #[default]
    Inventory,
    Coverage,
}

impl RootPurpose {
    fn measured_entry(
        self,
        entry: CompositedRoot,
        trace: Option<&mut RootProofTraceEntry>,
        verify_empty_tool: impl FnOnce() -> bool,
    ) -> CompositedRoot {
        if entry.2 && (self == Self::Inventory || !verify_empty_tool()) {
            return entry;
        }
        if let Some(trace) = trace {
            // Popup proofs consume these bounds as coverage. Keep the actual
            // Win32 rectangle for diagnostics, with no composited footprint.
            trace.dwm_bounds = None;
            trace.decision = RootProofDecision::Empty;
        }
        (entry.0, [0; 4], false)
    }
}

const DCC_BUDDY_OVERLAY_CLASS: &str = "DCC.Buddy.Overlay.v1";
const DCC_CUA_AGENT_OVERLAY_PIDS: &str = "DCC_CUA_AGENT_OVERLAY_PIDS";

static TRUSTED_BUDDY_OVERLAY_PIDS: std::sync::OnceLock<
    std::sync::Mutex<std::collections::HashMap<String, u32>>,
> = std::sync::OnceLock::new();

fn trusted_buddy_overlay_pids() -> &'static std::sync::Mutex<std::collections::HashMap<String, u32>>
{
    TRUSTED_BUDDY_OVERLAY_PIDS
        .get_or_init(|| std::sync::Mutex::new(std::collections::HashMap::new()))
}

/// Bind or clear the live `dcc-buddy-daemon` process ID verified by a specific
/// host connection. Disconnecting one connection removes only its own entry so
/// healthy peer connections keep their verified overlay exemption.
pub fn set_connection_trusted_buddy_overlay_pid(connection_id: &str, pid: Option<u32>) {
    let Ok(mut map) = trusted_buddy_overlay_pids().lock() else {
        return;
    };
    match pid.filter(|&p| p != 0) {
        Some(p) => {
            map.insert(connection_id.to_owned(), p);
        }
        None => {
            map.remove(connection_id);
        }
    }
}

pub fn trusted_buddy_overlay_pid_for_connection(connection_id: &str) -> Option<u32> {
    trusted_buddy_overlay_pids()
        .lock()
        .ok()
        .and_then(|map| map.get(connection_id).copied())
}

std::thread_local! {
    static SCOPED_TRUSTED_BUDDY_PID: std::cell::Cell<Option<u32>> = const { std::cell::Cell::new(None) };
}

struct TrustedBuddyPidScopeGuard(Option<u32>);

impl Drop for TrustedBuddyPidScopeGuard {
    fn drop(&mut self) {
        SCOPED_TRUSTED_BUDDY_PID.with(|cell| cell.set(self.0));
    }
}

/// Scope the trusted `dcc-buddy-daemon` PID for the current thread's
/// capture/occlusion check, restoring the previous scope on exit.
pub fn with_trusted_buddy_overlay_pid<F, R>(pid: Option<u32>, f: F) -> R
where
    F: FnOnce() -> R,
{
    let normalized = pid.filter(|&p| p != 0);
    let prev = SCOPED_TRUSTED_BUDDY_PID.with(|cell| cell.replace(normalized));
    let _guard = TrustedBuddyPidScopeGuard(prev);
    f()
}

pub fn current_trusted_buddy_overlay_pid() -> Option<u32> {
    SCOPED_TRUSTED_BUDDY_PID.with(|cell| cell.get())
}

pub fn is_trusted_buddy_overlay_pid(pid: u32) -> bool {
    pid != 0 && current_trusted_buddy_overlay_pid() == Some(pid)
}

fn is_trusted_buddy_process_name(image_path: &[u16]) -> bool {
    // Compare only the basename in the freshly queried Win32 buffer.
    let file_name = image_path
        .rsplit(|&unit| unit == u16::from(b'\\') || unit == u16::from(b'/'))
        .next()
        .unwrap_or(image_path);
    let matches = |expected: &str| {
        file_name.len() == expected.len()
            && file_name.iter().zip(expected.bytes()).all(|(&unit, byte)| {
                u8::try_from(unit).is_ok_and(|actual| actual.eq_ignore_ascii_case(&byte))
            })
    };
    // The connection's confirmed PID, class, styles and affinity are checked independently.
    matches("agent-buddy-daemon.exe")
        || matches("dcc-buddy-daemon.exe")
        || matches("dcc-buddy.exe")
        || matches("dcc-mcp-desktop.exe")
}

/// Return the explicitly registered Agent UI PIDs that are allowed to be
/// treated as non-interactive overlays during an exact-window proof.
///
/// This is deliberately opt-in and PID-scoped. A full-screen Codex window is
/// an Agent UI surface, but it must not become an implicit exemption for every
/// window with the same executable name. The Agent Host sets this value for a
/// bounded task and clears it when the task ends.
fn registered_agent_overlay_pids() -> Vec<u32> {
    std::env::var(DCC_CUA_AGENT_OVERLAY_PIDS)
        .ok()
        .into_iter()
        .flat_map(|raw| {
            raw.split([',', ';', ' ', '\t', '\r', '\n'])
                .map(str::to_owned)
                .collect::<Vec<_>>()
        })
        .filter_map(|item| item.trim().parse::<u32>().ok())
        .filter(|pid| *pid != 0)
        .collect()
}

fn is_registered_agent_overlay(window: HWND) -> bool {
    use windows_sys::Win32::System::Threading::{PROCESS_NAME_WIN32, QueryFullProcessImageNameW};

    let mut pid = 0_u32;
    unsafe { GetWindowThreadProcessId(window, Some(&mut pid)) };
    if pid == 0 {
        return false;
    }
    let mut buf = [0_u16; 1024];
    let mut len = buf.len() as u32;
    let ok = process_slot::query(process_slot::Owner::Companion, pid, |handle| {
        (unsafe {
            QueryFullProcessImageNameW(handle, PROCESS_NAME_WIN32, buf.as_mut_ptr(), &mut len)
        } != 0)
            .then_some(())
    });
    if ok.is_none() || len == 0 || (len as usize) > buf.len() {
        return false;
    }
    let file_name = buf[..len as usize]
        .rsplit(|&unit| unit == u16::from(b'\\') || unit == u16::from(b'/'))
        .next()
        .unwrap_or(&buf[..len as usize]);
    let is_agent_image = ["ChatGPT.exe", "Codex.exe", "Antigravity.exe"]
        .into_iter()
        .any(|expected| {
            file_name.len() == expected.len()
                && file_name.iter().zip(expected.bytes()).all(|(&unit, byte)| {
                    u8::try_from(unit).is_ok_and(|actual| actual.eq_ignore_ascii_case(&byte))
                })
        });
    is_agent_image
        && (registered_agent_overlay_pids().is_empty()
            || registered_agent_overlay_pids().contains(&pid))
}

fn window_belongs_to_trusted_buddy(window: HWND) -> bool {
    use windows_sys::Win32::System::Threading::{PROCESS_NAME_WIN32, QueryFullProcessImageNameW};

    let mut pid = 0_u32;
    unsafe { GetWindowThreadProcessId(window, Some(&mut pid)) };
    if !is_trusted_buddy_overlay_pid(pid) {
        return false;
    }
    let mut buf = [0_u16; 1024];
    let mut len = buf.len() as u32;
    let ok = process_slot::query(process_slot::Owner::Companion, pid, |handle| {
        (unsafe {
            QueryFullProcessImageNameW(handle, PROCESS_NAME_WIN32, buf.as_mut_ptr(), &mut len)
        } != 0)
            .then_some(())
    });
    if ok.is_none() || len == 0 || (len as usize) > buf.len() {
        return false;
    }
    is_trusted_buddy_process_name(&buf[..len as usize])
}

/// For effect diagnostics, reuse the same class, style, capture exclusion
/// and connection-bound identity checks as the capture collector.
pub fn verified_buddy_presenter(handle: u64) -> bool {
    usize::try_from(handle)
        .is_ok_and(|n| n != 0 && is_click_through_buddy_overlay(HWND(n as *mut _)))
}

/// Only skip the optional animation handoff when an actual presenter for
/// this window already has capture exclusion and transparent input routing.
/// All later pixel, hit-test and mutation fences still run independently.
pub fn verified_buddy_layer_for_target(target: u64) -> bool {
    struct Search {
        target: u64,
        found: bool,
        invalid: bool,
    }
    unsafe extern "system" fn inspect(window: HWND, ctx: LPARAM) -> BOOL {
        use windows::Win32::UI::WindowsAndMessaging::GetPropW;
        use windows::core::w;
        // SAFETY: EnumWindows invokes this synchronously for the stack value below.
        let search = unsafe { &mut *(ctx.0 as *mut Search) };
        if !unsafe { IsWindowVisible(window) }.as_bool() {
            return BOOL(1);
        }
        let bound = unsafe { GetPropW(window, w!("DCC.Buddy.TargetHwnd")) }.0 as usize as u64;
        if bound == search.target {
            if !is_click_through_buddy_overlay(window) {
                search.invalid = true;
                return BOOL(0);
            }
            search.found = true;
        }
        BOOL(1)
    }
    if target == 0 || current_trusted_buddy_overlay_pid().is_none() {
        return false;
    }
    let mut search = Search {
        target,
        found: false,
        invalid: false,
    };
    // SAFETY: search lives through enumeration, and the callback never retains it.
    let complete = unsafe { EnumWindows(Some(inspect), LPARAM(&raw mut search as isize)) }.is_ok();
    complete && search.found && !search.invalid
}

fn is_click_through_buddy_overlay(window: HWND) -> bool {
    use windows::Win32::UI::WindowsAndMessaging::{
        GWL_EXSTYLE, GetClassNameW, GetWindowDisplayAffinity, GetWindowLongPtrW,
        WDA_EXCLUDEFROMCAPTURE, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TRANSPARENT,
    };
    // Unrelated windows never need a display-affinity query. Still validate
    // each candidate's owner, styles, affinity and class on every pass.
    let Some(expected) = current_trusted_buddy_overlay_pid() else {
        return false;
    };
    let mut pid = 0;
    if unsafe { GetWindowThreadProcessId(window, Some(&mut pid)) } == 0 || pid != expected {
        return false;
    }
    let ex_style = unsafe { GetWindowLongPtrW(window, GWL_EXSTYLE) } as u32;
    let required = WS_EX_LAYERED.0 | WS_EX_TRANSPARENT.0 | WS_EX_NOACTIVATE.0;
    if (ex_style & required) != required {
        return false;
    }
    let mut affinity = 0_u32;
    if unsafe { GetWindowDisplayAffinity(window, &mut affinity) }.is_err()
        || affinity != WDA_EXCLUDEFROMCAPTURE.0
    {
        return false;
    }
    let mut buf = [0_u16; 64];
    let len = unsafe { GetClassNameW(window, &mut buf) };
    if len <= 0 || (len as usize) > buf.len() {
        return false;
    }
    if !buf[..len as usize]
        .iter()
        .copied()
        .eq(DCC_BUDDY_OVERLAY_CLASS.encode_utf16())
    {
        return false;
    }
    window_belongs_to_trusted_buddy(window)
}

unsafe extern "system" fn collect_root_z_order(window: HWND, context: LPARAM) -> BOOL {
    let enumeration = unsafe { &mut *(context.0 as *mut RootZOrderEnumeration) };
    if enumeration.roots.len() >= MAX_ROOT_WINDOWS {
        enumeration.failure = Some(proof_error(
            VisibleWindowCaptureReason::RootEnumerationIncomplete,
            "the bounded root-window enumeration did not reach the exact target",
        ));
        return BOOL(0);
    }
    let visible = unsafe { IsWindowVisible(window) }.as_bool();
    let window_handle = window.0 as usize as u64;
    // Explicitly registered Agent UI surfaces are control overlays. They may
    // cover the desktop visually, but they cannot receive the target's input
    // and must not make the exact target fail closed as an unrelated foreign
    // occluder. The PID and executable name are revalidated on every pass.
    if visible
        && window_handle != enumeration.target_window_handle
        && is_registered_agent_overlay(window)
    {
        enumeration.roots.push((window_handle, [0; 4], false));
        return BOOL(1);
    }
    if visible
        && window_handle != enumeration.target_window_handle
        && is_click_through_buddy_overlay(window)
    {
        enumeration.roots.push((window_handle, [0; 4], false));
        return BOOL(1);
    }
    // Fast zero-IPC rejection for foreign windows during non-traced live proofs:
    // 1. Minimized foreign windows cannot occlude a foreground target.
    // 2. Non-empty Win32 bounds strictly disjoint from target_bounds cannot
    //    produce overlapping DWM extended bounds (which lie inside GetWindowRect).
    if visible && enumeration.trace.is_none() && window_handle != enumeration.target_window_handle {
        if unsafe { IsIconic(window) }.as_bool() {
            enumeration.roots.push((window_handle, [0; 4], false));
            return BOOL(1);
        }
        let mut win32 = RECT::default();
        if unsafe { GetWindowRect(window, &mut win32) }.is_ok()
            && let Some(raw_bounds) = physical_root_bounds(win32)
            && !rectangles_intersect(raw_bounds, enumeration.target_bounds)
        {
            enumeration.roots.push((window_handle, raw_bounds, true));
            return BOOL(1);
        }
    }
    let mut trace = enumeration
        .trace
        .as_ref()
        .map(|_| unsafe { RootProofTraceEntry::read(window, visible) });
    let measured: Result<_, VisibleWindowCaptureError> = (|| {
        let mut measured_cloaked = None;
        let composited = root_is_composited(visible, || {
            let result = read_cloaking(window);
            if let Ok(cloaked) = result {
                measured_cloaked = Some(cloaked);
            }
            if let Some(trace) = trace.as_mut() {
                match result {
                    Ok(cloaked) => trace.cloaked = Some(cloaked),
                    Err(error) => {
                        trace.cloak_query_error = Some(error);
                        trace.decision = RootProofDecision::RejectCloakingQuery;
                    }
                }
            }
            result
        })?;
        if !composited {
            if let Some(trace) = trace.as_mut() {
                trace.decision = if visible {
                    RootProofDecision::Cloaked
                } else {
                    RootProofDecision::Hidden
                };
            }
            return Ok((window_handle, [0; 4], false));
        }
        let rect = physical_window_rect(window).map_err(|mut error| {
            error.diagnostic.reason = VisibleWindowCaptureReason::RootBoundsUnavailable;
            if let Some(trace) = trace.as_mut() {
                trace.dwm_bounds_error = error.diagnostic.os_error;
                trace.decision = RootProofDecision::RejectBoundsQuery;
            }
            error
        })?;
        if let Some(trace) = trace.as_mut() {
            trace.dwm_bounds = physical_root_bounds(rect);
            trace.decision = match trace.dwm_bounds {
                None => RootProofDecision::RejectBounds,
                Some(_) if window_handle == enumeration.target_window_handle => {
                    RootProofDecision::TargetReached
                }
                Some(bounds) if rectangles_intersect(bounds, enumeration.target_bounds) => {
                    RootProofDecision::Overlap
                }
                Some(_) => RootProofDecision::Disjoint,
            };
        }
        let entry = composited_root_entry(
            window_handle,
            enumeration.target_window_handle,
            rect,
            visible,
            measured_cloaked,
            || {
                let mut win32 = RECT::default();
                unsafe { GetWindowRect(window, &mut win32) }
                    .map(|()| win32)
                    .map_err(|error| error.code().0)
            },
            || stable_empty_root_geometry(rect, || read_root_geometry_sample(window)),
        )?;
        let measured = enumeration
            .purpose
            .measured_entry(entry, trace.as_mut(), || {
                qt_savebits::verified_empty(window, enumeration.target_window_handle, rect)
            });
        enumeration.ignored_helper |= entry.2 && !measured.2;
        Ok(measured)
    })();
    if let (Some(entries), Some(trace)) = (enumeration.trace.as_mut(), trace) {
        entries.push(trace);
    }
    let entry = match measured {
        Ok(entry) => entry,
        Err(mut error) => {
            let mut process_id = 0;
            unsafe { GetWindowThreadProcessId(window, Some(&mut process_id)) };
            error.diagnostic.blocker_window_handle = Some(window_handle);
            error.diagnostic.blocker_process_id = (process_id != 0).then_some(process_id);
            enumeration.failure = Some(error);
            return BOOL(0);
        }
    };
    enumeration.roots.push(entry);
    if window_handle == enumeration.target_window_handle {
        BOOL(0)
    } else {
        BOOL(1)
    }
}

pub(crate) fn root_z_order_entry<ReadBounds>(
    window_handle: u64,
    visible: bool,
    read_visible_bounds: ReadBounds,
) -> Option<(u64, [i32; 4], bool)>
where
    ReadBounds: FnOnce() -> Option<[i32; 4]>,
{
    if !visible {
        return Some((window_handle, [0; 4], false));
    }
    let bounds = read_visible_bounds()?;
    (bounds[2] > 0 && bounds[3] > 0).then_some((window_handle, bounds, true))
}

type CompositedRoot = (u64, [i32; 4], bool);
type CompositedRoots = Vec<CompositedRoot>;
type RootEnumerationResult = (
    Result<CompositedRoots, VisibleWindowCaptureError>,
    Vec<RootProofTraceEntry>,
);

// Popup membership and WGC stack comparisons need the complete inventory,
// including owned helpers that contribute no pixels to the desktop crop.
pub(super) unsafe fn enumerate_target_roots(
    target: HWND,
    rect: RECT,
    trace: bool,
) -> RootEnumerationResult {
    let roots = unsafe { enumerate_roots(target, rect, trace, RootPurpose::Inventory) };
    (roots.result, roots.trace)
}

struct EnumeratedRoots {
    result: Result<CompositedRoots, VisibleWindowCaptureError>,
    trace: Vec<RootProofTraceEntry>,
    ignored_helper: bool,
}

unsafe fn enumerate_roots(
    target: HWND,
    rect: RECT,
    trace: bool,
    purpose: RootPurpose,
) -> EnumeratedRoots {
    let target_root = unsafe { root_or_self(target) };
    let target_window_handle = target_root.0 as usize as u64;
    let mut enumeration = RootZOrderEnumeration {
        target_window_handle,
        target_bounds: physical_root_bounds(rect).unwrap_or_default(),
        purpose,
        trace: trace.then(Vec::new),
        ..Default::default()
    };
    let result = unsafe {
        EnumWindows(
            Some(collect_root_z_order),
            LPARAM(&mut enumeration as *mut RootZOrderEnumeration as isize),
        )
    };
    let target_was_reached = enumeration
        .roots
        .last()
        .is_some_and(|(window_handle, _, _)| *window_handle == target_window_handle);
    let proof = if let Some(error) = enumeration.failure {
        Err(error)
    } else if let Err(error) = result
        && !target_was_reached
    {
        let mut failure = proof_error(
            VisibleWindowCaptureReason::RootEnumerationIncomplete,
            "Windows could not enumerate the complete root-window z-order",
        );
        failure.diagnostic.os_error = Some(error.code().0);
        Err(failure)
    } else {
        Ok(enumeration.roots)
    };
    let proof = proof.map_err(|mut error| {
        error.diagnostic.target_bounds = physical_root_bounds(rect);
        if let Some(blocker) = error.diagnostic.blocker_window_handle {
            let mut process_id = 0;
            unsafe {
                GetWindowThreadProcessId(HWND(blocker as usize as *mut _), Some(&mut process_id))
            };
            error.diagnostic.blocker_process_id = (process_id != 0).then_some(process_id);
        }
        error
    });
    EnumeratedRoots {
        result: proof,
        trace: enumeration.trace.unwrap_or_default(),
        ignored_helper: enumeration.ignored_helper,
    }
}

pub(super) unsafe fn enumerate_target_root_proof(
    target: HWND,
    rect: RECT,
    trace: bool,
) -> (
    Result<(), VisibleWindowCaptureError>,
    Vec<RootProofTraceEntry>,
) {
    let (proof, trace) = unsafe { enumerate_proof(target, rect, trace, None) };
    (proof.map(|_| ()), trace)
}

unsafe fn enumerate_proof(
    target: HWND,
    rect: RECT,
    trace: bool,
    input: Option<&mut InputOcclusion>,
) -> (
    Result<bool, VisibleWindowCaptureError>,
    Vec<RootProofTraceEntry>,
) {
    let EnumeratedRoots {
        result: roots,
        trace,
        ignored_helper,
    } = unsafe { enumerate_roots(target, rect, trace, RootPurpose::Coverage) };
    let bounds = physical_root_bounds(rect).unwrap_or_default();
    let proof = roots
        .and_then(|roots| {
            let root = unsafe { root_or_self(target) }.0 as usize as u64;
            if let Some(output) = input {
                output.regions = root_occlusion_regions(root, bounds, &roots)?;
                output.roots = roots;
                check_root_regions(bounds, &output.roots, &output.regions)
            } else {
                root_z_order_proof(root, bounds, &roots)
            }
        })
        .map_err(|mut error| {
            error.diagnostic.target_bounds = Some(bounds);
            if let Some(blocker) = error.diagnostic.blocker_window_handle {
                let mut pid = 0;
                unsafe {
                    GetWindowThreadProcessId(HWND(blocker as usize as *mut _), Some(&mut pid));
                }
                error.diagnostic.blocker_process_id = (pid != 0).then_some(pid);
            }
            error
        });
    (proof.map(|_| ignored_helper), trace)
}

unsafe fn target_redactions(
    target: HWND,
    rect: RECT,
) -> Result<Vec<[i32; 4]>, VisibleWindowCaptureError> {
    let roots = unsafe { enumerate_roots(target, rect, false, RootPurpose::Coverage) }.result;
    let mut regions = root_occlusion_regions(
        unsafe { root_or_self(target) }.0 as usize as u64,
        physical_root_bounds(rect).unwrap_or_default(),
        &roots?,
    )?;
    regions.sort_unstable();
    regions.dedup();
    Ok(regions)
}

/// Metadata-only proof for the actual physical pointer location, not a PID-wide permission.
pub fn exact_window_point_visible(
    process_id: u32,
    window_handle: u64,
    point: (i32, i32),
) -> Result<bool, VisibleWindowCaptureError> {
    exact_window_point_evidence(process_id, window_handle, point).map(|sample| sample.visible)
}

pub(crate) struct ExactWindowPointEvidence {
    pub visible: bool,
    pub hit_window_handle: Option<u64>,
    pub hit_process_id: Option<u32>,
    pub hit_root_window_handle: Option<u64>,
    pub hit_is_target_or_child: bool,
    pub overlap_refusal: Option<&'static str>,
    pub redacted_regions: Vec<[i32; 4]>,
}

pub(crate) fn exact_window_point_evidence(
    process_id: u32,
    window_handle: u64,
    point: (i32, i32),
) -> Result<ExactWindowPointEvidence, VisibleWindowCaptureError> {
    let _dpi_scope = ThreadDpiAwarenessGuard::per_monitor_v2()?;
    validate_exact_window_owner(process_id, window_handle)
        .map_err(|e| capture_error(e.to_string()))?;
    let hwnd = HWND(window_handle as usize as *mut _);
    let rect = physical_capture_rect(physical_window_rect(hwnd)?)?;
    let regions = unsafe { target_redactions(hwnd, rect) }?;
    point_from_regions(process_id, window_handle, point, rect, regions)
}

fn point_from_regions(
    process_id: u32,
    window_handle: u64,
    point: (i32, i32),
    rect: RECT,
    regions: Vec<[i32; 4]>,
) -> Result<ExactWindowPointEvidence, VisibleWindowCaptureError> {
    let hwnd = HWND(window_handle as usize as *mut _);
    let hit = unsafe {
        WindowFromPoint(POINT {
            x: point.0,
            y: point.1,
        })
    };
    let target_hit = hit == hwnd || unsafe { IsChild(hwnd, hit) }.as_bool();
    let mut hit_pid = 0;
    let hit_root = if hit.0.is_null() {
        hit
    } else {
        unsafe { GetWindowThreadProcessId(hit, Some(&mut hit_pid)) };
        unsafe { root_or_self(hit) }
    };
    validate_exact_window_owner(process_id, window_handle)
        .map_err(|e| capture_error(e.to_string()))?;
    let visible = target_hit
        && crate::occlusion::point_visible(
            point,
            physical_root_bounds(rect).unwrap_or_default(),
            &regions,
        );
    Ok(ExactWindowPointEvidence {
        visible,
        hit_window_handle: (!hit.0.is_null()).then_some(hit.0 as usize as u64),
        hit_process_id: (hit_pid != 0).then_some(hit_pid),
        hit_root_window_handle: (!hit_root.0.is_null()).then_some(hit_root.0 as usize as u64),
        hit_is_target_or_child: target_hit,
        overlap_refusal: None,
        redacted_regions: regions,
    })
}

unsafe fn prove_target_unobscured(
    target: HWND,
    rect: RECT,
) -> Result<bool, VisibleWindowCaptureError> {
    unsafe { enumerate_proof(target, rect, false, None) }.0
}

pub(crate) fn physical_capture_rect(physical: RECT) -> Result<RECT, VisibleWindowCaptureError> {
    if !physical_root_bounds(physical).is_some_and(|bounds| bounds[2] > 4 && bounds[3] > 4) {
        return Err(proof_error(
            VisibleWindowCaptureReason::TargetBoundsInvalid,
            "the exact HWND physical desktop rectangle is invalid",
        ));
    }
    Ok(physical)
}

pub(crate) fn physical_rectangle_within_desktop(target: [i32; 4], desktop: [i32; 4]) -> bool {
    target[2] > 0
        && target[3] > 0
        && desktop[2] > 0
        && desktop[3] > 0
        && target[0] >= desktop[0]
        && target[1] >= desktop[1]
        && i64::from(target[0]) + i64::from(target[2])
            <= i64::from(desktop[0]) + i64::from(desktop[2])
        && i64::from(target[1]) + i64::from(target[3])
            <= i64::from(desktop[1]) + i64::from(desktop[3])
}

/// GetDIBits requires the bitmap to be deselected. Restore even after a failed
/// copy; never publish a partial scanline readback as a complete exact frame.
pub(crate) fn finish_bitmap_readback(
    copied: Result<(), i32>,
    expected_rows: u32,
    restore_bitmap: impl FnOnce() -> bool,
    read_rows: impl FnOnce() -> i32,
    cleanup: impl FnOnce(),
) -> Result<(), VisibleWindowCaptureError> {
    let result = (|| {
        let restored = restore_bitmap();
        if let Err(code) = copied {
            let mut error = capture_error("copy visible window pixels");
            error.diagnostic.os_error = Some(code);
            return Err(error);
        }
        if !restored {
            return Err(capture_error(
                "deselect the exact capture bitmap before readback",
            ));
        }
        if expected_rows == 0 || i64::from(read_rows()) != i64::from(expected_rows) {
            return Err(capture_error("read every exact capture bitmap scanline"));
        }
        Ok(())
    })();
    cleanup();
    result
}

/// Snapshot the native evidence used to fence one exact-window pixel frame.
pub fn exact_window_pixel_evidence(
    process_id: u32,
    window_handle: u64,
) -> Result<ExactWindowPixelEvidence, VisibleWindowCaptureError> {
    exact_evidence_for_input(process_id, window_handle, &[], &mut Default::default())
        .map(|(evidence, _, _)| evidence)
}

#[derive(Default)]
struct InputOcclusion {
    regions: Vec<[i32; 4]>,
    roots: CompositedRoots,
}

type RouteHit = ((i32, i32), ExactWindowPointEvidence);

/// Return the first refused point, or the last proof if all points pass.
/// No desktop evidence escapes this read-only preflight for use in a mutation.
fn inspect_route<E>(
    points: &[(i32, i32)],
    mut regions: Vec<[i32; 4]>,
    mut inspect: impl FnMut((i32, i32), Vec<[i32; 4]>) -> Result<ExactWindowPointEvidence, E>,
) -> Result<Option<RouteHit>, E> {
    for (index, &point) in points.iter().enumerate() {
        let proof = inspect(point, regions)?;
        if !proof.visible || index + 1 == points.len() {
            return Ok(Some((point, proof)));
        }
        // Only the returned hit needs to keep this preflight's full map.
        regions = proof.redacted_regions;
    }
    Ok(None)
}

/// Both facts refer to the very same fresh z-order traversal. Never share
/// regions between mutations or across input checks. A point still needs
/// a direct hit test and a final independent target-state check by the fence.
pub(crate) fn exact_evidence_for_input(
    process_id: u32,
    window_handle: u64,
    points: &[(i32, i32)],
    context: &mut pointer_route::PointerContext,
) -> Result<(ExactWindowPixelEvidence, Option<RouteHit>, bool), VisibleWindowCaptureError> {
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
    let mut rect = RECT::default();
    unsafe { GetWindowRect(hwnd, &mut rect) }
        .map_err(|error| capture_error(format!("read exact PMv2 window bounds: {error}")))?;
    let width = rect.right - rect.left;
    let height = rect.bottom - rect.top;
    if width <= 4 || height <= 4 {
        return Err(proof_error(
            VisibleWindowCaptureReason::TargetBoundsInvalid,
            format!("the exact HWND has invalid bounds {width}x{height}"),
        ));
    }
    validate_exact_window_owner(process_id, window_handle)
        .map_err(|error| capture_error(error.to_string()))?;
    let dpi = unsafe { GetDpiForWindow(hwnd) };
    if dpi == 0 {
        return Err(capture_error("the exact HWND DPI is unavailable"));
    }
    let visible_rect = physical_capture_rect(physical_window_rect(hwnd)?)?;
    let visible = target_is_composited(hwnd)?;
    let minimized = unsafe { IsIconic(hwnd) }.as_bool();
    let mut occlusion = InputOcclusion::default();
    let proof = if !visible || minimized {
        Err(proof_error(
            VisibleWindowCaptureReason::TargetNotVisible,
            "the exact HWND is not on the visible desktop",
        ))
    } else {
        unsafe { enumerate_proof(hwnd, visible_rect, false, Some(&mut occlusion)) }.0
    };
    let visibility_failure = proof.err().map(|error| *error.diagnostic);
    let evidence = ExactWindowPixelEvidence {
        process_id,
        window_handle,
        bounds: [rect.left, rect.top, width, height],
        visible_bounds: [
            visible_rect.left,
            visible_rect.top,
            visible_rect.right - visible_rect.left,
            visible_rect.bottom - visible_rect.top,
        ],
        dpi,
        visible,
        minimized,
        unobscured: visibility_failure.is_none(),
        visibility_failure,
        instance: exact_window_instance_evidence(process_id, window_handle)?,
    };
    let hit = match points {
        [_, ..]
            if evidence.unobscured
                || evidence
                    .visibility_failure
                    .is_some_and(|d| d.reason == VisibleWindowCaptureReason::RootOverlap) =>
        {
            validate_exact_window_owner(process_id, window_handle)
                .map_err(|e| capture_error(e.to_string()))?;
            let current = physical_capture_rect(physical_window_rect(hwnd)?)?;
            if physical_root_bounds(current) != physical_root_bounds(visible_rect) {
                return Err(proof_error(
                    VisibleWindowCaptureReason::TargetBoundsChanged,
                    "physical bounds changed before the point hit test",
                ));
            }
            occlusion.regions.sort_unstable();
            occlusion.regions.dedup();
            let mut route = context.route(points);
            inspect_route(points, occlusion.regions, |point, regions| {
                let mut proof =
                    point_from_regions(process_id, window_handle, point, current, regions)?;
                // Only the pointer delivery decision may use this additional
                // evidence. Keep the full occlusion map for capture and diagnosis.
                if proof.visible && !route.same_recipient(&evidence, &proof) {
                    proof.visible = false;
                    proof.overlap_refusal = Some("The bound WebView2 recipient changed.");
                } else if !proof.visible && !evidence.unobscured {
                    match route.confirmed(&evidence, &proof, point, &occlusion.roots) {
                        Ok(()) => proof.visible = true,
                        Err(reason) => proof.overlap_refusal = Some(reason),
                    }
                }
                Ok::<_, VisibleWindowCaptureError>(proof)
            })?
        }
        _ => None,
    };
    let keyboard_pass_through = if points.is_empty() && !evidence.unobscured {
        pointer_route::confirmed_keyboard(&evidence, &occlusion.roots)
    } else {
        false
    };
    Ok((evidence, hit, keyboard_pass_through))
}

/// Capture only an exact HWND's currently visible screen rectangle.
///
/// This fallback never asks the target process to paint. It is allowed only
/// when complete root-window z-order proof shows that no higher root covers the
/// target, preventing a desktop crop from being mislabeled as target pixels.
pub fn capture_visible_window(
    process_id: u32,
    window_handle: u64,
) -> Result<VisibleWindowCapture, VisibleWindowCaptureError> {
    capture_desktop_window(process_id, window_handle, false)
}

/// Snapshot fallback: publish only target pixels, redacting every proven root occluder.
pub fn capture_redacted_visible_window(
    process_id: u32,
    window_handle: u64,
) -> Result<VisibleWindowCapture, VisibleWindowCaptureError> {
    capture_desktop_window(process_id, window_handle, true)
}

fn capture_desktop_window(
    process_id: u32,
    window_handle: u64,
    allow_partial: bool,
) -> Result<VisibleWindowCapture, VisibleWindowCaptureError> {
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
    if !target_is_composited(hwnd)? {
        return Err(proof_error(
            VisibleWindowCaptureReason::TargetNotVisible,
            "the exact HWND is hidden",
        ));
    }

    let rect = physical_capture_rect(physical_window_rect(hwnd)?)?;
    let width = rect.right - rect.left;
    let height = rect.bottom - rect.top;
    if width <= 4 || height <= 4 {
        return Err(proof_error(
            VisibleWindowCaptureReason::TargetBoundsInvalid,
            format!("the exact HWND has invalid bounds {width}x{height}"),
        ));
    }
    let bounds = [rect.left, rect.top, width, height];
    let desktop = unsafe {
        [
            GetSystemMetrics(SM_XVIRTUALSCREEN),
            GetSystemMetrics(SM_YVIRTUALSCREEN),
            GetSystemMetrics(SM_CXVIRTUALSCREEN),
            GetSystemMetrics(SM_CYVIRTUALSCREEN),
        ]
    };
    if !physical_rectangle_within_desktop(bounds, desktop) {
        let mut error = proof_error(
            VisibleWindowCaptureReason::TargetOutsideDesktop,
            "the complete exact HWND rectangle is not inside the physical virtual desktop",
        );
        error.diagnostic.target_bounds = Some(bounds);
        return Err(error);
    }
    let (redacted_regions, ignored_helper) = if allow_partial {
        (unsafe { target_redactions(hwnd, rect) }?, false)
    } else {
        (Vec::new(), unsafe { prove_target_unobscured(hwnd, rect) }?)
    };

    let physical_rect = physical_capture_rect(rect)?;
    let capture =
        bitblt_desktop_region(process_id, window_handle, physical_rect, redacted_regions)?;
    if allow_partial {
        // Readback already masked these exact regions and rejected total coverage.
        // Recheck even an initially clear window for newly arrived occluders.
        let current = unsafe { target_redactions(hwnd, rect) }?;
        return verify_capture_redactions(capture, &current);
    }
    verify_helper_exclusion(capture, ignored_helper, || {
        unsafe { prove_target_unobscured(hwnd, rect) }.map(|_| ())
    })
}

// A helper that was transparent before BitBlt may now be visible.
// Pay for a second proof only when exclusion relied on that evidence.
fn verify_helper_exclusion(
    capture: VisibleWindowCapture,
    ignored_helper: bool,
    recheck: impl FnOnce() -> Result<(), VisibleWindowCaptureError>,
) -> Result<VisibleWindowCapture, VisibleWindowCaptureError> {
    if ignored_helper {
        recheck()?;
    }
    Ok(capture)
}

fn verify_capture_redactions(
    capture: VisibleWindowCapture,
    current: &[[i32; 4]],
) -> Result<VisibleWindowCapture, VisibleWindowCaptureError> {
    if capture.redacted_regions != current {
        return Err(proof_error(
            VisibleWindowCaptureReason::RootOverlap,
            "root occlusion changed during capture; pixels were discarded",
        ));
    }
    Ok(capture)
}

// During a desktop transition the inventory can momentarily still report
// the old HWND. Require an actual desktop hit in the original window before
// and after readback. This is an additional rejection check, never a substitute
// for z-order, redaction, physical identity or input-authority checks.
fn verify_desktop_target(
    window: HWND,
    process_id: u32,
    phase: DesktopTargetVerificationPhase,
    redacted_region_count: usize,
) -> Result<(), VisibleWindowCaptureError> {
    if !target_is_composited(window)? || unsafe { IsIconic(window) }.as_bool() {
        return Err(proof_error(
            VisibleWindowCaptureReason::TargetNotVisible,
            "target left the composed desktop",
        ));
    }
    let rect = physical_capture_rect(physical_window_rect(window)?)?;
    let Some(bounds) = physical_root_bounds(rect) else {
        return Err(proof_error(
            VisibleWindowCaptureReason::TargetBoundsInvalid,
            "invalid desktop target",
        ));
    };
    let summary = probe_target_hits(bounds, |x, y| {
        let hit = unsafe { WindowFromPoint(POINT { x, y }) };
        if hit.0.is_null() {
            DesktopHitClass::Null
        } else if hit == window || unsafe { IsChild(window, hit) }.as_bool() {
            DesktopHitClass::TargetOrChild
        } else {
            let mut hit_pid = 0_u32;
            let hit_thread = unsafe { GetWindowThreadProcessId(hit, Some(&mut hit_pid)) };
            if hit_thread == 0 || hit_pid == 0 {
                DesktopHitClass::OwnerUnavailable
            } else if hit_pid == process_id {
                DesktopHitClass::SameProcessOtherWindow
            } else {
                DesktopHitClass::ForeignProcessWindow
            }
        }
    });
    if let Err(probe) = summary {
        let virtual_desktop = unsafe {
            [
                GetSystemMetrics(SM_XVIRTUALSCREEN),
                GetSystemMetrics(SM_YVIRTUALSCREEN),
                GetSystemMetrics(SM_CXVIRTUALSCREEN),
                GetSystemMetrics(SM_CYVIRTUALSCREEN),
            ]
        };
        let foreground = unsafe { GetForegroundWindow() };
        let target_is_foreground = !foreground.0.is_null() && foreground == window;
        let foreground_same_process = if foreground.0.is_null() {
            None
        } else {
            let mut fg_pid = 0_u32;
            let fg_thread = unsafe { GetWindowThreadProcessId(foreground, Some(&mut fg_pid)) };
            if fg_thread == 0 || fg_pid == 0 {
                None
            } else {
                Some(fg_pid == process_id)
            }
        };
        let target_visible = unsafe { IsWindowVisible(window) }.as_bool();
        let target_minimized = unsafe { IsIconic(window) }.as_bool();
        let target_cloaked = read_cloaking(window).ok();
        let root_occlusion_check = if redacted_region_count == 0 {
            DesktopRootOcclusionCheck::Unobscured
        } else {
            DesktopRootOcclusionCheck::RedactedRegionsPresent
        };
        let mut error = proof_error(
            VisibleWindowCaptureReason::TargetNotVisible,
            "no desktop hit belonged to the exact HWND",
        );
        error.diagnostic.target_bounds = Some(bounds);
        error.diagnostic.cloaked = target_cloaked;
        error.diagnostic.desktop_target_failure = Some(DesktopTargetFailureDiagnostic {
            phase,
            target_visible,
            target_minimized,
            target_cloaked,
            target_is_foreground,
            foreground_same_process,
            root_occlusion_check,
            redacted_region_count: u32::try_from(redacted_region_count).unwrap_or(u32::MAX),
            thread_dpi_context: dpi_context(),
            target_dpi: unsafe { GetDpiForWindow(window) },
            virtual_desktop,
            target_bounds: bounds,
            target_inside_virtual_desktop: physical_rectangle_within_desktop(
                bounds,
                virtual_desktop,
            ),
            probe_points_tested: probe.probe_points_tested,
            target_or_child_hits: probe.target_or_child_hits,
            null_hits: probe.null_hits,
            same_process_other_window_hits: probe.same_process_other_window_hits,
            foreign_process_window_hits: probe.foreign_process_window_hits,
            owner_unavailable_hits: probe.owner_unavailable_hits,
            sample_point: probe.sample_point,
            sample_hit_class: probe.sample_hit_class,
            authorizes_capture_or_input: false,
            readback_hit_test_required: true,
        });
        return Err(error);
    }
    Ok(())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct DesktopHitProbeSummary {
    probe_points_tested: u8,
    target_or_child_hits: u8,
    null_hits: u8,
    same_process_other_window_hits: u8,
    foreign_process_window_hits: u8,
    owner_unavailable_hits: u8,
    sample_point: [i32; 2],
    sample_hit_class: DesktopHitClass,
}

fn probe_target_hits(
    [x, y, w, h]: [i32; 4],
    mut classify: impl FnMut(i32, i32) -> DesktopHitClass,
) -> Result<(), DesktopHitProbeSummary> {
    let mut summary = DesktopHitProbeSummary {
        probe_points_tested: 0,
        target_or_child_hits: 0,
        null_hits: 0,
        same_process_other_window_hits: 0,
        foreign_process_window_hits: 0,
        owner_unavailable_hits: 0,
        sample_point: [x.saturating_add(w / 2), y.saturating_add(h / 2)],
        sample_hit_class: DesktopHitClass::Null,
    };
    // Center first, then inset edges and corners for redacted windows.
    for v in [2, 1, 3] {
        for u in [2, 1, 3] {
            let px = x.saturating_add(w / 4 * u);
            let py = y.saturating_add(h / 4 * v);
            let hit = classify(px, py);
            if summary.probe_points_tested == 0 {
                summary.sample_point = [px, py];
                summary.sample_hit_class = hit;
            }
            summary.probe_points_tested = summary.probe_points_tested.saturating_add(1);
            match hit {
                DesktopHitClass::TargetOrChild => return Ok(()),
                DesktopHitClass::Null => {
                    summary.null_hits = summary.null_hits.saturating_add(1);
                }
                DesktopHitClass::SameProcessOtherWindow => {
                    summary.same_process_other_window_hits =
                        summary.same_process_other_window_hits.saturating_add(1);
                }
                DesktopHitClass::ForeignProcessWindow => {
                    summary.foreign_process_window_hits =
                        summary.foreign_process_window_hits.saturating_add(1);
                }
                DesktopHitClass::OwnerUnavailable => {
                    summary.owner_unavailable_hits =
                        summary.owner_unavailable_hits.saturating_add(1);
                }
            }
        }
    }
    Err(summary)
}

pub(super) const VISIBLE_CAPTURE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(3);
const MAX_IN_FLIGHT_VISIBLE_CAPTURES: usize = 4;

static VISIBLE_CAPTURE_IN_FLIGHT: std::sync::atomic::AtomicUsize =
    std::sync::atomic::AtomicUsize::new(0);

struct VisibleCaptureSlot(&'static std::sync::atomic::AtomicUsize);

impl VisibleCaptureSlot {
    fn acquire_from(
        counter: &'static std::sync::atomic::AtomicUsize,
        limit: usize,
    ) -> Option<Self> {
        use std::sync::atomic::Ordering;
        let mut current = counter.load(Ordering::Acquire);
        loop {
            if current >= limit {
                return None;
            }
            match counter.compare_exchange_weak(
                current,
                current + 1,
                Ordering::AcqRel,
                Ordering::Acquire,
            ) {
                Ok(_) => return Some(Self(counter)),
                Err(observed) => current = observed,
            }
        }
    }
}

impl Drop for VisibleCaptureSlot {
    fn drop(&mut self) {
        self.0.fetch_sub(1, std::sync::atomic::Ordering::AcqRel);
    }
}

pub(super) fn run_bounded_visible_capture<T, F>(
    timeout: std::time::Duration,
    operation: F,
) -> Result<T, VisibleWindowCaptureError>
where
    T: Send + 'static,
    F: FnOnce() -> Result<T, VisibleWindowCaptureError> + Send + 'static,
{
    run_bounded_visible_capture_with_slot(
        &VISIBLE_CAPTURE_IN_FLIGHT,
        MAX_IN_FLIGHT_VISIBLE_CAPTURES,
        timeout,
        operation,
    )
}

fn run_bounded_visible_capture_with_slot<T, F>(
    counter: &'static std::sync::atomic::AtomicUsize,
    limit: usize,
    timeout: std::time::Duration,
    operation: F,
) -> Result<T, VisibleWindowCaptureError>
where
    T: Send + 'static,
    F: FnOnce() -> Result<T, VisibleWindowCaptureError> + Send + 'static,
{
    use std::sync::mpsc;

    let slot = VisibleCaptureSlot::acquire_from(counter, limit).ok_or_else(|| {
        proof_error(
            VisibleWindowCaptureReason::NativeReadFailed,
            "too many visible desktop capture workers are still blocked",
        )
    })?;
    let trusted_buddy_pid = current_trusted_buddy_overlay_pid();
    let (tx, rx) = mpsc::sync_channel(1);
    std::thread::Builder::new()
        .name("dcc-cua-visible-capture".into())
        .spawn(move || {
            // A timeout cannot cancel DwmFlush/BitBlt/GetDIBits. Keep the slot
            // held until the operation and its scoped cleanup return (or unwind),
            // and drop it before sending so callers immediately observe the free slot.
            let slot = slot;
            let result = with_trusted_buddy_overlay_pid(trusted_buddy_pid, || {
                let _dpi_scope = ThreadDpiAwarenessGuard::per_monitor_v2()?;
                operation()
            });
            drop(slot);
            let _ = tx.send(result);
        })
        .map_err(|error| capture_error(format!("start visible desktop capture worker: {error}")))?;
    rx.recv_timeout(timeout).map_err(|error| match error {
        mpsc::RecvTimeoutError::Timeout => proof_error(
            VisibleWindowCaptureReason::NativeReadFailed,
            format!(
                "visible desktop capture timed out after {} ms",
                timeout.as_millis()
            ),
        ),
        mpsc::RecvTimeoutError::Disconnected => proof_error(
            VisibleWindowCaptureReason::NativeReadFailed,
            "visible desktop capture worker terminated before returning a frame",
        ),
    })?
}

pub(super) fn bitblt_desktop_region(
    process_id: u32,
    window_handle: u64,
    physical_rect: RECT,
    redacted_regions: Vec<[i32; 4]>,
) -> Result<VisibleWindowCapture, VisibleWindowCaptureError> {
    let physical_rect = physical_capture_rect(physical_rect)?;
    run_bounded_visible_capture(VISIBLE_CAPTURE_TIMEOUT, move || {
        bitblt_desktop_region_sync(
            process_id,
            window_handle,
            physical_rect,
            redacted_regions,
            None,
        )
    })
}

fn bitblt_desktop_region_sync(
    process_id: u32,
    window_handle: u64,
    physical_rect: RECT,
    redacted_regions: Vec<[i32; 4]>,
    samples: Option<&[[i32; 4]]>,
) -> Result<VisibleWindowCapture, VisibleWindowCaptureError> {
    let physical_rect = physical_capture_rect(physical_rect)?;
    let physical_width = physical_rect.right - physical_rect.left;
    let physical_height = physical_rect.bottom - physical_rect.top;
    let capture_bounds = [
        physical_rect.left,
        physical_rect.top,
        physical_width,
        physical_height,
    ];

    unsafe {
        DwmFlush()
            .map_err(|error| capture_error(format!("synchronize desktop compositor: {error}")))?;
        let target = HWND(window_handle as usize as *mut _);
        verify_desktop_target(
            target,
            process_id,
            DesktopTargetVerificationPhase::BeforeReadback,
            redacted_regions.len(),
        )?;
        let screen_dc = GetDC(HWND(std::ptr::null_mut()));
        if screen_dc.0.is_null() {
            return Err(capture_error("acquire desktop device context"));
        }
        let memory_dc = CreateCompatibleDC(screen_dc);
        if memory_dc.0.is_null() {
            ReleaseDC(HWND(std::ptr::null_mut()), screen_dc);
            return Err(capture_error("create compatible device context"));
        }
        let bitmap = CreateCompatibleBitmap(screen_dc, physical_width, physical_height);
        if bitmap.0.is_null() {
            let _ = DeleteDC(memory_dc);
            ReleaseDC(HWND(std::ptr::null_mut()), screen_dc);
            return Err(capture_error("create compatible bitmap"));
        }
        let previous = SelectObject(memory_dc, bitmap);
        if previous.0.is_null() || previous.0 as isize == -1 {
            let _ = DeleteObject(bitmap);
            let _ = DeleteDC(memory_dc);
            ReleaseDC(HWND(std::ptr::null_mut()), screen_dc);
            return Err(capture_error("select the exact capture bitmap"));
        }
        let op = match samples {
            Some(samples) => sample_clip::select(memory_dc, capture_bounds, samples),
            None => Ok(SRCCOPY),
        };
        let copied = op.and_then(|op| {
            BitBlt(
                memory_dc,
                0,
                0,
                physical_width,
                physical_height,
                screen_dc,
                physical_rect.left,
                physical_rect.top,
                op,
            )
        });
        let mut bitmap_info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: physical_width,
                biHeight: -physical_height,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                biSizeImage: (physical_width * physical_height * 4) as u32,
                ..Default::default()
            },
            bmiColors: [RGBQUAD::default(); 1],
        };
        let mut bgra = vec![0_u8; (physical_width * physical_height * 4) as usize];
        // https://learn.microsoft.com/en-us/windows/win32/api/wingdi/nf-wingdi-getdibits
        // The bitmap must not be selected into a DC when GetDIBits is called.
        let readback = finish_bitmap_readback(
            copied.map_err(|error| error.code().0),
            physical_height as u32,
            || SelectObject(memory_dc, previous).0 == bitmap.0,
            || {
                GetDIBits(
                    memory_dc,
                    bitmap,
                    0,
                    physical_height as u32,
                    Some(bgra.as_mut_ptr().cast()),
                    &mut bitmap_info,
                    DIB_RGB_COLORS,
                )
            },
            || {
                // Destroy the private DC first: a failed restore must not leave
                // the bitmap selected when its object is deleted.
                let _ = DeleteDC(memory_dc);
                let _ = DeleteObject(bitmap);
                ReleaseDC(HWND(std::ptr::null_mut()), screen_dc);
            },
        );
        readback?;
        verify_desktop_target(
            target,
            process_id,
            DesktopTargetVerificationPhase::AfterReadback,
            redacted_regions.len(),
        )?;
        validate_exact_window_owner(process_id, window_handle)
            .map_err(|error| capture_error(error.to_string()))?;
        if !redacted_regions.is_empty() {
            let visible =
                crate::occlusion::redact_bgra(&mut bgra, capture_bounds, &redacted_regions)
                    .map_err(capture_error)?;
            if !visible {
                return Err(proof_error(
                    VisibleWindowCaptureReason::RootOverlap,
                    "the target has no independently visible desktop pixels",
                ));
            }
        }
        Ok(VisibleWindowCapture {
            bgra,
            width: physical_width as u32,
            height: physical_height as u32,
            bounds: capture_bounds,
            redacted_regions,
        })
    }
}

#[cfg(test)]
mod tests;
