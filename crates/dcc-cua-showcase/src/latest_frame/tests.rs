use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

use openh264::formats::YUVSource;
use rstest::rstest;
use tokio::sync::{mpsc, oneshot, watch};

use super::*;
use crate::{
    BackpressurePolicy, Mutex, NativeFrameProvenance, RecordingAuthorization,
    RecordingBackpressureTracker, ShowcaseProducer, ShowcaseProducerEvent, ShowcaseRecorder,
    lock_unpoisoned,
};

fn frame(sequence: u64) -> LiveObservationFrame {
    frame_with_pixels(sequence, vec![sequence as u8; 16 * 16 * 4])
}

fn frame_with_pixels(sequence: u64, pixels: Vec<u8>) -> LiveObservationFrame {
    let proof = NativeFrameProvenance {
        source: NativeFrameSource::Wgc,
        process_id: 42,
        window_handle: 77,
        native_instance: NativeFrameInstance {
            process_creation_time_100ns: 123,
            window_thread_id: 8,
            window_class_hash: 90,
            owner_window_handle: 0,
        },
        native_window_bounds: [0, 0, 16, 16],
        native_visible_bounds: [0, 0, 16, 16],
        source_rect: [0, 0, 16, 16],
        window_dpi: 96,
        capture_generation: sequence * 3,
        stream_id: 7,
        wgc_geometry: None,
        wgc_timing: None,
        capture_preparation: None,
    };
    LiveObservationFrame::new(sequence, pixels, 16, 16, Instant::now())
        .with_provenance(FrameCaptureProvenance::NativeExactWindow(Box::new(proof)))
}

fn status(sequence: u64) -> LiveObservationStatus {
    LiveObservationStatus::projected(Some(Arc::new(frame(sequence))), None, None)
}

#[rstest]
fn latest_is_explicit_and_requires_authorized_silent_video() {
    assert!(!requested(None, true, false).unwrap());
    assert!(!requested(Some("buffered"), false, true).unwrap());
    assert!(requested(Some("latest"), true, false).unwrap());
    assert!(requested(Some("latest"), false, false).is_err());
    assert!(requested(Some("latest"), true, true).is_err());
    assert!(requested(Some("typo"), true, false).is_err());
}

#[rstest]
#[case(|p: &mut NativeFrameProvenance| p.process_id += 1)]
#[case(|p: &mut NativeFrameProvenance| p.window_handle += 1)]
#[case(|p: &mut NativeFrameProvenance| p.native_instance.window_thread_id += 1)]
#[case(|p: &mut NativeFrameProvenance| p.stream_id += 1)]
#[case(|p: &mut NativeFrameProvenance| p.capture_generation = 3)]
#[case(|p: &mut NativeFrameProvenance| p.capture_generation = 2)]
fn latest_refuses_changed_source_or_stale_generation(
    #[case] change: fn(&mut NativeFrameProvenance),
) {
    let mut latest = LatestFrame::default();
    latest.observe(&frame(1)).unwrap();
    let mut next = frame(2);
    let FrameCaptureProvenance::NativeExactWindow(proof) = &mut next.provenance else {
        unreachable!()
    };
    change(proof);
    assert!(latest.observe(&next).is_err());
}

fn producer(
    frames: watch::Receiver<LiveObservationStatus>,
    latest: bool,
) -> (ShowcaseProducer, mpsc::Receiver<ShowcaseProducerEvent>) {
    let slots = if latest {
        1
    } else {
        crate::recording_queue_slots(16 * 16 * 4, 30)
    };
    let (sender, receiver) = mpsc::channel(slots);
    let producer = ShowcaseProducer {
        latest: latest.then(LatestFrame::default),
        backpressure: Arc::new(RecordingBackpressureTracker::new(
            slots,
            30,
            BackpressurePolicy::default(),
        )),
        frames,
        sender,
        last_forwarded_sequence: None,
        last_applied_pause_fence: None,
        paused: false,
        pause_reason: Arc::default(),
        terminal_reason: Arc::default(),
    };
    (producer, receiver)
}

#[rstest]
#[tokio::test]
async fn latest_coalesces_bursts_and_wakes_for_the_last_idle_frame() {
    let (source, frames) = watch::channel(status(1));
    let (mut buffered, mut fifo) = producer(frames.clone(), false);
    let (mut latest, mut receiver) = producer(frames, true);
    let encoder = latest.latest.as_ref().unwrap().encoder.clone();
    for (input, output) in [(&mut buffered, &mut fifo), (&mut latest, &mut receiver)] {
        assert!(input.synchronize_changed_status().await);
        output.try_recv().unwrap();
        input.backpressure.record_dequeued();
    }
    let mut buffered_lag = Vec::new();
    for round in 0..100 {
        let previous = 1 + round * 8;
        // Both producers see the same offers. Each consumer finishes one
        // frame per burst. Sequence lag avoids any wall-clock assumptions.
        for sequence in previous + 1..=previous + 8 {
            source.send_replace(status(sequence));
            assert!(buffered.synchronize_changed_status().await);
            assert!(latest.synchronize_changed_status().await);
        }
        assert!(receiver.is_empty());
        encoder.complete(previous);
        LatestFrame::wait_for_demand(latest.latest.as_ref()).await;
        assert!(latest.synchronize_changed_status().await);
        let ShowcaseProducerEvent::Frame(queued) = fifo.try_recv().unwrap() else {
            panic!("expected a buffered frame")
        };
        buffered.backpressure.record_dequeued();
        buffered_lag.push(previous + 8 - queued.sequence());
        let ShowcaseProducerEvent::Frame(admitted) = receiver.try_recv().unwrap() else {
            panic!("expected a frame")
        };
        latest.backpressure.record_dequeued();
        assert_eq!(admitted.sequence(), previous + 8);
        assert_eq!(admitted.bgra()[0], (previous + 8) as u8);
    }
    buffered_lag.sort_unstable();
    eprintln!(
        "buffered lag in source sequences (n=100): p50={} p95={}, full offers={}",
        buffered_lag[49],
        buffered_lag[94],
        buffered.backpressure.queue_full_drops()
    );
    assert!(buffered_lag[49] > 0);
    assert_eq!(encoder.replaced(), 700);
    assert_eq!(latest.backpressure.queue_full_drops(), 0);
    assert_eq!(latest.backpressure.snapshot().queue_high_watermark, 1);
    latest.flush_for_stop().await;
    drop(latest);
    assert!(receiver.recv().await.is_none());
}

#[rstest]
#[case(false)]
#[case(true)]
#[tokio::test]
async fn latest_stop_drains_once_without_waiting_for_another_wake(#[case] close_source: bool) {
    let (source, frames) = watch::channel(status(1));
    let (mut producer, mut receiver) = producer(frames, true);
    assert!(producer.synchronize_changed_status().await);
    receiver.try_recv().unwrap();
    producer.backpressure.record_dequeued();
    source.send_replace(status(2));
    assert!(producer.synchronize_changed_status().await);
    assert!(receiver.is_empty());
    let (stop, stopping) = oneshot::channel();
    let task = tokio::spawn(producer.run(stopping));
    source.send_replace(status(3));
    if close_source {
        drop(source);
    } else {
        let (acknowledged, _ack) = oneshot::channel();
        assert!(
            stop.send(crate::ShowcaseProducerStop { acknowledged })
                .is_ok()
        );
    }
    tokio::time::timeout(Duration::from_secs(2), task)
        .await
        .unwrap()
        .unwrap();
    let ShowcaseProducerEvent::Frame(final_frame) = receiver.try_recv().unwrap() else {
        panic!("expected the final frame")
    };
    assert_eq!(final_frame.sequence(), 3);
    assert!(receiver.recv().await.is_none());
}

#[rstest]
#[tokio::test]
async fn latest_pause_discards_pending_and_resume_obeys_the_fence() {
    let (source, frames) = watch::channel(status(1));
    let (mut producer, mut receiver) = producer(frames, true);
    assert!(producer.synchronize_changed_status().await);
    receiver.try_recv().unwrap();
    source.send_replace(status(2));
    assert!(producer.synchronize_changed_status().await);
    let mut paused = status(2);
    paused.record_paused_error(&capture_error("paused"));
    source.send_replace(paused);
    let pause = async {
        let ShowcaseProducerEvent::Paused(ack) = receiver.recv().await.unwrap() else {
            panic!("a pending frame crossed the pause")
        };
        ack.send(Ok(())).unwrap();
    };
    let (ok, ()) = tokio::join!(producer.synchronize_changed_status(), pause);
    assert!(ok);
    source.send_replace(status(2).with_pause_sequence_fence(Some(2)));
    assert!(producer.synchronize_changed_status().await);
    assert!(receiver.is_empty());
    source.send_replace(status(3).with_pause_sequence_fence(Some(2)));
    let resume = async {
        let ShowcaseProducerEvent::ResumedFrame(frame, ack) = receiver.recv().await.unwrap() else {
            panic!("expected an acknowledged resume")
        };
        assert_eq!(frame.sequence(), 3);
        ack.send(Ok(())).unwrap();
    };
    let (ok, ()) = tokio::join!(producer.synchronize_changed_status(), resume);
    assert!(ok);
    let mut terminal = status(4);
    terminal.record_terminal_error(&capture_error("source stopped"));
    source.send_replace(terminal);
    assert!(!producer.synchronize_changed_status().await);
    assert!(receiver.is_empty());
}

// A 4x4 array of high-contrast tiles carries the sequence in the actual
// picture. A correct manifest alone cannot detect repeated, stale pixels.
fn numbered_status(sequence: u64) -> LiveObservationStatus {
    let value = u16::try_from(sequence).unwrap();
    let pixels = (0..256)
        .flat_map(|index| {
            let bit = (index / 64) * 4 + (index % 16) / 4;
            let luma = if value & (1 << bit) == 0 { 20 } else { 235 };
            [luma, luma, luma, 255]
        })
        .collect();
    LiveObservationStatus::projected(
        Some(Arc::new(frame_with_pixels(sequence, pixels))),
        None,
        None,
    )
}

fn decoded_sequences(path: &std::path::Path) -> Vec<u64> {
    let file = std::fs::File::open(path).unwrap();
    let size = file.metadata().unwrap().len();
    let mut reader = mp4::Mp4Reader::read_header(std::io::BufReader::new(file), size).unwrap();
    let track = &reader.tracks()[&1];
    let count = track.sample_count();
    let mut annex_b = Vec::new();
    for params in [
        track.sequence_parameter_set().unwrap(),
        track.picture_parameter_set().unwrap(),
    ] {
        annex_b.extend_from_slice(&[0, 0, 0, 1]);
        annex_b.extend_from_slice(params);
    }
    let mut decoder = openh264::decoder::Decoder::with_api_config(
        openh264::OpenH264API::from_source(),
        openh264::decoder::DecoderConfig::default().debug(false),
    )
    .unwrap();
    let mut sequences = Vec::new();
    for index in 1..=count {
        let sample = reader.read_sample(1, index).unwrap().unwrap();
        let mut bytes = sample.bytes.as_ref();
        while !bytes.is_empty() {
            let len = u32::from_be_bytes(bytes[..4].try_into().unwrap()) as usize;
            assert!(len > 0 && len <= bytes.len() - 4);
            annex_b.extend_from_slice(&[0, 0, 0, 1]);
            annex_b.extend_from_slice(&bytes[4..4 + len]);
            bytes = &bytes[4 + len..];
        }
        let decoded = decoder
            .decode(&annex_b)
            .unwrap()
            .expect("missing decoded frame");
        let mut rgb = vec![0; decoded.rgb8_len()];
        decoded.write_rgb8(&mut rgb);
        assert_eq!(rgb.len(), 16 * 16 * 3);
        let mut sequence = 0;
        for bit in 0..16 {
            let center = (bit / 4 * 4 + 2) * 16 + (bit % 4 * 4 + 2);
            let level = rgb[center * 3 + 1];
            assert!(
                !(64..=192).contains(&level),
                "ambiguous tile {bit} in sample {index}"
            );
            if level > 192 {
                sequence |= 1_u64 << bit;
            }
        }
        sequences.push(sequence);
        annex_b.clear();
    }
    sequences
}

#[rstest]
#[case(false)]
#[case(true)]
#[tokio::test]
async fn latest_real_encoder_obeys_demand_and_revocation(#[case] revoke: bool) {
    let directory = std::env::temp_dir().join(format!("dcc-cua-latest-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir(&directory).unwrap();
    let (source, frames) = watch::channel(numbered_status(1));
    let authorization = Arc::new(RecordingAuthorization::new(u64::MAX));
    // Stall the real encoder at its cancellation check, before admission of
    // the second frame. The capture watch and producer must still advance.
    let armed = Arc::new(AtomicBool::new(false));
    let trigger = armed.clone();
    let (entered, blocked) = oneshot::channel();
    let (release, resume) = std::sync::mpsc::channel();
    let gate = Mutex::new(Some((entered, resume)));
    let timeout = Duration::from_secs(10);
    let recorder = ShowcaseRecorder::start_with_frame_policy(
        frames,
        directory.to_str().unwrap(),
        30,
        Some(authorization.clone()),
        None,
        Arc::new(move || {
            if trigger.swap(false, Ordering::Relaxed) {
                let (entered, resume) = lock_unpoisoned(&gate).take().unwrap();
                entered.send(()).unwrap();
                resume.recv_timeout(timeout).unwrap();
            }
            false
        }),
        Some("latest"),
    )
    .await
    .unwrap();
    let encoder = lock_unpoisoned(&recorder.progress).latest.clone().unwrap();
    armed.store(true, Ordering::Relaxed);
    source.send_replace(numbered_status(2));
    tokio::time::timeout(timeout, blocked)
        .await
        .unwrap()
        .unwrap();
    let last = tokio::time::timeout(timeout, async {
        let mut sequence = 2;
        while encoder.replaced() < 8 {
            sequence += 1;
            source.send_replace(numbered_status(sequence));
            tokio::task::yield_now().await;
        }
        sequence
    })
    .await
    .unwrap();
    if revoke {
        authorization.revoke();
    }
    release.send(()).unwrap();
    if !revoke {
        // No new source event follows release. Encoder demand alone must
        // surface the most recent offer before an explicit stop flush.
        tokio::time::timeout(timeout, async {
            while encoder.completed.load(Ordering::Acquire) != last {
                tokio::task::yield_now().await;
            }
        })
        .await
        .unwrap();
    }
    let result = tokio::time::timeout(timeout, recorder.stop())
        .await
        .unwrap()
        .unwrap();
    assert!(source.is_closed());
    assert_eq!(result["finalized"], true);
    let delivery = &result["capture_provenance"]["frame_delivery"];
    assert_eq!(delivery["frame_policy"], "latest");
    assert_eq!(delivery["queue_full_offers"], 0);
    assert_eq!(delivery["pending_frames_replaced"], encoder.replaced());
    let samples = std::fs::read_to_string(directory.join("showcase.capture.jsonl")).unwrap();
    let sequences: Vec<_> = samples
        .lines()
        .map(|row| {
            serde_json::from_str::<serde_json::Value>(row).unwrap()["source_sequence"]
                .as_u64()
                .unwrap()
        })
        .collect();
    if revoke {
        assert_eq!(sequences, [1]);
        assert_eq!(
            result["terminal_reason"]["code"],
            "recording_authorization_ended"
        );
    } else {
        assert_eq!(sequences, [1, 2, last]);
        assert_eq!(delivery["missing_source_sequences"], last - 3);
    }
    let segments = result["segments"].as_array().unwrap();
    assert_eq!(segments.len(), 1);
    let path = std::path::Path::new(segments[0]["path"].as_str().unwrap());
    assert_eq!(decoded_sequences(path), sequences);
    std::fs::remove_dir_all(directory).unwrap();
}
