use std::sync::atomic::{AtomicUsize, Ordering};

use rstest::rstest;

use super::*;

fn base_target() -> ScopedTargetSnapshot {
    ScopedTargetSnapshot {
        process_id: 4200,
        window_handle: 0x0010_2030,
        generation: 7,
        bounds: [100, 100, 16, 12],
        dpi: 96,
    }
}

fn solid_bgra(width: u32, height: u32, pixel: [u8; 4]) -> Vec<u8> {
    pixel
        .into_iter()
        .cycle()
        .take((width * height * 4) as usize)
        .collect()
}

fn valid_auth(target: &ScopedTargetSnapshot) -> GuideLayerAuthorization {
    GuideLayerAuthorization {
        layer_id: "guide-overlay-1".into(),
        grant_id: "grant-abc".into(),
        target_process_id: target.process_id,
        target_window_handle: target.window_handle,
        target_generation: target.generation,
        expected_bounds: target.bounds,
        expected_dpi: target.dpi,
        revoked: false,
    }
}

fn animated_stroke_layer(
    target: &ScopedTargetSnapshot,
    animation_sequence: u64,
    stroke_x: u32,
    desktop_bounds: [i32; 4],
    width: u32,
    height: u32,
) -> GuideAnnotationFrame {
    let mut bgra = vec![0_u8; (width * height * 4) as usize];
    for y in 2..height.saturating_sub(2) {
        if stroke_x < width {
            let idx = ((y * width + stroke_x) * 4) as usize;
            // Opaque cyan stroke (B=255, G=200, R=0, A=255).
            bgra[idx..idx + 4].copy_from_slice(&[255, 200, 0, 255]);
        }
    }
    GuideAnnotationFrame {
        layer_id: "guide-overlay-1".into(),
        animation_sequence,
        target_process_id: target.process_id,
        target_window_handle: target.window_handle,
        target_generation: target.generation,
        desktop_bounds,
        width,
        height,
        bgra,
    }
}

fn pixel_at(bgra: &[u8], width: u32, x: u32, y: u32) -> [u8; 4] {
    let idx = ((y * width + x) * 4) as usize;
    [bgra[idx], bgra[idx + 1], bgra[idx + 2], bgra[idx + 3]]
}

#[rstest]
fn observation_frame_stays_clean_even_with_authorized_guide_layer() {
    let target = base_target();
    let caps = ScopedCaptureCapabilities::with_guide_composition(true);
    let clean = solid_bgra(16, 12, [40, 40, 40, 255]);
    let auth = valid_auth(&target);
    let layer = animated_stroke_layer(&target, 1, 5, target.bounds, 16, 12);

    let frame = compose_scoped_frame(ComposeScopedFrameInput {
        source: ScopedFrameSource::Snapshot,
        purpose: ScopedFramePurpose::Observation,
        timestamp_unix_ms: 1_735_000_000_001,
        sequence: 10,
        target: &target,
        capabilities: &caps,
        clean_bgra: &clean,
        frame_width: 16,
        frame_height: 12,
        authorization: Some(&auth),
        guide_layer: Some(&layer),
        private_control_rects: &[],
        is_revoked: &|| false,
    })
    .expect("observation frame succeeds");

    assert_eq!(frame.bgra, clean);
    assert_eq!(
        frame.metadata.layers.status,
        LayerInclusionStatus::ExcludedDefault
    );
    assert_eq!(frame.metadata.layers.guide_layer_id, None);
    assert_eq!(frame.metadata.annotation_sequence, None);
    assert!(!frame.metadata.capabilities.desktop_capture_widening_allowed);
    assert!(!frame.metadata.layers.desktop_capture_widened);
    assert_eq!(frame.metadata.target_generation, target.generation);
    assert_eq!(frame.metadata.timestamp_unix_ms, 1_735_000_000_001);
}

#[rstest]
fn animated_stroke_updates_presentation_frames_without_mutating_clean_buffer() {
    let target = base_target();
    let caps = ScopedCaptureCapabilities::with_guide_composition(true);
    let clean = solid_bgra(16, 12, [20, 20, 20, 255]);
    let auth = valid_auth(&target);

    let layer_tick_1 = animated_stroke_layer(&target, 1, 4, target.bounds, 16, 12);
    let layer_tick_2 = animated_stroke_layer(&target, 2, 9, target.bounds, 16, 12);

    let frame_1 = compose_scoped_frame(ComposeScopedFrameInput {
        source: ScopedFrameSource::LiveFrame,
        purpose: ScopedFramePurpose::Presentation,
        timestamp_unix_ms: 1_735_000_000_100,
        sequence: 11,
        target: &target,
        capabilities: &caps,
        clean_bgra: &clean,
        frame_width: 16,
        frame_height: 12,
        authorization: Some(&auth),
        guide_layer: Some(&layer_tick_1),
        private_control_rects: &[],
        is_revoked: &|| false,
    })
    .expect("first presentation frame");

    let frame_2 = compose_scoped_frame(ComposeScopedFrameInput {
        source: ScopedFrameSource::LiveFrame,
        purpose: ScopedFramePurpose::Presentation,
        timestamp_unix_ms: 1_735_000_000_133,
        sequence: 12,
        target: &target,
        capabilities: &caps,
        clean_bgra: &clean,
        frame_width: 16,
        frame_height: 12,
        authorization: Some(&auth),
        guide_layer: Some(&layer_tick_2),
        private_control_rects: &[],
        is_revoked: &|| false,
    })
    .expect("second presentation frame");

    assert_eq!(
        frame_1.metadata.layers.status,
        LayerInclusionStatus::Included
    );
    assert_eq!(
        frame_2.metadata.layers.status,
        LayerInclusionStatus::Included
    );
    assert_eq!(frame_1.metadata.annotation_sequence, Some(1));
    assert_eq!(frame_2.metadata.annotation_sequence, Some(2));
    assert_eq!(pixel_at(&frame_1.bgra, 16, 4, 5), [255, 200, 0, 255]);
    assert_eq!(pixel_at(&frame_1.bgra, 16, 9, 5), [20, 20, 20, 255]);
    assert_eq!(pixel_at(&frame_2.bgra, 16, 4, 5), [20, 20, 20, 255]);
    assert_eq!(pixel_at(&frame_2.bgra, 16, 9, 5), [255, 200, 0, 255]);
    // Clean buffer stays untouched.
    assert_eq!(pixel_at(&clean, 16, 4, 5), [20, 20, 20, 255]);
    assert_eq!(pixel_at(&clean, 16, 9, 5), [20, 20, 20, 255]);
}

#[rstest]
fn presentation_frame_clips_to_target_and_excludes_private_controls_and_unrelated_windows() {
    let target = base_target();
    let caps = ScopedCaptureCapabilities::with_guide_composition(true);
    let clean = solid_bgra(16, 12, [30, 30, 30, 255]);
    let auth = valid_auth(&target);

    // Guide layer extends past the target on both left (-4) and right (+4).
    let oversized_bounds = [96, 100, 24, 12];
    let layer = animated_stroke_layer(&target, 3, 10, oversized_bounds, 24, 12);
    // Mark rows 4..7 at x=6 as a private control inside frame coordinates.
    let private_controls = [[5, 4, 3, 3]];

    let frame = compose_scoped_frame(ComposeScopedFrameInput {
        source: ScopedFrameSource::Snapshot,
        purpose: ScopedFramePurpose::Presentation,
        timestamp_unix_ms: 1_735_000_000_200,
        sequence: 13,
        target: &target,
        capabilities: &caps,
        clean_bgra: &clean,
        frame_width: 16,
        frame_height: 12,
        authorization: Some(&auth),
        guide_layer: Some(&layer),
        private_control_rects: &private_controls,
        is_revoked: &|| false,
    })
    .expect("clipped presentation frame");

    assert_eq!(frame.metadata.layers.status, LayerInclusionStatus::Included);
    assert!(frame.metadata.layers.clipped_to_target);
    assert!(frame.metadata.layers.unrelated_windows_excluded);
    assert!(frame.metadata.layers.private_controls_excluded);
    assert!(!frame.metadata.layers.desktop_capture_widened);
    assert_eq!(frame.bgra.len(), clean.len());
    // Desktop x = 96 + 10 = 106 -> target-local x = 6.
    // Outside private control (y=3): guide stroke is composited.
    assert_eq!(pixel_at(&frame.bgra, 16, 6, 3), [255, 200, 0, 255]);
    // Inside private control (y=5): guide stroke is skipped.
    assert_eq!(pixel_at(&frame.bgra, 16, 6, 5), [30, 30, 30, 255]);

    // An overlapping unrelated window's guide authorization is rejected.
    let mut foreign_auth = valid_auth(&target);
    foreign_auth.target_process_id = 9999;
    foreign_auth.target_window_handle = 0x00FF_EE00;
    let foreign_frame = compose_scoped_frame(ComposeScopedFrameInput {
        source: ScopedFrameSource::LiveFrame,
        purpose: ScopedFramePurpose::Presentation,
        timestamp_unix_ms: 1_735_000_000_210,
        sequence: 14,
        target: &target,
        capabilities: &caps,
        clean_bgra: &clean,
        frame_width: 16,
        frame_height: 12,
        authorization: Some(&foreign_auth),
        guide_layer: Some(&layer),
        private_control_rects: &[],
        is_revoked: &|| false,
    })
    .expect("foreign auth rejected cleanly");

    assert_eq!(
        foreign_frame.metadata.layers.status,
        LayerInclusionStatus::ExcludedTargetMismatch
    );
    assert_eq!(foreign_frame.bgra, clean);
}

#[rstest]
fn invalidates_stale_annotations_on_resize_dpi_change_and_target_replacement() {
    let target = base_target();
    let caps = ScopedCaptureCapabilities::with_guide_composition(true);
    let auth = valid_auth(&target);

    let resized = ScopedTargetSnapshot {
        bounds: [100, 100, 20, 12],
        ..target
    };
    let resized_report = evaluate_guide_layer(
        ScopedFramePurpose::Presentation,
        &caps,
        &resized,
        Some(&auth),
        true,
        false,
    );
    assert_eq!(
        resized_report.status,
        LayerInclusionStatus::InvalidatedStale
    );
    assert_eq!(
        resized_report.invalidation_reason,
        Some(AnnotationInvalidationReason::Resized)
    );

    let dpi_changed = ScopedTargetSnapshot { dpi: 144, ..target };
    let dpi_report = evaluate_guide_layer(
        ScopedFramePurpose::Presentation,
        &caps,
        &dpi_changed,
        Some(&auth),
        true,
        false,
    );
    assert_eq!(dpi_report.status, LayerInclusionStatus::InvalidatedStale);
    assert_eq!(
        dpi_report.invalidation_reason,
        Some(AnnotationInvalidationReason::DpiChanged)
    );

    let replaced = ScopedTargetSnapshot {
        window_handle: 0x0040_5060,
        generation: 8,
        ..target
    };
    let replaced_report = evaluate_guide_layer(
        ScopedFramePurpose::Presentation,
        &caps,
        &replaced,
        Some(&auth),
        true,
        false,
    );
    assert_eq!(
        replaced_report.status,
        LayerInclusionStatus::InvalidatedStale
    );
    assert_eq!(
        replaced_report.invalidation_reason,
        Some(AnnotationInvalidationReason::TargetReplaced)
    );

    let bumped_gen = ScopedTargetSnapshot {
        generation: 8,
        ..target
    };
    let gen_report = evaluate_guide_layer(
        ScopedFramePurpose::Presentation,
        &caps,
        &bumped_gen,
        Some(&auth),
        true,
        false,
    );
    assert_eq!(gen_report.status, LayerInclusionStatus::InvalidatedStale);
    assert_eq!(
        gen_report.invalidation_reason,
        Some(AnnotationInvalidationReason::GenerationMismatch)
    );
}

#[rstest]
fn reports_unavailable_and_missing_layers_explicitly() {
    let target = base_target();
    let auth = valid_auth(&target);
    let clean_only_caps = ScopedCaptureCapabilities::clean_only(true);
    let full_caps = ScopedCaptureCapabilities::with_guide_composition(true);

    let unavailable = evaluate_guide_layer(
        ScopedFramePurpose::Presentation,
        &clean_only_caps,
        &target,
        Some(&auth),
        true,
        false,
    );
    assert_eq!(unavailable.status, LayerInclusionStatus::Unavailable);

    let missing = evaluate_guide_layer(
        ScopedFramePurpose::Presentation,
        &full_caps,
        &target,
        Some(&auth),
        false,
        false,
    );
    assert_eq!(missing.status, LayerInclusionStatus::Missing);

    let unauthorized = evaluate_guide_layer(
        ScopedFramePurpose::Presentation,
        &full_caps,
        &target,
        None,
        true,
        false,
    );
    assert_eq!(
        unauthorized.status,
        LayerInclusionStatus::ExcludedNotAuthorized
    );
}

#[rstest]
fn mid_capture_revocation_aborts_composite_and_returns_clean_frame() {
    let target = base_target();
    let caps = ScopedCaptureCapabilities::with_guide_composition(true);
    let clean = solid_bgra(16, 12, [50, 50, 50, 255]);
    let auth = valid_auth(&target);
    let layer = animated_stroke_layer(&target, 5, 6, target.bounds, 16, 12);

    // Return false on the initial check, then true on the 3rd row inside blending.
    let checks = AtomicUsize::new(0);
    let is_revoked = || checks.fetch_add(1, Ordering::SeqCst) >= 3;

    let frame = compose_scoped_frame(ComposeScopedFrameInput {
        source: ScopedFrameSource::LiveFrame,
        purpose: ScopedFramePurpose::Presentation,
        timestamp_unix_ms: 1_735_000_000_300,
        sequence: 15,
        target: &target,
        capabilities: &caps,
        clean_bgra: &clean,
        frame_width: 16,
        frame_height: 12,
        authorization: Some(&auth),
        guide_layer: Some(&layer),
        private_control_rects: &[],
        is_revoked: &is_revoked,
    })
    .expect("mid-capture revocation returns clean frame");

    assert_eq!(
        frame.metadata.layers.status,
        LayerInclusionStatus::ExcludedRevoked
    );
    assert_eq!(frame.metadata.annotation_sequence, None);
    assert_eq!(frame.bgra, clean);
}

#[rstest]
fn coordinate_mapping_and_metadata_roundtrip_json() {
    let mapping =
        FrameCoordinateMapping::new([200, 100, 800, 600], 1600, 1200, 144).expect("valid mapping");
    assert_eq!(mapping.dpi_scale, 1.5);
    assert_eq!(mapping.map_desktop_to_frame(300.0, 200.0), (200.0, 200.0));
    assert_eq!(
        mapping.clip_desktop_rect_to_target([150, 50, 200, 200]),
        Some([200, 100, 150, 150])
    );
    assert_eq!(
        mapping.clip_desktop_rect_to_target([1200, 1200, 100, 100]),
        None
    );

    let metadata = ScopedFrameMetadata {
        source: ScopedFrameSource::LiveFrame,
        timestamp_unix_ms: 1_735_000_000_400,
        sequence: 42,
        target_process_id: 4200,
        target_window_handle: 0x1020,
        target_generation: 3,
        coordinate_mapping: mapping,
        capabilities: ScopedCaptureCapabilities::with_guide_composition(true),
        layers: ScopedFrameLayerReport::excluded(
            ScopedFramePurpose::Observation,
            LayerInclusionStatus::ExcludedDefault,
            None,
            None,
        ),
        annotation_sequence: None,
    };
    let json = serde_json::to_string(&metadata).expect("serialize metadata");
    let decoded: ScopedFrameMetadata = serde_json::from_str(&json).expect("deserialize metadata");
    assert_eq!(decoded, metadata);
}

#[rstest]
fn evaluate_guide_layer_rejects_invalid_authorization_as_not_authorized() {
    let target = base_target();
    let caps = ScopedCaptureCapabilities::with_guide_composition(true);
    let mut auth = valid_auth(&target);
    auth.grant_id = "   ".into();

    let report = evaluate_guide_layer(
        ScopedFramePurpose::Presentation,
        &caps,
        &target,
        Some(&auth),
        true,
        false,
    );
    assert_eq!(report.status, LayerInclusionStatus::ExcludedNotAuthorized);
}

#[rstest]
fn observation_frame_skips_validation_of_unused_malformed_guide_payload() {
    let target = base_target();
    let caps = ScopedCaptureCapabilities::with_guide_composition(true);
    let clean = solid_bgra(16, 12, [25, 25, 25, 255]);
    let mut invalid_auth = valid_auth(&target);
    invalid_auth.grant_id = String::new();
    let mut malformed_layer = animated_stroke_layer(&target, 1, 2, target.bounds, 16, 12);
    malformed_layer.bgra.clear();

    let frame = compose_scoped_frame(ComposeScopedFrameInput {
        source: ScopedFrameSource::Snapshot,
        purpose: ScopedFramePurpose::Observation,
        timestamp_unix_ms: 1_735_000_000_500,
        sequence: 20,
        target: &target,
        capabilities: &caps,
        clean_bgra: &clean,
        frame_width: 16,
        frame_height: 12,
        authorization: Some(&invalid_auth),
        guide_layer: Some(&malformed_layer),
        private_control_rects: &[],
        is_revoked: &|| false,
    })
    .expect("observation frame ignores unused malformed guide payload");

    assert_eq!(frame.bgra, clean);
    assert_eq!(
        frame.metadata.layers.status,
        LayerInclusionStatus::ExcludedDefault
    );
}

#[rstest]
fn revocation_during_final_row_rolls_back_to_clean_frame() {
    let target = base_target();
    let caps = ScopedCaptureCapabilities::with_guide_composition(true);
    let clean = solid_bgra(16, 12, [60, 60, 60, 255]);
    let auth = valid_auth(&target);
    let layer = animated_stroke_layer(&target, 9, 4, target.bounds, 16, 12);

    // 1 initial check + 12 row-entry checks = 13 false calls; return true on
    // the post-loop check simulating revocation during the final row.
    let checks = AtomicUsize::new(0);
    let is_revoked = || checks.fetch_add(1, Ordering::SeqCst) >= 13;

    let frame = compose_scoped_frame(ComposeScopedFrameInput {
        source: ScopedFrameSource::LiveFrame,
        purpose: ScopedFramePurpose::Presentation,
        timestamp_unix_ms: 1_735_000_000_600,
        sequence: 21,
        target: &target,
        capabilities: &caps,
        clean_bgra: &clean,
        frame_width: 16,
        frame_height: 12,
        authorization: Some(&auth),
        guide_layer: Some(&layer),
        private_control_rects: &[],
        is_revoked: &is_revoked,
    })
    .expect("final-row revocation rolls back cleanly");

    assert_eq!(checks.load(Ordering::SeqCst), 14);
    assert_eq!(
        frame.metadata.layers.status,
        LayerInclusionStatus::ExcludedRevoked
    );
    assert_eq!(frame.metadata.annotation_sequence, None);
    assert_eq!(frame.bgra, clean);
}

#[rstest]
fn invalid_presentation_authorization_returns_clean_frame_and_not_authorized_status() {
    let target = base_target();
    let caps = ScopedCaptureCapabilities::with_guide_composition(true);
    let clean = solid_bgra(16, 12, [45, 45, 45, 255]);
    let mut invalid_auth = valid_auth(&target);
    invalid_auth.grant_id = String::new();
    let layer = animated_stroke_layer(&target, 2, 4, target.bounds, 16, 12);

    let frame = compose_scoped_frame(ComposeScopedFrameInput {
        source: ScopedFrameSource::Snapshot,
        purpose: ScopedFramePurpose::Presentation,
        timestamp_unix_ms: 1_735_000_000_700,
        sequence: 22,
        target: &target,
        capabilities: &caps,
        clean_bgra: &clean,
        frame_width: 16,
        frame_height: 12,
        authorization: Some(&invalid_auth),
        guide_layer: Some(&layer),
        private_control_rects: &[],
        is_revoked: &|| false,
    })
    .expect("invalid presentation authorization falls back to clean frame");

    assert_eq!(
        frame.metadata.layers.status,
        LayerInclusionStatus::ExcludedNotAuthorized
    );
    assert_eq!(frame.metadata.annotation_sequence, None);
    assert_eq!(frame.bgra, clean);
}

#[rstest]
fn revoked_presentation_with_malformed_guide_layer_returns_clean_frame() {
    let target = base_target();
    let caps = ScopedCaptureCapabilities::with_guide_composition(true);
    let clean = solid_bgra(16, 12, [40, 40, 40, 255]);
    let auth = valid_auth(&target);
    let mut malformed_layer = animated_stroke_layer(&target, 3, 5, target.bounds, 16, 12);
    malformed_layer.bgra.clear();

    let frame = compose_scoped_frame(ComposeScopedFrameInput {
        source: ScopedFrameSource::LiveFrame,
        purpose: ScopedFramePurpose::Presentation,
        timestamp_unix_ms: 1_735_000_000_800,
        sequence: 23,
        target: &target,
        capabilities: &caps,
        clean_bgra: &clean,
        frame_width: 16,
        frame_height: 12,
        authorization: Some(&auth),
        guide_layer: Some(&malformed_layer),
        private_control_rects: &[],
        is_revoked: &|| true,
    })
    .expect("revoked presentation falls back to clean frame even with malformed guide buffer");

    assert_eq!(
        frame.metadata.layers.status,
        LayerInclusionStatus::ExcludedRevoked
    );
    assert_eq!(frame.metadata.annotation_sequence, None);
    assert_eq!(frame.bgra, clean);
}

#[rstest]
fn fully_masked_or_transparent_guide_layer_reports_missing_instead_of_included() {
    let target = base_target();
    let caps = ScopedCaptureCapabilities::with_guide_composition(true);
    let clean = solid_bgra(16, 12, [40, 40, 40, 255]);
    let auth = valid_auth(&target);
    let layer = animated_stroke_layer(&target, 9, 4, target.bounds, 16, 12);

    let visible = compose_scoped_frame(ComposeScopedFrameInput {
        source: ScopedFrameSource::Snapshot,
        purpose: ScopedFramePurpose::Presentation,
        timestamp_unix_ms: 1_735_000_000_900,
        sequence: 24,
        target: &target,
        capabilities: &caps,
        clean_bgra: &clean,
        frame_width: 16,
        frame_height: 12,
        authorization: Some(&auth),
        guide_layer: Some(&layer),
        private_control_rects: &[],
        is_revoked: &|| false,
    })
    .expect("visible stroke composes cleanly");
    assert_eq!(
        visible.metadata.layers.status,
        LayerInclusionStatus::Included
    );
    assert_eq!(visible.metadata.annotation_sequence, Some(9));
    assert_ne!(visible.bgra, clean);

    let masked = compose_scoped_frame(ComposeScopedFrameInput {
        source: ScopedFrameSource::Snapshot,
        purpose: ScopedFramePurpose::Presentation,
        timestamp_unix_ms: 1_735_000_000_901,
        sequence: 25,
        target: &target,
        capabilities: &caps,
        clean_bgra: &clean,
        frame_width: 16,
        frame_height: 12,
        authorization: Some(&auth),
        guide_layer: Some(&layer),
        private_control_rects: &[[4, 0, 1, 12]],
        is_revoked: &|| false,
    })
    .expect("fully masked stroke reports missing");
    assert_eq!(masked.metadata.layers.status, LayerInclusionStatus::Missing);
    assert_eq!(masked.metadata.annotation_sequence, None);
    assert_eq!(masked.bgra, clean);

    let mut transparent = layer;
    transparent.bgra.fill(0);
    let transparent_frame = compose_scoped_frame(ComposeScopedFrameInput {
        source: ScopedFrameSource::Snapshot,
        purpose: ScopedFramePurpose::Presentation,
        timestamp_unix_ms: 1_735_000_000_902,
        sequence: 26,
        target: &target,
        capabilities: &caps,
        clean_bgra: &clean,
        frame_width: 16,
        frame_height: 12,
        authorization: Some(&auth),
        guide_layer: Some(&transparent),
        private_control_rects: &[],
        is_revoked: &|| false,
    })
    .expect("fully transparent layer reports missing");
    assert_eq!(
        transparent_frame.metadata.layers.status,
        LayerInclusionStatus::Missing
    );
    assert_eq!(transparent_frame.metadata.annotation_sequence, None);
    assert_eq!(transparent_frame.bgra, clean);
}

#[rstest]
fn clip_desktop_rect_handles_i32_max_edges_without_overflow() {
    let mapping = FrameCoordinateMapping::new([i32::MAX - 10, 0, 10, 10], 10, 10, 96)
        .expect("valid mapping near i32::MAX");
    assert_eq!(
        mapping.clip_desktop_rect_to_target([i32::MAX - 5, 2, 10, 6]),
        Some([i32::MAX - 5, 2, 5, 6])
    );
}
