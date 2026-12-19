//! One dedicated native metadata reader per live WGC stream. No pixel,
//! input, capture preparation or publication authority crosses this channel.
use super::*;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, SyncSender};

type Evidence = ComputerUseResult<ExactWindowPixelEvidence>;

pub(super) struct WindowProbe {
    request: Option<SyncSender<()>>,
    response: Receiver<Evidence>,
}

impl WindowProbe {
    pub(super) fn for_target(target: WindowsLiveTarget) -> Option<Self> {
        Self::spawn(move || target.evidence(true))
    }

    pub(super) fn spawn(mut query: impl FnMut() -> Evidence + Send + 'static) -> Option<Self> {
        let (request, pending) = mpsc::sync_channel(1);
        let (finished, response) = mpsc::sync_channel(1);
        std::thread::Builder::new()
            .name("dcc-cua-window-probe".into())
            .spawn(move || {
                dcc_cua_platform_windows::with_capture_priority(|| {
                    while pending.recv().is_ok() {
                        if finished.send(query()).is_err() {
                            break;
                        }
                    }
                });
            })
            .ok()?;
        Some(Self {
            request: Some(request),
            response,
        })
    }

    pub(super) fn stopped(&self) -> bool {
        self.request.is_none()
    }

    pub(super) fn read(&mut self, desktop: impl FnOnce() -> ComputerUseResult<()>) -> Evidence {
        self.read_until(desktop, Instant::now() + NATIVE_PUBLICATION_TIMEOUT)
    }

    // The deadline includes the owner's desktop check. Consume exactly one
    // matching reply, even when that check fails. A timed-out worker loses
    // its channel permanently so a late reply cannot validate a later frame.
    pub(super) fn read_until(
        &mut self,
        desktop: impl FnOnce() -> ComputerUseResult<()>,
        deadline: Instant,
    ) -> Evidence {
        let failed = |reason| ComputerUseError::new(ComputerUseErrorCode::CaptureFailed, reason);
        let Some(request) = self.request.take() else {
            return Err(failed("native window validation worker stopped"));
        };
        request
            .try_send(())
            .map_err(|_| failed("native window validation worker unavailable"))?;
        let ready = desktop();
        let state = self
            .response
            .recv_timeout(deadline.saturating_duration_since(Instant::now()));
        let state = match state {
            Ok(state) if Instant::now() < deadline => state,
            Err(RecvTimeoutError::Disconnected) => {
                return Err(failed("native window validation worker stopped"));
            }
            _ => return Err(failed("native window validation deadline elapsed")),
        };
        self.request = Some(request);
        ready?;
        state
    }
}

