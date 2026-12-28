//! Scoped frame capture contract with optional authorized guide annotations.
//!
//! Clean observation frames are always the default so locating controls never
//! depends on a separate annotation layer. A presentation frame may composite
//! an explicitly authorized, target-bound guide layer clipped to the target
//! window bounds without ever widening to desktop capture.
//!
//! Every frame carries a timestamp, target generation, coordinate mapping,
//! capture capabilities, and explicit layer inclusion status. Unavailability,
//! missing layers, staleness (resize, DPI change, target replacement), and
//! revocation (including mid-capture revocation) are reported explicitly.

use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Capability flag advertised by hosts supporting scoped frame capture with
/// explicit layer inclusion reporting and optional authorized guide overlays.
pub const SCOPED_FRAME_GUIDE_CAPABILITY: &str = "scoped_frame_guide_annotations_v1";

/// Maximum length for guide layer and grant identifiers.
pub const MAX_GUIDE_ID_CHARS: usize = 128;

/// Error returned when validating a scoped frame or guide authorization payload.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ScopedFrameError {
    #[error("guide layer identifier must be 1..={MAX_GUIDE_ID_CHARS} non-empty characters")]
    InvalidLayerId,
    #[error("guide authorization grant_id must be 1..={MAX_GUIDE_ID_CHARS} non-empty characters")]
    InvalidGrantId,
    #[error("target process_id and window_handle must be non-zero")]
    InvalidTargetBinding,
    #[error("target generation must be non-zero")]
    InvalidTargetGeneration,
    #[error("bounds must have positive width and height")]
    InvalidBounds,
    #[error("DPI must be non-zero")]
    InvalidDpi,
    #[error("frame dimensions must be non-zero")]
    InvalidFrameDimensions,
    #[error("BGRA buffer length must equal width * height * 4")]
    InvalidBufferLength,
}

/// How a capture backend composes layers for scoped frames.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LayerCompositionMode {
    CleanTargetOnly,
    AuthorizedGuideComposite,
    Unavailable,
}

/// Advertised capabilities for scoped snapshot and live frame capture.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ScopedCaptureCapabilities {
    pub supports_clean_snapshot: bool,
    pub supports_live_frames: bool,
    pub supports_presentation_frames: bool,
    pub supports_authorized_guide_layer: bool,
    pub supports_target_clipping: bool,
    /// Scoped capture never widens to desktop capture.
    pub desktop_capture_widening_allowed: bool,
    pub layer_composition_mode: LayerCompositionMode,
}

impl ScopedCaptureCapabilities {
    /// Capabilities for a backend supporting clean observation and authorized
    /// target-clipped guide composition in presentation frames.
    #[must_use]
    pub const fn with_guide_composition(supports_live_frames: bool) -> Self {
        Self {
            supports_clean_snapshot: true,
            supports_live_frames,
            supports_presentation_frames: true,
            supports_authorized_guide_layer: true,
            supports_target_clipping: true,
            desktop_capture_widening_allowed: false,
            layer_composition_mode: LayerCompositionMode::AuthorizedGuideComposite,
        }
    }

    /// Capabilities for a backend that can only return clean target frames.
    #[must_use]
    pub const fn clean_only(supports_live_frames: bool) -> Self {
        Self {
            supports_clean_snapshot: true,
            supports_live_frames,
            supports_presentation_frames: false,
            supports_authorized_guide_layer: false,
            supports_target_clipping: true,
            desktop_capture_widening_allowed: false,
            layer_composition_mode: LayerCompositionMode::CleanTargetOnly,
        }
    }
}

/// Intended consumer role of a captured frame.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ScopedFramePurpose {
    /// Default clean observation frame for control location and state readback.
    /// Guide layers are always excluded in this mode.
    #[default]
    Observation,
    /// Presentation frame that may include an explicitly authorized guide layer
    /// bound to the same target window and generation.
    Presentation,
}

/// Whether the frame originated from a discrete snapshot or a live stream.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ScopedFrameSource {
    Snapshot,
    LiveFrame,
}

/// Explicit inclusion outcome for a guide annotation layer in one frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LayerInclusionStatus {
    /// Excluded because observation frames are clean by default.
    ExcludedDefault,
    /// Excluded because no guide layer authorization was provided.
    ExcludedNotAuthorized,
    /// Excluded because authorization was revoked before or during capture.
    ExcludedRevoked,
    /// Excluded because the guide layer is bound to a different target window.
    ExcludedTargetMismatch,
    /// Invalidated because the target resized, changed DPI, or was replaced.
    InvalidatedStale,
    /// The capture backend does not support compositing the guide layer.
    Unavailable,
    /// The authorized guide layer was not present or had no surface for this frame.
    Missing,
    /// An authorized guide layer bound to the same target was clipped and included.
    Included,
}

/// Reason a previously valid guide annotation was invalidated.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AnnotationInvalidationReason {
    TargetReplaced,
    GenerationMismatch,
    Resized,
    DpiChanged,
}

/// Exact target identity and geometry snapshot at capture time.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ScopedTargetSnapshot {
    pub process_id: u32,
    pub window_handle: u64,
    pub generation: u64,
    /// Physical desktop rectangle `[x, y, width, height]`.
    pub bounds: [i32; 4],
    pub dpi: u32,
}

impl ScopedTargetSnapshot {
    pub fn validate(&self) -> Result<(), ScopedFrameError> {
        if self.process_id == 0 || self.window_handle == 0 {
            return Err(ScopedFrameError::InvalidTargetBinding);
        }
        if self.generation == 0 {
            return Err(ScopedFrameError::InvalidTargetGeneration);
        }
        if self.bounds[2] <= 0 || self.bounds[3] <= 0 {
            return Err(ScopedFrameError::InvalidBounds);
        }
        if self.dpi == 0 {
            return Err(ScopedFrameError::InvalidDpi);
        }
        Ok(())
    }
}

/// Coordinate mapping between physical desktop pixels and captured frame pixels.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FrameCoordinateMapping {
    /// Physical desktop rectangle `[x, y, width, height]` represented by the frame.
    pub source_rect: [i32; 4],
    pub frame_width: u32,
    pub frame_height: u32,
    pub dpi: u32,
    pub scale_x: f64,
    pub scale_y: f64,
    pub dpi_scale: f64,
}

impl FrameCoordinateMapping {
    pub fn new(
        source_rect: [i32; 4],
        frame_width: u32,
        frame_height: u32,
        dpi: u32,
    ) -> Result<Self, ScopedFrameError> {
        if source_rect[2] <= 0 || source_rect[3] <= 0 {
            return Err(ScopedFrameError::InvalidBounds);
        }
        if frame_width == 0 || frame_height == 0 {
            return Err(ScopedFrameError::InvalidFrameDimensions);
        }
        if dpi == 0 {
            return Err(ScopedFrameError::InvalidDpi);
        }
        Ok(Self {
            source_rect,
            frame_width,
            frame_height,
            dpi,
            scale_x: f64::from(frame_width) / f64::from(source_rect[2]),
            scale_y: f64::from(frame_height) / f64::from(source_rect[3]),
            dpi_scale: f64::from(dpi) / 96.0,
        })
    }

    /// Map a physical desktop point into frame-local pixel coordinates.
    #[must_use]
    pub fn map_desktop_to_frame(&self, x: f64, y: f64) -> (f64, f64) {
        let fx = (x - f64::from(self.source_rect[0])) * self.scale_x;
        let fy = (y - f64::from(self.source_rect[1])) * self.scale_y;
        (fx, fy)
    }

    /// Intersect a physical desktop rectangle `[x, y, width, height]` with this
    /// frame's target `source_rect`. Returns `None` when disjoint or degenerate.
    #[must_use]
    pub fn clip_desktop_rect_to_target(&self, rect: [i32; 4]) -> Option<[i32; 4]> {
        if rect[2] <= 0 || rect[3] <= 0 {
            return None;
        }
        let target_left = i64::from(self.source_rect[0]);
        let target_top = i64::from(self.source_rect[1]);
        let target_right = target_left + i64::from(self.source_rect[2]);
        let target_bottom = target_top + i64::from(self.source_rect[3]);
        let rect_left = i64::from(rect[0]);
        let rect_top = i64::from(rect[1]);
        let rect_right = rect_left + i64::from(rect[2]);
        let rect_bottom = rect_top + i64::from(rect[3]);

        let left = target_left.max(rect_left);
        let top = target_top.max(rect_top);
        let right = target_right.min(rect_right);
        let bottom = target_bottom.min(rect_bottom);

        let width = right.checked_sub(left)?;
        let height = bottom.checked_sub(top)?;
        if width <= 0 || height <= 0 {
            return None;
        }
        Some([
            i32::try_from(left).ok()?,
            i32::try_from(top).ok()?,
            i32::try_from(width).ok()?,
            i32::try_from(height).ok()?,
        ])
    }
}

/// Explicit authorization binding a guide annotation layer to a single target
/// window snapshot (PID, HWND, generation, bounds, and DPI).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GuideLayerAuthorization {
    pub layer_id: String,
    pub grant_id: String,
    pub target_process_id: u32,
    pub target_window_handle: u64,
    pub target_generation: u64,
    /// Target physical desktop bounds `[x, y, width, height]` when authorized.
    pub expected_bounds: [i32; 4],
    pub expected_dpi: u32,
    #[serde(default)]
    pub revoked: bool,
}

impl GuideLayerAuthorization {
    pub fn validate(&self) -> Result<(), ScopedFrameError> {
        if self.layer_id.trim().is_empty() || self.layer_id.chars().count() > MAX_GUIDE_ID_CHARS {
            return Err(ScopedFrameError::InvalidLayerId);
        }
        if self.grant_id.trim().is_empty() || self.grant_id.chars().count() > MAX_GUIDE_ID_CHARS {
            return Err(ScopedFrameError::InvalidGrantId);
        }
        if self.target_process_id == 0 || self.target_window_handle == 0 {
            return Err(ScopedFrameError::InvalidTargetBinding);
        }
        if self.target_generation == 0 {
            return Err(ScopedFrameError::InvalidTargetGeneration);
        }
        if self.expected_bounds[2] <= 0 || self.expected_bounds[3] <= 0 {
            return Err(ScopedFrameError::InvalidBounds);
        }
        if self.expected_dpi == 0 {
            return Err(ScopedFrameError::InvalidDpi);
        }
        Ok(())
    }

    /// Revoke this authorization so subsequent or in-flight presentation frames
    /// exclude the guide layer and return a clean target frame.
    pub fn revoke(&mut self) {
        self.revoked = true;
    }
}

/// Explicit per-frame layer inclusion report.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ScopedFrameLayerReport {
    pub purpose: ScopedFramePurpose,
    pub status: LayerInclusionStatus,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub invalidation_reason: Option<AnnotationInvalidationReason>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub guide_layer_id: Option<String>,
    pub clipped_to_target: bool,
    pub unrelated_windows_excluded: bool,
    pub private_controls_excluded: bool,
    /// Always `false` in scoped capture mode.
    pub desktop_capture_widened: bool,
}

impl ScopedFrameLayerReport {
    #[must_use]
    pub fn excluded(
        purpose: ScopedFramePurpose,
        status: LayerInclusionStatus,
        invalidation_reason: Option<AnnotationInvalidationReason>,
        guide_layer_id: Option<String>,
    ) -> Self {
        Self {
            purpose,
            status,
            invalidation_reason,
            guide_layer_id,
            clipped_to_target: true,
            unrelated_windows_excluded: true,
            private_controls_excluded: true,
            desktop_capture_widened: false,
        }
    }
}

/// Full scoped metadata envelope attached to snapshots and live frames.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ScopedFrameMetadata {
    pub source: ScopedFrameSource,
    pub timestamp_unix_ms: u64,
    pub sequence: u64,
    pub target_process_id: u32,
    pub target_window_handle: u64,
    pub target_generation: u64,
    pub coordinate_mapping: FrameCoordinateMapping,
    pub capabilities: ScopedCaptureCapabilities,
    pub layers: ScopedFrameLayerReport,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub annotation_sequence: Option<u64>,
}

/// A transparent, click-through guide annotation layer frame in physical
/// desktop coordinates. Pixels are tightly packed BGRA (straight alpha).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GuideAnnotationFrame {
    pub layer_id: String,
    pub animation_sequence: u64,
    pub target_process_id: u32,
    pub target_window_handle: u64,
    pub target_generation: u64,
    /// Physical desktop rectangle `[x, y, width, height]` covered by this buffer.
    pub desktop_bounds: [i32; 4],
    pub width: u32,
    pub height: u32,
    pub bgra: Vec<u8>,
}

impl GuideAnnotationFrame {
    pub fn validate(&self) -> Result<(), ScopedFrameError> {
        if self.layer_id.trim().is_empty() || self.layer_id.chars().count() > MAX_GUIDE_ID_CHARS {
            return Err(ScopedFrameError::InvalidLayerId);
        }
        if self.target_process_id == 0 || self.target_window_handle == 0 {
            return Err(ScopedFrameError::InvalidTargetBinding);
        }
        if self.target_generation == 0 {
            return Err(ScopedFrameError::InvalidTargetGeneration);
        }
        if self.desktop_bounds[2] <= 0 || self.desktop_bounds[3] <= 0 {
            return Err(ScopedFrameError::InvalidBounds);
        }
        if self.width == 0 || self.height == 0 {
            return Err(ScopedFrameError::InvalidFrameDimensions);
        }
        let expected_len = (self.width as usize)
            .checked_mul(self.height as usize)
            .and_then(|pixels| pixels.checked_mul(4))
            .ok_or(ScopedFrameError::InvalidBufferLength)?;
        if self.bgra.len() != expected_len {
            return Err(ScopedFrameError::InvalidBufferLength);
        }
        Ok(())
    }
}

/// Optional presentation-frame guide request carried by a scoped snapshot.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ScopedFrameSnapshotRequest {
    #[serde(default)]
    pub purpose: ScopedFramePurpose,
    #[serde(default)]
    pub authorization: Option<GuideLayerAuthorization>,
    #[serde(default)]
    pub guide_layer: Option<GuideAnnotationFrame>,
    /// Private control rectangles in frame-local pixel coordinates `[x, y, w, h]`.
    #[serde(default)]
    pub private_control_rects: Vec<[i32; 4]>,
    #[serde(default)]
    pub revoked: bool,
}

/// Outcome of evaluating and optionally compositing a guide annotation layer
/// onto a clean target frame.
#[derive(Debug, Clone, PartialEq)]
pub struct ComposedScopedFrame {
    pub bgra: Vec<u8>,
    pub metadata: ScopedFrameMetadata,
}

/// Decide whether a guide annotation layer may be included in a frame without
/// modifying any pixel buffers.
#[must_use]
pub fn evaluate_guide_layer(
    purpose: ScopedFramePurpose,
    capabilities: &ScopedCaptureCapabilities,
    target: &ScopedTargetSnapshot,
    authorization: Option<&GuideLayerAuthorization>,
    layer_present: bool,
    revoked_during_capture: bool,
) -> ScopedFrameLayerReport {
    let guide_layer_id = authorization.map(|auth| auth.layer_id.clone());

    if purpose == ScopedFramePurpose::Observation {
        return ScopedFrameLayerReport::excluded(
            purpose,
            LayerInclusionStatus::ExcludedDefault,
            None,
            None,
        );
    }

    let Some(auth) = authorization else {
        return ScopedFrameLayerReport::excluded(
            purpose,
            LayerInclusionStatus::ExcludedNotAuthorized,
            None,
            None,
        );
    };

    if auth.validate().is_err() {
        return ScopedFrameLayerReport::excluded(
            purpose,
            LayerInclusionStatus::ExcludedNotAuthorized,
            None,
            guide_layer_id,
        );
    }

    if auth.revoked || revoked_during_capture {
        return ScopedFrameLayerReport::excluded(
            purpose,
            LayerInclusionStatus::ExcludedRevoked,
            None,
            guide_layer_id,
        );
    }

    if auth.target_process_id != target.process_id
        || auth.target_window_handle != target.window_handle
    {
        let reason = if auth.target_process_id == target.process_id
            && auth.target_generation != target.generation
        {
            Some(AnnotationInvalidationReason::TargetReplaced)
        } else {
            None
        };
        return ScopedFrameLayerReport::excluded(
            purpose,
            if reason.is_some() {
                LayerInclusionStatus::InvalidatedStale
            } else {
                LayerInclusionStatus::ExcludedTargetMismatch
            },
            reason,
            guide_layer_id,
        );
    }

    if auth.target_generation != target.generation {
        return ScopedFrameLayerReport::excluded(
            purpose,
            LayerInclusionStatus::InvalidatedStale,
            Some(AnnotationInvalidationReason::GenerationMismatch),
            guide_layer_id,
        );
    }

    if auth.expected_bounds != target.bounds {
        return ScopedFrameLayerReport::excluded(
            purpose,
            LayerInclusionStatus::InvalidatedStale,
            Some(AnnotationInvalidationReason::Resized),
            guide_layer_id,
        );
    }

    if auth.expected_dpi != target.dpi {
        return ScopedFrameLayerReport::excluded(
            purpose,
            LayerInclusionStatus::InvalidatedStale,
            Some(AnnotationInvalidationReason::DpiChanged),
            guide_layer_id,
        );
    }

    if !capabilities.supports_presentation_frames || !capabilities.supports_authorized_guide_layer {
        return ScopedFrameLayerReport::excluded(
            purpose,
            LayerInclusionStatus::Unavailable,
            None,
            guide_layer_id,
        );
    }

    if !layer_present {
        return ScopedFrameLayerReport::excluded(
            purpose,
            LayerInclusionStatus::Missing,
            None,
            guide_layer_id,
        );
    }

    ScopedFrameLayerReport {
        purpose,
        status: LayerInclusionStatus::Included,
        invalidation_reason: None,
        guide_layer_id,
        clipped_to_target: true,
        unrelated_windows_excluded: true,
        private_controls_excluded: true,
        desktop_capture_widened: false,
    }
}

/// Parameters for composing a scoped target frame with an optional authorized
/// guide annotation layer.
pub struct ComposeScopedFrameInput<'a> {
    pub source: ScopedFrameSource,
    pub purpose: ScopedFramePurpose,
    pub timestamp_unix_ms: u64,
    pub sequence: u64,
    pub target: &'a ScopedTargetSnapshot,
    pub capabilities: &'a ScopedCaptureCapabilities,
    /// Clean target-only BGRA buffer (never mutated; never widened to desktop).
    pub clean_bgra: &'a [u8],
    pub frame_width: u32,
    pub frame_height: u32,
    pub authorization: Option<&'a GuideLayerAuthorization>,
    pub guide_layer: Option<&'a GuideAnnotationFrame>,
    /// Private control rectangles in frame-local pixel coordinates `[x, y, w, h]`.
    /// Guide pixels overlapping these rectangles are skipped so annotations
    /// never obscure or mix with private controls.
    pub private_control_rects: &'a [[i32; 4]],
    /// Checked both before and during compositing to enforce mid-capture revocation.
    pub is_revoked: &'a dyn Fn() -> bool,
}

/// Build a scoped frame from a clean target-only BGRA buffer and an optional
/// authorized guide annotation layer.
///
/// The returned BGRA buffer is always strictly scoped to `target.bounds`:
/// - `Observation` frames always return the clean buffer unchanged.
/// - `Presentation` frames composite only the intersection of the authorized
///   guide layer with `target.bounds`, skipping any `private_control_rects`.
/// - Unrelated overlapping windows are excluded by construction because only
///   the target-only buffer is read.
/// - If authorization is revoked before, per-row during, or immediately after
///   compositing, the clean buffer is returned with
///   `LayerInclusionStatus::ExcludedRevoked`. Callers needing strict atomic
///   revocation-with-publication must still re-verify the grant state at
///   publication time because checking inside this function narrows rather than
///   eliminates the race window.
pub fn compose_scoped_frame(
    input: ComposeScopedFrameInput<'_>,
) -> Result<ComposedScopedFrame, ScopedFrameError> {
    input.target.validate()?;
    let expected_len = (input.frame_width as usize)
        .checked_mul(input.frame_height as usize)
        .and_then(|pixels| pixels.checked_mul(4))
        .ok_or(ScopedFrameError::InvalidBufferLength)?;
    if input.clean_bgra.len() != expected_len {
        return Err(ScopedFrameError::InvalidBufferLength);
    }

    let coordinate_mapping = FrameCoordinateMapping::new(
        input.target.bounds,
        input.frame_width,
        input.frame_height,
        input.target.dpi,
    )?;

    let layer_matches_auth = match (input.authorization, input.guide_layer) {
        (Some(auth), Some(layer)) => {
            layer.layer_id == auth.layer_id
                && layer.target_process_id == input.target.process_id
                && layer.target_window_handle == input.target.window_handle
                && layer.target_generation == input.target.generation
        }
        _ => false,
    };

    let revoked_now = (input.is_revoked)();
    let mut layers = evaluate_guide_layer(
        input.purpose,
        input.capabilities,
        input.target,
        input.authorization,
        layer_matches_auth,
        revoked_now,
    );

    let mut out_bgra = input.clean_bgra.to_vec();
    let mut annotation_sequence = None;

    if layers.status == LayerInclusionStatus::Included
        && let Some(layer) = input.guide_layer
    {
        layer.validate()?;
        if let Some(clipped) = coordinate_mapping.clip_desktop_rect_to_target(layer.desktop_bounds)
        {
            match blend_clipped_guide_bgra(
                &mut out_bgra,
                input.frame_width,
                input.frame_height,
                &coordinate_mapping,
                layer,
                clipped,
                input.private_control_rects,
                input.is_revoked,
            ) {
                BlendOutcome::Revoked => {
                    // Discard partial composite immediately on mid-capture revocation.
                    out_bgra.copy_from_slice(input.clean_bgra);
                    layers = ScopedFrameLayerReport::excluded(
                        input.purpose,
                        LayerInclusionStatus::ExcludedRevoked,
                        None,
                        layers.guide_layer_id,
                    );
                }
                BlendOutcome::NoVisiblePixels => {
                    // Layer was fully transparent or completely occluded by private controls.
                    layers = ScopedFrameLayerReport::excluded(
                        input.purpose,
                        LayerInclusionStatus::Missing,
                        None,
                        layers.guide_layer_id,
                    );
                }
                BlendOutcome::Composited => {
                    annotation_sequence = Some(layer.animation_sequence);
                }
            }
        } else {
            // Guide layer lies completely outside the target window bounds.
            layers = ScopedFrameLayerReport::excluded(
                input.purpose,
                LayerInclusionStatus::Missing,
                None,
                layers.guide_layer_id,
            );
        }
    }

    Ok(ComposedScopedFrame {
        bgra: out_bgra,
        metadata: ScopedFrameMetadata {
            source: input.source,
            timestamp_unix_ms: input.timestamp_unix_ms,
            sequence: input.sequence,
            target_process_id: input.target.process_id,
            target_window_handle: input.target.window_handle,
            target_generation: input.target.generation,
            coordinate_mapping,
            capabilities: *input.capabilities,
            layers,
            annotation_sequence,
        },
    })
}

fn rect_contains(rect: [i32; 4], x: i64, y: i64) -> bool {
    rect[2] > 0
        && rect[3] > 0
        && x >= i64::from(rect[0])
        && y >= i64::from(rect[1])
        && x < i64::from(rect[0]) + i64::from(rect[2])
        && y < i64::from(rect[1]) + i64::from(rect[3])
}

enum BlendOutcome {
    Revoked,
    NoVisiblePixels,
    Composited,
}

#[allow(clippy::too_many_arguments)]
fn blend_clipped_guide_bgra(
    dst_bgra: &mut [u8],
    frame_width: u32,
    frame_height: u32,
    mapping: &FrameCoordinateMapping,
    layer: &GuideAnnotationFrame,
    clipped_desktop: [i32; 4],
    private_control_rects: &[[i32; 4]],
    is_revoked: &dyn Fn() -> bool,
) -> BlendOutcome {
    let (start_fx, start_fy) =
        mapping.map_desktop_to_frame(f64::from(clipped_desktop[0]), f64::from(clipped_desktop[1]));
    let (end_fx, end_fy) = mapping.map_desktop_to_frame(
        f64::from(clipped_desktop[0]) + f64::from(clipped_desktop[2]),
        f64::from(clipped_desktop[1]) + f64::from(clipped_desktop[3]),
    );

    let frame_w = i64::from(frame_width);
    let frame_h = i64::from(frame_height);
    let layer_w = i64::from(layer.width);
    let layer_h = i64::from(layer.height);

    let x0 = (start_fx.floor() as i64).clamp(0, frame_w);
    let y0 = (start_fy.floor() as i64).clamp(0, frame_h);
    let x1 = (end_fx.ceil() as i64).clamp(0, frame_w);
    let y1 = (end_fy.ceil() as i64).clamp(0, frame_h);

    let layer_scale_x = f64::from(layer.width) / f64::from(layer.desktop_bounds[2]);
    let layer_scale_y = f64::from(layer.height) / f64::from(layer.desktop_bounds[3]);
    let mut composited_any = false;

    for fy in y0..y1 {
        if is_revoked() {
            return BlendOutcome::Revoked;
        }
        let desktop_y = f64::from(mapping.source_rect[1]) + (fy as f64 + 0.5) / mapping.scale_y;
        let ly = ((desktop_y - f64::from(layer.desktop_bounds[1])) * layer_scale_y).floor() as i64;
        if ly < 0 || ly >= layer_h {
            continue;
        }

        for fx in x0..x1 {
            if private_control_rects
                .iter()
                .any(|rect| rect_contains(*rect, fx, fy))
            {
                continue;
            }
            let desktop_x = f64::from(mapping.source_rect[0]) + (fx as f64 + 0.5) / mapping.scale_x;
            let lx =
                ((desktop_x - f64::from(layer.desktop_bounds[0])) * layer_scale_x).floor() as i64;
            if lx < 0 || lx >= layer_w {
                continue;
            }

            let src_idx = ((ly as usize) * (layer.width as usize) + (lx as usize)) * 4;
            let alpha = u16::from(layer.bgra[src_idx + 3]);
            if alpha == 0 {
                continue;
            }
            let dst_idx = ((fy as usize) * (frame_width as usize) + (fx as usize)) * 4;
            let inv_alpha = 255 - alpha;
            for ch in 0..3 {
                let src_c = u16::from(layer.bgra[src_idx + ch]);
                let dst_c = u16::from(dst_bgra[dst_idx + ch]);
                dst_bgra[dst_idx + ch] = ((src_c * alpha + dst_c * inv_alpha + 127) / 255) as u8;
            }
            dst_bgra[dst_idx + 3] = 255;
            composited_any = true;
        }
    }
    // Recheck after the final row so revocation during the last row still rolls
    // back to the clean target buffer.
    if is_revoked() {
        BlendOutcome::Revoked
    } else if composited_any {
        BlendOutcome::Composited
    } else {
        BlendOutcome::NoVisiblePixels
    }
}

#[cfg(test)]
mod tests;
