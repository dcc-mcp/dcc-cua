use std::sync::Arc;
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, SyncSender, sync_channel};
use std::time::{Duration, Instant};

use crate::capture_geometry::{
    MAX_WGC_FRAME_PIXELS, WgcFrameGeometry, WgcGeometryError, validate_wgc_frame_geometry,
};
use thiserror::Error;
use windows::{
    Foundation::{EventRegistrationToken, TypedEventHandler},
    Graphics::{
        Capture::{
            Direct3D11CaptureFrame, Direct3D11CaptureFramePool, GraphicsCaptureItem,
            GraphicsCaptureSession,
        },
        DirectX::{Direct3D11::IDirect3DDevice, DirectXPixelFormat},
        SizeInt32,
    },
    Win32::{
        Foundation::HWND,
        Graphics::{
            Direct3D::{
                D3D_DRIVER_TYPE, D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_WARP,
                D3D_FEATURE_LEVEL_11_0,
            },
            Direct3D11::{
                D3D11_CPU_ACCESS_READ, D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_MAP_READ,
                D3D11_MAPPED_SUBRESOURCE, D3D11_SDK_VERSION, D3D11_TEXTURE2D_DESC,
                D3D11_USAGE_STAGING, D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext,
                ID3D11Texture2D,
            },
            Dxgi::IDXGIDevice,
        },
        Media::{TIMERR_NOERROR, timeBeginPeriod, timeEndPeriod},
        System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency},
        System::WinRT::{
            Direct3D11::{CreateDirect3D11DeviceFromDXGIDevice, IDirect3DDxgiInterfaceAccess},
            Graphics::Capture::IGraphicsCaptureItemInterop,
        },
        UI::WindowsAndMessaging::IsIconic,
    },
    core::{IInspectable, Interface},
};

mod gpu_completion;
use dcc_cua_showcase::NativeFramePoolStats as FramePoolStats;
use gpu_completion::Completion;
mod readback;
use readback::{MappedBgra, ReadbackBuffer, SharedSlots};

const PIXEL_FORMAT: DirectXPixelFormat = DirectXPixelFormat::B8G8R8A8UIntNormalized;
const FRAME_POOL_SIZE: i32 = 2;
// Cooperative work remains interruptible even when a static window goes silent.
const IDLE_CONTROL_INTERVAL: Duration = Duration::from_millis(25);
const MAX_FUTURE_SOURCE_WAIT: Duration = Duration::from_millis(50);

/// RAII guard that requests 1 ms Windows multimedia timer resolution via
/// `timeBeginPeriod(1)` and restores it via `timeEndPeriod(1)` on drop.
///
/// Without this guard, `std::thread::sleep` and `Condvar::wait_timeout` on
/// Windows quantize to the default 15.625 ms system timer tick, causing
/// substantial frame-pacing overshoot when targeting 30+ fps.
#[derive(Debug)]
pub struct HighResolutionTimerGuard {
    active: bool,
}

impl HighResolutionTimerGuard {
    pub fn acquire() -> Self {
        // SAFETY: `timeBeginPeriod(1)` requests 1 ms timer resolution and is
        // always paired with `timeEndPeriod(1)` in `Drop` when it succeeds.
        let active = unsafe { timeBeginPeriod(1) } == TIMERR_NOERROR;
        Self { active }
    }

    pub const fn is_active(&self) -> bool {
        self.active
    }
}

impl Drop for HighResolutionTimerGuard {
    fn drop(&mut self) {
        if self.active {
            // SAFETY: Paired with the successful `timeBeginPeriod(1)` call in `acquire`.
            unsafe {
                let _ = timeEndPeriod(1);
            }
        }
    }
}

fn create_d3d11_device_with_fallback<D, E>(
    mut create: impl FnMut(D3D_DRIVER_TYPE) -> Result<D, E>,
) -> Result<(D, bool), (E, E)> {
    match create(D3D_DRIVER_TYPE_HARDWARE) {
        Ok(device) => Ok((device, false)),
        Err(hw_error) => match create(D3D_DRIVER_TYPE_WARP) {
            Ok(device) => Ok((device, true)),
            Err(warp_error) => Err((hw_error, warp_error)),
        },
    }
}

#[derive(Debug, Error)]
#[error("persistent WGC capture failed: {message}")]
pub struct WgcCaptureError {
    message: String,
    geometry_failure: Option<WgcGeometryError>,
    timeout: bool,
}

impl WgcCaptureError {
    /// Geometry/proof failure is not backend unavailability and must not trigger fallback.
    pub const fn geometry_failure(&self) -> Option<WgcGeometryError> {
        self.geometry_failure
    }

    /// True when the capture session stayed healthy but no new frame arrived within timeout.
    pub const fn is_timeout(&self) -> bool {
        self.timeout
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WgcCompositorTimingUnavailable {
    FrameTimestampUnavailable,
    PerformanceCounterUnavailable,
    TimestampAfterPublish,
    LatencyOverflow,
    CalibrationBracketTooWide,
}

impl WgcCompositorTimingUnavailable {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::FrameTimestampUnavailable => "frame_timestamp_unavailable",
            Self::PerformanceCounterUnavailable => "performance_counter_unavailable",
            Self::TimestampAfterPublish => "timestamp_after_publish",
            Self::LatencyOverflow => "latency_overflow",
            Self::CalibrationBracketTooWide => "calibration_bracket_too_wide",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WgcCompositorTiming {
    Available {
        system_relative_time_100ns: i64,
        compositor_to_publish: Duration,
    },
    Unavailable {
        reason: WgcCompositorTimingUnavailable,
    },
}

pub(crate) fn compositor_timing_from_100ns(
    system_relative_time_100ns: Option<i64>,
    publish_time_100ns: Option<i64>,
) -> WgcCompositorTiming {
    let Some(system_relative_time_100ns) = system_relative_time_100ns.filter(|time| *time >= 0)
    else {
        return WgcCompositorTiming::Unavailable {
            reason: WgcCompositorTimingUnavailable::FrameTimestampUnavailable,
        };
    };
    let Some(publish_time_100ns) = publish_time_100ns else {
        return WgcCompositorTiming::Unavailable {
            reason: WgcCompositorTimingUnavailable::PerformanceCounterUnavailable,
        };
    };
    let Some(delta_100ns) = publish_time_100ns.checked_sub(system_relative_time_100ns) else {
        return WgcCompositorTiming::Unavailable {
            reason: WgcCompositorTimingUnavailable::LatencyOverflow,
        };
    };
    let Ok(delta_100ns) = u64::try_from(delta_100ns) else {
        return WgcCompositorTiming::Unavailable {
            reason: WgcCompositorTimingUnavailable::TimestampAfterPublish,
        };
    };
    let Some(nanoseconds) = delta_100ns.checked_mul(100) else {
        return WgcCompositorTiming::Unavailable {
            reason: WgcCompositorTimingUnavailable::LatencyOverflow,
        };
    };
    WgcCompositorTiming::Available {
        system_relative_time_100ns,
        compositor_to_publish: Duration::from_nanos(nanoseconds),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
/// Timings measured around one frame after it is available from the WGC pool.
/// `source_wait` is deliberately separate from GPU/CPU readback work.
pub struct WgcFrameMeasurement {
    pub source_wait: Duration,
    pub readback_total: Duration,
    pub gpu_copy_map: Duration,
    pub gpu_event_wait: Duration,
    pub pool_stats: FramePoolStats,
    pub cpu_copy: Duration,
    compositor_system_relative_time_100ns: Option<i64>,
}

impl WgcFrameMeasurement {
    pub const fn new(
        source_wait: Duration,
        readback_total: Duration,
        gpu_copy_map: Duration,
        cpu_copy: Duration,
        compositor_system_relative_time_100ns: Option<i64>,
    ) -> Self {
        Self {
            source_wait,
            readback_total,
            gpu_copy_map,
            gpu_event_wait: Duration::ZERO,
            pool_stats: FramePoolStats {
                timeout_probes: 0,
                dequeued: 0,
                recovered_on_timeout: false,
                delivery: None,
            },
            cpu_copy,
            compositor_system_relative_time_100ns,
        }
    }

    pub(crate) fn at_publish_time_100ns(
        self,
        publish_time_100ns: Option<i64>,
    ) -> WgcPublishedFrameMeasurement {
        WgcPublishedFrameMeasurement {
            source_wait: self.source_wait,
            readback_total: self.readback_total,
            gpu_copy_map: self.gpu_copy_map,
            gpu_event_wait: self.gpu_event_wait,
            pool_stats: self.pool_stats,
            cpu_copy: self.cpu_copy,
            compositor_system_relative_time_100ns: self.compositor_system_relative_time_100ns,
            published_qpc_100ns: publish_time_100ns,
            compositor: compositor_timing_from_100ns(
                self.compositor_system_relative_time_100ns,
                publish_time_100ns,
            ),
            capture_clock: Err(WgcCompositorTimingUnavailable::PerformanceCounterUnavailable),
        }
    }

    pub fn at_publish(self) -> WgcPublishedFrameMeasurement {
        self.at_publish_with_sample(|| {
            let before = Instant::now();
            let qpc = performance_counter_time_100ns();
            (before, qpc, Instant::now())
        })
    }

    fn at_publish_with_sample(
        self,
        mut sample: impl FnMut() -> (Instant, Option<i64>, Instant),
    ) -> WgcPublishedFrameMeasurement {
        for attempt in 0..3 {
            let (before, qpc, after) = sample();
            let mut measurement = self.at_publish_time_100ns(qpc);
            measurement.capture_clock =
                map_compositor_clock(measurement.compositor, qpc, before, after);

            // Some DWM/WGC frames arrive just before their compositor clock
            // boundary. Do not publish a fabricated capture time and do not
            // turn that normal vblank lead into a permanent pause. Wait for
            // the bounded source lead, then calibrate again against a fresh
            // QPC sample. Large or unmeasurable leads still fail closed.
            if attempt < 2
                && measurement.capture_clock
                    == Err(WgcCompositorTimingUnavailable::TimestampAfterPublish)
                && let (Some(source), Some(published)) = (
                    measurement.compositor_system_relative_time_100ns,
                    measurement.published_qpc_100ns,
                )
                && let Some(wait_100ns) = source
                    .checked_sub(published)
                    .and_then(|delta| u64::try_from(delta).ok())
                && let Some(wait) = wait_100ns
                    .checked_mul(100)
                    .map(Duration::from_nanos)
                    .filter(|wait| *wait <= MAX_FUTURE_SOURCE_WAIT)
            {
                std::thread::sleep(wait);
                continue;
            }
            if attempt == 2
                || measurement.capture_clock
                    != Err(WgcCompositorTimingUnavailable::CalibrationBracketTooWide)
            {
                return measurement;
            }
        }
        unreachable!("the third calibration sample always returns")
    }
}

/// A bounded mapping of the real compositor QPC timestamp, never a new capture.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WgcCaptureClock {
    pub captured_at: Instant,
    pub published_at: Instant,
    pub published_qpc_100ns: i64,
    pub calibration_bracket: Duration,
}

fn map_compositor_clock(
    timing: WgcCompositorTiming,
    qpc: Option<i64>,
    before: Instant,
    after: Instant,
) -> Result<WgcCaptureClock, WgcCompositorTimingUnavailable> {
    let latency = match timing {
        WgcCompositorTiming::Available {
            compositor_to_publish,
            ..
        } => compositor_to_publish,
        WgcCompositorTiming::Unavailable { reason } => return Err(reason),
    };
    let bracket = after
        .checked_duration_since(before)
        .filter(|bracket| *bracket <= Duration::from_millis(2))
        .ok_or(WgcCompositorTimingUnavailable::CalibrationBracketTooWide)?;
    let midpoint = before + bracket / 2;
    Ok(WgcCaptureClock {
        captured_at: midpoint
            .checked_sub(latency)
            .ok_or(WgcCompositorTimingUnavailable::LatencyOverflow)?,
        published_at: after,
        published_qpc_100ns: qpc
            .ok_or(WgcCompositorTimingUnavailable::PerformanceCounterUnavailable)?,
        calibration_bracket: bracket,
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WgcPublishedFrameMeasurement {
    pub source_wait: Duration,
    pub readback_total: Duration,
    pub gpu_copy_map: Duration,
    pub gpu_event_wait: Duration,
    pub pool_stats: FramePoolStats,
    pub cpu_copy: Duration,
    // Preserve the raw clock pair even when the frame clock is rejected.
    pub compositor_system_relative_time_100ns: Option<i64>,
    pub published_qpc_100ns: Option<i64>,
    pub compositor: WgcCompositorTiming,
    pub capture_clock: Result<WgcCaptureClock, WgcCompositorTimingUnavailable>,
}

#[derive(Debug)]
pub struct PersistentWgcFrame<Buffer = Vec<u8>> {
    pub bgra: Buffer,
    pub width: u32,
    pub height: u32,
    pub measurement: WgcFrameMeasurement,
    pub geometry: WgcFrameGeometry,
}

pub type SharedWgcFrame = PersistentWgcFrame<Arc<[u8]>>;

fn performance_counter_time_100ns() -> Option<i64> {
    let mut counter = 0_i64;
    let mut frequency = 0_i64;
    unsafe {
        QueryPerformanceCounter(&mut counter).ok()?;
        QueryPerformanceFrequency(&mut frequency).ok()?;
    }
    if counter < 0 || frequency <= 0 {
        return None;
    }
    i64::try_from(
        i128::from(counter)
            .checked_mul(10_000_000)?
            .checked_div(i128::from(frequency))?,
    )
    .ok()
}

fn capture_error(context: &str, error: impl std::fmt::Display) -> WgcCaptureError {
    WgcCaptureError {
        message: format!("{context}: {error}"),
        geometry_failure: None,
        timeout: false,
    }
}

fn invalid_target(message: impl Into<String>) -> WgcCaptureError {
    WgcCaptureError {
        message: message.into(),
        geometry_failure: None,
        timeout: false,
    }
}

fn frame_timeout(timeout: Duration) -> WgcCaptureError {
    WgcCaptureError {
        message: format!("no WGC frame arrived within {} ms", timeout.as_millis()),
        geometry_failure: None,
        timeout: true,
    }
}

fn geometry_error(reason: WgcGeometryError) -> WgcCaptureError {
    WgcCaptureError {
        message: reason.to_string(),
        geometry_failure: Some(reason),
        timeout: false,
    }
}

fn actual_size(size: SizeInt32) -> Result<[u32; 2], WgcCaptureError> {
    if size.Width <= 0
        || size.Height <= 0
        || (size.Width as usize)
            .checked_mul(size.Height as usize)
            .is_none_or(|count| count > MAX_WGC_FRAME_PIXELS)
    {
        return Err(geometry_error(WgcGeometryError::InvalidFrameSize));
    }
    Ok([size.Width as u32, size.Height as u32])
}

/// The live owner also services first-frame validation while waiting for WGC.
/// Source wait and GPU retries share the same absolute frame deadline.
struct FrameWait<'a> {
    deadline: Instant,
    service: Option<&'a mut dyn FnMut(Instant)>,
}

// The first busy Map submits the copy. Probe once after servicing control
// before paying a timer tick, then back off for genuinely busy devices.
fn gpu_retry_delay(retries: u32, remaining: Duration) -> Duration {
    Duration::from_millis(u64::from(retries.min(2))).min(remaining)
}

impl FrameWait<'_> {
    fn service_pending(&mut self) {
        if Instant::now() < self.deadline
            && let Some(service) = self.service.as_mut()
        {
            service(self.deadline);
        }
    }

    fn poll<T>(
        &mut self,
        mut try_now: impl FnMut() -> Option<T>,
        mut pause: impl FnMut(Duration),
    ) -> Option<T> {
        let mut retries = 0_u32;
        while Instant::now() < self.deadline {
            if let Some(value) = try_now() {
                return Some(value);
            }
            self.service_pending();
            let remaining = self.deadline.saturating_duration_since(Instant::now());
            let delay = gpu_retry_delay(retries, remaining);
            if !delay.is_zero() {
                pause(delay);
            }
            retries = retries.saturating_add(1);
        }
        None
    }

    fn latest_frame<T>(&mut self, mut next: impl FnMut() -> Option<T>) -> Option<T> {
        let Some(mut latest) = next() else {
            self.service_pending();
            return None;
        };
        // A free-threaded pool may refill as older frames are released.
        // Drain to empty, including arrivals during validation. Never use
        // a partially drained frame when the original budget runs out.
        loop {
            self.service_pending();
            if Instant::now() >= self.deadline {
                return None;
            }
            let Some(newer) = next() else {
                return (Instant::now() < self.deadline).then_some(latest);
            };
            latest = newer;
        }
    }

    fn map_staging(
        &mut self,
        mut map: impl FnMut(u32) -> windows::core::Result<()>,
        flush: impl FnOnce(),
        completion: Option<&Completion>,
    ) -> Result<Duration, WgcCaptureError> {
        use windows::Win32::Graphics::Direct3D11::D3D11_MAP_FLAG_DO_NOT_WAIT;
        use windows::Win32::Graphics::Dxgi::DXGI_ERROR_WAS_STILL_DRAWING;

        let failed = |error| capture_error("map WGC staging texture", error);
        if self.service.is_none() {
            // One-shot captures have no control inbox.
            return map(0).map(|()| Duration::ZERO).map_err(failed);
        }
        let mut flush = Some(flush);
        let armed = std::cell::Cell::new(false);
        let mut event_wait = Duration::ZERO;
        self.poll(
            || match map(D3D11_MAP_FLAG_DO_NOT_WAIT.0 as u32) {
                Err(error) if error.code() == DXGI_ERROR_WAS_STILL_DRAWING => {
                    // Submit the existing copy once. No texture is mapped while
                    // the owner services control work, and no second copy is issued.
                    if let Some(submit) = flush.take() {
                        if completion.is_some_and(Completion::submit) {
                            armed.set(true);
                        } else {
                            submit();
                        }
                    }
                    None
                }
                outcome => Some(outcome),
            },
            |delay| {
                if armed.get() {
                    let started = Instant::now();
                    if completion.is_some_and(|signal| signal.wait(delay)) {
                        event_wait += started.elapsed();
                        return;
                    }
                    armed.set(false);
                }
                std::thread::sleep(delay);
            },
        )
        .ok_or_else(|| invalid_target("WGC staging readback exceeded its frame deadline"))?
        .map_err(failed)?;
        Ok(event_wait)
    }
}

/// A delayed thread-pool callback can lag behind the actual GPU surface.
/// Probe through the first 108 ms, then only once per four idle control ticks.
/// A notification still wakes the owner immediately at every stage.
#[derive(Default)]
struct ArrivalBackoff {
    timeouts: u8,
}
impl ArrivalBackoff {
    fn interval(&self) -> Duration {
        match self.timeouts {
            0 => Duration::from_millis(4),
            1 => Duration::from_millis(8),
            2..=7 => Duration::from_millis(16),
            _ => IDLE_CONTROL_INTERVAL,
        }
    }

    fn on_timeout(&mut self) -> bool {
        self.timeouts += 1;
        if self.timeouts == 12 {
            self.timeouts = 8;
            return true;
        }
        self.timeouts <= 8
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Wake {
    Initial,
    Notified(Option<i64>),
    Probe,
    Control,
}

/// A notification is a hint, never a frame or a new timestamp. Keep all
/// geometry, readback and target checks on the capture owner.
fn await_arrival<T>(
    arrivals: &Receiver<Option<i64>>,
    timeout: Duration,
    mut service: impl FnMut(Wake) -> Option<T>,
    mut yield_requested: impl FnMut() -> bool,
) -> Result<Option<T>, WgcCaptureError> {
    let started = Instant::now();
    let mut wake = Wake::Initial;
    let mut backoff = ArrivalBackoff::default();
    loop {
        if yield_requested() {
            return Ok(None);
        }
        if let Some(frame) = service(wake) {
            return Ok(Some(frame));
        }
        let remaining = timeout.saturating_sub(started.elapsed());
        if remaining.is_zero() {
            return Err(frame_timeout(timeout));
        }
        wake = match arrivals.recv_timeout(remaining.min(backoff.interval())) {
            Ok(qpc) => Wake::Notified(qpc),
            Err(RecvTimeoutError::Timeout) if backoff.on_timeout() => Wake::Probe,
            Err(RecvTimeoutError::Timeout) => Wake::Control,
            Err(RecvTimeoutError::Disconnected) => {
                return Err(invalid_target("WGC frame arrival subscription closed"));
            }
        };
    }
}

mod snapshot_device;
pub use snapshot_device::SnapshotDevice;

struct WgcSubscription {
    closed: bool,
    pool: Direct3D11CaptureFramePool,
    signal: SyncSender<Option<i64>>,
    arrivals: Receiver<Option<i64>>,
    latest_callback: Arc<AtomicI64>,
    arrival_token: EventRegistrationToken,
    session: GraphicsCaptureSession,
}

impl WgcSubscription {
    fn start(
        item: &GraphicsCaptureItem,
        direct3d_device: &IDirect3DDevice,
        pool_size: SizeInt32,
    ) -> Result<Self, WgcCaptureError> {
        let pool = Direct3D11CaptureFramePool::CreateFreeThreaded(
            direct3d_device,
            PIXEL_FORMAT,
            FRAME_POOL_SIZE,
            pool_size,
        )
        .map_err(|error| capture_error("create free-threaded WGC frame pool", error))?;
        let session = pool
            .CreateCaptureSession(item)
            .map_err(|error| capture_error("create WGC capture session", error))?;
        let _ = session.SetIsBorderRequired(false);
        let _ = session.SetIsCursorCaptureEnabled(false);
        // Register before StartCapture, including for one-shot captures. The
        // callback owns no pool, device or frame and cannot stall the producer.
        let (signal, arrivals) = sync_channel(1);
        let latest_callback = Arc::new(AtomicI64::new(0));
        let callback_clock = Arc::clone(&latest_callback);
        let callback_signal = signal.clone();
        let handler =
            TypedEventHandler::<Direct3D11CaptureFramePool, IInspectable>::new(move |_, _| {
                let qpc = performance_counter_time_100ns();
                if let Some(now) = qpc {
                    callback_clock.fetch_max(now, Ordering::Relaxed);
                }
                let _ = callback_signal.try_send(qpc);
                Ok(())
            });
        let arrival_token = pool
            .FrameArrived(&handler)
            .map_err(|error| capture_error("subscribe to WGC frame arrivals", error))?;
        if let Err(error) = session.StartCapture() {
            let _ = pool.RemoveFrameArrived(arrival_token);
            let _ = session.Close();
            let _ = pool.Close();
            return Err(capture_error("start WGC capture session", error));
        }
        Ok(Self {
            pool,
            signal,
            arrivals,
            latest_callback,
            arrival_token,
            session,
            closed: false,
        })
    }
}

/// One long-lived exact-window WGC session.
///
/// The object is constructed, consumed, and dropped on one blocking worker
/// thread. Reusing its D3D11 device and frame pool avoids the per-frame setup
/// paid by the upstream one-shot screenshot API.
pub struct PersistentWgcCapture {
    process_id: u32,
    window_handle: u64,
    hwnd: HWND,
    d3d_device: ID3D11Device,
    d3d_context: ID3D11DeviceContext,
    direct3d_device: IDirect3DDevice,
    item: GraphicsCaptureItem,
    subscription: WgcSubscription,
    pool_size: SizeInt32,
    staging: Option<(ID3D11Texture2D, u32, u32)>,
    shared_slots: SharedSlots,
    completion: Option<Completion>,
    software_renderer: bool,
    _timer_guard: HighResolutionTimerGuard,
}

impl PersistentWgcCapture {
    pub fn new(process_id: u32, window_handle: u64) -> Result<Self, WgcCaptureError> {
        let mut capture = Self::from_device(process_id, window_handle, None)?;
        if !capture.software_renderer {
            capture.completion = Completion::new(&capture.d3d_context);
        }
        Ok(capture)
    }

    fn from_device(
        process_id: u32,
        window_handle: u64,
        reusable: Option<(ID3D11Device, bool)>,
    ) -> Result<Self, WgcCaptureError> {
        crate::capture_identity::validate_exact_window_owner(process_id, window_handle)
            .map_err(|error| capture_error("validate exact window owner", error))?;
        let raw_handle = usize::try_from(window_handle)
            .map_err(|error| capture_error("convert exact window handle", error))?;
        let hwnd = HWND(raw_handle as *mut _);
        if unsafe { IsIconic(hwnd) }.as_bool() {
            return Err(invalid_target(
                "WGC cannot capture a minimized window; restore the exact target first",
            ));
        }

        let ((d3d_device, d3d_context), software_renderer) = match reusable {
            Some((device, software)) => {
                // SAFETY: this call owns the device until the subscription closes.
                let context = unsafe { device.GetImmediateContext() }
                    .map_err(|error| capture_error("get D3D11 snapshot context", error))?;
                ((device, context), software)
            }
            None => Self::create_device()?,
        };
        let dxgi_device: IDXGIDevice = d3d_device
            .cast()
            .map_err(|error| capture_error("cast D3D11 device to DXGI", error))?;
        let inspectable = unsafe { CreateDirect3D11DeviceFromDXGIDevice(&dxgi_device) }
            .map_err(|error| capture_error("wrap DXGI device for WinRT", error))?;
        let direct3d_device: IDirect3DDevice = inspectable
            .cast()
            .map_err(|error| capture_error("cast WinRT D3D11 device", error))?;
        let interop_factory: IGraphicsCaptureItemInterop =
            windows::core::factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()
                .map_err(|error| capture_error("get WGC item factory", error))?;
        let item: GraphicsCaptureItem = unsafe { interop_factory.CreateForWindow(hwnd) }
            .map_err(|error| capture_error("create WGC item for exact HWND", error))?;
        let pool_size = item
            .Size()
            .map_err(|_| geometry_error(WgcGeometryError::FrameMetadataUnavailable))?;
        Self::validate_size(pool_size)?;
        let subscription = WgcSubscription::start(&item, &direct3d_device, pool_size)?;
        let timer_guard = HighResolutionTimerGuard::acquire();

        Ok(Self {
            process_id,
            window_handle,
            hwnd,
            d3d_device,
            d3d_context,
            direct3d_device,
            item,
            subscription,
            pool_size,
            staging: None,
            shared_slots: SharedSlots::default(),
            completion: None,
            software_renderer,
            _timer_guard: timer_guard,
        })
    }

    fn create_device() -> Result<((ID3D11Device, ID3D11DeviceContext), bool), WgcCaptureError> {
        create_d3d11_device_with_fallback(|driver_type| {
            let mut d3d_device = None;
            let mut d3d_context = None;
            unsafe {
                D3D11CreateDevice(
                    None,
                    driver_type,
                    windows::Win32::Foundation::HMODULE(std::ptr::null_mut()),
                    D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                    Some(&[D3D_FEATURE_LEVEL_11_0]),
                    D3D11_SDK_VERSION,
                    Some(&mut d3d_device),
                    None,
                    Some(&mut d3d_context),
                )
            }
            .map_err(|error| capture_error("create D3D11 device", error))?;
            let d3d_device =
                d3d_device.ok_or_else(|| invalid_target("D3D11 returned no device"))?;
            let d3d_context =
                d3d_context.ok_or_else(|| invalid_target("D3D11 returned no device context"))?;
            Ok::<_, WgcCaptureError>((d3d_device, d3d_context))
        })
        .map_err(|(hardware_error, warp_error)| {
            capture_error(
                "create D3D11 device (hardware and WARP fallback failed)",
                format!("hardware: {hardware_error}; warp: {warp_error}"),
            )
        })
    }

    /// Returns `true` when WGC fell back to the D3D11 WARP software renderer
    /// because a hardware GPU adapter was unavailable.
    pub const fn is_software_renderer(&self) -> bool {
        self.software_renderer
    }

    /// Return a non-blocking wake handle that interrupts `await_arrival`
    /// immediately (for example, when a demand refresh is requested).
    pub fn wake_sender(&self) -> SyncSender<Option<i64>> {
        self.subscription.signal.clone()
    }

    /// Ask the compositor for a new first delivery after a silent interval.
    /// An outstanding request can rotate the subscription once. Keep the same
    /// exact item, device and staging texture. No previous pixels are republished.
    pub fn refresh_subscription(&mut self) -> Result<(), WgcCaptureError> {
        self.validate_owner()?;
        if unsafe { IsIconic(self.hwnd) }.as_bool() {
            return Err(invalid_target("cannot refresh a minimized WGC window"));
        }
        let size = self
            .item
            .Size()
            .map_err(|_| geometry_error(WgcGeometryError::FrameMetadataUnavailable))?;
        Self::validate_size(size)?;
        if size != self.pool_size {
            return Err(geometry_error(WgcGeometryError::FrameSizeChanged));
        }
        let fresh = WgcSubscription::start(&self.item, &self.direct3d_device, size)?;
        self.validate_owner()?;
        self.subscription = fresh;
        Ok(())
    }

    /// Compatibility API returning only pixels and dimensions.
    pub fn next_frame(
        &mut self,
        timeout: Duration,
    ) -> Result<(Vec<u8>, u32, u32), WgcCaptureError> {
        self.next_measured_frame(timeout)
            .map(|frame| (frame.bgra, frame.width, frame.height))
    }

    /// Capture one frame with source-wait, readback, and optional compositor timing.
    pub fn next_measured_frame(
        &mut self,
        timeout: Duration,
    ) -> Result<PersistentWgcFrame, WgcCaptureError> {
        self.next_measured_frame_with_service(timeout, None)
    }

    /// Run owner-local control work between pending frame or GPU polls.
    /// The callback receives the absolute frame deadline. It must bound its
    /// waits by that deadline and must not re-enter this session.
    pub fn next_measured_frame_with_service(
        &mut self,
        timeout: Duration,
        service: Option<&mut dyn FnMut(Instant)>,
    ) -> Result<PersistentWgcFrame, WgcCaptureError> {
        self.next_measured_frame_until(timeout, service, || false)?
            .ok_or_else(|| invalid_target("WGC capture interrupted"))
    }

    /// A control request yields the owner without tearing down the WGC
    /// session. A timeout or a failed native proof is still a capture error.
    pub fn next_shared_frame_until(
        &mut self,
        timeout: Duration,
        service: &mut dyn FnMut(Instant),
        yield_requested: impl Fn() -> bool,
    ) -> Result<Option<SharedWgcFrame>, WgcCaptureError> {
        self.next_measured_frame_until(timeout, Some(service), yield_requested)
    }

    fn next_measured_frame_until<Buffer: ReadbackBuffer>(
        &mut self,
        timeout: Duration,
        service: Option<&mut dyn FnMut(Instant)>,
        yield_requested: impl Fn() -> bool,
    ) -> Result<Option<PersistentWgcFrame<Buffer>>, WgcCaptureError> {
        self.validate_owner()?;
        if unsafe { IsIconic(self.hwnd) }.as_bool() {
            return Err(invalid_target(
                "WGC target became minimized; restore the exact target first",
            ));
        }
        let item_size_before = self.resize_pool_if_needed()?;
        let mut wait = FrameWait {
            deadline: Instant::now() + timeout,
            service,
        };
        let source_wait_started = Instant::now();
        let mut pool_stats = FramePoolStats::default();
        let mut delivery = dcc_cua_showcase::NativeFrameDelivery {
            wait_start_100ns: performance_counter_time_100ns(),
            ..Default::default()
        };
        let Some(frame) = await_arrival(
            &self.subscription.arrivals,
            timeout,
            |wake| {
                if wake == Wake::Control {
                    wait.service_pending();
                    return None;
                }
                if wake == Wake::Probe {
                    pool_stats.timeout_probes = pool_stats.timeout_probes.saturating_add(1);
                }
                let wake_time = performance_counter_time_100ns();
                let latest = wait.latest_frame(|| {
                    let frame = self.subscription.pool.TryGetNextFrame().ok()?;
                    delivery.dequeue_100ns = performance_counter_time_100ns();
                    pool_stats.dequeued = pool_stats.dequeued.saturating_add(1);
                    Some(frame)
                });
                if latest.is_some() {
                    delivery.owner_wake_100ns = wake_time;
                    delivery.notification_100ns = match wake {
                        Wake::Notified(qpc) => qpc,
                        _ => None,
                    };
                    let last = self.subscription.latest_callback.load(Ordering::Relaxed);
                    delivery.latest_callback_100ns = (last > 0).then_some(last);
                    delivery.drain_end_100ns = performance_counter_time_100ns();
                    pool_stats.recovered_on_timeout = wake == Wake::Probe;
                    pool_stats.delivery = Some(delivery);
                } else if matches!(wake, Wake::Notified(_)) {
                    delivery.empty_notifications = delivery.empty_notifications.saturating_add(1);
                }
                latest
            },
            yield_requested,
        )?
        else {
            return Ok(None);
        };
        let mut frame = self.read_frame(
            frame,
            source_wait_started.elapsed(),
            item_size_before,
            &mut wait,
        )?;
        frame.measurement.pool_stats = pool_stats;
        self.validate_owner()?;
        // Even a nonblocking Map can return late. Check after Unmap and
        // owner validation so a late success never escapes as a live frame.
        if wait.service.is_some() && Instant::now() >= wait.deadline {
            return Err(invalid_target("WGC readback exceeded its frame deadline"));
        }
        Ok(Some(frame))
    }

    fn validate_owner(&self) -> Result<(), WgcCaptureError> {
        crate::capture_identity::validate_exact_window_owner(self.process_id, self.window_handle)
            .map_err(|error| capture_error("validate exact window owner", error))
    }

    fn validate_size(size: SizeInt32) -> Result<(), WgcCaptureError> {
        actual_size(size).map(|_| ())
    }

    fn resize_pool_if_needed(&mut self) -> Result<[u32; 2], WgcCaptureError> {
        let size = self
            .item
            .Size()
            .map_err(|_| geometry_error(WgcGeometryError::FrameMetadataUnavailable))?;
        Self::validate_size(size)?;
        if size != self.pool_size {
            self.subscription
                .pool
                .Recreate(&self.direct3d_device, PIXEL_FORMAT, FRAME_POOL_SIZE, size)
                .map_err(|_| geometry_error(WgcGeometryError::FrameMetadataUnavailable))?;
            self.pool_size = size;
            self.staging = None;
            self.shared_slots = SharedSlots::default();
        }
        actual_size(size)
    }

    fn read_frame<Buffer: ReadbackBuffer>(
        &mut self,
        frame: Direct3D11CaptureFrame,
        source_wait: Duration,
        item_size_before: [u32; 2],
        wait: &mut FrameWait<'_>,
    ) -> Result<PersistentWgcFrame<Buffer>, WgcCaptureError> {
        let readback_started = Instant::now();
        let compositor_system_relative_time_100ns = frame
            .SystemRelativeTime()
            .ok()
            .map(|timestamp| timestamp.Duration)
            .filter(|timestamp| *timestamp >= 0);
        let content_size = frame
            .ContentSize()
            .map_err(|_| geometry_error(WgcGeometryError::FrameMetadataUnavailable))?;
        Self::validate_size(content_size)?;
        let surface = frame
            .Surface()
            .map_err(|error| capture_error("read WGC frame surface", error))?;
        let access: IDirect3DDxgiInterfaceAccess = surface
            .cast()
            .map_err(|error| capture_error("cast WGC surface to DXGI access", error))?;
        let texture: ID3D11Texture2D = unsafe { access.GetInterface() }
            .map_err(|error| capture_error("read WGC D3D11 texture", error))?;
        let mut desc = D3D11_TEXTURE2D_DESC::default();
        unsafe { texture.GetDesc(&mut desc) };
        let width = u32::try_from(content_size.Width)
            .map_err(|error| capture_error("convert WGC width", error))?;
        let height = u32::try_from(content_size.Height)
            .map_err(|error| capture_error("convert WGC height", error))?;
        if width != desc.Width
            || height != desc.Height
            || [width, height] != item_size_before
            || [width, height] != actual_size(self.pool_size)?
        {
            return Err(geometry_error(WgcGeometryError::FrameSizeChanged));
        }
        let width = width as usize;
        let height = height as usize;
        // validate_size(content_size) already bounded the full pixel count.
        let row_bytes = width
            .checked_mul(4)
            .ok_or_else(|| geometry_error(WgcGeometryError::RawShapeMismatch))?;
        let recreate_staging =
            self.staging
                .as_ref()
                .is_none_or(|(_, current_width, current_height)| {
                    *current_width != desc.Width || *current_height != desc.Height
                });
        if recreate_staging {
            desc.Usage = D3D11_USAGE_STAGING;
            desc.BindFlags = 0;
            desc.CPUAccessFlags = D3D11_CPU_ACCESS_READ.0 as u32;
            desc.MiscFlags = 0;
            let mut staging = None;
            unsafe {
                self.d3d_device
                    .CreateTexture2D(&desc, None, Some(&mut staging))
            }
            .map_err(|error| capture_error("create reusable WGC staging texture", error))?;
            let staging =
                staging.ok_or_else(|| invalid_target("D3D11 returned no staging texture"))?;
            self.staging = Some((staging, desc.Width, desc.Height));
        }
        let staging = &self
            .staging
            .as_ref()
            .expect("staging texture is initialized")
            .0;
        let gpu_copy_map_started = Instant::now();
        unsafe { self.d3d_context.CopyResource(staging, &texture) };
        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        let gpu_event_wait = wait.map_staging(
            |flags| unsafe {
                self.d3d_context
                    .Map(staging, 0, D3D11_MAP_READ, flags, Some(&mut mapped))
            },
            || unsafe { self.d3d_context.Flush() },
            self.completion.as_ref(),
        )?;
        // Map succeeded. The GPU copy is complete, so the independent
        // staging texture is the only resource needed for the CPU copy.
        drop((texture, access, surface, frame));
        let gpu_copy_map = gpu_copy_map_started.elapsed();
        let cpu_copy_started = Instant::now();
        // SAFETY: the validated texture is mapped for CPU read until Unmap.
        // No native pointer escapes this synchronous copy, even on error.
        let bgra = unsafe { MappedBgra::new(&mapped, row_bytes, height) }
            .map(|rows| Buffer::copy_rows(&rows, &mut self.shared_slots));
        unsafe { self.d3d_context.Unmap(staging, 0) };
        let bgra = bgra?;
        let cpu_copy = cpu_copy_started.elapsed();
        let item_size_after = actual_size(
            self.item
                .Size()
                .map_err(|_| geometry_error(WgcGeometryError::FrameMetadataUnavailable))?,
        )?;
        let geometry = WgcFrameGeometry {
            item_size_before,
            item_size_after,
            pool_size: actual_size(self.pool_size)?,
            content_size: [width as u32, height as u32],
            texture_size: [desc.Width, desc.Height],
            row_pitch_bytes: mapped.RowPitch,
        };
        validate_wgc_frame_geometry(geometry, bgra.as_ref().len()).map_err(geometry_error)?;
        let readback_total = readback_started.elapsed();
        Ok(PersistentWgcFrame {
            bgra,
            width: width as u32,
            height: height as u32,
            geometry,
            measurement: WgcFrameMeasurement {
                gpu_event_wait,
                ..WgcFrameMeasurement::new(
                    source_wait,
                    readback_total,
                    gpu_copy_map,
                    cpu_copy,
                    compositor_system_relative_time_100ns,
                )
            },
        })
    }
}

impl WgcSubscription {
    fn close(&mut self) -> bool {
        if self.closed {
            return false;
        }
        self.closed = true;
        let removed = self.pool.RemoveFrameArrived(self.arrival_token);
        let ended = self.session.Close();
        let released = self.pool.Close();
        removed.is_ok() && ended.is_ok() && released.is_ok()
    }
}

impl Drop for WgcSubscription {
    fn drop(&mut self) {
        self.close();
    }
}

#[cfg(test)]
mod tests;
