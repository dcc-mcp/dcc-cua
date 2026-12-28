use super::*;

#[cfg(windows)]
use std::sync::atomic::AtomicU64;

pub(super) struct ExactWindowCapture {
    #[cfg(windows)]
    pub(super) diagnostics: Option<crate::capture_diagnostics::PixelBufferDiagnostics>,
    #[cfg(windows)]
    pub(super) wgc_geometry: Option<dcc_cua_platform_windows::ResolvedWgcGeometry>,
    pub(super) data: Vec<u8>,
    #[cfg(windows)]
    pub(super) frame_digest: Option<u64>,
    pub(super) backend: &'static str,
    #[cfg(windows)]
    pub(super) source: dcc_cua_showcase::NativeFrameSource,
    pub(super) fallback: &'static str,
    #[cfg(windows)]
    pub(super) mode: ExactWindowPixelCaptureMode,
    #[cfg(windows)]
    pub(super) generation: u64,
    #[cfg(windows)]
    pub(super) dpi: u32,
    #[cfg(windows)]
    pub(super) bounds: [i32; 4],
    #[cfg(windows)]
    pub(super) source_rect: [i32; 4],
    #[cfg(windows)]
    pub(super) native_evidence: dcc_cua_platform_windows::ExactWindowPixelEvidence,
    #[cfg(windows)]
    clear_before_capture: bool,
    #[cfg(windows)]
    pub(super) redacted_regions: Vec<[i32; 4]>,
    #[cfg(windows)]
    pub(super) popup_union_bounds: Option<[i32; 4]>,
}

#[cfg(windows)]
static EXACT_WINDOW_CAPTURE_GENERATION: AtomicU64 = AtomicU64::new(1);

#[cfg(windows)]
impl ExactWindowCapture {
    pub(super) fn publication_fence(&self) -> ExactWindowPixelPublicationFence {
        ExactWindowPixelPublicationFence {
            geometry: ExactWindowPixelGeometry {
                bounds: self.bounds,
                dpi: self.dpi,
            },
            source_rect: self.source_rect,
            generation: self.generation,
            mode: self.mode,
            instance: self.native_evidence.instance.into(),
            native_visible_bounds: self.native_evidence.visible_bounds,
            wgc_geometry: self.wgc_geometry,
            popup_union_bounds: self.popup_union_bounds,
        }
    }

    pub(super) fn is_clear_owned_frame(&self, target: &WindowTarget) -> bool {
        let evidence = &self.native_evidence;
        self.clear_before_capture
            && target.is_foreground
            && evidence.process_id == target.pid
            && evidence.window_handle == target.window_id
            && evidence.instance.owner_window_handle != 0
            && evidence.instance.owner_window_handle != target.window_id
            && evidence.unobscured
            && evidence.visibility_failure.is_none()
            && self.redacted_regions.is_empty()
            && matches!(
                self.mode,
                ExactWindowPixelCaptureMode::WindowContent
                    | ExactWindowPixelCaptureMode::VisibleDesktopCrop
            )
    }

    fn require_recapture_foreground(
        evidence: &dcc_cua_platform_windows::ExactWindowPixelEvidence,
    ) -> ComputerUseResult<()> {
        let state = dcc_cua_platform_windows::exact_window_native_state(
            evidence.process_id,
            evidence.window_handle,
        )
        .map_err(|error| {
            ComputerUseError::new(ComputerUseErrorCode::InvalidTarget, error.to_string())
        })?;
        validate_live_final_native_state(evidence, &state)?;
        if !state.foreground {
            return Err(ComputerUseError::new(
                ComputerUseErrorCode::StaleObservation,
                "the exact owned window lost foreground during mode recapture",
            ));
        }
        Ok(())
    }
}

#[cfg(windows)]
pub(super) fn attach_capture_visibility(
    provenance: &mut Value,
    mode: ExactWindowPixelCaptureMode,
    evidence: dcc_cua_platform_windows::ExactWindowPixelEvidence,
    redacted_regions: &[[i32; 4]],
) {
    provenance["capture_mode"] = json!(mode.as_str());
    provenance["visibility"] = json!({
        "desktop_unobscured": evidence.unobscured,
        "desktop_proof_failure": evidence.visibility_failure,
        "redacted_rectangles": redacted_regions,
        "coordinate_space": "physical_desktop",
        "redaction_fill": "opaque_black",
        "input_requires_fresh_native_fence": true,
    });
}

#[cfg(windows)]
pub(super) fn exact_capture_diagnostic(
    process_id: u32,
    window_id: u64,
    stage: ComputerUseCaptureStage,
    reason: ComputerUseCaptureReason,
) -> ComputerUseCaptureDiagnostic {
    ComputerUseCaptureDiagnostic {
        stage,
        reason,
        target_process_id: process_id,
        target_window_handle: window_id,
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

#[cfg(windows)]
pub(crate) fn map_visible_capture_error(
    code: ComputerUseErrorCode,
    stage: ComputerUseCaptureStage,
    process_id: u32,
    window_id: u64,
    error: dcc_cua_platform_windows::VisibleWindowCaptureError,
) -> ComputerUseError {
    let message = error.to_string();
    map_visible_capture_diagnostic(
        code,
        stage,
        process_id,
        window_id,
        *error.diagnostic,
        message,
    )
}

#[cfg(windows)]
pub(super) fn map_visible_capture_diagnostic(
    code: ComputerUseErrorCode,
    stage: ComputerUseCaptureStage,
    process_id: u32,
    window_id: u64,
    native: dcc_cua_platform_windows::VisibleWindowCaptureDiagnostic,
    message: impl Into<String>,
) -> ComputerUseError {
    use ComputerUseCaptureReason as Public;
    use dcc_cua_platform_windows::VisibleWindowCaptureReason as Native;
    let reason = match native.reason {
        Native::NativeReadFailed => Public::NativeReadFailed,
        Native::TargetUnavailable => Public::TargetUnavailable,
        Native::TargetNotVisible => Public::TargetNotVisible,
        Native::TargetMinimized => Public::TargetMinimized,
        Native::TargetBoundsInvalid => Public::TargetBoundsInvalid,
        Native::TargetOutsideDesktop => Public::TargetOutsideDesktop,
        Native::RootCloakingUnavailable => Public::RootCloakingUnavailable,
        Native::RootBoundsUnavailable => Public::RootBoundsUnavailable,
        Native::RootBoundsInvalid => Public::RootBoundsInvalid,
        Native::RootEnumerationIncomplete => Public::RootEnumerationIncomplete,
        Native::TargetNotReached => Public::TargetNotReached,
        Native::TargetBoundsChanged => Public::TargetBoundsChanged,
        Native::RootOverlap => Public::RootOverlap,
    };
    let mut capture = exact_capture_diagnostic(process_id, window_id, stage, reason);
    capture.target_bounds = native.target_bounds;
    capture.blocker_process_id = native.blocker_process_id;
    capture.blocker_window_handle = native.blocker_window_handle;
    capture.blocker_bounds = native.blocker_bounds;
    capture.cloaked = native.cloaked;
    capture.os_error = native.os_error;
    capture.root_bounds_failure = native
        .root_bounds_failure
        .map(super::map_root_bounds_failure);
    capture.desktop_target_failure = native
        .desktop_target_failure
        .map(super::map_desktop_target_failure);
    ComputerUseError::new(code, message).with_details(ComputerUseErrorDetails {
        capture: Some(capture),
        phase: Some(ComputerUseErrorPhase::EvidenceDispatch),
        ..Default::default()
    })
}

#[cfg(windows)]
pub(crate) fn map_root_bounds_failure(
    failure: dcc_cua_platform_windows::RootBoundsFailureDiagnostic,
) -> crate::ComputerUseRootBoundsFailureDiagnostic {
    use crate::{ComputerUseRootBoundsFailureDiagnostic, ComputerUseRootBoundsRole};
    use dcc_cua_platform_windows::RootBoundsRole;
    ComputerUseRootBoundsFailureDiagnostic {
        root_role: match failure.root_role {
            RootBoundsRole::TargetRoot => ComputerUseRootBoundsRole::TargetRoot,
            RootBoundsRole::AboveTargetRoot => ComputerUseRootBoundsRole::AboveTargetRoot,
        },
        proof_target_root_window_handle: failure.proof_target_root_window_handle,
        dwm_raw_rect_edges: failure.dwm_raw_rect_edges,
        dwm_classification: map_root_bounds_class(failure.dwm_classification),
        visible: failure.visible,
        cloaked: failure.cloaked,
        win32_read_after_dwm_rejection: failure.win32_read_after_dwm_rejection,
        win32_raw_rect_edges: failure.win32_raw_rect_edges,
        win32_classification: failure.win32_classification.map(map_root_bounds_class),
        win32_os_error: failure.win32_os_error,
        zero_area_status_mismatch: failure.zero_area_status_mismatch,
    }
}

#[cfg(windows)]
pub(super) fn map_root_bounds_class(
    native: dcc_cua_platform_windows::RootBoundsClass,
) -> crate::ComputerUseRootBoundsClass {
    use crate::ComputerUseRootBoundsClass as Public;
    use dcc_cua_platform_windows::RootBoundsClass as Native;
    match native {
        Native::Positive => Public::Positive,
        Native::ZeroArea => Public::ZeroArea,
        Native::Inverted => Public::Inverted,
        Native::Overflow => Public::Overflow,
    }
}

#[cfg(windows)]
pub(crate) fn map_desktop_target_failure(
    failure: dcc_cua_platform_windows::DesktopTargetFailureDiagnostic,
) -> crate::ComputerUseDesktopTargetFailureDiagnostic {
    use crate::{
        ComputerUseDesktopHitClass, ComputerUseDesktopRootOcclusionCheck,
        ComputerUseDesktopTargetFailureDiagnostic, ComputerUseDesktopTargetVerificationPhase,
        ComputerUseNativeDpiContext,
    };
    use dcc_cua_platform_windows::{
        DesktopHitClass, DesktopRootOcclusionCheck, DesktopTargetVerificationPhase,
        NativeDpiContext,
    };
    ComputerUseDesktopTargetFailureDiagnostic {
        phase: match failure.phase {
            DesktopTargetVerificationPhase::BeforeReadback => {
                ComputerUseDesktopTargetVerificationPhase::BeforeReadback
            }
            DesktopTargetVerificationPhase::AfterReadback => {
                ComputerUseDesktopTargetVerificationPhase::AfterReadback
            }
        },
        target_visible: failure.target_visible,
        target_minimized: failure.target_minimized,
        target_cloaked: failure.target_cloaked,
        target_is_foreground: failure.target_is_foreground,
        foreground_same_process: failure.foreground_same_process,
        root_occlusion_check: match failure.root_occlusion_check {
            DesktopRootOcclusionCheck::Unobscured => {
                ComputerUseDesktopRootOcclusionCheck::Unobscured
            }
            DesktopRootOcclusionCheck::RedactedRegionsPresent => {
                ComputerUseDesktopRootOcclusionCheck::RedactedRegionsPresent
            }
        },
        redacted_region_count: failure.redacted_region_count,
        thread_dpi_context: match failure.thread_dpi_context {
            NativeDpiContext::Unavailable => ComputerUseNativeDpiContext::Unavailable,
            NativeDpiContext::Unaware => ComputerUseNativeDpiContext::Unaware,
            NativeDpiContext::UnawareGdiScaled => ComputerUseNativeDpiContext::UnawareGdiScaled,
            NativeDpiContext::SystemAware => ComputerUseNativeDpiContext::SystemAware,
            NativeDpiContext::PerMonitorAware => ComputerUseNativeDpiContext::PerMonitorAware,
            NativeDpiContext::PerMonitorAwareV2 => ComputerUseNativeDpiContext::PerMonitorAwareV2,
            NativeDpiContext::Other => ComputerUseNativeDpiContext::Other,
        },
        target_dpi: failure.target_dpi,
        virtual_desktop: failure.virtual_desktop,
        target_bounds: failure.target_bounds,
        target_inside_virtual_desktop: failure.target_inside_virtual_desktop,
        probe_points_tested: failure.probe_points_tested,
        target_or_child_hits: failure.target_or_child_hits,
        null_hits: failure.null_hits,
        same_process_other_window_hits: failure.same_process_other_window_hits,
        foreign_process_window_hits: failure.foreign_process_window_hits,
        owner_unavailable_hits: failure.owner_unavailable_hits,
        sample_point: failure.sample_point,
        sample_hit_class: match failure.sample_hit_class {
            DesktopHitClass::Null => ComputerUseDesktopHitClass::Null,
            DesktopHitClass::TargetOrChild => ComputerUseDesktopHitClass::TargetOrChild,
            DesktopHitClass::SameProcessOtherWindow => {
                ComputerUseDesktopHitClass::SameProcessOtherWindow
            }
            DesktopHitClass::ForeignProcessWindow => {
                ComputerUseDesktopHitClass::ForeignProcessWindow
            }
            DesktopHitClass::OwnerUnavailable => ComputerUseDesktopHitClass::OwnerUnavailable,
        },
        authorizes_capture_or_input: false,
        readback_hit_test_required: failure.readback_hit_test_required,
    }
}

#[cfg(windows)]
pub(crate) fn map_capture_identity_error(
    process_id: u32,
    window_id: u64,
    error: dcc_cua_platform_windows::ExactWindowCaptureIdentityError,
) -> ComputerUseError {
    ComputerUseError::new(ComputerUseErrorCode::InvalidTarget, error.to_string()).with_details(
        ComputerUseErrorDetails {
            capture: Some(exact_capture_diagnostic(
                process_id,
                window_id,
                ComputerUseCaptureStage::CaptureIdentity,
                ComputerUseCaptureReason::CaptureIdentityUnavailable,
            )),
            phase: Some(ComputerUseErrorPhase::EvidenceDispatch),
            ..Default::default()
        },
    )
}

#[cfg(windows)]
pub(crate) struct VerifiedVisibleBgraFrame {
    pub capture: dcc_cua_platform_windows::VisibleWindowCapture,
    pub evidence: dcc_cua_platform_windows::ExactWindowPixelEvidence,
    pub generation: u64,
}

#[cfg(windows)]
pub(crate) fn next_exact_capture_generation() -> u64 {
    EXACT_WINDOW_CAPTURE_GENERATION.fetch_add(1, Ordering::Relaxed)
}

#[cfg(windows)]
pub(crate) fn live_native_evidence(
    process_id: u32,
    window_id: u64,
) -> ComputerUseResult<dcc_cua_platform_windows::ExactWindowPixelEvidence> {
    let evidence = crate::with_current_task_trusted_buddy_overlay_pid(|| {
        dcc_cua_platform_windows::exact_window_pixel_evidence(process_id, window_id)
    })
    .map_err(|error| {
        map_visible_capture_error(
            ComputerUseErrorCode::CaptureFailed,
            ComputerUseCaptureStage::NativeEvidence,
            process_id,
            window_id,
            error,
        )
    })?;
    // Native proof performs a potentially slow occlusion traversal after its
    // geometry reads. Re-read actual metadata before admitting those pixels.
    let final_state = dcc_cua_platform_windows::exact_window_native_state(process_id, window_id)
        .map_err(|error| {
            ComputerUseError::new(ComputerUseErrorCode::InvalidTarget, error.to_string())
        })?;
    validate_live_final_native_state(&evidence, &final_state)?;
    Ok(evidence)
}

#[cfg(windows)]
pub(super) fn validate_live_final_native_state(
    evidence: &dcc_cua_platform_windows::ExactWindowPixelEvidence,
    state: &dcc_cua_platform_windows::ExactWindowNativeState,
) -> ComputerUseResult<()> {
    if evidence.process_id != state.process_id
        || evidence.window_handle != state.window_handle
        || evidence.instance != state.instance
    {
        return Err(ComputerUseError::new(
            ComputerUseErrorCode::InvalidTarget,
            "the exact live target instance changed after native proof",
        ));
    }
    if state.minimized {
        return Err(ComputerUseError::new(
            ComputerUseErrorCode::TargetMinimized,
            "the live target was minimized after native proof",
        ));
    }
    if !state.visible {
        return Err(ComputerUseError::new(
            ComputerUseErrorCode::TargetUnavailable,
            "the live target was hidden after native proof",
        ));
    }
    if state.bounds != Some(evidence.bounds)
        || state.visible_bounds != Some(evidence.visible_bounds)
        || state.dpi == 0
        || state.dpi != evidence.dpi
    {
        return Err(ComputerUseError::new(
            ComputerUseErrorCode::StaleObservation,
            "the exact live Win32/DWM geometry or DPI changed after native proof",
        ));
    }
    Ok(())
}

#[cfg(windows)]
pub(crate) fn validate_live_native_evidence(
    before: &dcc_cua_platform_windows::ExactWindowPixelEvidence,
    after: &dcc_cua_platform_windows::ExactWindowPixelEvidence,
    visible: bool,
) -> ComputerUseResult<()> {
    validate_native_exact_window_pixel_evidence(
        before,
        after,
        if visible {
            ExactWindowPixelCaptureMode::VisibleDesktopCrop
        } else {
            ExactWindowPixelCaptureMode::WindowContent
        },
    )
}

#[cfg(windows)]
pub(crate) fn validate_exact_bgra_dimensions(
    length: usize,
    width: u32,
    height: u32,
    source_rect: [i32; 4],
) -> ComputerUseResult<()> {
    let expected = u64::from(width)
        .checked_mul(u64::from(height))
        .and_then(|pixels| pixels.checked_mul(4))
        .and_then(|bytes| usize::try_from(bytes).ok());
    if width == 0
        || height == 0
        || expected != Some(length)
        || i32::try_from(width).ok() != Some(source_rect[2])
        || i32::try_from(height).ok() != Some(source_rect[3])
    {
        return Err(ComputerUseError::new(
            ComputerUseErrorCode::CaptureFailed,
            "the verified native BGRA buffer does not match its physical source rectangle",
        ));
    }
    Ok(())
}

#[cfg(windows)]
pub(super) struct LivePublicationEvidence {
    source: dcc_cua_showcase::NativeFrameSource,
    evidence: dcc_cua_platform_windows::ExactWindowPixelEvidence,
    geometry: Option<dcc_cua_platform_windows::ResolvedWgcGeometry>,
    evidence_time: Duration,
    identity_time: Duration,
}

#[cfg(windows)]
impl LivePublicationEvidence {
    /// Preserve the physical geometry contract used by the native input fence.
    /// A verified visible live source always requires a fully visible crop.
    pub(super) fn attach_to(&self, provenance: &mut Value) {
        let mode = match self.source {
            dcc_cua_showcase::NativeFrameSource::VerifiedVisible => {
                ExactWindowPixelCaptureMode::VisibleDesktopCrop
            }
            _ => ExactWindowPixelCaptureMode::WindowContent,
        };
        attach_capture_visibility(provenance, mode, self.evidence, &[]);
        provenance["native_source"] = json!(self.source);
        provenance["native_visible_bounds"] = json!(self.evidence.visible_bounds);
        provenance["live_native_timing_us"] = json!({
            "source_evidence": self.evidence_time.as_micros(),
            "source_identity": self.identity_time.as_micros(),
        });
        if let Some(geometry) = self.geometry {
            provenance["wgc_geometry"] = json!(geometry);
        }
    }
}

#[cfg(windows)]
pub(super) fn validate_live_frame_provenance(
    proof: &dcc_cua_showcase::NativeFrameProvenance,
    target: &WindowTarget,
    final_evidence: &dcc_cua_platform_windows::ExactWindowPixelEvidence,
) -> ComputerUseResult<LivePublicationEvidence> {
    let captured = dcc_cua_platform_windows::ExactWindowPixelEvidence {
        process_id: proof.process_id,
        window_handle: proof.window_handle,
        bounds: proof.native_window_bounds,
        visible_bounds: proof.native_visible_bounds,
        dpi: proof.window_dpi,
        visible: true,
        minimized: false,
        unobscured: true,
        visibility_failure: None,
        instance: dcc_cua_platform_windows::ExactWindowPixelInstanceEvidence {
            process_creation_time_100ns: proof.native_instance.process_creation_time_100ns,
            window_thread_id: proof.native_instance.window_thread_id,
            window_class_hash: proof.native_instance.window_class_hash,
            owner_window_handle: proof.native_instance.owner_window_handle,
        },
    };
    if proof.process_id != target.pid
        || proof.window_handle != target.window_id
        || proof.native_window_bounds != target.bounds
        || proof.capture_generation == 0
        || proof.window_dpi == 0
    {
        return Err(ComputerUseError::new(
            ComputerUseErrorCode::StaleObservation,
            "the live frame proof does not match the final exact target",
        ));
    }
    let geometry = validate_live_source_geometry(proof)?;
    validate_live_native_evidence(
        &captured,
        final_evidence,
        proof.source == dcc_cua_showcase::NativeFrameSource::VerifiedVisible,
    )?;
    Ok(LivePublicationEvidence {
        source: proof.source,
        evidence: *final_evidence,
        geometry,
        evidence_time: Duration::ZERO,
        identity_time: Duration::ZERO,
    })
}

#[cfg(windows)]
pub(crate) fn native_wgc_frame_geometry(
    geometry: dcc_cua_platform_windows::ResolvedWgcGeometry,
) -> dcc_cua_showcase::NativeWgcFrameGeometry {
    let frame = geometry.frame;
    dcc_cua_showcase::NativeWgcFrameGeometry {
        item_size_before: frame.item_size_before,
        item_size_after: frame.item_size_after,
        pool_size: frame.pool_size,
        content_size: frame.content_size,
        texture_size: frame.texture_size,
        row_pitch_bytes: frame.row_pitch_bytes,
        bgra_byte_len: geometry.bgra_byte_len,
    }
}

#[cfg(windows)]
pub(super) fn validate_live_source_geometry(
    proof: &dcc_cua_showcase::NativeFrameProvenance,
) -> ComputerUseResult<Option<dcc_cua_platform_windows::ResolvedWgcGeometry>> {
    use dcc_cua_showcase::NativeFrameSource;
    let invalid = || {
        ComputerUseError::new(
            ComputerUseErrorCode::StaleObservation,
            "the live native frame lacks its actual physical source geometry proof",
        )
    };
    match proof.source {
        NativeFrameSource::VerifiedVisible => {
            if proof.wgc_geometry.is_some() || proof.source_rect != proof.native_visible_bounds {
                return Err(invalid());
            }
        }
        NativeFrameSource::PrintWindow => {
            if proof.wgc_geometry.is_some() || proof.source_rect != proof.native_window_bounds {
                return Err(invalid());
            }
        }
        NativeFrameSource::Wgc => {
            let measured = proof.wgc_geometry.ok_or_else(invalid)?;
            let native = dcc_cua_platform_windows::NativeWindowGeometry {
                win32_bounds: proof.native_window_bounds,
                dwm_bounds: Some(proof.native_visible_bounds),
                dpi: proof.window_dpi,
            };
            let resolved = dcc_cua_platform_windows::resolve_exact_wgc_geometry(
                native,
                native,
                dcc_cua_platform_windows::WgcFrameGeometry {
                    item_size_before: measured.item_size_before,
                    item_size_after: measured.item_size_after,
                    pool_size: measured.pool_size,
                    content_size: measured.content_size,
                    texture_size: measured.texture_size,
                    row_pitch_bytes: measured.row_pitch_bytes,
                },
                measured.bgra_byte_len,
            )
            .map_err(|_| invalid())?;
            if proof.source_rect != resolved.source_rect {
                return Err(invalid());
            }
            return Ok(Some(resolved));
        }
    }
    Ok(None)
}

#[cfg(windows)]
pub(super) fn validate_native_live_publication(
    proof: &dcc_cua_showcase::NativeFrameProvenance,
    target: &WindowTarget,
) -> ComputerUseResult<LivePublicationEvidence> {
    let started = Instant::now();
    let final_evidence = live_native_evidence(target.pid, target.window_id)?;
    let mut publication = validate_live_frame_provenance(proof, target, &final_evidence)?;
    publication.evidence_time = started.elapsed();
    let identity_started = Instant::now();
    if proof.source == dcc_cua_showcase::NativeFrameSource::Wgc {
        // The route classifier is conservative when another root from the
        // same executable is visible. A PersistentWgcCapture created from
        // this exact HWND remains attributable through its owner, instance,
        // geometry, and publication fences, so that classifier result does
        // not invalidate the already-bound source.
        dcc_cua_platform_windows::exact_window_capture_route(target.pid, target.window_id)
            .map_err(|error| map_capture_identity_error(target.pid, target.window_id, error))?;
    }
    publication.identity_time = identity_started.elapsed();
    Ok(publication)
}

/// Runs synchronously inside the existing snapshot/live capture worker. No PNG round trip.
#[cfg(windows)]
pub(crate) fn capture_verified_visible_bgra(
    process_id: u32,
    window_id: u64,
    before: dcc_cua_platform_windows::ExactWindowPixelEvidence,
    allow_partial: bool,
) -> ComputerUseResult<VerifiedVisibleBgraFrame> {
    interactive_desktop::require_exact_window_observation_available()?;
    if before.process_id != process_id || before.window_handle != window_id {
        return Err(ComputerUseError::new(
            ComputerUseErrorCode::InvalidTarget,
            "the native capture fence belongs to a different exact target",
        ));
    }
    let mode = if allow_partial {
        ExactWindowPixelCaptureMode::RedactedDesktopCrop
    } else {
        ExactWindowPixelCaptureMode::VisibleDesktopCrop
    };
    validate_native_exact_window_pixel_evidence(&before, &before, mode)?;
    dcc_cua_platform_windows::exact_window_capture_route(process_id, window_id)
        .map_err(|error| map_capture_identity_error(process_id, window_id, error))?;
    let capture = crate::with_current_task_trusted_buddy_overlay_pid(|| {
        if allow_partial {
            dcc_cua_platform_windows::capture_redacted_visible_window(process_id, window_id)
        } else {
            dcc_cua_platform_windows::capture_visible_window(process_id, window_id)
        }
    })
    .map_err(|error| {
        map_visible_capture_error(
            ComputerUseErrorCode::CaptureFailed,
            ComputerUseCaptureStage::VisibleDesktopProof,
            process_id,
            window_id,
            error,
        )
    })?;
    let after = live_native_evidence(process_id, window_id)?;
    validate_native_exact_window_pixel_evidence(&before, &after, mode)?;
    dcc_cua_platform_windows::exact_window_capture_route(process_id, window_id)
        .map_err(|error| map_capture_identity_error(process_id, window_id, error))?;
    if capture.bounds != after.visible_bounds {
        return Err(ComputerUseError::new(
            ComputerUseErrorCode::StaleObservation,
            "the verified visible crop moved during native capture",
        ));
    }
    validate_exact_bgra_dimensions(
        capture.bgra.len(),
        capture.width,
        capture.height,
        capture.bounds,
    )?;
    interactive_desktop::require_exact_window_observation_available()?;
    Ok(VerifiedVisibleBgraFrame {
        capture,
        evidence: after,
        generation: next_exact_capture_generation(),
    })
}

#[cfg(windows)]
pub(super) async fn capture_exact_window(
    process_id: u32,
    window_id: u64,
    purpose: FramePurpose,
) -> ComputerUseResult<ExactWindowCapture> {
    capture_exact_window_with_diagnostics(
        process_id,
        window_id,
        false,
        purpose,
        None,
        Default::default(),
    )
    .await
}

#[cfg(windows)]
pub(super) async fn capture_exact_window_with_diagnostics(
    process_id: u32,
    window_id: u64,
    diagnostics_enabled: bool,
    purpose: crate::capture_diagnostics::FramePurpose,
    strict_visible_after: Option<(dcc_cua_platform_windows::ExactWindowPixelEvidence, u64)>,
    snapshot_device: dcc_cua_platform_windows::SnapshotDevice,
) -> ComputerUseResult<ExactWindowCapture> {
    crate::spawn_blocking_with_trusted_buddy_pid(move || {
struct ExactWgcCaptureRequest {
    device: dcc_cua_platform_windows::SnapshotDevice,
    process_id: u32,
    window_id: u64,
    before: dcc_cua_platform_windows::ExactWindowPixelEvidence,
    generation: u64,
    capture_started: std::time::Instant,
    diagnostics_enabled: bool,
    purpose: crate::capture_diagnostics::FramePurpose,
    allow_same_executable_route: bool,
    overlay_mask: Option<dcc_cua_platform_windows::WgcOverlayMask>,
    fallback: &'static str,
}

fn capture_exact_wgc_content(
    request: ExactWgcCaptureRequest,
) -> ComputerUseResult<ExactWindowCapture> {
    let ExactWgcCaptureRequest {
        device,
        process_id,
        window_id,
        before,
        generation,
        capture_started,
        diagnostics_enabled,
        purpose,
        allow_same_executable_route,
        overlay_mask,
        fallback,
    } = request;
    let mut frame = device
        .capture(process_id, window_id, Duration::from_secs(5))
        .map_err(|error| {
            if let Some(reason) = error.geometry_failure() {
                ComputerUseError::new(ComputerUseErrorCode::StaleObservation, reason.to_string())
            } else {
                ComputerUseError::new(ComputerUseErrorCode::CaptureFailed, error.to_string())
            }
        })?;
    let route = dcc_cua_platform_windows::exact_window_capture_route(process_id, window_id)
        .map_err(|error| map_capture_identity_error(process_id, window_id, error))?;
    if route != dcc_cua_platform_windows::ExactWindowCaptureRoute::Wgc
        && !allow_same_executable_route
    {
        return Err(ComputerUseError::new(
            ComputerUseErrorCode::InvalidTarget,
            "another window from the target executable appeared during WGC capture; pixels were discarded",
        ));
    }
    let after = dcc_cua_platform_windows::exact_window_pixel_evidence(process_id, window_id)
        .map_err(|error| {
            map_visible_capture_error(
                ComputerUseErrorCode::InvalidTarget,
                ComputerUseCaptureStage::NativeEvidence,
                process_id,
                window_id,
                error,
            )
        })?;
    validate_native_exact_window_pixel_evidence(
        &before,
        &after,
        ExactWindowPixelCaptureMode::WindowContent,
    )?;
    let final_state = dcc_cua_platform_windows::exact_window_native_state(process_id, window_id)
        .map_err(|error| ComputerUseError::new(ComputerUseErrorCode::InvalidTarget, error.to_string()))?;
    validate_live_final_native_state(&after, &final_state)?;
    let geometry = dcc_cua_platform_windows::resolve_exact_wgc_geometry(
        dcc_cua_platform_windows::NativeWindowGeometry {
            win32_bounds: before.bounds,
            dwm_bounds: Some(before.visible_bounds),
            dpi: before.dpi,
        },
        dcc_cua_platform_windows::NativeWindowGeometry {
            win32_bounds: after.bounds,
            dwm_bounds: Some(after.visible_bounds),
            dpi: after.dpi,
        },
        frame.geometry,
        frame.bgra.len(),
    )
    .map_err(|error| {
        ComputerUseError::new(ComputerUseErrorCode::StaleObservation, error.to_string())
    })?;
    if frame.geometry.content_size != [frame.width, frame.height] {
        return Err(ComputerUseError::new(
            ComputerUseErrorCode::StaleObservation,
            "the WGC raw frame dimensions differ from its actual content proof",
        ));
    }
    let redacted_regions = if let Some(mask) = overlay_mask {
        interactive_desktop::require_exact_window_observation_available()?;
        mask.finish(&after, geometry.source_rect, &mut frame.bgra)
            .map_err(|reason| ComputerUseError::new(ComputerUseErrorCode::StaleObservation, reason))?
    } else {
        Vec::new()
    };
    let encoded = crate::capture_diagnostics::prepare_exact_frame(
        &frame.bgra,
        frame.width,
        frame.height,
        diagnostics_enabled,
        capture_started.elapsed(),
        purpose,
    )?;
    Ok(ExactWindowCapture {
        data: encoded.data,
        frame_digest: encoded.frame_digest,
        diagnostics: encoded.diagnostics,
        wgc_geometry: Some(geometry),
        backend: "dcc-cua-wgc-exact-window",
        source: dcc_cua_showcase::NativeFrameSource::Wgc,
        fallback,
        mode: ExactWindowPixelCaptureMode::WindowContent,
        generation,
        dpi: after.dpi,
        bounds: after.bounds,
        source_rect: geometry.source_rect,
        native_evidence: after,
        clear_before_capture: before.unobscured,
        redacted_regions,
        popup_union_bounds: None,
    })
}

fn capture_exact_print_window_content(
    process_id: u32,
    window_id: u64,
    before: dcc_cua_platform_windows::ExactWindowPixelEvidence,
    generation: u64,
    capture_started: std::time::Instant,
    diagnostics_enabled: bool,
    purpose: crate::capture_diagnostics::FramePurpose,
) -> ComputerUseResult<ExactWindowCapture> {
    let capture = dcc_cua_platform_windows::capture_print_window(process_id, window_id)
        .map_err(|error| {
            ComputerUseError::new(ComputerUseErrorCode::CaptureFailed, error.to_string())
        })?;
    let after = dcc_cua_platform_windows::exact_window_pixel_evidence(process_id, window_id)
        .map_err(|error| {
            map_visible_capture_error(
                ComputerUseErrorCode::InvalidTarget,
                ComputerUseCaptureStage::NativeEvidence,
                process_id,
                window_id,
                error,
            )
        })?;
    validate_native_exact_window_pixel_evidence(
        &before,
        &after,
        ExactWindowPixelCaptureMode::WindowContent,
    )?;
    let final_state = dcc_cua_platform_windows::exact_window_native_state(process_id, window_id)
        .map_err(|error| ComputerUseError::new(ComputerUseErrorCode::InvalidTarget, error.to_string()))?;
    validate_live_final_native_state(&after, &final_state)?;
    if capture.bounds != after.bounds {
        return Err(ComputerUseError::new(
            ComputerUseErrorCode::StaleObservation,
            "PrintWindow returned pixels for different physical HWND bounds",
        ));
    }
    validate_exact_bgra_dimensions(
        capture.bgra.len(),
        capture.width,
        capture.height,
        capture.bounds,
    )?;
    let encoded = crate::capture_diagnostics::prepare_exact_frame(
        &capture.bgra,
        capture.width,
        capture.height,
        diagnostics_enabled,
        capture_started.elapsed(),
        purpose,
    )?;
    Ok(ExactWindowCapture {
        data: encoded.data,
        frame_digest: encoded.frame_digest,
        diagnostics: encoded.diagnostics,
        wgc_geometry: None,
        backend: "dcc-cua-print-window-exact-window",
        source: dcc_cua_showcase::NativeFrameSource::PrintWindow,
        fallback: "exact_window_print_window_content",
        mode: ExactWindowPixelCaptureMode::WindowContent,
        generation,
        dpi: after.dpi,
        bounds: after.bounds,
        source_rect: capture.bounds,
        native_evidence: after,
        clear_before_capture: before.unobscured,
        redacted_regions: Vec::new(),
        popup_union_bounds: None,
    })
}

        let capture_started = std::time::Instant::now();
        let generation = EXACT_WINDOW_CAPTURE_GENERATION.fetch_add(1, Ordering::Relaxed);
        let before = dcc_cua_platform_windows::exact_window_pixel_evidence(process_id, window_id)
            .map_err(|error| {
            map_visible_capture_error(
                ComputerUseErrorCode::InvalidTarget,
                ComputerUseCaptureStage::NativeEvidence,
                process_id,
                window_id,
                error,
            )
        })?;
        validate_native_exact_window_pixel_evidence(
            &before,
            &before,
            ExactWindowPixelCaptureMode::WindowContent,
        )?;
        let route = dcc_cua_platform_windows::exact_window_capture_route(process_id, window_id)
            .map_err(|error| map_capture_identity_error(process_id, window_id, error))?;
        if let Some((previous, _)) = strict_visible_after {
            // Reject a replaced HWND, a resize or a blocker before reading any
            // more pixels. The owner is identity evidence, never a new target.
            validate_native_exact_window_pixel_evidence(
                &previous,
                &before,
                ExactWindowPixelCaptureMode::VisibleDesktopCrop,
            )?;
            ExactWindowCapture::require_recapture_foreground(&before)?;
        }
        let strict = strict_visible_after.is_some();
        let mut masked_wgc_failed = false;
        if !strict {
            let related =
                dcc_cua_platform_windows::enumerate_related_popups(process_id, window_id).map_err(
                    |error| {
                        map_visible_capture_error(
                            ComputerUseErrorCode::CaptureFailed,
                            ComputerUseCaptureStage::VisibleDesktopProof,
                            process_id,
                            window_id,
                            error,
                        )
                    },
                )?;
            if !related.related_popups.is_empty() {
                match crate::with_current_task_trusted_buddy_overlay_pid(|| {
                    dcc_cua_platform_windows::capture_visible_window_with_related_popups(
                        process_id,
                        window_id,
                    )
                }) {
                    Ok((visible, region)) => {
                        let after = live_native_evidence(process_id, window_id)?;
                        let mode = if visible.redacted_regions.is_empty()
                            && before.unobscured
                            && after.unobscured
                        {
                            ExactWindowPixelCaptureMode::VisibleDesktopCrop
                        } else {
                            ExactWindowPixelCaptureMode::RedactedDesktopCrop
                        };
                        validate_native_exact_window_pixel_evidence(&before, &after, mode)?;
                        let capture_to_raw_elapsed = capture_started.elapsed();
                        let encoded = crate::capture_diagnostics::prepare_exact_visible_frame(
                            &visible.bgra,
                            visible.width,
                            visible.height,
                            mode != ExactWindowPixelCaptureMode::VisibleDesktopCrop,
                            diagnostics_enabled,
                            capture_to_raw_elapsed,
                            purpose,
                        )?;
                        return Ok(ExactWindowCapture {
                            data: encoded.data,
                            frame_digest: encoded.frame_digest,
                            diagnostics: encoded.diagnostics,
                            wgc_geometry: None,
                            backend: "dcc-cua-visible-exact-window",
                            source: dcc_cua_showcase::NativeFrameSource::VerifiedVisible,
                            fallback: "related_popups_union_visible_capture",
                            mode,
                            generation: next_exact_capture_generation(),
                            dpi: after.dpi,
                            bounds: after.bounds,
                            source_rect: region.union_bounds,
                            native_evidence: after,
                            clear_before_capture: before.unobscured,
                            redacted_regions: visible.redacted_regions,
                            popup_union_bounds: Some(region.union_bounds),
                        });
                    }
                    Err(error)
                        if matches!(
                            error.diagnostic.reason,
                            dcc_cua_platform_windows::VisibleWindowCaptureReason::RootOverlap
                                | dcc_cua_platform_windows::VisibleWindowCaptureReason::TargetOutsideDesktop
                        ) =>
                    {
                        // Fall through to standard WGC / PrintWindow / single-window fallback
                        // when transient popup occlusion or off-desktop popup geometry blocks union capture.
                    }
                    Err(error) => {
                        return Err(map_visible_capture_error(
                            ComputerUseErrorCode::CaptureFailed,
                            ComputerUseCaptureStage::VisibleDesktopProof,
                            process_id,
                            window_id,
                            error,
                        ));
                    }
                }
            } else if route == dcc_cua_platform_windows::ExactWindowCaptureRoute::VerifiedVisible
                && let Some(mask) = dcc_cua_platform_windows::WgcOverlayMask::sample(&before)
            {
                // Partial desktop crops otherwise succeed even with almost every
                // pixel masked. Never remove a mask from a desktop readback.
                interactive_desktop::require_exact_window_observation_available()?;
                match capture_exact_wgc_content(ExactWgcCaptureRequest {
                    device: snapshot_device.clone(),
                    process_id,
                    window_id,
                    before,
                    generation,
                    capture_started,
                    diagnostics_enabled,
                    purpose,
                    allow_same_executable_route: true,
                    overlay_mask: Some(mask),
                    fallback: "exact_window_wgc_passive_overlay",
                }) {
                    Ok(capture) => return Ok(capture),
                    // If WGC is unavailable, keep the original desktop masks.
                    Err(error) if matches!(error.code, ComputerUseErrorCode::CaptureFailed
                        | ComputerUseErrorCode::BlankCapture) => masked_wgc_failed = true,
                    Err(error) => return Err(error),
                }
            }
        }
        if strict || route == dcc_cua_platform_windows::ExactWindowCaptureRoute::VerifiedVisible {
            let visible = match capture_verified_visible_bgra(process_id, window_id, before, !strict) {
                Ok(visible) => visible,
                Err(error) if strict => return Err(error),
                Err(mut visible_error) => {
                    let can_try_wgc = !masked_wgc_failed
                        && visible_error.code == ComputerUseErrorCode::CaptureFailed
                        && visible_error
                            .details
                            .as_ref()
                            .and_then(|details| details.capture.as_ref())
                            .is_some_and(|capture| {
                                matches!(
                                    capture.reason,
                                    ComputerUseCaptureReason::RootOverlap
                                        | ComputerUseCaptureReason::TargetOutsideDesktop
                                )
                            });
                    if can_try_wgc {
                        match capture_exact_wgc_content(ExactWgcCaptureRequest {
                                device: snapshot_device.clone(),
                                process_id,
                                window_id,
                                before,
                                generation,
                                capture_started,
                                diagnostics_enabled,
                                purpose,
                                // PersistentWgcCapture was created from this exact HWND before
                                // the frame and is fenced again by native instance/geometry
                                // evidence, so this narrowly-scoped fallback is safe even when
                                // the conservative route classifier sees another same-image root.
                                allow_same_executable_route: true,
                                overlay_mask: None,
                                fallback: "exact_window_wgc_after_visible_overlap",
                        }) {
                            Ok(capture) => return Ok(capture),
                            Err(error) if error.code == ComputerUseErrorCode::InvalidTarget => {
                                return Err(error)
                            }
                            Err(_) => {}
                        }
                        match capture_exact_print_window_content(
                            process_id,
                            window_id,
                            before,
                            generation,
                            capture_started,
                            diagnostics_enabled,
                            purpose,
                        ) {
                            Ok(capture) => return Ok(capture),
                            Err(error) if error.code == ComputerUseErrorCode::InvalidTarget => {
                                return Err(error)
                            }
                            Err(_) => {}
                        }
                    }
                    if can_try_wgc {
                        visible_error.message = format!(
                            "visible exact-window crop failed; exact WGC fallback failed: {}",
                            visible_error.message
                        );
                    }
                    return Err(visible_error);
                }
            };
            if let Some((_, previous_generation)) = strict_visible_after {
                ExactWindowCapture::require_recapture_foreground(&visible.evidence)?;
                if visible.generation <= previous_generation || !visible.capture.redacted_regions.is_empty() {
                    return Err(ComputerUseError::new(
                        ComputerUseErrorCode::StaleObservation,
                        "the owned window recapture did not produce a fresh, fully visible frame",
                    ));
                }
            }
            let capture_to_raw_elapsed = capture_started.elapsed();
            let encoded = crate::capture_diagnostics::prepare_exact_visible_frame(
                &visible.capture.bgra,
                visible.capture.width,
                visible.capture.height,
                !visible.capture.redacted_regions.is_empty(),
                diagnostics_enabled,
                capture_to_raw_elapsed,
                purpose,
            )?;
            return Ok(ExactWindowCapture {
                data: encoded.data,
                frame_digest: encoded.frame_digest,
                diagnostics: encoded.diagnostics,
                wgc_geometry: None,
                backend: "dcc-cua-visible-exact-window",
                source: dcc_cua_showcase::NativeFrameSource::VerifiedVisible,
                fallback: if strict {
                    "owned_window_mode_change_verified_visible_recapture"
                } else {
                    "same_executable_multi_window_exact_visible_proof"
                },
                mode: if visible.capture.redacted_regions.is_empty() {
                    ExactWindowPixelCaptureMode::VisibleDesktopCrop
                } else {
                    ExactWindowPixelCaptureMode::RedactedDesktopCrop
                },
                generation: visible.generation,
                dpi: visible.evidence.dpi,
                bounds: visible.evidence.bounds,
                source_rect: visible.capture.bounds,
                native_evidence: visible.evidence,
                clear_before_capture: before.unobscured,
                redacted_regions: visible.capture.redacted_regions,
                popup_union_bounds: None,
            });
        }
        let (wgc_error, mut wgc_blank_error) = match capture_exact_wgc_content(ExactWgcCaptureRequest {
            device: snapshot_device.clone(),
            process_id,
            window_id,
            before,
            generation,
            capture_started,
            diagnostics_enabled,
            purpose,
            allow_same_executable_route: false,
            overlay_mask: None,
            fallback: "exact_window_wgc",
        }) {
            Ok(capture) => return Ok(capture),
            Err(error) if error.code == ComputerUseErrorCode::BlankCapture => {
                (error.message.clone(), Some(error))
            }
            Err(error) if error.code == ComputerUseErrorCode::CaptureFailed => (error.message, None),
            Err(error) => return Err(error),
        };
        let print_blank_error = match capture_exact_print_window_content(
            process_id,
            window_id,
            before,
            generation,
            capture_started,
            diagnostics_enabled,
            purpose,
        ) {
            Ok(capture) => return Ok(capture),
            Err(error) if error.code == ComputerUseErrorCode::InvalidTarget => return Err(error),
            Err(error) if error.code == ComputerUseErrorCode::BlankCapture => Some(error),
            Err(_) => None,
        };
        let visible = capture_verified_visible_bgra(process_id, window_id, before, true).map_err(
            |mut error| {
                if let Some(blank_error) = print_blank_error.or_else(|| wgc_blank_error.take())
                    && error.code == ComputerUseErrorCode::CaptureFailed
                {
                    return blank_error;
                }
                error.message =
                    format!("exact WGC capture failed ({wgc_error}); {}", error.message);
                error
            },
        )?;
        let capture_to_raw_elapsed = capture_started.elapsed();
        let encoded = crate::capture_diagnostics::prepare_exact_visible_frame(
            &visible.capture.bgra,
            visible.capture.width,
            visible.capture.height,
            !visible.capture.redacted_regions.is_empty(),
            diagnostics_enabled,
            capture_to_raw_elapsed,
            purpose,
        )?;
        Ok(ExactWindowCapture {
            data: encoded.data,
            frame_digest: encoded.frame_digest,
            diagnostics: encoded.diagnostics,
            wgc_geometry: None,
            backend: "dcc-cua-visible-exact-window",
            source: dcc_cua_showcase::NativeFrameSource::VerifiedVisible,
            fallback: "verified_same_process_visible_window_crop",
            mode: if visible.capture.redacted_regions.is_empty() {
                ExactWindowPixelCaptureMode::VisibleDesktopCrop
            } else {
                ExactWindowPixelCaptureMode::RedactedDesktopCrop
            },
            generation: visible.generation,
            dpi: visible.evidence.dpi,
            bounds: visible.evidence.bounds,
            source_rect: visible.capture.bounds,
            native_evidence: visible.evidence,
            clear_before_capture: before.unobscured,
            redacted_regions: visible.capture.redacted_regions,
            popup_union_bounds: None,
        })
    })
    .await
    .map_err(|error| {
        ComputerUseError::new(
            ComputerUseErrorCode::CaptureFailed,
            format!("exact window capture task failed: {error}"),
        )
    })?
    .map_err(|mut error| {
        let details = error.details.get_or_insert_default();
        if details.capture.is_none() {
            details.capture = Some(exact_capture_diagnostic(
                process_id,
                window_id,
                ComputerUseCaptureStage::PublicationValidation,
                ComputerUseCaptureReason::PixelEvidenceChanged,
            ));
        }
        error
    })
}

#[cfg(not(windows))]
pub(super) async fn capture_exact_window(
    _process_id: u32,
    _window_id: u64,
    _purpose: FramePurpose,
) -> ComputerUseResult<ExactWindowCapture> {
    Err(ComputerUseError::new(
        ComputerUseErrorCode::BackendUnavailable,
        "exact native window capture is unavailable on this platform",
    ))
}
