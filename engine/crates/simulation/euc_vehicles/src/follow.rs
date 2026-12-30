//! `vehicles.follow`: moves Kinematic vehicles along their paths (vehicles spec, Fidelity LOD).
//!
//! Both axles sit on the path, so a vehicle turns through a corner as one that steers does. When a
//! vehicle gives its body up it is seldom quite on the path. [`Follow`] keeps how far off it is,
//! which dies away from the place and the motion the vehicle had, so that nothing jumps.

use euc_asset_db::AssetId;
use euc_ecs::{Component, Entity, QueryState, World};
use euc_math::{det, Quat, Vec3};
use euc_physics::{PhysicsWorld, PreviousTransform, TickAlpha, Velocity, WorldTransform};
use serde::{Deserialize, Serialize};

use crate::lean::lean_for;
use crate::model::vec3;
use crate::net::{turn_of, turned_by};
use crate::plugin::{KeptCollider, KeptWheels};
use crate::ride::Ride;
use crate::wheels::within;
use crate::{Fidelity, KinematicPath, Vehicle, VehicleModels};

/// A vehicle is taken over from no further off its path than this, and no further turned from it
/// (0.5 rad, as its cosine).
pub(crate) const NEAR_PATH_M: f32 = 3.0;
pub(crate) const ALONG_PATH: f32 = 0.877_582_6;
/// How fast what is left of an offset dies away, per second: critically damped, so that 3 m off
/// the path never pull harder than 3 m/s².
const RETURN_PER_S: f32 = 1.0;
/// How hard a vehicle that was taken over speeds up or slows down to its path's speed.
const TAKE_UP_MPS2: f32 = 3.0;
/// How fast a vehicle about to get a body eases onto its springs, and the share of what is left
/// that it covers in a second.
const EASE_MPS: f32 = 0.2;
const EASE_PER_S: f32 = 5.0;
/// Moved further than its speed explains by this much, a vehicle was put somewhere else.
const PUT_M: f32 = 0.1;
/// An offset this small, in metres, radians and their rates, is over.
const OVER: f32 = 1e-4;

/// How a vehicle is off its path, and what is being done about it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub(crate) struct Follow {
    /// From the path's pose to the vehicle's origin, and how fast that changes.
    offset: [f32; 3],
    rate: [f32; 3],
    /// The turn from the path's rotation to the vehicle's, as an axis times its angle, and how fast
    /// it changes.
    turn: [f32; 3],
    spin: [f32; 3],
    speed_mps: f32,
    /// Being taken over: `speed_mps` moves to the path's.
    taking_up: bool,
    /// The offsets die away.
    handing: bool,
    /// About to get a body: by how much the chassis has yet to rise at its origin, and for each
    /// metre to its rear and to its right.
    pub settle: Option<[f32; 3]>,
    /// The share of that this tick covers, for a hull that water carries up and down meanwhile:
    /// all that is left on the last. Nothing for one that eases onto its springs.
    #[serde(default)]
    pub share: Option<f32>,
}

impl Component for Follow {}

fn array(v: Vec3) -> [f32; 3] {
    [v.x, v.y, v.z]
}

/// How far ahead and behind a two-wheeler's rider goes by the path's bend: the lean begins this
/// many seconds before a corner and ends as long after it.
const LEANS_IN_S: f32 = 0.5;

/// How far a two-wheeler that goes at this speed leans to the right, `ahead_m` past its place on
/// the path.
fn leans(stance: &Stance, path: &KinematicPath, ahead_m: f32, speed_mps: f32) -> f32 {
    let Some(most) = stance.most_lean_rad else {
        return 0.0;
    };
    let [front, rear] = stance.axles;
    let reach = (LEANS_IN_S * speed_mps).max(rear - front).max(0.1);
    let behind = path.behind(reach - ahead_m).0;
    let [here, before] = [ahead_m, ahead_m + reach].map(|m| path.ahead(m));
    let flat = |v: Vec3| Vec3::new(v.x, 0.0, v.z).normalize_or_zero();
    let (from, to) = (
        flat(here.relative_to(behind)),
        flat(before.relative_to(here)),
    );
    let turns = det::atan2(-from.cross(to).y, from.dot(to));
    lean_for(speed_mps * speed_mps * turns / reach, most)
}

/// Where a vehicle at this speed stands whose front axle is `ahead_m` past its place on the path.
fn on_path(stance: &Stance, path: &KinematicPath, ahead_m: f32, speed_mps: f32) -> WorldTransform {
    let Stance {
        axles: [front, rear],
        ride,
        pitch,
        ..
    } = *stance;
    let (nose, along) = path.behind(-ahead_m);
    let (tail, _) = path.behind(rear - front - ahead_m);
    let mut ahead = nose.relative_to(tail).normalize_or_zero();
    if ahead == Vec3::ZERO {
        ahead = along;
    }
    let right = ahead.cross(Vec3::Y).normalize_or_zero();
    let mut up = right.cross(ahead);
    let lean = leans(stance, path, ahead_m, speed_mps);
    if lean != 0.0 {
        up = up * det::cos(lean) + right * det::sin(lean);
    }
    WorldTransform {
        position: nose.offset(ahead * front + up * ride.height_m),
        rotation: (facing(ahead, up) * pitch).normalize_or_identity(),
    }
}

/// The rotation that takes -Z to `ahead` and +Y to `up`, which are square to each other. Every
/// Kinematic vehicle asks on every tick, so it takes no angle.
fn facing(ahead: Vec3, up: Vec3) -> Quat {
    let (x, z) = (ahead.cross(up), -ahead);
    let y = up;
    // From the largest of the quaternion's four numbers, which the diagonal tells.
    let of = [
        1.0 + x.x - y.y - z.z,
        1.0 - x.x + y.y - z.z,
        1.0 - x.x - y.y + z.z,
        1.0 + x.x + y.y + z.z,
    ];
    let (a, b, c) = (y.z - z.y, z.x - x.z, x.y - y.x);
    let (d, e, f) = (x.y + y.x, z.x + x.z, y.z + z.y);
    let [qx, qy, qz, qw] = if of[3] >= 1.0 {
        [a, b, c, of[3]]
    } else if of[0] >= 1.0 {
        [of[0], d, e, a]
    } else if of[1] >= 1.0 {
        [d, of[1], f, b]
    } else {
        [e, f, of[2], c]
    };
    let turn = Quat {
        x: qx,
        y: qy,
        z: qz,
        w: qw,
    };
    turn.normalize_or_identity()
}

/// Where the path is nearest to a vehicle that is near enough to be taken over: how far along.
pub(crate) fn place_on(stance: &Stance, path: &KinematicPath, at: &WorldTransform) -> Option<f32> {
    let Stance {
        axles: [front, _],
        ride,
        ..
    } = *stance;
    let nose = Vec3::new(0.0, -(ride.height_m + ride.rear * front), front);
    let nose = at.position.offset(at.rotation.rotate(nose));
    let (off, along) = path.nearest(nose, at.rotation.rotate(-Vec3::Z), ALONG_PATH)?;
    (off <= NEAR_PATH_M).then_some(along)
}

impl Follow {
    /// It eases to somewhere beside its path.
    pub(crate) fn eases(&self) -> bool {
        (self.settle, self.share) != (None, None)
    }

    /// Takes a vehicle that had a body over where it is and as it moves.
    pub(crate) fn taking_over(
        stance: &Stance,
        path: &mut KinematicPath,
        at: &WorldTransform,
        velocity: &Velocity,
        dt: f32,
    ) -> Option<Self> {
        path.place(place_on(stance, path, at)?);
        let com = at.rotation.rotate(stance.com);
        let linear = velocity.linear - velocity.angular.cross(com);
        let (_, along) = path.behind(0.0);
        let speed_mps = linear.dot(along).max(0.0);
        let now = on_path(stance, path, 0.0, speed_mps);
        let next = on_path(stance, path, speed_mps * dt, speed_mps);
        let per_s = 1.0 / dt;
        let goes = next.position.relative_to(now.position) * per_s;
        let turns = turn_of(next.rotation * now.rotation.inverse()) * per_s;
        Some(Self {
            offset: array(at.position.relative_to(now.position)),
            rate: array(linear - goes),
            turn: array(turn_of(at.rotation * now.rotation.inverse())),
            spin: array(velocity.angular - turns),
            speed_mps,
            taking_up: true,
            handing: true,
            settle: None,
            share: None,
        })
    }

    /// One tick: along the path, and nearer to it.
    fn step(
        &mut self,
        stance: &Stance,
        path: &mut KinematicPath,
        at: &WorldTransform,
        dt: f32,
    ) -> WorldTransform {
        let wanted = if path.speed_mps.is_finite() {
            path.speed_mps.max(0.0)
        } else {
            0.0
        };
        if self.taking_up {
            let most = TAKE_UP_MPS2 * dt;
            self.speed_mps += within(wanted - self.speed_mps, -most, most);
            self.taking_up = self.speed_mps != wanted;
        } else {
            self.speed_mps = wanted;
        }
        path.place(path.travelled_m() + self.speed_mps * dt);
        let on = on_path(stance, path, 0.0, self.speed_mps);
        if self.handing || self.settle.is_some() {
            self.approach(stance, at, dt);
            if self.settle.is_none() && !self.taking_up && self.is_over() {
                *self = Self {
                    speed_mps: wanted,
                    ..Self::default()
                };
            }
        }
        WorldTransform {
            position: on.position.offset(vec3(self.offset)),
            rotation: (turned_by(vec3(self.turn)) * on.rotation).normalize_or_identity(),
        }
    }

    fn is_over(&self) -> bool {
        [self.offset, self.rate, self.turn, self.spin]
            .iter()
            .flatten()
            .all(|x| x.abs() < OVER)
    }

    fn approach(&mut self, stance: &Stance, at: &WorldTransform, dt: f32) {
        // The exact step of x'' = -k² x - 2 k x'.
        let fades = det::exp(-RETURN_PER_S * dt);
        let fade = |x: &mut f32, v: &mut f32| {
            let pull = *v + RETURN_PER_S * *x;
            *x = (*x + pull * dt) * fades;
            *v = (*v - pull * RETURN_PER_S * dt) * fades;
        };
        let settle = self.settle;
        for k in 0..3 {
            if settle.is_none() || k != 1 {
                fade(&mut self.offset[k], &mut self.rate[k]);
            }
            if settle.is_none() {
                fade(&mut self.turn[k], &mut self.spin[k]);
            }
        }
        let Some(settle) = settle else { return };
        // Once it no longer settles, the offset it came to dies away.
        self.handing = true;
        let (rise, tilt) = ease(stance, at, settle, self.share, dt);
        self.offset[1] += rise;
        self.rate[1] = rise / dt;
        let turn = turn_of(turned_by(tilt) * turned_by(vec3(self.turn)));
        self.spin = array((turn - vec3(self.turn)) * (1.0 / dt));
        self.turn = array(turn);
    }
}

/// How much of `settle` a tick covers: how far the origin rises, and the turn of the chassis.
fn ease(
    stance: &Stance,
    at: &WorldTransform,
    settle: [f32; 3],
    share: Option<f32>,
    dt: f32,
) -> (f32, Vec3) {
    if let Some(share) = share {
        let tilt = Vec3::new(-settle[1], 0.0, settle[2]) * share;
        return (settle[0] * share, at.rotation.rotate(tilt));
    }
    let [front, rear] = stance.axles;
    // A vehicle with one axle has no length to go by.
    let reach = (0.5 * (rear - front)).max(0.1);
    let by = |settle: f32, reach: f32| {
        let most = EASE_MPS * dt / reach;
        within(settle * EASE_PER_S * dt, -most, most)
    };
    let tilt = Vec3::new(-by(settle[1], reach), 0.0, by(settle[2], reach));
    (by(settle[0], 1.0), at.rotation.rotate(tilt))
}

/// Where a vehicle without a path is a tick later that has yet to settle by `settle`:
/// [`Follow::settle`].
pub(crate) fn eased(
    stance: &Stance,
    at: &WorldTransform,
    settle: [f32; 3],
    share: Option<f32>,
    dt: f32,
) -> WorldTransform {
    let (rise, tilt) = ease(stance, at, settle, share, dt);
    WorldTransform {
        position: at.position.offset(Vec3::Y * rise),
        rotation: (turned_by(tilt) * at.rotation).normalize_or_identity(),
    }
}

/// How a level vehicle of a model stands, for `VehicleModel::stance`.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Stance {
    /// Where its first and its last axle are.
    axles: [f32; 2],
    ride: Ride,
    /// The chassis is not quite level on its springs.
    pitch: Quat,
    com: Vec3,
    /// Of a two-wheeler: how far it leans in a corner at most.
    most_lean_rad: Option<f32>,
}

impl Stance {
    pub fn new(axles: [f32; 2], ride: Ride, com: Vec3, most_lean_rad: Option<f32>) -> Self {
        let pitch = Quat::from_axis_angle(Vec3::X, -ride.rear);
        Self {
            axles,
            ride,
            pitch,
            com,
            most_lean_rad,
        }
    }

    pub fn ride(&self) -> Ride {
        self.ride
    }
}

/// The `vehicles.follow` system.
#[derive(Default)]
pub(crate) struct FollowSystem {
    vehicles: Option<QueryState<(Entity, &'static Vehicle)>>,
    moving: Option<QueryState<Moving>>,
    entities: Vec<(Entity, Vehicle)>,
    /// The models of the vehicles on paths, while their places are written.
    stances: Vec<(AssetId, Stance)>,
}

/// A vehicle that goes along its path, as nearly all do.
type Moving = (
    &'static mut WorldTransform,
    &'static mut KinematicPath,
    &'static mut Follow,
    &'static mut Velocity,
);

impl FollowSystem {
    pub fn run(&mut self, world: &mut World) {
        let vehicles = self
            .vehicles
            .get_or_insert_with(|| world.query::<(Entity, &'static Vehicle)>());
        self.entities.clear();
        self.entities.extend(
            vehicles
                .iter(world)
                .filter(|(_, vehicle)| vehicle.fidelity == Fidelity::Kinematic)
                .map(|(entity, vehicle)| (entity, *vehicle)),
        );
        let Some(dt) = world.resource::<PhysicsWorld>().map(|p| p.desc().tick_dt()) else {
            return;
        };
        self.stances.clear();
        let moving = self.moving.get_or_insert_with(|| world.query());
        for (entity, vehicle) in &self.entities {
            let known = |(id, _): &&(AssetId, Stance)| *id == vehicle.model;
            let stance = match self.stances.iter().find(known) {
                Some((_, stance)) => Some(*stance),
                None => {
                    let models = world.resource::<VehicleModels>();
                    let stance = models
                        .and_then(|m| m.get(vehicle.model))
                        .map(|m| m.stance());
                    self.stances.extend(stance.map(|s| (vehicle.model, s)));
                    stance
                }
            };
            if let Some(stance) = &stance
                && let Some((at, path, follow, had)) = moving.get_mut(world, *entity)
            {
                (*at, *had) = go(stance, path, follow, at, had, true, dt);
                continue;
            }
            if world.get::<KinematicPath>(*entity).is_none() {
                // It is the game's to move, or stands. It does not go on as its path did.
                if world.get::<Follow>(*entity).is_some() {
                    let _ = world.remove::<Follow>(*entity);
                    let _ = world.insert(*entity, Velocity::default());
                }
                continue;
            }
            let Some(velocity) = Self::step(world, *entity, vehicle, dt) else {
                continue;
            };
            match world.get::<Velocity>(*entity) {
                Some(had) if *had == velocity => {}
                Some(_) => {
                    if let Some(had) = world.get_mut::<Velocity>(*entity) {
                        *had = velocity;
                    }
                }
                None => {
                    let _ = world.insert(*entity, velocity);
                }
            }
        }
    }

    /// Moves one vehicle a tick along its path and says how it went. Nothing for one whose model is
    /// not loaded.
    fn step(world: &mut World, entity: Entity, vehicle: &Vehicle, dt: f32) -> Option<Velocity> {
        let at = *world.get::<WorldTransform>(entity)?;
        let stance = world
            .resource::<VehicleModels>()?
            .get(vehicle.model)?
            .stance();
        let had = world.get::<Follow>(entity).copied();
        let velocity = world.get::<Velocity>(entity).copied().unwrap_or_default();
        let had_body = had.is_none() && world.get::<KeptCollider>(entity).is_some();
        let path = world.get_mut::<KinematicPath>(entity)?;
        let take = || Follow::taking_over(&stance, path, &at, &velocity, dt);
        // One that is new here, or too far off its path, is put on it.
        let known = had.or_else(|| had_body.then(take).flatten());
        let mut follow = known.unwrap_or_default();
        let is_known = known.is_some();
        let (next, velocity) = go(&stance, path, &mut follow, &at, &velocity, is_known, dt);
        match world.get_mut::<Follow>(entity) {
            Some(slot) => *slot = follow,
            None => {
                let _ = world.insert(entity, follow);
                // One that was parked moves off.
                let _ = world.remove::<KeptWheels>(entity);
            }
        }
        *world.get_mut::<WorldTransform>(entity)? = next;
        // Where frames are drawn between ticks it is from now on, with a body or without, so that
        // nothing is seen of a body that comes. Only once it is on its path: not from where it was
        // spawned.
        if had.is_none() && world.resource::<TickAlpha>().is_some() {
            PreviousTransform::track(world, entity);
        }
        Some(velocity)
    }
}

/// Moves a vehicle a tick along its path: where it is then, and how it went. `known` is false for
/// one that is put on its path.
fn go(
    stance: &Stance,
    path: &mut KinematicPath,
    follow: &mut Follow,
    at: &WorldTransform,
    velocity: &Velocity,
    known: bool,
    dt: f32,
) -> (WorldTransform, Velocity) {
    let next = follow.step(stance, path, at, dt);
    // What it did this tick, unless it was put on this path: then as it goes along it, for a
    // jump is no speed to give to a body.
    let fastest = follow.speed_mps.max(velocity.linear.length());
    let far = next.position.distance(at.position) > f64::from(fastest * dt + PUT_M);
    let went = if !known || far {
        let along = |ahead_m| on_path(stance, path, ahead_m, follow.speed_mps);
        [along(-follow.speed_mps * dt), along(0.0)]
    } else {
        [*at, next]
    };
    let place = |at: &WorldTransform| at.position.offset(at.rotation.rotate(stance.com));
    let per_s = 1.0 / dt;
    let velocity = Velocity {
        linear: place(&went[1]).relative_to(place(&went[0])) * per_s,
        angular: turn_of(went[1].rotation * went[0].rotation.inverse()) * per_s,
    };
    (next, velocity)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn facing_turns_the_axes_every_way() {
        for step in 0..64 {
            for climb in [-1.0f32, -0.1, 0.0, 0.3, 1.4] {
                let turn = std::f32::consts::TAU * step as f32 / 64.0;
                let flat = Vec3::new(turn.sin(), 0.0, turn.cos());
                let ahead = flat * climb.cos() + Vec3::Y * climb.sin();
                let up = Vec3::Y * climb.cos() - flat * climb.sin();
                let q = facing(ahead, up);
                assert!((q.rotate(-Vec3::Z) - ahead).length() < 1e-6, "{ahead:?}");
                assert!((q.rotate(Vec3::Y) - up).length() < 1e-6, "{ahead:?}");
            }
        }
    }
}
