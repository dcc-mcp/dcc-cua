//! Public task attestation, including independent owner ceilings.
use super::*;

pub(super) fn proposal_payload(proposal_id: &str, proposal: &TaskProposal, status: &str) -> Value {
    let target = match proposal.registration.target {
        TrustedTaskAuthorizationTarget::ExactWindow {
            process_id,
            window_handle,
        } => json!({
            "kind": "exact_window",
            "process_id": process_id,
            "window_handle": window_handle,
        }),
        TrustedTaskAuthorizationTarget::OwnedBrowser(launch) => json!({
            "kind": "owned_browser",
            "browser": launch.browser,
            "profile": launch.profile,
            "process_id": Value::Null,
            "window_handle": Value::Null,
            "derived_on_start": true,
        }),
    };
    json!({
        "ok": !matches!(status, "cleanup_failed" | "cleanup_unknown"),
        "provider": "dcc-cua",
        "runtime_version": env!("CARGO_PKG_VERSION"),
        "task_id": proposal_id,
        "status": status,
        "application_label": proposal.registration.application_label,
        "surface": proposal.surface.as_str(),
        "observation_mode": proposal.observation_mode,
        "interaction_routes": interaction_routes(proposal),
        "target": target,
        "allowed_methods": proposal.allowed_methods,
        "allowed_actions": proposal.registration.allowed_actions,
        "allowed_browser_origins": proposal.registration.allowed_browser_origins,
        "expires_at_unix_ms": proposal.registration.expires_at_unix_ms,
        "confirmation_required": false,
        "allow_native_capture_popup_keyboard": proposal.registration.allowed_actions.iter().any(TrustedTaskActionScope::is_native_capture_popup_keyboard),
        "native_action_popups": false,
        "secrets_accepted": false,
        "recording_output_dir": proposal.registration.recording_output_dir,
        "recording_audio_grant": proposal.registration.recording_audio_grant,
        "cleanup": task_cleanup_payload(proposal.cleanup.as_ref()),
    })
}

/// Route discovery is bounded by the task, never a claim that a specific
/// control supports invocation. That proof requires a fresh accessibility tree.
pub(super) fn interaction_routes(proposal: &TaskProposal) -> Value {
    let has = |method| proposal.allowed_methods.iter().any(|m| m == method);
    let semantic = proposal.surface == TaskSurface::Window
        && proposal.observation_mode == TaskObservationMode::Semantic
        && has("accessibility_snapshot");
    let actions: Vec<_> = proposal
        .registration
        .allowed_actions
        .iter()
        .filter(|a| {
            semantic
                && has("execute_action")
                && a.input_kind == "semantic"
                && !a.secret_input
                && a.browser_origin.is_none()
                && matches!(
                    a.action.as_str(),
                    "click" | "set_value" | "toggle" | "select"
                )
        })
        .map(|a| a.action.as_str())
        .collect();
    let mut routes = json!({
        "automatic_foreground_fallback": false,
        "requires_fresh_observation": true,
        "accessibility_snapshot": semantic,
    });
    if !actions.is_empty() {
        routes["preferred"] = json!({
            "method": "execute_action",
            "input_kind": "semantic",
            "delivery_mode": "background",
            "actions": actions,
            "requires_enabled_element_token": true,
            "post_snapshot_mode": "semantic",
            "control_support_verified": false,
        });
    }
    routes
}
