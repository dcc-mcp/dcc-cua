use dcc_cua_core::{
    COMPUTER_USE_ESCALATION_REASONS, MAX_ESCALATION_DETAIL_CHARS, SKILL_CAPABILITY_DEGRADATIONS,
};
use dcc_cua_host::{
    DEFAULT_SESSION_IDLE_TIMEOUT_MS, HOST_HELLO_TIMEOUT_MS, HOST_PROTOCOL_VERSION, HostTransport,
    MAX_APPLICATION_LABEL_CHARS, MAX_BINARY_FRAME_BYTES, MAX_HOST_CONNECTIONS,
    MAX_JSON_FRAME_BYTES, MAX_PARALLEL_DISCOVERY_REQUESTS, MAX_SECRET_HANDLE_CHARS,
    MAX_SESSION_EVENT_POLL_TIMEOUT_MS, MAX_SESSION_IDLE_TIMEOUT_MS, MAX_SESSION_INPUT_EVENTS,
    MAX_SESSIONS_PER_CONNECTION, MAX_TASK_GRANT_ID_CHARS, MIN_SESSION_IDLE_TIMEOUT_MS,
    host_capabilities,
};
use serde_json::{Value, json};

pub(crate) fn document() -> Value {
    let mut document = document_for_platform(cfg!(windows));
    if cfg!(windows) {
        let readiness = std::env::current_exe()
            .ok()
            .map(|exe| dcc_cua_uia::launcher::probe_worker_readiness(&exe));
        document["runtime"]["windows_uiaccess_worker"] = json!({
            "binary": dcc_cua_uia::client::WORKER_BINARY_NAME,
            "protocol_version": dcc_cua_uia::protocol::WORKER_PROTOCOL_VERSION,
            "launch_mechanism": "ShellExecuteExW",
            "sibling_installed": readiness.as_ref().is_some_and(|item| item.sibling_installed),
            "secure_install_location": readiness.as_ref().is_some_and(|item| item.secure_install_location),
            "ready_for_uiaccess": readiness.as_ref().is_some_and(|item| item.ready_for_uiaccess),
            "authenticode_required_by_os": true,
        });
        #[cfg(windows)]
        {
            document["runtime"]["keyboard"] =
                json!(dcc_cua_platform_windows::windows_keyboard_catalog());
            document["runtime"]["windows_hardware_encoders"] =
                json!(dcc_cua_platform_windows::enumerate_hardware_encoders());
        }
    }
    if cfg!(target_os = "linux") {
        document["runtime"]["exact_window_pixels"] = linux_exact_window_pixels();
    }
    if cfg!(target_os = "macos") {
        document["runtime"]["exact_window_pixels"] = json!({
            "availability":"macos_on_screen_application_window",
            "input_requirements":["accessibility","screen_recording","escape_monitor","exact_ax_focus","unobscured_window","visible_execution_frame"],
            "cli_flag":"--pixels-only",
            "required_selectors":["--pid","--window-id"],
            "read_only_by_default":true, "input_available":true, "activation_available":false,
            "input_actions":["move","click","drag","key_sequence"],
            "key_sequence":{"capability":"guarded_key_sequence_v1","action_scope":"raw_input/key_sequence",
                "delivery_mode":"foreground","requires_visible_execution_frame":true,"max_steps":64},
            "recording_available":false, "accessibility_provider_started":false,
            "whole_desktop_fallback":false,
            "native_bounds_units":"display_points", "coordinate_units":"image_pixels",
            "publication_fences":["process_id","process_start","window_handle","bounds","visible","authorization"]
        });
    }
    document
}

pub(crate) fn document_for_platform(exact_window_pixels_available: bool) -> Value {
    let session_events = json!({
        "state_method": "get_input_state",
        "poll_method": "poll_session_events",
        "max_poll_timeout_ms": MAX_SESSION_EVENT_POLL_TIMEOUT_MS,
        "queue_capacity": MAX_SESSION_INPUT_EVENTS,
        "observed_at": "unix_epoch_milliseconds",
        "sequence_scope": "per_session",
        "cursor_field": "latest_sequence",
        "component_sequence": "last_transition",
        "state_components": ["interactive_input", "target_window"],
        "overflow_contract": "resync_required_with_current_state",
        "recovery_notifies_only": true,
        "automatic_input": false,
        "resume_requirements": [
            "exact_target_revalidation",
            "fresh_observation",
            "foreground_or_explicit_activation",
            "explicit_upstream_session_refresh_when_required"
        ],
        "target_event_types": [
            "target_minimized",
            "target_restored",
            "target_unavailable",
            "target_available",
            "target_foreground_lost",
            "target_foreground_restored"
        ],
        "target_recovery": {
            "operation": "restore_activate",
            "request_method": "change_window_state",
            "exact_grant_binding_required": true,
            "explicit_request_required": true,
            "automatic_input": false,
            "fresh_observation_required": true,
            "blind_retry": false,
        },
    });
    let session_health = json!({
        "method": "session_health",
        "components": [
            "interactive_input",
            "exact_target_window",
            "recording",
            "action_evidence_epoch",
            "transition_sequence"
        ],
        "policy_defaults": {
            "require_recording_healthy": false,
            "require_recording_progress": false,
        },
        "recording_progress_fingerprint": [
            "lane",
            "trajectory_turn",
            "finalized_segments",
            "current_partial_size_bytes",
            "current_partial_modified_at_unix_ms"
        ],
        "recording_progress_authority": {
            "video_present": "video",
            "otherwise": "trajectory",
        },
        "consistency_fence": ["action_evidence_epoch", "transition_sequence"],
        "state_changed_during_probe_blocker": "state_changed_during_probe",
        "safe_to_input_authority": "preflight_only",
        "automatic_activation": false,
        "automatic_input": false,
        "fresh_observation_required": true,
        "replaces_execute_action_gate": false,
    });
    let session_escalation = json!({
        "method": "escalate_session",
        "requires_explicit_grant": true,
        "reason": {
            "type": "string",
            "enum": COMPUTER_USE_ESCALATION_REASONS
                .iter()
                .map(|reason| reason.value)
                .collect::<Vec<_>>(),
            "meanings": COMPUTER_USE_ESCALATION_REASONS
                .iter()
                .map(|reason| {
                    (
                        reason.value.to_owned(),
                        Value::String(reason.meaning.to_owned()),
                    )
                })
                .collect::<serde_json::Map<_, _>>(),
            "recommended": {
                "exact_window_uia_timeout": "uia_timeout",
                "background_delivery_failure": "background_delivery_failed",
            },
        },
        "detail": {
            "type": "string",
            "required": false,
            "max_chars": MAX_ESCALATION_DETAIL_CHARS,
        },
        "desktop_control_widened": false,
        "fresh_observation_required_after_escalation": true,
    });
    let mut document = json!({
        "schema_version": 1,
        "name": "dcc-cua",
        "version": env!("CARGO_PKG_VERSION"),
        "rust_version": env!("CARGO_PKG_RUST_VERSION"),
        "target": {
            "os": std::env::consts::OS,
            "arch": std::env::consts::ARCH,
        },
        "host": {
            "stdio_command": ["host", "--stdio"],
            "endpoint_command": ["host"],
            "ensure_command": ["host-ensure"],
            "default_endpoint": HostTransport::default_endpoint(),
            "protocol_version": HOST_PROTOCOL_VERSION,
            "snapshot_transports": ["binary_frame", "shared_memory"],
            "max_json_frame_bytes": MAX_JSON_FRAME_BYTES,
            "max_binary_frame_bytes": MAX_BINARY_FRAME_BYTES,
            "max_connections": MAX_HOST_CONNECTIONS,
            "session_concurrency": {
                "model": "one_connection_per_logical_task",
                "max_sessions_per_connection": MAX_SESSIONS_PER_CONNECTION,
                "session_ownership": "connection_scoped",
                "same_public_session_id_across_connections": true,
                "capabilities_are_connection_private": true,
                "raw_input_arbitration": "host_global_fifo",
                "background_actions_may_run_concurrently": true,
                "disconnect_cleanup": "own_sessions_only",
                "logical_task_session": {
                    "client_type": "dcc_cua_client::LogicalTaskSession",
                    "one_connection": true,
                    "one_window_session": true,
                    "activity_renews_lease": true,
                    "default_idle_timeout_ms": DEFAULT_SESSION_IDLE_TIMEOUT_MS,
                    "min_idle_timeout_ms": MIN_SESSION_IDLE_TIMEOUT_MS,
                    "max_idle_timeout_ms": MAX_SESSION_IDLE_TIMEOUT_MS,
                    "idle_expiry": "stop_and_require_fresh_session",
                },
            },
            "hello_timeout_ms": HOST_HELLO_TIMEOUT_MS,
            "max_parallel_discovery_requests": MAX_PARALLEL_DISCOVERY_REQUESTS,
            "grant_limits": {
                "task_grant_id_max_chars": MAX_TASK_GRANT_ID_CHARS,
                "application_label_max_chars": MAX_APPLICATION_LABEL_CHARS,
            },
            "trusted_confirmation": {
                "request_schema": dcc_cua_host::TRUSTED_ACTION_CONFIRMATION_SCHEMA,
                "mode": "embedding_callback",
                "native_action_popups": false,
                "action_scoped": true,
                "exact_window_identity": true,
                "default_decision": "deny",
                "input_text_echoed": false,
            },
            "task_authorization": {
                "request_schema": dcc_cua_host::TRUSTED_TASK_AUTHORIZATION_SCHEMA,
                "mode": "split_constructor_capability_broker",
                "issuer_owner": "dcc_cua_mcp_server",
                "embedding": "client_managed_agent_host",
                "task_scoped": true,
                "modal": false,
                "registration_single_use": true,
                "max_ttl_ms": 86_400_000,
                "exact_window_identity": true,
                "targets": ["exact_window", "owned_browser"],
                "owned_browser": {
                    "browser": "chromium",
                    "profile": "isolated_new",
                    "identity": "host_derived_pid_hwnd_and_exact_cdp_binding",
                    "client_can_nominate_identity": false,
                    "repeat_browser_prepare": false,
                    "start_attestation": ["provider", "runtime_version", "process_id", "window_handle"],
                    "hidden_file_input_method": "browser_set_input_files",
                },
                "action_risk_category_bound": true,
                "browser_origin_bound": true,
                "expiry_and_revocation_checked_per_action": true,
                "ipc_can_widen": false,
                "cli_arguments_can_authorize": false,
                "environment_can_authorize": false,
                "stdin_can_authorize": false,
                "input_text_echoed": false,
                "cli_fallback": "typed_authorization_error",
            },
            "secret_vault": {
                "backend": "platform_keyring",
                "service": "dcc-cua",
                "handle_max_chars": MAX_SECRET_HANDLE_CHARS,
                "plaintext_accepted_over_host_ipc": false,
                "resolve_after_exact_confirmation": true,
                "clipboard_capture_method": "clipboard_capture_secret",
                "clipboard_cleared_after_store": true,
            },
            "session_events": session_events,
            "session_health": session_health,
            "session_escalation": session_escalation,
            "capabilities": host_capabilities(cfg!(any(windows, target_os = "linux", target_os = "macos"))),
        },
        "core_bridge": {
            "command": ["host-jsonl"],
            "preferred_snapshot_transport": "shared_memory",
            "response_formats": ["host", "mcp"],
            "mcp_response_flag": ["--response-format", "mcp"],
            "mcp_native_image_content": true,
            "terminal_task": {"command":"task-jsonl","request_fields":["id","name","arguments"],"result":"MCP CallToolResult","lifetime":"same_connection_from_start_task_to_stop_task"},
            "response_projection": {"methods": ["snapshot", "execute_action"], "default": "full", "values": ["full", "structured_only"]},
            "rust_crate": "dcc-cua-client",
        },
        "skill_capability": {
            "scope": "standalone_instance",
            "stateful_skills": ["ui-control"],
            "in_process_executor": false,
            "degraded_reasons": SKILL_CAPABILITY_DEGRADATIONS
                .iter()
                .map(|reason| json!({
                    "value": reason.value,
                    "meaning": reason.meaning,
                    "next_hop": reason.next_hop,
                }))
                .collect::<Vec<_>>(),
            "error_kind_field": "error.kind",
            "never_report": ["skill-already-loaded"],
            "next_hop_route": "snapshot --pid PID --window-id HWND --pixels-only",
        },
        "runtime": {
            "backend": "cua-driver-sdk",
            "separate_driver_required": false,
            "native_menu_dismiss": {
                "availability":"windows", "host_method":"change_window_state", "operation":"dismiss_menu",
                "observation_mode":"pixels_only", "action_scope":{"action":"dismiss_menu","input_kind":"window_state","secret_input":false,"authorization_category":"window_state"},
                "state_method":"get_window_state", "token_field":"menu_dismiss_window_state_id", "request_token_field":"window_state_id",
                "token_max_age_ms":5000, "one_use":true, "frame_token_accepted":false,
                "native_target":"unique_active_standard_popup_menu_and_same_thread_menu_owner",
                "dispatch":"single_bounded_WM_CANCELMODE", "activation":false, "input_sent":false,
                "confirmation":["popup_hidden_or_gone","menu_inactive","owner_alive"],
                "unconfirmed_after_dispatch":"completion_unknown_no_blind_retry", "fresh_observation_required":true,
            },
            "local_context_only": {
                "cli_command": ["doctor", "--context-only"],
                "scope": "current_executor_borrowed_metadata",
                "additional_arguments_accepted": false,
                "input_desktop": "not_opened",
                "input_surface": "not_read",
                "foreground_window": "not_read",
                "sdk_initialized": false,
                "native_acceptance": "not_run",
                "readiness_assessed": false,
                "agent_host_launch_binding": "not_established",
            },
            "local_diagnostics_only": {
                "cli_command": ["doctor", "--diagnostics-only"],
                "scope": "local_process_desktop_metadata",
                "read_only": true,
                "additional_arguments_accepted": false,
                "sdk_initialized": false,
                "sdk_inventory": "not_run",
                "permissions": "not_run",
                "health": "not_run",
                "window_inventory": "not_run",
                "native_acceptance": "not_run",
                "ready": false,
                "input_ready": false,
            },
            "native_capture_proof": {
                "availability": "windows",
                "cli_command": "capture-proof",
                "required_selectors": ["--pid", "--window-id"],
                "content_free": true,
                "pixels_read": false,
                "input_sent": false,
                "host_or_uia_started": false,
                "max_root_entries_per_phase": 4096,
                "target_layout_facts": ["maximized", "style", "extended_style", "client_rect_edges", "client_screen_rect_edges"],
                "authorizes_capture_or_input": false,
            },
            "exact_window_pixels": {
                "availability": "windows",
                "key_sequence": {
                    "capability": "guarded_key_sequence_v1",
                    "action_scope": "raw_input/key_sequence",
                    "delivery_mode": "foreground",
                    "requires_visible_execution_frame": true,
                    "max_steps": 64,
                },
                "cli_flag": "--pixels-only",
                "required_selectors": ["--pid", "--window-id"],
                "accessibility_provider_started": false,
                "activation_flag": "--activate",
                "activation_scope": "same_exact_pid_hwnd_session",
                "failure_details": "content_free_native_capture_proof",
                "whole_desktop_fallback": false,
                "observation_routes": [
                    "exact_window_wgc",
                    "redacted_desktop_crop",
                    "verified_visible_desktop_crop",
                ],
                "partial_occlusion": {
                    "observation": "exact_window_wgc_or_redacted_desktop_crop",
                    "possible_results": ["exact_window_wgc", "redacted_desktop_crop"],
                    "coordinate_input": "requires_unobscured_point",
                    "diagnostic_fields": ["desktop_proof_failure", "redacted_rectangles"],
                },
                "publication_fences": ["process_id", "window_handle", "bounds", "dpi", "capture_generation", "visibility", "occlusion"],
                "degraded_mode": "accessibility_timeout_degraded",
                "unavailable_mode": "accessibility_unavailable_degraded",
            },
            "browser_prepare_existing_profile": {
                "exact_window_required": true,
                "control_discovery": "native_topology",
                "localized_labels": "opaque",
                "renderer_controls_rejected": true,
                "state_confirmation": "native_tab_count_delta",
            },
            "browser_providers": {
                "default": "cdp",
                "selection_command": ["browser-extension", "plan"],
                "extension": {
                    "when": "cdp_unavailable_and_explicit_tab_pairing_required",
                    "management_commands": ["plan", "status", "install-native-host", "update"],
                    "host_status_method": "browser_extension_status",
                    "host_call_method": "browser_extension_call",
                    "host_pair_method": "browser_extension_pair",
                    "reload_method": "reload_extension",
                    "reload_capability": "extension_reload_v1",
                    "native_messaging_host": "com.dcc_mcp.dcc_cua",
                    "ordinary_install": "signed_browser_store_with_user_authorization",
                    "silent_sideload": false,
                    "pairing": "explicit_action_click_in_exact_tab",
                    "auto_pair_capability": "browser_extension_auto_pair_v1",
                    "resident_relay_capability": "browser_extension_resident_relay_v1",
                    "hidden_file_input_method": "set_input_files",
                    "file_upload_capability": "dom_set_input_files_v1",
                },
            },
        },
    });
    document["connection_lifetime"] = crate::lifetime_diagnostics::manifest_contract();
    document["action_grammar"] = dcc_cua_protocol::action_chunk::compact_action_grammar_schema();
    document["host"]["task_authorization"]["authorization_owner"] = json!("connected_agent_host");
    document["host"]["agent_host_workflows"] = json!({
        "available": exact_window_pixels_available,
        "platforms": ["windows"],
        "enabled_by_default": false,
        "configuration_owner": "trusted_agent_host_process_bootstrap",
        "required_environment": ["DCC_CUA_WORKFLOW_POLICY", "DCC_CUA_ENVIRONMENT_ID", "DCC_CUA_AGENT_HOST_SESSION_ID"],
        "start_selector": "workflow_recipe_id",
        "methods": ["workflow_status", "workflow_cancel", "workflow_rebind"],
        "exact_owned_process": true,
        "child_process_handoff": false,
        "uninstall_entry": "preconfigured_normal_uninstaller",
        "success_requires": ["allowed_exit_code", "independent_artifact_verification"],
        "human_boundary_method": "require_user_action",
        "human_boundary_reasons": ["two_factor", "captcha", "new_legal_terms", "system_permission", "credential_unavailable"],
        "unrestricted_bypass": false,
        "secrets_in_recipes": false,
    });
    document["host"]["task_authorization"]["ipc_can_mint_exact_retained_proposal"] = json!(true);
    if !exact_window_pixels_available {
        let runtime = document["runtime"]
            .as_object_mut()
            .expect("manifest runtime is an object");
        runtime.remove("exact_window_pixels");
        runtime.remove("native_capture_proof");
        runtime.remove("native_menu_dismiss");
    }
    document
}

/// Deliberately narrower than Windows native control and recording.
pub(crate) fn linux_exact_window_pixels() -> Value {
    json!({
        "availability":"linux_local_x11_non_composited",
        "cli_flag":"--pixels-only",
        "required_selectors":["--pid","--window-id"],
        "read_only_by_default":true,
        "input_available":true,
        "input_actions":["move","click","drag","key_sequence"],
        "key_sequence":{"capability":"guarded_key_sequence_v1","action_scope":"raw_input/key_sequence",
            "delivery_mode":"foreground","requires_visible_execution_frame":true,"max_steps":64},
        "activation_available":false,
        "recording_available":false,
        "accessibility_provider_started":false,
        "whole_desktop_fallback":false,
        "wayland_supported":false,
        "pixel_format":"rectangular_unobscured_24bit_truecolor",
        "identity_trust":"trusted_local_x11_server_and_same_user_clients",
        "publication_fences":["process_id","process_start_ticks","executable","window_lifecycle","bounds","visibility","occlusion","fresh_get_image"],
    })
}
