use super::*;
use crate::execution_fence::{FenceFailureKind, IndicatorMotionPolicy, IndicatorMotionStatus};

impl ComputerUseSession {
    pub fn banner_status(&self) -> Value {
        let mut status = self.execution_fence.as_ref().map_or_else(
            || {
                json!({
                    "managed_by": "dcc-cua",
                    "stop_key": "Escape",
                    "interrupted": false,
                    "target_frame_visible": false,
                    "motion": IndicatorMotionStatus::platform_unavailable(IndicatorMotionPolicy::Auto),
                })
            },
            |fence| json!(fence.status()),
        );
        status["managed_by"] = json!(if self.suppress_upstream_cursor_marker {
            "dcc-buddy"
        } else {
            "dcc-cua"
        });
        status
    }

    pub fn execution_fence_interrupted(&self) -> bool {
        self.execution_fence
            .as_ref()
            .is_some_and(|fence| fence.interrupted())
    }

    pub fn execution_fence_failure(&self) -> Option<ComputerUseError> {
        let failure = self.execution_fence.as_ref()?.failure()?;
        let code = match failure.kind {
            FenceFailureKind::TargetLost => ComputerUseErrorCode::InvalidTarget,
            FenceFailureKind::Backend => ComputerUseErrorCode::BackendUnavailable,
            FenceFailureKind::Rendering => return None,
        };
        Some(ComputerUseError::new(code, failure.message))
    }
}
