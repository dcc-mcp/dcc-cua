use rstest::rstest;

use super::*;

#[rstest]
fn parses_single_event_batch_and_control() {
    let single: SwarmCursorCommand = serde_json::from_str(
        r##"{"agent_id":"sculpt-1","name":"Sculptor","color":"#7C5CFF","x":0.5,"y":0.4,"tool":"brush","verb":"Smooth","progress":0.5,"detail":"Moved to (640, 420)","effect":"pulse"}"##,
    )
    .expect("single event");
    match single {
        SwarmCursorCommand::Event(event) => {
            let event = event.normalized().expect("normalized");
            assert_eq!(event.resolved_name(), "Sculptor");
            assert_eq!(event.resolved_rgb(), (0x7C, 0x5C, 0xFF));
            assert_eq!(event.progress, Some(0.5));
            assert_eq!(event.tool, SwarmCursorTool::Brush);
            assert_eq!(event.effect, SwarmCursorEffect::Pulse);
        }
        other => panic!("unexpected command: {other:?}"),
    }

    let batch: SwarmCursorCommand = serde_json::from_str(
        r#"{"batch":[{"agent_id":"a","x":0.1,"y":0.2},{"agent_id":"b","x":0.8,"y":0.7}]}"#,
    )
    .expect("batch");
    assert!(matches!(batch, SwarmCursorCommand::Batch { batch } if batch.len() == 2));

    let quit: SwarmCursorCommand = serde_json::from_str(r#"{"cmd":"quit"}"#).expect("quit command");
    assert_eq!(
        quit,
        SwarmCursorCommand::Control {
            cmd: SwarmControlVerb::Quit
        }
    );

    let cfg: SwarmCursorCommand = serde_json::from_str(
        r#"{"configure":{"lod":"hive","dock":"feed","hud_title":"MAYA PHOTO-FACE SWARM","metrics_text":"MATCH 95.4% · 14 AGENTS"}}"#,
    )
    .expect("configure command");
    match cfg {
        SwarmCursorCommand::Configure { configure } => {
            assert_eq!(configure.lod, Some(SwarmCursorLod::Hive));
            assert_eq!(configure.dock, Some(SwarmDockMode::Feed));
            assert_eq!(
                configure.hud_title.as_deref(),
                Some("MAYA PHOTO-FACE SWARM")
            );
        }
        other => panic!("unexpected command: {other:?}"),
    }

    let ramped: SwarmCursorCommand = serde_json::from_str(
        r#"{"agent_id":"jaw","x":0.4,"y":0.5,"path":[[0.4,0.5],[0.5,0.6]],"path_duration_ms":900,"progress":0.1,"progress_target":0.9,"progress_duration_ms":1200,"handoff_from":[0.2,0.3],"zone_rect":[0.3,0.4,0.2,0.2],"role":"Rig"}"#,
    )
    .expect("ramped event");
    match ramped {
        SwarmCursorCommand::Event(ev) => {
            let ev = ev.normalized().expect("normalized");
            assert_eq!(ev.path.len(), 2);
            assert_eq!(ev.progress_target, Some(0.9));
            assert_eq!(ev.role.as_deref(), Some("Rig"));
            assert!(ev.handoff_from.is_some());
            assert!(ev.zone_rect.is_some());
        }
        other => panic!("unexpected command: {other:?}"),
    }
}

#[rstest]
#[case("Smooth\u{202e}50%", "Smooth50%")]
#[case("  Moved to X\n\t ", "Moved to X")]
fn sanitizes_spoofed_display_strings(#[case] raw: &str, #[case] expected: &str) {
    assert_eq!(sanitize_display_text(raw, 48), expected);
}

#[rstest]
fn voxy_is_default_skin_and_parses_dcc_signal_slots() {
    assert_eq!(SwarmCursorStyle::default(), SwarmCursorStyle::Voxy);
    let default_skin = SwarmSkinSpec::default();
    assert_eq!(default_skin.id, "dcc-mcp.voxy");
    assert_eq!(default_skin.body_shape, SwarmBodyShape::VoxySubd);
    assert_eq!(default_skin.particles.kind, SwarmParticleKind::Voxels);
    assert_eq!(default_skin.primary_rgb(), (0x16, 0xB9, 0xE6));
    assert_eq!(default_skin.secondary_rgb(), (0x0A, 0x74, 0xDA));

    let custom_raw = serde_json::to_string(&SwarmSkinSpec::hexie_preset()).expect("serialize");
    let parsed = SwarmSkinSpec::from_json_str(&custom_raw).expect("parse skin");
    assert_eq!(parsed.body_shape, SwarmBodyShape::HexieProtocol);

    let ev_cmd: SwarmCursorCommand = serde_json::from_str(
        r#"{"agent_id":"voxy-subd","parent_id":"voxy-mother","x":0.4,"y":0.5,"signal":{"domain":"dcc","impression":"smooth","subd_level":5,"modifier":"subsurf","intensity":0.85,"symmetry":true,"wireframe":true,"badge":"SubD 3"}}"#,
    )
    .expect("parse signal slot event");
    match ev_cmd {
        SwarmCursorCommand::Event(ev) => {
            let ev = ev.normalized().expect("normalized");
            assert_eq!(ev.parent_id.as_deref(), Some("voxy-mother"));
            let sig = ev.signal.expect("signal");
            assert_eq!(sig.domain, SwarmSignalDomain::Dcc);
            assert_eq!(sig.impression, SwarmCursorImpression::Smooth);
            assert_eq!(sig.subd_level, Some(3)); // clamped to 0..=3
            assert_eq!(sig.modifier.as_deref(), Some("subsurf"));
            assert_eq!(sig.symmetry, Some(true));
            assert_eq!(sig.wireframe, Some(true));
        }
        other => panic!("unexpected command: {other:?}"),
    }
}

#[rstest]
fn parses_open_motion_effects_impression_overrides_and_custom_sprites_with_bounds() {
    // Legacy v1 JSON without motion/effects/sprites remains 100% backwards-compatible.
    let minimal_v1 = r##"{
        "schema": "dcc-cua.skin.v1",
        "id": "studio.legacy",
        "name": "Legacy Skin",
        "body_shape": "voxy_subd",
        "palette": {"primary": "#16B9E6", "secondary": "#0A74DA", "eye": "#E9F6FB"}
    }"##;
    let legacy = SwarmSkinSpec::from_json_str(minimal_v1).expect("legacy v1 json parses");
    assert_eq!(
        legacy.motion.idle_animation,
        SwarmIdleAnimation::OrbitalHover
    );
    assert_eq!(
        legacy.motion.celebrate_animation,
        SwarmCelebrateAnimation::ConfettiHop
    );
    assert_eq!(legacy.effects.click_burst, SwarmBurstKind::Voxels);
    assert!(legacy.sprites.is_none());

    // Full open custom-agent pack with motion, effects, impression_overrides, and sprites.
    let open_json = r##"{
        "schema": "dcc-cua.skin.v1",
        "id": "community.custom-bot",
        "name": "Custom Bot",
        "body_shape": "custom_sprite",
        "palette": {"primary": "#22D3EE", "secondary": "#0E7490", "eye": "#FFFFFF"},
        "motion": {
            "idle_animation": "figure8_float",
            "celebrate_animation": "sparkle_rise",
            "hover_amp": 99.0,
            "hop_height": -2.0,
            "gaze_strength": 1.6,
            "gaze_ticks": false,
            "eye_catchlight": false,
            "focused_brows": false,
            "blink_interval_secs": 0.0,
            "spring_omega": 120.0,
            "pulse_pop_scale": 0.9
        },
        "effects": {
            "click_burst": "stars",
            "celebrate_colors": ["#FF00AA", "not-a-hex", "#00FFCC"],
            "celebrate_count": 99,
            "done_badge": "star_orb",
            "aura_style": "corners",
            "show_label_pill": true,
            "pill_bg": "#101828",
            "pill_text": "#F8FAFC",
            "impression_overrides": {
                "Sculpt": {"color": "#F43F5E", "badge": "Clay+", "radius_scale": 1.35},
                "subsurf": {"color": "#10B981", "badge": "SmoothHQ", "radius_scale": 9.0}
            }
        },
        "sprites": {
            "idle": "data:image/png;base64,iVBORw0KGgo=",
            "work": "assets/work.png",
            "look": "https://evil.example/remote.png",
            "happy": "../escape.png",
            "flip_with_gaze": true,
            "accent_ring": true,
            "scale": 4.2
        }
    }"##;
    let parsed = SwarmSkinSpec::from_json_str(open_json).expect("open skin json parses");
    assert_eq!(parsed.body_shape, SwarmBodyShape::CustomSprite);
    assert_eq!(
        parsed.motion.idle_animation,
        SwarmIdleAnimation::Figure8Float
    );
    assert_eq!(
        parsed.motion.celebrate_animation,
        SwarmCelebrateAnimation::SparkleRise
    );
    assert!((parsed.motion.hover_amp - 2.5).abs() < 1e-5);
    assert!((parsed.motion.hop_height - 0.0).abs() < 1e-5);
    assert!((parsed.motion.spring_omega - 48.0).abs() < 1e-5);
    assert!((parsed.motion.pulse_pop_scale - 0.35).abs() < 1e-5);
    assert_eq!(parsed.effects.click_burst, SwarmBurstKind::Stars);
    assert_eq!(parsed.effects.celebrate_colors, vec!["#FF00AA", "#00FFCC"]);
    assert_eq!(parsed.effects.celebrate_count, 12);
    assert_eq!(parsed.effects.done_badge, SwarmDoneBadge::StarOrb);
    assert_eq!(parsed.effects.aura_style, SwarmAuraStyle::Corners);
    assert_eq!(parsed.pill_bg_rgb(), (0x10, 0x18, 0x28));
    assert_eq!(parsed.pill_text_rgb(), (0xF8, 0xFA, 0xFC));

    let sig = SwarmSignalSlot {
        impression: SwarmCursorImpression::Sculpt,
        ..SwarmSignalSlot::default()
    };
    let ov = parsed
        .resolve_impression_override(Some(&sig))
        .expect("sculpt override");
    assert_eq!(ov.color.as_deref(), Some("#F43F5E"));
    assert_eq!(ov.badge.as_deref(), Some("Clay+"));
    assert_eq!(ov.radius_scale, Some(1.35));

    let sig_mod = SwarmSignalSlot {
        impression: SwarmCursorImpression::Smooth,
        modifier: Some("SubSurf".to_owned()),
        ..SwarmSignalSlot::default()
    };
    let ov_mod = parsed
        .resolve_impression_override(Some(&sig_mod))
        .expect("modifier override takes priority");
    assert_eq!(ov_mod.radius_scale, Some(2.0)); // clamped from 9.0

    let sprites = parsed.sprites.as_ref().expect("sprites");
    assert!(
        sprites
            .idle
            .as_deref()
            .unwrap()
            .starts_with("data:image/png;base64,")
    );
    assert_eq!(sprites.work.as_deref(), Some("assets/work.png"));
    assert!(
        sprites.look.is_none(),
        "remote URLs must be rejected fail-closed"
    );
    assert!(
        sprites.happy.is_none(),
        "path traversal must be rejected fail-closed"
    );
    assert!((sprites.scale - 2.0).abs() < 1e-5);

    // Built-in open presets
    assert_eq!(
        SwarmSkinSpec::from_preset_name("orb").unwrap().body_shape,
        SwarmBodyShape::OrbBot
    );
    assert_eq!(
        SwarmSkinSpec::from_preset_name("prism").unwrap().body_shape,
        SwarmBodyShape::DiamondPrism
    );
}

#[rstest]
fn parses_and_merges_cua_config_with_bounds_and_precedence() {
    let home_cfg = SwarmCuaConfig::from_json_str(
        r##"{
            "schema": "dcc-cua.config.v1",
            "default_skin": "voxy",
            "skin_search_paths": ["~/my-skins", "shared/skins"],
            "codex_pet_paths": ["~/.codex/pets"],
            "dock": "frame",
            "cursor_scale": 1.15,
            "font_scale": 0.95,
            "adaptive_resolution": true,
            "reference_height": 1080
        }"##,
    )
    .expect("home config parses");

    let env_cfg = SwarmCuaConfig::from_json_str(
        r##"{
            "schema": "dcc-cua.config.v1",
            "default_skin": "codex:boba",
            "skin_search_paths": ["studio/skins", "shared/skins"],
            "cursor_scale": 9.0,
            "font_scale": 0.2,
            "reference_height": 9999,
            "performance_tier": "balanced",
            "max_fps": 240
        }"##,
    )
    .expect("env config parses");

    let merged = home_cfg.merge_overlay(env_cfg);
    assert_eq!(merged.default_skin.as_deref(), Some("codex:boba"));
    assert_eq!(
        merged.skin_search_paths,
        vec!["studio/skins", "shared/skins", "~/my-skins"]
    );
    assert_eq!(merged.dock, Some(SwarmDockMode::Frame));
    assert_eq!(
        merged.performance_tier,
        Some(SwarmPerformanceTier::Balanced)
    );
    assert_eq!(merged.max_fps, Some(MAX_MAX_FPS));
    assert!((merged.cursor_scale.unwrap() - MAX_CURSOR_SCALE).abs() < 1e-5);
    assert!((merged.font_scale.unwrap() - MIN_FONT_SCALE).abs() < 1e-5);
    assert_eq!(merged.reference_height, Some(MAX_REFERENCE_HEIGHT));
    assert_eq!(merged.adaptive_resolution, Some(true));

    let min_fps_cfg = SwarmCuaConfig::from_json_str(
        r##"{ "schema": "dcc-cua.config.v1", "performance_tier": "lite", "max_fps": 1 }"##,
    )
    .expect("min fps config parses");
    assert_eq!(
        min_fps_cfg.performance_tier,
        Some(SwarmPerformanceTier::Lite)
    );
    assert_eq!(min_fps_cfg.max_fps, Some(MIN_MAX_FPS));

    let lite_cfg = SwarmCuaConfig::from_json_str(
        r##"{ "schema": "dcc-cua.config.v1", "performance_tier": "lite", "max_fps": 12 }"##,
    )
    .expect("lite config parses");
    let configure_cmd = SwarmCursorCommand::Configure {
        configure: Box::new(lite_cfg.to_overlay_settings()),
    };
    let wire: serde_json::Value =
        serde_json::to_value(&configure_cmd).expect("configure command serializes");
    assert_eq!(wire["configure"]["performance_tier"], "lite");
    assert_eq!(wire["configure"]["max_fps"], 12);

    let default_cmd = SwarmCursorCommand::Configure {
        configure: Box::new(SwarmCuaConfig::default().to_overlay_settings()),
    };
    let default_wire: serde_json::Value =
        serde_json::to_value(&default_cmd).expect("default configure serializes");
    assert!(default_wire["configure"].get("performance_tier").is_none());
    assert!(default_wire["configure"].get("max_fps").is_none());
}
