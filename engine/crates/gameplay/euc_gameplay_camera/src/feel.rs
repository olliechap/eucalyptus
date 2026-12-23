//! Shooter feel on a rig (GAME-70): steps smoothed, a dip on landing, a kick as a gun fires, a
//! wider view at speed, and a tall screen's framing.
//!
//! Each is an option in [`CameraFeel`], off until a game turns it on, and works in both camera
//! modes. All of it is cosmetic, as shake is: it moves the camera and its field of view, never
//! the rig's look, the aim or `PawnInput`, and in third person it moves the point the sweep
//! starts from, so the camera stays out of walls. The dip, the kick and the widening are drawn
//! at the player's shake scale, and reduced motion turns them off; step smoothing makes the
//! view calmer, and the framing is not motion, so both stay.
//!
//! The springs and eases are stepped with their exact solutions, so a rig drawn at 30 frames a
//! second and one at 240 follow the same curve.

use euc_math::{det, Vec3};
use euc_physics::serde_math;
use serde::{Deserialize, Serialize};

use crate::CameraError;

/// What a rig does besides follow. The default does nothing; [`CameraFeel::shooter`] is a
/// starting point with everything on.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CameraFeel {
    pub steps: Option<StepSmoothing>,
    pub landing: Option<LandingDip>,
    pub kick: Option<KickFeel>,
    pub speed_fov: Option<SpeedFov>,
    pub tall_screen: Option<TallScreen>,
}

/// Glides the camera over stairs and curbs instead of jumping with the feet.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct StepSmoothing {
    /// Seconds for the camera to catch up with the feet.
    pub time_s: f32,
    /// The tallest step smoothed, metres, and the most the camera may trail the feet. A larger
    /// jump in one frame is not a step and is followed at once.
    pub max_step_m: f32,
}

impl Default for StepSmoothing {
    fn default() -> Self {
        Self {
            time_s: 0.08,
            max_step_m: 0.5,
        }
    }
}

/// Dips the camera as the pawn lands, deeper from a faster fall.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct LandingDip {
    /// The slowest fall that dips, metres a second: a step off a curb does not.
    pub min_fall_mps: f32,
    /// Metres of dip for each metre a second of fall above that.
    pub m_per_mps: f32,
    /// The deepest dip, metres, before the player's shake scale (up to twice).
    pub max_m: f32,
    /// Seconds from the landing to the bottom of the dip. It is back up in about six times that.
    pub bottom_s: f32,
}

impl Default for LandingDip {
    fn default() -> Self {
        Self {
            min_fall_mps: 3.0,
            m_per_mps: 0.02,
            max_m: 0.25,
            bottom_s: 0.07,
        }
    }
}

/// Lets [`CameraRig::kick`](crate::CameraRig::kick) kick the view, and bounds it, before the
/// player's shake scale (up to twice).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct KickFeel {
    /// Seconds from a kick to its peak. The view is back in about six times that.
    pub peak_s: f32,
    /// The furthest many kicks together turn the view on each axis, degrees.
    pub max_deg: f32,
    /// The furthest they push the camera back, metres.
    pub max_back_m: f32,
}

impl Default for KickFeel {
    fn default() -> Self {
        Self {
            peak_s: 0.03,
            max_deg: 6.0,
            max_back_m: 0.2,
        }
    }
}

/// One kick at its peak, such as a shot. Kicks close together add up, to [`KickFeel`]'s bounds.
/// It turns the view only; the aim and the recoil the simulation uses are the weapon's.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Kick {
    /// Up, degrees.
    pub pitch_deg: f32,
    /// To the right, degrees.
    pub yaw_deg: f32,
    /// The camera's push back, metres. Third person only.
    pub back_m: f32,
}

/// Widens the field of view as the followed thing speeds up over the ground.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SpeedFov {
    /// The speed it starts to widen at, metres a second: a little over the walk.
    pub from_mps: f32,
    /// The speed it is widest at.
    pub to_mps: f32,
    /// Degrees added there. Aiming takes them away again.
    pub add_deg: f32,
    /// Seconds for the view to follow a change of speed.
    pub time_s: f32,
}

impl Default for SpeedFov {
    fn default() -> Self {
        Self {
            from_mps: 4.0,
            to_mps: 9.0,
            add_deg: 8.0,
            time_s: 0.25,
        }
    }
}

/// Reframes for a screen taller than it is wide, such as a phone held upright. The field of
/// view is vertical, so on a tall screen the same number shows a narrow slice of the world:
/// this widens it until enough shows from side to side, and moves the camera back.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TallScreen {
    /// The least the view shows from side to side, degrees. An aimed view narrows it by the
    /// same share as it narrows the field of view, so aiming still zooms.
    pub min_across_deg: f32,
    /// The widest the vertical field of view goes for it, degrees.
    pub max_fov_deg: f32,
    /// What the follow distance is multiplied by on a 9:16 screen or a taller one; a squarer
    /// screen gets part of it, and one at least as wide as it is tall none.
    pub distance_scale: f32,
}

impl Default for TallScreen {
    fn default() -> Self {
        Self {
            min_across_deg: 50.0,
            max_fov_deg: 90.0,
            distance_scale: 1.25,
        }
    }
}

/// The width over height [`TallScreen::distance_scale`] is whole at.
const TALL_ASPECT: f32 = 9.0 / 16.0;

/// The least a spring's time or a speed range counts as, so values no one checked still give a
/// finite view.
const MIN_TIME_S: f32 = 1e-3;

impl CameraFeel {
    /// Everything on, at its defaults.
    pub fn shooter() -> Self {
        Self {
            steps: Some(StepSmoothing::default()),
            landing: Some(LandingDip::default()),
            kick: Some(KickFeel::default()),
            speed_fov: Some(SpeedFov::default()),
            tall_screen: Some(TallScreen::default()),
        }
    }

    pub(crate) fn validate(&self) -> Result<(), CameraError> {
        let steps = self.steps.unwrap_or_default();
        let landing = self.landing.unwrap_or_default();
        let kick = self.kick.unwrap_or_default();
        let speed = self.speed_fov.unwrap_or_default();
        let tall = self.tall_screen.unwrap_or_default();
        let at_least_zero = [
            steps.time_s,
            steps.max_step_m,
            landing.min_fall_mps,
            landing.m_per_mps,
            landing.max_m,
            kick.max_deg,
            kick.max_back_m,
            speed.from_mps,
            speed.time_s,
        ];
        if at_least_zero.iter().any(|v| !v.is_finite() || *v < 0.0) {
            return Err(CameraError::Invalid(
                "camera feel values must be 0 or more".into(),
            ));
        }
        let above_zero = [landing.bottom_s, kick.peak_s, tall.distance_scale];
        if above_zero.iter().any(|v| !v.is_finite() || *v <= 0.0) {
            return Err(CameraError::Invalid(
                "landing and kick times and the tall screen's distance scale must be above 0"
                    .into(),
            ));
        }
        if !speed.add_deg.is_finite() || !speed.to_mps.is_finite() || speed.to_mps <= speed.from_mps
        {
            return Err(CameraError::Invalid(
                "the speed the view is widest at must be above the one it starts at".into(),
            ));
        }
        let fov = 1.0..=179.0;
        if !fov.contains(&tall.min_across_deg) || !fov.contains(&tall.max_fov_deg) {
            return Err(CameraError::Invalid(
                "tall screen fields of view out of range".into(),
            ));
        }
        Ok(())
    }
}

/// How the followed thing moves this frame.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct CameraMotion {
    /// The height of its feet where it is drawn, metres.
    pub feet_y: f64,
    #[serde(with = "serde_math::vec3")]
    pub velocity: Vec3,
    pub grounded: bool,
}

/// A value pulled back to 0 without swinging past it (critically damped).
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
struct Spring {
    x: f32,
    v: f32,
}

impl Spring {
    /// A push that takes a spring at rest to `amount`, `peak_s` seconds from now.
    fn push(&mut self, amount: f32, peak_s: f32) {
        if amount.is_finite() {
            self.v += amount * std::f32::consts::E / peak_s.max(MIN_TIME_S);
        }
    }

    /// Moves on by `dt`: the exact solution, so the frame rate does not change the curve.
    fn step(&mut self, dt: f32, peak_s: f32, max: f32) {
        let w = 1.0 / peak_s.max(MIN_TIME_S);
        let max = max.max(0.0);
        let c = self.v + w * self.x;
        let e = det::exp(-w * dt);
        self.x = ((self.x + c * dt) * e).clamp(-max, max);
        self.v = (self.v - w * c * dt) * e;
        // At rest it is exactly 0, so a camera nothing pushes draws the same bits as one with
        // no feel.
        if self.x.abs() < 1e-6 && self.v.abs() < 1e-5 {
            *self = Self::default();
        }
    }
}

/// Where a rig's feel is: what [`CameraFeel`] moves from frame to frame. A cut clears it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CameraFeelState {
    last: Option<CameraMotion>,
    /// How far the camera trails the feet up (below them, negative) or down (above them).
    step_m: f32,
    /// How far it is dipped, metres down.
    dip: Spring,
    pitch: Spring,
    yaw: Spring,
    back: Spring,
    fov_deg: f32,
}

/// What a rig's feel adds this frame.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct FeelOffset {
    pub up_m: f32,
    pub back_m: f32,
    /// Radians, up and to the right.
    pub pitch: f32,
    pub yaw: f32,
    pub fov_deg: f32,
}

impl CameraFeelState {
    pub(crate) fn kick(&mut self, feel: &KickFeel, kick: Kick) {
        self.pitch.push(kick.pitch_deg, feel.peak_s);
        self.yaw.push(kick.yaw_deg, feel.peak_s);
        self.back.push(kick.back_m, feel.peak_s);
    }

    /// Moves everything on by `dt` seconds and returns what it adds, the dip, the kick and the
    /// widening at `scale`.
    pub(crate) fn step(
        &mut self,
        feel: &CameraFeel,
        motion: Option<&CameraMotion>,
        dt: f32,
        scale: f32,
    ) -> FeelOffset {
        let dt = if dt.is_finite() { dt.max(0.0) } else { 0.0 };
        let motion = motion.filter(|m| m.feet_y.is_finite() && m.velocity.length().is_finite());
        let last = std::mem::replace(&mut self.last, motion.copied());
        // Springs and trailing first, then this frame's landing: it shows from the next frame,
        // at any frame rate.
        match feel.steps {
            Some(steps) if steps.time_s > 0.0 => self.trail(&steps, last, motion, dt),
            _ => self.step_m = 0.0,
        }
        match feel.landing {
            Some(landing) => {
                self.dip.step(dt, landing.bottom_s, landing.max_m);
                if let (Some(last), Some(now)) = (last, motion)
                    && !last.grounded
                    && now.grounded
                {
                    let fall = -last.velocity.y - landing.min_fall_mps;
                    let depth = (fall * landing.m_per_mps).min(landing.max_m).max(0.0);
                    self.dip.push(depth, landing.bottom_s);
                }
            }
            None => self.dip = Spring::default(),
        }
        match feel.kick {
            Some(kick) => {
                self.pitch.step(dt, kick.peak_s, kick.max_deg);
                self.yaw.step(dt, kick.peak_s, kick.max_deg);
                self.back.step(dt, kick.peak_s, kick.max_back_m);
            }
            None => {
                self.pitch = Spring::default();
                self.yaw = Spring::default();
                self.back = Spring::default();
            }
        }
        match feel.speed_fov {
            Some(speed) => {
                let ground =
                    motion.map_or(0.0, |m| Vec3::new(m.velocity.x, 0.0, m.velocity.z).length());
                let share =
                    (ground - speed.from_mps) / (speed.to_mps - speed.from_mps).max(MIN_TIME_S);
                let target = speed.add_deg * share.clamp(0.0, 1.0);
                let kept = if speed.time_s > 0.0 {
                    det::exp(-dt / speed.time_s)
                } else {
                    0.0
                };
                self.fov_deg = target + (self.fov_deg - target) * kept;
                if (self.fov_deg - target).abs() < 1e-4 {
                    self.fov_deg = target;
                }
            }
            None => self.fov_deg = 0.0,
        }
        FeelOffset {
            up_m: self.step_m - self.dip.x * scale,
            back_m: self.back.x * scale,
            pitch: (self.pitch.x * scale).to_radians(),
            yaw: (self.yaw.x * scale).to_radians(),
            fov_deg: self.fov_deg * scale,
        }
    }

    fn trail(
        &mut self,
        steps: &StepSmoothing,
        last: Option<CameraMotion>,
        now: Option<&CameraMotion>,
        dt: f32,
    ) {
        let max = steps.max_step_m.max(0.0);
        if dt <= 0.0 {
            // No time to catch up in: the whole of a step is still ahead.
            if let Some(rise) = rise(steps, last, now) {
                self.step_m = (self.step_m - rise).clamp(-max, max);
            }
            return;
        }
        let kept = det::exp(-dt / steps.time_s);
        // The feet's rise is spread over the frame, which makes a ramp's trail the same at any
        // frame rate.
        let rise = rise(steps, last, now).unwrap_or(0.0);
        let behind = rise * steps.time_s / dt * (1.0 - kept);
        self.step_m = (self.step_m * kept - behind).clamp(-max, max);
        if self.step_m.abs() < 1e-5 {
            self.step_m = 0.0;
        }
    }
}

/// How far walking feet rose since the last frame. `None` in the air, and for a jump too large
/// to be a step.
fn rise(
    steps: &StepSmoothing,
    last: Option<CameraMotion>,
    now: Option<&CameraMotion>,
) -> Option<f32> {
    let (last, now) = (last?, now?);
    let rise = (now.feet_y - last.feet_y) as f32;
    (last.grounded && now.grounded && rise.abs() <= steps.max_step_m).then_some(rise)
}

impl TallScreen {
    /// The vertical field of view and the distance scale on a screen `aspect` wide for its
    /// height, for a view of `fov_deg` that is `hip_fov_deg` when not aimed.
    pub(crate) fn frame(&self, aspect: f32, fov_deg: f32, hip_fov_deg: f32) -> (f32, f32) {
        if !aspect.is_finite() || aspect <= 0.0 || aspect >= 1.0 {
            return (fov_deg, 1.0);
        }
        let half = |deg: f32| det::tan(deg.to_radians() * 0.5);
        let across = (self.min_across_deg * fov_deg / hip_fov_deg).clamp(1.0, 179.0);
        let needed = 2.0 * det::atan2(half(across), aspect).to_degrees();
        let fov = fov_deg.max(needed.min(self.max_fov_deg));
        let t = ((1.0 - aspect) / (1.0 - TALL_ASPECT)).min(1.0);
        (fov, 1.0 + (self.distance_scale - 1.0) * t)
    }
}
