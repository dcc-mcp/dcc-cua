use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum PixelObservationRoute {
    #[cfg(any(windows, target_os = "linux", target_os = "macos", test))]
    ExplicitPixelsOnly,
    AccessibilityUnavailableDegraded,
    AccessibilityTimeoutDegraded,
}

impl PixelObservationRoute {
    pub(super) const fn observation_mode(self) -> &'static str {
        match self {
            #[cfg(any(windows, target_os = "linux", target_os = "macos", test))]
            Self::ExplicitPixelsOnly => "pixels_only",
            Self::AccessibilityUnavailableDegraded => "accessibility_unavailable_degraded",
            Self::AccessibilityTimeoutDegraded => "accessibility_timeout_degraded",
        }
    }

    #[cfg(any(windows, test))]
    pub(super) const fn degraded(self) -> bool {
        !matches!(self, Self::ExplicitPixelsOnly)
    }
}

pub(super) fn pixel_route_for_accessibility_failure(
    error: &ComputerUseError,
) -> Option<PixelObservationRoute> {
    if error
        .details
        .as_ref()
        .is_some_and(|details| details.timed_out == Some(true))
    {
        return Some(PixelObservationRoute::AccessibilityTimeoutDegraded);
    }
    (error.code == ComputerUseErrorCode::NoAccessibilityProvider)
        .then_some(PixelObservationRoute::AccessibilityUnavailableDegraded)
}

pub(super) fn pixel_route_for_uia_tool_failure(
    result: &cua_driver_sdk::ToolResult,
) -> Option<PixelObservationRoute> {
    if !is_uia_snapshot_failure(result) {
        return None;
    }
    match result.error_code.as_deref() {
        Some("uia_timeout") => Some(PixelObservationRoute::AccessibilityTimeoutDegraded),
        Some("no_accessibility_provider") => {
            Some(PixelObservationRoute::AccessibilityUnavailableDegraded)
        }
        _ => None,
    }
}

#[cfg(any(windows, test))]
pub(super) fn validate_exact_window_pixel_target_state(
    target: &WindowTarget,
    unobscured: bool,
) -> ComputerUseResult<()> {
    if target.is_minimized {
        return Err(ComputerUseError::new(
            ComputerUseErrorCode::TargetMinimized,
            "the exact pixel target is minimized",
        ));
    }
    if !target.is_on_screen {
        return Err(ComputerUseError::new(
            ComputerUseErrorCode::TargetUnavailable,
            "the exact pixel target is hidden or off-screen",
        ));
    }
    if !unobscured {
        return Err(ComputerUseError::new(
            ComputerUseErrorCode::CaptureFailed,
            "the exact pixel target is occluded; pixels were discarded",
        ));
    }
    Ok(())
}

#[cfg(any(windows, test))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct ExactWindowPixelGeometry {
    pub bounds: [i32; 4],
    pub dpi: u32,
}

#[cfg(any(windows, test))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ExactWindowPixelCaptureMode {
    WindowContent,
    VisibleDesktopCrop,
    RedactedDesktopCrop,
}

#[cfg(any(windows, test))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct ExactWindowPixelInstanceIdentity {
    pub(super) process_creation_time_100ns: u64,
    pub(super) window_thread_id: u32,
    pub(super) window_class_hash: u64,
    pub(super) owner_window_handle: u64,
}

#[cfg(any(windows, test))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct ExactWindowPixelPublicationFence {
    pub geometry: ExactWindowPixelGeometry,
    pub source_rect: [i32; 4],
    pub generation: u64,
    pub mode: ExactWindowPixelCaptureMode,
    pub instance: ExactWindowPixelInstanceIdentity,
    pub native_visible_bounds: [i32; 4],
    pub wgc_geometry: Option<dcc_cua_platform_windows::ResolvedWgcGeometry>,
    pub popup_union_bounds: Option<[i32; 4]>,
}

#[cfg(windows)]
impl From<dcc_cua_platform_windows::ExactWindowPixelInstanceEvidence>
    for ExactWindowPixelInstanceIdentity
{
    fn from(value: dcc_cua_platform_windows::ExactWindowPixelInstanceEvidence) -> Self {
        Self {
            process_creation_time_100ns: value.process_creation_time_100ns,
            window_thread_id: value.window_thread_id,
            window_class_hash: value.window_class_hash,
            owner_window_handle: value.owner_window_handle,
        }
    }
}

#[cfg(any(windows, test))]
fn validate_final_exact_window_pixel_instance(
    captured: ExactWindowPixelInstanceIdentity,
    final_instance: ExactWindowPixelInstanceIdentity,
) -> ComputerUseResult<()> {
    if captured != final_instance {
        return Err(ComputerUseError::new(
            ComputerUseErrorCode::StaleObservation,
            "the exact process or HWND instance changed during pixel capture",
        ));
    }
    Ok(())
}

#[cfg(any(windows, test))]
impl ExactWindowPixelCaptureMode {
    #[cfg(windows)]
    pub(super) const fn as_str(self) -> &'static str {
        match self {
            Self::WindowContent => "window_content",
            Self::VisibleDesktopCrop => "visible_desktop_crop",
            Self::RedactedDesktopCrop => "redacted_desktop_crop",
        }
    }

    const fn requires_unobscured_desktop(self) -> bool {
        matches!(self, Self::VisibleDesktopCrop)
    }
}

#[cfg(any(windows, test))]
pub(super) fn validate_redaction_fence(
    first: &[[i32; 4]],
    last: &[[i32; 4]],
) -> ComputerUseResult<()> {
    if first != last {
        return Err(ComputerUseError::new(
            ComputerUseErrorCode::StaleObservation,
            "the target's redacted regions changed before publication",
        ));
    }
    Ok(())
}

#[cfg(any(windows, test))]
pub(super) fn require_observed_pixel_point(
    provenance: &Value,
    point: (i32, i32),
) -> ComputerUseResult<()> {
    let Some(visibility) = provenance.get("visibility") else {
        return Ok(());
    };
    let regions: Vec<[i32; 4]> = serde_json::from_value(visibility["redacted_rectangles"].clone())
        .map_err(|_| {
            ComputerUseError::new(
                ComputerUseErrorCode::StaleObservation,
                "invalid pixel redaction evidence",
            )
        })?;
    for [x, y, width, height] in regions {
        let right = x.checked_add(width);
        let bottom = y.checked_add(height);
        if width <= 0 || height <= 0 || right.is_none() || bottom.is_none() {
            return Err(ComputerUseError::new(
                ComputerUseErrorCode::StaleObservation,
                "invalid pixel redaction geometry",
            ));
        }
        if point.0 >= x && point.0 < right.unwrap() && point.1 >= y && point.1 < bottom.unwrap() {
            return Err(ComputerUseError::new(
                ComputerUseErrorCode::InvalidAction,
                "the requested point was redacted in the latest observation; take a fresh observation",
            ));
        }
    }
    Ok(())
}

#[cfg(any(windows, test))]
pub(super) fn rect_contains(outer: [i32; 4], inner: [i32; 4]) -> bool {
    if outer[2] <= 0 || outer[3] <= 0 || inner[2] <= 0 || inner[3] <= 0 {
        return false;
    }
    let outer_left = i64::from(outer[0]);
    let outer_top = i64::from(outer[1]);
    let outer_right = outer_left + i64::from(outer[2]);
    let outer_bottom = outer_top + i64::from(outer[3]);
    let inner_left = i64::from(inner[0]);
    let inner_top = i64::from(inner[1]);
    let inner_right = inner_left + i64::from(inner[2]);
    let inner_bottom = inner_top + i64::from(inner[3]);
    inner_left >= outer_left
        && inner_top >= outer_top
        && inner_right <= outer_right
        && inner_bottom <= outer_bottom
}

#[cfg(any(windows, test))]
fn validate_exact_window_pixel_source(
    fence: ExactWindowPixelPublicationFence,
) -> ComputerUseResult<()> {
    let invalid = || {
        ComputerUseError::new(
            ComputerUseErrorCode::StaleObservation,
            "the actual exact-window capture geometry proof does not match its physical source rectangle",
        )
    };
    match fence.mode {
        ExactWindowPixelCaptureMode::WindowContent => {
            if let Some(proof) = fence.wgc_geometry {
                let native = dcc_cua_platform_windows::NativeWindowGeometry {
                    win32_bounds: fence.geometry.bounds,
                    dwm_bounds: Some(fence.native_visible_bounds),
                    dpi: fence.geometry.dpi,
                };
                let actual = dcc_cua_platform_windows::resolve_exact_wgc_geometry(
                    native,
                    native,
                    proof.frame,
                    proof.bgra_byte_len,
                )
                .map_err(|_| invalid())?;
                if actual != proof || proof.source_rect != fence.source_rect {
                    return Err(invalid());
                }
            } else if fence.source_rect != fence.geometry.bounds {
                // A platform-owned HWND renderer such as PrintWindow has no
                // WGC texture proof. Its physical source must still cover the
                // exact Win32 window rectangle byte-for-byte.
                return Err(invalid());
            }
        }
        ExactWindowPixelCaptureMode::VisibleDesktopCrop
        | ExactWindowPixelCaptureMode::RedactedDesktopCrop => {
            if fence.wgc_geometry.is_some() {
                return Err(invalid());
            }
            if let Some(union_bounds) = fence.popup_union_bounds {
                if !rect_contains(union_bounds, fence.native_visible_bounds)
                    || fence.source_rect != union_bounds
                {
                    return Err(invalid());
                }
            } else if fence.source_rect != fence.native_visible_bounds {
                return Err(invalid());
            }
        }
    }
    Ok(())
}

#[cfg(any(windows, test))]
pub(super) fn validate_exact_window_pixel_continuity(
    captured_target: &WindowTarget,
    final_inventory: &WindowTarget,
    captured: ExactWindowPixelPublicationFence,
    final_fence: ExactWindowPixelPublicationFence,
) -> ComputerUseResult<()> {
    validate_final_exact_window_pixel_instance(captured.instance, final_fence.instance)?;
    validate_exact_window_pixel_source(captured)?;
    validate_exact_window_pixel_source(final_fence)?;
    if captured_target.bounds != captured.geometry.bounds
        || final_inventory.bounds != final_fence.geometry.bounds
    {
        return Err(ComputerUseError::new(
            ComputerUseErrorCode::StaleObservation,
            "the final native bounds do not match the captured or inventoried exact window",
        ));
    }
    if final_fence.generation <= captured.generation {
        return Err(ComputerUseError::new(
            ComputerUseErrorCode::StaleObservation,
            "the final exact-window capture generation did not advance",
        ));
    }
    if captured.source_rect != final_fence.source_rect
        || captured.native_visible_bounds != final_fence.native_visible_bounds
        || captured.popup_union_bounds != final_fence.popup_union_bounds
    {
        return Err(ComputerUseError::new(
            ComputerUseErrorCode::StaleObservation,
            "the exact-window pixel source rectangle changed before final publication",
        ));
    }
    if captured_target.pid != final_inventory.pid
        || captured_target.window_id != final_inventory.window_id
        || captured_target.bounds != final_inventory.bounds
        || captured.geometry.dpi != final_fence.geometry.dpi
    {
        return Err(ComputerUseError::new(
            ComputerUseErrorCode::StaleObservation,
            "the exact PID/HWND, bounds, or DPI changed before final publication",
        ));
    }
    Ok(())
}

#[cfg(any(windows, test))]
pub(super) fn validate_final_exact_window_pixel_publication(
    captured_target: &WindowTarget,
    final_inventory: &WindowTarget,
    captured: ExactWindowPixelPublicationFence,
    final_fence: ExactWindowPixelPublicationFence,
    final_unobscured: bool,
) -> ComputerUseResult<()> {
    validate_exact_window_pixel_continuity(
        captured_target,
        final_inventory,
        captured,
        final_fence,
    )?;
    if final_fence.mode != captured.mode {
        return Err(ComputerUseError::new(
            ComputerUseErrorCode::StaleObservation,
            format!(
                "the exact-window capture mode changed before publication ({:?} to {:?})",
                captured.mode, final_fence.mode
            ),
        ));
    }
    validate_exact_window_pixel_target_state(
        final_inventory,
        !captured.mode.requires_unobscured_desktop() || final_unobscured,
    )
}

#[cfg(any(windows, test))]
pub(super) fn exact_window_pixel_provenance(
    route: PixelObservationRoute,
    target: &WindowTarget,
    capture_generation: u64,
    window_dpi: u32,
    backend: &str,
) -> Value {
    json!({
        "backend": backend,
        "pixels_captured": true,
        "scope": "window",
        "whole_desktop_capture": false,
        "observation_mode": route.observation_mode(),
        "degraded": route.degraded(),
        "accessibility_available": false,
        "process_id": target.pid,
        "window_handle": target.window_id,
        "native_window_bounds": target.bounds,
        "capture_generation": capture_generation,
        "window_dpi": window_dpi,
    })
}

#[cfg(windows)]
pub(super) fn validate_native_exact_window_pixel_evidence(
    before: &dcc_cua_platform_windows::ExactWindowPixelEvidence,
    after: &dcc_cua_platform_windows::ExactWindowPixelEvidence,
    capture_mode: ExactWindowPixelCaptureMode,
) -> ComputerUseResult<()> {
    if before.process_id != after.process_id
        || before.window_handle != after.window_handle
        || before.instance != after.instance
        || before.bounds != after.bounds
        || before.visible_bounds != after.visible_bounds
        || before.dpi != after.dpi
    {
        return Err(ComputerUseError::new(
            ComputerUseErrorCode::StaleObservation,
            "the native exact-window identity, bounds, or DPI changed during pixel capture",
        ));
    }
    if before.minimized || after.minimized {
        return Err(ComputerUseError::new(
            ComputerUseErrorCode::TargetMinimized,
            "the exact pixel target became minimized during capture",
        ));
    }
    if !before.visible || !after.visible {
        return Err(ComputerUseError::new(
            ComputerUseErrorCode::TargetUnavailable,
            "the exact pixel target became hidden during capture",
        ));
    }
    let unproven = |sample: &&dcc_cua_platform_windows::ExactWindowPixelEvidence| {
        !sample.unobscured
            && match capture_mode {
                ExactWindowPixelCaptureMode::WindowContent => false,
                ExactWindowPixelCaptureMode::VisibleDesktopCrop => true,
                ExactWindowPixelCaptureMode::RedactedDesktopCrop => {
                    sample.visibility_failure.is_none_or(|failure| {
                        failure.reason
                            != dcc_cua_platform_windows::VisibleWindowCaptureReason::RootOverlap
                    })
                }
            }
    };
    if let Some(failed) = [before, after].into_iter().find(unproven) {
        if let Some(diagnostic) = failed.visibility_failure {
            return Err(map_visible_capture_diagnostic(
                ComputerUseErrorCode::CaptureFailed,
                ComputerUseCaptureStage::PublicationValidation,
                failed.process_id,
                failed.window_handle,
                diagnostic,
                "the exact pixel target failed its visibility proof; pixels were discarded",
            ));
        }
        return Err(ComputerUseError::new(
            ComputerUseErrorCode::CaptureFailed,
            "the exact pixel target was occluded; pixels were discarded",
        ));
    }
    Ok(())
}
