//! CUA-backed, scoped Computer Use domain and execution boundary.
//!
//! CUA owns native capture/input and its color-coded cursor. This crate keeps
//! the dcc-cua safety shell: exact target scope, fresh observations, bounded
//! actions, stop semantics, and auditable provenance.

mod accessibility_snapshot;
mod action_effect;
pub mod buddy_cursor_contract;
mod capture_diagnostics;
mod context_only;
mod contracts;
#[cfg(windows)]
mod desktop_context;
mod diagnostics_only;
mod driver_factory;
mod execution_fence;
pub mod file_dialog;
pub mod human_pointer_takeover;
pub use human_pointer_takeover::{
    HumanPointerTakeoverGuard, PointerTakeoverState, ResumeGateEvidence, SharedPointerLeaseIdentity,
};
pub mod in_process_qt;
mod input_state;
mod interactive_desktop;
mod live_observation;
#[cfg(target_os = "macos")]
pub mod macos_frame;
mod native_task_authorization;
mod observation;
pub mod observation_bounds;
#[cfg(windows)]
pub mod pixel_timing;
mod platform_process;
mod policy;
mod private_worker;
pub(crate) mod runtime;
mod scoped_frame_support;
#[cfg(feature = "scoped-perception")]
pub mod scoped_perception;
pub mod semantic_memory;
#[cfg(any(windows, test))]
mod semantic_root_activation;
mod sensitive_target_policy;
mod session_health;
#[allow(dead_code)]
pub(crate) mod theme_tokens {
    include!(concat!(env!("OUT_DIR"), "/theme_tokens.rs"));
}
mod window_target;
mod windows_uia_fallback;

pub use action_effect::*;
pub use context_only::context_only_diagnostics;
pub use contracts::*;
#[cfg(windows)]
pub use dcc_cua_platform_windows::{
    ObservedPointerActivity, PointerActivityKind, PointerButton, PointerButtonMask,
    PointerEventProvenance, PointerObserverError, WindowsPointerObserver,
    controller_pointer_provenance_tag, current_trusted_buddy_overlay_pid,
    is_trusted_buddy_overlay_pid, set_connection_trusted_buddy_overlay_pid,
    trusted_buddy_overlay_pid_for_connection, with_trusted_buddy_overlay_pid,
};
#[cfg(windows)]
tokio::task_local! {
    static TASK_TRUSTED_BUDDY_PID: Option<u32>;
}

#[cfg(windows)]
pub async fn scope_trusted_buddy_overlay_pid<F>(pid: Option<u32>, future: F) -> F::Output
where
    F: std::future::Future,
{
    TASK_TRUSTED_BUDDY_PID
        .scope(pid.filter(|&p| p != 0), future)
        .await
}

#[cfg(windows)]
pub(crate) fn current_task_trusted_buddy_overlay_pid() -> Option<u32> {
    TASK_TRUSTED_BUDDY_PID
        .try_with(|pid| *pid)
        .ok()
        .flatten()
        .or_else(current_trusted_buddy_overlay_pid)
}

#[cfg(windows)]
pub(crate) fn with_current_task_trusted_buddy_overlay_pid<F, R>(f: F) -> R
where
    F: FnOnce() -> R,
{
    with_trusted_buddy_overlay_pid(current_task_trusted_buddy_overlay_pid(), f)
}

#[cfg(windows)]
pub fn buddy_layer_is_already_excluded(hwnd: u64) -> bool {
    with_current_task_trusted_buddy_overlay_pid(|| {
        dcc_cua_platform_windows::verified_buddy_layer_for_target(hwnd)
    })
}

#[cfg(windows)]
pub(crate) async fn spawn_blocking_with_trusted_buddy_pid<F, R>(
    f: F,
) -> Result<R, tokio::task::JoinError>
where
    F: FnOnce() -> R + Send + 'static,
    R: Send + 'static,
{
    let pid = current_task_trusted_buddy_overlay_pid();
    tokio::task::spawn_blocking(move || with_trusted_buddy_overlay_pid(pid, f)).await
}
pub use dcc_cua_protocol::scoped_frame::{
    AnnotationInvalidationReason, ComposeScopedFrameInput, ComposedScopedFrame,
    FrameCoordinateMapping, GuideAnnotationFrame, GuideLayerAuthorization, LayerCompositionMode,
    LayerInclusionStatus, MAX_GUIDE_ID_CHARS, SCOPED_FRAME_GUIDE_CAPABILITY,
    ScopedCaptureCapabilities, ScopedFrameError, ScopedFrameLayerReport, ScopedFrameMetadata,
    ScopedFramePurpose, ScopedFrameSnapshotRequest, ScopedFrameSource, ScopedTargetSnapshot,
    compose_scoped_frame, evaluate_guide_layer,
};
pub use dcc_cua_showcase::RecordingAuthorization;
pub use diagnostics_only::diagnostics_only;
pub use execution_fence::{
    FenceError, IndicatorMotionSource, IndicatorMotionStatus, ResolvedIndicatorMotion,
};
#[cfg(windows)]
pub use execution_fence::{register_cursor_renderer_id, wait_for_cursor_restorations};
pub use in_process_qt::*;
pub use input_state::*;
pub use interactive_desktop::interactive_desktop_diagnostic;
pub use native_task_authorization::NativeTaskAuthorization;
pub use observation_bounds::{
    BOUNDS_OBSERVATION_COORDINATE_SPACE, BoundsConfidence, ElementObservationBounds,
    ObservationPoint, ObservationRect, PHYSICAL_DESKTOP_COORDINATE_SPACE, dpi_scale_from_dpi,
    enrich_accessibility_elements_for_space, enrich_accessibility_observation_bounds,
    map_rect_to_observation, observation_point_in_image, parse_element_bounds,
    read_element_observation_bounds, rect_center,
};
pub use policy::native_tool_route;
pub use private_worker::run_private_worker;
#[cfg(target_os = "macos")]
pub use private_worker::run_private_worker_with_appkit;
pub use runtime::*;
pub use scoped_frame_support::{compose_scoped_presentation_png, stable_target_generation};
pub use semantic_memory::{
    CheapVerifyVerdict, DEFAULT_ELEMENT_TTL_SECS, DEFAULT_MAX_CONSECUTIVE_MISSES,
    DEFAULT_MAX_ELEMENT_ENTRIES, DEFAULT_MAX_FILE_BYTES, DEFAULT_MAX_PROCEDURE_ENTRIES,
    DEFAULT_MAX_WORKSPACE_ENTRIES, DEFAULT_MIN_CONFIDENCE_THRESHOLD, DEFAULT_PROCEDURE_TTL_SECS,
    DEFAULT_WORKSPACE_TTL_SECS, ElementQuirkMemoryEntry, EvictionReport, KnownTargetQuirk,
    MemoryKey, ProcedureMemoryEntry, ProcedureStepTemplate, RankedWorkspaceCandidate,
    RelativeBoundsRatio, SEMANTIC_MEMORY_SCHEMA_V1, SemanticMemoryError, SemanticMemoryLimits,
    SemanticMemoryStore, SemanticMemorySummary, VerifyOutcomeEffect, WorkspaceCandidate,
    WorkspaceMemoryEntry, WorkspaceTargetHint, element_composite_key, is_sensitive_field_name,
    scrub_sensitive_text,
};
pub use session_health::*;
pub use window_target::native_inventory as native_window_inventory;
#[cfg(windows)]
pub use window_target::{windows_file_dialogs_for_owner, windows_owner_chain};

#[cfg(test)]
mod tests;

/// A slow interactive desktop may need extra time to create the native
/// indicator and Escape hook. This changes startup only, never input,
/// observation freshness or the absolute authorization deadline.
pub fn window_start_budget_ms() -> u64 {
    let requested = std::env::var("DCC_CUA_WINDOW_START_BUDGET_MS").ok();
    parse_window_budget(requested.as_deref())
}

fn parse_window_budget(value: Option<&str>) -> u64 {
    value
        .and_then(|v| v.parse::<u64>().ok())
        .unwrap_or(15_000)
        .clamp(15_000, 90_000)
}
