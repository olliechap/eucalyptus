//! `vehicles.lod`: how much of its model each vehicle runs, by how far it is from where anyone looks
//! (vehicles spec, Fidelity LOD).

use euc_diagnostics::{MetricDesc, Metrics};
use euc_ecs::{Component, Entity, QueryState, Resource, World};
use euc_math::{det, Quat, Vec3, WorldPos};
use euc_physics::{
    BodyHandle, Collider, OverlapHit, PhysicsWorld, QueryFilter, Ray, RayHit, SceneQuery,
    SurfaceType, Velocity, WorldTransform,
};
use serde::{Deserialize, Serialize};

use crate::follow::{eased, place_on, Follow};
use crate::hull::{floats_at, tick_of, StepWater, WorldWater};
use crate::lean::lean_for;
use crate::plugin::{KeptCollider, KeptWheels, Pairing};
use crate::ride::{mounts, settled, Ride};
use crate::{
    ChassisKinematics, DamageEffects, ExternalVehicle, Fidelity, KinematicPath, Vehicle,
    VehicleDamage, VehicleInput, VehicleModel, VehicleModels, VehicleSettings, Wheels, MAX_WHEELS,
};

/// How far above its suspension's top a wheel looks for ground from, and how far below.
const LOOK_UP_M: f32 = 1.0;
const LOOK_DOWN_M: f32 = 20.0;
/// How near to its place on its springs a chassis is before it gets a body; further off than
/// [`TOO_FAR_M`] the ground is not what the path said, and easing onto it makes no sense.
const SETTLED_M: f32 = 0.004;
pub(crate) const TOO_FAR_M: f32 = 0.3;
/// How far above where it lies a vehicle without all its wheels is looked at for room.
const LIES_M: f32 = 0.1;
/// Longer than this a vehicle does not ease: the ground changes under it faster than it can.
const LONGEST_EASE_S: f32 = 2.0;
/// How long a boat takes from its path onto the water as it is there. No further off than the
/// second it is put on it: its path was drawn for another water.
const FLOAT_S: f32 = 2.0;
const TOO_FAR_AFLOAT_M: f32 = 3.0;
/// Slower than this, in m/s and rad/s, for this long, a vehicle stands. At rest a body's velocity
/// still holds a part of a tick's gravity.
const STILL: f32 = 0.1;
const STILL_S: f32 = 1.0;
/// The least cosine to upright at which a vehicle is not lying on its side.
pub(crate) const UPRIGHT: f32 = 0.7;

/// Whether a vehicle is about as upright as it goes: a two-wheeler that turns leans.
pub(crate) fn is_upright(model: &VehicleModel, turn: Quat, velocity: &Velocity) -> bool {
    let mut calls_for = Vec3::Y;
    if model.desc().class.is_two_wheeler() {
        let nose = turn.rotate(-Vec3::Z);
        let across = -velocity.angular.y * velocity.linear.dot(nose);
        let lean = lean_for(across, model.desc().lean.most_rad);
        let right = nose.cross(Vec3::Y).normalize_or_zero();
        calls_for = Vec3::Y * det::cos(lean) + right * det::sin(lean);
    }
    turn.rotate(Vec3::Y).dot(calls_for) >= UPRIGHT
}

/// Hands a vehicle's [`Vehicle::fidelity`] to `vehicles.lod`: Full near a [`VehicleFocus`], Reduced
/// further out, and Kinematic along its [`KinematicPath`] beyond. Without this component the
/// fidelity is the game's to set.
///
/// For vehicles simulated with authority: a server's, or a game's without one. A vehicle that a
/// client predicts runs at Full fidelity on both sides and has none.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct VehicleLod {
    /// How long it has stood still, and how long it has been easing onto its springs, in ticks.
    still: u16,
    easing: u16,
}

impl Component for VehicleLod {}

/// Where vehicles are looked at from: a client's player, or every player of a server. Gameplay
/// writes it before [`crate::VehicleSet::PREPARE`]. While it is empty no fidelity changes.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct VehicleFocus(pub Vec<WorldPos>);

impl Resource for VehicleFocus {}

/// What `vehicles.lod` found on the last tick.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct VehicleLodStats {
    /// Vehicles at each fidelity, those without a [`VehicleLod`] included.
    pub full: u32,
    pub reduced: u32,
    pub kinematic: u32,
    /// Vehicles past `vehicles.max_full` and `vehicles.max_reduced`: a cap gives way where a
    /// vehicle may not be demoted.
    pub over_full: u32,
    pub over_reduced: u32,
    /// Bodies made or removed.
    pub changes: u32,
    /// Vehicles that wait for a body, or to give theirs up.
    pub waiting: u32,
}

impl Resource for VehicleLodStats {}

/// The metrics [`VehicleLodStats::publish`] writes, for the engine's metric registry.
pub const VEHICLE_METRICS: [MetricDesc; 6] = [
    MetricDesc::gauge("euc.vehicles.full", "count", "Vehicles at Full fidelity."),
    MetricDesc::gauge(
        "euc.vehicles.reduced",
        "count",
        "Vehicles at Reduced fidelity.",
    ),
    MetricDesc::gauge(
        "euc.vehicles.kinematic",
        "count",
        "Vehicles that follow a path without a body.",
    ),
    MetricDesc::gauge(
        "euc.vehicles.over_cap",
        "count",
        "Vehicles past vehicles.max_full and vehicles.max_reduced.",
    ),
    MetricDesc::gauge(
        "euc.vehicles.lod_waiting",
        "count",
        "Vehicles that wait for a body, or to give theirs up.",
    ),
    MetricDesc::counter(
        "euc.vehicles.lod_change",
        "count",
        "Bodies made or removed as vehicles came near or went away.",
    ),
];

impl VehicleLodStats {
    /// Writes a tick's numbers to `metrics` as [`VEHICLE_METRICS`]. Once a tick, by whoever owns
    /// both.
    pub fn publish(&self, metrics: &Metrics) {
        for (name, value) in [
            ("euc.vehicles.full", self.full),
            ("euc.vehicles.reduced", self.reduced),
            ("euc.vehicles.kinematic", self.kinematic),
            (
                "euc.vehicles.over_cap",
                self.over_full.saturating_add(self.over_reduced),
            ),
            ("euc.vehicles.lod_waiting", self.waiting),
        ] {
            metrics.set_gauge(name, i64::from(value));
        }
        if self.changes > 0 {
            metrics.inc("euc.vehicles.lod_change", u64::from(self.changes));
        }
    }
}

struct Seen {
    entity: Entity,
    vehicle: Vehicle,
    /// To the nearest focus, and how much further out than it is promoted it is demoted.
    distance: f32,
    slack: f32,
    limits: [f32; 2],
    wants: Fidelity,
    lod: VehicleLod,
    now: Now,
}

/// What a vehicle does, which decides little and is read with the rest of it.
#[derive(Clone, Copy, Default)]
struct Now {
    /// It has a body and stands still, without throttle.
    still: bool,
    /// It is on its path, too damaged to follow it.
    crippled: bool,
    /// It eases to where it would get its body.
    eases: bool,
}

/// All that is read of each vehicle on every tick.
type Parts = (
    (Entity, &'static Vehicle, Option<&'static ExternalVehicle>),
    (
        Option<&'static VehicleLod>,
        Option<&'static Wheels>,
        Option<&'static WorldTransform>,
        Option<&'static Velocity>,
        Option<&'static VehicleInput>,
    ),
    (
        Option<&'static KinematicPath>,
        Option<&'static Follow>,
        Option<&'static VehicleDamage>,
    ),
);

/// The `vehicles.lod` system.
#[derive(Default)]
pub(crate) struct LodSystem {
    vehicles: Option<QueryState<Parts>>,
    seen: Vec<Seen>,
    hits: Vec<OverlapHit>,
    /// The vehicles that got bodies this tick, which no query can see yet: where, and how large.
    new: Vec<(WorldPos, f32)>,
    /// The bodies that vehicles' wheels stand on: such a one keeps its body.
    carrying: Vec<BodyHandle>,
}

impl LodSystem {
    pub fn run(&mut self, world: &mut World) {
        let mut stats = VehicleLodStats::default();
        let settings = world
            .resource::<VehicleSettings>()
            .copied()
            .unwrap_or_default();
        self.gather(world, &settings, &mut stats);
        if world
            .resource::<VehicleFocus>()
            .is_some_and(|f| !f.0.is_empty())
        {
            self.choose(&settings, [stats.full, stats.reduced]);
            self.change(world, settings.max_lod_changes_per_tick, &mut stats);
        }
        for seen in &self.seen {
            match seen.vehicle.fidelity {
                Fidelity::Full => stats.full += 1,
                Fidelity::Reduced => stats.reduced += 1,
                Fidelity::Kinematic => stats.kinematic += 1,
            }
        }
        stats.over_full = stats.full.saturating_sub(settings.max_full);
        stats.over_reduced = stats.reduced.saturating_sub(settings.max_reduced);
        if let Some(slot) = world.resource_mut::<VehicleLodStats>() {
            *slot = stats;
        }
    }

    /// Every vehicle with a [`VehicleLod`]; `stats` counts the others.
    fn gather(
        &mut self,
        world: &mut World,
        settings: &VehicleSettings,
        stats: &mut VehicleLodStats,
    ) {
        let vehicles = self.vehicles.get_or_insert_with(|| world.query());
        self.seen.clear();
        self.carrying.clear();
        let focus = world.resource::<VehicleFocus>();
        let models = world.resource::<VehicleModels>();
        for (vehicle, own, follows) in vehicles.iter(world) {
            let (entity, vehicle, external) = vehicle;
            let (own_lod, wheels, at, velocity, input) = own;
            let (path, follow, damage) = follows;
            if let Some(wheels) = wheels {
                self.carrying.extend(wheels.bodies());
            }
            let Some(own_lod) = own_lod.filter(|_| external.is_none()) else {
                match vehicle.fidelity {
                    Fidelity::Full => stats.full += 1,
                    Fidelity::Reduced => stats.reduced += 1,
                    Fidelity::Kinematic => stats.kinematic += 1,
                }
                continue;
            };
            let distance = at.map_or(f64::MAX, |at| {
                let places = focus.map_or(&[][..], |focus| &focus.0);
                places
                    .iter()
                    .map(|p| at.position.distance(*p))
                    .fold(f64::MAX, f64::min)
            });
            let model = models.and_then(|models| models.get(vehicle.model));
            let lod = model.map(|model| &model.desc().lod);
            let on_path = vehicle.fidelity == Fidelity::Kinematic;
            let now = Now {
                still: !on_path
                    && velocity.is_some_and(is_still)
                    && input.is_none_or(|input| input.sanitised().throttle == 0.0),
                crippled: on_path
                    && path.is_some()
                    && model.zip(damage).is_some_and(|(model, damage)| {
                        DamageEffects::of(model.desc(), damage).is_crippled()
                    }),
                eases: on_path && follow.is_some_and(Follow::eases),
            };
            let full = lod
                .and_then(|lod| lod.full_distance_m)
                .unwrap_or(settings.full_lod_distance_m);
            let reduced = lod
                .and_then(|lod| lod.reduced_distance_m)
                .unwrap_or(settings.reduced_lod_distance_m);
            self.seen.push(Seen {
                entity,
                vehicle: *vehicle,
                distance: distance as f32,
                slack: lod.map_or(0.0, |lod| lod.hysteresis_m),
                limits: [full, reduced.max(full)],
                wants: Fidelity::Kinematic,
                lod: *own_lod,
                now,
            });
        }
    }

    /// What each vehicle should run: by its distance, and the nearest first where there is not room
    /// for all. `held` slots belong to vehicles that are not this system's.
    fn choose(&mut self, settings: &VehicleSettings, held: [u32; 2]) {
        for (index, (fidelity, most)) in [
            (Fidelity::Full, settings.max_full),
            (Fidelity::Reduced, settings.max_reduced),
        ]
        .into_iter()
        .enumerate()
        {
            // One that has a slot keeps it until another is nearer by the slack.
            let rank = |seen: &Seen| {
                let has = seen.vehicle.fidelity <= fidelity;
                seen.distance - if has { seen.slack } else { 0.0 }
            };
            self.seen.sort_unstable_by(|a, b| {
                rank(a)
                    .total_cmp(&rank(b))
                    .then(a.entity.to_bits().cmp(&b.entity.to_bits()))
            });
            let mut left = most.saturating_sub(held[index]);
            for seen in &mut self.seen {
                if left == 0 {
                    break;
                }
                if seen.wants == Fidelity::Kinematic && rank(seen) <= seen.limits[index] {
                    seen.wants = fidelity;
                    left -= 1;
                }
            }
        }
        self.seen.sort_unstable_by(|a, b| {
            a.distance
                .total_cmp(&b.distance)
                .then(a.entity.to_bits().cmp(&b.entity.to_bits()))
        });
    }

    fn carries(&self, world: &World, entity: Entity) -> bool {
        let physics = world.resource::<PhysicsWorld>();
        let body = physics.and_then(|physics| physics.body_of(entity));
        body.is_some_and(|body| self.carrying.contains(&body))
    }

    fn change(&mut self, world: &mut World, most: u32, stats: &mut VehicleLodStats) {
        self.new.clear();
        let mut seen = std::mem::take(&mut self.seen);
        for seen in &mut seen {
            let Seen {
                entity,
                vehicle,
                wants,
                lod: was,
                now,
                ..
            } = seen;
            let was = *was;
            let mut lod = was;
            let had = vehicle.fidelity;
            // One that was damaged on its path cannot follow it any more.
            if *wants == Fidelity::Kinematic && now.crippled {
                *wants = Fidelity::Reduced;
            }
            lod.still = if now.still {
                lod.still.saturating_add(1)
            } else {
                0
            };
            if had == Fidelity::Kinematic {
                if *wants == Fidelity::Kinematic {
                    lod.easing = 0;
                    if now.eases {
                        settle(world, *entity, None, None);
                    }
                } else if stats.changes < most && self.promote(world, *entity, vehicle, &mut lod) {
                    vehicle.fidelity = *wants;
                    stats.changes += 1;
                } else {
                    stats.waiting += 1;
                }
            } else if *wants == Fidelity::Kinematic {
                if stats.changes < most
                    && !self.carries(world, *entity)
                    && may_leave(world, *entity, vehicle, &lod)
                {
                    vehicle.fidelity = Fidelity::Kinematic;
                    stats.changes += 1;
                } else {
                    // Until then it runs as little of its model as it can with a body.
                    vehicle.fidelity = Fidelity::Reduced;
                    stats.waiting += 1;
                }
            } else {
                vehicle.fidelity = *wants;
            }
            if lod != was
                && let Some(slot) = world.get_mut::<VehicleLod>(*entity)
            {
                *slot = lod;
            }
            if vehicle.fidelity != had
                && let Some(slot) = world.get_mut::<Vehicle>(*entity)
            {
                slot.fidelity = vehicle.fidelity;
            }
        }
        self.seen = seen;
    }

    /// Makes a Kinematic vehicle ready for a body: true once it is, with the wheels it goes on from.
    /// Until then it eases onto its springs, or waits for ground or for room.
    fn promote(
        &mut self,
        world: &mut World,
        entity: Entity,
        vehicle: &Vehicle,
        lod: &mut VehicleLod,
    ) -> bool {
        let model = world
            .resource::<VehicleModels>()
            .and_then(|models| models.get(vehicle.model));
        let damage = model.map_or_else(DamageEffects::default, |model| {
            DamageEffects::in_world(world, entity, model)
        });
        let at = world.get::<WorldTransform>(entity).copied();
        let stand = at.and_then(|at| {
            stand(
                world,
                entity,
                vehicle,
                &damage,
                &at,
                Look {
                    up_m: LOOK_UP_M,
                    room: Some(&self.new),
                    going: &[],
                },
                &mut self.hits,
            )
            .ok()
        });
        let Some(stand) = stand else {
            lod.easing = 0;
            settle(world, entity, None, None);
            return false;
        };
        // One that parked without a path stands on its springs already, and goes on as it was.
        let parked = world
            .get::<KeptWheels>(entity)
            .is_some_and(|kept| world.get::<WorldTransform>(entity) == Some(&kept.at));
        let far = stand
            .off_m
            .iter()
            .fold(0.0f32, |most, off| most.max(off.abs()));
        let limit = (LONGEST_EASE_S / stand.dt) as u16;
        if stand.floats && far <= TOO_FAR_AFLOAT_M && (far >= SETTLED_M || lod.easing > 0) {
            // On the last tick it is where the water then has it, whatever that did meanwhile.
            let left = ((FLOAT_S / stand.dt) as u16).saturating_sub(lod.easing);
            if left > 0 {
                lod.easing += 1;
                let share = Some(1.0 / f32::from(left));
                if world.get::<KinematicPath>(entity).is_some() {
                    settle(world, entity, Some(stand.settle), share);
                } else if let Some(at) = world.get_mut::<WorldTransform>(entity) {
                    *at = eased(&stand.model.stance(), at, stand.settle, share, stand.dt);
                }
                return false;
            }
        }
        if !parked && !stand.floats && (SETTLED_M..=TOO_FAR_M).contains(&far) && lod.easing < limit
        {
            lod.easing += 1;
            if world.get::<KinematicPath>(entity).is_some() {
                settle(world, entity, Some(stand.settle), None);
            } else if let Some(at) = world.get_mut::<WorldTransform>(entity) {
                *at = eased(&stand.model.stance(), at, stand.settle, None, stand.dt);
            }
            return false;
        }
        if !parked {
            let stands = &stand.wheels[..stand.model.desc().wheel_count()];
            let wheels = Wheels::rolling(&stand.model, &stand.chassis, &damage, stands, stand.dt);
            let _ = world.insert(entity, wheels);
            // What it kept is from where it stood before it was moved.
            let _ = world.remove::<KeptWheels>(entity);
        }
        self.new.push((stand.chassis.position, stand.radius_m));
        *lod = VehicleLod::default();
        true
    }
}

/// How [`stand`] looks.
#[derive(Clone, Copy)]
pub(crate) struct Look<'a> {
    /// How far above its suspension's top a wheel looks for ground from.
    pub up_m: f32,
    /// Asks for room, also from these new bodies, which no query can see yet.
    pub room: Option<&'a [(WorldPos, f32)]>,
    /// These are about to go: they carry no wheel and are in nobody's way.
    pub going: &'a [Entity],
}

impl Look<'_> {
    fn goes(&self, entity: Option<Entity>) -> bool {
        entity.is_some_and(|entity| self.going.contains(&entity))
    }

    /// [`SceneQuery::raycast_exact`] past whatever goes.
    pub fn ground(&self, query: &SceneQuery, ray: &Ray, filter: &QueryFilter) -> Option<RayHit> {
        let hit = query.raycast_exact(ray, filter)?;
        if !self.goes(hit.entity) {
            return Some(hit);
        }
        let mut hits = Vec::new();
        query.raycast_all(ray, filter, &mut hits);
        let stays = hits.into_iter().find(|hit| !self.goes(hit.entity))?;
        query.raycast_exact(ray, &filter.only_body(stays.body))
    }
}

/// Where a vehicle at `at` would stand with a body of its own. Refused without ground under every
/// wheel it has, or with another body where its own would be.
pub(crate) fn stand(
    world: &World,
    entity: Entity,
    vehicle: &Vehicle,
    damage: &DamageEffects,
    at: &WorldTransform,
    look: Look<'_>,
    hits: &mut Vec<OverlapHit>,
) -> Result<Stand, &'static str> {
    let (Some(models), Some(physics)) = (
        world.resource::<VehicleModels>(),
        world.resource::<PhysicsWorld>(),
    ) else {
        return Err("there is no physics");
    };
    let model = models.get(vehicle.model).ok_or("its model is not loaded")?;
    let desc = model.desc();
    let collider: &Collider = world
        .get::<KeptCollider>(entity)
        .map_or(model.collider(), |kept| &kept.0);
    let query = physics.query();
    let mut filter = QueryFilter::default().layers(physics.desc().matrix.row(collider.layer));
    if let Some(own) = physics.body_of(entity) {
        filter = filter.exclude_body(own);
    }

    let up = at.rotation.rotate(Vec3::Y);
    let mut ground = [0.0; MAX_WHEELS];
    let mut wheels = [(0.0, SurfaceType::default()); MAX_WHEELS];
    for (index, (axle, mount)) in mounts(desc).enumerate() {
        if damage.is_lost(index) {
            continue;
        }
        let from = at
            .position
            .offset(at.rotation.rotate(mount) + up * look.up_m);
        let ray = Ray::new(from, -up, look.up_m + LOOK_DOWN_M);
        let hit = look
            .ground(&query, &ray, &filter)
            .ok_or("a wheel has no ground under it")?;
        let wheel = &desc.axles[axle].wheel;
        ground[index] = mount.y + look.up_m - hit.distance;
        let compression = wheel.suspension.rest_length_m + damage.radius_m(index, wheel)
            - (mount.y - ground[index]);
        wheels[index] = (
            compression,
            physics.desc().materials.get(hit.material).surface,
        );
    }

    let half = desc.chassis.half_extents_m;
    let radius_m = crate::model::vec3(half).length();
    let off = |ride: &Ride| {
        let settle = [ride.height_m, ride.rear, ride.right];
        (
            settle,
            [settle[0], settle[1] * half[2], settle[2] * half[0]],
        )
    };
    let taken = |(place, radius): &(WorldPos, f32)| {
        at.position.distance(*place) < f64::from(radius + radius_m)
    };
    if look.room.is_some_and(|new| new.iter().any(taken)) {
        return Err("another vehicle is in the way");
    }
    hits.clear();
    if look.room.is_some() {
        // What has lost a wheel lies on the ground, which is not in its way.
        let lifted = if damage.lost_wheels() > 0 {
            up * LIES_M
        } else {
            Vec3::ZERO
        };
        query.overlap(
            &collider.shape,
            at.position
                .offset(at.rotation.rotate(collider.local.translation) + lifted),
            at.rotation * collider.local.rotation,
            &filter,
            hits,
        );
        hits.retain(|hit| !look.goes(hit.entity));
    }
    if !hits.is_empty() {
        return Err("something is in the way");
    }

    let water = WorldWater::of(world, physics.desc().tick_hz);
    let afloat = water.as_ref().filter(|_| desc.wheel_count() == 0);
    let afloat = afloat.and_then(|water| {
        let water = StepWater::new(water, tick_of(world, physics.tick()), physics.desc());
        floats_at(&water, desc, damage.hull(), at.position, at.rotation)
    });
    // What has lost a wheel falls to where it lies.
    let (settle, off_m) = if let Some(ride) = &afloat {
        off(ride)
    } else if desc.wheel_count() == 0 || damage.lost_wheels() > 0 {
        ([0.0; 3], [0.0; 3])
    } else {
        off(&settled(desc, damage, &ground[..desc.wheel_count()]).0)
    };
    let velocity = world.get::<Velocity>(entity).copied().unwrap_or_default();
    Ok(Stand {
        model: model.clone(),
        chassis: ChassisKinematics {
            position: at.position,
            rotation: at.rotation,
            linear: velocity.linear,
            angular: velocity.angular,
            body: None,
        },
        wheels,
        floats: afloat.is_some(),
        settle,
        off_m,
        radius_m,
        dt: physics.desc().tick_dt(),
    })
}

/// See [`stand`].
pub(crate) struct Stand {
    pub model: VehicleModel,
    pub chassis: ChassisKinematics,
    /// How far each wheel's spring is compressed there, and what it stands on.
    pub wheels: [(f32, SurfaceType); MAX_WHEELS],
    /// It has no wheels, and water that would carry it.
    pub floats: bool,
    /// How far the chassis is off its place on its springs, or on the water: [`Follow::settle`], and in metres at
    /// its ends.
    pub settle: [f32; 3],
    off_m: [f32; 3],
    radius_m: f32,
    pub dt: f32,
}

fn settle(world: &mut World, entity: Entity, settle: Option<[f32; 3]>, share: Option<f32>) {
    if world
        .get::<Follow>(entity)
        .is_some_and(|f| (f.settle, f.share) != (settle, share))
        && let Some(follow) = world.get_mut::<Follow>(entity)
    {
        follow.settle = settle;
        follow.share = share;
    }
}

pub(crate) fn is_still(velocity: &Velocity) -> bool {
    velocity.linear.length() < STILL && velocity.angular.length() < STILL
}

fn crippled(world: &World, entity: Entity, vehicle: &Vehicle) -> bool {
    world
        .resource::<VehicleModels>()
        .and_then(|models| models.get(vehicle.model))
        .is_some_and(|model| DamageEffects::in_world(world, entity, model).is_crippled())
}

/// Whether a vehicle may give its body up: upright and on all the wheels it has, near its path,
/// along it and fit to follow it, or, without a path, standing still.
fn may_leave(world: &World, entity: Entity, vehicle: &Vehicle, lod: &VehicleLod) -> bool {
    let check = || {
        let at = world.get::<WorldTransform>(entity)?;
        let model = world.resource::<VehicleModels>()?.get(vehicle.model)?;
        // An impulse that waits belongs to the body.
        if world.get::<Pairing>(entity).is_some_and(Pairing::waits) {
            return None;
        }
        let wheels = world.get::<Wheels>(entity)?;
        // What carries it would drive away from under it.
        if wheels.on_moving_ground() {
            return None;
        }
        let lost = DamageEffects::in_world(world, entity, model).lost_wheels();
        let velocity = world.get::<Velocity>(entity).copied().unwrap_or_default();
        if wheels.has_fallen()
            || !is_upright(model, at.rotation, &velocity)
            || wheels.grounded() + lost < model.desc().wheel_count()
        {
            return None;
        }
        Some(match world.get::<KinematicPath>(entity) {
            Some(path) => {
                !crippled(world, entity, vehicle) && place_on(&model.stance(), path, at).is_some()
            }
            None => {
                let dt = world.resource::<PhysicsWorld>()?.desc().tick_dt();
                f32::from(lod.still) * dt >= STILL_S
            }
        })
    };
    check().unwrap_or(false)
}
