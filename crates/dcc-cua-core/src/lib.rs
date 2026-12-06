//! CUA-backed, scoped Computer Use domain and execution boundary.
//!
//! CUA owns native capture/input and its color-coded cursor. This crate keeps
//! the dcc-cua safety shell: exact target scope, fresh observations, bounded
//! actions, stop semantics, and auditable provenance.

#[cfg(any(windows, test))]
mod capture_diagnostics;
mod context_only;
mod contracts;
#[cfg(windows)]
mod desktop_context;
mod diagnostics_only;
mod driver_factory;
mod execution_fence;
mod input_state;
mod interactive_desktop;
mod live_observation;
#[cfg(target_os = "macos")]
pub mod macos_frame;
mod native_task_authorization;
mod observation;
mod platform_process;
mod policy;
mod private_worker;
mod runtime;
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

pub use context_only::context_only_diagnostics;
pub use contracts::*;
#[cfg(windows)]
pub use dcc_cua_platform_windows::{
    is_trusted_buddy_overlay_pid, set_connection_trusted_buddy_overlay_pid,
    trusted_buddy_overlay_pid_for_connection,
};
pub use dcc_cua_showcase::RecordingAuthorization;
pub use diagnostics_only::diagnostics_only;
pub use execution_fence::{
    FenceError, IndicatorMotionSource, IndicatorMotionStatus, ResolvedIndicatorMotion,
};
#[cfg(windows)]
pub use execution_fence::{register_cursor_renderer_id, wait_for_cursor_restorations};
pub use input_state::*;
pub use native_task_authorization::NativeTaskAuthorization;
pub use private_worker::run_private_worker;
#[cfg(target_os = "macos")]
pub use private_worker::run_private_worker_with_appkit;
pub use runtime::*;
pub use session_health::*;
pub use window_target::native_inventory as native_window_inventory;

#[cfg(test)]
mod tests;
