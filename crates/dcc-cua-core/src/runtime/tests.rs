use super::*;
mod discovery_reuse;
use cua_driver_sdk::remote::{
    DRIVER_ENVELOPE_VERSION, DriverChannelCapabilities, DriverEnvelopeChannel,
    DriverRequestEnvelope, DriverResponseEnvelope,
};
use cua_driver_sdk::{CuaDriver, TrustedSessionOptions};
use rstest::rstest;
use std::sync::{Arc, Mutex};

#[derive(Clone, Default)]
struct OwnedBrowserRemoteChannel {
    calls: Arc<Mutex<Vec<(String, Value)>>>,
    prepare_result: Option<Value>,
    browser_state: Option<Value>,
    browser_state_delay: Duration,
    end_session_result: Option<Value>,
    end_session_tool_error: bool,
}

#[async_trait::async_trait]
impl DriverEnvelopeChannel for OwnedBrowserRemoteChannel {
    async fn negotiate(&self) -> Result<DriverChannelCapabilities, String> {
        Ok(DriverChannelCapabilities {
            minimum_envelope_version: DRIVER_ENVELOPE_VERSION,
            maximum_envelope_version: DRIVER_ENVELOPE_VERSION,
            supports_cancellation: true,
        })
    }

    async fn exchange(
        &self,
        request: DriverRequestEnvelope,
    ) -> Result<DriverResponseEnvelope, String> {
        let name = request.name.clone().unwrap_or_default();
        let arguments = request.arguments.clone().unwrap_or_else(|| json!({}));
        self.calls
            .lock()
            .expect("record owned-browser request")
            .push((name.clone(), arguments.clone()));
        let structured = match name.as_str() {
            "browser_prepare" => self.prepare_result.clone().unwrap_or_else(|| {
                json!({
                    "status": "ok",
                    "action": "launched_isolated_browser",
                    "prepared_pid": 9081,
                    "side_effects": {"launched_browser": true, "created_profile": true}
                })
            }),
            "list_windows" => json!({
                "windows": [{
                    "pid": 9081,
                    "window_id": 771,
                    "title": "Task browser",
                    "app_name": "chrome.exe",
                    "bounds": {"x": 0, "y": 0, "width": 1200, "height": 800},
                    "is_foreground": false,
                    "minimized": false,
                    "is_on_screen": true
                }]
            }),
            "get_browser_state" => {
                tokio::time::sleep(self.browser_state_delay).await;
                self.browser_state.clone().unwrap_or_else(|| {
                    json!({
                        "binding_quality": "exact",
                        "mutation_allowed": true,
                        "target_id": "owned-target-1",
                        "tabs": [{"tab_id": "tab-1", "active": true}]
                    })
                })
            }
            "end_session" => self
                .end_session_result
                .clone()
                .unwrap_or_else(|| json!({"session": arguments["session"], "active":false})),
            _ => json!({"success": true}),
        };
        Ok(DriverResponseEnvelope {
            envelope_version: DRIVER_ENVELOPE_VERSION,
            request_id: request.request_id,
            ok: true,
            result: Some(json!({
                "content": [{"type": "text", "text": "ok"}],
                "structuredContent": structured,
                "isError": name == "end_session" && self.end_session_tool_error
            })),
            error: None,
            error_code: None,
            completion_known: true,
        })
    }

    async fn bind_session(
        &self,
        _options: TrustedSessionOptions,
    ) -> Result<Arc<dyn DriverEnvelopeChannel>, String> {
        Ok(Arc::new(self.clone()))
    }

    async fn close(&self) -> Result<(), String> {
        Ok(())
    }

    async fn cancel(&self, _request_id: &str) -> Result<(), String> {
        Ok(())
    }

    fn authenticated_principal(&self) -> &str {
        "owned-browser-test"
    }

    fn connection_generation(&self) -> &str {
        "owned-browser-generation"
    }
}

#[rstest]
#[tokio::test]
async fn owned_browser_bootstrap_derives_exact_identity_without_caller_nominated_fields() {
    let channel = OwnedBrowserRemoteChannel::default();
    let calls = Arc::clone(&channel.calls);
    let raw = CuaDriver::connect_remote(Arc::new(channel)).expect("remote CUA driver");
    let driver = ComputerUseDriver::from_driver((raw, false));

    let binding = launch_owned_browser_target(
        &driver,
        ComputerUseOwnedBrowserLaunchSpec {
            browser: ComputerUseOwnedBrowserFamily::Chromium,
            profile: ComputerUseOwnedBrowserProfile::IsolatedNew,
        },
        "owned-session",
        "Agent controls task browser",
    )
    .await
    .unwrap();

    assert_eq!(binding.process_id, 9081);
    assert_eq!(binding.window_handle, 771);
    assert_eq!(binding.target_id, "owned-target-1");
    let calls = calls.lock().unwrap();
    assert_eq!(
        calls
            .iter()
            .map(|(name, _)| name.as_str())
            .collect::<Vec<_>>(),
        [
            "start_session",
            "browser_prepare",
            "list_windows",
            "get_browser_state"
        ]
    );
    let prepare = &calls[1].1;
    assert_eq!(prepare["allow_launch"], true);
    assert_eq!(prepare["profile"]["mode"], "isolated_new");
    for forbidden in [
        "pid",
        "window_id",
        "executable",
        "profile_path",
        "cdp_endpoint",
    ] {
        assert!(prepare.get(forbidden).is_none());
    }
}

#[rstest]
#[tokio::test(start_paused = true)]
async fn owned_browser_bootstrap_allows_the_existing_bounded_native_reconnect() {
    let channel = OwnedBrowserRemoteChannel {
        browser_state_delay: Duration::from_secs(33),
        ..Default::default()
    };
    let calls = Arc::clone(&channel.calls);
    let driver = ComputerUseDriver::from_driver((
        CuaDriver::connect_remote(Arc::new(channel)).unwrap(),
        false,
    ));
    let binding = launch_owned_browser_target(
        &driver,
        ComputerUseOwnedBrowserLaunchSpec {
            browser: ComputerUseOwnedBrowserFamily::Chromium,
            profile: ComputerUseOwnedBrowserProfile::IsolatedNew,
        },
        "owned-session",
        "Agent controls task browser",
    )
    .await
    .expect("a valid 33-second native proof must finish without cancellation");
    assert_eq!(binding.process_id, 9081);
    assert_eq!(
        calls
            .lock()
            .unwrap()
            .iter()
            .filter(|(name, _)| name == "get_browser_state")
            .count(),
        1
    );
}

#[rstest]
#[tokio::test(start_paused = true)]
async fn owned_browser_state_timeout_is_not_silently_retried() {
    let channel = OwnedBrowserRemoteChannel {
        browser_state_delay: Duration::from_secs(61),
        ..Default::default()
    };
    let calls = Arc::clone(&channel.calls);
    let driver = ComputerUseDriver::from_driver((
        CuaDriver::connect_remote(Arc::new(channel)).unwrap(),
        false,
    ));
    let error = launch_owned_browser_target(
        &driver,
        ComputerUseOwnedBrowserLaunchSpec {
            browser: ComputerUseOwnedBrowserFamily::Chromium,
            profile: ComputerUseOwnedBrowserProfile::IsolatedNew,
        },
        "owned-session",
        "Agent controls task browser",
    )
    .await
    .err()
    .expect("the total browser evidence budget must remain bounded");
    assert_eq!(error.details.unwrap().timed_out, Some(true));
    assert_eq!(
        calls
            .lock()
            .unwrap()
            .iter()
            .filter(|(name, _)| name == "get_browser_state")
            .count(),
        1
    );
}

#[rstest]
#[case(json!({}), "binding_not_exact")]
#[case(json!({"binding_quality":"approximate"}), "binding_not_exact")]
#[case(json!({"binding_quality":"exact","mutation_allowed":false}), "mutation_not_allowed")]
#[case(json!({"binding_quality":"exact","mutation_allowed":true,"target_id":" "}), "target_id_missing")]
#[case(json!({"binding_quality":"exact","mutation_allowed":true,"target_id":"t","tabs":[]}), "active_tab_not_unique")]
#[case(json!({"binding_quality":"exact","mutation_allowed":true,"target_id":"t","tabs":[{"active":true},{"active":true}]}), "active_tab_not_unique")]
#[case(json!({"status":"refused","refusal":{"code":"browser_consent_required"}}), "browser_consent_required")]
#[case(json!({"status":"refused","refusal":{"code":"PRIVATE_UNTRUSTED_VALUE"}}), "browser_state_refused")]
fn owned_browser_binding_rejects_incomplete_evidence_with_closed_reasons(
    #[case] state: Value,
    #[case] expected: &str,
) {
    assert_eq!(owned_browser_binding_failure(&state), Some(expected));
}

#[rstest]
#[case(None, false, true)]
#[case(None, true, false)]
#[case(Some(json!({"session":"owned-session", "active":true})), false, false)]
#[case(Some(json!({"session":"another-session", "active":false})), false, false)]
#[case(Some(json!({"status":"refused", "refusal":{"code":"PRIVATE"}})), false, false)]
#[case(Some(json!({"success":true})), false, false)]
#[tokio::test]
async fn owned_browser_start_failure_reports_only_exact_session_cleanup_acknowledgement(
    #[case] end_session_result: Option<Value>,
    #[case] end_session_tool_error: bool,
    #[case] expected: bool,
) {
    let channel = OwnedBrowserRemoteChannel {
        prepare_result: Some(
            json!({"status":"refused", "refusal":{"code":"browser_consent_required"}}),
        ),
        end_session_result,
        end_session_tool_error,
        ..Default::default()
    };
    let calls = Arc::clone(&channel.calls);
    let driver = ComputerUseDriver::from_driver((
        CuaDriver::connect_remote(Arc::new(channel)).unwrap(),
        false,
    ));
    let error = driver
        .owned_browser_session_with_agent(
            ComputerUseOwnedBrowserLaunchSpec {
                browser: ComputerUseOwnedBrowserFamily::Chromium,
                profile: ComputerUseOwnedBrowserProfile::IsolatedNew,
            },
            "Task browser",
            "Agent",
            "owned-session",
            &ComputerUseSessionStartRequest::default(),
        )
        .await
        .expect_err("refused startup must fail");
    assert_eq!(error.code, ComputerUseErrorCode::BrowserRefused);
    assert_eq!(
        error.details.unwrap().startup_cleanup_confirmed,
        Some(expected)
    );
    assert_eq!(
        calls
            .lock()
            .unwrap()
            .iter()
            .filter(|(name, _)| name == "end_session")
            .count(),
        1
    );
}

#[rstest]
#[case("browser_consent_required")]
#[case("browser_binding_ambiguous")]
#[case("browser_wrong_target_refused")]
#[tokio::test(start_paused = true)]
async fn owned_browser_state_refusal_preserves_reason_without_retry_or_private_content(
    #[case] code: &str,
) {
    let channel = OwnedBrowserRemoteChannel {
        browser_state: Some(json!({"status":"refused", "refusal":{
            "code":code, "message":"PRIVATE_PROFILE_PATH"
        }})),
        ..Default::default()
    };
    let calls = Arc::clone(&channel.calls);
    let driver = ComputerUseDriver::from_driver((
        CuaDriver::connect_remote(Arc::new(channel)).unwrap(),
        false,
    ));
    let error = launch_owned_browser_target(
        &driver,
        ComputerUseOwnedBrowserLaunchSpec {
            browser: ComputerUseOwnedBrowserFamily::Chromium,
            profile: ComputerUseOwnedBrowserProfile::IsolatedNew,
        },
        "owned-session",
        "Agent controls task browser",
    )
    .await
    .err()
    .expect("a refusal cannot bind the browser");
    assert_eq!(error.code, ComputerUseErrorCode::BrowserRefused);
    assert_eq!(error.message, code);
    assert_eq!(
        calls
            .lock()
            .unwrap()
            .iter()
            .filter(|(name, _)| name == "get_browser_state")
            .count(),
        1
    );
}

#[rstest]
#[tokio::test]
async fn owned_browser_bootstrap_preserves_safe_refusal_reason_and_never_binds() {
    let channel = OwnedBrowserRemoteChannel {
        prepare_result: Some(json!({
            "status": "refused",
            "refusal": {
                "code": "browser_consent_required",
                "message": "private profile path must not be exposed",
                "detail": {"profile_path": "private-path", "endpoint": "private-endpoint"}
            }
        })),
        ..Default::default()
    };
    let calls = Arc::clone(&channel.calls);
    let raw = CuaDriver::connect_remote(Arc::new(channel)).expect("remote CUA driver");
    let driver = ComputerUseDriver::from_driver((raw, false));

    let error = launch_owned_browser_target(
        &driver,
        ComputerUseOwnedBrowserLaunchSpec {
            browser: ComputerUseOwnedBrowserFamily::Chromium,
            profile: ComputerUseOwnedBrowserProfile::IsolatedNew,
        },
        "owned-session",
        "Agent controls task browser",
    )
    .await
    .err()
    .expect("refused preparation cannot bind");

    assert_eq!(error.code, ComputerUseErrorCode::BrowserRefused);
    assert!(error.message.contains("browser_consent_required"));
    assert!(!error.message.contains("private"));
    assert_eq!(
        calls
            .lock()
            .unwrap()
            .iter()
            .map(|(name, _)| name.as_str())
            .collect::<Vec<_>>(),
        ["start_session", "browser_prepare"]
    );
}

fn successful_owned_browser_prepare() -> Value {
    json!({
        "status": "ok",
        "action": "launched_isolated_browser",
        "prepared_pid": 9081,
        "side_effects": {"launched_browser": true, "created_profile": true}
    })
}

#[rstest]
#[case("/status", json!("refused"))]
#[case("/action", json!("attached_existing_profile"))]
#[case("/side_effects/launched_browser", json!(false))]
#[case("/side_effects/created_profile", json!(false))]
#[case("/side_effects/created_profile", json!("true"))]
#[case("/side_effects/created_profile", Value::Null)]
fn owned_browser_prepare_rejects_invalid_ownership_evidence(
    #[case] path: &str,
    #[case] value: Value,
) {
    let mut prepared = successful_owned_browser_prepare();
    *prepared.pointer_mut(path).unwrap() = value;
    let error = owned_browser_prepare_pid(&prepared).expect_err("ownership must be proven");
    assert_eq!(error.code, ComputerUseErrorCode::BrowserRefused);
    assert!(error.message.contains(path));
}

#[rstest]
#[case(Value::Null)]
#[case(json!(0))]
#[case(json!(-1))]
#[case(json!(u64::from(u32::MAX) + 1))]
#[case(json!("9081"))]
fn owned_browser_prepare_rejects_invalid_pid(#[case] pid: Value) {
    let mut prepared = successful_owned_browser_prepare();
    prepared["prepared_pid"] = pid;
    assert_eq!(
        owned_browser_prepare_pid(&prepared).unwrap_err().code,
        ComputerUseErrorCode::BackendUnavailable
    );
}

#[rstest]
fn owned_browser_prepare_diagnostics_do_not_copy_untrusted_fields() {
    let error = owned_browser_prepare_pid(&json!({
        "status": "private-path",
        "refusal": {"code": "private-endpoint", "message": "private-message"}
    }))
    .unwrap_err();
    assert!(error.message.contains("/status=unexpected_value"));
    assert!(error.message.contains("/action=missing"));
    assert!(error.message.contains("unrecognized_refusal"));
    assert!(!error.message.contains("private"));
}

#[rstest]
fn owned_browser_prepare_route_refusal_explains_protected_installation_requirement() {
    let error = owned_browser_prepare_pid(&json!({
        "status": "refused",
        "refusal": {"code": "browser_route_unavailable"}
    }))
    .unwrap_err();
    assert!(error.message.contains("browser_route_unavailable"));
    assert_eq!(
        error.message.contains("standard-user runtime"),
        cfg!(windows)
    );
    assert_eq!(
        error.message.contains("If the runtime is elevated"),
        cfg!(windows)
    );
}

fn active_desktop_session() -> ComputerUseDesktopSession {
    let mut session = ComputerUseDesktopSession::new(
        ComputerUseDriver::create().expect("test driver"),
        "Agent".into(),
        "desktop-test".into(),
    )
    .expect("desktop session");
    session.active = true;
    session
}

fn desktop_click(observation_id: Option<&str>) -> ComputerUseAction {
    ComputerUseAction {
        action: "click".into(),
        x: Some(10.0),
        y: Some(20.0),
        observation_id: observation_id.map(str::to_owned),
        ..Default::default()
    }
}

#[rstest]
#[tokio::test]
async fn desktop_action_without_any_snapshot_is_rejected() {
    let mut session = active_desktop_session();

    let error = session
        .perform_action(&desktop_click(None))
        .await
        .unwrap_err();

    assert_eq!(error.code, ComputerUseErrorCode::StaleObservation);
}

#[rstest]
#[tokio::test]
async fn desktop_action_cannot_reuse_an_observation_after_it_is_consumed() {
    let mut session = active_desktop_session();
    session.latest_observation_id = None;

    let error = session
        .perform_action(&desktop_click(Some("consumed-observation")))
        .await
        .unwrap_err();

    assert_eq!(error.code, ComputerUseErrorCode::StaleObservation);
}

#[cfg(windows)]
#[rstest]
fn live_frame_final_publication_rejects_post_encoding_native_drift() {
    use dcc_cua_showcase::{NativeFrameInstance, NativeFrameProvenance, NativeFrameSource};
    let proof = NativeFrameProvenance {
        source: NativeFrameSource::VerifiedVisible,
        process_id: 42,
        window_handle: 500,
        native_instance: NativeFrameInstance {
            process_creation_time_100ns: 1000,
            window_thread_id: 8,
            window_class_hash: 90,
            owner_window_handle: 0,
        },
        native_window_bounds: [-100, 20, 100, 90],
        native_visible_bounds: [-98, 21, 96, 86],
        source_rect: [-98, 21, 96, 86],
        window_dpi: 144,
        capture_generation: 5,
        stream_id: 7,
        wgc_geometry: None,
        wgc_timing: None,
        capture_preparation: None,
    };
    let target = WindowTarget {
        pid: 42,
        window_id: 500,
        title: "fixture".into(),
        app_name: "fixture.exe".into(),
        bounds: proof.native_window_bounds,
        is_on_screen: true,
        is_minimized: false,
        z_index: None,
        is_foreground: true,
    };
    let evidence = dcc_cua_platform_windows::ExactWindowPixelEvidence {
        process_id: 42,
        window_handle: 500,
        bounds: proof.native_window_bounds,
        visible_bounds: proof.source_rect,
        dpi: 144,
        visible: true,
        minimized: false,
        unobscured: true,
        visibility_failure: None,
        instance: dcc_cua_platform_windows::ExactWindowPixelInstanceEvidence {
            process_creation_time_100ns: 1000,
            window_thread_id: 8,
            window_class_hash: 90,
            owner_window_handle: 0,
        },
    };
    let publication = validate_live_frame_provenance(&proof, &target, &evidence).unwrap();
    let mut projected = json!({});
    publication.attach_to(&mut projected);
    assert_eq!(
        projected["native_visible_bounds"],
        json!(proof.native_visible_bounds)
    );
    assert_eq!(projected["capture_mode"], "visible_desktop_crop");
    assert_eq!(projected["visibility"]["desktop_unobscured"], true);
    assert_eq!(projected["visibility"]["redacted_rectangles"], json!([]));
    assert!(projected["wgc_geometry"].is_null());
    let mut wrong_crop = proof.clone();
    wrong_crop.source_rect[0] += 1;
    assert!(validate_live_frame_provenance(&wrong_crop, &target, &evidence).is_err());
    for mutation in 0..8 {
        let mut changed = evidence;
        match mutation {
            0 => changed.instance.process_creation_time_100ns += 1,
            1 => changed.bounds[0] += 1,
            2 => changed.visible_bounds[2] -= 1,
            3 => changed.dpi += 1,
            4 => changed.visible = false,
            5 => changed.minimized = true,
            6 => changed.unobscured = false,
            7 => changed.window_handle += 1,
            _ => unreachable!(),
        }
        assert!(
            validate_live_frame_provenance(&proof, &target, &changed).is_err(),
            "mutation {mutation}"
        );
    }
}

#[cfg(windows)]
#[rstest]
fn live_wgc_final_geometry_revalidates_actual_measurement_with_the_shared_resolver() {
    use dcc_cua_showcase::{NativeFrameInstance, NativeFrameProvenance, NativeFrameSource};
    let native = dcc_cua_platform_windows::NativeWindowGeometry {
        win32_bounds: [60, 80, 672, 508],
        dwm_bounds: Some([73, 80, 646, 495]),
        dpi: 240,
    };
    let resolved = dcc_cua_platform_windows::resolve_exact_wgc_geometry(
        native,
        native,
        dcc_cua_platform_windows::WgcFrameGeometry {
            item_size_before: [646, 495],
            item_size_after: [646, 495],
            pool_size: [646, 495],
            content_size: [646, 495],
            texture_size: [646, 495],
            row_pitch_bytes: 2688,
        },
        646 * 495 * 4,
    )
    .unwrap();
    let proof = NativeFrameProvenance {
        source: NativeFrameSource::Wgc,
        process_id: 42,
        window_handle: 500,
        native_instance: NativeFrameInstance {
            process_creation_time_100ns: 1000,
            window_thread_id: 8,
            window_class_hash: 90,
            owner_window_handle: 0,
        },
        native_window_bounds: native.win32_bounds,
        native_visible_bounds: native.dwm_bounds.unwrap(),
        source_rect: resolved.source_rect,
        window_dpi: native.dpi,
        capture_generation: 5,
        stream_id: 7,
        wgc_geometry: Some(native_wgc_frame_geometry(resolved)),
        wgc_timing: None,
        capture_preparation: None,
    };
    let geometry = validate_live_source_geometry(&proof).unwrap();
    assert_eq!(geometry, Some(resolved));
    let mut provenance = json!({
        "native_window_bounds": proof.native_window_bounds,
        "window_dpi": proof.window_dpi,
    });
    let target = WindowTarget {
        pid: proof.process_id,
        window_id: proof.window_handle,
        title: String::new(),
        app_name: String::new(),
        bounds: proof.native_window_bounds,
        is_on_screen: true,
        is_minimized: false,
        z_index: None,
        is_foreground: true,
    };
    let evidence = dcc_cua_platform_windows::ExactWindowPixelEvidence {
        process_id: proof.process_id,
        window_handle: proof.window_handle,
        bounds: proof.native_window_bounds,
        visible_bounds: proof.native_visible_bounds,
        dpi: proof.window_dpi,
        visible: true,
        minimized: false,
        unobscured: false,
        visibility_failure: None,
        instance: dcc_cua_platform_windows::ExactWindowPixelInstanceEvidence {
            process_creation_time_100ns: 1000,
            window_thread_id: 8,
            window_class_hash: 90,
            owner_window_handle: 0,
        },
    };
    validate_live_frame_provenance(&proof, &target, &evidence)
        .unwrap()
        .attach_to(&mut provenance);
    assert_eq!(provenance["capture_mode"], "window_content");
    assert_eq!(provenance["visibility"]["desktop_unobscured"], false);
    let mut observation = ComputerUseObservation {
        observation_id: "exact-live".into(),
        session_id: "session".into(),
        window_handle: proof.window_handle,
        process_id: proof.process_id,
        window_title: String::new(),
        width: 646,
        height: 495,
        source_rect: proof.source_rect,
        capture_backend: proof.source.backend().into(),
        capture_provenance: provenance,
    };
    assert_eq!(
        window_commands::exact_native_observation_geometry(&observation).unwrap(),
        native
    );
    observation.height = 494;
    assert!(window_commands::exact_native_observation_geometry(&observation).is_err());
    for mutation in 0..8 {
        let mut changed = proof.clone();
        match mutation {
            0 => changed.wgc_geometry = None,
            1 => changed.source_rect = changed.native_window_bounds,
            2 => changed.wgc_geometry.as_mut().unwrap().item_size_after[0] += 1,
            3 => changed.wgc_geometry.as_mut().unwrap().texture_size[1] += 1,
            4 => changed.wgc_geometry.as_mut().unwrap().bgra_byte_len -= 1,
            5 => changed.wgc_geometry.as_mut().unwrap().row_pitch_bytes = 1,
            6 => {
                changed.native_window_bounds[2] = 646;
                changed.native_window_bounds[3] = 495;
            }
            7 => changed.native_visible_bounds[0] += 1,
            _ => unreachable!(),
        }
        assert!(
            validate_live_source_geometry(&changed).is_err(),
            "mutation {mutation}"
        );
    }
}

#[cfg(windows)]
#[rstest]
fn live_native_final_metadata_refuses_post_proof_identity_geometry_and_visibility_drift() {
    let evidence = dcc_cua_platform_windows::ExactWindowPixelEvidence {
        process_id: 42,
        window_handle: 500,
        bounds: [60, 80, 672, 508],
        visible_bounds: [73, 80, 646, 495],
        dpi: 240,
        visible: true,
        minimized: false,
        unobscured: true,
        visibility_failure: None,
        instance: dcc_cua_platform_windows::ExactWindowPixelInstanceEvidence {
            process_creation_time_100ns: 1000,
            window_thread_id: 8,
            window_class_hash: 90,
            owner_window_handle: 0,
        },
    };
    let state = dcc_cua_platform_windows::ExactWindowNativeState {
        process_id: evidence.process_id,
        window_handle: evidence.window_handle,
        bounds: Some(evidence.bounds),
        visible_bounds: Some(evidence.visible_bounds),
        dpi: evidence.dpi,
        visible: true,
        minimized: false,
        maximized: false,
        foreground: false,
        instance: evidence.instance,
    };
    assert!(validate_live_final_native_state(&evidence, &state).is_ok());
    for mutation in 0..13 {
        let mut changed = state;
        match mutation {
            0 => changed.process_id += 1,
            1 => changed.window_handle += 1,
            2 => changed.instance.process_creation_time_100ns += 1,
            3 => changed.instance.window_thread_id += 1,
            4 => changed.instance.window_class_hash += 1,
            5 => changed.instance.owner_window_handle += 1,
            6 => changed.bounds.as_mut().unwrap()[0] += 1,
            7 => changed.visible_bounds.as_mut().unwrap()[0] += 1,
            8 => changed.bounds = None,
            9 => changed.visible_bounds = None,
            10 => changed.dpi += 1,
            11 => changed.minimized = true,
            12 => changed.visible = false,
            _ => unreachable!(),
        }
        assert!(
            validate_live_final_native_state(&evidence, &changed).is_err(),
            "mutation {mutation}"
        );
    }
}
