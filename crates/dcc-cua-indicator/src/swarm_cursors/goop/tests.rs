use std::time::Instant;

use base64::Engine as _;
use dcc_cua_protocol::swarm_cursors::{
    SwarmAtlasFormat, SwarmCursorEffect, SwarmCursorEvent, SwarmCursorSpace, SwarmOverlaySettings,
    SwarmSignalSlot, SwarmSkinSprites,
};
use rstest::rstest;

use super::*;
use crate::swarm_cursors::state::SwarmSceneState;

fn make_solid_png_data_uri(r: u8, g: u8, b: u8) -> String {
    let mut out = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut out, 8, 8);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header().expect("header");
        let mut px = Vec::with_capacity(8 * 8 * 4);
        for _ in 0..64 {
            px.extend_from_slice(&[r, g, b, 255]);
        }
        writer.write_image_data(&px).expect("pixels");
    }
    format!(
        "data:image/png;base64,{}",
        base64::engine::general_purpose::STANDARD.encode(out)
    )
}

#[rstest]
fn renders_orb_prism_and_custom_sprite_agents_cleanly() {
    let now = Instant::now();
    let mut pixels = vec![0u8; 200 * 200 * 4];

    // 1. Custom PNG sprite renders its exact crimson pixel color at center!
    let mut sprite_skin = SwarmSkinSpec::voxy_default();
    sprite_skin.id = "community.crimson-bot".to_owned();
    sprite_skin.body_shape = SwarmBodyShape::CustomSprite;
    sprite_skin.sprites = Some(SwarmSkinSprites {
        idle: Some(make_solid_png_data_uri(235, 42, 95)),
        ..SwarmSkinSprites::default()
    });
    let mut scene = SwarmSceneState::default();
    scene.apply_settings(SwarmOverlaySettings {
        skin: Some(sprite_skin),
        ..SwarmOverlaySettings::default()
    });
    let ev: SwarmCursorEvent = serde_json::from_str(
        r#"{"agent_id":"my-bot","x":100,"y":100,"space":"window_px","mood":"work","effect":"pulse"}"#,
    )
    .expect("event");
    scene.apply_event(ev.normalized().expect("norm"), [0, 0, 200, 200], now);
    let cursors: Vec<_> = scene.cursors.values().collect();
    {
        let mut canvas = Canvas::new(200, 200, &mut pixels);
        let layouts = draw_goop_scene(
            &mut canvas,
            &cursors,
            &scene.skin,
            &scene.sprite_cache,
            1.0,
            1.0,
            &mut |_, _| 48,
        );
        assert_eq!(layouts.len(), 1);
    }
    // Center BGRA pixel should be crimson (B=95, G=42, R=235, A=255)
    let center_idx = (100 * 200 + 100) * 4;
    assert!(
        pixels[center_idx + 2] > 220,
        "expected custom sprite red channel at center, got {}",
        pixels[center_idx + 2]
    );
    assert!(
        pixels[center_idx + 3] > 240,
        "expected opaque alpha at center"
    );

    // 2. OrbBot and DiamondPrism also render non-empty pixels without panicking
    for preset in [SwarmSkinSpec::orb_preset(), SwarmSkinSpec::prism_preset()] {
        pixels.fill(0);
        scene.apply_settings(SwarmOverlaySettings {
            skin: Some(preset),
            ..SwarmOverlaySettings::default()
        });
        let ev_happy: SwarmCursorEvent = serde_json::from_str(
            r#"{"agent_id":"my-bot","x":100,"y":100,"space":"window_px","mood":"happy","effect":"pulse"}"#,
        )
        .expect("happy event");
        scene.apply_event(ev_happy.normalized().expect("norm"), [0, 0, 200, 200], now);
        scene.step(0.12, now);
        let cursors: Vec<_> = scene.cursors.values().collect();
        let mut canvas = Canvas::new(200, 200, &mut pixels);
        let _ = draw_goop_scene(
            &mut canvas,
            &cursors,
            &scene.skin,
            &scene.sprite_cache,
            1.0,
            1.0,
            &mut |_, _| 48,
        );
        let non_zero = pixels
            .as_chunks::<4>()
            .0
            .iter()
            .filter(|p| p[3] > 20)
            .count();
        assert!(
            non_zero > 500,
            "expected rendered pixels for {}, got {non_zero}",
            scene.skin.id
        );
    }
    let _ = (SwarmCursorEffect::Pulse, SwarmCursorSpace::WindowPx);
}

#[rstest]
fn codex_pet_atlas_dynamically_maps_all_nine_v1_states() {
    let atlas = SwarmSpriteAtlas {
        image: "spritesheet.webp".to_owned(),
        format: SwarmAtlasFormat::CodexV1,
        cols: 8,
        rows: 9,
        fps: 9.0,
        scale: 0.98,
        accent_ring: false,
        states: Default::default(),
    };
    let now = Instant::now();
    let mut scene = SwarmSceneState::default();
    let ev: SwarmCursorEvent = serde_json::from_str(
        r#"{"agent_id":"boba","x":100,"y":100,"space":"window_px","mood":"idle"}"#,
    )
    .unwrap();
    scene.apply_event(ev.normalized().unwrap(), [0, 0, 800, 600], now);
    let c = scene.cursors.get_mut("boba").unwrap();

    // Fresh arrival (<0.8s idle) automatically maps to Row 3 (wave)
    c.elapsed_secs = 0.2;
    assert_eq!(select_atlas_cell(c, &atlas).0, 3);

    // Steady idle -> Row 0
    c.elapsed_secs = 2.0;
    assert_eq!(select_atlas_cell(c, &atlas).0, 0);

    // Moving right -> Row 1; moving left -> Row 2
    c.vx = 180.0;
    c.vy = 10.0;
    assert_eq!(select_atlas_cell(c, &atlas).0, 1);
    c.vx = -180.0;
    assert_eq!(select_atlas_cell(c, &atlas).0, 2);
    c.vx = 0.0;
    c.vy = 0.0;

    // Happy -> Row 4
    c.mood = SwarmGoopMood::Happy;
    assert_eq!(select_atlas_cell(c, &atlas).0, 4);

    // Warn -> Row 5
    c.mood = SwarmGoopMood::Warn;
    assert_eq!(select_atlas_cell(c, &atlas).0, 5);

    // Wait signal -> Row 6
    c.mood = SwarmGoopMood::Idle;
    c.signal = Some(SwarmSignalSlot {
        impression: SwarmCursorImpression::Wait,
        ..SwarmSignalSlot::default()
    });
    assert_eq!(select_atlas_cell(c, &atlas).0, 6);

    // Work / Sculpt -> Row 7
    c.signal = Some(SwarmSignalSlot {
        impression: SwarmCursorImpression::Sculpt,
        ..SwarmSignalSlot::default()
    });
    assert_eq!(select_atlas_cell(c, &atlas).0, 7);

    // Review / Look -> Row 8
    c.signal = None;
    c.mood = SwarmGoopMood::Look;
    assert_eq!(select_atlas_cell(c, &atlas).0, 8);
}

#[rstest]
fn smin_smoothly_blends_below_minimum_when_within_k() {
    let exact = smin(2.0, 3.0, 0.0);
    assert!((exact - 2.0).abs() < 1e-6);
    let smooth = smin(2.0, 3.0, 4.0);
    assert!(
        smooth < 2.0,
        "smooth minimum should undercut min(a, b) inside radius k"
    );
    let (blended, w) = smin_blend(2.0, 2.0, 4.0);
    assert!((blended - 1.0).abs() < 1e-5);
    assert!((w - 0.5).abs() < 1e-5);
}

#[rstest]
fn voxy_subd_cube_sdf_rounds_corners_smoothly_by_subd_ratio() {
    let hard = sd_round_box(19.0, 19.0, 0.0, 0.0, 20.0, 20.0, 20.0 * 0.14);
    let soft = sd_round_box(19.0, 19.0, 0.0, 0.0, 20.0, 20.0, 20.0 * 0.74);
    // A point near the corner (19, 19) is inside SubD-0 sharp cube (<0) and outside SubD-3 smooth puff (>0)!
    assert!(
        hard < 0.0,
        "SubD-0 sharp corner should enclose (19,19), got {hard}"
    );
    assert!(
        soft > 0.0,
        "SubD-3 rounded corner should carve (19,19), got {soft}"
    );
}

#[rstest]
fn hexie_protocol_sdf_is_symmetric_and_negative_at_origin() {
    let center = sd_rounded_hexagon(0.0, 0.0, 20.0, 4.0);
    assert!(center < -15.0);
    let left = sd_rounded_hexagon(-12.0, 5.0, 20.0, 4.0);
    let right = sd_rounded_hexagon(12.0, 5.0, 20.0, 4.0);
    assert!((left - right).abs() < 1e-5);
}
