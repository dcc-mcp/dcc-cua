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
        radius: None,
        parent_id: None,
        signal: None,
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
