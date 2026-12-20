use rstest::rstest;

use super::*;

#[rstest]
fn animation_ticks_update_compositor_alpha_without_whole_panel_repaints() {
    let mut layer = AnimationLayerState::new(false);
    let geom = Some((40, 80, 1200, 800, 192));

    // Initial transition paints geometry and content once.
    let first = layer.tick(LayerVisualState::Acting, geom);
    assert!(first.repaint_geometry);
    assert!(first.repaint_content);
    assert_eq!(layer.stats().full_repaints, 1);

    // Subsequent stationary animation ticks must ONLY touch compositor alpha.
    for _ in 0..30 {
        let plan = layer.tick(LayerVisualState::Acting, geom);
        assert!(!plan.repaint_geometry);
        assert!(!plan.repaint_content);
        assert!((LAYER_ALPHA_MIN..=LAYER_ALPHA_MAX).contains(&layer.current_alpha()));
    }
    assert_eq!(layer.stats().full_repaints, 1);
    assert!(layer.stats().compositor_only_updates >= 20);
}

#[rstest]
fn reduced_motion_stationary_ticks_are_strict_noops() {
    let mut layer = AnimationLayerState::new(true);
    let geom = Some((0, 0, 1920, 1080, 96));

    let first = layer.tick(LayerVisualState::Observing, geom);
    assert!(first.repaint_geometry);
    for _ in 0..10 {
        let plan = layer.tick(LayerVisualState::Observing, geom);
        assert!(plan.is_noop());
    }
    assert_eq!(layer.stats().full_repaints, 1);
    assert_eq!(layer.stats().compositor_only_updates, 0);
    assert_eq!(layer.stats().skipped_noop_ticks, 10);
}
