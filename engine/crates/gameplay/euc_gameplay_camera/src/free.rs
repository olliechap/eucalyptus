//! A camera that flies (GAME-75): photo mode's, and the replay viewer's.
//!
//! [`FreeCamera::update`] moves it one frame. It is a ball that is swept and slides along what it
//! meets, so it never goes through a wall, and it stays inside the [`FreeCameraRange`] the game
//! gives. It takes real seconds, so it flies while the world is paused. Cosmetic: nothing
//! simulated reads it.

use euc_math::{det, DVec3, Quat, Vec3, WorldPos};
use euc_physics::{serde_math, LayerMask, QueryFilter, Ray, SceneQuery};
use serde::{Deserialize, Serialize};

use crate::{CameraError, CameraMode, CameraView};

/// How far from a surface the camera stops, metres.
const SKIN_M: f32 = 0.01;
/// The longest frame it moves, seconds: a hitch is no jump.
const MAX_DT_S: f32 = 0.1;
/// Sweeps, slides and short moves out of a contact in one frame.
const MAX_MOVES: usize = 10;

/// How a [`FreeCamera`] flies.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct FreeCameraParams {
    /// Metres a second.
    pub speed: f32,
    /// How many times as fast with [`FreeCameraInput::fast`].
    pub fast_factor: f32,
    /// How far it looks up and down, degrees, at most 89.
    pub max_pitch_deg: f32,
    /// How far it leans to either side, degrees.
    pub max_roll_deg: f32,
    pub min_fov_deg: f32,
    pub max_fov_deg: f32,
    /// The ball that stays out of walls, metres. Larger than the renderer's near plane reaches.
    pub collision_radius: f32,
    /// Collision layers that stop it.
    pub collision_layers: LayerMask,
}

impl Default for FreeCameraParams {
    fn default() -> Self {
        Self {
            speed: 4.0,
            fast_factor: 4.0,
            max_pitch_deg: 89.0,
            max_roll_deg: 45.0,
            min_fov_deg: 15.0,
            max_fov_deg: 100.0,
            collision_radius: 0.2,
            collision_layers: LayerMask::ALL,
        }
    }
}

impl FreeCameraParams {
    pub fn validate(&self) -> Result<(), CameraError> {
        let positive = [self.speed, self.fast_factor, self.collision_radius];
        if positive.iter().any(|v| !v.is_finite() || *v <= 0.0) {
            return Err(CameraError::Invalid(
                "a free camera's speed, fast factor and radius must be above 0".into(),
            ));
        }
        if !(0.0..=89.0).contains(&self.max_pitch_deg)
            || !(0.0..=180.0).contains(&self.max_roll_deg)
        {
            return Err(CameraError::Invalid(
                "a free camera pitches at most 89 degrees and rolls at most 180".into(),
            ));
        }
        let fov = 1.0..=179.0;
        if !fov.contains(&self.min_fov_deg)
            || !fov.contains(&self.max_fov_deg)
            || self.min_fov_deg > self.max_fov_deg
        {
            return Err(CameraError::Invalid(
                "a free camera's fov limits are out of range".into(),
            ));
        }
        Ok(())
    }
}

/// Where a [`FreeCamera`] may be.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum FreeCameraRange {
    /// Within `radius_m` of `centre`, such as the player.
    Sphere {
        #[serde(with = "serde_math::world_pos")]
        centre: WorldPos,
        radius_m: f32,
    },
    /// In a box along the world's axes, such as a level's bounds.
    Box {
        #[serde(with = "serde_math::world_pos")]
        min: WorldPos,
        #[serde(with = "serde_math::world_pos")]
        max: WorldPos,
    },
}

fn finite(p: WorldPos) -> bool {
    p.0.x.is_finite() && p.0.y.is_finite() && p.0.z.is_finite()
}

/// The way from `a` to `b` and its length, in `f64`: far from the origin too.
fn between(a: WorldPos, b: WorldPos) -> (DVec3, f64) {
    let d = DVec3::new(b.0.x - a.0.x, b.0.y - a.0.y, b.0.z - a.0.z);
    (d, (d.x * d.x + d.y * d.y + d.z * d.z).sqrt())
}

impl FreeCameraRange {
    pub fn validate(&self) -> Result<(), CameraError> {
        let ok = match self {
            Self::Sphere { centre, radius_m } => {
                finite(*centre) && radius_m.is_finite() && *radius_m > 0.0
            }
            Self::Box { min, max } => {
                let (a, b) = (min.0, max.0);
                finite(*min) && finite(*max) && a.x <= b.x && a.y <= b.y && a.z <= b.z
            }
        };
        if ok {
            Ok(())
        } else {
            Err(CameraError::Invalid(
                "a free camera's range must be finite and hold a point".into(),
            ))
        }
    }

    pub fn contains(&self, p: WorldPos) -> bool {
        match self {
            Self::Sphere { centre, radius_m } => between(*centre, p).1 <= f64::from(*radius_m),
            Self::Box { min, max } => {
                let within = |v: f64, a: f64, b: f64| (a..=b).contains(&v);
                within(p.0.x, min.0.x, max.0.x)
                    && within(p.0.y, min.0.y, max.0.y)
                    && within(p.0.z, min.0.z, max.0.z)
            }
        }
    }

    /// The point in the range nearest to `p`.
    pub fn nearest(&self, p: WorldPos) -> WorldPos {
        match self {
            Self::Sphere { centre, radius_m } => {
                if self.contains(p) {
                    return p;
                }
                let (d, length) = between(*centre, p);
                let (c, scale) = (centre.0, f64::from(*radius_m) / length);
                WorldPos(DVec3::new(
                    c.x + d.x * scale,
                    c.y + d.y * scale,
                    c.z + d.z * scale,
                ))
            }
            Self::Box { min, max } => WorldPos(DVec3::new(
                p.0.x.clamp(min.0.x, max.0.x),
                p.0.y.clamp(min.0.y, max.0.y),
                p.0.z.clamp(min.0.z, max.0.z),
            )),
        }
    }
}

/// One frame of the player's hands on a [`FreeCamera`]. A value that is not a number is 0.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct FreeCameraInput {
    /// To the camera's right, -1 to 1.
    pub right: f32,
    /// Up along the world, whatever way it looks, -1 to 1.
    pub up: f32,
    /// The way it looks, -1 to 1. The three together are at most full speed.
    pub forward: f32,
    pub fast: bool,
    /// Turn this frame, radians to the right, as `LookLatch::add_turn` takes it.
    pub turn_right: f32,
    /// Turn this frame, radians up.
    pub turn_up: f32,
    /// Lean this frame, radians to the right (clockwise).
    pub lean_right: f32,
    /// Change of the field of view this frame, degrees; below 0 zooms in.
    pub widen_deg: f32,
}

/// A camera that flies. See the module docs.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FreeCamera {
    pub position: WorldPos,
    pub yaw: f32,
    pub pitch: f32,
    pub roll: f32,
    pub fov_deg: f32,
}

impl FreeCamera {
    /// One that starts where `view` is and looks the same way, level.
    pub fn from_view(view: &CameraView) -> Self {
        let ahead = view.rotation.rotate(-Vec3::Z);
        let flat = (ahead.x * ahead.x + ahead.z * ahead.z).sqrt();
        // Straight up or down, the picture's top says which way it faces.
        let facing = if flat > 1e-3 {
            ahead
        } else {
            view.rotation.rotate(Vec3::UP) * -ahead.y.signum()
        };
        Self {
            position: view.position,
            yaw: det::atan2(-facing.x, -facing.z),
            pitch: det::atan2(ahead.y, flat),
            roll: 0.0,
            fov_deg: view.fov_deg,
        }
    }

    fn rotation(&self) -> Quat {
        Quat::from_axis_angle(Vec3::UP, self.yaw)
            * Quat::from_axis_angle(Vec3::X, self.pitch)
            * Quat::from_axis_angle(Vec3::Z, -self.roll)
    }

    pub fn view(&self) -> CameraView {
        CameraView {
            position: self.position,
            rotation: self.rotation(),
            fov_deg: self.fov_deg,
            // The player's own body is in the picture, however the game was seen before.
            mode: CameraMode::ThirdPerson,
        }
    }

    /// Flies `dt` real seconds and gives the view. `params` and `range` are ones that
    /// `validate`; `filter` leaves out bodies it may pass through.
    ///
    /// A camera whose ball starts partly in something may only move along it or out. One whose
    /// very middle is in a solid stays there: no way out of it is known not to lead through a
    /// wall. Outside its range it comes straight back in, unless a wall is in the way. Allocates
    /// nothing.
    pub fn update(
        &mut self,
        query: &SceneQuery,
        filter: &QueryFilter,
        params: &FreeCameraParams,
        range: &FreeCameraRange,
        input: &FreeCameraInput,
        dt: f32,
    ) -> CameraView {
        let known = |v: f32| if v.is_finite() { v } else { 0.0 };
        let pitch = params.max_pitch_deg.to_radians();
        let roll = params.max_roll_deg.to_radians();
        self.yaw = crate::wrap(self.yaw - known(input.turn_right));
        self.pitch = (self.pitch + known(input.turn_up)).clamp(-pitch, pitch);
        self.roll = (self.roll + known(input.lean_right)).clamp(-roll, roll);
        self.fov_deg =
            (self.fov_deg + known(input.widen_deg)).clamp(params.min_fov_deg, params.max_fov_deg);

        let axis = |v: f32| known(v).clamp(-1.0, 1.0);
        // Along where it looks, without the lean.
        let look =
            Quat::from_axis_angle(Vec3::UP, self.yaw) * Quat::from_axis_angle(Vec3::X, self.pitch);
        let mut way = look.rotate(Vec3::X) * axis(input.right)
            + Vec3::UP * axis(input.up)
            + look.rotate(-Vec3::Z) * axis(input.forward);
        let length = way.length();
        if length > 1.0 {
            way *= 1.0 / length;
        }
        let speed = params.speed * if input.fast { params.fast_factor } else { 1.0 };
        let dt = known(dt).clamp(0.0, MAX_DT_S);
        let filter = filter.layers(LayerMask(filter.layers.0 & params.collision_layers.0));
        self.fly(
            query,
            &filter,
            params.collision_radius,
            range,
            way * (speed * dt),
        );
        self.view()
    }

    /// Moves by `left`, swept, slid and held in the range. Every target is in the range before
    /// it is swept to, and ranges are convex, so the way there is too.
    fn fly(
        &mut self,
        query: &SceneQuery,
        filter: &QueryFilter,
        radius: f32,
        range: &FreeCameraRange,
        mut left: Vec3,
    ) {
        // Out of a contact it goes unswept, so only a little way each frame.
        let mut unswept = radius;
        let mut last_wall: Option<Vec3> = None;
        for _ in 0..MAX_MOVES {
            let target = range.nearest(self.position.offset(left));
            left = target.relative_to(self.position);
            let distance = left.length();
            if !distance.is_finite() || distance < 1e-5 {
                return;
            }
            let way = left * (1.0 / distance);
            let Some(hit) = query.sweep_ball(radius, self.position, way, distance, filter) else {
                self.position = target;
                return;
            };
            let into = way.dot(hit.normal);
            if hit.penetrating && into > -1e-3 {
                // Along or away from what it touches. A sweep that starts in contact sees
                // nothing beyond, so it moves in short pieces that a ray looks ahead of.
                let piece = distance.min(radius * 0.25).min(unswept);
                if piece < 1e-5 {
                    return;
                }
                let mut end = self.position.offset(way * piece + hit.normal * SKIN_M);
                if range.contains(self.position) {
                    end = range.nearest(end);
                }
                let out = end.relative_to(self.position);
                let length = out.length();
                // Its middle touches no surface on the way, so it crosses none.
                let ray = Ray::new(self.position, out, length + SKIN_M);
                if query.raycast_exact(&ray, filter).is_some() {
                    return;
                }
                self.position = end;
                unswept -= piece;
                left -= way * piece;
                continue;
            }
            if !hit.penetrating {
                // Short of the surface by the skin, measured along its normal.
                let back = SKIN_M / (-into).max(1e-3);
                let reach = (hit.distance - back).clamp(0.0, distance);
                self.position = self.position.offset(way * reach);
                left -= way * reach;
            }
            // Slide; between two walls, along the line where they meet.
            let wall = hit.normal;
            let mut slid = left - wall * left.dot(wall);
            if let Some(other) = last_wall
                && slid.dot(other) < 0.0
            {
                let edge = other.cross(wall).normalize_or_zero();
                slid = edge * left.dot(edge);
            }
            last_wall = Some(wall);
            left = slid;
        }
    }
}
