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

#[rstest]
#[case(Nv12ColorMatrix::Bt601)]
#[case(Nv12ColorMatrix::Bt709)]
fn parallel_unscaled_and_scaled_match_single_band_byte_for_byte(#[case] matrix: Nv12ColorMatrix) {
    let (w, h) = (1024, 514);
    let mut bgra = Vec::with_capacity(w * h * 4);
    for y in 0..h {
        for x in 0..w {
            bgra.push(((x * 3 + y * 5) & 0xff) as u8);
            bgra.push(((x * 7 + y * 11) & 0xff) as u8);
            bgra.push(((x * 13 + y * 17) & 0xff) as u8);
            bgra.push(255);
        }
    }
    let (pixels, tail) = bgra.as_chunks::<4>();
    assert!(tail.is_empty());

    let columns: Vec<usize> = (0..w).collect();
    let mut ref_luma = vec![0u8; w * h];
    let mut ref_uv = vec![0u8; w * h / 2];
    convert_scaled_band(
        pixels,
        &mut ref_luma,
        &mut ref_uv,
        &columns,
        w,
        h,
        w,
        h,
        0,
        h / 2,
        matrix,
    );

    let mut par_luma = vec![0u8; w * h];
    let mut par_uv = vec![0u8; w * h / 2];
    convert_unscaled_parallel(pixels, &mut par_luma, &mut par_uv, w, h, 4, matrix);

    assert_eq!(par_luma, ref_luma);
    assert_eq!(par_uv, ref_uv);

    let mut par_scaled_luma = vec![0u8; w * h];
    let mut par_scaled_uv = vec![0u8; w * h / 2];
    convert_scaled_parallel(
        pixels,
        &mut par_scaled_luma,
        &mut par_scaled_uv,
        &columns,
        w,
        h,
        w,
        h,
        4,
        matrix,
    );
    assert_eq!(par_scaled_luma, ref_luma);
    assert_eq!(par_scaled_uv, ref_uv);
}

#[rstest]
fn nv12_1080p_unscaled_before_after_p50_p95() {
    use std::time::Instant;

    let (w, h) = (1920, 1080);
    let mut bgra = Vec::with_capacity(w * h * 4);
    for y in 0..h {
        for x in 0..w {
            bgra.push(((x * 3 + y * 5) & 0xff) as u8);
            bgra.push(((x * 7 + y * 11) & 0xff) as u8);
            bgra.push(((x * 13 + y * 17) & 0xff) as u8);
            bgra.push(255);
        }
    }
    let (pixels, tail) = bgra.as_chunks::<4>();
    assert!(tail.is_empty());

    let columns: Vec<usize> = (0..w).collect();
    let mut luma = vec![0u8; w * h];
    let mut uv = vec![0u8; w * h / 2];
    let matrix = Nv12ColorMatrix::Bt709;
    let runs = 20;

    let mut before_us = Vec::with_capacity(runs);
    for _ in 0..runs {
        let start = Instant::now();
        convert_scaled_band(
            pixels,
            &mut luma,
            &mut uv,
            &columns,
            w,
            h,
            w,
            h,
            0,
            h / 2,
            matrix,
        );
        before_us.push(start.elapsed().as_micros());
    }
    before_us.sort_unstable();

    let mut after_us = Vec::with_capacity(runs);
    for _ in 0..runs {
        let start = Instant::now();
        convert_unscaled_parallel(pixels, &mut luma, &mut uv, w, h, 4, matrix);
        after_us.push(start.elapsed().as_micros());
    }
    after_us.sort_unstable();

    eprintln!(
        "nv12 1080p unscaled (n={runs}): before p50={}us p95={}us | after p50={}us p95={}us",
        before_us[runs / 2],
        before_us[(runs * 95) / 100],
        after_us[runs / 2],
        after_us[(runs * 95) / 100],
    );
}
