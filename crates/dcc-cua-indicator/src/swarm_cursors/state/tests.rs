use dcc_cua_protocol::swarm_cursors::SwarmSignalDomain;
use rstest::rstest;

use super::*;

fn base_event(id: &str, x: f64, y: f64) -> SwarmCursorEvent {
    SwarmCursorEvent {
        agent_id: id.into(),
        name: Some(id.into()),
        avatar: None,
        color: Some("#7C5CFF".into()),
        window_handle: None,
        space: SwarmCursorSpace::WindowNormalized,
        x,
        y,
        highlight_rect: None,
        zone_rect: None,
        rubber_band_from: None,
        handoff_from: None,
        role: Some("Sculpt".into()),
        tool: SwarmCursorTool::Brush,
        verb: Some("Smooth".into()),
        detail: Some("Moved to target".into()),
        progress: Some(0.5),
        progress_target: None,
        progress_duration_ms: None,
        path: vec![],
        path_duration_ms: None,
        effect: SwarmCursorEffect::Pulse,
        mood: None,
        crown: None,
        latch_anchor: None,
        look_at: None,
        click_ray_target: None,
        hold_progress: None,
        dock_anchor: None,
        safe_zone_patrol: None,
        thought: None,
        portal_from: None,
        radius: None,
        parent_id: None,
        signal: None,
        custom_fx: vec![],
        keys: vec![],
        ttl_ms: Some(3000),
        remove: false,
    }
}

#[rstest]
fn sub_agent_splits_from_mother_and_morphs_subd_level() {
    let mut scene = SwarmSceneState::default();
    let rect = [0, 0, 1000, 1000];
    let t0 = Instant::now();
    let mother = base_event("mother_voxy", 0.5, 0.2);
    scene.apply_event(mother, rect, t0);

    let mut child = base_event("voxy_smooth", 0.8, 0.6);
    child.parent_id = Some("mother_voxy".into());
    child.signal = Some(SwarmSignalSlot {
        subd_level: Some(0),
        modifier: Some("bevel".into()),
        wireframe: Some(true),
        ..Default::default()
    });
    scene.apply_event(child, rect, t0 + Duration::from_millis(16));
    let c = scene.cursors.get("voxy_smooth").expect("child spawned");
    // Spawned right at Mother Voxy's coordinates for smooth `smin` split!
    assert!((c.x - 500.0).abs() < 1.0 && (c.y - 200.0).abs() < 1.0);
    assert!((c.target_x - 800.0).abs() < 1.0 && (c.target_y - 600.0).abs() < 1.0);
    assert!(
        c.subd_ratio < 0.20,
        "SubD-0 should start crisp, got {}",
        c.subd_ratio
    );

    // Now send Smooth SubD-3 signal and verify corner ratio smoothly rounds up!
    let mut smooth_upd = base_event("voxy_smooth", 0.8, 0.6);
    smooth_upd.signal = Some(SwarmSignalSlot {
        subd_level: Some(3),
        impression: SwarmCursorImpression::Smooth,
        ..Default::default()
    });
    scene.apply_event(smooth_upd, rect, t0 + Duration::from_millis(32));
    for step in 0..30 {
        scene.step(0.016, t0 + Duration::from_millis(48 + step * 16));
    }
    let c_after = scene.cursors.get("voxy_smooth").expect("child alive");
    assert!(
        c_after.subd_ratio > 0.68,
        "SubD-3 should smooth out, got {}",
        c_after.subd_ratio
    );
}

#[rstest]
fn spring_converges_smoothly_without_overshoot() {
    let mut scene = SwarmSceneState::default();
    let rect = [0, 0, 1000, 1000];
    let t0 = Instant::now();
    let start = base_event("sculptor", 0.1, 0.1);
    scene.apply_event(start.clone(), rect, t0);
    let mut moved = start;
    moved.x = 0.6;
    moved.y = 0.5;
    moved.progress = Some(0.8);
    scene.apply_event(moved, rect, t0);

    for _ in 0..30 {
        scene.step(1.0 / 60.0, t0);
    }
    let cursor = scene.cursors.get("sculptor").expect("cursor exists");
    assert!((cursor.x - 600.0).abs() < 2.0);
    assert!((cursor.y - 500.0).abs() < 2.0);
    assert!(cursor.display_progress > 0.75);
}

#[rstest]
fn autonomous_path_and_progress_ramp_and_auto_hive_lod() {
    let mut scene = SwarmSceneState::default();
    let rect = [0, 0, 1000, 1000];
    let t0 = Instant::now();
    for i in 0..14 {
        let mut ev = base_event(&format!("agent_{i:02}"), 0.1, 0.2);
        ev.path = vec![[0.1, 0.2], [0.5, 0.4], [0.8, 0.7]];
        ev.path_duration_ms = Some(500);
        ev.progress = Some(0.1);
        ev.progress_target = Some(0.95);
        ev.progress_duration_ms = Some(500);
        scene.apply_event(ev, rect, t0);
    }
    assert_eq!(scene.effective_lod(), SwarmCursorLod::Hive);
    for _ in 0..45 {
        scene.step(1.0 / 60.0, t0);
    }
    let c = scene.cursors.get("agent_00").expect("agent_00");
    assert!((c.x - 800.0).abs() < 4.0);
    assert!((c.y - 700.0).abs() < 4.0);
    assert!(c.display_progress > 0.94);

    let mut pills = vec![
        [300, 300, 200, 44],
        [320, 310, 200, 44],
        [310, 320, 200, 44],
    ];
    resolve_pill_repulsion(&mut pills, 1920, 1080, 6, 0);
    for i in 0..pills.len() {
        for j in (i + 1)..pills.len() {
            let a = pills[i];
            let b = pills[j];
            let ox = (a[0] + a[2]).min(b[0] + b[2]) - a[0].max(b[0]);
            let oy = (a[1] + a[3]).min(b[1] + b[3]) - a[1].max(b[1]);
            assert!(
                ox <= 0 || oy <= 0,
                "pills should not overlap: {a:?} vs {b:?}"
            );
        }
    }
}

#[rstest]
fn lifecycle_state_machine_animates_enter_wait_complete_and_graceful_exit() {
    let mut scene = SwarmSceneState::default();
    let rect = [0, 0, 1280, 720];
    let t0 = Instant::now();

    // 1. Spawn enters `Entering`, ramps scale/opacity smoothly on step(), then settles to Active
    scene.apply_event(base_event("voxy", 0.5, 0.5), rect, t0);
    assert_eq!(
        scene.cursors.get("voxy").expect("spawned").lifecycle,
        CursorLifecycle::Entering
    );
    scene.step(0.016, t0 + Duration::from_millis(16));
    let entering = scene.cursors.get("voxy").expect("entering");
    assert_eq!(entering.lifecycle, CursorLifecycle::Entering);
    assert!(entering.lifecycle_scale < 0.7 && entering.opacity < 0.5);

    for i in 2..=26 {
        scene.step(0.016, t0 + Duration::from_millis(i * 16));
    }
    let active = scene.cursors.get("voxy").expect("active after enter");
    assert_eq!(active.lifecycle, CursorLifecycle::Active);
    assert!((active.opacity - 1.0).abs() < 1e-3);
    assert!((active.lifecycle_scale - 1.0).abs() < 1e-3);

    // 2. Staying idle > AUTO_WAIT_IDLE_SECS transitions automatically into Waiting state animation
    let t_wait = t0 + Duration::from_millis(2400);
    scene.step(0.016, t_wait);
    let waiting = scene.cursors.get("voxy").expect("auto waiting");
    assert_eq!(waiting.lifecycle, CursorLifecycle::Waiting);

    // 3. Done / Happy signal enters Completing state
    let mut done_ev = base_event("voxy", 0.5, 0.5);
    done_ev.signal = Some(SwarmSignalSlot {
        impression: SwarmCursorImpression::Done,
        ..Default::default()
    });
    scene.apply_event(done_ev, rect, t_wait + Duration::from_millis(20));
    let completing = scene.cursors.get("voxy").expect("completing");
    assert_eq!(completing.lifecycle, CursorLifecycle::Completing);

    // 4. `remove: true` plays graceful Exiting shrink/fade instead of instant snap-out
    let mut rm = base_event("voxy", 0.5, 0.5);
    rm.remove = true;
    let t_rm = t_wait + Duration::from_millis(80);
    scene.apply_event(rm, rect, t_rm);
    let exiting = scene.cursors.get("voxy").expect("still animating exit");
    assert_eq!(exiting.lifecycle, CursorLifecycle::Exiting);
    scene.step(0.18, t_rm + Duration::from_millis(180));
    let mid_exit = scene.cursors.get("voxy").expect("mid-exit still visible");
    assert!(mid_exit.opacity < 0.9 && mid_exit.opacity > 0.1);
    for i in 1..=20 {
        scene.step(0.02, t_rm + Duration::from_millis(180 + i * 20));
    }
    assert!(
        scene.cursors.is_empty(),
        "cursor should be pruned after exit animation finishes"
    );
}

#[rstest]
fn click_ray_hold_charge_portal_warp_and_safe_zone_patrol_work_end_to_end() {
    let mut scene = SwarmSceneState {
        target_is_fullscreen_or_topmost: true,
        ..Default::default()
    };
    let rect = [200, 100, 1280, 720];
    let t0 = Instant::now();

    // 1. Cross-window portal entry from a window to the left spawns on the left edge
    let mut warp_ev = base_event("companion", 0.5, 0.08);
    warp_ev.portal_from = Some([50.0, 320.0]);
    warp_ev.latch_anchor = Some([0.5, 0.0]);
    warp_ev.safe_zone_patrol = Some(true);
    warp_ev.thought = Some("Arrived from Maya!".into());
    warp_ev.ttl_ms = Some(30_000);
    scene.apply_event(warp_ev, rect, t0);
    let c0 = scene.cursors.get("companion").expect("spawned");
    assert!(c0.portal_edge_pos.is_some());
    assert!(
        c0.x < 30.0,
        "should spawn near left portal edge, got {}",
        c0.x
    );
    assert_eq!(c0.detail.as_deref(), Some("Arrived from Maya!"));

    // 2. Click laser ray fires toward target + auto-locks gaze + decays cleanly
    let mut click_ev = base_event("companion", 0.5, 0.08);
    click_ev.click_ray_target = Some([0.75, 0.60]);
    click_ev.ttl_ms = Some(30_000);
    scene.apply_event(click_ev, rect, t0 + Duration::from_millis(500));
    let c_ray = scene.cursors.get("companion").expect("ray active");
    assert!(c_ray.click_ray_target.is_some());
    assert!(c_ray.look_at.is_some());
    scene.step(0.6, t0 + Duration::from_millis(1100));
    assert!(
        scene
            .cursors
            .get("companion")
            .unwrap()
            .click_ray_target
            .is_none()
    );

    // 3. Press-and-hold auto-charges smoothly from initial progress toward 1.0
    let mut hold_ev = base_event("companion", 0.6, 0.5);
    hold_ev.signal = Some(SwarmSignalSlot {
        impression: SwarmCursorImpression::Hold,
        ..Default::default()
    });
    hold_ev.ttl_ms = Some(30_000);
    let t_hold = t0 + Duration::from_millis(1200);
    scene.apply_event(hold_ev, rect, t_hold);
    let p_start = scene
        .cursors
        .get("companion")
        .unwrap()
        .hold_progress
        .unwrap();
    scene.step(0.5, t_hold + Duration::from_millis(500));
    let p_mid = scene
        .cursors
        .get("companion")
        .unwrap()
        .hold_progress
        .unwrap();
    assert!(
        p_mid > p_start + 0.25,
        "hold charge should ramp up: {p_start} -> {p_mid}"
    );

    // 4. After staying idle on a maximized/topmost window, companion patrols inside safe zone
    let mut idle_ev = base_event("companion", 0.5, 0.08);
    idle_ev.safe_zone_patrol = Some(true);
    idle_ev.ttl_ms = Some(60_000);
    let t_idle = t_hold + Duration::from_millis(600);
    scene.apply_event(idle_ev, rect, t_idle);
    let start_tx = scene.cursors.get("companion").unwrap().target_x;
    for step in 1..=140 {
        scene.step(0.05, t_idle + Duration::from_millis(step * 50));
    }
    let patrolled = scene.cursors.get("companion").unwrap();
    assert_eq!(patrolled.lifecycle, CursorLifecycle::Waiting);
    assert!(
        (patrolled.target_x - start_tx).abs() > 12.0,
        "companion should patrol gently along safe zone rail"
    );
    assert!(
        patrolled.target_y <= 60.0,
        "safe zone patrol should stay near top safe inset, got {}",
        patrolled.target_y
    );
}

#[rstest]
fn dynamics_liquify_explode_permission_and_enter_exit_squash_work() {
    let mut scene = SwarmSceneState::default();
    let rect = [0, 0, 1280, 720];
    let t0 = Instant::now();

    // 1. Dynamic ballistic entrance lands and triggers elastic impact ring
    scene.apply_event(base_event("voxy", 0.5, 0.5), rect, t0);
    for step in 1..=14 {
        scene.step(0.02, t0 + Duration::from_millis(step * 20));
    }
    let after_land = scene.cursors.get("voxy").expect("alive");
    assert!(after_land.dynamics.enter_landed);
    assert!(after_land.dynamics.enter_impact_age.is_some());

    // 2. Liquify melts into wide flat puddle
    let mut liq = base_event("voxy", 0.5, 0.5);
    liq.signal = Some(SwarmSignalSlot {
        domain: SwarmSignalDomain::Dcc,
        impression: SwarmCursorImpression::Liquify,
        ..SwarmSignalSlot::default()
    });
    let t1 = t0 + Duration::from_millis(600);
    scene.apply_event(liq, rect, t1);
    for step in 1..=25 {
        scene.step(0.03, t1 + Duration::from_millis(step * 30));
    }
    let melted = scene.cursors.get("voxy").unwrap();
    assert!(melted.dynamics.melt_amount > 0.75);
    let deform = melted.dynamics.compute_deform(
        melted.elapsed_secs,
        Some(SwarmCursorImpression::Liquify),
        melted.lifecycle,
        melted.lifecycle_age,
        [ENTER_DURATION_SECS, EXIT_DURATION_SECS],
        &scene.skin.dynamics,
    );
    assert!(deform.scale_x > 1.35 && deform.scale_y < 0.75);

    // 3. Explode detonates cleanly with recoil & timers, Permission bumps & shakes
    let mut exp = base_event("voxy", 0.5, 0.5);
    exp.signal = Some(SwarmSignalSlot {
        domain: SwarmSignalDomain::Dcc,
        impression: SwarmCursorImpression::Explode,
        ..SwarmSignalSlot::default()
    });
    let t2 = t1 + Duration::from_millis(900);
    scene.apply_event(exp, rect, t2);
    scene.step(0.20, t2 + Duration::from_millis(200));
    assert!(
        scene
            .cursors
            .get("voxy")
            .unwrap()
            .dynamics
            .explode_age
            .is_some()
    );

    let mut perm = base_event("voxy", 0.5, 0.5);
    perm.signal = Some(SwarmSignalSlot {
        domain: SwarmSignalDomain::Generic,
        impression: SwarmCursorImpression::Permission,
        ..SwarmSignalSlot::default()
    });
    let t3 = t2 + Duration::from_millis(300);
    scene.apply_event(perm, rect, t3);
    let blocked = scene.cursors.get("voxy").unwrap();
    assert_eq!(blocked.mood, SwarmGoopMood::Warn);
    assert!(blocked.dynamics.permission_shake_age.is_some());

    // 4. Exiting plays anticipation crouch -> hyper-stretch supernova launch before removal
    let mut exit_ev = base_event("voxy", 0.5, 0.5);
    exit_ev.remove = true;
    let t4 = t3 + Duration::from_millis(100);
    scene.apply_event(exit_ev, rect, t4);
    scene.step(0.20, t4 + Duration::from_millis(200));
    let exiting = scene.cursors.get("voxy").unwrap();
    assert_eq!(exiting.lifecycle, CursorLifecycle::Exiting);
    assert!(exiting.dynamics.exit_launched);
}

#[rstest]
fn declarative_skin_dynamics_and_custom_fx_layers_roundtrip_and_render() {
    use dcc_cua_protocol::swarm_cursors::{
        SwarmCustomElement, SwarmElementLayer, SwarmElementMotion, SwarmElementShape,
        SwarmEnterStyle, SwarmExitStyle, SwarmFxLayerSpec,
    };

    let raw_skin = r##"{
      "schema": "dcc-cua.skin.v1",
      "id": "studio.extensible",
      "name": "Extensible Studio Bot",
      "body_shape": "diamond_prism",
      "dynamics": {
        "enter_style": "liquify_rise",
        "exit_style": "explode_out",
        "squash_intensity": 1.6,
        "vfx_scale": 1.25
      },
      "fx_layers": [
        {
          "when_impressions": ["render", "sim"],
          "element": {
            "shape": "diamond",
            "motion": "orbit",
            "layer": "foreground",
            "color": "#FACC15",
            "radius_ratio": 1.6,
            "count": 4,
            "speed": 2.2
          }
        }
      ]
    }"##;
    let skin = SwarmSkinSpec::from_json_str(raw_skin).expect("valid extensible skin");
    assert_eq!(skin.dynamics.enter_style, SwarmEnterStyle::LiquifyRise);
    assert_eq!(skin.dynamics.exit_style, SwarmExitStyle::ExplodeOut);
    assert_eq!(skin.fx_layers.len(), 1);
    assert!(skin.fx_layers[0].matches(Some(SwarmCursorImpression::Render), SwarmGoopMood::Work));
    assert!(!skin.fx_layers[0].matches(Some(SwarmCursorImpression::Click), SwarmGoopMood::Work));

    let mut ev = base_event("ext", 0.5, 0.5);
    ev.custom_fx = vec![SwarmCustomElement {
        shape: SwarmElementShape::Star,
        motion: SwarmElementMotion::Orbit,
        layer: SwarmElementLayer::Foreground,
        color: Some("#22D3EE".into()),
        radius_ratio: 1.5,
        speed: 2.0,
        count: 3,
        opacity: 0.9,
        offset: [0.0, 0.0],
    }];
    let norm = ev.normalized().expect("valid event with custom_fx");
    assert_eq!(norm.custom_fx.len(), 1);
    let mut scene = SwarmSceneState::default();
    scene.apply_settings(SwarmOverlaySettings {
        skin: Some(skin),
        ..SwarmOverlaySettings::default()
    });
    scene.apply_event(norm, [0, 0, 400, 300], Instant::now());
    assert_eq!(scene.cursors.get("ext").unwrap().custom_fx.len(), 1);
    // Verify FxLayerSpec clamping and malformed color stripping
    let bad_layer = SwarmFxLayerSpec {
        when_impressions: vec![],
        when_moods: vec![],
        element: SwarmCustomElement {
            color: Some("not-a-color".into()),
            count: 99,
            radius_ratio: 99.0,
            ..SwarmCustomElement::default()
        },
    }
    .normalized();
    assert!(bad_layer.element.color.is_none());
    assert_eq!(bad_layer.element.count, 16);
    assert!((bad_layer.element.radius_ratio - 3.2).abs() < 1e-4);
}
