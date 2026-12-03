use rstest::rstest;
use serde_json::json;

use super::build_execution_guidance;

#[rstest]
fn execution_guidance_classifies_interactive_ready_session() {
    let guidance = build_execution_guidance(&json!({
        "ready": true,
        "routes": { "visual": { "ready": true }, "semantic": { "ready": true } },
        "checks": { "execution_context": { "data": { "thread_desktop": { "name": "Default", "receives_input": true } } } }
    }));
    assert_eq!(guidance["mode"], "interactive_ready");
    assert_eq!(guidance["non_mouse_stealing_preferred"], true);
    assert_eq!(
        guidance["recommended_tiers"].as_array().map(Vec::len),
        Some(5)
    );
}

#[rstest]
fn execution_guidance_classifies_resident_host_ready_session() {
    let guidance = build_execution_guidance(&json!({
        "ready": true,
        "route_selected": "resident_host",
        "resident_host": { "reachable": true, "ready": true },
        "checks": { "execution_context": { "data": { "thread_desktop": { "name": "exebox-1", "receives_input": false } } } }
    }));
    assert_eq!(guidance["mode"], "resident_host_ready");
}

#[rstest]
fn execution_guidance_classifies_locked_or_non_interactive_session() {
    let guidance = build_execution_guidance(&json!({
        "ready": false,
        "routes": { "visual": { "ready": false }, "semantic": { "ready": false } },
        "resident_host": { "reachable": false },
        "checks": { "execution_context": { "data": { "thread_desktop": { "name": "Winlogon", "receives_input": false } } } }
    }));
    assert_eq!(guidance["mode"], "locked_or_non_interactive");
}
