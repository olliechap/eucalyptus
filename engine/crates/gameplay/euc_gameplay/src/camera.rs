//! Third-person camera with an optional first-person mode.
//!
//! The camera lives in this crate until the camera module has its own crate. The rig follows
//! a pawn: 3.2 m back, 0.55 m off the shoulder and no rotational lag by default. A sphere sweep
//! pulls it in front of walls; geometry on layers left out of `collision_layers`, such as an open
//! lattice, does not pull it in.

use euc_ecs::{Component, Entity};
use euc_math::{Quat, Vec3, WorldPos};
use euc_physics::{serde_math, LayerMask, QueryFilter, SceneQuery, ShapeRef};
use serde::{Deserialize, Serialize};

use crate::GameplayError;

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
        }
    }
}

impl CameraParams {
    pub fn validate(&self) -> Result<(), GameplayError> {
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
        ];
        if all.iter().any(|v| !v.is_finite()) {
            return Err(GameplayError::InvalidCamera("values must be finite".into()));
        }
        if self.follow_distance < 0.0 || self.rotation_lag < 0.0 || self.collision_radius <= 0.0 {
            return Err(GameplayError::InvalidCamera(
                "distances and lag must be 0 or more".into(),
            ));
        }
        if !(1.0..=179.0).contains(&self.fov_deg) || self.min_pitch_deg > self.max_pitch_deg {
            return Err(GameplayError::InvalidCamera(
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

    /// Moves the rig for a pawn whose feet are at `feet`, looking by `yaw` and `pitch`.
    #[allow(clippy::too_many_arguments)]
    pub fn update(
        &mut self,
        query: &SceneQuery,
        filter: &QueryFilter,
        feet: WorldPos,
        yaw: f32,
        pitch: f32,
        crouched: bool,
        dt: f32,
    ) -> CameraView {
        let p = self.params;
        let pitch = pitch.clamp(p.min_pitch_deg.to_radians(), p.max_pitch_deg.to_radians());
        if !self.started || p.rotation_lag <= 0.0 || dt <= 0.0 {
            self.yaw = yaw;
            self.pitch = pitch;
            self.started = true;
        } else {
            let a = 1.0 - (-dt / p.rotation_lag).exp();
            self.yaw = wrap(self.yaw + wrap(yaw - self.yaw) * a);
            self.pitch += (pitch - self.pitch) * a;
        }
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
                let pivot = feet.offset(Vec3::UP * (p.pivot_height - drop) + offset);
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
                let right = rotation.rotate(Vec3::X);
                let back = rotation.rotate(Vec3::Z);
                let shoulder = pivot.offset(right * reach(pivot, right, p.shoulder_offset));
                shoulder.offset(back * reach(shoulder, back, p.follow_distance))
            }
        };
        CameraView {
            position,
            rotation,
            fov_deg: p.fov_deg,
            mode: self.mode,
        }
    }
}
