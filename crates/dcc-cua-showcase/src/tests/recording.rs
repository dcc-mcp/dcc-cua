use rstest::rstest;

use super::*;

#[rstest]
fn rapid_viewport_changes_keep_admitted_samples_and_source_times() {
    // Rapid changes to textured surfaces exceed a screen encoder's bitrate
    // budget. The recording queue is deliberately prefilled to isolate the codec.
    let directory = std::env::temp_dir().join(format!("dcc-cua-cadence-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir(&directory).unwrap();
    let path = directory.join("showcase.mp4");
    const COUNT: usize = 12;
    let (sender, receiver) = mpsc::channel(COUNT);
    let (ready, _) = oneshot::channel();
    let start = std::time::Instant::now();
    let mut seed = 1_u32;
    for i in 0..COUNT {
        let mut data = vec![0; 640 * 360 * 4];
        for pixel in data.as_chunks_mut::<4>().0 {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            *pixel = (seed | 0xff000000).to_le_bytes();
        }
        let frame = LiveObservationFrame::new(
            i as u64 + 1,
            data,
            640,
            360,
            start + std::time::Duration::from_millis(i as u64 * 1000 / 30),
        );
        sender
            .blocking_send(ShowcaseProducerEvent::Frame(Arc::new(frame)))
            .unwrap();
    }
    drop(sender);
    let result = encode_frames(receiver, &path, 30, ready).unwrap();
    let evidence = std::fs::read_to_string(directory.join("showcase.capture.jsonl")).unwrap();
    assert_independently_decodable_segment(&path);
    std::fs::remove_dir_all(directory).unwrap();
    assert_eq!(result["frames"], COUNT);
    let delivery = &result["capture_provenance"]["frame_delivery"];
    assert_eq!(delivery["missing_source_sequences"], 0);
    assert_eq!(delivery["empty_encoder_samples"], 0);
    assert_eq!(evidence.lines().count(), COUNT);
    for (index, line) in evidence.lines().enumerate() {
        let row: Value = serde_json::from_str(line).unwrap();
        assert_eq!(row["source_sequence"], index + 1);
        assert_eq!(row["media_start_ms"], index * 1000 / 30);
    }
}

#[rstest]
fn recording_queue_bounds_short_stalls_by_time_and_bytes() {
    assert_eq!(recording_queue_slots(1684 * 1097 * 4, 30), 6);
    assert_eq!(recording_queue_slots(1841 * 1361 * 4, 30), 5);
    assert_eq!(recording_queue_slots(3840 * 2160 * 4, 30), 2);
    assert_eq!(recording_queue_slots(1280 * 720 * 4, 10), 2);
    assert_eq!(recording_queue_slots(0, 30), 2);
    assert_eq!(recording_queue_slots(1, u32::MAX), 6);
}

#[rstest]
fn full_queue_counts_a_refusal_without_acknowledging_the_frame() {
    let mut status = LiveObservationStatus::default();
    status.publish_frame(
        LiveObservationFrame::new(8, vec![7; 4], 1, 1, std::time::Instant::now()),
        std::time::Duration::ZERO,
        "test_capture",
    );
    let (tx, mut rx) = mpsc::channel(1);
    tx.try_send(ShowcaseProducerEvent::AudioEnded).unwrap();
    let mut last = Some(7);
    let backpressure = RecordingBackpressureTracker::new(1, 30, BackpressurePolicy::default());
    assert!(!send_latest(&status, &tx, &mut last, &backpressure).unwrap());
    assert_eq!(last, Some(7));
    assert_eq!(backpressure.queue_full_drops(), 1);
    rx.try_recv().unwrap();
    assert!(send_latest(&status, &tx, &mut last, &backpressure).unwrap());
    assert_eq!(last, Some(8));
    assert!(!send_latest(&status, &tx, &mut last, &backpressure).unwrap());
    assert_eq!(backpressure.queue_full_drops(), 1);
}
