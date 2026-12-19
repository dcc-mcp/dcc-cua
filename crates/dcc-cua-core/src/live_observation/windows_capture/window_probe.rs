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

    fn spawn(mut query: impl FnMut() -> Evidence + Send + 'static) -> Option<Self> {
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
    fn read_until(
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn failed_desktop_probe_drains_the_same_reply() {
        let mut generation = 0;
        let mut probe = WindowProbe::spawn(move || {
            generation += 1;
            let mut proof = super::super::tests::evidence();
            proof.instance.process_creation_time_100ns = generation;
            Ok(proof)
        })
        .unwrap();
        let rejected = probe.read(|| {
            Err(ComputerUseError::new(
                ComputerUseErrorCode::InteractiveDesktopUnavailable,
                "desktop changed",
            ))
        });
        assert_eq!(
            rejected.unwrap_err().code,
            ComputerUseErrorCode::InteractiveDesktopUnavailable
        );
        for generation in 2..=5 {
            assert_eq!(
                probe
                    .read(|| Ok(()))
                    .unwrap()
                    .instance
                    .process_creation_time_100ns,
                generation
            );
        }
    }

    #[test]
    fn expired_native_query_cannot_authorize_another_frame() {
        let mut probe = WindowProbe::spawn(|| Ok(super::super::tests::evidence())).unwrap();
        let error = probe.read_until(|| Ok(()), Instant::now()).unwrap_err();
        assert_eq!(error.code, ComputerUseErrorCode::CaptureFailed);
        assert!(probe.stopped());
        assert!(
            probe
                .read(|| panic!("a retired probe cannot start another check"))
                .is_err()
        );
    }

    #[test]
    fn stalled_native_query_releases_the_owner_without_waiting_for_a_late_result() {
        let (release, pending) = mpsc::channel();
        let mut probe = WindowProbe::spawn(move || {
            let _ = pending.recv_timeout(Duration::from_secs(2));
            Ok(super::super::tests::evidence())
        })
        .unwrap();
        let result = probe.read_until(|| Ok(()), Instant::now() + Duration::from_millis(10));
        let _ = release.send(());
        assert_eq!(
            result.unwrap_err().code,
            ComputerUseErrorCode::CaptureFailed
        );
        assert!(probe.stopped());
    }

    #[test]
    fn failed_native_query_never_reuses_previous_success() {
        let mut first = true;
        let mut probe = WindowProbe::spawn(move || {
            if std::mem::take(&mut first) {
                Ok(super::super::tests::evidence())
            } else {
                Err(ComputerUseError::new(
                    ComputerUseErrorCode::InvalidTarget,
                    "reused HWND",
                ))
            }
        })
        .unwrap();
        assert!(probe.read(|| Ok(())).is_ok());
        assert_eq!(
            probe.read(|| Ok(())).unwrap_err().code,
            ComputerUseErrorCode::InvalidTarget
        );
    }
}
