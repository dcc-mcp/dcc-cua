use std::sync::atomic::Ordering;

use serde_json::{Value, json};

use crate::contracts::{ComputerUseObservation, OBSERVATION_COUNTER};
use crate::runtime::ComputerUseSession;
use crate::window_target::WindowTarget;

impl ComputerUseObservation {
    /// Coordinates accepted for pointer input refer to the delivered image, not UIA bounds.
    pub fn coordinate_space(&self) -> Value {
        let mut value = json!({
            "kind": crate::observation_bounds::BOUNDS_OBSERVATION_COORDINATE_SPACE,
            "origin": "top_left",
            "width": self.width,
            "height": self.height,
            "dimensions_source": "encoded_png_ihdr",
        });
        let verified_desktop_source_rect = self.capture_backend != "in_process_qt"
            || self
                .capture_provenance
                .get("source_rect_verified_desktop")
                .and_then(Value::as_bool)
                == Some(true);
        if verified_desktop_source_rect {
            value["source_rect"] = json!(self.source_rect);
            value["source_rect_coordinate_space"] =
                json!(crate::observation_bounds::PHYSICAL_DESKTOP_COORDINATE_SPACE);
        }
        if let Some(dpi) = self
            .capture_provenance
            .get("window_dpi")
            .and_then(Value::as_u64)
            .and_then(|dpi| u32::try_from(dpi).ok())
            .filter(|dpi| *dpi > 0)
        {
            value["window_dpi"] = json!(dpi);
            if let Some(scale) = crate::observation_bounds::dpi_scale_from_dpi(dpi) {
                value["dpi_scale"] = json!(scale);
            }
        }
        value
    }
}

pub(crate) fn semantic_observation(
    session_id: &str,
    target: &WindowTarget,
    accessibility: &Value,
) -> ComputerUseObservation {
    let backend = accessibility["backend"]
        .as_str()
        .unwrap_or("cua-driver-sdk")
        .to_owned();
    ComputerUseObservation {
        observation_id: format!(
            "{session_id}-{}",
            OBSERVATION_COUNTER.fetch_add(1, Ordering::Relaxed)
        ),
        window_handle: target.window_id,
        process_id: target.pid,
        window_title: target.title.clone(),
        width: target.bounds[2].max(0) as u32,
        height: target.bounds[3].max(0) as u32,
        source_rect: target.bounds,
        capture_backend: backend.clone(),
        capture_provenance: json!({
            "backend": backend,
            "pixels_captured": false,
            "scope": "window",
            "accessibility_available": accessibility["accessibility_available"]
                .as_bool()
                .unwrap_or(true),
            "accessibility_backend": accessibility["backend"],
            "process_id": target.pid,
            "window_handle": target.window_id,
        }),
        session_id: session_id.to_owned(),
    }
}

impl ComputerUseSession {
    /// Return the latest observation metadata for callers that act on it.
    pub fn latest_observation(&self) -> Option<&ComputerUseObservation> {
        self.observation.as_ref()
    }

    /// Return the full accessibility root from the most recent snapshot, even
    /// when the caller requested a diff projection. Semantic actions and
    /// policy checks must resolve against this complete tree.
    #[must_use]
    pub fn latest_full_accessibility_root(&self) -> Option<&Value> {
        self.last_accessibility_snapshot.as_deref()
    }

    /// Return the latest pixel or semantic observation fence.
    pub fn latest_observation_id(&self) -> Option<&str> {
        self.observation
            .as_ref()
            .map(|observation| observation.observation_id.as_str())
    }

    /// Return the digest of the latest captured exact-target pixel frame, if any.
    #[must_use]
    pub fn latest_target_frame_digest(&self) -> Option<u64> {
        self.latest_target_frame_digest
    }

    /// Capture a read-only top-level window snapshot for post-action effect
    /// diffing. Returns `None` for synthetic test sessions or unsupported platforms.
    #[must_use]
    pub fn capture_window_list_snapshot(&self) -> Option<Vec<crate::TopLevelWindowSnapshot>> {
        #[cfg(feature = "test-support")]
        if self.synthetic_test_session {
            return None;
        }
        crate::capture_top_level_window_snapshot()
    }
}
