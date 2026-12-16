use super::*;
use dcc_cua_protocol::recording_audio::ProcessAudioTarget;
use rstest::rstest;
use std::io::Cursor;

fn grant() -> ProcessAudioGrant {
    ProcessAudioGrant {
        target: ProcessAudioTarget {
            process_id: 42,
            process_creation_time_100ns: 123,
            window_handle: 7,
            window_thread_id: 9,
            window_class_hash: 11,
        },
        max_duration_ms: 1000,
        max_output_bytes: 2_000_000,
    }
}

#[rstest]
fn audio_output_budget_covers_headers_seek_patches_and_audio_payload() {
    let mut out = BoundedRecordingOutput::new(Cursor::new(Vec::<u8>::new()), 16).unwrap();
    out.write_all(&[1; 16]).unwrap();
    out.seek(SeekFrom::Start(0)).unwrap();
    out.write_all(&[2; 4]).unwrap();
    assert_eq!(out.length(), 16);
    assert!(out.seek(SeekFrom::End(1)).is_err());
    out.seek(SeekFrom::End(0)).unwrap();
    assert!(out.write_all(&[3]).is_err());
    assert_eq!(out.into_inner().into_inner().len(), 16);
}

#[rstest]
fn audio_track_refuses_overlapping_or_unbounded_pcm_before_growth() {
    let mut b = AacTrackBuffer::new(grant()).unwrap();
    b.push(100_000, &[1; 960]).unwrap();
    assert_eq!(b.push(90_000, &[1; 960]), Err(AudioLifecycleError::Packet));
    assert_eq!(
        b.push(u64::MAX, &[1; 960]),
        Err(AudioLifecycleError::Budget)
    );
    // A packet that begins before the admitted duration but crosses its
    // boundary ends capture normally so the shared video track can finalize.
    assert_eq!(
        b.push(999_000, &[1; 960]),
        Err(AudioLifecycleError::DurationExhausted)
    );
}

#[rstest]
#[case(true)]
#[case(false)]
fn generated_mp4_contains_decodable_aac_and_existing_h264_tracks(#[case] has_audio: bool) {
    // All pixels and samples are generated locally; no capture or audio device.
    let mut encoder = crate::Encoder::with_api_config(
        crate::OpenH264API::from_source(),
        crate::EncoderConfig::new(),
    )
    .unwrap();
    let frame = crate::LiveObservationFrame::new(
        1,
        vec![80; 16 * 16 * 4],
        16,
        16,
        std::time::Instant::now(),
    );
    let stream = crate::encode_frame(
        &mut encoder,
        &mut crate::FrameConverter::new(16, 16),
        &frame,
    )
    .unwrap();
    let (sps, pps) = crate::parameter_sets(&stream).unwrap();
    let video = crate::avcc_sample(&stream).unwrap();
    let output =
        BoundedRecordingOutput::new(Cursor::new(Vec::new()), grant().max_output_bytes).unwrap();
    let mut writer = Mp4Writer::write_start(
        output,
        &mp4::Mp4Config {
            major_brand: "isom".parse().unwrap(),
            minor_version: 512,
            compatible_brands: vec!["isom".parse().unwrap(), "avc1".parse().unwrap()],
            timescale: 1000,
        },
    )
    .unwrap();
    writer
        .add_track(
            &mp4::AvcConfig {
                width: 16,
                height: 16,
                seq_param_set: sps,
                pic_param_set: pps,
            }
            .into(),
        )
        .unwrap();
    writer
        .write_sample(
            1,
            &Mp4Sample {
                start_time: 0,
                duration: 300,
                rendering_offset: 0,
                is_sync: true,
                bytes: video.into(),
            },
        )
        .unwrap();
    let mut audio = AacTrackBuffer::new(grant()).unwrap();
    for block in 0..if has_audio { 20 } else { 0 } {
        let samples: Vec<i16> = (0..480)
            .flat_map(|i| {
                let t = (block * 480 + i) as f32 / 48000.0;
                let v = (0.3 * (2.0 * std::f32::consts::PI * 1000.0 * t).sin() * 32767.0) as i16;
                [v, v]
            })
            .collect();
        audio.push(50_000 + block * 10_000, &samples).unwrap();
    }
    let receipt = audio.append_after_single_video_track(&mut writer).unwrap();
    if !has_audio {
        assert_eq!(
            serde_json::to_value(&receipt).unwrap()["track_id"],
            serde_json::Value::Null
        );
        assert_eq!(receipt.input_frames, 0);
        assert_eq!(receipt.encoded_samples, 0);
        assert_eq!(receipt.encoded_bytes, 0);
        assert_eq!(receipt.captured_input_frames, 0);
        assert_eq!(receipt.generated_timeline_gap_frames, 0);
        assert_eq!(receipt.codec_priming_samples, 0);
        writer.write_end().unwrap();
        let data = writer.into_writer().into_inner().into_inner();
        let reader = mp4::Mp4Reader::read_header(Cursor::new(&data), data.len() as u64).unwrap();
        assert_eq!(reader.tracks().len(), 1);
        assert_eq!(reader.sample_count(1).unwrap(), 1);
        return;
    }
    assert!(receipt.nonzero_input_samples > 0);
    assert_eq!(receipt.captured_input_frames, 9600);
    assert_eq!(receipt.generated_timeline_gap_frames, 2400);
    assert_eq!(receipt.timeline_gap_count, 1);
    assert!(receipt.timeline_gap_examples[0].before_first_packet);
    writer.write_end().unwrap();
    let data = writer.into_writer().into_inner().into_inner();
    let mut reader =
        mp4::Mp4Reader::read_header(Cursor::new(data.clone()), data.len() as u64).unwrap();
    assert_eq!(reader.tracks().len(), 2);
    assert_eq!(
        reader.tracks()[&1].media_type().unwrap(),
        mp4::MediaType::H264
    );
    assert_eq!(
        reader.tracks()[&2].media_type().unwrap(),
        mp4::MediaType::AAC
    );
    assert_eq!(reader.tracks()[&2].timescale(), 48000);
    let mut decoder =
        rusty_aac::AacDecoder::with_config_bytes(&rusty_aac::audio_specific_config_bytes(48000, 2))
            .unwrap();
    let mut decoded = Vec::new();
    for n in 1..=reader.sample_count(2).unwrap() {
        let packet = reader.read_sample(2, n).unwrap().unwrap();
        let pcm = decoder.decode(&packet.bytes, None).unwrap();
        decoded.extend(pcm.samples);
    }
    let energy: f64 =
        decoded.iter().map(|x| f64::from(*x).powi(2)).sum::<f64>() / decoded.len() as f64;
    assert!(energy > 0.001, "encoded track decoded to silence: {energy}");
    let duration_ms = receipt.encoded_samples * 1000 / 48000;
    assert!(
        (250..=300).contains(&duration_ms),
        "audio timeline drifted: {duration_ms}"
    );
    let path =
        std::env::temp_dir().join(format!("dcc-cua-synthetic-av-{}.mp4", uuid::Uuid::new_v4()));
    std::fs::write(&path, &data).unwrap();
    println!(
        "synthetic_av_fixture={} bytes={} audio_duration_ms={} decoded_energy={} native_capture=false",
        path.display(),
        data.len(),
        duration_ms,
        energy
    );
}

#[rstest]
fn worker_accepted_timestamp_quantization_reaches_the_mux_without_dropping_pcm() {
    let mut buffer = AacTrackBuffer::new(grant()).unwrap();
    buffer.push(100_000, &[1; 960]).unwrap();
    // Worker accepts 99_792 100ns units between 480-frame packets. The
    // microsecond conversion loses another fractional microsecond.
    buffer.push(109_979, &[2; 960]).unwrap();
    buffer.push(119_958, &[3; 960]).unwrap();
    assert_eq!(buffer.captured_frames, 1440);
    assert_eq!(buffer.gap_frames, 4800);
    assert_eq!(buffer.samples.len() / 2, 6240);
    assert_eq!(&buffer.samples[10_560..11_520], &[2; 960]);
    assert_eq!(&buffer.samples[11_520..], &[3; 960]);
    let mut beyond_tolerance = AacTrackBuffer::new(grant()).unwrap();
    beyond_tolerance.push(100_000, &[1; 960]).unwrap();
    assert_eq!(
        beyond_tolerance.push(109_978, &[2; 960]),
        Err(AudioLifecycleError::Packet)
    );
}

#[rstest]
fn packet_crossing_aac_duration_boundary_stops_cleanly_before_writing() {
    let mut buffer = AacTrackBuffer::new(grant()).unwrap();
    assert_eq!(
        buffer.push(999_999, &[1; 960]),
        Err(AudioLifecycleError::DurationExhausted)
    );
    let mut after = AacTrackBuffer::new(grant()).unwrap();
    assert_eq!(
        after.push(1_000_000, &[1; 960]),
        Err(AudioLifecycleError::Budget)
    );
}

#[rstest]
fn forward_qpc_gap_is_retained_and_disclosed_without_splicing_captured_pcm() {
    let mut audio = AacTrackBuffer::new(grant()).unwrap();
    audio.push(0, &[12; 960]).unwrap();
    audio.push(30_829, &[34; 960]).unwrap();
    assert_eq!(audio.captured_frames, 960);
    assert_eq!(audio.gap_frames, 999);
    assert_eq!(audio.gap_count, 1);
    assert_eq!(audio.samples.len() / 2, 1959);
    assert!(audio.samples[..960].iter().all(|x| *x == 12));
    assert!(audio.samples[960..2958].iter().all(|x| *x == 0));
    assert!(audio.samples[2958..].iter().all(|x| *x == 34));
    assert_eq!(
        audio.gap_examples,
        vec![AudioTimelineGap {
            start_frame: 480,
            frames: 999,
            before_first_packet: false,
        }]
    );
}

#[rstest]
fn gap_examples_are_bounded_while_totals_preserve_all_missing_intervals() {
    let mut audio = AacTrackBuffer::new(grant()).unwrap();
    for packet in 0..100 {
        audio.push(packet * 1000, &[12, 12]).unwrap();
    }
    assert_eq!(audio.gap_examples.len(), 64);
    assert_eq!(audio.gap_count, 99);
    assert_eq!(audio.captured_frames, 100);
    assert_eq!(audio.gap_frames, 99 * 47);
}
