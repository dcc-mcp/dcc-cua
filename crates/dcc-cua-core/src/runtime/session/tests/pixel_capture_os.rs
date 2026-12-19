// Native acquisition is the sole source of replacement evidence in this model.
use rstest::rstest;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExactWindowCaptureRoute {
    Wgc,
    VerifiedVisible,
}
pub type ExactWindowCaptureIdentityError = String;
// These fixtures exercise WGC and verified desktop fallback on an HWND whose
// client does not implement PrintWindow content rendering.
pub fn capture_print_window(pid: u32, hwnd: u64) -> Result<PrintWindowCapture, String> {
    assert_eq!((pid, hwnd), (42, 77));
    Err("fixture window has no PrintWindow content".into())
}
impl std::fmt::Display for VisibleWindowCaptureError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.message)
    }
}
pub fn exact_window_pixel_evidence(
    pid: u32,
    hwnd: u64,
) -> Result<ExactWindowPixelEvidence, VisibleWindowCaptureError> {
    assert_eq!((pid, hwnd), (42, 77));
    OS.with_borrow_mut(|os| {
        os.trace.push("native evidence");
        let evidence = os
            .evidence
            .pop_front()
            .expect("independently acquired evidence");
        LAST_NATIVE_EVIDENCE.set(Some(evidence));
        Ok(evidence)
    })
}
pub fn exact_window_native_state(pid: u32, hwnd: u64) -> Result<ExactWindowNativeState, String> {
    assert_eq!((pid, hwnd), (42, 77));
    OS.with_borrow_mut(|os| os.trace.push("final native metadata"));
    Ok(FINAL_NATIVE_OVERRIDE.take().unwrap_or_else(|| {
        native_state(
            LAST_NATIVE_EVIDENCE.with_borrow(|value| value.expect("metadata follows native proof")),
        )
    }))
}
pub fn exact_window_capture_route(pid: u32, hwnd: u64) -> Result<ExactWindowCaptureRoute, String> {
    assert_eq!((pid, hwnd), (42, 77));
    Ok(OS.with_borrow(|os| {
        if matches!(os.backend, Backend::Visible | Backend::Overlay | Backend::OverlayChanged | Backend::OverlayUnavailable) {
            ExactWindowCaptureRoute::VerifiedVisible
        } else {
            ExactWindowCaptureRoute::Wgc
        }
    }))
}
pub struct WgcOverlayMask;
impl WgcOverlayMask {
    pub fn sample(before: &ExactWindowPixelEvidence) -> Option<Self> {
        OS.with_borrow(|os| {
            matches!(os.backend, Backend::Overlay | Backend::OverlayChanged | Backend::OverlayUnavailable)
                .then(|| {
                    assert_eq!((before.process_id, before.window_handle), (42, 77));
                    Self
                })
        })
    }
    pub fn finish(
        self,
        after: &ExactWindowPixelEvidence,
        source: [i32; 4],
        pixels: &mut [u8],
    ) -> Result<Vec<[i32; 4]>, &'static str> {
        assert_eq!((after.process_id, after.window_handle), (42, 77));
        assert_eq!(source, after.visible_bounds);
        assert_eq!(pixels.len(), 800 * 600 * 4);
        OS.with_borrow_mut(|os| {
            assert!(os.trace.contains(&"WGC pixels"));
            os.trace.push("verify overlay");
            if os.backend == Backend::OverlayChanged {
                return Err("overlay changed");
            }
            Ok(vec![[12, 20, 1, 1]])
        })
    }
}
pub struct VisibleWindowCapture {
    pub bgra: Vec<u8>,
    pub width: u32,
    pub height: u32,
    pub bounds: [i32; 4],
    pub redacted_regions: Vec<[i32; 4]>,
}
pub struct RelatedPopupSnapshotRegion {
    pub union_bounds: [i32; 4],
    pub related_popups: Vec<()>,
}
pub fn enumerate_related_popups(
    _pid: u32,
    _hwnd: u64,
) -> Result<RelatedPopupSnapshotRegion, VisibleWindowCaptureError> {
    Ok(RelatedPopupSnapshotRegion {
        union_bounds: [0, 0, 800, 600],
        related_popups: Vec::new(),
    })
}
pub fn capture_visible_window_with_related_popups(
    pid: u32,
    hwnd: u64,
) -> Result<(VisibleWindowCapture, RelatedPopupSnapshotRegion), VisibleWindowCaptureError> {
    let capture = capture_redacted_visible_window(pid, hwnd)?;
    let region = RelatedPopupSnapshotRegion {
        union_bounds: capture.bounds,
        related_popups: Vec::new(),
    };
    Ok((capture, region))
}
pub fn capture_visible_window(
    pid: u32,
    hwnd: u64,
) -> Result<VisibleWindowCapture, VisibleWindowCaptureError> {
    OS.with_borrow_mut(|os| os.trace.push("strict visible"));
    capture_redacted_visible_window(pid, hwnd)
}
pub fn capture_redacted_visible_window(
    pid: u32,
    hwnd: u64,
) -> Result<VisibleWindowCapture, VisibleWindowCaptureError> {
    assert_eq!((pid, hwnd), (42, 77));
    OS.with_borrow_mut(|os| os.trace.push("visible pixels"));
    Ok(VisibleWindowCapture {
        bgra: vec![255; 800 * 600 * 4],
        width: 800,
        height: 600,
        bounds: [0, 0, 800, 600],
        redacted_regions: LAST_NATIVE_EVIDENCE.with_borrow(|sample| {
            sample
                .and_then(|e| e.visibility_failure)
                .filter(|e| e.reason == VisibleWindowCaptureReason::RootOverlap)
                .and_then(|e| e.blocker_bounds)
                .into_iter()
                .collect()
        }),
    })
}
#[derive(Default, Clone)]
pub struct SnapshotDevice;
impl SnapshotDevice {
    pub fn capture(&self, pid: u32, hwnd: u64, timeout: Duration) -> Result<PersistentWgcFrame, WgcCaptureError> {
        PersistentWgcCapture::new(pid, hwnd)?.next_measured_frame(timeout)
    }
}
pub struct PersistentWgcCapture;
pub struct WgcCaptureError(Option<WgcGeometryError>);
impl WgcCaptureError {
    pub fn geometry_failure(&self) -> Option<WgcGeometryError> {
        self.0
    }
}
impl std::fmt::Display for WgcCaptureError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("modeled WGC refusal")
    }
}
impl std::fmt::Display for WgcGeometryError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "{self:?}")
    }
}
pub struct PersistentWgcFrame {
    pub bgra: Vec<u8>,
    pub width: u32,
    pub height: u32,
    pub geometry: WgcFrameGeometry,
}
impl PersistentWgcCapture {
    pub fn new(pid: u32, hwnd: u64) -> Result<Self, WgcCaptureError> {
        assert_eq!((pid, hwnd), (42, 77));
        match OS.with_borrow(|os| os.backend) {
            Backend::WgcFailure | Backend::OverlayUnavailable => Err(WgcCaptureError(None)),
            Backend::ContentThenVisible
                if OS.with_borrow(|os| os.trace.contains(&"WGC pixels")) =>
            {
                Err(WgcCaptureError(None))
            }
            Backend::VisibleThenContent
                if OS.with_borrow(|os| !os.trace.contains(&"visible pixels")) =>
            {
                Err(WgcCaptureError(None))
            }
            Backend::WgcGeometryFailure => Err(WgcCaptureError(Some(
                WgcGeometryError::FrameMetadataUnavailable,
            ))),
            _ => Ok(Self),
        }
    }
    pub fn next_measured_frame(
        &mut self,
        _: Duration,
    ) -> Result<PersistentWgcFrame, WgcCaptureError> {
        OS.with_borrow_mut(|os| os.trace.push("WGC pixels"));
        let backend = OS.with_borrow(|os| os.backend);
        if backend == Backend::WgcReadbackGeometryFailure {
            return Err(WgcCaptureError(Some(WgcGeometryError::FrameSizeChanged)));
        }
        let size = if backend == Backend::WgcDwm {
            [780, 590]
        } else {
            [800, 600]
        };
        let mut geometry = WgcFrameGeometry {
            item_size_before: size,
            item_size_after: size,
            pool_size: size,
            content_size: size,
            texture_size: size,
            row_pitch_bytes: size[0] * 4,
        };
        if backend == Backend::WgcActualShapeDrift {
            geometry.item_size_after[0] += 1;
        }
        Ok(PersistentWgcFrame {
            bgra: vec![255; size[0] as usize * size[1] as usize * 4],
            width: size[0],
            height: size[1],
            geometry,
        })
    }
}
