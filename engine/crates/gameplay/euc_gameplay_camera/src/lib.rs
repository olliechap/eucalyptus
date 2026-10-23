//! Camera rigs (GAME-12): a third-person follow camera with an over-the-shoulder aiming rig, and
//! a first-person mode.
//!
//! The rig follows a point, normally a pawn's feet: 3.2 m back, 0.55 m off the right shoulder and
//! no rotational lag by default. A sphere sweep pulls it in front of walls; geometry on layers
//! left out of `collision_layers`, such as an open lattice, does not pull it in. With
//! [`CameraParams::aim`] set, holding aim blends the rig in to the aiming distance, shoulder,
//! height and field of view, and [`CameraRig::swap_shoulder`] moves it to the other shoulder over
//! `shoulder_swap_s`; the sweep keeps both out of walls. Without `aim`, the rig never zooms.
//!
//! The crate knows nothing of pawns or controllers: gameplay's `gameplay.camera` system passes
//! the feet, look, crouch and aim in, so spectator, replay and photo cameras can use the same rigs.

use euc_ecs::{Component, Entity};
use euc_math::{Quat, Vec3, WorldPos};
use euc_physics::{serde_math, LayerMask, QueryFilter, SceneQuery, ShapeRef};
use serde::{Deserialize, Serialize};

/// Camera parameters that make no sense.
#[derive(thiserror::Error, Debug, Clone, PartialEq)]
pub enum CameraError {
    #[error("{0}")]
    Invalid(String),
}

/// Which shoulder the third-person camera looks over.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Shoulder {
    #[default]
    Right,
    Left,
}

impl Shoulder {
    /// +1 for the right shoulder, -1 for the left.
    pub fn sign(self) -> f32 {
        match self {
            Shoulder::Right => 1.0,
            Shoulder::Left => -1.0,
        }
    }

    pub fn other(self) -> Self {
        match self {
            Shoulder::Right => Shoulder::Left,
            Shoulder::Left => Shoulder::Right,
        }
    }
}

/// The over-the-shoulder aiming rig: where the camera sits while the pawn aims.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AimParams {
    /// Distance behind the pivot while aiming, metres.
    pub follow_distance: f32,
    /// Sideways offset to the shoulder while aiming, metres.
    pub shoulder_offset: f32,
    /// Pivot height above the feet while aiming, metres.
    pub pivot_height: f32,
    /// Field of view while aiming, degrees. First person zooms to it too.
    pub fov_deg: f32,
    /// Seconds to blend in to the aim and back out.
    pub blend_s: f32,
}

impl Default for AimParams {
    fn default() -> Self {
        Self {
            follow_distance: 1.4,
            shoulder_offset: 0.7,
            pivot_height: 1.6,
            fov_deg: 55.0,
            blend_s: 0.12,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum CameraMode {
    ThirdPerson,
    FirstPerson,
}

/// Camera feel numbers. The defaults are the feel spec's template defaults.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CameraParams {
    /// Distance behind the pivot, metres.
    pub follow_distance: f32,
    /// Sideways offset to the right shoulder, metres.
    pub shoulder_offset: f32,
    /// Pivot height above the feet, metres.
    pub pivot_height: f32,
    /// Seconds for the view to catch up with the look input. 0 is no lag.
    pub rotation_lag: f32,
    pub fov_deg: f32,
    /// First-person eye height above the feet, metres.
    pub eye_height: f32,
    /// How far the pivot and eye drop when crouched, metres.
    pub crouch_drop: f32,
    /// Radius of the sweep that keeps the camera out of walls.
    pub collision_radius: f32,
    /// Collision layers that sweep hits. Leave out geometry the camera may pass through, such
    /// as an open lattice whose collider is its solid outline.
    pub collision_layers: LayerMask,
    pub min_pitch_deg: f32,
    pub max_pitch_deg: f32,
    /// The aiming rig. `None` (the default) never zooms, whatever the pawn does.
    pub aim: Option<AimParams>,
    /// Seconds to move to the other shoulder.
    pub shoulder_swap_s: f32,
}

impl Default for CameraParams {
    fn default() -> Self {
        Self {
            follow_distance: 3.2,
            shoulder_offset: 0.55,
            pivot_height: 1.6,
            rotation_lag: 0.0,
            fov_deg: 70.0,
            eye_height: 1.65,
            crouch_drop: 0.7,
            collision_radius: 0.2,
            collision_layers: LayerMask::ALL,
            min_pitch_deg: -70.0,
            max_pitch_deg: 70.0,
            aim: None,
            shoulder_swap_s: 0.15,
        }
    }
}

impl CameraParams {
    pub fn validate(&self) -> Result<(), CameraError> {
        let aim = self.aim.unwrap_or_default();
        let all = [
            self.follow_distance,
            self.shoulder_offset,
            self.pivot_height,
            self.rotation_lag,
            self.fov_deg,
            self.eye_height,
            self.crouch_drop,
            self.collision_radius,
            self.min_pitch_deg,
            self.max_pitch_deg,
            self.shoulder_swap_s,
            aim.follow_distance,
            aim.shoulder_offset,
            aim.pivot_height,
            aim.fov_deg,
            aim.blend_s,
        ];
        if all.iter().any(|v| !v.is_finite()) {
            return Err(CameraError::Invalid("values must be finite".into()));
        }
        if self.follow_distance < 0.0
            || self.rotation_lag < 0.0
            || self.collision_radius <= 0.0
            || self.shoulder_swap_s < 0.0
            || aim.follow_distance < 0.0
            || aim.blend_s < 0.0
        {
            return Err(CameraError::Invalid(
                "distances, lag and blend times must be 0 or more".into(),
            ));
        }
        let fov = 1.0..=179.0;
        if !fov.contains(&self.fov_deg)
            || !fov.contains(&aim.fov_deg)
            || self.min_pitch_deg > self.max_pitch_deg
        {
            return Err(CameraError::Invalid(
                "fov or pitch limits out of range".into(),
            ));
        }
        Ok(())
    }
}

/// Put on a controller (or any entity) to get a [`CameraView`] each tick.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CameraRig {
    pub mode: CameraMode,
    pub params: CameraParams,
    /// The pawn to follow. `None` follows the controller's possessed pawn.
    #[serde(with = "serde_math::opt_entity")]
    pub target: Option<Entity>,
    pub yaw: f32,
    pub pitch: f32,
    pub started: bool,
    /// World-space offset added to the pivot, in metres, such as a lead toward where the
    /// target is heading or a little sway. The game sets it; the rig keeps it until changed.
    #[serde(default, with = "serde_math::vec3")]
    pub pivot_offset: Vec3,
    /// The shoulder the rig moves to; [`CameraRig::swap_shoulder`] flips it.
    #[serde(default)]
    pub shoulder: Shoulder,
    /// Where the rig is between the shoulders: 1 right, -1 left.
    #[serde(default = "right_side")]
    pub side: f32,
    /// How far the rig is into the aim: 0 at the hip, 1 fully aimed.
    #[serde(default)]
    pub aim_blend: f32,
}

fn right_side() -> f32 {
    1.0
}

impl Default for CameraRig {
    fn default() -> Self {
        Self {
            mode: CameraMode::ThirdPerson,
            params: CameraParams::default(),
            target: None,
            yaw: 0.0,
            pitch: 0.0,
            started: false,
            pivot_offset: Vec3::ZERO,
            shoulder: Shoulder::Right,
            side: 1.0,
            aim_blend: 0.0,
        }
    }
}

impl Component for CameraRig {}

/// Where the camera is this tick.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct CameraView {
    #[serde(with = "serde_math::world_pos")]
    pub position: WorldPos,
    #[serde(with = "serde_math::quat")]
    pub rotation: Quat,
    pub fov_deg: f32,
    pub mode: CameraMode,
}

impl Component for CameraView {}

/// Hamilton product `a * b`: rotate by `b`, then by `a`.
pub fn quat_mul(a: Quat, b: Quat) -> Quat {
    Quat {
        w: a.w * b.w - a.x * b.x - a.y * b.y - a.z * b.z,
        x: a.w * b.x + a.x * b.w + a.y * b.z - a.z * b.y,
        y: a.w * b.y - a.x * b.z + a.y * b.w + a.z * b.x,
        z: a.w * b.z + a.x * b.y - a.y * b.x + a.z * b.w,
    }
}

/// `x` moved toward `to` by at most `step`.
fn approach(x: f32, to: f32, step: f32) -> f32 {
    if (to - x).abs() <= step {
        to
    } else {
        x + step.copysign(to - x)
    }
}

/// Eases a linear 0..1 progress in and out.
fn smooth(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

fn wrap(a: f32) -> f32 {
    let tau = std::f32::consts::TAU;
    (a + std::f32::consts::PI).rem_euclid(tau) - std::f32::consts::PI
}

impl CameraRig {
    pub fn first_person() -> Self {
        Self {
            mode: CameraMode::FirstPerson,
            ..Self::default()
        }
    }

    /// Moves the rig to the other shoulder over `shoulder_swap_s`.
    pub fn swap_shoulder(&mut self) {
        self.shoulder = self.shoulder.other();
    }

    /// Moves the rig for a pawn whose feet are at `feet`, looking by `yaw` and `pitch`, aiming
    /// or not.
    #[allow(clippy::too_many_arguments)]
    pub fn update(
        &mut self,
        query: &SceneQuery,
        filter: &QueryFilter,
        feet: WorldPos,
        yaw: f32,
        pitch: f32,
        crouched: bool,
        aiming: bool,
        dt: f32,
    ) -> CameraView {
        let p = self.params;
        let pitch = pitch.clamp(p.min_pitch_deg.to_radians(), p.max_pitch_deg.to_radians());
        let aim_to = if aiming && p.aim.is_some() { 1.0 } else { 0.0 };
        let side_to = self.shoulder.sign();
        let snap = !self.started;
        if snap || p.rotation_lag <= 0.0 || dt <= 0.0 {
            self.yaw = yaw;
            self.pitch = pitch;
        } else {
            let a = 1.0 - (-dt / p.rotation_lag).exp();
            self.yaw = wrap(self.yaw + wrap(yaw - self.yaw) * a);
            self.pitch += (pitch - self.pitch) * a;
        }
        let rate = |secs: f32| {
            if secs > 0.0 {
                dt.max(0.0) / secs
            } else {
                f32::INFINITY
            }
        };
        let aim = p.aim.unwrap_or_default();
        if snap {
            self.aim_blend = aim_to;
            self.side = side_to;
        } else {
            self.aim_blend = approach(self.aim_blend.clamp(0.0, 1.0), aim_to, rate(aim.blend_s));
            self.side = approach(
                self.side.clamp(-1.0, 1.0),
                side_to,
                2.0 * rate(p.shoulder_swap_s),
            );
        }
        self.started = true;
        let t = smooth(self.aim_blend);
        let side = 2.0 * smooth((self.side + 1.0) * 0.5) - 1.0;
        let follow = lerp(p.follow_distance, aim.follow_distance, t);
        let shoulder_offset = lerp(p.shoulder_offset, aim.shoulder_offset, t) * side;
        let pivot_height = lerp(p.pivot_height, aim.pivot_height, t);
        let fov_deg = lerp(p.fov_deg, aim.fov_deg, t);
        let rotation = quat_mul(
            Quat::from_axis_angle(Vec3::UP, self.yaw),
            Quat::from_axis_angle(Vec3::X, self.pitch),
        );
        let drop = if crouched { p.crouch_drop } else { 0.0 };
        let offset = if self.pivot_offset.length().is_finite() {
            self.pivot_offset
        } else {
            Vec3::ZERO
        };
        let position = match self.mode {
            CameraMode::FirstPerson => feet.offset(Vec3::UP * (p.eye_height - drop)),
            CameraMode::ThirdPerson => {
                let pivot = feet.offset(Vec3::UP * (pivot_height - drop) + offset);
                let ball = ShapeRef::sphere(p.collision_radius);
                let filter = &QueryFilter {
                    layers: LayerMask(filter.layers.0 & p.collision_layers.0),
                    ..*filter
                };
                let reach = |from: WorldPos, dir: Vec3, dist: f32| {
                    query
                        .sweep(&ball, from, Quat::IDENTITY, dir, dist, filter)
                        .map_or(dist, |h| h.distance.clamp(0.0, dist))
                };
                let side_dir = rotation.rotate(Vec3::X) * shoulder_offset.signum();
                let back = rotation.rotate(Vec3::Z);
                let shoulder =
                    pivot.offset(side_dir * reach(pivot, side_dir, shoulder_offset.abs()));
                shoulder.offset(back * reach(shoulder, back, follow))
            }
        };
        CameraView {
            position,
            rotation,
            fov_deg,
            mode: self.mode,
        }
    }
}
