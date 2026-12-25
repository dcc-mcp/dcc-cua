use rstest::rstest;

use super::*;

#[rstest]
#[case(false)]
#[case(true)]
fn passive_prepared_frame_never_becomes_actionable(#[case] actual_foreground: bool) {
    let proof = dcc_cua_showcase::PreparedCaptureFrameProvenance {
        preparation_id: [7; 16],
        actual_foreground,
        captured_at_ms: 42,
    };
    let error = require_actionable_native_frame(Some(&proof)).unwrap_err();
    assert_eq!(error.code, ComputerUseErrorCode::InvalidAction);
    let details = error.details.unwrap();
    assert_eq!(details.input_sent, Some(ComputerUseInputState::NotSent));
    assert_eq!(details.action_attempted, Some(false));
    assert_eq!(details.automatic_rebind, Some(false));
}

#[rstest]
fn ordinary_frame_has_no_passive_preparation_authority() {
    assert!(require_actionable_native_frame(None).is_ok());
}

#[rstest]
fn crop_png_region_extracts_exact_subimage_pixels() {
    let mut source = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut source, 4, 4);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header().unwrap();
        let mut data = Vec::with_capacity(4 * 4 * 4);
        for y in 0u8..4 {
            for x in 0u8..4 {
                data.extend_from_slice(&[x * 40, y * 40, 100, 255]);
            }
        }
        writer.write_image_data(&data).unwrap();
    }
    let (cropped, w, h) = crop_png_region(&source, 1.0, 2.0, 3.0, 4.0).unwrap();
    assert_eq!((w, h), (2, 2));
    let decoder = png::Decoder::new(std::io::Cursor::new(&cropped));
    let mut reader = decoder.read_info().unwrap();
    let mut out = vec![0; reader.output_buffer_size()];
    let info = reader.next_frame(&mut out).unwrap();
    assert_eq!((info.width, info.height), (2, 2));
    assert_eq!(&out[..4], &[40, 80, 100, 255]);
    assert_eq!(&out[4..8], &[80, 80, 100, 255]);
    assert_eq!(&out[8..12], &[40, 120, 100, 255]);
    assert_eq!(&out[12..16], &[80, 120, 100, 255]);
}

#[rstest]
fn validate_zoom_request_rejects_semantic_observation_without_pixels() {
    let observation = ComputerUseObservation {
        observation_id: "semantic-obs-1".into(),
        window_handle: 77,
        process_id: 42,
        window_title: "test".into(),
        width: 800,
        height: 600,
        source_rect: [0, 0, 800, 600],
        capture_backend: "cua-driver-sdk".into(),
        capture_provenance: json!({"pixels_captured": false}),
        session_id: "session-1".into(),
    };
    let request = ComputerUseZoomRequest {
        observation_id: "semantic-obs-1".into(),
        x1: 0.0,
        y1: 0.0,
        x2: 10.0,
        y2: 10.0,
    };
    let error = validate_zoom_request(&request, &observation).unwrap_err();
    assert_eq!(error.code, ComputerUseErrorCode::StaleObservation);
    assert!(error.message.contains("pixel screenshot"));
}

#[cfg(any(not(windows), feature = "test-support"))]
#[rstest]
#[tokio::test]
async fn zoom_rejects_stale_cached_png_from_previous_observation() {
    let (mut session, _) = crate::runtime::session::tests::counting_session();
    #[cfg(all(windows, feature = "test-support"))]
    {
        session.synthetic_test_session = true;
    }
    session.last_upstream_session_refresh = Some(Instant::now());
    session.latest_target_frame_png = Some(("older-obs".into(), vec![0x89, b'P', b'N', b'G']));
    let obs = session.observation.as_ref().unwrap().clone();
    assert_ne!(obs.observation_id, "older-obs");
    let request = ComputerUseZoomRequest {
        observation_id: obs.observation_id,
        x1: 0.0,
        y1: 0.0,
        x2: 10.0,
        y2: 10.0,
    };
    let error = session.zoom(&request).await.unwrap_err();
    assert_eq!(error.code, ComputerUseErrorCode::StaleObservation);
    assert!(error.message.contains("no cached screenshot image"));
}
