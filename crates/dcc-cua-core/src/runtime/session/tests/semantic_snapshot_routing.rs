// Provider sinks for the unchanged production screenshot dispatch prefix.
// No native API, worker, Host, capture or input is started by these tests.
use crate::pixel_timing::{PixelObservationPhase as PixelPhase, PixelObservationTimer};
use rstest::rstest;
use std::future::Future;
use std::task::{Context, Poll, Waker};

type ComputerUseResult<T> = Result<T, &'static str>;
enum ComputerUseErrorCode {
    InvalidAction,
}
struct ComputerUseError;
impl ComputerUseError {
    fn new(_: ComputerUseErrorCode, message: &'static str) -> &'static str {
        message
    }
}
#[derive(Default)]
struct LiveObservation {
    enabled: bool,
    boundaries: usize,
}
impl LiveObservation {
    fn use_for_pixel_snapshot(&self, diagnostics: bool) -> bool {
        self.enabled && !diagnostics
    }
    fn mark_decision_boundary(&mut self) {
        self.boundaries += 1;
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct WindowTarget {
    pid: u32,
    window_id: u64,
}
#[derive(Debug, PartialEq, Eq)]
enum ComputerUseScreenshot {
    Semantic(WindowTarget, u32, u32),
    Visual(WindowTarget),
    Pixels(WindowTarget, PixelObservationRoute),
    Live,
}
enum UpstreamSessionState {
    Active,
    VisualOnly,
}
struct ComputerUseSession {
    target: Option<WindowTarget>,
    capture_preparation_settled: bool,
    escalated: bool,
    windows_uia: Option<()>,
    live_observation: Option<LiveObservation>,
    pixel_observation_route: Option<PixelObservationRoute>,
    upstream_session_state: UpstreamSessionState,
    semantic_calls: usize,
    visual_calls: usize,
}
impl ComputerUseSession {
    fn new() -> Self {
        Self {
            target: Some(WindowTarget {
                pid: 42,
                window_id: 77,
            }),
            capture_preparation_settled: true,
            escalated: false,
            windows_uia: None,
            live_observation: None,
            pixel_observation_route: None,
            upstream_session_state: UpstreamSessionState::Active,
            semantic_calls: 0,
            visual_calls: 0,
        }
    }
    fn ensure_active(&self) -> ComputerUseResult<()> {
        Ok(())
    }
    fn require_capture_preparation_settled(&self) -> ComputerUseResult<()> {
        if self.capture_preparation_settled {
            Ok(())
        } else {
            Err("capture preparation is not settled")
        }
    }
    async fn refresh_upstream_session_before_observation_if_needed(
        &mut self,
    ) -> ComputerUseResult<()> {
        Ok(())
    }
    async fn require_observed_target_available(&self) -> ComputerUseResult<WindowTarget> {
        self.target.ok_or("missing exact target")
    }
    async fn live_observation_screenshot(&self) -> ComputerUseResult<ComputerUseScreenshot> {
        Ok(ComputerUseScreenshot::Live)
    }
    async fn capture_window_pixels_with_diagnostics(
        &self,
        target: &WindowTarget,
        route: PixelObservationRoute,
        _: bool,
        _: PixelObservationTimer<'_>,
    ) -> ComputerUseResult<ComputerUseScreenshot> {
        self.capture_window_pixels(target, route).await
    }
    async fn capture_window_pixels(
        &self,
        target: &WindowTarget,
        route: PixelObservationRoute,
    ) -> ComputerUseResult<ComputerUseScreenshot> {
        Ok(ComputerUseScreenshot::Pixels(*target, route))
    }
    async fn capture_window_visually(
        &mut self,
        target: &WindowTarget,
        _: u32,
        _: u32,
    ) -> ComputerUseResult<ComputerUseScreenshot> {
        self.visual_calls += 1;
        if !self.escalated {
            return Err("visual fallback requires approval");
        }
        Ok(ComputerUseScreenshot::Visual(*target))
    }
    fn semantic_snapshot(
        &mut self,
        target: &WindowTarget,
        elements: u32,
        depth: u32,
    ) -> ComputerUseResult<ComputerUseScreenshot> {
        self.semantic_calls += 1;
        // A successful local semantic snapshot retains the UIA context.
        self.windows_uia = Some(());
        Ok(ComputerUseScreenshot::Semantic(*target, elements, depth))
    }
}
fn ready<T>(future: impl Future<Output = T>) -> T {
    match std::pin::pin!(future)
        .as_mut()
        .poll(&mut Context::from_waker(Waker::noop()))
    {
        Poll::Ready(value) => value,
        Poll::Pending => panic!("provider sinks must complete without OS work"),
    }
}

#[rstest]
fn unsettled_capture_preparation_precedes_all_snapshot_routes() {
    for route in 0..4 {
        let mut session = ComputerUseSession::new();
        session.capture_preparation_settled = false;
        match route {
            0 => {}
            1 => {
                session.windows_uia = Some(());
                session.escalated = true;
            }
            2 => session.pixel_observation_route = Some(PixelObservationRoute::ExplicitPixelsOnly),
            3 => session.live_observation = Some(LiveObservation::default()),
            _ => unreachable!(),
        }
        assert_eq!(
            ready(session.screenshot_with_bounds(50, 5)),
            Err("capture preparation is not settled")
        );
        assert_eq!((session.semantic_calls, session.visual_calls), (0, 0));
    }
}

#[rstest]
fn live_pixel_decisions_use_the_same_route_for_snapshot_and_capture_after() {
    let mut session = ComputerUseSession::new();
    let route = PixelObservationRoute::ExplicitPixelsOnly;
    session.pixel_observation_route = Some(route);
    session.live_observation = Some(LiveObservation::default());
    let native = ComputerUseScreenshot::Pixels(session.target.unwrap(), route);
    let phases = std::sync::Mutex::new(Vec::new());
    let record = |phase, _| phases.lock().unwrap().push(phase);
    let timer = PixelObservationTimer::new(&record);
    assert_eq!(ready(session.screenshot_pixels_only_timed(false, timer)).unwrap(), native);
    assert_eq!(ready(session.screenshot_pixels_only()).unwrap(), native);
    session.live_observation.as_mut().unwrap().enabled = true;
    assert_eq!(ready(session.screenshot_pixels_only_timed(false, timer)).unwrap(), ComputerUseScreenshot::Live);
    assert_eq!(*phases.lock().unwrap(), [PixelPhase::InitialTarget]);
    assert_eq!(ready(session.screenshot_pixels_only()).unwrap(), ComputerUseScreenshot::Live);
    assert_eq!(ready(session.screenshot_with_bounds(50, 5)).unwrap(), ComputerUseScreenshot::Live);
    assert_eq!(ready(session.screenshot_pixels_only_with_diagnostics(true)).unwrap(), native);
    assert_eq!(session.live_observation.as_ref().unwrap().boundaries, 3);
    session.capture_preparation_settled = false;
    assert!(ready(session.screenshot_pixels_only()).is_err());
    assert_eq!((session.semantic_calls, session.visual_calls), (0, 0));
}

#[rstest]
fn repeated_semantic_snapshots_keep_exact_target_and_bounds_without_escalation() {
    let mut session = ComputerUseSession::new();
    let target = session.target.unwrap();
    for (elements, depth) in [(50, 5), (100, 8)] {
        assert_eq!(
            ready(session.screenshot_with_bounds(elements, depth)),
            Ok(ComputerUseScreenshot::Semantic(target, elements, depth))
        );
    }
    assert_eq!(session.semantic_calls, 2);
    assert_eq!(session.visual_calls, 0);
    assert!(!session.escalated);
}

#[rstest]
fn explicitly_approved_visual_fallback_remains_available() {
    let mut session = ComputerUseSession::new();
    session.windows_uia = Some(());
    session.escalated = true;
    assert_eq!(
        ready(session.screenshot_with_bounds(50, 5)),
        Ok(ComputerUseScreenshot::Visual(session.target.unwrap()))
    );
    assert_eq!(session.visual_calls, 1);
    assert_eq!(session.semantic_calls, 0);
}

#[rstest]
fn explicit_and_degraded_pixel_routes_precede_cached_uia() {
    for route in [
        PixelObservationRoute::ExplicitPixelsOnly,
        PixelObservationRoute::AccessibilityUnavailableDegraded,
        PixelObservationRoute::AccessibilityTimeoutDegraded,
    ] {
        let mut session = ComputerUseSession::new();
        session.windows_uia = Some(());
        session.pixel_observation_route = Some(route);
        assert_eq!(
            ready(session.screenshot_with_bounds(50, 5)),
            Ok(ComputerUseScreenshot::Pixels(
                session.target.unwrap(),
                route
            ))
        );
        assert_eq!((session.semantic_calls, session.visual_calls), (0, 0));
    }
}

#[rstest]
fn visual_only_session_retains_typed_timeout_route() {
    let mut session = ComputerUseSession::new();
    session.windows_uia = Some(());
    session.upstream_session_state = UpstreamSessionState::VisualOnly;
    let route = PixelObservationRoute::AccessibilityTimeoutDegraded;
    assert_eq!(
        ready(session.screenshot_with_bounds(50, 5)),
        Ok(ComputerUseScreenshot::Pixels(
            session.target.unwrap(),
            route
        ))
    );
    assert_eq!(session.pixel_observation_route, Some(route));
    assert_eq!((session.semantic_calls, session.visual_calls), (0, 0));
}

#[rstest]
fn cached_uia_cannot_bypass_missing_exact_target() {
    let mut session = ComputerUseSession::new();
    session.windows_uia = Some(());
    session.target = None;
    assert_eq!(
        ready(session.screenshot_with_bounds(50, 5)),
        Err("missing exact target")
    );
    assert_eq!((session.semantic_calls, session.visual_calls), (0, 0));
}
