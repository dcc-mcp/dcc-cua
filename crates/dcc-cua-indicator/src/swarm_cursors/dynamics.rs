//! Second-order soft-body squash-and-stretch dynamics, ballistic enter/exit
//! choreography, braking jello wobble, viscous melt, explosion recoil, and
//! permission-barrier rattle for Swarm Companions.
//!
//! Completely decoupled from Canvas drawing and Win32 APIs so all dynamics are
//! deterministic, cross-platform, and unit-testable.

use dcc_cua_protocol::swarm_cursors::{
    SwarmCursorImpression, SwarmDynamicsConfig, SwarmEnterStyle, SwarmExitStyle,
};

use super::state::CursorLifecycle;

/// Total duration of the exaggerated multi-stage `Explode` animation.
pub(crate) const EXPLODE_DURATION_SECS: f32 = 1.25;
/// Anticipation puff phase before detonation in `Explode`.
pub(crate) const EXPLODE_ANTICIPATION_SECS: f32 = 0.14;
/// Duration of the horizontal damped wall-bump rattle in `Permission`.
pub(crate) const PERMISSION_SHAKE_SECS: f32 = 0.85;
/// Duration of the ground dust/spark impact ring on dynamic Entrance landing.
pub(crate) const ENTER_IMPACT_RING_SECS: f32 = 0.42;

/// Resulting per-frame soft-body deformation applied to a companion node.
#[derive(Debug, Clone, Copy)]
pub(crate) struct DynamicDeform {
    /// Additional horizontal offset in unscaled logical pixels (recoil / shake / glitch).
    pub offset_x: f32,
    /// Additional vertical offset in unscaled logical pixels (ballistic drop / melt sink / exit zip).
    pub offset_y: f32,
    /// Horizontal scale multiplier (`> 1.0` = wide squash, `< 1.0` = narrow stretch).
    pub scale_x: f32,
    /// Vertical scale multiplier (`> 1.0` = tall stretch, `< 1.0` = flat squash).
    pub scale_y: f32,
}

impl Default for DynamicDeform {
    fn default() -> Self {
        Self {
            offset_x: 0.0,
            offset_y: 0.0,
            scale_x: 1.0,
            scale_y: 1.0,
        }
    }
}

/// Real-time 60fps second-order harmonic dynamics owned by each active companion.
#[derive(Debug, Clone)]
pub(crate) struct CompanionDynamics {
    /// Soft-body vertical stretch scalar (`0.0` = rest, `+` = tall, `-` = flat/wide squash).
    pub squash: f32,
    pub squash_vel: f32,
    /// 2D elastic recoil offset (click kickback, explosion blast recoil, wall bump).
    pub recoil_x: f32,
    pub recoil_y: f32,
    pub recoil_vx: f32,
    pub recoil_vy: f32,
    /// Previous frame travel velocity for detecting sudden braking jello overshoot.
    prev_vx: f32,
    prev_vy: f32,
    /// Viscous liquify melt factor (`0.0` = solid, `1.0` = full gooey molten puddle).
    pub melt_amount: f32,
    /// Active multi-stage explosion timer (`None` when idle).
    pub explode_age: Option<f32>,
    explode_detonated: bool,
    /// Active permission-wall bump rattle timer (`None` when idle).
    pub permission_shake_age: Option<f32>,
    /// True once the ballistic entrance drop has touched down and triggered its landing squash.
    pub enter_landed: bool,
    /// Age of the entrance landing dust/spark ring (`None` until touchdown).
    pub enter_impact_age: Option<f32>,
    /// True once the exit anticipation crouch transitioned into hyper-stretch launch.
    pub exit_launched: bool,
}

impl Default for CompanionDynamics {
    fn default() -> Self {
        Self {
            squash: 0.28, // Starts slightly stretched vertically during ballistic drop-in
            squash_vel: 0.0,
            recoil_x: 0.0,
            recoil_y: 0.0,
            recoil_vx: 0.0,
            recoil_vy: 0.0,
            prev_vx: 0.0,
            prev_vy: 0.0,
            melt_amount: 0.0,
            explode_age: None,
            explode_detonated: false,
            permission_shake_age: None,
            enter_landed: false,
            enter_impact_age: None,
            exit_launched: false,
        }
    }
}

impl CompanionDynamics {
    /// Inject a sharp volume-preserving squash/stretch velocity impulse (`+` stretches tall, `-` squashes wide).
    pub(crate) fn kick_squash(&mut self, impulse: f32) {
        self.squash_vel = (self.squash_vel + impulse).clamp(-26.0, 26.0);
    }

    /// Inject a 2D elastic recoil kickback impulse (e.g. firing a click laser or hitting a barrier).
    pub(crate) fn kick_recoil(&mut self, vx: f32, vy: f32) {
        self.recoil_vx = (self.recoil_vx + vx).clamp(-420.0, 420.0);
        self.recoil_vy = (self.recoil_vy + vy).clamp(-420.0, 420.0);
    }

    /// Trigger the exaggerated multi-stage explosion (`anticipation puff -> kaboom -> dizzy recovery`).
    pub(crate) fn trigger_explode(&mut self) {
        self.explode_age = Some(0.0);
        self.explode_detonated = false;
        self.kick_squash(5.5);
    }

    /// Trigger the horizontal damped permission-barrier wall-bump shake.
    pub(crate) fn trigger_permission_bump(&mut self) {
        self.permission_shake_age = Some(0.0);
        self.kick_recoil(-165.0, -32.0);
        self.kick_squash(-7.0);
    }

    /// Trigger a tactile micro-recoil opposite the click laser ray direction.
    pub(crate) fn trigger_laser_recoil(&mut self, dir_x: f32, dir_y: f32) {
        self.kick_recoil(-dir_x * 115.0, -dir_y * 115.0);
        self.kick_squash(-4.8);
    }

    /// Re-arm entrance touchdown dynamics when a companion enters or re-awakens.
    pub(crate) fn reset_for_enter(&mut self) {
        self.squash = 0.28;
        self.squash_vel = 0.0;
        self.enter_landed = false;
        self.enter_impact_age = None;
        self.exit_launched = false;
    }

    /// Advance all second-order soft-body springs and creative FX clocks by `dt_secs`,
    /// obeying skin-defined `SwarmDynamicsConfig` parameters.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn step(
        &mut self,
        dt: f32,
        vel: [f32; 2],
        lifecycle: CursorLifecycle,
        lifecycle_age: f32,
        lifecycle_durs: [f32; 2],
        impression: Option<SwarmCursorImpression>,
        cfg: &SwarmDynamicsConfig,
    ) {
        let [vx, vy] = vel;
        let [enter_dur, exit_dur] = lifecycle_durs;
        // 1. Detect rapid braking deceleration -> inject playful jello wobble impulse!
        let prev_spd = self.prev_vx.hypot(self.prev_vy);
        let cur_spd = vx.hypot(vy);
        if cfg.braking_wobble && prev_spd > 280.0 && (prev_spd - cur_spd) > 120.0 {
            let brake = ((prev_spd - cur_spd) / 360.0).clamp(0.25, 1.4);
            self.kick_squash(-4.8 * brake * cfg.squash_intensity);
        }
        self.prev_vx = vx;
        self.prev_vy = vy;

        // 2. Dynamic ballistic Entrance landing impact (~44% into Entering)
        if lifecycle == CursorLifecycle::Entering {
            let u = (lifecycle_age / enter_dur.max(0.05)).clamp(0.0, 1.0);
            if u >= 0.44 && !self.enter_landed {
                self.enter_landed = true;
                if cfg.enter_style == SwarmEnterStyle::BallisticBounce {
                    self.enter_impact_age = Some(0.0);
                    self.squash = -0.34 * cfg.squash_intensity;
                    self.squash_vel = 6.2 * cfg.squash_intensity;
                }
            }
        }
        if let Some(ref mut age) = self.enter_impact_age {
            *age += dt;
            if *age >= ENTER_IMPACT_RING_SECS {
                self.enter_impact_age = None;
            }
        }

        // 3. Dynamic Exiting choreography obeying `cfg.exit_style`
        if lifecycle == CursorLifecycle::Exiting {
            let u = (lifecycle_age / exit_dur.max(0.05)).clamp(0.0, 1.0);
            match cfg.exit_style {
                SwarmExitStyle::SupernovaPop => {
                    if u < 0.28 {
                        let c = u / 0.28;
                        self.squash = -0.32 * c * cfg.squash_intensity;
                        self.squash_vel = 0.0;
                    } else if !self.exit_launched {
                        self.exit_launched = true;
                        self.squash = 0.56 * cfg.squash_intensity;
                        self.squash_vel = 8.5 * cfg.squash_intensity;
                    }
                }
                SwarmExitStyle::ExplodeOut => {
                    if !self.exit_launched {
                        self.exit_launched = true;
                        self.trigger_explode();
                    }
                }
                SwarmExitStyle::MeltAway => {
                    self.melt_amount = (self.melt_amount + dt * 5.0).min(1.0);
                    self.exit_launched = true;
                }
                SwarmExitStyle::ShrinkFade | SwarmExitStyle::None => {
                    self.exit_launched = true;
                }
            }
        } else {
            self.exit_launched = false;
        }

        // 4. Viscous Liquify melt spring (`0.0 <-> 1.0`) with bouncy re-solidification
        let target_melt = if impression == Some(SwarmCursorImpression::Liquify)
            || (lifecycle == CursorLifecycle::Entering
                && cfg.enter_style == SwarmEnterStyle::LiquifyRise
                && lifecycle_age < enter_dur * 0.65)
            || (lifecycle == CursorLifecycle::Exiting && cfg.exit_style == SwarmExitStyle::MeltAway)
        {
            1.0
        } else {
            0.0
        };
        let prev_melt = self.melt_amount;
        let melt_rate = if target_melt > prev_melt { 4.2 } else { 7.5 };
        self.melt_amount += (target_melt - self.melt_amount) * (dt * melt_rate).min(1.0);
        if prev_melt > 0.35 && target_melt == 0.0 && self.melt_amount <= 0.35 {
            self.kick_squash(8.0 * cfg.squash_intensity);
        }

        // 5. Multi-stage Explode clock & detonation impulse
        if let Some(age) = self.explode_age {
            let next_age = age + dt;
            if next_age >= EXPLODE_DURATION_SECS {
                self.explode_age = None;
            } else {
                self.explode_age = Some(next_age);
            }
            if next_age >= EXPLODE_ANTICIPATION_SECS && !self.explode_detonated {
                self.explode_detonated = true;
                self.kick_squash(-11.5 * cfg.squash_intensity);
                self.kick_recoil(0.0, -180.0 * cfg.recoil_intensity);
            }
        }

        // 6. Permission wall-bump rattle clock
        if let Some(ref mut age) = self.permission_shake_age {
            *age += dt;
            if *age >= PERMISSION_SHAKE_SECS {
                self.permission_shake_age = None;
            }
        }

        // 7. Integrate 2nd-order soft-body squash spring using skin stiffness & damping
        let rest_squash = if let Some(age) = self.explode_age
            && age < EXPLODE_ANTICIPATION_SECS
        {
            0.24 * cfg.squash_intensity
        } else {
            0.0
        };
        let k_sq = cfg.squash_stiffness;
        let c_sq = cfg.squash_damping;
        let acc_sq = -k_sq * (self.squash - rest_squash) - c_sq * self.squash_vel;
        self.squash_vel += acc_sq * dt;
        self.squash = (self.squash + self.squash_vel * dt).clamp(-0.55, 0.78);

        // 8. Integrate 2nd-order 2D recoil spring
        let k_rec = 190.0f32;
        let c_rec = 15.0f32;
        let acc_rx = -k_rec * self.recoil_x - c_rec * self.recoil_vx;
        let acc_ry = -k_rec * self.recoil_y - c_rec * self.recoil_vy;
        self.recoil_vx += acc_rx * dt;
        self.recoil_vy += acc_ry * dt;
        self.recoil_x = (self.recoil_x + self.recoil_vx * dt).clamp(-36.0, 36.0);
        self.recoil_y = (self.recoil_y + self.recoil_vy * dt).clamp(-36.0, 36.0);
    }

    /// Compute combined per-frame deformation offsets & anisotropic scale multipliers
    /// for `CompanionNode::from_cursor`.
    #[must_use]
    pub(crate) fn compute_deform(
        &self,
        elapsed_secs: f32,
        impression: Option<SwarmCursorImpression>,
        lifecycle: CursorLifecycle,
        lifecycle_age: f32,
        lifecycle_durs: [f32; 2],
        cfg: &SwarmDynamicsConfig,
    ) -> DynamicDeform {
        let [enter_dur, exit_dur] = lifecycle_durs;
        let mut out = DynamicDeform {
            offset_x: self.recoil_x * cfg.recoil_intensity,
            offset_y: self.recoil_y * cfg.recoil_intensity,
            scale_x: 1.0,
            scale_y: 1.0,
        };

        // Soft-body volume-preserving squash-and-stretch (`scale_x * scale_y ≈ 1.0`)
        let q = self.squash * cfg.squash_intensity.clamp(0.0, 2.0);
        let sy = (1.0 + q).clamp(0.46, 1.75);
        let sx = (1.0 / (1.0 + q * 0.85)).clamp(0.46, 1.75);
        out.scale_x *= sx;
        out.scale_y *= sy;

        // Ballistic parabolic Entrance drop-in offset (active once live ticks advance past t=0)
        if lifecycle == CursorLifecycle::Entering
            && lifecycle_age > 0.0
            && cfg.enter_style == SwarmEnterStyle::BallisticBounce
        {
            let u = (lifecycle_age / enter_dur.max(0.05)).clamp(0.0, 1.0);
            if u < 0.44 {
                let d = 1.0 - (u / 0.44);
                out.offset_y -= d * d * 42.0;
            } else {
                let b = (u - 0.44) / 0.56;
                out.offset_y -= (b * std::f32::consts::PI).sin() * (1.0 - b) * 14.0;
            }
        }

        // Exiting anticipation crouch + upward hyper-warp launch (`SupernovaPop`)
        if lifecycle == CursorLifecycle::Exiting && cfg.exit_style == SwarmExitStyle::SupernovaPop {
            let u = (lifecycle_age / exit_dur.max(0.05)).clamp(0.0, 1.0);
            if u < 0.28 {
                let c = u / 0.28;
                out.offset_y += c * 7.5;
            } else {
                let launch = (u - 0.28) / 0.72;
                out.offset_y -= launch * launch * 44.0;
            }
        }

        // Viscous Liquify melt puddle deformation (wide, flat, glistening slump)
        if self.melt_amount > 0.01 {
            let m = self.melt_amount;
            let wobble = (elapsed_secs * 5.2).sin() * 0.045 * m;
            out.scale_x *= 1.0 + 0.66 * m + wobble;
            out.scale_y *= 1.0 - 0.46 * m - wobble * 0.6;
            out.offset_y += 10.5 * m;
        }

        // Explosion anticipation puff & post-blast dizzy wobble
        if let Some(age) = self.explode_age {
            if age < EXPLODE_ANTICIPATION_SECS {
                let u = age / EXPLODE_ANTICIPATION_SECS;
                let puff = 1.0 + 0.30 * u;
                out.scale_x *= puff;
                out.scale_y *= puff;
                out.offset_x += (elapsed_secs * 62.0).sin() * 3.5 * u;
            } else {
                let post = ((age - EXPLODE_ANTICIPATION_SECS) / 0.65).clamp(0.0, 1.0);
                let damp = (1.0 - post) * (1.0 - post);
                out.offset_x += (elapsed_secs * 34.0).sin() * 6.5 * damp;
            }
        }

        // Permission barrier horizontal damped rattle ("nope / blocked!")
        if let Some(age) = self.permission_shake_age {
            let t = (age / PERMISSION_SHAKE_SECS).clamp(0.0, 1.0);
            let damp = (1.0 - t) * (1.0 - t);
            out.offset_x += (age * 42.0).sin() * 11.5 * damp;
        } else if impression == Some(SwarmCursorImpression::Permission) {
            // Gentle cautious breathing recoil in front of the lock barrier
            out.offset_x -= (elapsed_secs * 4.5).sin().abs() * 2.5;
        }

        // Glitch chromatic micro-jitter
        if impression == Some(SwarmCursorImpression::Glitch) {
            let step = (elapsed_secs * 28.0).floor();
            let jitter_x = ((step * 17.3).sin()) * 4.2;
            let jitter_y = ((step * 31.7).cos()) * 1.8;
            out.offset_x += jitter_x;
            out.offset_y += jitter_y;
        }

        out
    }
}
