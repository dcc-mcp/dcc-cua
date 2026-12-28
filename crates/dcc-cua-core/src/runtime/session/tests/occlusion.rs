use std::cell::RefCell;
use std::rc::Rc;

use dcc_cua_platform_windows::{
    ExactWindowPixelEvidence, ExactWindowPixelInstanceEvidence, VisibleWindowCaptureDiagnostic,
    VisibleWindowCaptureReason,
};
use rstest::rstest;
use serde_json::json;

use super::super::attach_window_occlusion_with;
use crate::{ComputerUseError, ComputerUseErrorCode};

fn sample_evidence(
    unobscured: bool,
    visibility_failure: Option<VisibleWindowCaptureDiagnostic>,
) -> ExactWindowPixelEvidence {
    ExactWindowPixelEvidence {
        process_id: 4242,
        window_handle: 0x1001,
        bounds: [0, 0, 800, 600],
        visible_bounds: [0, 0, 800, 600],
        dpi: 96,
        visible: true,
        minimized: false,
        unobscured,
        visibility_failure,
        instance: ExactWindowPixelInstanceEvidence {
            process_creation_time_100ns: 123_456,
            window_thread_id: 77,
            window_class_hash: 88,
            owner_window_handle: 0,
        },
    }
}

struct RecordingGuard(Rc<RefCell<Vec<&'static str>>>);

impl Drop for RecordingGuard {
    fn drop(&mut self) {
        self.0.borrow_mut().push("drop_exclusion");
    }
}

#[rstest]
fn attach_window_occlusion_holds_execution_fence_exclusion_across_probe() {
    let trace = Rc::new(RefCell::new(Vec::new()));
    let mut result = json!({});
    let fence = ();

    attach_window_occlusion_with(
        &mut result,
        Some(&fence),
        |()| {
            trace.borrow_mut().push("begin_exclusion");
            Ok(RecordingGuard(Rc::clone(&trace)))
        },
        || {
            trace.borrow_mut().push("read_evidence");
            Ok(sample_evidence(true, None))
        },
    )
    .expect("occlusion check succeeds once exclusion is held");

    assert_eq!(
        *trace.borrow(),
        vec!["begin_exclusion", "read_evidence", "drop_exclusion"]
    );
    assert_eq!(result["occlusion"], "clear");
    assert_eq!(result["root_overlap"], false);
}

#[rstest]
fn attach_window_occlusion_fails_closed_when_exclusion_cannot_start() {
    let trace = Rc::new(RefCell::new(Vec::new()));
    let mut result = json!({});
    let fence = ();

    let error = attach_window_occlusion_with(
        &mut result,
        Some(&fence),
        |()| {
            trace.borrow_mut().push("begin_exclusion_err");
            Err::<RecordingGuard, _>(ComputerUseError::new(
                ComputerUseErrorCode::OverlayExclusionUnavailable,
                "execution fence exclusion unavailable",
            ))
        },
        || {
            trace.borrow_mut().push("read_evidence");
            Ok(sample_evidence(true, None))
        },
    )
    .expect_err("must not inspect occlusion without excluding owned overlays");

    assert_eq!(
        error.code,
        ComputerUseErrorCode::OverlayExclusionUnavailable
    );
    assert_eq!(*trace.borrow(), vec!["begin_exclusion_err"]);
    assert!(result.get("occlusion").is_none());
    assert!(result.get("root_overlap").is_none());
}

#[rstest]
fn attach_window_occlusion_preserves_third_party_root_overlap() {
    let mut result = json!({});
    let fence = ();
    let failure = VisibleWindowCaptureDiagnostic {
        reason: VisibleWindowCaptureReason::RootOverlap,
        target_bounds: Some([0, 0, 800, 600]),
        blocker_process_id: Some(9001),
        blocker_window_handle: Some(0x2002),
        blocker_bounds: Some([100, 100, 300, 200]),
        cloaked: Some(0),
        os_error: None,
        root_bounds_failure: None,
        desktop_target_failure: None,
    };

    attach_window_occlusion_with(
        &mut result,
        Some(&fence),
        |()| Ok::<(), ComputerUseError>(()),
        || Ok(sample_evidence(false, Some(failure))),
    )
    .expect("third-party root overlap is reported, not suppressed");

    assert_eq!(result["occlusion"], "root_overlap");
    assert_eq!(result["root_overlap"], true);
    assert_eq!(result["occlusion_blocker_process_id"], 9001);
    assert_eq!(result["occlusion_blocker_window_handle"], 0x2002);
}
