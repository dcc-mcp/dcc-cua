//! Exact production capture and pre-publication paths, with no native OS calls.
use rstest::rstest;
use std::process::Command;

fn item<'a>(source: &'a str, marker: &str) -> &'a str {
    let start = source.find(marker).expect(marker);
    let brace = start + source[start..].find('{').unwrap();
    let mut depth = 0;
    for (offset, byte) in source[brace..].bytes().enumerate() {
        match byte {
            b'{' => depth += 1,
            b'}' => depth -= 1,
            _ => {}
        }
        if depth == 0 {
            return &source[start..=brace + offset];
        }
    }
    panic!("unterminated source item: {marker}");
}

#[rstest]
fn exact_source_first_capture_instance_boundary() {
    let pixel = include_str!("../src/runtime/pixel_observation.rs");
    let runtime = include_str!("../src/runtime/exact_capture.rs");
    let observation = include_str!("../src/runtime/session/observation.rs");
    let native = include_str!("../../dcc-cua-platform-windows/src/visible_capture.rs");
    let gates = include_str!("../src/runtime/session/gates.rs");
    let mut selected = String::new();
    for marker in [
        "pub(super) enum PixelObservationRoute",
        "pub(super) struct ExactWindowPixelGeometry",
        "pub(super) enum ExactWindowPixelCaptureMode",
        "pub(super) struct ExactWindowPixelInstanceIdentity",
        "pub(super) struct ExactWindowPixelPublicationFence",
    ] {
        selected.push_str("#[derive(Clone, Copy, Debug, PartialEq, Eq)]\n");
        selected.push_str(item(pixel, marker));
        selected.push('\n');
    }
    let contracts = include_str!("../src/contracts.rs");
    for marker in [
        "pub(crate) enum FramePurpose",
        "pub enum ComputerUseCaptureStage",
        "pub enum ComputerUseCaptureReason",
        "pub enum ComputerUseRootBoundsRole",
        "pub enum ComputerUseRootBoundsClass",
        "pub struct ComputerUseRootBoundsFailureDiagnostic",
        "pub enum ComputerUseNativeDpiContext",
        "pub enum ComputerUseDesktopTargetVerificationPhase",
        "pub enum ComputerUseDesktopHitClass",
        "pub enum ComputerUseDesktopRootOcclusionCheck",
        "pub struct ComputerUseDesktopTargetFailureDiagnostic",
        "pub struct ComputerUseCaptureDiagnostic",
    ] {
        selected.push_str("#[derive(Clone, Copy, Debug, PartialEq, Eq)]\n");
        selected.push_str(
            &item(contracts, marker)
                .lines()
                .filter(|line| !line.trim_start().starts_with("#[serde("))
                .collect::<Vec<_>>()
                .join("\n"),
        );
        selected.push('\n');
    }
    for marker in [
        "impl PixelObservationRoute",
        "impl From<dcc_cua_platform_windows::ExactWindowPixelInstanceEvidence>",
        "impl ExactWindowPixelCaptureMode",
        "pub(super) fn validate_exact_window_pixel_target_state",
        "pub(super) fn validate_redaction_fence",
        "fn validate_final_exact_window_pixel_instance",
        "pub(super) fn rect_contains(",
        "fn validate_exact_window_pixel_source",
        "pub(super) fn validate_exact_window_pixel_continuity",
        "pub(super) fn validate_final_exact_window_pixel_publication",
        "pub(super) fn validate_native_exact_window_pixel_evidence",
    ] {
        selected.push_str(item(pixel, marker));
        selected.push('\n');
    }
    selected.push_str(&item(runtime, "struct ExactWindowCapture").replace("pub(super) ", ""));
    selected.push_str(item(runtime, "impl ExactWindowCapture {"));
    for marker in [
        "fn exact_capture_diagnostic(",
        "fn map_visible_capture_error(",
        "fn map_visible_capture_diagnostic(",
        "pub(crate) fn map_root_bounds_failure(",
        "fn map_root_bounds_class(",
        "pub(crate) fn map_desktop_target_failure(",
        "fn map_capture_identity_error(",
    ] {
        selected.push_str(
            &item(runtime, marker)
                .replace("super::map_root_bounds_failure", "map_root_bounds_failure")
                .replace(
                    "super::map_desktop_target_failure",
                    "map_desktop_target_failure",
                ),
        );
        selected.push('\n');
    }
    for marker in [
        "pub(crate) struct VerifiedVisibleBgraFrame",
        "pub(crate) fn next_exact_capture_generation(",
        "pub(crate) fn live_native_evidence(",
        "fn validate_live_final_native_state(",
        "pub(crate) fn validate_live_native_evidence(",
        "pub(crate) fn validate_exact_bgra_dimensions(",
        "pub(crate) fn capture_verified_visible_bgra(",
    ] {
        selected.push_str(item(runtime, marker));
        selected.push('\n');
    }
    selected.push_str(item(runtime, "async fn capture_exact_window("));
    selected.push_str(item(
        runtime,
        "async fn capture_exact_window_with_diagnostics(",
    ));
    selected.push_str(item(
        gates,
        "pub(crate) async fn gated_exact_window_observation",
    ));
    let mut native_types = String::new();
    let print_window = include_str!("../../dcc-cua-platform-windows/src/print_window.rs");
    native_types.push_str(item(print_window, "pub struct PrintWindowCapture {"));
    let provenance = include_str!("../../dcc-cua-showcase/src/provenance.rs");
    let frame_source = item(provenance, "pub enum NativeFrameSource");
    selected.push_str(&format!(
        "mod dcc_cua_showcase {{ #[derive(Clone,Copy,Debug,PartialEq,Eq)] {frame_source} }}"
    ));
    for marker in [
        "pub struct ExactWindowPixelInstanceEvidence",
        "pub struct ExactWindowPixelEvidence",
        "pub enum VisibleWindowCaptureReason",
        "pub enum RootBoundsRole",
        "pub enum RootBoundsClass",
        "pub struct RootBoundsFailureDiagnostic",
        "pub enum NativeDpiContext",
        "pub enum DesktopTargetVerificationPhase",
        "pub enum DesktopHitClass",
        "pub enum DesktopRootOcclusionCheck",
        "pub struct DesktopTargetFailureDiagnostic",
        "pub struct VisibleWindowCaptureDiagnostic",
    ] {
        native_types.push_str("#[derive(Clone, Copy, Debug, PartialEq, Eq)]\n");
        native_types.push_str(
            &item(native, marker)
                .lines()
                .filter(|line| !line.trim_start().starts_with("#[serde("))
                .collect::<Vec<_>>()
                .join("\n"),
        );
    }
    native_types.push_str(item(native, "pub struct VisibleWindowCaptureError"));
    let state = include_str!("../../dcc-cua-platform-windows/src/exact_window_state.rs");
    native_types.push_str("\n#[derive(Clone, Copy, Debug, PartialEq, Eq)]\n");
    native_types.push_str(item(state, "pub struct ExactWindowNativeState"));
    // Compile the actual shared geometry algorithm too. Only serialization and
    // derive macros are omitted from this standalone, dependency-free harness.
    let geometry = include_str!("../../dcc-cua-platform-windows/src/capture_geometry.rs");
    native_types.push_str(
        geometry
            .lines()
            .find(|line| line.starts_with("pub(crate) const MAX_WGC_FRAME_PIXELS"))
            .unwrap(),
    );
    for marker in [
        "pub struct NativeWindowGeometry",
        "pub struct WgcFrameGeometry",
        "pub enum WgcSourceOrigin",
        "pub struct ResolvedWgcGeometry",
        "pub enum WgcGeometryError",
    ] {
        native_types.push_str("\n#[derive(Clone, Copy, Debug, PartialEq, Eq)]\n");
        native_types.push_str(
            &item(geometry, marker)
                .lines()
                .filter(|line| !line.trim_start().starts_with("#[error("))
                .collect::<Vec<_>>()
                .join("\n"),
        );
    }
    for marker in [
        "pub fn validate_wgc_frame_geometry",
        "fn valid_rectangle",
        "pub fn validate_native_window_geometry",
        "pub fn resolve_exact_wgc_geometry",
    ] {
        native_types.push('\n');
        native_types.push_str(item(geometry, marker));
    }
    let mut methods = item(
        observation,
        "pub(crate) fn finish_observation_sensitive_attempt",
    )
    .to_owned();
    // Retain each real method through every native capture/final fence. Only
    // the successful serialization tail becomes a counted publication sink.
    methods.push_str(item(observation, "async fn capture_window_pixels("));
    methods.push_str(item(observation, "async fn acquire_exact_pixel_pair("));
    for (marker, tail) in [
        (
            "async fn capture_window_pixels_with_diagnostics(",
            "        let (width, height) = png_dimensions",
        ),
        (
            "async fn capture_window_visually(",
            "        let data = final_capture.data;",
        ),
    ] {
        let method = item(observation, marker);
        methods.push_str(method.split_once(tail).expect("publication boundary").0);
        methods.push_str("self.publications += 1; Ok(final_capture) }\n");
    }
    let model = include_str!("../src/runtime/session/tests/pixel_capture_native.rs")
        .replace("use rstest::rstest;", "")
        .replace("#[rstest]", "#[test]");
    let source = format!(
        "#![allow(dead_code, unused_variables)]\nuse actual::{{capture_diagnostics, FramePurpose, ComputerUseRootBoundsRole, ComputerUseRootBoundsClass, ComputerUseRootBoundsFailureDiagnostic, ComputerUseNativeDpiContext, ComputerUseDesktopTargetVerificationPhase, ComputerUseDesktopHitClass, ComputerUseDesktopRootOcclusionCheck, ComputerUseDesktopTargetFailureDiagnostic}};\nfn with_current_task_trusted_buddy_overlay_pid<F, R>(f: F) -> R where F: FnOnce() -> R {{ f() }}\nfn spawn_blocking_with_trusted_buddy_pid<T>(operation: impl FnOnce() -> T) -> std::future::Ready<Result<T, String>> {{ std::future::ready(Ok(operation())) }}\nmod actual {{ {model}\n{selected}\nimpl ComputerUseSession {{ {methods} }}\nmod dcc_cua_platform_windows {{ use super::*; {native_types} NATIVE_BOUNDARY }} }}"
    ).replace("NATIVE_BOUNDARY", include_str!("../src/runtime/session/tests/pixel_capture_os.rs"))
        .replace("use rstest::rstest;", "")
        .replace("#[cfg(windows)]", "");
    run_boundary(&source);
}

#[rstest]
fn exact_source_semantic_snapshot_routing() {
    let observation = include_str!("../src/runtime/session/observation.rs");
    let method = item(observation, "pub async fn screenshot_with_bounds(");
    // Keep the production dispatch prefix, including all gates. Only the
    // upstream semantic provider becomes a counted, exact-target sink.
    let prefix = method
        .split_once("        let result = gated_exact_window_observation(")
        .expect("semantic provider boundary")
        .0;
    let pixel = include_str!("../src/runtime/pixel_observation.rs");
    let route = item(pixel, "pub(super) enum PixelObservationRoute");
    let model = include_str!("../src/runtime/session/tests/semantic_snapshot_routing.rs")
        .replace("use rstest::rstest;", "")
        .replace("#[rstest]", "#[test]");
    let pixels = item(observation, "pub async fn screenshot_pixels_only(");
    let diagnostic_pixels = item(
        observation,
        "pub async fn screenshot_pixels_only_with_diagnostics(",
    );
    let timed_pixels = item(observation, "pub async fn screenshot_pixels_only_timed(");
    let source = format!(
        "#![allow(dead_code, unused_variables)]\nmod actual {{ {model}\n#[derive(Clone, Copy, Debug, PartialEq, Eq)]\n{route}\nimpl ComputerUseSession {{ {pixels} {diagnostic_pixels} {timed_pixels} {prefix} self.semantic_snapshot(&target, max_elements, max_depth) }} }} }}"
    )
    // This model exercises Windows UIA routing on every test host. Keep
    // the independent Unix route excluded just as it is on Windows.
    .replace("#[cfg(windows)]", "")
    .replace("#[cfg(any(target_os = \"linux\", target_os = \"macos\"))]", "#[cfg(any())]")
    .replace("#[cfg(target_os = \"linux\")]", "#[cfg(any())]");
    run_boundary(&source);
}

fn run_boundary(source: &str) {
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let directory = std::env::temp_dir().join(format!(
        "dcc-cua-pixel-boundary-{}-{nonce}",
        std::process::id()
    ));
    std::fs::create_dir(&directory).unwrap();
    let input = directory.join("boundary.rs");
    let binary = directory.join(if cfg!(windows) {
        "boundary.exe"
    } else {
        "boundary"
    });
    let timer = include_str!("../src/pixel_timing.rs");
    std::fs::write(
        &input,
        format!("{source}\nmod pixel_timing {{\n{timer}\n}}"),
    )
    .unwrap();
    println!("preserved exact-source harness: {}", input.display());
    let compile = Command::new("rustc")
        .args(["--edition=2024", "--test"])
        .arg(input)
        .arg("-o")
        .arg(&binary)
        .output()
        .unwrap();
    assert!(
        compile.status.success(),
        "{}",
        String::from_utf8_lossy(&compile.stderr)
    );
    let run = Command::new(binary)
        .args(["--test-threads=1", "--nocapture"])
        .output()
        .unwrap();
    println!("{}", String::from_utf8_lossy(&run.stdout));
    assert!(
        run.status.success(),
        "{}",
        String::from_utf8_lossy(&run.stderr)
    );
}
