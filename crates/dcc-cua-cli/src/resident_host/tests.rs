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
    let tiers = guidance["recommended_tiers"].as_array().unwrap();
    let position = |route: &str| {
        tiers
            .iter()
            .position(|tier| tier["route"] == route)
            .unwrap()
    };
    let private = position("private_x11_window");
    assert!(position("windows_uia_background_and_wgc") < private);
    assert!(private < position("foreground_physical_input"));
    assert_eq!(tiers[private]["steals_mouse"], false);
    assert_eq!(
        tiers[position("deterministic_task_script")]["steals_mouse"],
        true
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
    assert_eq!(
        guidance["recording_and_sandbox_guidance"]["sandboxed_environment_detected"],
        true
    );
}

#[rstest]
fn execution_guidance_surfaces_sandbox_reasons_and_native_desktop_recording_advice() {
    let guidance = build_execution_guidance(&json!({
        "ready": true,
        "routes": { "visual": { "ready": true }, "semantic": { "ready": true } },
        "checks": {
            "interactive_desktop": {
                "success": true,
                "sandboxed": true,
                "sandbox_reasons": ["docker_container", "missing_display"]
            }
        }
    }));
    assert_eq!(guidance["mode"], "interactive_ready");
    let rec = &guidance["recording_and_sandbox_guidance"];
    assert_eq!(rec["sandboxed_environment_detected"], true);
    assert_eq!(rec["native_unlocked_desktop_recommended"], true);
    assert_eq!(
        rec["sandbox_reasons"],
        json!(["docker_container", "missing_display"])
    );
    let summary = rec["summary"].as_str().expect("recording summary");
    assert!(summary.contains("native unlocked desktop session"));
    assert!(summary.contains("higher framerate"));
    assert!(summary.contains("visual fidelity"));
}
