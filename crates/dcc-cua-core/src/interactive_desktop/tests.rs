use rstest::rstest;

use super::{
    NonWindowsEnvironmentProbe, NonWindowsPlatform, platform_managed_diagnostic_from_probe,
    require_desktop_observation_from, require_exact_window_observation_from,
    require_input_available_from,
};

#[rstest]
fn macos_clean_desktop_probe_is_not_sandboxed_and_preserves_schema() {
    let probe = NonWindowsEnvironmentProbe::default();
    let report = platform_managed_diagnostic_from_probe(NonWindowsPlatform::MacOs, &probe);
    assert_eq!(report["success"], true);
    assert_eq!(report["code"], "interactive_desktop_platform_managed");
    assert_eq!(report["observation_ready"], true);
    assert_eq!(report["input_ready"], true);
    assert_eq!(report["input_surface_ready"], true);
    assert_eq!(report["sandboxed"], false);
    assert_eq!(report["sandbox_reasons"], serde_json::json!([]));
    assert!(require_desktop_observation_from(&report).is_ok());
    assert!(require_exact_window_observation_from(&report).is_ok());
    assert!(require_input_available_from(&report).is_ok());
}

#[rstest]
fn macos_probe_detects_app_sandbox_ssh_ci_and_codex_sandbox() {
    let probe = NonWindowsEnvironmentProbe {
        app_sandbox_container_id: true,
        ssh_session: true,
        ci: true,
        codex_sandbox: true,
        ..Default::default()
    };
    let report = platform_managed_diagnostic_from_probe(NonWindowsPlatform::MacOs, &probe);
    assert_eq!(report["success"], true);
    assert_eq!(report["code"], "interactive_desktop_platform_managed");
    assert_eq!(report["sandboxed"], true);
    assert_eq!(
        report["sandbox_reasons"],
        serde_json::json!([
            "app_sandbox_container",
            "ssh_session",
            "ci",
            "codex_sandbox"
        ])
    );
    assert!(
        report["message"]
            .as_str()
            .unwrap()
            .contains("native unlocked desktop session")
    );
}

#[rstest]
fn linux_probe_detects_docker_container_codex_and_display_states() {
    let clean_x11 = NonWindowsEnvironmentProbe {
        has_display: true,
        ..Default::default()
    };
    let report = platform_managed_diagnostic_from_probe(NonWindowsPlatform::Linux, &clean_x11);
    assert_eq!(report["sandboxed"], false);
    assert_eq!(report["sandbox_reasons"], serde_json::json!([]));

    let wayland_only = NonWindowsEnvironmentProbe {
        has_wayland_display: true,
        ..Default::default()
    };
    let report = platform_managed_diagnostic_from_probe(NonWindowsPlatform::Linux, &wayland_only);
    assert_eq!(report["sandboxed"], true);
    assert_eq!(
        report["sandbox_reasons"],
        serde_json::json!(["wayland_without_x11_display"])
    );

    let headless_docker = NonWindowsEnvironmentProbe {
        dockerenv_exists: true,
        container_env: true,
        codex_sandbox: true,
        ..Default::default()
    };
    let report =
        platform_managed_diagnostic_from_probe(NonWindowsPlatform::Linux, &headless_docker);
    assert_eq!(report["sandboxed"], true);
    assert_eq!(
        report["sandbox_reasons"],
        serde_json::json!([
            "docker_container",
            "container_env",
            "codex_sandbox",
            "missing_display"
        ])
    );
    // Backwards-compatible portable input contract remains intact.
    assert!(require_input_available_from(&report).is_ok());

    let other_ci = NonWindowsEnvironmentProbe {
        ci: true,
        codex_sandbox: true,
        ..Default::default()
    };
    let report = platform_managed_diagnostic_from_probe(NonWindowsPlatform::Other, &other_ci);
    assert_eq!(report["sandboxed"], true);
    assert_eq!(
        report["sandbox_reasons"],
        serde_json::json!(["ci", "codex_sandbox"])
    );
}
