use std::borrow::Cow;
use std::fs::File;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

pub mod backpressure;
pub use backpressure::{
    BackpressureLevel, BackpressurePolicy, BackpressureSnapshot, RecordingBackpressureTracker,
};
pub mod nv12;
pub use nv12::{Nv12ColorMatrix, Nv12FrameConverter, Nv12FrameView};

use frame_converter::FrameConverter;
use mp4::{AvcConfig, FourCC, Mp4Config, Mp4Sample, Mp4Writer};
use openh264::OpenH264API;
use openh264::encoder::{
    BitRate, Complexity, Encoder, EncoderConfig, FrameRate, FrameType, IntraFramePeriod,
    RateControlMode, UsageType,
};
use serde_json::{Value, json};
use tokio::sync::{Notify, mpsc, oneshot, watch};
use tokio::task::JoinHandle;

mod capture_manifest;
mod input_timeline;
mod stage_timer;
pub use input_timeline::{InputKind, InputSample, InputTimeline, RecordedAction};
mod frame_converter;
pub use frame_converter::I420FrameConverter;
mod latest_frame;
use latest_frame::LatestFrame;
mod master;
use capture_manifest::CaptureManifest;
pub mod audio_track;
pub mod process_audio;
pub mod recorder_audio;
use audio_track::BoundedRecordingOutput;
use recorder_audio::RecorderAudioFactory;

pub type StartCancellation = Arc<dyn Fn() -> bool + Send + Sync>;
mod recording_authorization;
pub use recording_authorization::{
    OwnedRecordingAdmission, RecordingAdmission, RecordingAuthorization,
};
mod provenance;
pub use provenance::{
    FrameCaptureProvenance, NativeCapturePipelineTiming, NativeFrameDelivery, NativeFrameInstance,
    NativeFramePoolStats, NativeFrameProvenance, NativeFrameSource, NativeWgcFrameGeometry,
    NativeWgcFrameTiming, NativeWgcSourceTiming, PreparedCaptureFrameProvenance,
};

#[derive(Debug)]
pub struct LiveObservationFrame {
    sequence: u64,
    bgra: Arc<[u8]>,
    width: u32,
    height: u32,
    captured_at_ms: u128,
    captured_at: std::time::Instant,
    provenance: FrameCaptureProvenance,
}

impl LiveObservationFrame {
    #[must_use]
    pub fn new(
        sequence: u64,
        bgra: Vec<u8>,
        width: u32,
        height: u32,
        captured_at: std::time::Instant,
    ) -> Self {
        Self::from_parts(
            sequence,
            bgra.into(),
            width,
            height,
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |duration| duration.as_millis()),
            captured_at,
        )
    }

    #[must_use]
    pub const fn from_parts(
        sequence: u64,
        bgra: Arc<[u8]>,
        width: u32,
        height: u32,
        captured_at_ms: u128,
        captured_at: std::time::Instant,
    ) -> Self {
        Self {
            sequence,
            bgra,
            width,
            height,
            captured_at_ms,
            captured_at,
            provenance: FrameCaptureProvenance::Portable,
        }
    }

    #[must_use]
    pub fn with_provenance(mut self, provenance: FrameCaptureProvenance) -> Self {
        self.provenance = provenance;
        self
    }

    #[must_use]
    pub const fn provenance(&self) -> &FrameCaptureProvenance {
        &self.provenance
    }

    #[must_use]
    pub const fn sequence(&self) -> u64 {
        self.sequence
    }

    #[must_use]
    pub fn bgra(&self) -> &[u8] {
        &self.bgra
    }

    #[must_use]
    pub fn shared_bgra(&self) -> Arc<[u8]> {
        Arc::clone(&self.bgra)
    }

    #[must_use]
    pub const fn dimensions(&self) -> (u32, u32) {
        (self.width, self.height)
    }

    #[must_use]
    pub const fn captured_at_ms(&self) -> u128 {
        self.captured_at_ms
    }

    #[must_use]
    pub const fn captured_at(&self) -> std::time::Instant {
        self.captured_at
    }
}

#[derive(Clone, Debug, Default)]
pub struct LiveObservationStatus {
    latest: Option<Arc<LiveObservationFrame>>,
    pause_reason: Option<Value>,
    pause_sequence_fence: Option<u64>,
    terminal_reason: Option<Value>,
}

impl LiveObservationStatus {
    #[must_use]
    pub fn projected(
        latest: Option<Arc<LiveObservationFrame>>,
        pause_reason: Option<Value>,
        terminal_reason: Option<Value>,
    ) -> Self {
        Self {
            latest,
            pause_reason,
            pause_sequence_fence: None,
            terminal_reason,
        }
    }

    #[must_use]
    pub const fn with_pause_sequence_fence(mut self, fence: Option<u64>) -> Self {
        self.pause_sequence_fence = fence;
        self
    }

    #[must_use]
    pub const fn pause_sequence_fence(&self) -> Option<u64> {
        self.pause_sequence_fence
    }

    pub fn publish_frame(
        &mut self,
        frame: LiveObservationFrame,
        _capture_duration: std::time::Duration,
        _capture_mode: &'static str,
    ) {
        self.latest = Some(Arc::new(frame));
        self.pause_reason = None;
    }

    pub fn record_paused_error(&mut self, error: &ShowcaseError) {
        if self.terminal_reason.is_none() {
            self.pause_sequence_fence = self
                .pause_sequence_fence
                .max(self.latest.as_ref().map(|frame| frame.sequence()));
            self.pause_reason = Some(error.as_reason(self.latest.as_ref()));
        }
    }

    pub fn record_terminal_error(&mut self, error: &ShowcaseError) {
        self.pause_reason = None;
        self.terminal_reason = Some(error.as_reason(self.latest.as_ref()));
    }

    #[must_use]
    pub fn latest(&self) -> Option<Arc<LiveObservationFrame>> {
        self.latest.clone()
    }

    #[must_use]
    pub fn pause_reason(&self) -> Option<Value> {
        self.pause_reason.clone()
    }

    #[must_use]
    pub fn terminal_reason(&self) -> Option<Value> {
        self.terminal_reason.clone()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ShowcaseErrorCode {
    CaptureFailed,
    CleanupUnknown,
    InteractiveDesktopUnavailable,
    MissingWindow,
    RecordingQueueFull,
    ModelBacklogOverflow,
    EncoderFallingBehind,
}

#[derive(Debug, Clone, thiserror::Error)]
#[error("{message}")]
pub struct ShowcaseError {
    pub code: ShowcaseErrorCode,
    pub message: String,
}

impl ShowcaseError {
    #[must_use]
    pub fn new(code: ShowcaseErrorCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }

    fn as_reason(&self, latest: Option<&Arc<LiveObservationFrame>>) -> Value {
        json!({
            "code": self.code,
            "message": self.message,
            "timestamp_ms": std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |duration| duration.as_millis()),
            "last_sequence": latest.map(|frame| frame.sequence()),
        })
    }
}

pub type ShowcaseResult<T> = Result<T, ShowcaseError>;

const MAX_WIDTH: u32 = 1600;
const MAX_HEIGHT: u32 = 900;
const SEGMENT_DURATION_MS: u64 = 5 * 60 * 1000;

struct PendingSample {
    start_time: u64,
    is_sync: bool,
    bytes: Vec<u8>,
}

struct FirstShowcaseFrame {
    frame: Arc<LiveObservationFrame>,
    resumed_acknowledgement: Option<oneshot::Sender<ShowcaseResult<()>>>,
}

enum ShowcaseProducerEvent {
    AudioEnded,
    Frame(Arc<LiveObservationFrame>),
    /// A first frame after a pause. The encoder acknowledges only after the
    /// forced-IDR segment and its partial file are ready.
    ResumedFrame(
        Arc<LiveObservationFrame>,
        oneshot::Sender<ShowcaseResult<()>>,
    ),
    /// A producer-observed pause boundary. The acknowledgement keeps the
    /// public paused state behind durable segment finalization.
    Paused(oneshot::Sender<ShowcaseResult<()>>),
}

struct ShowcaseProducerStop {
    acknowledged: oneshot::Sender<()>,
}

struct ShowcaseProducer {
    backpressure: Arc<RecordingBackpressureTracker>,
    latest: Option<LatestFrame>,
    frames: watch::Receiver<LiveObservationStatus>,
    sender: mpsc::Sender<ShowcaseProducerEvent>,
    last_forwarded_sequence: Option<u64>,
    last_applied_pause_fence: Option<u64>,
    paused: bool,
    pause_reason: Arc<Mutex<Option<Value>>>,
    terminal_reason: Arc<Mutex<Option<Value>>>,
}

impl ShowcaseProducer {
    async fn run(mut self, mut stop_requested: oneshot::Receiver<ShowcaseProducerStop>) {
        if !self.synchronize_changed_status().await {
            return;
        }
        loop {
            tokio::select! {
                biased;
                stop = &mut stop_requested => {
                    if let Ok(stop) = stop {
                        self.flush_for_stop().await;
                        let _ = stop.acknowledged.send(());
                    }
                    return;
                }
                () = self.sender.closed(), if self.latest.is_some() => return,
                () = LatestFrame::wait_for_demand(self.latest.as_ref()) => {}
                changed = self.frames.changed() => {
                    if changed.is_err() {
                        self.flush_for_stop().await;
                        return;
                    }
                }
            }
            // Re-read the source on encoder demand so a concurrent pause,
            // newer frame or terminal state wins over the deferred sequence.
            if !self.synchronize_changed_status().await {
                return;
            }
        }
    }

    async fn synchronize_changed_status(&mut self) -> bool {
        let status = self.frames.borrow_and_update().clone();
        self.apply_status(&status, false).await
    }

    async fn flush_for_stop(&mut self) {
        let status = self.frames.borrow_and_update().clone();
        self.apply_status(&status, true).await;
    }

    async fn apply_status(&mut self, status: &LiveObservationStatus, guaranteed: bool) -> bool {
        let source_pause_reason = status.pause_reason();
        let new_pause_fence = status.pause_sequence_fence.is_some_and(|fence| {
            self.last_applied_pause_fence
                .is_none_or(|applied| fence > applied)
        });
        if let Some(latest) = &mut self.latest {
            if status.terminal_reason.is_some() {
                self.latch_terminal_reason(status);
                return false;
            }
            if let Err(error) = latest.observe_status(
                status,
                new_pause_fence,
                self.last_forwarded_sequence.is_none(),
            ) {
                *lock_unpoisoned(&self.terminal_reason) =
                    Some(error.as_reason(status.latest.as_ref()));
                return false;
            }
        }
        if new_pause_fence && self.last_forwarded_sequence.is_none() {
            // A pause predating the recorder's first sample has no media to close.
            self.last_applied_pause_fence = status.pause_sequence_fence;
        } else if new_pause_fence && source_pause_reason.is_none() {
            // A latest-value watch can conflate pause and fresh resume. Preserve
            // the durable boundary before forwarding that resumed frame.
            if !self.paused && !send_pause_boundary(&self.sender).await {
                return false;
            }
            self.paused = true;
            self.last_applied_pause_fence = status.pause_sequence_fence;
        }
        if let Some(reason) = source_pause_reason {
            if self.last_forwarded_sequence.is_none() && status.latest().is_none() {
                // No recorder handle exists until the encoder has a first
                // frame. Closing the producer makes startup fail with a typed
                // error instead of waiting forever on a paused source.
                return false;
            }
            if !self.paused && !self.enter_pause(status).await {
                return false;
            }
            self.last_applied_pause_fence = status.pause_sequence_fence;
            self.project_applied_pause(Some(reason));
        } else if self.paused {
            match self.resume(status).await {
                GuaranteedFrameSend::Forwarded => self.project_applied_pause(None),
                GuaranteedFrameSend::NoNewFrame => {
                    self.latch_terminal_reason(status);
                    return true;
                }
                GuaranteedFrameSend::ReceiverClosed => return false,
            }
        } else {
            if let Some(latest) = &mut self.latest
                && latest.defer(self.last_forwarded_sequence, guaranteed)
            {
                return true;
            }
            let sent = if guaranteed {
                self.forward_final_frame(status).await
            } else {
                if let Err(error) = send_latest(
                    status,
                    &self.sender,
                    &mut self.last_forwarded_sequence,
                    &self.backpressure,
                ) {
                    *lock_unpoisoned(&self.terminal_reason) =
                        Some(error.as_reason(status.latest().as_ref()));
                    return false;
                }
                GuaranteedFrameSend::NoNewFrame
            };
            if sent == GuaranteedFrameSend::ReceiverClosed {
                return false;
            }
            self.project_applied_pause(None);
        }
        self.latch_terminal_reason(status);
        true
    }

    async fn forward_final_frame(&mut self, status: &LiveObservationStatus) -> GuaranteedFrameSend {
        send_latest_guaranteed(
            status,
            &self.sender,
            &mut self.last_forwarded_sequence,
            &self.backpressure,
        )
        .await
    }

    async fn enter_pause(&mut self, status: &LiveObservationStatus) -> bool {
        if self.latest.is_none()
            && self.forward_final_frame(status).await == GuaranteedFrameSend::ReceiverClosed
        {
            return false;
        }
        if !send_pause_boundary(&self.sender).await {
            return false;
        }
        self.paused = true;
        true
    }

    async fn resume(&mut self, status: &LiveObservationStatus) -> GuaranteedFrameSend {
        if status.pause_sequence_fence.is_some_and(|fence| {
            status
                .latest()
                .is_none_or(|frame| frame.sequence() <= fence)
        }) {
            return GuaranteedFrameSend::NoNewFrame;
        }
        let sent =
            send_resume_frame_guaranteed(status, &self.sender, &mut self.last_forwarded_sequence)
                .await;
        if sent == GuaranteedFrameSend::Forwarded {
            self.paused = false;
        }
        sent
    }

    fn project_applied_pause(&self, reason: Option<Value>) {
        *lock_unpoisoned(&self.pause_reason) = reason;
    }

    fn latch_terminal_reason(&self, status: &LiveObservationStatus) {
        latch_terminal_reason(status, &self.terminal_reason);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum GuaranteedFrameSend {
    Forwarded,
    NoNewFrame,
    ReceiverClosed,
}

#[derive(Clone, Copy)]
struct VideoFormat {
    width: u32,
    height: u32,
    fps: u32,
}

struct SegmentStart<'path> {
    path: &'path Path,
    index: u32,
    start_ms: u64,
    format: VideoFormat,
    nominal_duration: u32,
}

struct ActiveSegment {
    index: u32,
    path: PathBuf,
    partial_path: PathBuf,
    start_ms: u64,
    frame_count: u64,
    final_duration: u32,
    writer: Mp4Writer<BoundedRecordingOutput<File>>,
    pending: PendingSample,
}

#[derive(Clone, serde::Serialize)]
struct ShowcaseSegment {
    index: u32,
    path: PathBuf,
    start_ms: u64,
    duration_ms: u64,
    frames: u64,
    width: u32,
    height: u32,
    fps: u32,
    finalized: bool,
}

#[derive(Clone)]
struct ShowcaseProgress {
    backpressure: Arc<RecordingBackpressureTracker>,
    latest: Option<Arc<latest_frame::EncoderProgress>>,
    input: Option<InputTimeline>,
    segments: Vec<ShowcaseSegment>,
    current_partial: Option<PathBuf>,
    audio: Option<Value>,
}

impl Default for ShowcaseProgress {
    fn default() -> Self {
        Self {
            latest: None,
            backpressure: Arc::new(RecordingBackpressureTracker::new(
                2,
                30,
                BackpressurePolicy::default(),
            )),
            input: None,
            segments: Vec::new(),
            current_partial: None,
            audio: None,
        }
    }
}

/// Evidence acknowledged by the encoder for its actual first media sample.
/// It shares no mutable source state and retains no additional pixel buffer.
#[derive(Clone, Debug, serde::Serialize)]
pub struct EncodedFirstFrameEvidence {
    source_sequence: u64,
    captured_at_ms: u128,
    #[serde(skip)]
    captured_at: std::time::Instant,
    source_width: u32,
    source_height: u32,
    capture_provenance: FrameCaptureProvenance,
}

impl EncodedFirstFrameEvidence {
    fn from_frame(frame: &LiveObservationFrame) -> Self {
        let (source_width, source_height) = frame.dimensions();
        Self {
            source_sequence: frame.sequence(),
            captured_at_ms: frame.captured_at_ms(),
            captured_at: frame.captured_at(),
            source_width,
            source_height,
            capture_provenance: frame.provenance().clone(),
        }
    }

    #[must_use]
    pub const fn sequence(&self) -> u64 {
        self.source_sequence
    }
    #[must_use]
    pub const fn captured_at(&self) -> std::time::Instant {
        self.captured_at
    }
    #[must_use]
    pub const fn provenance(&self) -> &FrameCaptureProvenance {
        &self.capture_provenance
    }
}

pub struct ShowcaseRecorder {
    path: PathBuf,
    stop_producer: Option<oneshot::Sender<ShowcaseProducerStop>>,
    producer: JoinHandle<()>,
    encoder: JoinHandle<ShowcaseResult<Value>>,
    pause_reason: Arc<Mutex<Option<Value>>>,
    terminal_reason: Arc<Mutex<Option<Value>>>,
    outcome: Arc<Mutex<Option<Value>>>,
    finalization: Arc<Notify>,
    progress: Arc<Mutex<ShowcaseProgress>>,
    first_frame: EncodedFirstFrameEvidence,
}

impl ShowcaseRecorder {
    /// Only an operator-enabled, authorized recorder owns an input sink.
    pub fn input_timeline(&self) -> Option<InputTimeline> {
        lock_unpoisoned(&self.progress).input.clone()
    }

    pub async fn start(
        frames: watch::Receiver<LiveObservationStatus>,
        output_dir: &str,
        fps: u32,
    ) -> ShowcaseResult<Self> {
        Self::start_with_outcome(frames, output_dir, fps)
            .await
            .map_err(|(error, _)| error)
    }

    /// Retain the actual failed startup outcome after joining its owned worker
    /// and encoder. The compatible `start` API still returns the same error.
    pub async fn start_with_outcome(
        frames: watch::Receiver<LiveObservationStatus>,
        output_dir: &str,
        fps: u32,
    ) -> Result<Self, (ShowcaseError, Value)> {
        Self::start_authorized_with_outcome(frames, output_dir, fps, None).await
    }

    pub async fn start_authorized_with_outcome(
        frames: watch::Receiver<LiveObservationStatus>,
        output_dir: &str,
        fps: u32,
        authorization: Option<Arc<RecordingAuthorization>>,
    ) -> Result<Self, (ShowcaseError, Value)> {
        Self::start_with_audio_outcome(frames, output_dir, fps, authorization, None).await
    }

    pub async fn start_with_audio_outcome(
        frames: watch::Receiver<LiveObservationStatus>,
        output_dir: &str,
        fps: u32,
        authorization: Option<Arc<RecordingAuthorization>>,
        audio: Option<Box<dyn RecorderAudioFactory>>,
    ) -> Result<Self, (ShowcaseError, Value)> {
        Self::start_with_audio_outcome_and_cancellation(
            frames,
            output_dir,
            fps,
            authorization,
            audio,
            Arc::new(|| false),
        )
        .await
    }

    pub async fn start_with_audio_outcome_and_cancellation(
        frames: watch::Receiver<LiveObservationStatus>,
        output_dir: &str,
        fps: u32,
        authorization: Option<Arc<RecordingAuthorization>>,
        audio: Option<Box<dyn RecorderAudioFactory>>,
        startup_cancelled: StartCancellation,
    ) -> Result<Self, (ShowcaseError, Value)> {
        let policy = std::env::var_os("DCC_CUA_RECORDING_FRAME_POLICY");
        Self::start_with_frame_policy(
            frames,
            output_dir,
            fps,
            authorization,
            audio,
            startup_cancelled,
            policy.as_ref().map(|value| value.to_str().unwrap_or("")),
        )
        .await
    }

    async fn start_with_frame_policy(
        frames: watch::Receiver<LiveObservationStatus>,
        output_dir: &str,
        fps: u32,
        authorization: Option<Arc<RecordingAuthorization>>,
        audio: Option<Box<dyn RecorderAudioFactory>>,
        startup_cancelled: StartCancellation,
        policy: Option<&str>,
    ) -> Result<Self, (ShowcaseError, Value)> {
        let authorization = authorization.map(RecordingAuthorization::recording_local);
        if audio.is_some() && authorization.is_none() {
            return Err((
                capture_error("audio requires a trusted recording authorization"),
                json!({"active":false,"finalized":false}),
            ));
        }
        {
            let initial_status = frames.borrow();
            if initial_status.latest().is_none() && initial_status.pause_reason().is_some() {
                let error = capture_error(
                    "live observation paused before its first frame; showcase was not started",
                );
                return Err((
                    error,
                    json!({"active":false,"finalized":false,
                    "pause_reason":initial_status.pause_reason()}),
                ));
            }
        }
        let path = Path::new(output_dir).join("showcase.mp4");
        let latest = latest_frame::requested(policy, authorization.is_some(), audio.is_some())
            .map_err(|error| (error, json!({"active":false,"finalized":false})))?
            .then(LatestFrame::default);
        let queue_slots = if latest.is_some() {
            1
        } else {
            frames
                .borrow()
                .latest()
                .map_or(2, |frame| recording_queue_slots(frame.bgra().len(), fps))
        };
        let (frame_sender, frame_receiver) = mpsc::channel(queue_slots);
        let (ready_sender, ready_receiver) = oneshot::channel();
        let (stop_producer, stop_requested) = oneshot::channel::<ShowcaseProducerStop>();
        let pause_reason = Arc::new(Mutex::new(None));
        let terminal_reason = Arc::new(Mutex::new(None));
        let outcome = Arc::new(Mutex::new(None));
        let finalization = Arc::new(Notify::new());
        let input = (cfg!(windows)
            && authorization.is_some()
            && std::env::var("DCC_CUA_RECORD_INPUT_TIMELINE").as_deref() == Ok("1"))
        .then(InputTimeline::default);
        let backpressure = Arc::new(RecordingBackpressureTracker::new(
            queue_slots,
            fps,
            BackpressurePolicy::default(),
        ));
        let progress = Arc::new(Mutex::new(ShowcaseProgress {
            backpressure: Arc::clone(&backpressure),
            latest: latest.as_ref().map(|input| Arc::clone(&input.encoder)),
            input,
            ..Default::default()
        }));
        let encoder_path = path.clone();
        let encoder_terminal_reason = Arc::clone(&terminal_reason);
        let encoder_outcome = Arc::clone(&outcome);
        let encoder_finalization = Arc::clone(&finalization);
        let encoder_progress = Arc::clone(&progress);
        let encoder_startup_cancelled = Arc::clone(&startup_cancelled);
        let audio_ended_sender = frame_sender.downgrade();
        let audio_ended = Arc::new(AtomicBool::new(false));
        let audio_run = audio.map(|factory| AudioRun {
            factory,
            authorization: authorization
                .as_ref()
                .expect("audio authorization checked")
                .clone(),
            ended: audio_ended_callback(audio_ended_sender, Arc::clone(&audio_ended)),
            ended_flag: audio_ended,
        });
        let encoder = tokio::task::spawn_blocking(move || {
            let result = encode_frames_with_audio_cancelled(
                frame_receiver,
                &encoder_path,
                fps,
                ready_sender,
                &encoder_progress,
                EncoderAuthorization {
                    video: authorization.as_deref(),
                    audio: audio_run,
                },
                EncoderControl {
                    terminal_reason: &encoder_terminal_reason,
                    startup_cancelled: encoder_startup_cancelled,
                },
            );
            let terminal_reason = lock_unpoisoned(&encoder_terminal_reason).clone();
            let progress = lock_unpoisoned(&encoder_progress).clone();
            let state = match &result {
                Ok(state) => attach_terminal_reason(state.clone(), terminal_reason),
                Err(error) => json!({
                    "active": false,
                    "backend": "embedded-openh264",
                    "path": encoder_path.to_string_lossy(),
                    "manifest_path": manifest_output_path(&encoder_path).to_string_lossy(),
                    "finalized": false,
                    "segments": progress.segments,
                    "current_partial": progress.current_partial,
                    "audio": progress.audio,
                    "error": {
                        "code": error.code,
                        "message": error.message,
                    },
                    "terminal_reason": terminal_reason,
                }),
            };
            *lock_unpoisoned(&encoder_outcome) = Some(state.clone());
            encoder_finalization.notify_waiters();
            result.map(|_| state)
        });
        let producer_pause_reason = Arc::clone(&pause_reason);
        let producer_terminal_reason = Arc::clone(&terminal_reason);
        let producer = tokio::spawn(
            ShowcaseProducer {
                backpressure,
                latest,
                frames,
                sender: frame_sender,
                last_forwarded_sequence: None,
                last_applied_pause_fence: None,
                paused: false,
                pause_reason: producer_pause_reason,
                terminal_reason: producer_terminal_reason,
            }
            .run(stop_requested),
        );
        match ready_receiver.await {
            Ok(Ok(first_frame)) => Ok(Self {
                path,
                stop_producer: Some(stop_producer),
                producer,
                encoder,
                pause_reason,
                terminal_reason,
                outcome,
                finalization,
                progress,
                first_frame,
            }),
            failed => {
                let mut error = match failed {
                    Ok(Err(error)) => error,
                    _ => ShowcaseError::new(
                        ShowcaseErrorCode::CaptureFailed,
                        "showcase encoder stopped before its first frame",
                    ),
                };
                producer.abort();
                // Drop the producer's channel before joining the encoder;
                // dropping a JoinHandle would detach a partially written file.
                let producer_result = producer.await;
                let encoder_result = encoder.await;
                if let Err(join) = producer_result
                    && !join.is_cancelled()
                {
                    error
                        .message
                        .push_str(&format!("; startup producer failed: {join}"));
                }
                match encoder_result {
                    Err(join) => error
                        .message
                        .push_str(&format!("; startup encoder failed: {join}")),
                    Ok(Err(encoder)) if encoder.message != error.message => {
                        error
                            .message
                            .push_str(&format!("; startup encoder failed: {}", encoder.message));
                    }
                    _ => {}
                }
                let progress = lock_unpoisoned(&progress).clone();
                let mut state = lock_unpoisoned(&outcome).clone().unwrap_or_else(|| {
                    json!({
                        "path":path.to_string_lossy(), "segments":progress.segments,
                        "current_partial":progress.current_partial,
                    })
                });
                state["active"] = json!(false);
                state["finalized"] = json!(false);
                state["error"] = json!({"code":error.code,"message":error.message});
                Err((error, state))
            }
        }
    }

    #[must_use]
    pub const fn first_frame(&self) -> &EncodedFirstFrameEvidence {
        &self.first_frame
    }

    /// Snapshot live independent recording queue and encoder backpressure.
    #[must_use]
    pub fn backpressure(&self) -> BackpressureSnapshot {
        lock_unpoisoned(&self.progress).backpressure.snapshot()
    }

    pub fn state(&self) -> Value {
        let mut state = self.encoder_state();
        state["first_encoded_frame"] = json!(self.first_frame);
        if let Some(input) = self.input_timeline() {
            state["input_timeline"] = input.snapshot();
        }
        state
    }

    fn encoder_state(&self) -> Value {
        if let Some(outcome) = lock_unpoisoned(&self.outcome).clone() {
            return outcome;
        }
        let progress = lock_unpoisoned(&self.progress).clone();
        let manifest_path = manifest_output_path(&self.path);
        let mut state =
            if let Some(terminal_reason) = lock_unpoisoned(&self.terminal_reason).clone() {
                json!({
                    "active": false,
                    "backend": "embedded-openh264",
                    "path": self.path.to_string_lossy(),
                    "manifest_path": manifest_path.to_string_lossy(),
                    "finalized": false,
                    "segments": progress.segments,
                    "current_partial": progress.current_partial,
                    "paused": false,
                    "pause_reason": Value::Null,
                    "terminal_reason": terminal_reason,
                })
            } else {
                let active = !self.encoder.is_finished();
                let pause_reason = lock_unpoisoned(&self.pause_reason).clone();
                let paused = active && pause_reason.is_some();
                json!({
                "active": active,
                "backend": "embedded-openh264",
                "path": self.path.to_string_lossy(),
                "manifest_path": manifest_path.to_string_lossy(),
                "segments": progress.segments,
                "current_partial": progress.current_partial,
                "paused": paused,
                "pause_reason": pause_reason,
                "terminal_reason": Value::Null,
                })
            };
        state["backpressure"] = progress.backpressure.snapshot().to_json();
        if let Some(latest) = &progress.latest {
            state["frame_policy"] = json!("latest");
            state["pending_frames_replaced"] = json!(latest.replaced());
        }
        if let Some(audio) = progress.audio {
            state["audio"] = audio;
        }
        state
    }

    /// Waits for the encoder to publish its terminal state without consuming the recorder.
    pub async fn wait_for_finalization(
        &self,
        timeout: std::time::Duration,
    ) -> ShowcaseResult<Value> {
        let notified = self.finalization.notified();
        tokio::pin!(notified);
        notified.as_mut().enable();
        if let Some(outcome) = lock_unpoisoned(&self.outcome).clone() {
            return Ok(outcome);
        }
        tokio::time::timeout(timeout, notified).await.map_err(|_| {
            ShowcaseError::new(
                ShowcaseErrorCode::CaptureFailed,
                format!(
                    "showcase encoder did not finalize within {} milliseconds",
                    timeout.as_millis()
                ),
            )
        })?;
        lock_unpoisoned(&self.outcome).clone().ok_or_else(|| {
            ShowcaseError::new(
                ShowcaseErrorCode::CaptureFailed,
                "showcase encoder signaled finalization without an outcome",
            )
        })
    }

    pub async fn stop(mut self) -> ShowcaseResult<Value> {
        self.stop_with_outcome_inner().await.0
    }

    /// Drain the same producer/encoder and retain its authoritative outcome
    /// even when finalization fails. No failed partial becomes a final video.
    pub async fn stop_with_outcome(mut self) -> (ShowcaseResult<Value>, Value) {
        self.stop_with_outcome_inner().await
    }

    async fn stop_with_outcome_inner(&mut self) -> (ShowcaseResult<Value>, Value) {
        let producer_acknowledgement = self.stop_producer.take().and_then(|stop_producer| {
            let (acknowledged, acknowledgement) = oneshot::channel();
            stop_producer
                .send(ShowcaseProducerStop { acknowledged })
                .ok()
                .map(|_| acknowledgement)
        });
        if let Some(acknowledgement) = producer_acknowledgement {
            // A naturally closed live-observation source may win the select
            // after the request was sent. Joining producer and encoder below
            // is still the authoritative, fully-drained stop acknowledgement.
            let _ = acknowledgement.await;
        }
        let producer_result = (&mut self.producer).await.map_err(|error| {
            ShowcaseError::new(
                ShowcaseErrorCode::CaptureFailed,
                format!("showcase producer task failed: {error}"),
            )
        });
        let encoder_result = (&mut self.encoder).await.map_err(|error| {
            ShowcaseError::new(
                ShowcaseErrorCode::CaptureFailed,
                format!("showcase encoder task failed: {error}"),
            )
        });
        let result =
            combine_stop_results(producer_result, encoder_result.and_then(|result| result)).map(
                |mut state| {
                    state["first_encoded_frame"] = json!(self.first_frame);
                    state
                },
            );
        let mut outcome = self.state();
        if let Err(error) = &result {
            outcome["active"] = json!(false);
            outcome["finalized"] = json!(false);
            outcome["error"] = json!({"code":error.code,"message":error.message});
        }
        (result, outcome)
    }
}

fn combine_stop_results(
    producer: ShowcaseResult<()>,
    encoder: ShowcaseResult<Value>,
) -> ShowcaseResult<Value> {
    match (producer, encoder) {
        (Ok(()), result) => result,
        (Err(error), Ok(_)) => Err(error),
        (Err(producer), Err(encoder)) => Err(capture_error(format!(
            "{}; encoder finalization also failed: {}",
            producer.message, encoder.message
        ))),
    }
}

fn attach_terminal_reason(mut state: Value, terminal_reason: Option<Value>) -> Value {
    if let Some(terminal_reason) = terminal_reason {
        state
            .as_object_mut()
            .expect("showcase encoder state is an object")
            .insert("terminal_reason".into(), terminal_reason);
    }
    state
}

fn latch_terminal_reason(status: &LiveObservationStatus, terminal_reason: &Mutex<Option<Value>>) {
    let Some(reason) = status.terminal_reason() else {
        return;
    };
    let mut terminal_reason = lock_unpoisoned(terminal_reason);
    if terminal_reason.is_none() {
        *terminal_reason = Some(reason);
    }
}

fn lock_unpoisoned<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

impl Drop for ShowcaseRecorder {
    fn drop(&mut self) {
        let Some(stop_producer) = self.stop_producer.take() else {
            return;
        };
        let (acknowledged, _acknowledgement) = oneshot::channel();
        let _ = stop_producer.send(ShowcaseProducerStop { acknowledged });
    }
}

/// Absorb a short encoder stall without blocking capture or borrowing
/// unbounded BGRA storage. The initial exact-window geometry sets the
/// allocation budget. Preserve the existing two-frame floor on large images.
fn recording_queue_slots(bytes: usize, fps: u32) -> usize {
    let burst = (fps as usize).div_ceil(5).clamp(2, 6);
    (48_usize * 1024 * 1024)
        .checked_div(bytes)
        .unwrap_or(2)
        .clamp(2, burst)
}

fn send_latest(
    status: &LiveObservationStatus,
    sender: &mpsc::Sender<ShowcaseProducerEvent>,
    last_forwarded_sequence: &mut Option<u64>,
    backpressure: &RecordingBackpressureTracker,
) -> ShowcaseResult<bool> {
    let Some(frame) = status.latest() else {
        return Ok(false);
    };
    if last_forwarded_sequence.is_some_and(|sequence| frame.sequence() <= sequence) {
        return Ok(false);
    }
    match sender.try_reserve() {
        Ok(permit) => {
            backpressure.record_enqueued();
            permit.send(ShowcaseProducerEvent::Frame(Arc::clone(&frame)));
        }
        Err(mpsc::error::TrySendError::Full(_)) => {
            backpressure.record_queue_full()?;
            return Ok(false);
        }
        Err(mpsc::error::TrySendError::Closed(_)) => return Ok(false),
    }
    *last_forwarded_sequence = Some(frame.sequence());
    Ok(true)
}

async fn send_latest_guaranteed(
    status: &LiveObservationStatus,
    sender: &mpsc::Sender<ShowcaseProducerEvent>,
    last_forwarded_sequence: &mut Option<u64>,
    backpressure: &RecordingBackpressureTracker,
) -> GuaranteedFrameSend {
    let Some(frame) = status.latest() else {
        return GuaranteedFrameSend::NoNewFrame;
    };
    if last_forwarded_sequence.is_some_and(|sequence| frame.sequence() <= sequence) {
        return GuaranteedFrameSend::NoNewFrame;
    }
    let sequence = frame.sequence();
    let Ok(permit) = sender.reserve().await else {
        return GuaranteedFrameSend::ReceiverClosed;
    };
    backpressure.record_enqueued();
    permit.send(ShowcaseProducerEvent::Frame(frame));
    *last_forwarded_sequence = Some(sequence);
    GuaranteedFrameSend::Forwarded
}

async fn send_resume_frame_guaranteed(
    status: &LiveObservationStatus,
    sender: &mpsc::Sender<ShowcaseProducerEvent>,
    last_forwarded_sequence: &mut Option<u64>,
) -> GuaranteedFrameSend {
    let Some(frame) = status.latest() else {
        return GuaranteedFrameSend::NoNewFrame;
    };
    if last_forwarded_sequence.is_some_and(|sequence| frame.sequence() <= sequence) {
        return GuaranteedFrameSend::NoNewFrame;
    }
    let sequence = frame.sequence();
    let (acknowledged, acknowledgement) = oneshot::channel();
    if sender
        .send(ShowcaseProducerEvent::ResumedFrame(frame, acknowledged))
        .await
        .is_err()
    {
        return GuaranteedFrameSend::ReceiverClosed;
    }
    if !matches!(acknowledgement.await, Ok(Ok(()))) {
        return GuaranteedFrameSend::ReceiverClosed;
    }
    *last_forwarded_sequence = Some(sequence);
    GuaranteedFrameSend::Forwarded
}

async fn send_pause_boundary(sender: &mpsc::Sender<ShowcaseProducerEvent>) -> bool {
    let (acknowledged, acknowledgement) = oneshot::channel();
    if sender
        .send(ShowcaseProducerEvent::Paused(acknowledged))
        .await
        .is_err()
    {
        return false;
    }
    matches!(acknowledgement.await, Ok(Ok(())))
}

fn audio_ended_callback(
    sender: mpsc::WeakSender<ShowcaseProducerEvent>,
    ended: Arc<AtomicBool>,
) -> Box<dyn Fn() + Send> {
    Box::new(move || {
        ended.store(true, Ordering::Release);
        if let Some(sender) = sender.upgrade() {
            // The flag is authoritative; this event only wakes an idle encoder.
            let _ = sender.try_send(ShowcaseProducerEvent::AudioEnded);
        }
    })
}

struct AudioRun {
    factory: Box<dyn RecorderAudioFactory>,
    authorization: Arc<RecordingAuthorization>,
    ended: Box<dyn Fn() + Send>,
    ended_flag: Arc<AtomicBool>,
}

struct EncoderAuthorization<'a> {
    video: Option<&'a RecordingAuthorization>,
    audio: Option<AudioRun>,
}

struct EncoderControl<'a> {
    terminal_reason: &'a Mutex<Option<Value>>,
    startup_cancelled: StartCancellation,
}

fn encode_frames_with_audio_cancelled(
    mut frames: mpsc::Receiver<ShowcaseProducerEvent>,
    path: &Path,
    fps: u32,
    ready: oneshot::Sender<ShowcaseResult<EncodedFirstFrameEvidence>>,
    progress: &Mutex<ShowcaseProgress>,
    security: EncoderAuthorization<'_>,
    control: EncoderControl<'_>,
) -> ShowcaseResult<Value> {
    let EncoderControl {
        terminal_reason,
        startup_cancelled,
    } = control;
    let EncoderAuthorization {
        video: authorization,
        audio,
    } = security;
    if startup_cancelled() {
        return Err(capture_error("recording startup was interrupted"));
    }
    let FirstShowcaseFrame {
        frame: first,
        resumed_acknowledgement: first_frame_acknowledgement,
    } = receive_first_frame(&mut frames, &startup_cancelled)?;
    let (backpressure_tracker, latest) = {
        let progress = lock_unpoisoned(progress);
        (Arc::clone(&progress.backpressure), progress.latest.clone())
    };
    backpressure_tracker.record_dequeued();
    let first_admission = authorization
        .map(RecordingAuthorization::admit)
        .transpose()
        .map_err(capture_error)?;
    let setting = std::env::var("DCC_CUA_RECORDING_MASTER");
    let lossless = match setting.as_ref() {
        Ok(value) => master::requested(Some(value), authorization.is_some(), audio.is_some())?,
        Err(std::env::VarError::NotPresent) => false,
        Err(error) => return Err(capture_error(error)),
    };
    let (source_width, source_height) = first.dimensions();
    let (width, height) = fit_dimensions(source_width, source_height);
    let video_format = VideoFormat { width, height, fps };
    let encoder_threads =
        std::thread::available_parallelism().map_or(2, |n| n.get().clamp(2, 4)) as u16;
    let config = EncoderConfig::new()
        .bitrate(BitRate::from_bps(8_000_000))
        .max_frame_rate(FrameRate::from_hz(fps as f32))
        .usage_type(UsageType::ScreenContentRealTime)
        .intra_frame_period(IntraFramePeriod::from_num_frames(fps.saturating_mul(2)))
        .adaptive_quantization(false)
        .background_detection(false)
        .num_threads(encoder_threads)
        // Viewport motion can exceed the bitrate target for several frames.
        // Bound work at the producer queue, never drop admitted samples a
        // second time in rate control. Keep real source timestamps throughout.
        .rate_control_mode(RateControlMode::Bufferbased)
        .complexity(Complexity::Low)
        .skip_frames(false);
    let mut encoder =
        Encoder::with_api_config(OpenH264API::from_source(), config).map_err(capture_error)?;
    let mut converter = FrameConverter::new(width, height);
    let first_stream = encode_frame(&mut encoder, &mut converter, &first)?;
    let nominal_duration = (1000 / fps).max(1);
    let audio_limit = audio
        .as_ref()
        .map(|run| run.factory.grant().max_output_bytes);
    let audio_duration_ms = audio
        .as_ref()
        .map(|run| run.factory.grant().max_duration_ms);
    let mut active_segment = Some({
        let mut current_progress = lock_unpoisoned(progress);
        begin_segment_with_limit(
            &first_stream,
            SegmentStart {
                path,
                index: 0,
                start_ms: 0,
                format: video_format,
                nominal_duration,
            },
            &mut current_progress,
            audio_limit.unwrap_or(u64::MAX),
        )?
    });
    let mut capture_manifest = CaptureManifest::create(path)?;
    if lossless {
        capture_manifest.enable_master(path)?;
    }
    capture_manifest.frame(&first, 0, 0, 0, width, height)?;
    if let Some(acknowledged) = first_frame_acknowledgement {
        let _ = acknowledged.send(Ok(()));
    }
    drop(first_admission);
    let audio_ended = audio.as_ref().map(|run| Arc::clone(&run.ended_flag));
    let audio_start = audio
        .map(|run| {
            run.factory
                .start(first.captured_at(), run.authorization, run.ended)
        })
        .transpose()
        .map_err(audio_error);
    let mut audio_owner = match audio_start {
        Ok(owner) => owner,
        Err(error) => {
            let _ = ready.send(Err(error.clone()));
            return Err(error);
        }
    };
    if startup_cancelled() {
        if let Some(owner) = audio_owner.as_mut()
            && let Err(error) = owner.finish()
        {
            return Err(audio_error(error));
        }
        return Err(capture_error("recording startup was interrupted"));
    }
    if let Some(owner) = audio_owner.as_ref() {
        // The source has acknowledged startup. Publish its existing identity
        // before returning recording_start; final cleanup evidence replaces it.
        lock_unpoisoned(progress).audio =
            Some(json!({"mode":"target_process_tree","worker":owner.evidence()}));
    }
    let _ = ready.send(Ok(EncodedFirstFrameEvidence::from_frame(&first)));

    let mut frame_count = 1_u64;
    let mut source_sequence = first.sequence();
    let mut source_gaps = 0_u64;
    let mut age_at_encoder = stage_timer::StageTimer::default();
    let mut encoding = stage_timer::StageTimer::default();
    let mut mux = stage_timer::StageTimer::default();
    let mut empty_samples = 0_u64;
    let mut next_segment_index = 1_u32;
    let mut capture_anchor = first.captured_at();
    let mut media_anchor_ms = 0_u64;
    let mut media_duration_ms = 0_u64;
    let video_result = (|| -> ShowcaseResult<()> {
        loop {
            if let Some(latest) = &latest {
                latest.complete(source_sequence);
            }
            let Some(event) = frames.blocking_recv() else {
                break;
            };
            if matches!(&event, ShowcaseProducerEvent::Frame(_)) {
                backpressure_tracker.record_dequeued();
            }
            if startup_cancelled() {
                *lock_unpoisoned(terminal_reason) =
                    Some(json!({"code":"recording_startup_cancelled"}));
                break;
            }
            if audio_ended
                .as_ref()
                .is_some_and(|ended| ended.load(Ordering::Acquire))
            {
                *lock_unpoisoned(terminal_reason) = Some(json!({"code":"recording_audio_ended"}));
                break;
            }
            // Reject queued frames at the encoder, not just at capture or Host polling.
            // Preserve the last admitted sample for ordinary drain/finalization below.
            let _admission = match authorization.map(RecordingAuthorization::admit).transpose() {
                Ok(admission) => admission,
                Err(reason) => {
                    *lock_unpoisoned(terminal_reason) = Some(json!({
                        "code": "recording_authorization_ended", "message": reason
                    }));
                    break;
                }
            };
            match event {
                ShowcaseProducerEvent::AudioEnded => {
                    *lock_unpoisoned(terminal_reason) =
                        Some(json!({"code":"recording_audio_ended"}));
                    break;
                }
                ShowcaseProducerEvent::Paused(acknowledged) => {
                    if audio_owner.is_some() {
                        *lock_unpoisoned(terminal_reason) =
                            Some(json!({"code":"recording_audio_video_paused"}));
                        let _ = acknowledged.send(Ok(()));
                        break;
                    }
                    // Only an explicit producer pause removes wall-clock time.
                    // Real long frame intervals without this event retain their
                    // existing timestamps and five-minute roll behavior.
                    let result = {
                        let mut current_progress = lock_unpoisoned(progress);
                        active_segment
                            .take()
                            .map_or(Ok(media_duration_ms), |segment| {
                                let tail_duration = pause_tail_duration(&segment, nominal_duration);
                                finalize_active_segment(
                                    segment,
                                    tail_duration,
                                    video_format,
                                    &mut current_progress,
                                    None,
                                )
                            })
                    };
                    match result {
                        Ok(duration_ms) => {
                            media_duration_ms = duration_ms;
                            capture_manifest.pause(media_duration_ms)?;
                            let _ = acknowledged.send(Ok(()));
                        }
                        Err(error) => {
                            let _ = acknowledged.send(Err(error.clone()));
                            return Err(error);
                        }
                    }
                }
                ShowcaseProducerEvent::ResumedFrame(frame, acknowledged) => {
                    let result = (|| {
                        if active_segment.is_some() {
                            return Err(capture_error(
                                "showcase received a resume frame before finalizing its paused segment",
                            ));
                        }
                        // A pause is an intentional gap in the recorded timeline.
                        source_sequence = frame.sequence();
                        capture_anchor = frame.captured_at();
                        media_anchor_ms = media_duration_ms;
                        active_segment = Some(begin_resumed_segment(
                            &mut encoder,
                            &mut converter,
                            &frame,
                            SegmentStart {
                                path,
                                index: next_segment_index,
                                start_ms: media_duration_ms,
                                format: video_format,
                                nominal_duration,
                            },
                            progress,
                        )?);
                        capture_manifest.frame(
                            &frame,
                            frame_count,
                            next_segment_index,
                            media_duration_ms,
                            width,
                            height,
                        )?;
                        next_segment_index = next_segment_index.saturating_add(1);
                        frame_count = frame_count.saturating_add(1);
                        Ok(())
                    })();
                    match result {
                        Ok(()) => {
                            let _ = acknowledged.send(Ok(()));
                        }
                        Err(error) => {
                            let _ = acknowledged.send(Err(error.clone()));
                            return Err(error);
                        }
                    }
                }
                ShowcaseProducerEvent::Frame(frame) => {
                    if active_segment.is_none() {
                        return Err(capture_error(
                            "showcase received an unacknowledged frame while paused",
                        ));
                    }
                    let elapsed_ms = media_anchor_ms.saturating_add(
                        u64::try_from(
                            frame
                                .captured_at()
                                .saturating_duration_since(capture_anchor)
                                .as_millis(),
                        )
                        .unwrap_or(u64::MAX),
                    );
                    if audio_duration_ms.is_some_and(|limit| elapsed_ms >= limit) {
                        *lock_unpoisoned(terminal_reason) =
                            Some(json!({"code":"recording_audio_duration_ended"}));
                        break;
                    }
                    source_gaps = source_gaps.saturating_add(
                        frame
                            .sequence()
                            .saturating_sub(source_sequence)
                            .saturating_sub(1),
                    );
                    source_sequence = frame.sequence();
                    let segment_start_ms = active_segment
                        .as_ref()
                        .expect("active segment checked above")
                        .start_ms;
                    if elapsed_ms.saturating_sub(segment_start_ms) >= SEGMENT_DURATION_MS {
                        // One audio epoch belongs to the first video segment. Keep
                        // this invariant local even if grant policy later expands.
                        if audio_owner.is_some() {
                            *lock_unpoisoned(terminal_reason) =
                                Some(json!({"code":"recording_audio_segment_ended"}));
                            break;
                        }
                        let segment = active_segment.take().expect("active segment checked above");
                        let tail_duration = u32::try_from(
                            elapsed_ms
                                .saturating_sub(segment.start_ms)
                                .saturating_sub(segment.pending.start_time),
                        )
                        .unwrap_or(u32::MAX)
                        .max(1);
                        let mut current_progress = lock_unpoisoned(progress);
                        media_duration_ms = finalize_active_segment(
                            segment,
                            tail_duration,
                            video_format,
                            &mut current_progress,
                            None,
                        )?;
                        encoder.force_intra_frame();
                        let stream = encode_frame(&mut encoder, &mut converter, &frame)?;
                        active_segment = Some(begin_segment(
                            &stream,
                            path,
                            next_segment_index,
                            elapsed_ms,
                            video_format,
                            nominal_duration,
                            &mut current_progress,
                        )?);
                        drop(current_progress);
                        capture_manifest.frame(
                            &frame,
                            frame_count,
                            next_segment_index,
                            elapsed_ms,
                            width,
                            height,
                        )?;
                        next_segment_index = next_segment_index.saturating_add(1);
                        frame_count = frame_count.saturating_add(1);
                        continue;
                    }

                    age_at_encoder.push(frame.captured_at().elapsed());
                    let start = std::time::Instant::now();
                    let stream = encode_frame(&mut encoder, &mut converter, &frame)?;
                    let encode_elapsed = start.elapsed();
                    encoding.push(encode_elapsed);
                    backpressure_tracker.record_encoded(encode_elapsed)?;
                    let mux_start = std::time::Instant::now();
                    let segment = active_segment
                        .as_mut()
                        .expect("active segment checked above");
                    let Some(mut current) =
                        pending_sample(&stream, elapsed_ms.saturating_sub(segment.start_ms))?
                    else {
                        empty_samples = empty_samples.saturating_add(1);
                        continue;
                    };
                    current.start_time = current
                        .start_time
                        .max(segment.pending.start_time.saturating_add(1));
                    let sample_duration =
                        u32::try_from(current.start_time - segment.pending.start_time)
                            .unwrap_or(u32::MAX)
                            .max(1);
                    capture_manifest.frame(
                        &frame,
                        frame_count,
                        segment.index,
                        segment.start_ms.saturating_add(current.start_time),
                        width,
                        height,
                    )?;
                    let pending = std::mem::replace(&mut segment.pending, current);
                    write_sample(&mut segment.writer, pending, sample_duration)?;
                    mux.push(mux_start.elapsed());
                    segment.final_duration = sample_duration;
                    segment.frame_count = segment.frame_count.saturating_add(1);
                    frame_count = frame_count.saturating_add(1);
                }
            }
        }
        Ok(())
    })();
    let audio_buffer = if let Some(owner) = audio_owner.as_mut() {
        let buffer = owner.finish();
        lock_unpoisoned(progress).audio =
            Some(json!({"mode":"target_process_tree","worker":owner.evidence()}));
        buffer.map(Some).map_err(audio_error)
    } else {
        Ok(None)
    };
    let audio_buffer = match (video_result, audio_buffer) {
        (Err(video), Err(mut cleanup)) => {
            cleanup
                .message
                .push_str(&format!("; video encoder failed: {}", video.message));
            return Err(cleanup);
        }
        (Err(video), Ok(_)) => return Err(video),
        (Ok(()), buffer) => buffer?,
    };
    if startup_cancelled() {
        return Err(capture_error(
            "recording startup was interrupted before media publication",
        ));
    }
    if let Some(segment) = active_segment {
        let tail_duration = segment.final_duration;
        let mut current_progress = lock_unpoisoned(progress);
        media_duration_ms = finalize_active_segment(
            segment,
            tail_duration,
            video_format,
            &mut current_progress,
            audio_buffer,
        )?;
    }
    let current_progress = lock_unpoisoned(progress);
    let segments = current_progress.segments.clone();
    let backpressure_snapshot = current_progress.backpressure.snapshot();
    let queue_full = backpressure_snapshot.queue_full_drops;
    drop(current_progress);
    let mut capture_provenance = capture_manifest.finish(frame_count)?;
    capture_provenance["backpressure"] = backpressure_snapshot.to_json();
    capture_provenance["frame_delivery"] = json!({
        "missing_source_sequences": source_gaps,
        "empty_encoder_samples": empty_samples,
        "queue_full_offers": queue_full,
        "age_at_encoder": age_at_encoder.report(),
        "convert_and_encode": encoding.report(),
        "manifest_and_mux": mux.report(),
    });
    if let Some(latest) = latest {
        capture_provenance["frame_delivery"]["frame_policy"] = json!("latest");
        capture_provenance["frame_delivery"]["pending_frames_replaced"] = json!(latest.replaced());
    }
    let timeline = lock_unpoisoned(progress).input.take();
    if let Some(timeline) = timeline {
        capture_provenance["input_timeline"] = timeline.finish(path)?;
    }
    let manifest_path = manifest_output_path(path);
    let state = json!({
        "active": false,
        "backend": "embedded-openh264",
        "path": path.to_string_lossy(),
        "manifest_path": manifest_path.to_string_lossy(),
        "width": width,
        "height": height,
        "fps": fps,
        "frames": frame_count,
        "duration_ms": media_duration_ms,
        "finalized": true,
        "segments": segments,
        "current_partial": Value::Null,
        "capture_provenance": capture_provenance,
        "audio": lock_unpoisoned(progress).audio,
    });
    write_manifest(&manifest_path, &state)?;
    Ok(state)
}

fn audio_error(error: process_audio::AudioLifecycleError) -> ShowcaseError {
    ShowcaseError::new(
        if error == process_audio::AudioLifecycleError::CleanupUnknown {
            ShowcaseErrorCode::CleanupUnknown
        } else {
            ShowcaseErrorCode::CaptureFailed
        },
        error.to_string(),
    )
}

fn receive_first_frame(
    frames: &mut mpsc::Receiver<ShowcaseProducerEvent>,
    startup_cancelled: &StartCancellation,
) -> ShowcaseResult<FirstShowcaseFrame> {
    loop {
        if startup_cancelled() {
            return Err(capture_error("recording startup was interrupted"));
        }
        let event = match frames.try_recv() {
            Ok(event) => event,
            Err(mpsc::error::TryRecvError::Empty) => {
                std::thread::sleep(std::time::Duration::from_millis(2));
                continue;
            }
            Err(mpsc::error::TryRecvError::Disconnected) => break,
        };
        match event {
            ShowcaseProducerEvent::AudioEnded => {
                return Err(capture_error("audio ended before first video frame"));
            }
            ShowcaseProducerEvent::Frame(frame) => {
                return Ok(FirstShowcaseFrame {
                    frame,
                    resumed_acknowledgement: None,
                });
            }
            ShowcaseProducerEvent::ResumedFrame(frame, acknowledged) => {
                return Ok(FirstShowcaseFrame {
                    frame,
                    resumed_acknowledgement: Some(acknowledged),
                });
            }
            ShowcaseProducerEvent::Paused(acknowledged) => {
                let _ = acknowledged.send(Ok(()));
            }
        }
    }
    Err(capture_error("no showcase frame available"))
}

fn encode_frame<'encoder>(
    encoder: &'encoder mut Encoder,
    converter: &mut FrameConverter,
    frame: &LiveObservationFrame,
) -> ShowcaseResult<openh264::encoder::EncodedBitStream<'encoder>> {
    encoder
        .encode(&converter.convert(frame.bgra(), frame.dimensions())?)
        .map_err(capture_error)
}

fn begin_segment(
    stream: &openh264::encoder::EncodedBitStream<'_>,
    path: &Path,
    index: u32,
    start_ms: u64,
    format: VideoFormat,
    nominal_duration: u32,
    progress: &mut ShowcaseProgress,
) -> ShowcaseResult<ActiveSegment> {
    begin_segment_with_limit(
        stream,
        SegmentStart {
            path,
            index,
            start_ms,
            format,
            nominal_duration,
        },
        progress,
        u64::MAX,
    )
}

fn begin_segment_with_limit(
    stream: &openh264::encoder::EncodedBitStream<'_>,
    start: SegmentStart<'_>,
    progress: &mut ShowcaseProgress,
    output_limit: u64,
) -> ShowcaseResult<ActiveSegment> {
    let SegmentStart {
        path,
        index,
        start_ms,
        format,
        nominal_duration,
    } = start;
    let segment_path = segment_output_path(path, index);
    let partial_path = partial_segment_path(&segment_path);
    let (sps, pps) = parameter_sets(stream)?;
    let pending = pending_sample(stream, 0)?
        .ok_or_else(|| capture_error("OpenH264 omitted a segment's first video sample"))?;
    ensure_final_path_available(&segment_path)?;
    let writer = start_segment_writer(
        &partial_path,
        format.width,
        format.height,
        sps,
        pps,
        output_limit,
    )?;
    progress.current_partial = Some(partial_path.clone());
    Ok(ActiveSegment {
        index,
        path: segment_path,
        partial_path,
        start_ms,
        frame_count: 1,
        final_duration: nominal_duration,
        writer,
        pending,
    })
}

fn begin_resumed_segment(
    encoder: &mut Encoder,
    converter: &mut FrameConverter,
    frame: &LiveObservationFrame,
    start: SegmentStart<'_>,
    progress: &Mutex<ShowcaseProgress>,
) -> ShowcaseResult<ActiveSegment> {
    encoder.force_intra_frame();
    let stream = encode_frame(encoder, converter, frame)?;
    let mut progress = lock_unpoisoned(progress);
    begin_segment(
        &stream,
        start.path,
        start.index,
        start.start_ms,
        start.format,
        start.nominal_duration,
        &mut progress,
    )
}

fn finalize_active_segment(
    mut segment: ActiveSegment,
    tail_duration: u32,
    format: VideoFormat,
    progress: &mut ShowcaseProgress,
    audio: Option<audio_track::AacTrackBuffer>,
) -> ShowcaseResult<u64> {
    let segment_duration_ms = segment
        .pending
        .start_time
        .saturating_add(u64::from(tail_duration));
    write_sample(&mut segment.writer, segment.pending, tail_duration)?;
    if let Some(audio) = audio {
        let receipt = audio
            .append_after_single_video_track(&mut segment.writer)
            .map_err(capture_error)?;
        if let Some(state) = progress.audio.as_mut() {
            state["codec"] = json!(receipt);
        }
    }
    finalize_segment(segment.writer, &segment.partial_path, &segment.path)?;
    let end_ms = segment.start_ms.saturating_add(segment_duration_ms);
    progress.current_partial = None;
    progress.segments.push(segment_state(
        segment.index,
        &segment.path,
        segment.start_ms,
        segment_duration_ms,
        segment.frame_count,
        format,
    ));
    Ok(end_ms)
}

fn pause_tail_duration(segment: &ActiveSegment, nominal_duration: u32) -> u32 {
    // A nominal final sample must not push a pause-finalized segment beyond
    // the normal five-minute boundary.
    let remaining_ms = SEGMENT_DURATION_MS
        .saturating_sub(segment.pending.start_time)
        .max(1);
    nominal_duration.min(u32::try_from(remaining_ms).unwrap_or(u32::MAX))
}

fn start_segment_writer(
    path: &Path,
    width: u32,
    height: u32,
    sps: Vec<u8>,
    pps: Vec<u8>,
    output_limit: u64,
) -> ShowcaseResult<Mp4Writer<BoundedRecordingOutput<File>>> {
    create_partial_file(path, |file| {
        let mut writer = Mp4Writer::write_start(
            BoundedRecordingOutput::new(file, output_limit).map_err(capture_error)?,
            &Mp4Config {
                major_brand: fourcc("isom")?,
                minor_version: 512,
                compatible_brands: vec![fourcc("isom")?, fourcc("iso2")?, fourcc("avc1")?],
                timescale: 1000,
            },
        )
        .map_err(capture_error)?;
        writer
            .add_track(
                &AvcConfig {
                    width: width as u16,
                    height: height as u16,
                    seq_param_set: sps,
                    pic_param_set: pps,
                }
                .into(),
            )
            .map_err(capture_error)?;
        Ok(writer)
    })
}

fn create_partial_file<T>(
    path: &Path,
    initialize: impl FnOnce(File) -> ShowcaseResult<T>,
) -> ShowcaseResult<T> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(capture_error)?;
    }
    let file = File::options()
        .write(true)
        .create_new(true)
        .open(path)
        .map_err(capture_error)?;
    match initialize(file) {
        Ok(initialized) => Ok(initialized),
        Err(error) => match std::fs::remove_file(path) {
            Ok(()) => Err(error),
            Err(cleanup_error) if cleanup_error.kind() == std::io::ErrorKind::NotFound => {
                Err(error)
            }
            Err(cleanup_error) => Err(capture_error(format!(
                "{}; failed to remove incomplete partial {}: {cleanup_error}",
                error.message,
                path.display()
            ))),
        },
    }
}

fn finalize_segment(
    mut writer: Mp4Writer<BoundedRecordingOutput<File>>,
    partial_path: &Path,
    final_path: &Path,
) -> ShowcaseResult<()> {
    writer.write_end().map_err(capture_error)?;
    let file = writer.into_writer().into_inner();
    file.sync_all().map_err(capture_error)?;
    drop(file);
    publish_without_overwrite(partial_path, final_path)
}

fn publish_without_overwrite(partial_path: &Path, final_path: &Path) -> ShowcaseResult<()> {
    // Both paths live in the same output directory. Linking the fully synced
    // partial into its final name is an atomic create-if-absent operation on
    // supported filesystems, unlike rename which replaces an existing target
    // on Unix. If the filesystem cannot provide that guarantee, fail closed.
    std::fs::hard_link(partial_path, final_path).map_err(|error| {
        capture_error(format!(
            "publish {} without overwriting an existing output: {error}",
            final_path.display()
        ))
    })?;
    std::fs::remove_file(partial_path).map_err(|error| {
        capture_error(format!(
            "published {} but failed to remove partial {}: {error}",
            final_path.display(),
            partial_path.display()
        ))
    })
}

fn ensure_final_path_available(path: &Path) -> ShowcaseResult<()> {
    if path.exists() {
        return Err(capture_error(format!(
            "showcase segment already exists: {}",
            path.display()
        )));
    }
    Ok(())
}

fn segment_output_path(path: &Path, index: u32) -> PathBuf {
    if index == 0 {
        return path.to_path_buf();
    }
    let stem = path
        .file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or("showcase");
    path.with_file_name(format!("{stem}-{:04}.mp4", index + 1))
}

fn partial_segment_path(path: &Path) -> PathBuf {
    let stem = path
        .file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or("showcase");
    path.with_file_name(format!("{stem}.partial.mp4"))
}

fn manifest_output_path(path: &Path) -> PathBuf {
    let stem = path
        .file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or("showcase");
    path.with_file_name(format!("{stem}.manifest.json"))
}

fn write_manifest(path: &Path, manifest: &Value) -> ShowcaseResult<()> {
    ensure_final_path_available(path)?;
    let stem = path
        .file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or("showcase.manifest");
    let partial_path = path.with_file_name(format!("{stem}.partial.json"));
    let mut file = File::options()
        .write(true)
        .create_new(true)
        .open(&partial_path)
        .map_err(capture_error)?;
    serde_json::to_writer_pretty(&mut file, manifest).map_err(capture_error)?;
    file.write_all(b"\n").map_err(capture_error)?;
    file.sync_all().map_err(capture_error)?;
    drop(file);
    publish_without_overwrite(&partial_path, path)
}

fn segment_state(
    index: u32,
    path: &Path,
    start_ms: u64,
    duration_ms: u64,
    frames: u64,
    format: VideoFormat,
) -> ShowcaseSegment {
    ShowcaseSegment {
        index,
        path: path.to_path_buf(),
        start_ms,
        duration_ms,
        frames,
        width: format.width,
        height: format.height,
        fps: format.fps,
        finalized: true,
    }
}

fn pending_sample(
    stream: &openh264::encoder::EncodedBitStream<'_>,
    start_time: u64,
) -> ShowcaseResult<Option<PendingSample>> {
    let bytes = avcc_sample(stream)?;
    Ok((!bytes.is_empty()).then(|| PendingSample {
        start_time,
        is_sync: matches!(stream.frame_type(), FrameType::IDR | FrameType::I),
        bytes,
    }))
}

fn write_sample<W: std::io::Write + std::io::Seek>(
    writer: &mut Mp4Writer<W>,
    sample: PendingSample,
    duration: u32,
) -> ShowcaseResult<()> {
    writer
        .write_sample(
            1,
            &Mp4Sample {
                start_time: sample.start_time,
                duration,
                rendering_offset: 0,
                is_sync: sample.is_sync,
                bytes: sample.bytes.into(),
            },
        )
        .map_err(capture_error)
}

fn parameter_sets(
    stream: &openh264::encoder::EncodedBitStream<'_>,
) -> ShowcaseResult<(Vec<u8>, Vec<u8>)> {
    let mut sps = None;
    let mut pps = None;
    visit_nals(stream, |nal| match nal.first().map(|byte| byte & 0x1f) {
        Some(7) => sps = Some(nal.to_vec()),
        Some(8) => pps = Some(nal.to_vec()),
        _ => {}
    });
    Ok((
        sps.ok_or_else(|| capture_error("OpenH264 omitted SPS"))?,
        pps.ok_or_else(|| capture_error("OpenH264 omitted PPS"))?,
    ))
}

fn avcc_sample(stream: &openh264::encoder::EncodedBitStream<'_>) -> ShowcaseResult<Vec<u8>> {
    let mut sample = Vec::new();
    let mut overflow = false;
    visit_nals(stream, |nal| {
        if !matches!(nal.first().map(|byte| byte & 0x1f), Some(7 | 8)) {
            if let Ok(length) = u32::try_from(nal.len()) {
                sample.extend_from_slice(&length.to_be_bytes());
                sample.extend_from_slice(nal);
            } else {
                overflow = true;
            }
        }
    });
    if overflow {
        return Err(capture_error("H.264 NAL exceeds the MP4 sample limit"));
    }
    Ok(sample)
}

fn visit_nals(stream: &openh264::encoder::EncodedBitStream<'_>, mut visitor: impl FnMut(&[u8])) {
    for layer_index in 0..stream.num_layers() {
        let Some(layer) = stream.layer(layer_index) else {
            continue;
        };
        for nal_index in 0..layer.nal_count() {
            if let Some(nal) = layer.nal_unit(nal_index).and_then(strip_start_code) {
                visitor(nal);
            }
        }
    }
}

fn strip_start_code(nal: &[u8]) -> Option<&[u8]> {
    if nal.starts_with(&[0, 0, 0, 1]) {
        Some(&nal[4..])
    } else if nal.starts_with(&[0, 0, 1]) {
        Some(&nal[3..])
    } else {
        None
    }
}

fn fit_dimensions(width: u32, height: u32) -> (u32, u32) {
    fit_dimensions_with_bounds(width, height, MAX_WIDTH, MAX_HEIGHT)
}

pub fn fit_dimensions_with_bounds(
    width: u32,
    height: u32,
    max_width: u32,
    max_height: u32,
) -> (u32, u32) {
    let scale = (max_width as f64 / f64::from(width))
        .min(max_height as f64 / f64::from(height))
        .min(1.0);
    let width = ((f64::from(width) * scale) as u32).max(2) & !1;
    let height = ((f64::from(height) * scale) as u32).max(2) & !1;
    (width, height)
}

pub fn resize_bgra(
    source: &[u8],
    source_width: u32,
    source_height: u32,
    width: u32,
    height: u32,
) -> Vec<u8> {
    if (source_width, source_height) == (width, height) {
        return source.to_vec();
    }
    let mut output = vec![0; width as usize * height as usize * 4];
    for y in 0..height {
        let source_y = y.saturating_mul(source_height) / height;
        for x in 0..width {
            let source_x = x.saturating_mul(source_width) / width;
            let source_index = (source_y as usize * source_width as usize + source_x as usize) * 4;
            let output_index = (y as usize * width as usize + x as usize) * 4;
            output[output_index..output_index + 4]
                .copy_from_slice(&source[source_index..source_index + 4]);
        }
    }
    output
}

pub fn resize_bgra_if_needed<'a>(
    source: &'a [u8],
    source_width: u32,
    source_height: u32,
    width: u32,
    height: u32,
) -> Cow<'a, [u8]> {
    if (source_width, source_height) == (width, height) {
        Cow::Borrowed(source)
    } else {
        Cow::Owned(resize_bgra(
            source,
            source_width,
            source_height,
            width,
            height,
        ))
    }
}

fn fourcc(value: &str) -> ShowcaseResult<FourCC> {
    value.parse().map_err(capture_error)
}

fn capture_error(error: impl std::fmt::Display) -> ShowcaseError {
    ShowcaseError::new(ShowcaseErrorCode::CaptureFailed, error.to_string())
}

#[cfg(test)]
mod tests;
