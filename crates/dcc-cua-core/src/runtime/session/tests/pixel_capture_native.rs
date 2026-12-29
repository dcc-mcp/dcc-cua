// Test-only model of OS acquisition, provider/target reads and the PNG sink.
// The capture function, validation bodies and both publication prefixes are
// compiled unchanged from production. No native API/Host is linked or run.
use crate::pixel_timing::{PixelObservationPhase as PixelPhase, PixelObservationTimer};
use rstest::rstest;
use std::cell::RefCell;
use std::collections::VecDeque;
use std::future::Future;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Backend {
    Wgc,
    Visible,
    Overlay,
    OverlayChanged,
    OverlayUnavailable,
    WgcFailure,
    ContentThenVisible,
    VisibleThenContent,
    WgcGeometryFailure,
    WgcReadbackGeometryFailure,
    WgcActualShapeDrift,
    WgcDwm,
}
struct Native {
    backend: Backend,
    evidence: VecDeque<dcc_cua_platform_windows::ExactWindowPixelEvidence>,
    trace: Vec<&'static str>,
}
thread_local! { static OS: RefCell<Native> = RefCell::new(Native { backend: Backend::Wgc, evidence: VecDeque::new(), trace: vec![] }); }
thread_local! {
    static LAST_NATIVE_EVIDENCE: RefCell<Option<dcc_cua_platform_windows::ExactWindowPixelEvidence>> = const { RefCell::new(None) };
    static FINAL_NATIVE_OVERRIDE: RefCell<Option<dcc_cua_platform_windows::ExactWindowNativeState>> = const { RefCell::new(None) };
    static FOREGROUND: std::cell::Cell<bool> = const { std::cell::Cell::new(true) };
    static LOCK_AFTER_CROP: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}
static EXACT_WINDOW_CAPTURE_GENERATION: AtomicU64 = AtomicU64::new(1);
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ComputerUseErrorCode {
    InvalidAction,
    InvalidTarget,
    StaleObservation,
    TargetMinimized,
    TargetUnavailable,
    CaptureFailed,
    BlankCapture,
    BackendUnavailable,
    MissingWindow,
    InteractiveDesktopUnavailable,
}
#[derive(Debug)]
struct ComputerUseError {
    code: ComputerUseErrorCode,
    message: String,
    details: Option<Box<ComputerUseErrorDetails>>,
}
#[derive(Debug, Default)]
struct ComputerUseErrorDetails {
    capture: Option<ComputerUseCaptureDiagnostic>,
    phase: Option<ComputerUseErrorPhase>,
    local_session_invalidated: Option<bool>,
    session_remains_active: Option<bool>,
}
#[derive(Debug)]
enum ComputerUseErrorPhase {
    EvidenceDispatch,
}
impl ComputerUseError {
    fn new(code: ComputerUseErrorCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            details: None,
        }
    }
    fn with_details(mut self, details: ComputerUseErrorDetails) -> Self {
        self.details = Some(Box::new(details));
        self
    }
}
type ComputerUseResult<T> = Result<T, ComputerUseError>;
type ComputerUseScreenshot = ExactWindowCapture;
#[derive(Clone)]
struct WindowTarget {
    pid: u32,
    window_id: u64,
    bounds: [i32; 4],
    is_minimized: bool,
    is_on_screen: bool,
    is_foreground: bool,
}
struct SessionExecutionFence;
impl SessionExecutionFence {
    fn begin_capture_exclusion(&self) -> Result<(), String> {
        Ok(())
    }
}
fn map_indicator_error(_: &str, _: String) -> ComputerUseError {
    ComputerUseError::new(ComputerUseErrorCode::CaptureFailed, "indicator")
}
mod interactive_desktop {
    pub fn require_exact_window_observation_available() -> super::ComputerUseResult<()> {
        if super::LOCK_AFTER_CROP.get()
            && super::OS.with_borrow(|os| os.trace.contains(&"strict visible"))
        {
            return Err(super::ComputerUseError::new(
                super::ComputerUseErrorCode::InteractiveDesktopUnavailable,
                "synthetic desktop lock",
            ));
        }
        Ok(())
    }
}
mod tokio {
    pub mod task {
        pub fn spawn_blocking<T>(
            operation: impl FnOnce() -> T,
        ) -> std::future::Ready<Result<T, String>> {
            std::future::ready(Ok(operation()))
        }
    }
}
fn encode_bgra_to_png(_: &[u8], _: u32, _: u32) -> ComputerUseResult<Vec<u8>> {
    OS.with_borrow_mut(|os| os.trace.push("encode"));
    Ok(vec![1]) // encoding sink, not PNG correctness/native acceptance
}
pub(crate) mod capture_diagnostics {
    use super::*;
    pub struct PixelBufferDiagnostics;
    pub struct EncodedPixelFrame {
        pub data: Vec<u8>,
        pub frame_digest: Option<u64>,
        pub diagnostics: Option<PixelBufferDiagnostics>,
    }
    pub(crate) use super::FramePurpose;
    pub fn prepare_exact_visible_frame(
        bgra: &[u8],
        width: u32,
        height: u32,
        _redacted: bool,
        enabled: bool,
        elapsed: Duration,
        purpose: FramePurpose,
    ) -> ComputerUseResult<EncodedPixelFrame> {
        prepare_exact_frame(bgra, width, height, enabled, elapsed, purpose)
    }
    pub fn prepare_exact_frame(
        bgra: &[u8],
        width: u32,
        height: u32,
        enabled: bool,
        _: Duration,
        purpose: FramePurpose,
    ) -> ComputerUseResult<EncodedPixelFrame> {
        // Hashes/PNG correctness use the real pure module's separate tests.
        Ok(EncodedPixelFrame {
            data: if purpose == FramePurpose::Publication {
                encode_bgra_to_png(bgra, width, height)?
            } else {
                Vec::new()
            },
            frame_digest: (purpose == FramePurpose::Publication).then_some(0),
            diagnostics: enabled.then_some(PixelBufferDiagnostics),
        })
    }
}
struct ComputerUseSession {
    snapshot_device: dcc_cua_platform_windows::SnapshotDevice,
    execution_fence: Option<SessionExecutionFence>,
    active: bool,
    diff_baseline: Option<()>,
    escalated: bool,
    target: Option<WindowTarget>,
    publications: usize,
}
impl ComputerUseSession {
    fn invalidate_action_observations(&mut self) {}
    async fn require_observed_target_available(&self) -> ComputerUseResult<WindowTarget> {
        Ok(self.target.clone().unwrap())
    }
    async fn revalidate_observed_exact_publication_target(
        &self,
        _: &WindowTarget,
    ) -> ComputerUseResult<WindowTarget> {
        Ok(self.target.clone().unwrap())
    }
    async fn visual_fallback_accessibility(&self, _: &WindowTarget, _: u32, _: u32, _: &str) {
        OS.with_borrow_mut(|os| os.trace.push("accessibility"));
    }
}
fn block_on<F: Future>(future: F) -> F::Output {
    let mut future = std::pin::pin!(future);
    let mut context = std::task::Context::from_waker(std::task::Waker::noop());
    match future.as_mut().poll(&mut context) {
        std::task::Poll::Ready(result) => result,
        _ => panic!("modeled OS must complete"),
    }
}
fn evidence() -> dcc_cua_platform_windows::ExactWindowPixelEvidence {
    use dcc_cua_platform_windows::*;
    ExactWindowPixelEvidence {
        process_id: 42,
        window_handle: 77,
        bounds: [0, 0, 800, 600],
        visible_bounds: [0, 0, 800, 600],
        dpi: 96,
        visible: true,
        minimized: false,
        unobscured: true,
        visibility_failure: None,
        instance: ExactWindowPixelInstanceEvidence {
            process_creation_time_100ns: 1001,
            window_thread_id: 7,
            window_class_hash: 99,
            owner_window_handle: 0,
        },
    }
}
fn session() -> (ComputerUseSession, WindowTarget) {
    let target = WindowTarget {
        pid: 42,
        window_id: 77,
        bounds: [0, 0, 800, 600],
        is_minimized: false,
        is_on_screen: true,
        is_foreground: true,
    };
    (
        ComputerUseSession {
            execution_fence: None,
            active: true,
            diff_baseline: None,
            escalated: true,
            target: Some(target.clone()),
            publications: 0,
            snapshot_device: Default::default(),
        },
        target,
    )
}

#[rstest]
fn target_identity_failures_clear_the_observation_diff_baseline() {
    for code in [
        ComputerUseErrorCode::InvalidTarget,
        ComputerUseErrorCode::MissingWindow,
        ComputerUseErrorCode::TargetUnavailable,
    ] {
        let (mut session, _) = session();
        session.diff_baseline = Some(());
        let result = session.finish_observation_sensitive_attempt::<()>(Err(
            ComputerUseError::new(code, "simulated lost target"),
        ));
        assert!(result.is_err());
        assert!(session.diff_baseline.is_none());
    }
    let (mut session, _) = session();
    session.diff_baseline = Some(());
    assert!(session.finish_observation_sensitive_attempt(Ok(())).is_ok());
    assert!(session.diff_baseline.is_some());
}

#[rstest]
fn owned_pixel_mode_switch_discards_the_pair_and_recaptures_two_strict_frames() {
    for backend in [Backend::ContentThenVisible, Backend::VisibleThenContent] {
        let mut a = evidence();
        a.instance.owner_window_handle = 1234;
        OS.set(Native {
            backend,
            evidence: [a; 8].into(),
            trace: vec![],
        });
        let (mut session, target) = session();
        session.execution_fence = Some(SessionExecutionFence);
        let phases = std::sync::Mutex::new(Vec::new());
        let result = block_on(session.capture_window_pixels_with_diagnostics(
            &target,
            PixelObservationRoute::ExplicitPixelsOnly,
            true,
            PixelObservationTimer::new(&|phase, _| phases.lock().unwrap().push(phase)),
        ));
        use PixelPhase::*;
        assert_eq!(*phases.lock().unwrap(), [
            CaptureExclusion, ValidationCapture, TargetRefresh, PublicationTarget, PublicationCapture,
            PublicationTarget, ValidationCapture, TargetRefresh, PublicationTarget, PublicationCapture,
        ]);
        let capture = result.expect("the original mixed-mode pair must be discarded");
        assert_eq!(session.publications, 1);
        assert_eq!(
            capture.mode,
            ExactWindowPixelCaptureMode::VisibleDesktopCrop
        );
        assert!(capture.diagnostics.is_some());
        OS.with_borrow(|os| {
            assert!(os.evidence.is_empty());
            assert_eq!(
                os.trace
                    .iter()
                    .filter(|step| **step == "strict visible")
                    .count(),
                2
            );
            assert_eq!(os.trace.iter().filter(|step| **step == "encode").count(), 2);
        });
    }
}

#[rstest]
fn mode_recapture_requires_explicit_clear_foreground_owned_pixels() {
    use dcc_cua_platform_windows::VisibleWindowCaptureReason::RootOverlap;
    for case in 0..7 {
        let mut a = evidence();
        a.instance.owner_window_handle = 1234;
        let (mut session, mut target) = session();
        let mut path = Some(PixelObservationRoute::ExplicitPixelsOnly);
        let mut samples = [a; 4];
        match case {
            0 => samples = [evidence(); 4],
            1 => target.is_foreground = false,
            2 => path = Some(PixelObservationRoute::AccessibilityTimeoutDegraded),
            3 => path = Some(PixelObservationRoute::AccessibilityUnavailableDegraded),
            4 => path = None,
            5 | 6 => {
                let mut blocked = retained_visibility_failure(RootOverlap);
                blocked.instance = a.instance;
                samples[case - 5] = blocked;
            }
            _ => unreachable!(),
        }
        OS.set(Native {
            backend: Backend::ContentThenVisible,
            evidence: samples.into(),
            trace: vec![],
        });
        let result = publish(&mut session, &target, path);
        assert_eq!(
            result.err().unwrap().code,
            ComputerUseErrorCode::StaleObservation
        );
        assert_eq!(session.publications, 0);
        assert!(!OS.with_borrow(|os| os.trace.contains(&"strict visible")));
    }
}

#[rstest]
fn recapture_never_crosses_native_identity_geometry_or_visibility_changes() {
    use dcc_cua_platform_windows::VisibleWindowCaptureReason::RootOverlap;
    let mut a = evidence();
    a.instance.owner_window_handle = 1234;
    for sample in 4..8 {
        for component in 0..12 {
            let mut b = a;
            match component {
                0 => b.process_id += 1,
                1 => b.window_handle += 1,
                2 => b.instance.process_creation_time_100ns += 1,
                3 => b.instance.window_thread_id += 1,
                4 => b.instance.window_class_hash += 1,
                5 => b.instance.owner_window_handle += 1,
                6 => b.bounds[0] += 1,
                7 => b.visible_bounds[2] += 1,
                8 => b.dpi += 1,
                9 => b.minimized = true,
                10 => b.visible = false,
                11 => {
                    b = retained_visibility_failure(RootOverlap);
                    b.instance = a.instance;
                }
                _ => unreachable!(),
            }
            let mut samples = [a; 8];
            samples[sample..].fill(b);
            OS.set(Native {
                backend: Backend::ContentThenVisible,
                evidence: samples.into(),
                trace: vec![],
            });
            let (mut session, target) = session();
            let error = publish(
                &mut session,
                &target,
                Some(PixelObservationRoute::ExplicitPixelsOnly),
            )
            .err()
            .expect("a different instance must never supply fresh pixels");
            if component == 11 {
                assert_eq!(error.code, ComputerUseErrorCode::CaptureFailed);
                assert_eq!(
                    error.details.unwrap().capture.unwrap().reason,
                    ComputerUseCaptureReason::RootOverlap
                );
            }
            assert_eq!(
                session.publications, 0,
                "sample={sample}, component={component}"
            );
        }
    }
}

#[rstest]
fn mode_recapture_stops_on_lost_native_foreground_or_locked_desktop() {
    for locked in [false, true] {
        let mut a = evidence();
        a.instance.owner_window_handle = 1234;
        OS.set(Native {
            backend: Backend::VisibleThenContent,
            evidence: [a; 8].into(),
            trace: vec![],
        });
        FOREGROUND.set(locked);
        LOCK_AFTER_CROP.set(locked);
        let (mut session, target) = session();
        let result = publish(
            &mut session,
            &target,
            Some(PixelObservationRoute::ExplicitPixelsOnly),
        );
        FOREGROUND.set(true);
        LOCK_AFTER_CROP.set(false);
        let expected = if locked {
            ComputerUseErrorCode::InteractiveDesktopUnavailable
        } else {
            ComputerUseErrorCode::StaleObservation
        };
        assert_eq!(result.err().unwrap().code, expected);
        assert_eq!(session.publications, 0);
        assert_eq!(
            OS.with_borrow(|os| os
                .trace
                .iter()
                .filter(|step| **step == "strict visible")
                .count()),
            usize::from(locked),
        );
    }
}

#[rstest]
fn mode_recapture_cannot_reuse_or_go_behind_a_discarded_generation() {
    let mut a = evidence();
    a.instance.owner_window_handle = 1234;
    for extra in [0, 1] {
        OS.set(Native {
            backend: Backend::Visible,
            evidence: [a; 2].into(),
            trace: vec![],
        });
        // The outer attempt and its verified crop allocate consecutive values.
        let anchor = EXACT_WINDOW_CAPTURE_GENERATION.load(Ordering::Relaxed) + 1 + extra;
        let result = block_on(capture_exact_window_with_diagnostics(
            42,
            77,
            false,
            FramePurpose::Publication,
            Some((a, anchor)),
            Default::default(),
        ));
        assert_eq!(
            result.err().unwrap().code,
            ComputerUseErrorCode::StaleObservation
        );
        assert!(!OS.with_borrow(|os| os.trace.contains(&"encode")));
    }
}

#[rstest]
fn first_capture_instance_drift_cannot_reach_publication() {
    let mut failures = Vec::new();
    for backend in [Backend::Wgc, Backend::Visible, Backend::WgcFailure] {
        let a = evidence();
        let mut b = a;
        b.instance.process_creation_time_100ns += 1;
        OS.set(Native {
            backend,
            evidence: [a, b, b, b].into(),
            trace: vec![],
        });
        let (mut session, target) = session();
        let result = block_on(
            session.capture_window_pixels(&target, PixelObservationRoute::ExplicitPixelsOnly),
        );
        println!(
            "{backend:?}: first A->B, then B->B, result={:?}, publications={}, trace={:?}",
            result.as_ref().err(),
            session.publications,
            OS.with_borrow(|os| os.trace.clone())
        );
        if result.as_ref().err().map(|e| e.code) != Some(ComputerUseErrorCode::StaleObservation)
            || session.publications != 0
        {
            failures.push(backend);
        }
    }
    assert!(
        failures.is_empty(),
        "first-capture replacements published: {failures:?}"
    );
}

fn paths() -> [Option<PixelObservationRoute>; 4] {
    [
        Some(PixelObservationRoute::ExplicitPixelsOnly),
        Some(PixelObservationRoute::AccessibilityUnavailableDegraded),
        Some(PixelObservationRoute::AccessibilityTimeoutDegraded),
        None,
    ]
}

fn publish(
    session: &mut ComputerUseSession,
    target: &WindowTarget,
    path: Option<PixelObservationRoute>,
) -> ComputerUseResult<ExactWindowCapture> {
    match path {
        Some(route) => block_on(session.capture_window_pixels(target, route)),
        None => block_on(session.capture_window_visually(target, 32, 4)),
    }
}

fn changed_instance(component: usize) -> dcc_cua_platform_windows::ExactWindowPixelEvidence {
    let mut b = evidence();
    match component {
        0 => b.instance.process_creation_time_100ns += 1,
        1 => b.instance.window_thread_id += 1,
        2 => b.instance.window_class_hash += 1,
        3 => b.instance.owner_window_handle += 1,
        _ => unreachable!(),
    }
    // Every numeric target ID and both geometries remain unchanged. This is
    // simulated instance evidence, not a claimed live native handle race.
    let a = evidence();
    assert_eq!(
        (
            a.process_id,
            a.window_handle,
            a.bounds,
            a.visible_bounds,
            a.dpi
        ),
        (
            b.process_id,
            b.window_handle,
            b.bounds,
            b.visible_bounds,
            b.dpi
        )
    );
    b
}

#[rstest]
fn every_instance_component_is_fenced_inside_first_capture_on_all_shared_paths() {
    for backend in [Backend::Wgc, Backend::Visible, Backend::WgcFailure] {
        for path in paths() {
            for component in 0..4 {
                let a = evidence();
                let b = changed_instance(component);
                OS.set(Native {
                    backend,
                    evidence: [a, b, b, b].into(),
                    trace: vec![],
                });
                let (mut session, target) = session();
                let result = publish(&mut session, &target, path);
                assert_eq!(
                    result.err().map(|e| e.code),
                    Some(ComputerUseErrorCode::StaleObservation),
                    "{backend:?}/{path:?}/component{component}"
                );
                assert_eq!(session.publications, 0);
                OS.with_borrow(|os| {
                    assert_eq!(
                        os.evidence.len(),
                        2,
                        "first capture must fail before recapture"
                    );
                    assert_eq!(os.trace.len(), if backend == Backend::Wgc { 3 } else { 4 });
                    assert!(!os.trace.contains(&"encode") && !os.trace.contains(&"accessibility"));
                });
            }
        }
    }
}

#[rstest]
fn stable_instances_publish_on_all_shared_paths_and_capture_branches() {
    for backend in [Backend::Wgc, Backend::Visible, Backend::WgcFailure] {
        for path in paths() {
            let a = evidence();
            OS.set(Native {
                backend,
                evidence: [a; 4].into(),
                trace: vec![],
            });
            let (mut session, target) = session();
            let capture = publish(&mut session, &target, path).unwrap();
            assert_eq!(session.publications, 1);
            assert_eq!(capture.native_evidence, a);
            assert_eq!(
                capture.mode,
                if backend == Backend::Wgc {
                    ExactWindowPixelCaptureMode::WindowContent
                } else {
                    ExactWindowPixelCaptureMode::VisibleDesktopCrop
                }
            );
            OS.with_borrow(|os| {
                assert!(os.evidence.is_empty());
                assert_eq!(os.trace.iter().filter(|step| **step == "encode").count(), 1);
                assert_eq!(os.trace.contains(&"accessibility"), path.is_none());
            });
        }
    }
}

#[rstest]
fn late_instance_drift_remains_rejected_between_or_inside_final_capture() {
    for backend in [Backend::Wgc, Backend::Visible, Backend::WgcFailure] {
        for path in paths() {
            for component in 0..4 {
                let a = evidence();
                let b = changed_instance(component);
                for sequence in [[a, a, b, b], [a, a, a, b]] {
                    OS.set(Native {
                        backend,
                        evidence: sequence.into(),
                        trace: vec![],
                    });
                    let (mut session, target) = session();
                    assert_eq!(
                        publish(&mut session, &target, path).err().map(|e| e.code),
                        Some(ComputerUseErrorCode::StaleObservation)
                    );
                    assert_eq!(session.publications, 0);
                    OS.with_borrow(|os| {
                        assert!(os.evidence.is_empty());
                        assert_eq!(os.trace.iter().filter(|step| **step == "encode").count(), usize::from(sequence[2] == sequence[3]), "only the internally valid final capture may encode");
                    });
                }
            }
        }
    }
}

#[rstest]
fn opt_in_diagnostics_use_only_the_existing_two_fenced_captures() {
    for backend in [Backend::Wgc, Backend::Visible, Backend::WgcFailure] {
        for enabled in [false, true] {
            let a = evidence();
            OS.set(Native {
                backend,
                evidence: [a, a, a, a].into(),
                trace: vec![],
            });
            let (mut session, target) = session();
            let phases = std::sync::Mutex::new(Vec::new());
            let captured = block_on(session.capture_window_pixels_with_diagnostics(
                &target,
                PixelObservationRoute::ExplicitPixelsOnly,
                enabled,
                PixelObservationTimer::new(&|phase, _| phases.lock().unwrap().push(phase)),
            ))
            .unwrap();
            use PixelPhase::*;
            assert_eq!(*phases.lock().unwrap(), [
                ValidationCapture, TargetRefresh, PublicationTarget, PublicationCapture,
            ]);
            assert_eq!(captured.diagnostics.is_some(), enabled);
            assert_eq!(session.publications, 1);
            assert_eq!(
                OS.with_borrow(|os| os.trace.iter().filter(|entry| **entry == "encode").count()),
                1
            );
            assert!(OS.with_borrow(|os| os.evidence.is_empty()));
        }
    }
}

#[rstest]
fn diagnostics_cannot_enable_a_semantic_degraded_capture() {
    OS.set(Native {
        backend: Backend::Visible,
        evidence: VecDeque::new(),
        trace: vec![],
    });
    let (mut session, target) = session();
    let result = block_on(session.capture_window_pixels_with_diagnostics(
        &target,
        PixelObservationRoute::AccessibilityUnavailableDegraded,
        true,
        PixelObservationTimer::default(),
    ));
    assert_eq!(
        result.err().unwrap().code,
        ComputerUseErrorCode::InvalidAction
    );
    assert_eq!(session.publications, 0);
    assert!(OS.with_borrow(|os| os.trace.is_empty()));
}

#[rstest]
fn diagnostic_opt_in_never_publishes_after_native_instance_drift() {
    for backend in [Backend::Wgc, Backend::Visible, Backend::WgcFailure] {
        let a = evidence();
        let b = changed_instance(0);
        for sequence in [[a, b, b, b], [a, a, b, b], [a, a, a, b]] {
            OS.set(Native {
                backend,
                evidence: sequence.into(),
                trace: vec![],
            });
            let (mut session, target) = session();
            let phases = std::sync::Mutex::new(Vec::new());
            let result = block_on(session.capture_window_pixels_with_diagnostics(
                &target,
                PixelObservationRoute::ExplicitPixelsOnly,
                true,
                PixelObservationTimer::new(&|phase, _| phases.lock().unwrap().push(phase)),
            ));
            let phases = phases.into_inner().unwrap();
            assert_eq!(phases[0], PixelPhase::ValidationCapture);
            assert_eq!(phases.contains(&PixelPhase::PublicationCapture), sequence[0] == sequence[1]);
            assert_eq!(
                result.err().unwrap().code,
                ComputerUseErrorCode::StaleObservation
            );
            assert_eq!(session.publications, 0);
        }
    }
}

#[rstest]
fn actual_wgc_geometry_failures_never_fall_back_or_publish() {
    for backend in [
        Backend::WgcGeometryFailure,
        Backend::WgcReadbackGeometryFailure,
        Backend::WgcActualShapeDrift,
    ] {
        for path in paths() {
            let a = evidence();
            OS.set(Native {
                backend,
                evidence: [a; 4].into(),
                trace: vec![],
            });
            let (mut session, target) = session();
            assert_eq!(
                publish(&mut session, &target, path).err().unwrap().code,
                ComputerUseErrorCode::StaleObservation
            );
            assert_eq!(session.publications, 0);
            OS.with_borrow(|os| {
                assert!(!os.trace.contains(&"visible pixels"));
                assert!(!os.trace.contains(&"encode"));
                assert!(!os.trace.contains(&"accessibility"));
            });
        }
    }
}

#[rstest]
fn actual_wgc_dimensions_publish_only_the_unique_dwm_origin() {
    for path in paths() {
        let mut a = evidence();
        a.visible_bounds = [10, 0, 780, 590];
        // WGC content may be occluded; this is not the desktop GDI route.
        a.unobscured = false;
        OS.set(Native {
            backend: Backend::WgcDwm,
            evidence: [a; 4].into(),
            trace: vec![],
        });
        let (mut session, target) = session();
        let capture = publish(&mut session, &target, path).unwrap();
        assert_eq!(session.publications, 1);
        assert_eq!(capture.bounds, [0, 0, 800, 600]);
        assert_eq!(capture.source_rect, [10, 0, 780, 590]);
        assert_eq!(
            capture.wgc_geometry.unwrap().origin,
            dcc_cua_platform_windows::WgcSourceOrigin::DwmExtendedFrame
        );
        OS.with_borrow(|os| {
            assert!(os.evidence.is_empty());
            assert_eq!(
                os.trace
                    .iter()
                    .filter(|step| **step == "WGC pixels")
                    .count(),
                2
            );
            assert_eq!(os.trace.iter().filter(|step| **step == "encode").count(), 1);
            assert!(!os.trace.contains(&"visible pixels"));
        });
    }
}

#[rstest]
fn verified_visible_final_metadata_drift_cannot_encode_or_publish() {
    for backend in [Backend::Visible, Backend::WgcFailure] {
        for component in 0..13 {
            let a = evidence();
            let mut state = native_state(a);
            let expected = match component {
                0 => {
                    state.process_id += 1;
                    ComputerUseErrorCode::InvalidTarget
                }
                1 => {
                    state.window_handle += 1;
                    ComputerUseErrorCode::InvalidTarget
                }
                2 => {
                    state.instance.process_creation_time_100ns += 1;
                    ComputerUseErrorCode::InvalidTarget
                }
                3 => {
                    state.instance.window_thread_id += 1;
                    ComputerUseErrorCode::InvalidTarget
                }
                4 => {
                    state.instance.window_class_hash += 1;
                    ComputerUseErrorCode::InvalidTarget
                }
                5 => {
                    state.instance.owner_window_handle += 1;
                    ComputerUseErrorCode::InvalidTarget
                }
                6 => {
                    state.bounds = Some([1, 0, 800, 600]);
                    ComputerUseErrorCode::StaleObservation
                }
                7 => {
                    state.visible_bounds = Some([1, 0, 800, 600]);
                    ComputerUseErrorCode::StaleObservation
                }
                8 => {
                    state.visible_bounds = None;
                    ComputerUseErrorCode::StaleObservation
                }
                9 => {
                    state.dpi = 120;
                    ComputerUseErrorCode::StaleObservation
                }
                10 => {
                    state.bounds = None;
                    ComputerUseErrorCode::StaleObservation
                }
                11 => {
                    state.minimized = true;
                    ComputerUseErrorCode::TargetMinimized
                }
                12 => {
                    state.visible = false;
                    ComputerUseErrorCode::TargetUnavailable
                }
                _ => unreachable!(),
            };
            OS.set(Native {
                backend,
                evidence: [a; 4].into(),
                trace: vec![],
            });
            FINAL_NATIVE_OVERRIDE.set(Some(state));
            let (mut session, target) = session();
            assert_eq!(
                publish(
                    &mut session,
                    &target,
                    Some(PixelObservationRoute::ExplicitPixelsOnly)
                )
                .err()
                .unwrap()
                .code,
                expected
            );
            assert_eq!(session.publications, 0);
            OS.with_borrow(|os| {
                assert_eq!(
                    os.evidence.len(),
                    2,
                    "final metadata refuses before recapture"
                );
                assert_eq!(os.trace.last(), Some(&"final native metadata"));
                assert!(!os.trace.contains(&"encode"));
                assert!(!os.trace.contains(&"accessibility"));
            });
            assert!(FINAL_NATIVE_OVERRIDE.with_borrow(|value| value.is_none()));
        }
    }
}

fn native_state(
    evidence: dcc_cua_platform_windows::ExactWindowPixelEvidence,
) -> dcc_cua_platform_windows::ExactWindowNativeState {
    dcc_cua_platform_windows::ExactWindowNativeState {
        process_id: evidence.process_id,
        window_handle: evidence.window_handle,
        bounds: Some(evidence.bounds),
        visible_bounds: Some(evidence.visible_bounds),
        dpi: evidence.dpi,
        visible: evidence.visible,
        minimized: evidence.minimized,
        maximized: false,
        foreground: FOREGROUND.get(),
        instance: evidence.instance,
    }
}

// Regression coverage for visibility diagnostics retained from one native proof.
fn retained_visibility_failure(
    reason: dcc_cua_platform_windows::VisibleWindowCaptureReason,
) -> dcc_cua_platform_windows::ExactWindowPixelEvidence {
    use dcc_cua_platform_windows::*;
    let mut sample = evidence();
    sample.unobscured = false;
    sample.visibility_failure = Some(VisibleWindowCaptureDiagnostic {
        reason,
        target_bounds: Some(sample.visible_bounds),
        // A different root in the same process remains a blocker.
        blocker_process_id: Some(sample.process_id),
        blocker_window_handle: Some(88),
        blocker_bounds: Some([100, 100, 20, 20]),
        cloaked: Some(0),
        os_error: None,
        root_bounds_failure: (reason == VisibleWindowCaptureReason::RootBoundsInvalid).then_some(
            RootBoundsFailureDiagnostic {
                root_role: RootBoundsRole::AboveTargetRoot,
                proof_target_root_window_handle: sample.window_handle,
                dwm_raw_rect_edges: [100, 100, 100, 100],
                dwm_classification: RootBoundsClass::ZeroArea,
                visible: true,
                cloaked: Some(0),
                win32_read_after_dwm_rejection: true,
                win32_raw_rect_edges: Some([100, 100, 120, 120]),
                win32_classification: Some(RootBoundsClass::Positive),
                win32_os_error: None,
                zero_area_status_mismatch: Some(true),
            },
        ),
        desktop_target_failure: None,
    });
    sample
}

#[rstest]
fn same_sample_visibility_reason_and_blocker_survive_outer_capture_failure() {
    use dcc_cua_platform_windows::VisibleWindowCaptureReason as NativeReason;
    for (native, public) in [
        (
            NativeReason::RootBoundsUnavailable,
            ComputerUseCaptureReason::RootBoundsUnavailable,
        ),
        (
            NativeReason::RootBoundsInvalid,
            ComputerUseCaptureReason::RootBoundsInvalid,
        ),
    ] {
        for backend in [Backend::Visible, Backend::WgcFailure] {
            for path in paths() {
                for failure_before_pixels in [true, false] {
                    let good = evidence();
                    let failed = retained_visibility_failure(native);
                    let (before, after) = if failure_before_pixels {
                        (failed, good)
                    } else {
                        (good, failed)
                    };
                    OS.set(Native {
                        backend,
                        evidence: [before, after, good, good].into(),
                        trace: vec![],
                    });
                    let (mut session, target) = session();
                    let error = publish(&mut session, &target, path).err().unwrap();
                    assert_eq!(error.code, ComputerUseErrorCode::CaptureFailed);
                    let capture = error.details.unwrap().capture.unwrap();
                    assert_eq!(
                        capture.stage,
                        ComputerUseCaptureStage::PublicationValidation
                    );
                    assert_eq!(capture.reason, public);
                    assert_eq!(
                        (capture.target_process_id, capture.target_window_handle),
                        (42, 77)
                    );
                    assert_eq!(capture.target_bounds, Some([0, 0, 800, 600]));
                    assert_eq!(capture.blocker_process_id, Some(42));
                    assert_eq!(capture.blocker_window_handle, Some(88));
                    assert_eq!(capture.blocker_bounds, Some([100, 100, 20, 20]));
                    assert_eq!(capture.cloaked, Some(0));
                    if native == NativeReason::RootBoundsInvalid {
                        let bounds = capture.root_bounds_failure.unwrap();
                        assert_eq!(bounds.root_role, ComputerUseRootBoundsRole::AboveTargetRoot);
                        assert_eq!(bounds.proof_target_root_window_handle, 77);
                        assert_eq!(bounds.dwm_raw_rect_edges, [100, 100, 100, 100]);
                        assert_eq!(
                            bounds.dwm_classification,
                            ComputerUseRootBoundsClass::ZeroArea
                        );
                        assert_eq!(bounds.win32_raw_rect_edges, Some([100, 100, 120, 120]));
                        assert_eq!(
                            bounds.win32_classification,
                            Some(ComputerUseRootBoundsClass::Positive)
                        );
                        assert_eq!(bounds.zero_area_status_mismatch, Some(true));
                    } else {
                        assert!(capture.root_bounds_failure.is_none());
                    }
                    assert_eq!(session.publications, 0);
                    OS.with_borrow(|os| {
                        let acquisitions = if failure_before_pixels { 1 } else { 2 };
                        assert_eq!(os.evidence.len(), 4 - acquisitions);
                        assert_eq!(
                            os.trace
                                .iter()
                                .filter(|step| **step == "native evidence")
                                .count(),
                            acquisitions
                        );
                        assert_eq!(os.trace.contains(&"visible pixels"), !failure_before_pixels);
                        assert!(!os.trace.contains(&"encode"));
                        assert!(!os.trace.contains(&"accessibility"));
                    });
                }
            }
        }
    }
}

#[rstest]
fn first_failed_sample_keeps_its_own_diagnostic_without_a_new_proof() {
    use dcc_cua_platform_windows::VisibleWindowCaptureReason as NativeReason;
    let mut before = retained_visibility_failure(NativeReason::RootBoundsInvalid);
    let after = retained_visibility_failure(NativeReason::RootOverlap);
    let error = validate_native_exact_window_pixel_evidence(
        &before,
        &after,
        ExactWindowPixelCaptureMode::VisibleDesktopCrop,
    )
    .err()
    .unwrap();
    assert_eq!(
        error.details.unwrap().capture.unwrap().reason,
        ComputerUseCaptureReason::RootBoundsInvalid
    );
    // Do not substitute a later sample's diagnostic for legacy first failure.
    before.visibility_failure = None;
    let error = validate_native_exact_window_pixel_evidence(
        &before,
        &after,
        ExactWindowPixelCaptureMode::VisibleDesktopCrop,
    )
    .err()
    .unwrap();
    assert_eq!(error.code, ComputerUseErrorCode::CaptureFailed);
    assert!(error.details.is_none());
}

#[rstest]
fn synthetic_false_without_diagnostic_keeps_pixel_evidence_changed_fallback() {
    for backend in [Backend::Visible, Backend::WgcFailure] {
        for path in paths() {
            let mut failed = evidence();
            failed.unobscured = false;
            assert!(failed.visibility_failure.is_none());
            OS.set(Native {
                backend,
                evidence: [failed; 4].into(),
                trace: vec![],
            });
            let (mut session, target) = session();
            let error = publish(&mut session, &target, path).err().unwrap();
            assert_eq!(error.code, ComputerUseErrorCode::CaptureFailed);
            let capture = error.details.unwrap().capture.unwrap();
            assert_eq!(
                capture.stage,
                ComputerUseCaptureStage::PublicationValidation
            );
            assert_eq!(
                capture.reason,
                ComputerUseCaptureReason::PixelEvidenceChanged
            );
            assert!(capture.blocker_window_handle.is_none());
            assert_eq!(session.publications, 0);
            OS.with_borrow(|os| {
                assert_eq!(os.evidence.len(), 3);
                assert!(!os.trace.contains(&"visible pixels"));
                assert!(!os.trace.contains(&"encode"));
            });
        }
    }
}

#[rstest]
fn wgc_window_content_still_does_not_require_unobscured_desktop() {
    use dcc_cua_platform_windows::VisibleWindowCaptureReason as NativeReason;
    let before = retained_visibility_failure(NativeReason::RootBoundsInvalid);
    let after = retained_visibility_failure(NativeReason::RootOverlap);
    assert!(
        validate_native_exact_window_pixel_evidence(
            &before,
            &after,
            ExactWindowPixelCaptureMode::WindowContent,
        )
        .is_ok()
    );
    for path in paths() {
        OS.set(Native {
            backend: Backend::Wgc,
            evidence: [after; 4].into(),
            trace: vec![],
        });
        let (mut session, target) = session();
        let captured = publish(&mut session, &target, path).unwrap();
        assert_eq!(captured.mode, ExactWindowPixelCaptureMode::WindowContent);
        assert_eq!(session.publications, 1);
        OS.with_borrow(|os| {
            assert!(os.evidence.is_empty());
            assert_eq!(
                os.trace
                    .iter()
                    .filter(|step| **step == "WGC pixels")
                    .count(),
                2
            );
            assert_eq!(os.trace.iter().filter(|step| **step == "encode").count(), 1);
            assert!(!os.trace.contains(&"visible pixels"));
        });
    }
}

#[rstest]
fn redacted_desktop_frames_require_known_coverage_and_unchanged_native_identity() {
    use dcc_cua_platform_windows::VisibleWindowCaptureReason as NativeReason;
    let covered = retained_visibility_failure(NativeReason::RootOverlap);
    let unknown = retained_visibility_failure(NativeReason::RootBoundsInvalid);
    let mode = ExactWindowPixelCaptureMode::RedactedDesktopCrop;
    assert!(validate_native_exact_window_pixel_evidence(&covered, &covered, mode).is_ok());
    assert!(validate_native_exact_window_pixel_evidence(&covered, &unknown, mode).is_err());
    let mut changed = covered;
    changed.instance.process_creation_time_100ns += 1;
    assert_eq!(
        validate_native_exact_window_pixel_evidence(&covered, &changed, mode)
            .unwrap_err()
            .code,
        ComputerUseErrorCode::StaleObservation
    );
    assert!(validate_redaction_fence(&[[1, 1, 2, 2]], &[[1, 1, 2, 2]]).is_ok());
    assert_eq!(
        validate_redaction_fence(&[[1, 1, 2, 2]], &[[2, 1, 2, 2]])
            .unwrap_err()
            .code,
        ComputerUseErrorCode::StaleObservation
    );
}

#[rstest]
fn passive_overlap_only_replaces_desktop_pixels_with_a_fenced_hwnd_frame() {
    use dcc_cua_platform_windows::VisibleWindowCaptureReason::RootOverlap;
    let mut covered = retained_visibility_failure(RootOverlap);
    covered.dpi = 192;
    for backend in [Backend::Overlay, Backend::OverlayChanged, Backend::OverlayUnavailable] {
        for path in paths() {
            OS.set(Native { backend, evidence: [covered; 4].into(), trace: vec![] });
            let (mut session, target) = session();
            let result = publish(&mut session, &target, path);
            if backend == Backend::OverlayChanged {
                assert_eq!(result.err().unwrap().code, ComputerUseErrorCode::StaleObservation);
                assert_eq!(session.publications, 0);
                OS.with_borrow(|os| {
                    assert!(!os.trace.contains(&"encode"));
                    assert!(!os.trace.contains(&"visible pixels"));
                });
                continue;
            }
            let capture = result.unwrap();
            assert_eq!(session.publications, 1);
            assert!(!capture.native_evidence.unobscured);
            assert_eq!(capture.dpi, 192);
            if backend == Backend::Overlay {
                assert_eq!(capture.mode, ExactWindowPixelCaptureMode::WindowContent);
                assert_eq!(capture.fallback, "exact_window_wgc_passive_overlay");
                assert!(capture.wgc_geometry.is_some());
                assert_eq!(capture.redacted_regions, [[12, 20, 1, 1]]);
                OS.with_borrow(|os| {
                    assert_eq!(os.trace.iter().filter(|s| **s == "verify overlay").count(), 2);
                    assert!(!os.trace.contains(&"visible pixels"));
                });
            } else {
                assert_eq!(capture.mode, ExactWindowPixelCaptureMode::RedactedDesktopCrop);
                assert_eq!(capture.redacted_regions, [[100, 100, 20, 20]]);
            }
        }
    }
}

#[rstest]
fn partial_desktop_capture_publishes_stable_masks_but_live_capture_stays_strict() {
    use dcc_cua_platform_windows::VisibleWindowCaptureReason as NativeReason;
    let covered = retained_visibility_failure(NativeReason::RootOverlap);
    for backend in [Backend::Visible, Backend::WgcFailure] {
        for path in paths() {
            OS.set(Native {
                backend,
                evidence: [covered; 4].into(),
                trace: vec![],
            });
            let (mut candidate_session, target) = session();
            let frame = publish(&mut candidate_session, &target, path).unwrap();
            assert_eq!(candidate_session.publications, 1);
            assert_eq!(frame.mode, ExactWindowPixelCaptureMode::RedactedDesktopCrop);
            assert_eq!(frame.redacted_regions, vec![[100, 100, 20, 20]]);

            let mut changed = covered;
            changed.visibility_failure.as_mut().unwrap().blocker_bounds = Some([200, 100, 20, 20]);
            OS.set(Native {
                backend,
                evidence: [covered, covered, changed, changed].into(),
                trace: vec![],
            });
            let (mut candidate_session, target) = session();
            assert_eq!(
                publish(&mut candidate_session, &target, path).err().unwrap().code,
                ComputerUseErrorCode::StaleObservation
            );
            assert_eq!(candidate_session.publications, 0);
        }
    }
    OS.set(Native {
        backend: Backend::Visible,
        evidence: VecDeque::new(),
        trace: vec![],
    });
    assert_eq!(
        capture_verified_visible_bgra(42, 77, covered, false)
            .err()
            .unwrap()
            .code,
        ComputerUseErrorCode::CaptureFailed
    );
    OS.with_borrow(|os| assert!(!os.trace.contains(&"visible pixels")));
}
