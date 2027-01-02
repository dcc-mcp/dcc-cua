//! Exact-window Windows UI Automation fallback.
//!
//! CUA remains the primary cross-platform backend. This crate owns the
//! Windows-only semantic fallback used when an application's UIA provider is
//! usable but CUA's combined window snapshot path is not.

#[cfg(windows)]
mod activation_probe;
#[cfg(windows)]
pub mod apps_launch;
#[cfg(windows)]
mod attached_focus;
mod capture_geometry;
#[cfg(windows)]
mod capture_identity;
pub mod capture_preparation;
#[cfg(windows)]
mod capture_proof;
mod contracts;
#[cfg(windows)]
pub mod desktop_windows;
#[cfg(windows)]
mod display_color;
#[cfg(windows)]
mod exact_window_frame;
#[cfg(windows)]
mod exact_window_restore;
#[cfg(windows)]
mod exact_window_state;
#[cfg(windows)]
mod focused_popup;
#[cfg(windows)]
pub mod hardware_encoders;
#[cfg(windows)]
mod input;
#[cfg(windows)]
pub mod native_assist;
#[cfg(windows)]
mod native_capture_popup;
#[cfg(windows)]
mod native_menu_dismiss;
#[cfg(windows)]
pub mod native_session;
#[cfg(any(windows, test))]
mod occlusion;
#[cfg(windows)]
mod physical_input_fence;
#[cfg(windows)]
mod pointer_observer;
#[cfg(windows)]
mod print_window;
#[cfg(windows)]
pub mod probe_client;
#[cfg(windows)]
pub mod process_audio;
#[cfg(windows)]
mod queued_activation;
mod related_popups;
#[cfg(any(windows, test))]
mod snapshot;
pub mod trajectory;
pub mod unicode_input;

#[cfg(windows)]
mod cadence;
#[cfg(windows)]
pub mod virtual_desktop;
#[cfg(windows)]
mod visible_capture;
#[cfg(windows)]
pub use cadence::with_capture_priority;
#[cfg(windows)]
mod wgc;
#[cfg(windows)]
pub mod wic_jpeg;
#[cfg(windows)]
mod windows;

pub use capture_geometry::{
    NativeWindowGeometry, ResolvedWgcGeometry, WgcFrameGeometry, WgcGeometryError, WgcSourceOrigin,
    resolve_exact_wgc_geometry, validate_native_window_geometry, validate_wgc_frame_geometry,
};
pub use contracts::{
    InteractiveDesktopCompletionState, InteractiveDesktopErrorPhase, InteractiveDesktopInputState,
    InteractiveDesktopRecoveryDetails, UiaAction, UiaError, UiaSnapshotScope, UiaTarget,
    WindowsAttachedFocusDiagnostic, WindowsForegroundActivationAttempt,
    WindowsForegroundActivationDiagnostic, WindowsForegroundActivationPhase,
    WindowsForegroundRelation, WindowsPointerButton, WindowsRawInputSnapshot,
    WindowsSemanticRootFocusDiagnostic, WindowsSemanticRootFocusOutcome,
    WindowsSemanticRootFocusStatus, WindowsWindowIdentity,
};

#[cfg(windows)]
pub use capture_identity::{
    ExactWindowCaptureIdentityError, ExactWindowCaptureRoute, exact_window_capture_route,
};
#[cfg(windows)]
pub use capture_proof::{NativeCaptureProof, native_capture_proof};
#[cfg(windows)]
pub use exact_window_frame::{
    ExactWindowFrameError, set_exact_window_frame, validate_exact_window_frame,
};
#[cfg(windows)]
pub use exact_window_restore::{ExactWindowRestoreError, ExactWindowRestoreOutcome};
#[cfg(windows)]
pub use exact_window_state::{
    ExactWindowMinimizeError, ExactWindowNativeState, exact_window_native_state,
    minimize_exact_window,
};
#[cfg(windows)]
pub use focused_popup::{NativeFocusedPopupDiagnostic, native_focused_popup_diagnostic};
#[cfg(windows)]
pub use input::{
    RelativeMoveInjection, WindowsForegroundClickError, WindowsForegroundClickOutcome,
    WindowsForegroundClickPreflightFailure, WindowsForegroundClickPreflightReason,
    WindowsHeldKeyError, WindowsInputCount, WindowsOverlayCommand, WindowsPostButtonUpSnapshot,
    animate_cursor_to, cursor_position, inject_absolute_mouse_move,
    inject_combined_source_move_and_left_down, inject_consumable_mouse_move, inject_drag_screen,
    inject_mouse_button, inject_relative_mouse_move, move_cursor_desktop,
    post_message_blocked_by_uipi, send_click_exact_foreground_mods,
    send_held_keys_exact_foreground, send_key_synthesized, send_overlay_command,
    snapshot_left_button_after_up, timeline_modifier, windows_keyboard_catalog,
};
#[cfg(windows)]
pub use native_capture_popup::{
    NativeCapturePopupInputDiagnostic, NativeCapturePopupInventory, NativeCapturePopupProof,
    NativeCapturePopupRefusal, native_capture_popup_inventory, read_native_capture_popup_proof,
};
#[cfg(windows)]
pub use native_menu_dismiss::{
    NativeMenuDismissError, NativeMenuDismissOutcome, NativeMenuGatePhase, NativeMenuProof,
    dismiss_exact_native_menu, read_exact_native_menu,
};
#[cfg(windows)]
pub use physical_input_fence::{
    DragInput, WindowsGuardedInputError, WindowsGuardedInputOperation, WindowsGuardedInputOutcome,
    WindowsPhysicalInputFailureReason, WindowsPhysicalInputFence,
    send_guarded_capture_popup_keypress, send_guarded_capture_popup_text,
    send_guarded_capture_popup_text_with_delay, send_guarded_click, send_guarded_drag,
    send_guarded_drag_with_feedback, send_guarded_key_sequence, send_guarded_key_sequence_batch,
    send_guarded_keypress, send_guarded_modified_drag, send_guarded_modified_scroll,
    send_guarded_move, send_guarded_scroll, send_guarded_text, send_guarded_text_with_delay,
    valid_pointer_modifiers,
};
#[cfg(windows)]
pub use pointer_observer::{
    ObservedPointerActivity, PointerActivityKind, PointerButton, PointerButtonMask,
    PointerEventProvenance, PointerObserverError, WindowsPointerObserver, classify_mouse_message,
    classify_provenance, controller_pointer_provenance_tag,
};
#[cfg(windows)]
pub use print_window::{PrintWindowCapture, PrintWindowCaptureError, capture_print_window};
#[cfg(windows)]
pub use virtual_desktop::{
    BackgroundExecutionNotice, BackgroundExecutionRoute, BackgroundRouteDecision,
    BackgroundRouteRequirements, DisplayKeepAwakeGuard, ExecutionBackgroundPolicy,
    IsolatedWin32Desktop, VirtualSessionHostCapabilities, plan_background_first_route,
    probe_virtual_session_capabilities,
};

#[cfg(windows)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WindowsDesktopState {
    pub input_desktop_name: Option<String>,
    pub input_desktop_error: Option<String>,
    pub has_foreground_window: bool,
}

#[cfg(windows)]
#[must_use]
pub fn desktop_state() -> WindowsDesktopState {
    let state = platform_windows::diagnostics::desktop_state();
    let has_foreground_window = state.has_foreground_window();
    WindowsDesktopState {
        input_desktop_name: state.input_desktop_name,
        input_desktop_error: state.input_desktop_error,
        has_foreground_window,
    }
}
#[cfg(windows)]
pub use apps_launch::{
    InstalledAppInfo, InstalledAppsCatalog, LaunchAppRequest, LaunchAppResult,
    NativeRuntimeCapabilities, WaitForWindowQuery, extract_windows_exe, launch_app,
    launch_via_start_menu, list_installed_apps, parse_windows_lnk_candidates,
    probe_runtime_capabilities, resolve_windows_lnk_target, wait_for_window,
};
#[cfg(windows)]
pub use desktop_windows::{
    ClosableWindowInfo, enumerate_closable_windows, foreground_hwnd, foreground_window_class,
    inspect_hwnd_target, post_wm_close_nonblocking, process_alive, surface_hwnd,
};
#[cfg(windows)]
pub use hardware_encoders::{
    HardwareEncoderInfo, HardwareEncoderInventory, HardwareEncoderVendor, HardwareVideoCodec,
    enumerate_hardware_encoders,
};
#[cfg(windows)]
pub use native_assist::{
    MAX_UIA_SNAPSHOT_DEPTH, MAX_UIA_SNAPSHOT_NODES, MIN_UIA_SNAPSHOT_DEPTH, MIN_UIA_SNAPSHOT_NODES,
    NativeUiElement, NativeUiElementChange, NativeUiElementSummary, NativeUiSnapshot,
    NativeUiSnapshotDiff, capture_desktop_frame, clamp_uia_snapshot_limits,
    clear_warm_uia_session_cache, diff_ui_snapshots, extract_interactive_ui_elements, open_url,
    snapshot_ui_elements, validate_open_url,
};
#[cfg(windows)]
pub use native_session::{
    CoordinateSpace, NativeAction, NativeActionResult, NativeCapturedFrame, NativeSession,
    NativeSessionConfig, NativeSessionError, NativeWindowInfo, click_button_hold_ms,
    click_post_move_settle_ms, is_tray_main_window_candidate, list_visible_windows,
    wake_tray_window,
};
pub use related_popups::{
    RelatedPopupCandidate, RelatedPopupSnapshotRegion, compute_clamped_union_bounds,
    is_excluded_shell_class, is_related_popup,
};
#[cfg(windows)]
pub use related_popups::{capture_visible_window_with_related_popups, enumerate_related_popups};
#[cfg(windows)]
pub use trajectory::HighResSleeper;
pub use trajectory::{
    KeyboardCadence, PointerPacing, ScheduledPoint, TrajectoryEvent, TrajectoryPhase,
    critically_damped_ease, effective_flight_distance, flight_duration_ms, interpolate_drag_eased,
    interpolate_stroke_hermite, sample_approach_flight,
};
#[cfg(windows)]
pub use unicode_input::send_windows_unicode_text;
pub use unicode_input::{
    DEFAULT_UNICODE_TYPING_CHUNK_CHARS, UnicodeTypingError, UnicodeTypingEvent,
    UnicodeTypingOutcome, encode_unicode_typing_events, send_guarded_unicode_chunks,
    should_retry_with_alt_tap,
};
#[cfg(windows)]
pub use visible_capture::{
    DesktopHitClass, DesktopRootOcclusionCheck, DesktopTargetFailureDiagnostic,
    DesktopTargetVerificationPhase, ExactWindowPixelEvidence, ExactWindowPixelInstanceEvidence,
    NativeDpiContext, RootBoundsClass, RootBoundsFailureDiagnostic, RootBoundsRole,
    VisibleWindowCapture, VisibleWindowCaptureDiagnostic, VisibleWindowCaptureError,
    VisibleWindowCaptureReason, WgcOverlayMask, capture_redacted_visible_window,
    capture_visible_window, current_trusted_buddy_overlay_pid, exact_window_pixel_evidence,
    exact_window_point_visible, is_trusted_buddy_overlay_pid,
    set_connection_trusted_buddy_overlay_pid, trusted_buddy_overlay_pid_for_connection,
    verified_buddy_layer_for_target, verified_buddy_presenter, with_trusted_buddy_overlay_pid,
};
#[cfg(windows)]
pub use wgc::{
    FrameWakeHandle, HighResolutionTimerGuard, PersistentWgcCapture, PersistentWgcFrame,
    SharedWgcFrame, SnapshotDevice, WgcCaptureClock, WgcCaptureError, WgcCompositorTiming,
    WgcCompositorTimingUnavailable, WgcFrameMeasurement, WgcPublishedFrameMeasurement,
};
#[cfg(windows)]
pub use windows::{
    UiaSession, activate_window, activate_window_reporting_input,
    mark_post_input_desktop_unavailable, post_close_window, restore_and_activate_window,
    set_window_frame, snapshot_raw_pointer_input_after_down,
};

#[cfg(not(windows))]
pub struct UiaSession;

#[cfg(not(windows))]
impl UiaSession {
    pub fn new(_target: UiaTarget) -> Self {
        Self
    }

    pub fn snapshot(
        &mut self,
        _max_nodes: u32,
        _max_depth: u32,
        _allow_owned_standard_menu_popup: bool,
    ) -> Result<serde_json::Value, UiaError> {
        Err(UiaError::Unsupported)
    }

    pub fn snapshot_scoped(
        &mut self,
        _max_nodes: u32,
        _max_depth: u32,
        _allow_owned_standard_menu_popup: bool,
        _snapshot_scope: UiaSnapshotScope,
    ) -> Result<serde_json::Value, UiaError> {
        Err(UiaError::Unsupported)
    }

    pub fn perform(&mut self, _action: &UiaAction) -> Result<serde_json::Value, UiaError> {
        Err(UiaError::Unsupported)
    }

    pub fn perform_batch_step(
        &mut self,
        _action: &UiaAction,
    ) -> Result<serde_json::Value, UiaError> {
        Err(UiaError::Unsupported)
    }
}

#[cfg(test)]
mod tests;
