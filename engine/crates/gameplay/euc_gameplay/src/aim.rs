//! Authoritative third-person aim (GAME-12; delegated review of 2026-10-23,
//! `reviews/open-questions-aim-cover.md`).
//!
//! Over-the-shoulder aim converges: the aim line runs from the shoulder point along the pawn's
//! look, the target point is the first thing on that line (or the point at `target_range_m`),
//! and the shot leaves the pawn's eye ([`eye_of`], from [`PawnEye`]) toward the target point.
//! What the reticle covers is what the shot hits, unless something stands between the pawn and
//! the target, which then takes the hit.
//!
//! Everything here is a pure function of replicated pawn state ([`AimRig`], [`AimStance`], the
//! pawn's feet, crouch and look) and the physics snapshot: a sphere probe and a ray. Client,
//! rewound server, replays and bots run the same code, and the camera is cosmetic: it builds
//! its pose from the same shoulder point and adds only its follow distance, lag and field of
//! view. Nothing here reads `CameraView`.

use euc_ecs::{Component, Entity, World};
use euc_math::{det, Quat, Vec3, WorldPos};
use euc_physics::{
    LayerMask, PhysicsWorld, Projectile, QueryFilter, Ray, SceneQuery, ShapeRef, WorldTransform,
};
use serde::{Deserialize, Serialize};

use crate::{look_angles, CharacterMovement, PawnInput, ShotPasses};

/// On a pawn: its standing eye height above the feet. The camera, every weapon delivery and
/// bots' aim read it through [`eye_of`]. A pawn without one has the default.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PawnEye {
    pub eye_height_m: f32,
}

impl Default for PawnEye {
    fn default() -> Self {
        Self { eye_height_m: 1.6 }
    }
}

impl Component for PawnEye {}

/// `pawn`'s eye: its feet plus [`PawnEye`] (or the default), less [`AimRig::crouch_drop`] (or the
/// default rig's) while [`CharacterMovement::crouched`]. `None` without a `WorldTransform`.
///
/// It reads only replicated pawn state, never the camera or a setting, so a rewound server gets
/// the same eye the client shot from.
pub fn eye_of(world: &World, pawn: Entity) -> Option<WorldPos> {
    let feet = world.get::<WorldTransform>(pawn)?.position;
    let height = world
        .get::<PawnEye>(pawn)
        .copied()
        .unwrap_or_default()
        .eye_height_m;
    let crouched = world
        .get::<CharacterMovement>(pawn)
        .is_some_and(|m| m.crouched);
    let drop = if crouched {
        world
            .get::<AimRig>(pawn)
            .copied()
            .unwrap_or_default()
            .crouch_drop
    } else {
        0.0
    };
    Some(feet.offset(Vec3::UP * (height - drop)))
}

/// Which shoulder the aim line (and the camera) sits over.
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

/// Where the shoulder sits while aiming.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AimPose {
    /// Sideways offset to the shoulder while aiming, metres.
    pub shoulder_offset: f32,
    /// Pivot height above the feet while aiming, metres.
    pub pivot_height: f32,
}

impl Default for AimPose {
    fn default() -> Self {
        Self {
            shoulder_offset: 0.7,
            pivot_height: 1.6,
        }
    }
}

/// On a pawn: the shoulder point its aim line (and its camera) runs from. A pawn without one
/// shoots from the eye along its look.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AimRig {
    /// Pivot height above the feet, metres.
    pub pivot_height: f32,
    /// How far the pivot drops when crouched, metres.
    pub crouch_drop: f32,
    /// Sideways offset from the pivot to the shoulder, metres.
    pub shoulder_offset: f32,
    /// The aimed pose. `None` never aims in, whatever the pawn does.
    pub aim: Option<AimPose>,
    /// Seconds to blend in to the aimed pose and back out.
    pub aim_blend_s: f32,
    /// Seconds to move to the other shoulder.
    pub shoulder_swap_s: f32,
    /// Radius of the sideways probe that keeps the shoulder point out of walls.
    pub probe_radius: f32,
    /// Collision layers the probe hits.
    pub probe_layers: LayerMask,
    /// How far the target point is found along the aim line, metres.
    pub target_range_m: f32,
}

impl Default for AimRig {
    fn default() -> Self {
        Self {
            pivot_height: 1.6,
            crouch_drop: 0.7,
            shoulder_offset: 0.55,
            aim: None,
            aim_blend_s: 0.12,
            shoulder_swap_s: 0.15,
            probe_radius: 0.2,
            probe_layers: LayerMask::ALL,
            target_range_m: 1000.0,
        }
    }
}

impl Component for AimRig {}

/// On a pawn with an [`AimRig`]: the replicated aim state, advanced each tick from the pawn's
/// aim action. A game swaps shoulders with [`AimStance::swap`] from its own input.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AimStance {
    /// The shoulder the stance moves to.
    pub shoulder: Shoulder,
    /// Where it is between the shoulders: 1 right, -1 left.
    pub side: f32,
    /// How far into the aim: 0 at the hip, 1 fully aimed.
    pub aim_blend: f32,
    pub started: bool,
}

impl Default for AimStance {
    fn default() -> Self {
        Self {
            shoulder: Shoulder::Right,
            side: 1.0,
            aim_blend: 0.0,
            started: false,
        }
    }
}

impl Component for AimStance {}

/// `x` moved toward `to` by at most `step`.
fn approach(x: f32, to: f32, step: f32) -> f32 {
    if (to - x).abs() <= step {
        to
    } else {
        x + step.copysign(to - x)
    }
}

/// Eases a linear 0..1 progress in and out.
pub fn smooth(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

impl AimStance {
    pub fn swap(&mut self) {
        self.shoulder = self.shoulder.other();
    }

    /// One tick of `dt` seconds with the aim action held or not. The first tick snaps.
    pub fn advance(&mut self, rig: &AimRig, aiming: bool, dt: f32) {
        let aim_to = if aiming && rig.aim.is_some() {
            1.0
        } else {
            0.0
        };
        let side_to = self.shoulder.sign();
        if !self.started {
            self.aim_blend = aim_to;
            self.side = side_to;
            self.started = true;
            return;
        }
        let rate = |secs: f32| {
            if secs > 0.0 {
                dt.max(0.0) / secs
            } else {
                f32::INFINITY
            }
        };
        self.aim_blend = approach(
            self.aim_blend.clamp(0.0, 1.0),
            aim_to,
            rate(rig.aim_blend_s),
        );
        self.side = approach(
            self.side.clamp(-1.0, 1.0),
            side_to,
            2.0 * rate(rig.shoulder_swap_s),
        );
    }

    /// The eased aim fraction, 0 at the hip and 1 aimed.
    pub fn aim_t(&self) -> f32 {
        smooth(self.aim_blend)
    }
}

/// The unit look direction for `yaw` and `pitch`: yaw 0 looks down -Z, positive pitch looks up.
pub fn look_dir(yaw: f32, pitch: f32) -> Vec3 {
    let (sy, cy) = (det::sin(yaw), det::cos(yaw));
    let (sp, cp) = (det::sin(pitch), det::cos(pitch));
    Vec3::new(-sy * cp, sp, -cy * cp)
}

/// The view's rotation for `yaw` and `pitch`, as the camera uses it.
pub fn look_rotation(yaw: f32, pitch: f32) -> Quat {
    let (a, b) = (
        Quat::from_axis_angle(Vec3::UP, yaw),
        Quat::from_axis_angle(Vec3::X, pitch),
    );
    a * b
}

/// Where the aim line runs from: the pivot above the feet and the probed shoulder point.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ShoulderPose {
    pub pivot: WorldPos,
    pub shoulder: WorldPos,
}

/// The pivot and shoulder point for a pawn at `feet` looking by `yaw`. The probe stops short of
/// walls, so the shoulder point never sits inside one.
pub fn shoulder_pose(
    query: &SceneQuery,
    filter: &QueryFilter,
    rig: &AimRig,
    stance: &AimStance,
    feet: WorldPos,
    yaw: f32,
    crouched: bool,
) -> ShoulderPose {
    let drop = if crouched { rig.crouch_drop } else { 0.0 };
    shoulder_pose_dropped((query, filter, None), rig, stance, feet, yaw, drop)
}

/// [`shoulder_pose`] with the pivot lowered by `drop` metres instead of by the crouch flag: the
/// camera blends the drop between two ticks (GAME-28). Simulation uses [`shoulder_pose`].
///
/// A pawn on a seat, given with its world, has its shoulder past its own vehicle and whoever sits
/// in it ([`ShotPasses`]).
pub(crate) fn shoulder_pose_dropped(
    (query, filter, seated): (&SceneQuery, &QueryFilter, Option<(&World, ShotPasses)>),
    rig: &AimRig,
    stance: &AimStance,
    feet: WorldPos,
    yaw: f32,
    drop: f32,
) -> ShoulderPose {
    let t = if rig.aim.is_some() {
        stance.aim_t()
    } else {
        0.0
    };
    let pose = rig.aim.unwrap_or_default();
    let side = 2.0 * smooth((stance.side.clamp(-1.0, 1.0) + 1.0) * 0.5) - 1.0;
    let pivot_height = lerp(rig.pivot_height, pose.pivot_height, t);
    let pivot = feet.offset(Vec3::UP * (pivot_height - drop));
    let offset = lerp(rig.shoulder_offset, pose.shoulder_offset, t) * side;
    let right = Vec3::new(det::cos(yaw), 0.0, -det::sin(yaw));
    let dir = right * if offset < 0.0 { -1.0 } else { 1.0 };
    let reach = offset.abs();
    let filter = filter.layers(LayerMask(filter.layers.0 & rig.probe_layers.0));
    let radius = rig.probe_radius.max(0.01);
    let stop = match seated {
        Some((world, passes)) => {
            let p = Projectile {
                from: pivot,
                velocity: dir * reach,
                radius,
                dt: 1.0,
            };
            passes.sweep(world, query, filter, &p, &[], &[])
        }
        None => {
            let ball = ShapeRef::sphere(radius);
            query.sweep(&ball, pivot, Quat::IDENTITY, dir, reach, &filter)
        }
    };
    let reach = stop.map_or(reach, |h| h.distance.clamp(0.0, reach));
    ShoulderPose {
        pivot,
        shoulder: pivot.offset(dir * reach),
    }
}

/// [`shoulder_pose`] of `pawn` as it is, on foot or on a seat.
pub(crate) fn shoulder_of(
    world: &World,
    pawn: Entity,
    (query, filter): (&SceneQuery, &QueryFilter),
    (rig, stance): (&AimRig, &AimStance),
    feet: WorldPos,
    yaw: f32,
    crouched: bool,
) -> ShoulderPose {
    let drop = if crouched { rig.crouch_drop } else { 0.0 };
    let past = past_the_mount(world, pawn);
    shoulder_pose_dropped((query, filter, past), rig, stance, feet, yaw, drop)
}

/// For [`shoulder_pose_dropped`]: `pawn`, when it sits on something that its shots go through.
pub(crate) fn past_the_mount(world: &World, pawn: Entity) -> Option<(&World, ShotPasses)> {
    let passes = ShotPasses::of(world, pawn);
    passes.mount.map(|_| (world, passes))
}

/// The result of an aim solve.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AimSolve {
    pub shoulder: WorldPos,
    /// Where the aim line meets the world, or its end at `target_range_m`.
    pub target: WorldPos,
    /// Whether the aim line hit something.
    pub hit: bool,
    /// Where the shot leaves: the eye.
    pub origin: WorldPos,
    /// From the eye toward the target point.
    pub dir: Vec3,
}

/// The first point along `ray` that a shot of `pawn` does not go through.
pub(crate) fn first_hit(
    world: &World,
    query: &SceneQuery,
    filter: &QueryFilter,
    pawn: Entity,
    ray: &Ray,
) -> Option<WorldPos> {
    let mut hits = Vec::new();
    let passes = ShotPasses::of(world, pawn);
    query.raycast_all(ray, filter, &mut hits);
    hits.into_iter()
        .find(|h| !passes.passes(world, h.entity))
        .map(|h| h.position)
}

/// The physics query and a filter that skips `pawn`'s own body.
pub(crate) fn pawn_query(
    world: &World,
    pawn: Entity,
) -> Option<(std::sync::Arc<SceneQuery>, QueryFilter)> {
    let physics = world.resource::<PhysicsWorld>()?;
    let mut filter = QueryFilter::default();
    if let Some(body) = physics.body_of(pawn) {
        filter = filter.exclude_body(body);
    }
    Some((physics.query(), filter))
}

/// The authoritative aim for `pawn` looking along `look`, firing from `eye`: `None` when the
/// pawn has no [`AimRig`] (it then shoots from the eye along the look) or no transform.
pub fn solve_aim(world: &World, pawn: Entity, look: Vec3, eye: WorldPos) -> Option<AimSolve> {
    let (query, filter) = pawn_query(world, pawn)?;
    solve_aim_with(world, pawn, look, eye, |ray| {
        first_hit(world, &query, &filter, pawn, ray)
    })
}

/// [`solve_aim`] with the aim line traced by `target`, which returns the first point along the
/// line that is not part of `pawn`. The shoulder still probes the live world (the shooter's own
/// surroundings). Lag compensation (NETC-06) traces the line where the shooter saw the world: at
/// the drawn poses on a client, in the rewound view on the server, so both converge on the same
/// point.
pub fn solve_aim_with(
    world: &World,
    pawn: Entity,
    look: Vec3,
    eye: WorldPos,
    target: impl FnOnce(&Ray) -> Option<WorldPos>,
) -> Option<AimSolve> {
    let rig = world.get::<AimRig>(pawn).copied()?;
    let stance = world.get::<AimStance>(pawn).copied().unwrap_or_default();
    let feet = world.get::<WorldTransform>(pawn)?.position;
    let crouched = world
        .get::<CharacterMovement>(pawn)
        .is_some_and(|m| m.crouched);
    let look = look.normalize_or_zero();
    if look == Vec3::ZERO {
        return None;
    }
    let (query, filter) = pawn_query(world, pawn)?;
    let (yaw, _) = look_angles(look);
    let pose = shoulder_of(
        world,
        pawn,
        (&query, &filter),
        (&rig, &stance),
        feet,
        yaw,
        crouched,
    );
    // Start the line where it passes closest to the eye, so nothing behind the pawn's head is
    // the target.
    let skip = eye.relative_to(pose.shoulder).dot(look).max(0.0);
    let range = rig.target_range_m.max(skip + 0.01);
    let start = pose.shoulder.offset(look * skip);
    let hit = target(&Ray::new(start, look, range - skip));
    let target = hit.unwrap_or_else(|| pose.shoulder.offset(look * range));
    let to = target.relative_to(eye);
    let dir = if to.length() > 1e-3 {
        to.normalize_or_zero()
    } else {
        look
    };
    Some(AimSolve {
        shoulder: pose.shoulder,
        target,
        hit: hit.is_some(),
        origin: eye,
        dir,
    })
}

/// The look angles that make `pawn`'s aim line pass through `point`, for bots: from the eye
/// for a pawn without an [`AimRig`], else from the shoulder point the look puts it at.
pub fn look_angles_to(world: &World, pawn: Entity, eye: WorldPos, point: WorldPos) -> (f32, f32) {
    let from_eye = look_angles(point.relative_to(eye).normalize_or_zero());
    let (Some(rig), Some(t), Some((query, filter))) = (
        world.get::<AimRig>(pawn).copied(),
        world.get::<WorldTransform>(pawn),
        pawn_query(world, pawn),
    ) else {
        return from_eye;
    };
    let stance = world.get::<AimStance>(pawn).copied().unwrap_or_default();
    let crouched = world
        .get::<CharacterMovement>(pawn)
        .is_some_and(|m| m.crouched);
    // The shoulder moves with yaw only, so a few rounds settle it.
    let mut angles = from_eye;
    for _ in 0..4 {
        let pose = shoulder_of(
            world,
            pawn,
            (&query, &filter),
            (&rig, &stance),
            t.position,
            angles.0,
            crouched,
        );
        let d = point.relative_to(pose.shoulder);
        if d.length() < 1e-3 {
            break;
        }
        angles = look_angles(d.normalize_or_zero());
    }
    angles
}

/// The pawn's look this tick, from its input.
pub fn look_of(world: &World, pawn: Entity) -> Option<Vec3> {
    let view = world.get::<PawnInput>(pawn)?.0;
    Some(look_dir(view.look_yaw, view.look_pitch))
}
