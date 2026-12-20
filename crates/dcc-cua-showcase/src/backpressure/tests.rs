use std::time::Duration;

use rstest::rstest;

use super::*;

#[rstest]
fn backpressure_tracks_queue_depth_and_escalates_recording_queue_full() {
    let policy = BackpressurePolicy {
        max_consecutive_queue_full: 3,
        max_model_pending: 2,
        max_consecutive_slow_encodes: 2,
        encoder_budget_percent: 150,
    };
    let tracker = RecordingBackpressureTracker::new(4, 30, policy);
    tracker.record_enqueued();
    tracker.record_enqueued();
    tracker.record_enqueued();
    assert_eq!(tracker.snapshot().level, BackpressureLevel::Elevated);
    assert_eq!(tracker.snapshot().queue_high_watermark, 3);

    assert!(tracker.record_queue_full().is_ok());
    assert!(tracker.record_queue_full().is_ok());
    let err = tracker.record_queue_full().unwrap_err();
    assert_eq!(err.code, ShowcaseErrorCode::RecordingQueueFull);
    assert_eq!(tracker.snapshot().level, BackpressureLevel::Saturated);

    // Enqueuing a new frame resets consecutive streak.
    tracker.record_dequeued();
    tracker.record_enqueued();
    assert_eq!(tracker.snapshot().consecutive_queue_full, 0);
}

#[rstest]
fn backpressure_reports_explicit_model_backlog_and_encoder_lag_errors() {
    let policy = BackpressurePolicy {
        max_consecutive_queue_full: 5,
        max_model_pending: 2,
        max_consecutive_slow_encodes: 2,
        encoder_budget_percent: 150,
    };
    let tracker = RecordingBackpressureTracker::new(4, 30, policy);
    assert!(tracker.update_model_pending(2).is_ok());
    let model_err = tracker.update_model_pending(3).unwrap_err();
    assert_eq!(model_err.code, ShowcaseErrorCode::ModelBacklogOverflow);
    assert_eq!(tracker.snapshot().model_backlog_drops, 1);

    // 30 fps budget = 33,333us; 150% = 50,000us.
    assert!(tracker.record_encoded(Duration::from_millis(60)).is_ok());
    let enc_err = tracker
        .record_encoded(Duration::from_millis(70))
        .unwrap_err();
    assert_eq!(enc_err.code, ShowcaseErrorCode::EncoderFallingBehind);

    // A fast frame clears the slow streak.
    assert!(tracker.record_encoded(Duration::from_millis(8)).is_ok());
    assert_eq!(tracker.snapshot().consecutive_slow_encodes, 0);
}
