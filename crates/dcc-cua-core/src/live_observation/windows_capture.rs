mod window_probe;

use self::window_probe::WindowProbe;
use super::*;
use crate::runtime::{
    capture_verified_visible_bgra, live_native_evidence, map_capture_identity_error,
    native_wgc_frame_geometry, next_exact_capture_generation, validate_exact_bgra_dimensions,
    validate_live_native_evidence,
};
use dcc_cua_platform_windows::{
    ExactWindowCaptureRoute, ExactWindowPixelEvidence, ExactWindowPixelInstanceEvidence,
    NativeWindowGeometry, ResolvedWgcGeometry, WgcFrameGeometry, resolve_exact_wgc_geometry,
};
use dcc_cua_showcase::{NativeFrameInstance, NativeFrameProvenance, NativeFrameSource};

fn prepared_capture_error(
    error: dcc_cua_protocol::capture_preparation::PreparationError,
) -> ComputerUseError {
    crate::runtime::map_capture_preparation_error(error)
}

fn validate_prepared_frame_publication(
    frame_preparation_id: Option<[u8; 16]>,
    current_preparation_id: impl FnOnce() -> ComputerUseResult<Option<[u8; 16]>>,
) -> ComputerUseResult<()> {
    let current_preparation_id = current_preparation_id()?;
    if frame_preparation_id != current_preparation_id {
        return Err(prepared_capture_error(
            dcc_cua_protocol::capture_preparation::PreparationError::new(
                dcc_cua_protocol::capture_preparation::PreparationFailure::InvalidBinding,
            ),
        ));
    }
    Ok(())
}

fn admit_frame_publication<Admission>(
    admit_recording: impl FnOnce() -> ComputerUseResult<Admission>,
    validate_source: impl FnOnce() -> ComputerUseResult<()>,
) -> ComputerUseResult<Admission> {
    // Admission can block behind an encoder sample. Revalidate the prepared
    // source after that wait, while keeping the recording fence until publish.
    let admission = admit_recording()?;
    validate_source()?;
    Ok(admission)
}

#[derive(Clone, Copy)]
pub(super) struct WindowsLiveTarget {
    process_id: u32,
    window_handle: u64,
    stream_id: u64,
    instance: ExactWindowPixelInstanceEvidence,
    route: ExactWindowCaptureRoute,
}

impl WindowsLiveTarget {
    pub(super) fn new_prepared(
        guard: &dcc_cua_platform_windows::capture_preparation::PreparedEvidenceGuard,
        process_id: u32,
        window_handle: u64,
        stream_id: u64,
    ) -> ComputerUseResult<Self> {
        let state = guard.validate().map_err(prepared_capture_error)?;
        if state.identity.process_id != process_id || state.identity.window_handle != window_handle
        {
            return Err(ComputerUseError::new(
                ComputerUseErrorCode::InvalidTarget,
                "capture preparation does not match the exact live observation target",
            ));
        }
        let instance = state.identity.native_instance;
        Ok(Self {
            process_id: state.identity.process_id,
            window_handle: state.identity.window_handle,
            stream_id,
            instance: ExactWindowPixelInstanceEvidence {
                process_creation_time_100ns: instance.process_creation_time_100ns,
                window_thread_id: instance.window_thread_id,
                window_class_hash: instance.window_class_hash,
                owner_window_handle: instance.owner_window_handle,
            },
            route: ExactWindowCaptureRoute::VerifiedVisible,
        })
    }
    pub(super) fn new(
        process_id: u32,
        window_handle: u64,
        stream_id: u64,
    ) -> ComputerUseResult<Self> {
        let state = dcc_cua_platform_windows::exact_window_native_state(process_id, window_handle)
            .map_err(|error| {
                ComputerUseError::new(ComputerUseErrorCode::InvalidTarget, error.to_string())
            })?;
        let route = dcc_cua_platform_windows::exact_window_capture_route(process_id, window_handle)
            .map_err(|error| map_capture_identity_error(process_id, window_handle, error))?;
        Ok(Self {
            process_id,
            window_handle,
            stream_id,
            instance: state.instance,
            route,
        })
    }

    fn evidence(self, window_content: bool) -> ComputerUseResult<ExactWindowPixelEvidence> {
        let state = dcc_cua_platform_windows::exact_window_native_state(
            self.process_id,
            self.window_handle,
        )
        .map_err(|error| {
            ComputerUseError::new(ComputerUseErrorCode::InvalidTarget, error.to_string())
        })?;
        validate_instance(self.instance, state.instance)?;
        if state.minimized {
            return Err(ComputerUseError::new(
                ComputerUseErrorCode::TargetMinimized,
                "the live exact target is minimized",
            ));
        }
        if !state.visible {
            return Err(ComputerUseError::new(
                ComputerUseErrorCode::TargetUnavailable,
                "the live exact target is hidden",
            ));
        }
        if window_content {
            let bounds = state.bounds.ok_or_else(|| {
                ComputerUseError::new(
                    ComputerUseErrorCode::StaleObservation,
                    "the exact live Win32 bounds are unavailable",
                )
            })?;
            let visible_bounds = state.visible_bounds.ok_or_else(|| {
                ComputerUseError::new(
                    ComputerUseErrorCode::StaleObservation,
                    "the exact live DWM bounds are unavailable",
                )
            })?;
            return Ok(ExactWindowPixelEvidence {
                process_id: state.process_id,
                window_handle: state.window_handle,
                bounds,
                visible_bounds,
                dpi: state.dpi,
                visible: state.visible,
                minimized: state.minimized,
                // WGC content does not require a desktop occlusion proof.
                // Keep this false so the evidence never claims one was run.
                unobscured: false,
                visibility_failure: None,
                instance: state.instance,
            });
        }
        let evidence = live_native_evidence(self.process_id, self.window_handle)?;
        validate_instance(self.instance, evidence.instance)?;
        Ok(evidence)
    }

    fn require_instance(self) -> ComputerUseResult<()> {
        let state = dcc_cua_platform_windows::exact_window_native_state(
            self.process_id,
            self.window_handle,
        )
        .map_err(|error| {
            ComputerUseError::new(ComputerUseErrorCode::InvalidTarget, error.to_string())
        })?;
        validate_instance(self.instance, state.instance)
    }

    fn provenance(
        self,
        evidence: ExactWindowPixelEvidence,
        geometry: WindowsFrameGeometry,
        generation: u64,
    ) -> FrameCaptureProvenance {
        let (source, source_rect, wgc_geometry) = match geometry {
            WindowsFrameGeometry::VerifiedVisible => (
                NativeFrameSource::VerifiedVisible,
                evidence.visible_bounds,
                None,
            ),
            WindowsFrameGeometry::Wgc(resolved) => (
                NativeFrameSource::Wgc,
                resolved.source_rect,
                Some(native_wgc_frame_geometry(resolved)),
            ),
        };
        FrameCaptureProvenance::NativeExactWindow(Box::new(NativeFrameProvenance {
            source,
            process_id: self.process_id,
            window_handle: self.window_handle,
            native_instance: NativeFrameInstance {
                process_creation_time_100ns: evidence.instance.process_creation_time_100ns,
                window_thread_id: evidence.instance.window_thread_id,
                window_class_hash: evidence.instance.window_class_hash,
                owner_window_handle: evidence.instance.owner_window_handle,
            },
            native_window_bounds: evidence.bounds,
            native_visible_bounds: evidence.visible_bounds,
            source_rect,
            window_dpi: evidence.dpi,
            capture_generation: generation,
            stream_id: self.stream_id,
            wgc_geometry,
            wgc_timing: None,
            capture_preparation: None,
        }))
    }
}

#[derive(Clone, Copy)]
enum WindowsFrameGeometry {
    VerifiedVisible,
    Wgc(ResolvedWgcGeometry),
}

fn resolve_live_wgc_geometry(
    before: ExactWindowPixelEvidence,
    after: ExactWindowPixelEvidence,
    frame: WgcFrameGeometry,
    bgra_len: usize,
    width: u32,
    height: u32,
) -> ComputerUseResult<ResolvedWgcGeometry> {
    let native = |evidence: ExactWindowPixelEvidence| NativeWindowGeometry {
        win32_bounds: evidence.bounds,
        dwm_bounds: Some(evidence.visible_bounds),
        dpi: evidence.dpi,
    };
    let resolved = resolve_exact_wgc_geometry(native(before), native(after), frame, bgra_len)
        .map_err(|error| {
            ComputerUseError::new(ComputerUseErrorCode::StaleObservation, error.to_string())
        })?;
    validate_exact_bgra_dimensions(bgra_len, width, height, resolved.source_rect)?;
    Ok(resolved)
}

fn map_live_wgc_error(error: dcc_cua_platform_windows::WgcCaptureError) -> ComputerUseError {
    ComputerUseError::new(
        if error.geometry_failure().is_some() {
            ComputerUseErrorCode::StaleObservation
        } else {
            ComputerUseErrorCode::CaptureFailed
        },
        error.to_string(),
    )
}

fn validate_instance(
    pinned: ExactWindowPixelInstanceEvidence,
    actual: ExactWindowPixelInstanceEvidence,
) -> ComputerUseResult<()> {
    if pinned != actual {
        return Err(ComputerUseError::new(
            ComputerUseErrorCode::InvalidTarget,
            "the live exact process or HWND instance was replaced",
        ));
    }
    Ok(())
}

fn native_source_matches_target(source: NativeFrameSource, route: ExactWindowCaptureRoute) -> bool {
    // The route classifier is deliberately conservative because a raw WGC
    // frame does not carry an HWND. A PersistentWgcCapture created from this
    // exact HWND has a stronger binding than the classifier, though. Its owner,
    // native instance, geometry, and frame publication are all revalidated on
    // the capture worker, so it is safe to retain WGC for a same-executable
    // multi-window target. The visible route remains the fallback for systems
    // where WGC construction is unavailable.
    matches!(
        (source, route),
        (
            NativeFrameSource::Wgc,
            ExactWindowCaptureRoute::Wgc | ExactWindowCaptureRoute::VerifiedVisible
        ) | (
            NativeFrameSource::PrintWindow,
            ExactWindowCaptureRoute::Wgc | ExactWindowCaptureRoute::VerifiedVisible
        ) | (
            NativeFrameSource::VerifiedVisible,
            ExactWindowCaptureRoute::VerifiedVisible
        )
    )
}

#[allow(clippy::large_enum_variant)]
enum WindowsLiveCapture {
    Prepared(dcc_cua_platform_windows::capture_preparation::PreparedEvidenceGuard),
    Persistent(dcc_cua_platform_windows::PersistentWgcCapture),
    Uninitialized,
    VerifiedVisible,
}

struct WindowsCapturedFrame {
    bgra: Arc<[u8]>,
    width: u32,
    height: u32,
    capture_mode: &'static str,
    provenance: FrameCaptureProvenance,
    measurement: Option<WindowsFrameMeasurement>,
}

struct WindowsFrameMeasurement {
    source: dcc_cua_platform_windows::WgcFrameMeasurement,
    capture: Duration,
    validation: Duration,
}

fn bind_wgc_source_clock(
    provenance: &mut FrameCaptureProvenance,
    measurement: dcc_cua_platform_windows::WgcPublishedFrameMeasurement,
    pipeline: dcc_cua_showcase::NativeCapturePipelineTiming,
    published_at_unix_ms: u128,
) -> ComputerUseResult<Instant> {
    let fail = |reason: &str| {
        ComputerUseError::new(
            ComputerUseErrorCode::StaleObservation,
            format!(
                "WGC source clock unavailable: {reason}; compositor_time_100ns={:?}; published_qpc_100ns={:?}; publication time is not capture time",
                measurement.compositor_system_relative_time_100ns, measurement.published_qpc_100ns,
            ),
        )
    };
    let clock = measurement
        .capture_clock
        .map_err(|reason| fail(reason.as_str()))?;
    let dcc_cua_platform_windows::WgcCompositorTiming::Available {
        system_relative_time_100ns,
        ..
    } = measurement.compositor
    else {
        return Err(fail("compositor_timestamp_unavailable"));
    };
    let FrameCaptureProvenance::NativeExactWindow(proof) = provenance else {
        return Err(fail("native_provenance_unavailable"));
    };
    if proof.source != NativeFrameSource::Wgc {
        return Err(fail("source_route_changed"));
    }
    let us = |duration: Duration| u64::try_from(duration.as_micros()).unwrap_or(u64::MAX);
    proof.wgc_timing = Some(dcc_cua_showcase::NativeWgcFrameTiming {
        compositor_time_100ns: system_relative_time_100ns,
        published_qpc_100ns: clock.published_qpc_100ns,
        published_at_unix_ms,
        calibration_bracket_ns: u64::try_from(clock.calibration_bracket.as_nanos())
            .unwrap_or(u64::MAX),
        pipeline,
        pool_stats: Some(measurement.pool_stats),
        source_timing: Some(dcc_cua_showcase::NativeWgcSourceTiming {
            frame_wait_us: us(measurement.source_wait),
            readback_us: us(measurement.readback_total),
            gpu_copy_map_us: us(measurement.gpu_copy_map),
            gpu_event_wait_us: us(measurement.gpu_event_wait),
            cpu_copy_us: us(measurement.cpu_copy),
        }),
    });
    Ok(clock.captured_at)
}

#[cfg(windows)]
impl From<dcc_cua_platform_windows::WgcPublishedFrameMeasurement> for FrameCaptureMeasurement {
    fn from(measurement: dcc_cua_platform_windows::WgcPublishedFrameMeasurement) -> Self {
        let compositor = match measurement.compositor {
            dcc_cua_platform_windows::WgcCompositorTiming::Available {
                system_relative_time_100ns,
                compositor_to_publish,
            } => CompositorTiming::Available {
                system_relative_time_100ns,
                compositor_to_publish,
            },
            dcc_cua_platform_windows::WgcCompositorTiming::Unavailable { reason } => {
                CompositorTiming::unavailable(reason.as_str())
            }
        };
        Self::measured(
            measurement.source_wait,
            measurement.readback_total,
            measurement.gpu_copy_map,
            measurement.cpu_copy,
            compositor,
        )
    }
}

impl WindowsLiveCapture {
    fn new(_target: WindowsLiveTarget) -> Self {
        // Initialize once through the same checked path as recovery. A typed
        // geometry error must reach the pause fence instead of being hidden by
        // an immediate second capture attempt.
        Self::Uninitialized
    }

    fn requires_capture_exclusion(&self) -> bool {
        matches!(self, Self::Prepared(_) | Self::VerifiedVisible)
    }

    fn next_frame(
        &mut self,
        target: WindowsLiveTarget,
        probe: &mut Option<WindowProbe>,
        refresh: &FrameRefresh,
        service: &mut dyn FnMut(Instant),
        yield_requested: &impl Fn() -> bool,
    ) -> ComputerUseResult<Option<WindowsCapturedFrame>> {
        let validation_started = Instant::now();
        let desktop = crate::interactive_desktop::require_exact_window_observation_available;
        if let Self::Prepared(guard) = self {
            desktop()?;
            let frame = guard.capture_frame().map_err(prepared_capture_error)?;
            validate_instance(target.instance, frame.evidence_after.instance)?;
            validate_live_native_evidence(&frame.evidence_before, &frame.evidence_after, true)?;
            let mut provenance = target.provenance(
                frame.evidence_after,
                WindowsFrameGeometry::VerifiedVisible,
                next_exact_capture_generation(),
            );
            if let FrameCaptureProvenance::NativeExactWindow(proof) = &mut provenance {
                proof.capture_preparation =
                    Some(dcc_cua_showcase::PreparedCaptureFrameProvenance {
                        preparation_id: frame.preparation_id,
                        actual_foreground: frame.actual_foreground,
                        captured_at_ms: frame.captured_at_ms,
                    });
            }
            guard.validate().map_err(prepared_capture_error)?;
            return Ok(Some(WindowsCapturedFrame {
                bgra: frame.capture.bgra.into(),
                width: frame.capture.width,
                height: frame.capture.height,
                capture_mode: "passive_prepared_visible",
                provenance,
                measurement: None,
            }));
        }
        if matches!(self, Self::VerifiedVisible) {
            desktop()?;
            let before = target.evidence(false)?;
            let visible = capture_verified_visible_bgra(
                target.process_id,
                target.window_handle,
                before,
                false,
            )?;
            let after = target.evidence(false)?;
            validate_live_native_evidence(&before, &after, true)?;
            validate_live_native_evidence(&visible.evidence, &after, true)?;
            return Ok(Some(WindowsCapturedFrame {
                bgra: visible.capture.bgra.into(),
                width: visible.capture.width,
                height: visible.capture.height,
                capture_mode: "verified_visible",
                measurement: None,
                provenance: target.provenance(
                    after,
                    WindowsFrameGeometry::VerifiedVisible,
                    visible.generation,
                ),
            }));
        }
        // Both sides read fresh native metadata and the owner's desktop.
        // A worker creation failure retains the serial verification path.
        let before = match probe {
            Some(probe) => probe.read(desktop)?,
            None => {
                desktop()?;
                target.evidence(true)?
            }
        };
        validate_live_native_evidence(&before, &before, false)?;
        let source_started = Instant::now();
        let result = match self {
            Self::Persistent(capture) => {
                refresh.set_wake(Some(capture.wake_sender()));
                match capture.next_shared_frame_until(FIRST_FRAME_TIMEOUT, service, || {
                    yield_requested() || refresh.is_requested()
                }) {
                    Ok(None) if !yield_requested() && refresh.take() => {
                        capture.refresh_subscription().map_err(map_live_wgc_error)?;
                        refresh.set_wake(Some(capture.wake_sender()));
                        capture
                            .next_shared_frame_until(FIRST_FRAME_TIMEOUT, service, yield_requested)
                            .map(|frame| frame.map(|frame| (frame, "demand_refreshed_wgc")))
                            .map_err(map_live_wgc_error)
                    }
                    Ok(frame) => Ok(frame.map(|frame| (frame, "persistent_wgc"))),
                    Err(error) if error.geometry_failure().is_some() => {
                        return Err(map_live_wgc_error(error));
                    }
                    Err(_) if yield_requested() => return Ok(None),
                    Err(error) if error.is_timeout() => {
                        // A static window need not tear down the D3D11 device and
                        // capture item: rotate only the subscription first, then
                        // fall back to full reinitialization if refresh fails.
                        if capture.refresh_subscription().is_ok() {
                            refresh.set_wake(Some(capture.wake_sender()));
                            match capture.next_shared_frame_until(
                                FIRST_FRAME_TIMEOUT,
                                service,
                                yield_requested,
                            ) {
                                Ok(frame) => {
                                    Ok(frame.map(|frame| (frame, "timeout_refreshed_wgc")))
                                }
                                Err(err) if err.geometry_failure().is_some() => {
                                    return Err(map_live_wgc_error(err));
                                }
                                Err(_) if yield_requested() => return Ok(None),
                                Err(_) => {
                                    let res = self.reinitialize(
                                        target,
                                        "reinitialized_wgc_recovery",
                                        service,
                                        yield_requested,
                                    );
                                    if let Self::Persistent(c) = self {
                                        refresh.set_wake(Some(c.wake_sender()));
                                    }
                                    res
                                }
                            }
                        } else {
                            let res = self.reinitialize(
                                target,
                                "reinitialized_wgc_recovery",
                                service,
                                yield_requested,
                            );
                            if let Self::Persistent(c) = self {
                                refresh.set_wake(Some(c.wake_sender()));
                            }
                            res
                        }
                    }
                    Err(_) => {
                        let res = self.reinitialize(
                            target,
                            "reinitialized_wgc_recovery",
                            service,
                            yield_requested,
                        );
                        if let Self::Persistent(c) = self {
                            refresh.set_wake(Some(c.wake_sender()));
                        }
                        res
                    }
                }
            }
            Self::Uninitialized => {
                let res = self.reinitialize(
                    target,
                    if target.route == ExactWindowCaptureRoute::VerifiedVisible {
                        "persistent_wgc_exact_hwnd"
                    } else {
                        "persistent_wgc"
                    },
                    service,
                    yield_requested,
                );
                if let Self::Persistent(c) = self {
                    refresh.set_wake(Some(c.wake_sender()));
                }
                res
            }
            Self::VerifiedVisible => unreachable!("visible producer returned above"),
            Self::Prepared(_) => unreachable!("prepared producer returned above"),
        };
        let Some((frame, capture_mode)) = result.inspect_err(|error| {
            if target.route == ExactWindowCaptureRoute::VerifiedVisible
                && error.code == ComputerUseErrorCode::CaptureFailed
            {
                // Acquire exclusion on the next frame before capturing visible pixels.
                *self = Self::VerifiedVisible;
            }
        })?
        else {
            return Ok(None);
        };
        let source_capture_duration = source_started.elapsed();
        let after = match probe {
            Some(probe) => probe.read(desktop)?,
            None => {
                let after = target.evidence(true)?;
                desktop()?;
                after
            }
        };
        validate_live_native_evidence(&before, &after, false)?;
        let geometry = resolve_live_wgc_geometry(
            before,
            after,
            frame.geometry,
            frame.bgra.len(),
            frame.width,
            frame.height,
        )?;
        Ok(Some(WindowsCapturedFrame {
            bgra: frame.bgra,
            width: frame.width,
            height: frame.height,
            capture_mode,
            provenance: target.provenance(
                after,
                WindowsFrameGeometry::Wgc(geometry),
                next_exact_capture_generation(),
            ),
            measurement: Some(WindowsFrameMeasurement {
                source: frame.measurement,
                capture: source_capture_duration,
                validation: validation_started
                    .elapsed()
                    .saturating_sub(source_capture_duration),
            }),
        }))
    }

    fn reinitialize(
        &mut self,
        target: WindowsLiveTarget,
        capture_mode: &'static str,
        service: &mut dyn FnMut(Instant),
        yield_requested: &impl Fn() -> bool,
    ) -> ComputerUseResult<Option<(dcc_cua_platform_windows::SharedWgcFrame, &'static str)>> {
        let mut capture = dcc_cua_platform_windows::PersistentWgcCapture::new(
            target.process_id,
            target.window_handle,
        )
        .map_err(map_live_wgc_error)?;
        let frame = capture
            .next_shared_frame_until(FIRST_FRAME_TIMEOUT, service, yield_requested)
            .map_err(map_live_wgc_error)?;
        *self = Self::Persistent(capture);
        Ok(frame.map(|frame| (frame, capture_mode)))
    }
}

struct FramePacer {
    interval: Duration,
    next_deadline: Instant,
    previous_wgc_capture: Option<Instant>,
}

impl FramePacer {
    fn new(interval: Duration, now: Instant) -> Self {
        Self {
            interval,
            next_deadline: now,
            previous_wgc_capture: None,
        }
    }

    fn remaining(&self, now: Instant) -> Duration {
        self.next_deadline.saturating_duration_since(now)
    }

    /// Only a published frame consumes a slot. Keep the phase through small
    /// overruns, but never repay a full missed interval with a burst.
    fn published(&mut self, capture_started: Instant, wgc_capture: Option<Instant>) {
        let missed_slot = self.next_deadline + self.interval;
        if capture_started >= missed_slot {
            // If the last compositor timestamp itself crossed one extra slot,
            // skip that slot but keep the fractional overrun. Never credit
            // time spent waiting for admission, control work or a late wake.
            // Longer silences start a fresh cadence.
            let overrun = match (self.previous_wgc_capture, wgc_capture) {
                (Some(source), Some(_)) if capture_started < missed_slot + self.interval => source
                    .saturating_duration_since(missed_slot)
                    .min(self.interval / 2),
                _ => Duration::ZERO,
            };
            self.next_deadline = capture_started - overrun;
        }
        self.next_deadline += self.interval;
        self.previous_wgc_capture = wgc_capture;
    }

    fn reset(&mut self, now: Instant) {
        self.next_deadline = now;
        self.previous_wgc_capture = None;
    }
}

pub(super) fn run_windows_capture_loop(context: super::NativeCaptureLoop) {
    let super::NativeCaptureLoop {
        refresh,
        target,
        preparation,
        capture_exclusion,
        recording_authorization,
        fps,
        started_interrupt_generation,
        sender,
        shutdown,
        publications,
    } = context;
    let _timer_guard = dcc_cua_platform_windows::HighResolutionTimerGuard::acquire();
    let interval = frame_interval(fps);
    let mut pacer = FramePacer::new(interval, Instant::now());
    let mut sequence = 0_u64;
    // The owner is the only thread allowed to validate the original proof.
    // Reuse this path at frame boundaries and during interruptible WGC waits.
    let service_pending = |held: Option<&crate::execution_fence::CaptureExclusionGuard>,
                           frame_deadline| {
        let Some(work) = publications.take() else {
            return false;
        };
        service_native_publication(
            work,
            target,
            preparation.as_ref(),
            capture_exclusion.as_ref(),
            PublicationExclusion {
                held,
                frame_deadline,
            },
            &sender,
            &shutdown,
        );
        true
    };
    let mut probe = if preparation.is_none() && fps >= 24 {
        WindowProbe::for_target(target)
    } else {
        None
    };
    let mut capture = preparation.as_ref().map_or_else(
        || WindowsLiveCapture::new(target),
        |guard| WindowsLiveCapture::Prepared(guard.clone()),
    );
    loop {
        if shutdown.is_requested()
            || sender.is_closed()
            || interrupt_generation_changed(started_interrupt_generation, interrupt_generation())
        {
            return;
        }
        // The post-capture admission below is the authoritative revocation
        // fence. A pre-capture lock probe only waits behind the encoder's
        // admission while adding no safety, because a frame still must pass
        // admission again before publication.
        let recording_precheck = Duration::ZERO;
        // The producer services its single outstanding control request before
        // starting another frame, so it never races itself for exclusion.
        if service_pending(None, None) {
            continue;
        }
        // A control wake may be early or its handler may run past the slot.
        // Recheck the same deadline after servicing it on this owner.
        let wait = pacer.remaining(Instant::now());
        if !wait.is_zero() {
            if shutdown.wait_timeout_or_work(wait, || publications.has_pending()) {
                return;
            }
            continue;
        }
        let capture_started = Instant::now();
        let captured = (|| {
            let exclusion = if capture.requires_capture_exclusion() {
                capture_exclusion
                    .as_ref()
                    .map(crate::execution_fence::CaptureExclusionSource::begin)
                    .transpose()
                    .map_err(|error| {
                        ComputerUseError::new(
                            ComputerUseErrorCode::CaptureFailed,
                            error.to_string(),
                        )
                    })?
            } else {
                None
            };
            let exclusion_acquire = capture_started.elapsed();
            let frame = capture.next_frame(
                target,
                &mut probe,
                &refresh,
                &mut |deadline| {
                    service_pending(exclusion.as_ref(), Some(deadline));
                },
                &|| {
                    shutdown.is_requested()
                        || sender.is_closed()
                        || interrupt_generation_changed(
                            started_interrupt_generation,
                            interrupt_generation(),
                        )
                        || publications.has_pending()
                },
            )?;
            Ok((frame, exclusion, exclusion_acquire))
        })();
        match captured {
            // A cooperative yield does not consume a sequence, pause the
            // stream, or enter WGC recovery. Service control at loop entry.
            Ok((None, _, _)) => continue,
            Ok((Some(mut frame), exclusion, exclusion_acquire)) => {
                if shutdown.is_requested()
                    || interrupt_generation_changed(
                        started_interrupt_generation,
                        interrupt_generation(),
                    )
                {
                    return;
                }
                let mut admission_duration = Duration::ZERO;
                let mut publication_validation_duration = Duration::ZERO;
                let mut discard_input_frame = false;
                let admission = admit_frame_publication(
                    || {
                        let started = Instant::now();
                        let result = recording_authorization
                            .as_ref()
                            .map(|authorization| authorization.admit())
                            .transpose()
                            .map_err(|reason| {
                                ComputerUseError::new(ComputerUseErrorCode::InvalidAction, reason)
                            });
                        admission_duration = started.elapsed();
                        result
                    },
                    || {
                        let started = Instant::now();
                        let result = (|| {
                            if let Some(source) = capture_exclusion.as_ref() {
                                // An owned input transition can temporarily make
                                // exclusion unprovable. Discard these exact bytes.
                                // No peer is hidden and no target check is waived.
                                let check = if capture.requires_capture_exclusion() {
                                    source.validate_active().map(|()| false)
                                } else {
                                    source.live_input_blocks_frame()
                                };
                                discard_input_frame = check.map_err(|error| {
                                    ComputerUseError::new(
                                        ComputerUseErrorCode::InvalidTarget,
                                        error.to_string(),
                                    )
                                })?;
                            }
                            // Recording admission and indicator validation may
                            // outlive the earlier prepared capture fence.
                            let frame_preparation_id = match &frame.provenance {
                                FrameCaptureProvenance::NativeExactWindow(proof) => proof
                                    .capture_preparation
                                    .as_ref()
                                    .map(|prepared| prepared.preparation_id),
                                FrameCaptureProvenance::Portable => None,
                            };
                            validate_prepared_frame_publication(frame_preparation_id, || {
                                preparation
                                    .as_ref()
                                    .map(|guard| {
                                        guard.preparation_id().map_err(prepared_capture_error)
                                    })
                                    .transpose()
                            })
                        })();
                        publication_validation_duration = started.elapsed();
                        result
                    },
                );
                let admission = match admission {
                    Ok(admission) => admission,
                    Err(error) => {
                        sender.send_modify(|status| status.record_terminal_error(&error));
                        return;
                    }
                };
                if shutdown.is_requested()
                    || interrupt_generation_changed(
                        started_interrupt_generation,
                        interrupt_generation(),
                    )
                {
                    return;
                }
                if discard_input_frame {
                    // Nothing from this frame may enter the decision cache,
                    // recorder, sequence space or publication queue. Release
                    // the leases before sleeping, then acquire a new frame.
                    drop(frame);
                    drop(admission);
                    drop(exclusion);
                    sender.send_modify(|status| {
                        status.input_overlay_frames_discarded =
                            status.input_overlay_frames_discarded.saturating_add(1);
                    });
                    if shutdown
                        .wait_timeout_or_work(interval.min(Duration::from_millis(15)), || {
                            publications.has_pending()
                        })
                    {
                        return;
                    }
                    pacer.reset(Instant::now());
                    continue;
                }
                let (captured_at, measurement) = if let Some(measurement) = frame.measurement {
                    let measured = measurement.source.at_publish();
                    let micros = |duration: Duration| {
                        u64::try_from(duration.as_micros()).unwrap_or(u64::MAX)
                    };
                    let pipeline = dcc_cua_showcase::NativeCapturePipelineTiming {
                        recording_precheck_us: micros(recording_precheck),
                        exclusion_acquire_us: micros(exclusion_acquire),
                        source_capture_us: micros(measurement.capture),
                        source_validation_us: micros(measurement.validation),
                        recording_admission_us: micros(admission_duration),
                        publication_validation_us: micros(publication_validation_duration),
                    };
                    let published_at_unix_ms =
                        SystemTime::now()
                            .duration_since(UNIX_EPOCH)
                            .map_or(0, |wall| {
                                wall.saturating_sub(
                                    measured.capture_clock.map_or(Duration::ZERO, |clock| {
                                        clock.published_at.elapsed()
                                    }),
                                )
                                .as_millis()
                            });
                    match bind_wgc_source_clock(
                        &mut frame.provenance,
                        measured,
                        pipeline,
                        published_at_unix_ms,
                    ) {
                        Ok(captured_at) => (captured_at, FrameCaptureMeasurement::from(measured)),
                        Err(error) => {
                            drop(admission);
                            drop(exclusion);
                            sender.send_modify(|status| status.record_paused_error(&error));
                            if shutdown.wait_timeout_or_work(PAUSE_RETRY_INTERVAL, || {
                                publications.has_pending()
                            }) {
                                return;
                            }
                            pacer.reset(Instant::now());
                            continue;
                        }
                    }
                } else {
                    (
                        // A visible capture has no compositor clock. The start
                        // of its capture is the conservative freshness bound.
                        capture_started,
                        FrameCaptureMeasurement::unavailable(
                            "verified_visible_has_no_compositor_or_split_timing",
                        ),
                    )
                };
                let wgc_capture =
                    matches!(measurement.compositor, CompositorTiming::Available { .. })
                        .then_some(captured_at);
                sequence = sequence.saturating_add(1);
                // Keep the previous buffer alive across watch notification.
                // Releasing a multi-megabyte frame while holding the watch write
                // lock can block both the recorder and the brush clock.
                let mut retired = None;
                sender.send_modify(|status| {
                    retired = status.latest();
                    status.publish_measured_frame(
                        LiveObservationFrame::new(
                            sequence,
                            frame.bgra,
                            frame.width,
                            frame.height,
                            captured_at,
                        )
                        .with_provenance(frame.provenance),
                        capture_started.elapsed(),
                        frame.capture_mode,
                        measurement,
                    )
                });
                drop(admission);
                drop(retired);
                pacer.published(capture_started, wgc_capture);
                // A request queued during readback borrows this already owned
                // guard. It never performs a nested exclusion acquisition.
                service_pending(exclusion.as_ref(), None);
            }
            Err(error) => {
                // Do not repeat a stalled native call on the capture owner.
                // Retire the stream, including all previously eligible pixels.
                if probe.as_ref().is_some_and(WindowProbe::stopped) {
                    sender.send_modify(|status| status.record_terminal_error(&error));
                    return;
                }
                let error = target.require_instance().err().unwrap_or(error);
                // A failed native frame must revoke eligibility of the old latest frame.
                // Exact identity/route failures are terminal; temporary proof failures pause.
                if terminal_capture_error(&error) {
                    sender.send_modify(|status| status.record_terminal_error(&error));
                    return;
                }
                sender.send_modify(|status| status.record_paused_error(&error));
                if shutdown
                    .wait_timeout_or_work(PAUSE_RETRY_INTERVAL, || publications.has_pending())
                {
                    return;
                }
                pacer.reset(Instant::now());
            }
        }
    }
}

struct PublicationExclusion<'a> {
    held: Option<&'a crate::execution_fence::CaptureExclusionGuard>,
    frame_deadline: Option<Instant>,
}

impl PublicationExclusion<'_> {
    fn deadline(&self, publication: Instant) -> Instant {
        self.frame_deadline
            .map_or(publication, |frame| frame.min(publication))
    }
}

/// Runs only on the existing capture owner. No Win32 guard crosses a thread or await.
fn service_native_publication(
    mut work: native_publication::PublicationWork<NativePublicationCheck, ComputerUseResult<()>>,
    target: WindowsLiveTarget,
    preparation: Option<&dcc_cua_platform_windows::capture_preparation::PreparedEvidenceGuard>,
    capture_exclusion: Option<&crate::execution_fence::CaptureExclusionSource>,
    exclusion: PublicationExclusion<'_>,
    sender: &watch::Sender<LiveObservationStatus>,
    shutdown: &LiveObservationShutdown,
) {
    let check = work.take_payload();
    let metadata = work.metadata();
    let deadline = exclusion.deadline(work.deadline());
    let require_live = || {
        match (preparation, check.proof.capture_preparation.as_ref()) {
            (Some(guard), Some(proof)) => {
                guard.validate().map_err(prepared_capture_error)?;
                if proof.preparation_id != guard.preparation_id().map_err(prepared_capture_error)? {
                    return Err(ComputerUseError::new(
                        ComputerUseErrorCode::InvalidTarget,
                        "prepared recording frame has no preparation identity",
                    ));
                }
            }
            (None, None) => {}
            _ => {
                return Err(ComputerUseError::new(
                    ComputerUseErrorCode::InvalidTarget,
                    "recording frame and producer changed their preparation binding",
                ));
            }
        }
        work.ensure_live(Instant::now())
            .map_err(native_publication_failure)?;
        if Instant::now() >= deadline {
            return Err(native_publication_failure(
                native_publication::Failure::Deadline,
            ));
        }
        if shutdown.is_requested()
            || interrupt_generation_changed(metadata.started_generation, interrupt_generation())
        {
            return Err(ComputerUseError::new(
                ComputerUseErrorCode::InvalidAction,
                "native recording was interrupted before its first-frame acknowledgement",
            ));
        }
        if metadata != check.metadata
            || metadata.stream_id != target.stream_id
            || check.proof.stream_id != target.stream_id
            || metadata.sequence == 0
            || check.proof.process_id != target.process_id
            || check.proof.window_handle != target.window_handle
            || check.target.pid != target.process_id
            || check.target.window_id != target.window_handle
            || !native_source_matches_target(check.proof.source, target.route)
            || check.proof.native_instance.process_creation_time_100ns
                != target.instance.process_creation_time_100ns
            || check.proof.native_instance.window_thread_id != target.instance.window_thread_id
            || check.proof.native_instance.window_class_hash != target.instance.window_class_hash
            || check.proof.native_instance.owner_window_handle
                != target.instance.owner_window_handle
        {
            return Err(ComputerUseError::new(
                ComputerUseErrorCode::StaleObservation,
                "native publication request changed its exact captured source",
            ));
        }
        sender
            .borrow()
            .validate_frame_eligibility(metadata.sequence)?;
        crate::interactive_desktop::require_exact_window_observation_available()
    };
    if let Err(error) = require_live() {
        let _ = work.complete(Err(error), Instant::now());
        return;
    }
    let Some(source) = capture_exclusion else {
        let error = ComputerUseError::new(
            ComputerUseErrorCode::OverlayExclusionUnavailable,
            "native recording publication requires its owned overlay exclusion source",
        );
        let _ = work.complete(Err(error), Instant::now());
        return;
    };
    let acquired_exclusion = if exclusion.held.is_none() {
        match source.begin_until(deadline) {
            Ok(guard) => Some(guard),
            Err(error) => {
                let _ = work.complete(Err((check.map_exclusion_error)(error)), Instant::now());
                return;
            }
        }
    } else {
        None
    };
    // Both branches retain an actual guard until the single-use reply is sent.
    let _exclusion = exclusion.held.or(acquired_exclusion.as_ref());
    let result = (|| {
        require_live()?;
        source
            .validate_active()
            .map_err(check.map_exclusion_error)?;
        (check.validate)(&check.proof, &check.target)?;
        source
            .validate_active()
            .map_err(check.map_exclusion_error)?;
        require_live()
    })();
    let _ = work.complete(result, Instant::now());
}

#[cfg(test)]
mod tests;
