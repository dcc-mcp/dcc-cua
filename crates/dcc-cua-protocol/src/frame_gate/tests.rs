use rstest::rstest;

use super::*;

fn solid_bgra(width: u32, height: u32, bgra: [u8; 4]) -> Vec<u8> {
    let mut buf = vec![0u8; width as usize * height as usize * 4];
    for px in buf.as_chunks_mut::<4>().0 {
        px.copy_from_slice(&bgra);
    }
    buf
}

fn paint_rect(buf: &mut [u8], width: u32, rect: PixelRect, bgra: [u8; 4]) {
    for y in rect.y..rect.bottom() {
        for x in rect.x..rect.right() {
            let i = (y as usize * width as usize + x as usize) * 4;
            buf[i..i + 4].copy_from_slice(&bgra);
        }
    }
}

#[rstest]
fn frame_gate_detects_small_localized_edit_and_skips_identical_frames() {
    let mut gate = FrameGate::default();
    let (w, h) = (1280, 800);
    let mut frame = solid_bgra(w, h, [32, 32, 32, 255]);

    let first = gate.feed_bgra(&frame, w, h, w as usize * 4).unwrap();
    assert_eq!(first.changed_rect, PixelRect::new(0, 0, w, h));
    assert!(gate.feed_bgra(&frame, w, h, w as usize * 4).is_none());

    // Paint a small 16x16 edit (like a typed glyph or readout change).
    paint_rect(
        &mut frame,
        w,
        PixelRect::new(600, 300, 16, 16),
        [220, 220, 220, 255],
    );
    let diff = gate.feed_bgra(&frame, w, h, w as usize * 4).unwrap();
    // 1280 / 256 = 5 px cell width; cell centers at 602, 607, 612 hit [600..616) -> [600..615).
    assert!(diff.changed_rect.x <= 600);
    assert!(diff.changed_rect.right() >= 615);
    assert!(diff.changed_rect.y <= 300);
    assert!(diff.changed_rect.bottom() >= 315);
    assert!(diff.changed_area_ratio < 0.01);
    assert!(gate.feed_bgra(&frame, w, h, w as usize * 4).is_none());
}

#[rstest]
fn busy_region_suppressor_drops_repeated_banner_updates_but_passes_new_area() {
    let mut sup = BusyRegionSuppressor::new(DEFAULT_LUMA_THRESHOLD, BusyRegionConfig::default());
    let (w, h) = (1280, 800);
    let stride = w as usize * 4;
    let mut frame = solid_bgra(w, h, [40, 40, 40, 255]);

    assert!(matches!(
        sup.evaluate(&frame, w, h, stride, 0, false),
        FrameGateDecision::EmitFull { .. }
    ));
    assert_eq!(
        sup.evaluate(&frame, w, h, stride, 100, false),
        FrameGateDecision::SkipUnchanged
    );

    // First animation tick in bottom banner -> emitted (candidate hit 1).
    paint_rect(
        &mut frame,
        w,
        PixelRect::new(900, 740, 120, 40),
        [180, 180, 180, 255],
    );
    assert!(matches!(
        sup.evaluate(&frame, w, h, stride, 250, false),
        FrameGateDecision::EmitChanged { .. }
    ));

    // Second animation tick in the exact same banner -> suppressed as busy!
    paint_rect(
        &mut frame,
        w,
        PixelRect::new(900, 740, 120, 40),
        [90, 90, 90, 255],
    );
    assert!(matches!(
        sup.evaluate(&frame, w, h, stride, 500, false),
        FrameGateDecision::SuppressBusyRegion { .. }
    ));

    // Third animation tick, still suppressed before heartbeat.
    paint_rect(
        &mut frame,
        w,
        PixelRect::new(905, 742, 110, 36),
        [230, 230, 230, 255],
    );
    assert!(matches!(
        sup.evaluate(&frame, w, h, stride, 750, false),
        FrameGateDecision::SuppressBusyRegion { .. }
    ));

    // Change in a brand-new area (top-left viewport) -> immediately emitted!
    paint_rect(
        &mut frame,
        w,
        PixelRect::new(100, 100, 80, 80),
        [240, 200, 180, 255],
    );
    assert!(matches!(
        sup.evaluate(&frame, w, h, stride, 900, false),
        FrameGateDecision::EmitChanged { .. }
    ));
}

#[rstest]
fn crop_bgra_region_extracts_exact_padded_pixels() {
    let (w, h) = (32, 24);
    let mut frame = solid_bgra(w, h, [10, 20, 30, 255]);
    paint_rect(
        &mut frame,
        w,
        PixelRect::new(10, 8, 4, 4),
        [200, 150, 100, 255],
    );
    let (cropped, rect) =
        crop_bgra_region(&frame, w, h, w as usize * 4, PixelRect::new(10, 8, 4, 4), 2).unwrap();
    assert_eq!(rect, PixelRect::new(8, 6, 8, 8));
    assert_eq!(cropped.len(), 8 * 8 * 4);
    // Top-left padding pixel is background; (2, 2) inside crop is painted.
    assert_eq!(&cropped[0..4], &[10, 20, 30, 255]);
    let inner = (2 * 8 + 2) * 4;
    assert_eq!(&cropped[inner..inner + 4], &[200, 150, 100, 255]);
}
