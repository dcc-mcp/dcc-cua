use rstest::rstest;

use super::{compose_scoped_presentation_png, stable_target_generation};
use dcc_cua_protocol::scoped_frame::{
    GuideAnnotationFrame, GuideLayerAuthorization, LayerInclusionStatus, ScopedCaptureCapabilities,
    ScopedFramePurpose, ScopedFrameSnapshotRequest, ScopedFrameSource, ScopedTargetSnapshot,
};

fn solid_png(width: u32, height: u32, rgba: [u8; 4]) -> Vec<u8> {
    let mut data = Vec::with_capacity((width * height * 4) as usize);
    for _ in 0..(width * height) {
        data.extend_from_slice(&rgba);
    }
    let mut out = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut out, width, height);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header().expect("png header");
        writer.write_image_data(&data).expect("png data");
    }
    out
}

#[rstest]
fn scoped_rgba_conversion_round_trips_color_alpha_and_rejects_partial_pixels() {
    let source = solid_png(3, 1, [203, 41, 17, 92]);
    let (bgra, w, h) = super::decode_png_bgra(&source).unwrap();
    assert_eq!(bgra, [17, 41, 203, 92].repeat(3));
    let encoded = super::encode_bgra_png(bgra, w, h).unwrap();
    let mut reader = png::Decoder::new(std::io::Cursor::new(encoded))
        .read_info()
        .unwrap();
    let mut pixels = vec![0; reader.output_buffer_size()];
    reader.next_frame(&mut pixels).unwrap();
    assert_eq!(pixels, [203, 41, 17, 92].repeat(3));
    assert!(super::swap_red_blue(&mut [0; 7]).is_err());
}

#[rstest]
fn stable_target_generation_stays_constant_until_geometry_or_dpi_changes() {
    let pid = 90_001;
    let hwnd = 0xCAFE_BABE;
    let bounds = [100, 120, 800, 450];
    let g1 = stable_target_generation(pid, hwnd, bounds, 192);
    let g2 = stable_target_generation(pid, hwnd, bounds, 192);
    assert!(g1 > 0);
    assert_eq!(g1, g2);

    let g_resized = stable_target_generation(pid, hwnd, [100, 120, 900, 450], 192);
    assert_ne!(g_resized, g1);

    // Returning to the previous size must still yield a fresh generation.
    let g_reverted = stable_target_generation(pid, hwnd, bounds, 192);
    assert_ne!(g_reverted, g1);
    assert_ne!(g_reverted, g_resized);

    let g_dpi = stable_target_generation(pid, hwnd, bounds, 144);
    assert_ne!(g_dpi, g_reverted);

    assert_eq!(stable_target_generation(0, hwnd, bounds, 192), 0);
}

#[rstest]
fn compose_scoped_presentation_png_keeps_clean_png_unless_guide_visible() {
    let clean_png = solid_png(8, 8, [30, 30, 30, 255]);
    let target = ScopedTargetSnapshot {
        process_id: 90_002,
        window_handle: 0x1111,
        generation: stable_target_generation(90_002, 0x1111, [0, 0, 8, 8], 96),
        bounds: [0, 0, 8, 8],
        dpi: 96,
    };
    let caps = ScopedCaptureCapabilities::with_guide_composition(true);
    let auth = GuideLayerAuthorization {
        grant_id: "grant-1".into(),
        layer_id: "layer-1".into(),
        target_process_id: target.process_id,
        target_window_handle: target.window_handle,
        target_generation: target.generation,
        expected_bounds: target.bounds,
        expected_dpi: target.dpi,
        revoked: false,
    };

    let mut guide_bgra = vec![0u8; 8 * 8 * 4];
    for y in 0..4usize {
        let idx = (y * 8 + 2) * 4;
        guide_bgra[idx] = 0;
        guide_bgra[idx + 1] = 255;
        guide_bgra[idx + 2] = 0;
        guide_bgra[idx + 3] = 255;
    }
    let layer = GuideAnnotationFrame {
        layer_id: auth.layer_id.clone(),
        target_process_id: target.process_id,
        target_window_handle: target.window_handle,
        target_generation: target.generation,
        desktop_bounds: target.bounds,
        width: 8,
        height: 8,
        animation_sequence: 7,
        bgra: guide_bgra,
    };

    let (included_png, included_meta) = compose_scoped_presentation_png(
        &clean_png,
        ScopedFrameSource::Snapshot,
        1_735_000_001_000,
        1,
        &target,
        &caps,
        &ScopedFrameSnapshotRequest {
            purpose: ScopedFramePurpose::Presentation,
            authorization: Some(auth.clone()),
            guide_layer: Some(layer.clone()),
            private_control_rects: vec![],
            revoked: false,
        },
    )
    .expect("visible presentation composes");
    assert_eq!(included_meta.layers.status, LayerInclusionStatus::Included);
    assert_eq!(included_meta.annotation_sequence, Some(7));
    assert_ne!(included_png, clean_png);

    let (masked_png, masked_meta) = compose_scoped_presentation_png(
        &clean_png,
        ScopedFrameSource::Snapshot,
        1_735_000_001_001,
        2,
        &target,
        &caps,
        &ScopedFrameSnapshotRequest {
            purpose: ScopedFramePurpose::Presentation,
            authorization: Some(auth),
            guide_layer: Some(layer),
            private_control_rects: vec![[2, 0, 1, 4]],
            revoked: false,
        },
    )
    .expect("masked presentation returns clean png");
    assert_eq!(masked_meta.layers.status, LayerInclusionStatus::Missing);
    assert_eq!(masked_meta.annotation_sequence, None);
    assert_eq!(masked_png, clean_png);
}
