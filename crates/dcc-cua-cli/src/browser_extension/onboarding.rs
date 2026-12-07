use serde_json::{Value, json};

pub(crate) fn provider_plan(cdp_available: bool, native_host_registered: bool) -> Value {
    let (provider, reason, next_action) = if cdp_available {
        (
            "cdp",
            "CDP is available and remains the default browser provider",
            "reuse the current logical-task Host session; offer extension setup only when useful",
        )
    } else if native_host_registered {
        (
            "extension",
            "the exact native host identity is registered; installation and pairing remain unverified",
            "query browser_extension_status on the same task; use authorized browser_extension_pair if advertised, then verify the exact origin",
        )
    } else {
        (
            "extension",
            "the native host identity is not registered; this does not prove the extension is absent",
            "inspect installation, explain extension benefits, and reuse or obtain setup authorization before configuration",
        )
    };
    json!({"provider": provider, "reason": reason, "next_action": next_action})
}

pub(crate) fn setup_guidance(browser: &str, extension_id: &str) -> Value {
    json!({
        "schema": "dcc-cua.browser-extension-onboarding.v1",
        "read_only": true,
        "extension_installation": "unknown",
        "tab_pairing": "unknown",
        "benefits": [
            "Use the selected existing signed-in tab with exact-origin task scopes",
            "Read semantic page controls and perform supported DOM actions without enabling remote debugging",
            "Use supported DOM actions without foreground keyboard input; pairing may require foreground access",
            "Upload explicitly authorized files when dom_set_input_files_v1 is advertised"
        ],
        "authorization": {
            "owner": "connected_agent_host",
            "reuse_existing": true,
            "request_if_missing": "Explain the official extension, requested permissions, native bridge, exact-tab pairing, any foreground access, and the bounded smoke test; ask once for uncovered setup steps",
            "after_authorization": "complete supported setup and verification automatically without repeating approval for covered steps"
        },
        "steps": [
            {"stage": "task", "action": "discover the exact browser PID/HWND without observing its content, start an authorized setup task, and report provider/runtime/PID/HWND before any UI observation or input"},
            {"stage": "installation", "action": "verify the official signed store listing and exact extension ID; install through the authorized browser UI when absent", "missing_published_identity": "report the missing listing; do not invent an ID or silently sideload"},
            {"stage": "native_host", "command": ["dcc-cua", "browser-extension", "install-native-host", "--browser", browser, "--extension-id", extension_id], "authorization_required": true},
            {"stage": "pairing", "action": "bind exact PID/HWND and origin in one task; use browser_extension_pair only when advertised and granted; otherwise use a supported authorized native gesture or request the unavoidable browser-owned gesture"},
            {"stage": "verification", "action": "read browser_extension_status, verify the provider and pairing origin, then capture a fresh extension snapshot and perform only the authorized harmless smoke test"}
        ],
        "completion_requires": ["verified signed extension identity", "native host handshake", "exact task and origin binding", "fresh semantic snapshot", "authorized test result readback"],
        "human_boundaries": ["browser-enforced user gesture unavailable to the runtime", "account login or verification", "CAPTCHA or MFA", "enterprise policy refusal", "new permissions outside the approved setup"],
        "unpaired_is_not_global_browser_failure": true
    })
}
