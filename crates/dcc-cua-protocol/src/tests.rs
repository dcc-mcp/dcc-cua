use rstest::rstest;

use super::*;

#[rstest]
fn protocol_limits_are_ordered_and_bounded() {
    const {
        assert!(HOST_PROTOCOL_VERSION == 1);
        assert!(MAX_BINARY_FRAME_BYTES > MAX_JSON_FRAME_BYTES);
        assert!(MAX_HOST_CONNECTIONS > 0);
        assert!(MAX_SESSIONS_PER_CONNECTION > 0);
        assert!(MAX_SESSIONS_PER_CONNECTION <= MAX_HOST_CONNECTIONS);
        assert!(MAX_PARALLEL_DISCOVERY_REQUESTS > 0);
    }
}

#[rstest]
fn request_envelope_owns_shared_id_method_and_params_validation() {
    let envelope = RequestEnvelope::from_value(&serde_json::json!({
        "request_id": "request-1",
        "method": "list_apps",
    }))
    .unwrap();
    assert_eq!(envelope.request_id.as_deref(), Some("request-1"));
    assert_eq!(envelope.method, "list_apps");
    assert_eq!(envelope.params, serde_json::json!({}));

    for invalid in [
        serde_json::json!([]),
        serde_json::json!({"request_id": "", "method": "list_apps"}),
        serde_json::json!({"method": ""}),
        serde_json::json!({"method": "list_apps", "params": []}),
    ] {
        assert!(RequestEnvelope::from_value(&invalid).is_err());
    }
}

#[rstest]
fn method_traits_are_one_closed_cross_component_taxonomy() {
    let action = host_method_traits("execute_action");
    assert!(action.action);
    assert!(!action.pipeline_safe);

    let snapshot = host_method_traits("snapshot");
    assert!(snapshot.standalone_snapshot);
    assert!(snapshot.pipeline_safe);

    let preflight = host_method_traits("desktop_session_preflight");
    assert!(!preflight.standalone_snapshot);
    assert!(preflight.pipeline_safe);

    let discovery = host_method_traits("list_apps");
    assert!(discovery.parallel_discovery);
    assert!(discovery.pipeline_safe);

    let semantic = host_method_traits("session_health");
    assert!(semantic.semantic_observation);
    assert!(semantic.pipeline_safe);

    assert_eq!(host_method_traits("unknown"), HostMethodTraits::default());
    assert!(host_method_traits("clipboard_capture_secret").action);
}

#[rstest]
fn secret_handles_are_shared_bounded_opaque_identifiers() {
    assert!(validate_secret_handle("edge.api-key").is_ok());
    for invalid in ["", " leading", "contains/slash", "contains space"] {
        assert!(validate_secret_handle(invalid).is_err());
    }
    assert!(validate_secret_handle(&"x".repeat(MAX_SECRET_HANDLE_CHARS + 1)).is_err());
}

#[rstest]
#[tokio::test]
async fn shared_frame_codec_round_trips_and_enforces_one_limit() {
    let (mut client, mut server) = tokio::io::duplex(64);
    let writer = tokio::spawn(async move { write_frame(&mut client, b"frame", 16).await });
    let body = read_frame(&mut server, 16).await.unwrap().unwrap();
    writer.await.unwrap().unwrap();
    assert_eq!(body, b"frame");

    let (mut client, _server) = tokio::io::duplex(64);
    assert!(write_frame(&mut client, b"too long", 4).await.is_err());
}

#[rstest]
fn shared_local_path_shape_is_absolute_bounded_and_nul_free() {
    #[cfg(windows)]
    let absolute = r"C:\temp\artifact.bin";
    #[cfg(unix)]
    let absolute = "/tmp/artifact.bin";

    assert_eq!(
        validate_absolute_local_path(absolute).unwrap(),
        std::path::Path::new(absolute)
    );
    assert!(validate_absolute_local_path("relative.bin").is_err());
    assert!(validate_absolute_local_path("bad\0path").is_err());
    assert!(validate_absolute_local_path(&"x".repeat(MAX_LOCAL_PATH_CHARS + 1)).is_err());
}

#[cfg(windows)]
#[rstest]
fn windows_endpoint_is_local_and_session_scoped() {
    let endpoint = default_endpoint();
    assert!(endpoint.starts_with(r"\\.\pipe\dcc-cua-v1"));
}

#[cfg(unix)]
#[rstest]
fn private_xdg_runtime_directory_owns_the_default_socket() {
    use std::os::unix::fs::PermissionsExt;

    let runtime_dir = std::env::temp_dir().join(format!(
        "dcc-cua-protocol-{}-{}",
        effective_user_id(),
        std::process::id()
    ));
    let _ = std::fs::remove_dir(&runtime_dir);
    std::fs::create_dir(&runtime_dir).unwrap();
    std::fs::set_permissions(&runtime_dir, std::fs::Permissions::from_mode(0o700)).unwrap();

    let endpoint = default_unix_endpoint_from(
        Some(runtime_dir.as_os_str()),
        &std::env::temp_dir(),
        effective_user_id(),
    );
    assert_eq!(endpoint, runtime_dir.join(UNIX_SOCKET_NAME));

    std::fs::remove_dir(runtime_dir).unwrap();
}

#[cfg(unix)]
#[rstest]
fn insecure_xdg_runtime_directory_falls_back_to_a_user_namespace() {
    use std::os::unix::fs::PermissionsExt;

    let temp_dir = std::env::temp_dir();
    let runtime_dir = temp_dir.join(format!(
        "dcc-cua-protocol-insecure-{}-{}",
        effective_user_id(),
        std::process::id()
    ));
    let _ = std::fs::remove_dir(&runtime_dir);
    std::fs::create_dir(&runtime_dir).unwrap();
    std::fs::set_permissions(&runtime_dir, std::fs::Permissions::from_mode(0o755)).unwrap();

    let endpoint = default_unix_endpoint_from(
        Some(runtime_dir.as_os_str()),
        &temp_dir,
        effective_user_id(),
    );
    assert_eq!(
        endpoint,
        temp_dir
            .join(format!("dcc-cua-{}", effective_user_id()))
            .join(UNIX_SOCKET_NAME)
    );

    std::fs::remove_dir(runtime_dir).unwrap();
}

fn continuity_target() -> continuity::TargetBinding {
    continuity::TargetBinding {
        process_id: 42,
        window_handle: 7,
    }
}

fn continuity_receipt() -> continuity::ActionReceipt {
    continuity::ActionReceipt {
        receipt_id: "r1".into(),
        action_id: "harvest:plot-1".into(),
        target: continuity_target(),
        completed: true,
        post_observation_id: "obs-1".into(),
        post_action_evidence_epoch: 10,
        transition_fence: "fence-1".into(),
    }
}

fn continuity_next() -> continuity::ObservationFrame {
    continuity::ObservationFrame {
        frame_id: "frame-2".into(),
        observation_id: "obs-2".into(),
        action_evidence_epoch: 11,
        target: continuity_target(),
        parent_frame_id: Some("obs-1".into()),
        image_ref: Some("qq-classic-farm://frame-2".into()),
        semantic_state_id: Some("farm-grid-v2".into()),
    }
}

#[rstest]
fn accepts_chained_farm_observation() {
    assert!(
        continuity::validate_next_observation(&continuity_receipt(), &continuity_next()).is_ok()
    );
}

#[rstest]
fn accepts_multi_action_batch_only_when_each_step_chains() {
    let mut receipt = continuity_receipt();
    let mut steps = Vec::new();
    for step in 1..=3 {
        let mut frame = continuity_next();
        frame.frame_id = format!("frame-{step}");
        frame.observation_id = format!("obs-{}", step + 1);
        frame.parent_frame_id = Some(receipt.post_observation_id.clone());
        frame.action_evidence_epoch = receipt.post_action_evidence_epoch + 1;
        assert!(continuity::validate_next_observation(&receipt, &frame).is_ok());
        steps.push((receipt.clone(), frame.clone()));

        receipt.action_id = format!("harvest:plot-{step}");
        receipt.post_observation_id = frame.observation_id.clone();
        receipt.post_action_evidence_epoch = frame.action_evidence_epoch;
    }
    assert!(
        continuity::validate_batch(
            continuity::BatchPolicy {
                max_actions: 3,
                abort_on_failure: true
            },
            &continuity::ObservationFrame {
                frame_id: "frame-0".into(),
                observation_id: "obs-1".into(),
                action_evidence_epoch: 10,
                target: continuity_target(),
                parent_frame_id: None,
                image_ref: None,
                semantic_state_id: None,
            },
            &steps
        )
        .is_ok()
    );
}

#[rstest]
fn rejects_empty_fence_and_batch_target_switch() {
    let mut receipt = continuity_receipt();
    receipt.transition_fence.clear();
    assert_eq!(
        continuity::validate_next_observation(&receipt, &continuity_next()),
        Err(continuity::ChainError::ObservationNotChained)
    );
    let mut receipt = continuity_receipt();
    receipt.target.window_handle = 8;
    assert_eq!(
        continuity::validate_batch(
            continuity::BatchPolicy {
                max_actions: 1,
                abort_on_failure: true
            },
            &continuity::ObservationFrame {
                frame_id: "frame-1".into(),
                observation_id: "obs-1".into(),
                action_evidence_epoch: 10,
                target: continuity_target(),
                parent_frame_id: None,
                image_ref: None,
                semantic_state_id: None
            },
            &[(receipt, continuity_next())]
        ),
        Err(continuity::ChainError::TargetChanged)
    );
}

#[rstest]
fn rejects_stale_or_unrelated_observation() {
    let mut frame = continuity_next();
    frame.parent_frame_id = Some("obs-0".into());
    assert_eq!(
        continuity::validate_next_observation(&continuity_receipt(), &frame),
        Err(continuity::ChainError::ObservationNotChained)
    );
    frame.parent_frame_id = Some("obs-1".into());
    frame.action_evidence_epoch = 10;
    assert_eq!(
        continuity::validate_next_observation(&continuity_receipt(), &frame),
        Err(continuity::ChainError::EpochNotAdvanced)
    );
    frame.action_evidence_epoch = 12;
    assert_eq!(
        continuity::validate_next_observation(&continuity_receipt(), &frame),
        Err(continuity::ChainError::EpochNotAdvanced)
    );
}

#[rstest]
fn rejects_window_switch() {
    let mut frame = continuity_next();
    frame.target.window_handle = 8;
    assert_eq!(
        continuity::validate_next_observation(&continuity_receipt(), &frame),
        Err(continuity::ChainError::TargetChanged)
    );
}

#[rstest]
fn bounded_batch_rejects_over_limit() {
    let receipt = continuity_receipt();
    let frame = continuity_next();
    assert_eq!(
        continuity::validate_batch(
            continuity::BatchPolicy {
                max_actions: 0,
                abort_on_failure: true
            },
            &frame,
            &[(receipt, frame.clone())]
        ),
        Err(continuity::ChainError::BatchLimitExceeded)
    );
}

#[rstest]
fn state_applies_deltas_without_repeating_completed_targets() {
    let frame = continuity_next();
    let mut state = continuity::ContinuityState::default();
    state
        .apply_observation(
            &frame,
            continuity::ObservationDelta {
                added_candidates: vec!["plot-1".into(), "plot-2".into()],
                removed_candidates: Vec::new(),
                changed: true,
            },
        )
        .unwrap();
    state.mark_completed("plot-1".into()).unwrap();
    state
        .apply_observation(
            &frame,
            continuity::ObservationDelta {
                added_candidates: vec!["plot-1".into(), "plot-3".into()],
                removed_candidates: vec!["plot-2".into()],
                changed: true,
            },
        )
        .unwrap();
    assert_eq!(state.pending_candidates, vec!["plot-3"]);
    assert_eq!(state.completed_targets, vec!["plot-1"]);
}

#[rstest]
fn metrics_accumulate_token_usage_safely() {
    let mut metrics = continuity::ContinuityMetrics::default();
    metrics.record_model_call(120, 30);
    metrics.record_model_call(80, 20);
    assert_eq!(metrics.model_calls, 2);
    assert_eq!(metrics.total_tokens(), 250);
}

#[rstest]
fn continuity_capacity_preserves_completion_history_and_rejects_overflow() {
    let mut state = continuity::ContinuityState::default();
    for index in 0..1024 {
        state.mark_completed(format!("target-{index}")).unwrap();
    }
    let full = state.clone();
    state.mark_completed("target-0".into()).unwrap();
    assert_eq!(state, full);
    assert_eq!(
        state.mark_completed("overflow".into()),
        Err(continuity::ChainError::CapacityExceeded)
    );
    assert_eq!(state, full);
    assert_eq!(
        state.apply_observation(
            &continuity_next(),
            continuity::ObservationDelta {
                added_candidates: vec!["target-0".into(), "overflow".into()],
                ..Default::default()
            }
        ),
        Err(continuity::ChainError::CapacityExceeded)
    );
    assert_eq!(state, full);
}

#[rstest]
fn timed_trajectory_enforces_duration_slice_and_interruptibility_bounds() {
    let valid = action_chunk::TimedTrajectoryRequest {
        observation_id: "obs-1".into(),
        slices: vec![
            action_chunk::TimedSlice {
                duration_ms: 33,
                dx: 24,
                dy: -12,
                wheel_x: 0,
                wheel_y: 0,
                held_keys: vec!["ALT".into()],
                mouse_buttons: vec!["middle".into()],
            };
            6
        ],
        interruptible: true,
        capture_final: true,
    };
    assert_eq!(valid.validate(), Ok(198));

    let mut non_interruptible = valid.clone();
    non_interruptible.interruptible = false;
    assert_eq!(
        non_interruptible.validate(),
        Err(action_chunk::ActionChunkError::TrajectoryNotInterruptible)
    );

    let mut too_long = valid.clone();
    too_long.slices = vec![
        action_chunk::TimedSlice {
            duration_ms: 100,
            dx: 0,
            dy: 0,
            wheel_x: 0,
            wheel_y: 0,
            held_keys: vec![],
            mouse_buttons: vec![],
        };
        6
    ];
    assert_eq!(
        too_long.validate(),
        Err(action_chunk::ActionChunkError::TrajectoryTooLong { total_ms: 600 })
    );

    let mut bad_button = valid;
    bad_button.slices[0].mouse_buttons = vec!["side".into()];
    assert_eq!(
        bad_button.validate(),
        Err(action_chunk::ActionChunkError::InvalidMouseButtons { index: 0 })
    );
}

#[rstest]
fn action_sequence_enforces_fence_checks_and_step_limits() {
    let step = |action: &str| action_chunk::ActionSequenceStep {
        action: action.into(),
        x: Some(100.0),
        y: Some(200.0),
        to_x: None,
        to_y: None,
        button: Some("left".into()),
        text: None,
        keys: vec![],
        scroll_x: None,
        scroll_y: None,
        duration_ms: None,
    };
    let valid = action_chunk::ActionSequenceRequest {
        observation_id: "obs-42".into(),
        steps: vec![step("click"), step("type_text"), step("keypress")],
        fence_check_before_step: true,
        capture_final: true,
    };
    assert_eq!(valid.validate(), Ok(()));

    let mut unfenced = valid.clone();
    unfenced.fence_check_before_step = false;
    assert_eq!(
        unfenced.validate(),
        Err(action_chunk::ActionChunkError::FenceCheckDisabled)
    );

    let mut bad_action = valid;
    bad_action.steps[1].action = "shell_exec".into();
    assert_eq!(
        bad_action.validate(),
        Err(action_chunk::ActionChunkError::UnsupportedAction {
            index: 1,
            action: "shell_exec".into(),
        })
    );
}

#[rstest]
fn compact_action_grammar_schema_exposes_bounded_constrained_decoding_contract() {
    let schema = action_chunk::compact_action_grammar_schema();
    assert_eq!(schema["title"], "dcc_cua_compact_action_chunk");
    assert_eq!(schema["additionalProperties"], false);
    assert_eq!(
        schema["properties"]["steps"]["maxItems"],
        action_chunk::MAX_ACTION_SEQUENCE_STEPS
    );
    assert_eq!(
        schema["properties"]["slices"]["maxItems"],
        action_chunk::MAX_TRAJECTORY_SLICES
    );
}

#[rstest]
fn bgra_rgb_digest_ignores_alpha_and_detects_single_pixel_change() {
    let mut frame_a = vec![10, 20, 30, 255, 40, 50, 60, 255];
    let frame_alpha_diff = vec![10, 20, 30, 0, 40, 50, 60, 128];
    assert_eq!(
        visual_servo::bgra_rgb_digest(&frame_a),
        visual_servo::bgra_rgb_digest(&frame_alpha_diff)
    );
    frame_a[2] = 31;
    assert_ne!(
        visual_servo::bgra_rgb_digest(&frame_a),
        visual_servo::bgra_rgb_digest(&frame_alpha_diff)
    );
}

#[rstest]
fn rgb_digest_hasher_matches_streaming_and_chunked_paths() {
    let pixels: Vec<[u8; 4]> = (0..137_u32)
        .map(|i| [(i * 3) as u8, (i * 5) as u8, (i * 7) as u8, (i * 11) as u8])
        .collect();
    let flat: Vec<u8> = pixels.iter().copied().flatten().collect();
    let chunked = visual_servo::bgra_rgb_digest(&flat);
    let streamed = visual_servo::bgra_rgb_digest_pixels(&pixels);
    let mut row_hasher = visual_servo::RgbDigestHasher::new();
    row_hasher.push_pixels(&pixels[..3]);
    row_hasher.push_pixels(&pixels[3..19]);
    row_hasher.push_pixels(&pixels[19..]);
    assert_eq!(chunked, streamed);
    assert_eq!(chunked, row_hasher.finish());
}

#[rstest]
fn cursor_speed_presets_follow_logarithmic_calibration() {
    use action_chunk::{
        CURSOR_REFERENCE_DISTANCE_PX, CursorSpeedPreset, interpolate_drag_waypoints,
        logarithmic_move_duration_ms,
    };
    assert_eq!(
        logarithmic_move_duration_ms(CURSOR_REFERENCE_DISTANCE_PX, CursorSpeedPreset::Fast),
        0
    );
    assert_eq!(
        logarithmic_move_duration_ms(0.0, CursorSpeedPreset::Balanced),
        0
    );
    assert_eq!(
        logarithmic_move_duration_ms(CURSOR_REFERENCE_DISTANCE_PX, CursorSpeedPreset::Balanced),
        CursorSpeedPreset::Balanced.reference_duration_ms()
    );
    let short_ms = logarithmic_move_duration_ms(100.0, CursorSpeedPreset::Deliberate);
    let long_ms = logarithmic_move_duration_ms(600.0, CursorSpeedPreset::Deliberate);
    assert!(short_ms > 0 && short_ms < long_ms);
    assert_eq!(
        long_ms,
        CursorSpeedPreset::Deliberate.reference_duration_ms()
    );

    let pts = interpolate_drag_waypoints((10.0, 20.0), (310.0, 170.0), CursorSpeedPreset::Balanced);
    assert!(pts.len() >= 7);
    assert_eq!(pts.first().copied(), Some((10.0, 20.0)));
    assert_eq!(pts.last().copied(), Some((310.0, 170.0)));
    let mid = pts[pts.len() / 2];
    assert!((mid.0 - 160.0).abs() < 1e-6);
    assert!((mid.1 - 95.0).abs() < 1e-6);
}

#[rstest]
fn display_frame_fence_enforces_sequence_compositor_uncertainty_and_pixel_change() {
    use display_fence::{
        DisplayFenceEvaluation, DisplayFenceInvalidation, DisplayFenceWaitReason,
        DisplayFrameCandidate, DisplayFrameFence,
    };
    let fence = DisplayFrameFence::new(7, 10, Some(100_000), 1_700_000_000_000, 500)
        .unwrap()
        .with_pixel_change(0x1111_2222);

    // Wrong stream invalidates the fence immediately.
    assert_eq!(
        fence.evaluate(DisplayFrameCandidate {
            stream_id: 8,
            sequence: 11,
            compositor_time_100ns: Some(120_000),
            calibration_uncertainty_100ns: 100,
            fallback_captured_after_input: true,
            rgb_digest: Some(0x9999_0000),
        }),
        DisplayFenceEvaluation::Invalidated {
            reason: DisplayFenceInvalidation::StreamReplaced,
        }
    );

    // Sequence not advanced keeps waiting.
    assert_eq!(
        fence.evaluate(DisplayFrameCandidate {
            stream_id: 7,
            sequence: 10,
            compositor_time_100ns: Some(120_000),
            calibration_uncertainty_100ns: 100,
            fallback_captured_after_input: true,
            rgb_digest: Some(0x9999_0000),
        }),
        DisplayFenceEvaluation::Waiting {
            reason: DisplayFenceWaitReason::SequenceNotAdvanced,
        }
    );

    // Compositor time within uncertainty bracket of input is rejected.
    assert_eq!(
        fence.evaluate(DisplayFrameCandidate {
            stream_id: 7,
            sequence: 11,
            compositor_time_100ns: Some(100_500),
            calibration_uncertainty_100ns: 1_000,
            fallback_captured_after_input: true,
            rgb_digest: Some(0x9999_0000),
        }),
        DisplayFenceEvaluation::Waiting {
            reason: DisplayFenceWaitReason::CompositorBeforeInput,
        }
    );

    // Post-input frame with identical RGB digest waits when require_pixel_change=true.
    assert_eq!(
        fence.evaluate(DisplayFrameCandidate {
            stream_id: 7,
            sequence: 11,
            compositor_time_100ns: Some(115_000),
            calibration_uncertainty_100ns: 500,
            fallback_captured_after_input: true,
            rgb_digest: Some(0x1111_2222),
        }),
        DisplayFenceEvaluation::Waiting {
            reason: DisplayFenceWaitReason::PixelsUnchanged,
        }
    );

    // Post-input frame with distinct RGB digest satisfies the fence with exact latency.
    match fence.evaluate(DisplayFrameCandidate {
        stream_id: 7,
        sequence: 12,
        compositor_time_100ns: Some(125_000),
        calibration_uncertainty_100ns: 500,
        fallback_captured_after_input: true,
        rgb_digest: Some(0xdead_beef),
    }) {
        DisplayFenceEvaluation::Satisfied(receipt) => {
            assert_eq!(receipt.sequence, 12);
            assert_eq!(receipt.compositor_latency_us, Some(2_500));
            assert_eq!(receipt.pixel_changed, Some(true));
        }
        other => panic!("expected Satisfied, got {other:?}"),
    }
}

#[rstest]
fn logical_coordinate_mapper_scales_reversibly_and_bounds_zoom() {
    let mapper =
        visual_servo::LogicalCoordinateMapper::for_max_dimension(2560, 1440, 1280).unwrap();
    assert_eq!((mapper.logical_width, mapper.logical_height), (1280, 720));
    let (px, py) = mapper.logical_to_physical(640.0, 360.0).unwrap();
    assert!((px - 1280.0).abs() <= 0.001);
    assert!((py - 720.0).abs() <= 0.001);

    assert!(mapper.logical_to_physical(-1.0, 10.0).is_err());
    assert!(mapper.logical_to_physical(1281.0, 10.0).is_err());
    assert!(mapper.logical_to_physical(f64::NAN, 10.0).is_err());

    let physical_zoom = mapper
        .logical_zoom_to_physical(visual_servo::ZoomRegion {
            x1: 100,
            y1: 50,
            x2: 300,
            y2: 250,
        })
        .unwrap();
    assert_eq!(
        physical_zoom,
        visual_servo::ZoomRegion {
            x1: 200,
            y1: 100,
            x2: 600,
            y2: 500,
        }
    );
}

#[rstest]
fn user_policy_matches_pypi_rule_and_respects_ttl_and_disabled_mode() {
    use crate::user_policy::{
        PolicyDecision, PolicyEnforcementMode, PolicyRequest, UserPolicyConfig, UserPolicyEngine,
        UserPolicyMatch, UserPolicyRule,
    };

    let now = 1_765_000_000;
    let engine = UserPolicyEngine::new(UserPolicyConfig {
        rules: vec![UserPolicyRule {
            id: "allow-pypi-dcc-mcp".to_owned(),
            matcher: UserPolicyMatch {
                app: Some("chrome.exe".to_owned()),
                origin: Some("https://pypi.org".to_owned()),
                title_contains: Some("dcc-mcp".to_owned()),
                categories: vec!["publishing".to_owned()],
                actions: vec!["click".to_owned(), "type".to_owned()],
            },
            decision: PolicyDecision::Allow,
            expires_at_unix: Some(now + 600),
            note: None,
        }],
        ..Default::default()
    });

    let ok = engine.evaluate(
        &PolicyRequest {
            app: Some("chrome.exe".to_owned()),
            origin: Some("https://pypi.org/manage/organization/dcc-mcp/publishing/".to_owned()),
            title: Some("Trusted Publisher Management for 'dcc-mcp' · PyPI".to_owned()),
            category: "publishing".to_owned(),
            action: "click".to_owned(),
        },
        now,
    );
    assert_eq!(ok.decision, PolicyDecision::Allow);

    // Subdomain/host-prefix spoofing must NOT match `https://pypi.org`.
    let spoofed = engine.evaluate(
        &PolicyRequest {
            app: Some("chrome.exe".to_owned()),
            origin: Some("https://pypi.org.evil.example/manage/".to_owned()),
            title: Some("Trusted Publisher Management for 'dcc-mcp' · PyPI".to_owned()),
            category: "publishing".to_owned(),
            action: "click".to_owned(),
        },
        now,
    );
    assert_eq!(spoofed.decision, PolicyDecision::Ask);

    // Unknown matcher keys must be rejected instead of silently becoming wildcards.
    let bad_json =
        r#"{"rules":[{"id":"r1","match":{"origins":["https://pypi.org"]},"decision":"allow"}]}"#;
    assert!(serde_json::from_str::<UserPolicyConfig>(bad_json).is_err());

    let expired = engine.evaluate(
        &PolicyRequest {
            app: Some("chrome.exe".to_owned()),
            origin: Some("https://pypi.org/manage/organization/dcc-mcp/publishing/".to_owned()),
            title: Some("Trusted Publisher Management for 'dcc-mcp' · PyPI".to_owned()),
            category: "publishing".to_owned(),
            action: "click".to_owned(),
        },
        now + 601,
    );
    assert_eq!(expired.decision, PolicyDecision::Ask);

    let disabled = UserPolicyEngine::new(UserPolicyConfig {
        enforcement: PolicyEnforcementMode::Disabled,
        default_decision: PolicyDecision::Deny,
        ..Default::default()
    })
    .evaluate(
        &PolicyRequest {
            category: "publishing".to_owned(),
            action: "click".to_owned(),
            ..Default::default()
        },
        now,
    );
    assert_eq!(disabled.decision, PolicyDecision::Allow);
}

#[rstest]
fn user_policy_default_path_prefers_dcc_cua_home_and_platform_user_home() {
    use std::path::PathBuf;

    use crate::user_policy::UserPolicyConfig;

    assert_eq!(
        UserPolicyConfig::resolve_default_policy_path(
            Some("/custom/cua"),
            Some("C:\\Users\\alice"),
            Some("C:/Users/alice/Documents"),
        ),
        Some(PathBuf::from("/custom/cua").join("policy.json"))
    );

    // Blank DCC_CUA_HOME falls back to the platform home directory.
    let resolved = UserPolicyConfig::resolve_default_policy_path(
        Some("   "),
        Some("C:\\Users\\alice"),
        Some("C:/Users/alice/Documents"),
    );
    #[cfg(windows)]
    assert_eq!(
        resolved,
        Some(
            PathBuf::from("C:\\Users\\alice")
                .join(".dcc-cua")
                .join("policy.json")
        )
    );
    #[cfg(not(windows))]
    assert_eq!(
        resolved,
        Some(
            PathBuf::from("C:/Users/alice/Documents")
                .join(".dcc-cua")
                .join("policy.json")
        )
    );

    // Empty primary home falls back cleanly to the secondary variable.
    assert_eq!(
        UserPolicyConfig::resolve_default_policy_path(None, Some(""), Some("/home/alice")),
        Some(
            PathBuf::from("/home/alice")
                .join(".dcc-cua")
                .join("policy.json")
        )
    );
    assert_eq!(
        UserPolicyConfig::resolve_default_policy_path(None, Some("C:\\Users\\alice"), Some("  ")),
        Some(
            PathBuf::from("C:\\Users\\alice")
                .join(".dcc-cua")
                .join("policy.json")
        )
    );
    assert_eq!(
        UserPolicyConfig::resolve_default_policy_path(None, Some(""), Some("")),
        None
    );
}
