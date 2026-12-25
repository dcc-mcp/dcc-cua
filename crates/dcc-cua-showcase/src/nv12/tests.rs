use rstest::rstest;

use super::*;

#[rstest]
#[case(Nv12ColorMatrix::Bt601)]
#[case(Nv12ColorMatrix::Bt709)]
fn nv12_converter_encodes_black_white_and_primary_colors(#[case] matrix: Nv12ColorMatrix) {
    let mut conv = Nv12FrameConverter::new(4, 2, matrix).expect("even dimensions");
    // Left 2x2 = pure white (BGRA 255,255,255,255), Right 2x2 = pure red (0,0,255,255).
    let row = [
        255, 255, 255, 255, 255, 255, 255, 255, 0, 0, 255, 255, 0, 0, 255, 255,
    ];
    let mut bgra = Vec::with_capacity(row.len() * 2);
    bgra.extend_from_slice(&row);
    bgra.extend_from_slice(&row);

    let view = conv.convert(&bgra, (4, 2)).expect("valid bgra");
    assert_eq!(view.y_plane.len(), 8);
    assert_eq!(view.uv_plane.len(), 4);
    assert_eq!(view.raw.len(), 12);
    // White pixels have studio max luma ~235 and neutral chroma 128.
    assert!((234..=236).contains(&view.y_plane[0]));
    assert!((127..=129).contains(&view.uv_plane[0]));
    assert!((127..=129).contains(&view.uv_plane[1]));
    // Pure red has high V (>220) and low U (<105).
    assert!(view.uv_plane[2] < 105);
    assert!(view.uv_plane[3] > 220);
}

#[rstest]
fn nv12_converter_rejects_odd_or_mismatched_dimensions() {
    assert!(Nv12FrameConverter::new(3, 2, Nv12ColorMatrix::Bt709).is_err());
    assert!(Nv12FrameConverter::new(0, 4, Nv12ColorMatrix::Bt709).is_err());
    let mut conv = Nv12FrameConverter::new(4, 4, Nv12ColorMatrix::Bt601).unwrap();
    assert!(conv.convert(&[0_u8; 10], (2, 2)).is_err());
}

#[rstest]
fn nv12_converter_scales_and_reuses_buffer_across_frames() {
    let mut conv = Nv12FrameConverter::new(4, 4, Nv12ColorMatrix::Bt709).unwrap();
    let frame1 = vec![0_u8; 8 * 8 * 4];
    let ptr1 = {
        let view = conv.convert(&frame1, (8, 8)).unwrap();
        assert_eq!(view.y_plane[0], 16);
        view.raw.as_ptr()
    };
    let frame2 = vec![255_u8; 8 * 8 * 4];
    let view2 = conv.convert(&frame2, (8, 8)).unwrap();
    assert_eq!(view2.raw.as_ptr(), ptr1);
    assert_eq!(view2.y_plane[0], 235);
}
