//! Independent UI animation layer for the Windows execution frame.
//!
//! Separates static window geometry/region (`GeometryLayer`) and GDI surface
//! content (`ContentLayer`) from compositor-only opacity animation
//! (`OpacityPulseLayer`). Pure animation ticks update only
//! `SetLayeredWindowAttributes(..., LWA_ALPHA)` in DWM without triggering
//! whole-panel `WM_PAINT` / `InvalidateRect` / `SetWindowRgn` repaints.

use crate::theme_tokens;

const LAYER_ALPHA_MAX: u8 = theme_tokens::FRAME_ALPHA_MAX;
const LAYER_ALPHA_MIN: u8 = theme_tokens::FRAME_ALPHA_MAX.saturating_sub(68);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum LayerVisualState {
    Hidden,
    Observing,
    Acting,
    Paused,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct LayerUpdatePlan {
    /// Geometry or clipping region changed (requires `SetWindowPos` / `SetWindowRgn`).
    pub(super) repaint_geometry: bool,
    /// Visual state / brush color changed (requires content invalidation).
    pub(super) repaint_content: bool,
    /// Compositor-only layered opacity changed (requires only `SetLayeredWindowAttributes`).
    pub(super) update_compositor_alpha: Option<u8>,
}

impl LayerUpdatePlan {
    #[allow(dead_code)]
    #[must_use]
    pub(super) const fn is_noop(self) -> bool {
        !self.repaint_geometry && !self.repaint_content && self.update_compositor_alpha.is_none()
    }
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(super) struct AnimationLayerStats {
    pub(super) full_repaints: u64,
    pub(super) compositor_only_updates: u64,
    pub(super) skipped_noop_ticks: u64,
}

/// Decouples compositor opacity pulse ticks from panel geometry and content
/// repaints so stationary overlays never force whole-panel GDI redraws.
#[derive(Debug)]
pub(super) struct AnimationLayerState {
    visual_state: LayerVisualState,
    geometry_signature: Option<(i32, i32, i32, i32, u32)>,
    current_alpha: u8,
    phase_step: u16,
    reduced_motion: bool,
    stats: AnimationLayerStats,
}

impl AnimationLayerState {
    const PULSE_PERIOD_STEPS: u16 = 48;

    #[must_use]
    pub(super) const fn new(reduced_motion: bool) -> Self {
        Self {
            visual_state: LayerVisualState::Hidden,
            geometry_signature: None,
            current_alpha: LAYER_ALPHA_MAX,
            phase_step: 0,
            reduced_motion,
            stats: AnimationLayerStats {
                full_repaints: 0,
                compositor_only_updates: 0,
                skipped_noop_ticks: 0,
            },
        }
    }

    #[allow(dead_code)]
    #[must_use]
    pub(super) const fn stats(&self) -> AnimationLayerStats {
        self.stats
    }

    #[allow(dead_code)]
    #[must_use]
    pub(super) const fn current_alpha(&self) -> u8 {
        self.current_alpha
    }

    /// Plan minimal updates for one UI tick. Pure pulse steps never request
    /// geometry or content repaints.
    pub(super) fn tick(
        &mut self,
        visual_state: LayerVisualState,
        geometry_signature: Option<(i32, i32, i32, i32, u32)>,
    ) -> LayerUpdatePlan {
        let repaint_geometry = self.geometry_signature != geometry_signature;
        let repaint_content = self.visual_state != visual_state;
        self.geometry_signature = geometry_signature;
        self.visual_state = visual_state;

        let target_alpha = match visual_state {
            LayerVisualState::Hidden => LAYER_ALPHA_MAX,
            LayerVisualState::Paused => LAYER_ALPHA_MIN,
            LayerVisualState::Observing | LayerVisualState::Acting => {
                if self.reduced_motion {
                    LAYER_ALPHA_MAX
                } else {
                    self.phase_step = (self.phase_step + 1) % Self::PULSE_PERIOD_STEPS;
                    triangle_pulse_alpha(
                        self.phase_step,
                        Self::PULSE_PERIOD_STEPS,
                        LAYER_ALPHA_MIN,
                        LAYER_ALPHA_MAX,
                    )
                }
            }
        };

        let update_compositor_alpha = (target_alpha != self.current_alpha).then_some(target_alpha);
        if let Some(alpha) = update_compositor_alpha {
            self.current_alpha = alpha;
        }

        let plan = LayerUpdatePlan {
            repaint_geometry,
            repaint_content,
            update_compositor_alpha,
        };
        if plan.repaint_geometry || plan.repaint_content {
            self.stats.full_repaints = self.stats.full_repaints.saturating_add(1);
        } else if plan.update_compositor_alpha.is_some() {
            self.stats.compositor_only_updates =
                self.stats.compositor_only_updates.saturating_add(1);
        } else {
            self.stats.skipped_noop_ticks = self.stats.skipped_noop_ticks.saturating_add(1);
        }
        plan
    }
}

const fn triangle_pulse_alpha(step: u16, period: u16, min_alpha: u8, max_alpha: u8) -> u8 {
    let half = period / 2;
    let dist = if step <= half { step } else { period - step };
    let span = (max_alpha.saturating_sub(min_alpha)) as u32;
    let offset = (span * dist as u32) / half as u32;
    min_alpha.saturating_add(offset as u8)
}

#[cfg(test)]
mod tests;
