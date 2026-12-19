use rstest::rstest;

use super::*;

#[rstest]
fn diagnostics_describe_raw_bytes_and_decoded_png_without_alpha_normalization() {
    let bgra = [3, 2, 1, 141, 83, 42, 7, 0, 17, 122, 138, 255];
    let encoded = prepare_exact_frame(
        &bgra,
        3,
        1,
        true,
        Duration::from_micros(17),
        FramePurpose::Publication,
    )
    .unwrap();
    let diagnostics = encoded.diagnostics.unwrap();
    assert_eq!(
        encoded.frame_digest,
        Some(dcc_cua_protocol::visual_servo::bgra_rgb_digest(&bgra))
    );
    let decoder = png::Decoder::new(encoded.data.as_slice());
    let mut reader = decoder.read_info().unwrap();
    let mut rgba = vec![0; reader.output_buffer_size()];
    let info = reader.next_frame(&mut rgba).unwrap();
    rgba.truncate(info.buffer_size());
    assert_eq!(rgba, [1, 2, 3, 141, 7, 42, 83, 0, 138, 122, 17, 255]);
    assert_eq!(
        diagnostics.raw_bgra_sha256,
        format!("{:x}", Sha256::digest(bgra))
    );
    assert_eq!(
        diagnostics.canonical_rgba_sha256,
        format!("{:x}", Sha256::digest(&rgba))
    );
    assert_ne!(
        diagnostics.raw_bgra_sha256,
        diagnostics.canonical_rgba_sha256
    );
    assert_eq!(diagnostics.capture_to_raw_elapsed_micros, 17);
    assert!(diagnostics.png_encoded);
    let serialized = serde_json::to_value(&diagnostics).unwrap();
    assert_eq!(serialized["capture_to_raw_elapsed_micros"], 17);
    assert!(serialized.get("raw_readback_elapsed_micros").is_none());
    for (channel, histogram) in diagnostics.bgra_channel_histograms.iter().enumerate() {
        assert_eq!(histogram.len(), 256);
        assert_eq!(histogram.iter().sum::<u64>(), 3);
        for pixel in bgra.as_chunks::<4>().0 {
            assert_eq!(histogram[usize::from(pixel[channel])], 1);
        }
    }
}

#[rstest]
fn opt_in_does_not_change_png_bytes_and_default_omits_summaries() {
    let bgra = [83, 42, 7, 255, 17, 122, 138, 255];
    let default = prepare_exact_frame(
        &bgra,
        2,
        1,
        false,
        Duration::ZERO,
        FramePurpose::Publication,
    )
    .unwrap();
    let diagnostic =
        prepare_exact_frame(&bgra, 2, 1, true, Duration::ZERO, FramePurpose::Publication).unwrap();
    assert!(default.diagnostics.is_none());
    assert_eq!(default.data, diagnostic.data);
}

#[rstest]
fn incomplete_or_empty_frames_fail_without_a_diagnostic_summary() {
    for (data, width, height) in [
        (&[1_u8, 2, 3][..], 1, 1),
        (&[][..], 0, 1),
        (&[][..], u32::MAX, u32::MAX),
    ] {
        for purpose in [FramePurpose::Validation, FramePurpose::Publication] {
            for diagnostics in [false, true] {
                assert!(
                    prepare_exact_frame(data, width, height, diagnostics, Duration::ZERO, purpose)
                        .is_err()
                );
            }
        }
    }
}

#[rstest]
#[case(false)]
#[case(true)]
fn validation_frame_retains_raw_evidence_without_encoding_an_unused_png(#[case] diagnostics: bool) {
    let bgra = [83, 42, 7, 255, 17, 122, 138, 0];
    let first = prepare_exact_frame(
        &bgra,
        2,
        1,
        diagnostics,
        Duration::ZERO,
        FramePurpose::Validation,
    )
    .unwrap();
    let last = prepare_exact_frame(
        &bgra,
        2,
        1,
        diagnostics,
        Duration::ZERO,
        FramePurpose::Publication,
    )
    .unwrap();
    assert!(first.data.is_empty());
    assert_eq!(first.frame_digest, None);
    assert_eq!(
        last.frame_digest,
        Some(dcc_cua_protocol::visual_servo::bgra_rgb_digest(&bgra))
    );
    assert_eq!(last.data, encode_bgra_to_png(&bgra, 2, 1).unwrap());
    if diagnostics {
        let first = first.diagnostics.unwrap();
        let last = last.diagnostics.unwrap();
        assert!(!first.png_encoded);
        assert_eq!(first.png_encode_elapsed_micros, 0);
        assert_eq!(first.raw_bgra_sha256, last.raw_bgra_sha256);
        assert_eq!(first.canonical_rgba_sha256, last.canonical_rgba_sha256);
        assert_eq!(first.bgra_channel_histograms, last.bgra_channel_histograms);
    } else {
        assert!(first.diagnostics.is_none());
    }
}

#[rstest]
fn validation_requires_rgb_variation_even_when_only_the_last_pixel_differs() {
    let mut bgra = [10, 20, 30, 255].repeat(4096);
    let end = bgra.len();
    bgra[end - 1] = 0;
    let validate = |bytes: &[u8]| {
        prepare_exact_visible_frame(
            bytes,
            64,
            64,
            true,
            false,
            Duration::ZERO,
            FramePurpose::Validation,
        )
    };
    let Err(error) = validate(&bgra) else {
        panic!("alpha cannot prove content");
    };
    assert_eq!(error.code, ComputerUseErrorCode::BlankCapture);
    assert!(matches!(
        error.details.unwrap().frame_quality,
        Some(FrameAssessment::BlankCapture {
            attempted_mode: CaptureMode::RedactedDesktopCrop,
            ..
        })
    ));
    for channel in 0..3 {
        bgra[end - 4 + channel] ^= 1;
        assert!(validate(&bgra).is_ok());
        bgra[end - 4 + channel] ^= 1;
    }
}

#[rstest]
fn early_rgb_difference_cannot_bypass_the_transport_ceiling() {
    let bytes = dcc_cua_protocol::MAX_BINARY_FRAME_BYTES + 4;
    let mut bgra = vec![0; bytes];
    bgra[4] = 1;
    let result = prepare_exact_frame(
        &bgra,
        (bytes / 4) as u32,
        1,
        false,
        Duration::ZERO,
        FramePurpose::Validation,
    );
    let Err(error) = result else {
        panic!("oversized nonuniform frame passed validation");
    };
    assert_eq!(error.code, ComputerUseErrorCode::CaptureFailed);
}

#[rstest]
fn large_redacted_publication_preserves_every_byte_and_the_rgb_digest() {
    let mut bgra = [1, 2, 3, 4].repeat(1024 * 1024);
    bgra[4..8].copy_from_slice(&[0, 0, 0, 255]);
    bgra.last_chunk_mut::<4>()
        .unwrap()
        .copy_from_slice(&[7, 8, 9, 0]);
    let frame = prepare_exact_visible_frame(
        &bgra,
        1024,
        1024,
        true,
        false,
        Duration::ZERO,
        FramePurpose::Publication,
    )
    .unwrap();
    assert_eq!(
        frame.frame_digest,
        Some(dcc_cua_protocol::visual_servo::bgra_rgb_digest(&bgra))
    );
    let mut reader = png::Decoder::new(frame.data.as_slice())
        .read_info()
        .unwrap();
    let mut rgba = vec![0; reader.output_buffer_size()];
    let info = reader.next_frame(&mut rgba).unwrap();
    assert_eq!((info.width, info.height), (1024, 1024));
    for pixel in bgra.as_chunks_mut::<4>().0 {
        pixel.swap(0, 2);
    }
    assert_eq!(rgba, bgra);
}

#[rstest]
#[case(1841)]
#[case(1842)]
#[case(1843)]
fn exact_png_preserves_partial_blocks_and_diagnostic_hashes(#[case] width: usize) {
    let height = 67;
    let row: Vec<u8> = (0..width)
        .flat_map(|x| [x as u8, (x >> 2) as u8, !x as u8, (x * 7) as u8])
        .collect();
    let mut bgra = row.repeat(height);
    for (y, line) in bgra.chunks_exact_mut(row.len()).enumerate().skip(1) {
        if y % 3 == 0 {
            continue;
        }
        // A redaction straddles a block boundary. Another block differs only
        // in its high byte, and the final partial pixel group changes too.
        line[63 * 4..65 * 4].copy_from_slice(&[0, 0, 0, 255, 0, 0, 0, 255]);
        line[129 * 4 + 3] ^= y as u8;
        line[row.len() - 4] ^= y as u8;
    }

    for sequence in 0_u8..2 {
        bgra[2] ^= sequence;
        let frame = prepare_exact_visible_frame(
            &bgra,
            width as u32,
            height as u32,
            true,
            true,
            Duration::from_micros(17),
            FramePurpose::Publication,
        )
        .unwrap();
        let mut reader = png::Decoder::new(frame.data.as_slice())
            .read_info()
            .unwrap();
        let mut decoded = vec![0; reader.output_buffer_size()];
        let info = reader.next_frame(&mut decoded).unwrap();
        assert_eq!((info.width, info.height), (width as u32, height as u32));
        assert_eq!(info.color_type, png::ColorType::Rgba);
        assert_eq!(info.bit_depth, png::BitDepth::Eight);
        let mut expected = bgra.clone();
        for pixel in expected.as_chunks_mut::<4>().0 {
            pixel.swap(0, 2);
        }
        assert_eq!(decoded, expected);
        let diagnostics = frame.diagnostics.unwrap();
        assert!(diagnostics.png_encoded);
        assert_eq!(diagnostics.capture_to_raw_elapsed_micros, 17);
        assert_eq!(
            diagnostics.raw_bgra_sha256,
            format!("{:x}", Sha256::digest(&bgra))
        );
        assert_eq!(
            diagnostics.canonical_rgba_sha256,
            format!("{:x}", Sha256::digest(&expected))
        );
        for (channel, histogram) in diagnostics.bgra_channel_histograms.iter().enumerate() {
            let mut counts = vec![0_u64; 256];
            for &byte in bgra.iter().skip(channel).step_by(4) {
                counts[usize::from(byte)] += 1;
            }
            assert_eq!(*histogram, counts);
        }
    }
}

#[rstest]
#[ignore = "manual CPU encoding benchmark; does not measure native capture or transport"]
fn snapshot_encoding_latency() {
    for (width, height, panels) in [
        (1280_u32, 720_u32, false),
        (1841, 1361, false),
        (1841, 1361, true),
        (3120, 1984, false),
    ] {
        let mut seed = 0x6d2b79f5_u32;
        let mut bgra: Vec<u8> = (0..width as usize * height as usize * 4)
            .map(|_| {
                seed ^= seed << 13;
                seed ^= seed >> 17;
                seed ^= seed << 5;
                seed as u8
            })
            .collect();
        if panels {
            // Synthetic opaque viewport with static side panels and a noisy center.
            for row in bgra.chunks_exact_mut(width as usize * 4) {
                for (x, pixel) in row.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                    if !(400..1441).contains(&x) {
                        pixel.fill((x / 32) as u8);
                    }
                    pixel[3] = 255;
                }
            }
        }
        let mut samples = Vec::new();
        let mut png_bytes = 0;
        for _ in 0..8 {
            let started = Instant::now();
            let first = prepare_exact_frame(
                &bgra,
                width,
                height,
                false,
                Duration::ZERO,
                FramePurpose::Validation,
            )
            .unwrap();
            let last = prepare_exact_frame(
                &bgra,
                width,
                height,
                false,
                Duration::ZERO,
                FramePurpose::Publication,
            )
            .unwrap();
            std::hint::black_box((&first, &last));
            samples.push(started.elapsed().as_micros());
            png_bytes = last.data.len();
        }
        samples.sort_unstable();
        println!(
            "snapshot_encoding width={width} height={height} panels={panels} png_bytes={png_bytes} samples=8 p50_us={} p95_us={}",
            samples[4], samples[7]
        );
    }
}

#[rstest]
#[case(CaptureMode::WindowContent, [0, 0, 0, 255])]
#[case(CaptureMode::VisibleDesktopCrop, [255, 255, 255, 255])]
#[case(CaptureMode::RedactedDesktopCrop, [12, 34, 56, 255])]
#[case(CaptureMode::InProcessQt, [240, 240, 240, 255])]
fn uniform_bgra_frames_fail_with_blank_capture_and_preserve_stats(
    #[case] mode: CaptureMode,
    #[case] pixel: [u8; 4],
) {
    let mut bgra = pixel.repeat(12);
    // Varying only the BI_RGB high/alpha byte must still count as blank RGB.
    bgra[3] = 0;
    bgra[7] = 128;
    let error = match prepare_exact_frame_with_mode(
        mode,
        &bgra,
        4,
        3,
        false,
        Duration::ZERO,
        FramePurpose::Publication,
    ) {
        Ok(_) => panic!("uniform BGRA frame must fail with BlankCapture"),
        Err(error) => error,
    };
    assert_eq!(error.code, ComputerUseErrorCode::BlankCapture);
    let details = error
        .details
        .expect("blank capture details must be attached");
    assert_eq!(details.action_attempted, Some(false));
    assert_eq!(details.input_sent, Some(ComputerUseInputState::NotSent));
    let Some(FrameAssessment::BlankCapture {
        attempted_mode,
        statistics,
    }) = details.frame_quality
    else {
        panic!("expected FrameAssessment::BlankCapture in details");
    };
    assert_eq!(attempted_mode, mode);
    assert!(statistics.uniform_rgb);
    assert_eq!(statistics.width, 4);
    assert_eq!(statistics.height, 3);
    assert_eq!(statistics.pixel_count, 12);
    assert_eq!(statistics.stddev_rgb_milli, [0, 0, 0]);
}

#[rstest]
fn sparse_non_uniform_bgra_frame_passes_quality_gate() {
    let mut bgra = [255_u8; 32 * 32 * 4];
    bgra[0] = 250;
    let encoded = prepare_exact_frame_with_mode(
        CaptureMode::InProcessQt,
        &bgra,
        32,
        32,
        false,
        Duration::ZERO,
        FramePurpose::Publication,
    )
    .expect("sparse non-uniform frame should pass frame quality gate");
    assert!(!encoded.data.is_empty());
}
