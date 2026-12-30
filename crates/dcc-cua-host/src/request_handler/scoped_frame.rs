use super::*;

/// Build clean-by-default scoped frame metadata for a host snapshot response.
///
/// Requires authoritative `window_dpi` and non-zero `capture_generation` from
/// `capture_provenance` so the host never fabricates DPI or generation values.
/// Prefers `live_frame_sequence` and `captured_at_ms` from provenance when
/// present; falls back to `capture_generation` and `fallback_timestamp_unix_ms`
/// (response assembly time) only for discrete snapshots that omit those keys.
/// Hosts currently advertise clean target capture only until a native guide
/// presenter compositor is wired into the runtime.
pub(crate) fn snapshot_scoped_frame_metadata(
    observation: &dcc_cua_core::ComputerUseObservation,
    supports_live_frames: bool,
    fallback_timestamp_unix_ms: u64,
) -> Option<dcc_cua_core::ScopedFrameMetadata> {
    let dpi = observation
        .capture_provenance
        .get("window_dpi")
        .and_then(Value::as_u64)
        .and_then(|value| u32::try_from(value).ok())
        .filter(|value| *value > 0)?;
    let capture_generation = observation
        .capture_provenance
        .get("capture_generation")
        .and_then(Value::as_u64)
        .filter(|value| *value > 0)?;
    let sequence = observation
        .capture_provenance
        .get("live_frame_sequence")
        .or_else(|| observation.capture_provenance.get("sequence"))
        .and_then(Value::as_u64)
        .filter(|value| *value > 0)
        .unwrap_or(capture_generation);
    let timestamp_unix_ms = observation
        .capture_provenance
        .get("captured_at_ms")
        .and_then(Value::as_u64)
        .filter(|value| *value > 0)
        .unwrap_or(fallback_timestamp_unix_ms);
    let target_generation = dcc_cua_core::stable_target_generation(
        observation.process_id,
        observation.window_handle,
        observation.source_rect,
        dpi,
    );
    if target_generation == 0 {
        return None;
    }
    let coordinate_mapping = dcc_cua_core::FrameCoordinateMapping::new(
        observation.source_rect,
        observation.width,
        observation.height,
        dpi,
    )
    .ok()?;
    Some(dcc_cua_core::ScopedFrameMetadata {
        source: dcc_cua_core::ScopedFrameSource::Snapshot,
        timestamp_unix_ms,
        sequence,
        target_process_id: observation.process_id,
        target_window_handle: observation.window_handle,
        target_generation,
        coordinate_mapping,
        capabilities: dcc_cua_core::ScopedCaptureCapabilities::with_guide_composition(
            supports_live_frames,
        ),
        layers: dcc_cua_core::ScopedFrameLayerReport::excluded(
            dcc_cua_core::ScopedFramePurpose::Observation,
            dcc_cua_core::LayerInclusionStatus::ExcludedDefault,
            None,
            None,
        ),
        annotation_sequence: None,
    })
}
