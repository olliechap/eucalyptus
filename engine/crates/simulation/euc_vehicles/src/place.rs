//! Putting vehicles somewhere: a starting grid, or back on the track (GAME-74).

use euc_asset_db::AssetId;
use euc_ecs::{Entity, World};
use euc_math::{Quat, Vec3, WorldPos};
use euc_physics::{
    sync_in_entity, BodyKind, PhysicsWorld, PreviousTransform, QueryFilter, Ray, RayHit, RigidBody,
    Velocity, WorldTransform,
};

use crate::lod::{stand, Look};
use crate::repair::{settled_by, Standing, LIFT_M, LOOK_UP_M, ROUNDS};
use crate::{
    spawn_vehicle, AssistMask, DamageEffects, DamagePhase, ExternalVehicle, Fidelity,
    KinematicPath, Vehicle, VehicleDamage, VehicleError, VehicleInput, VehicleModel, VehicleModels,
    VehicleSpawn, Wheels,
};

/// How far above and below the place that is asked for its ground, or its water, may be.
const OFF_M: f32 = 2.0;
/// How far the ground under the wheels may be from that under the middle. More is a roof, or a hole.
const UNEVEN_M: f32 = 0.5;
/// Two chassis stand further apart than this.
const APART_M: f32 = 0.05;

/// Where a vehicle is to stand.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VehiclePlace {
    pub vehicle: Entity,
    /// On the ground under its middle, or on the water; up to 2 m above or below it is found.
    pub at: WorldPos,
    /// Which way it points, in radians about up. 0 points down -Z.
    pub yaw: f32,
}

/// [`place_vehicles`] for one.
pub fn place_vehicle(world: &mut World, place: VehiclePlace) -> Result<(), VehicleError> {
    place_vehicles(world, &[place], &[])
}

/// Puts vehicles somewhere else, all of them or none: at rest on their springs, or afloat, one
/// that lay on its side upright, and drawn there at once. What is broken stays broken. None is in
/// the way of another where it stood before, nor is `also_going`, whatever else is about to be
/// moved.
///
/// Refuses a vehicle that follows a [`KinematicPath`] or that a network steps, one that exploded or
/// lost a wheel, and a place without ground under a wheel or water under a hull, or without room.
/// Then nothing changes. Call it between ticks, or before [`crate::VehicleSet::PREPARE`].
pub fn place_vehicles(
    world: &mut World,
    places: &[VehiclePlace],
    also_going: &[Entity],
) -> Result<(), VehicleError> {
    let mut going: Vec<Entity> = places.iter().map(|place| place.vehicle).collect();
    going.sort_unstable_by_key(|entity| entity.to_bits());
    if let Some(twice) = going.windows(2).find(|two| two[0] == two[1]) {
        return Err(VehicleError::CannotPlace(
            twice[0],
            "it is to go to two places",
        ));
    }
    going.extend_from_slice(also_going);
    let mut found: Vec<(Entity, Standing, DamageEffects)> = Vec::with_capacity(places.len());
    for place in places {
        let (standing, damage) = standing_at(world, place, &going)?;
        for (_, other, _) in &found {
            if overlap(&boxed(other), &boxed(&standing)) {
                let why = "another is to go there too";
                return Err(VehicleError::CannotPlace(place.vehicle, why));
            }
        }
        found.push((place.vehicle, standing, damage));
    }
    for (vehicle, standing, damage) in found {
        standing.place(world, vehicle, &damage);
        PreviousTransform::snap(world, vehicle);
        // Whoever is placed next, in this tick too, sees it there.
        let physics = world.resource::<PhysicsWorld>();
        if physics.is_some_and(|physics| physics.body_of(vehicle).is_some()) {
            let _ = sync_in_entity(world, vehicle);
        }
    }
    Ok(())
}

/// A new vehicle that stands on its springs on the ground at `at`, or floats there, or none:
/// refuses what [`spawn_vehicle`] and [`place_vehicle`] refuse, and then nothing is left behind.
/// `at` and `yaw` are as in [`VehiclePlace`], and something less than 0.5 m high counts as ground.
/// Call it where [`place_vehicle`] may be called.
///
/// Its [`VehicleInput`] holds it there: the handbrake is on, or full brakes where it has wheels and
/// no handbrake, and a two-wheeler has every assist, for `balance` is its stand. Whoever takes the
/// vehicle writes the whole input.
pub fn spawn_standing_vehicle(
    world: &mut World,
    model: AssetId,
    at: WorldPos,
    yaw: f32,
    fidelity: Fidelity,
) -> Result<Entity, VehicleError> {
    let spawn = VehicleSpawn {
        fidelity,
        ..VehicleSpawn::at(model, at)
    };
    let vehicle = spawn_vehicle(world, &spawn)?;
    let place = VehiclePlace { vehicle, at, yaw };
    let (standing, damage) = match standing_at(world, &place, &[vehicle]) {
        Ok(found) => found,
        Err(why) => {
            let _ = world.despawn(vehicle);
            return Err(why);
        }
    };
    let desc = standing.stand.model.desc();
    let handbrake = desc.axles.iter().any(|axle| axle.handbrake);
    let holds = VehicleInput {
        handbrake,
        // With a hull it would run the propeller astern.
        brake: if handbrake || desc.wheel_count() == 0 || desc.hull.is_some() {
            0.0
        } else {
            1.0
        },
        assists_override: desc.class.is_two_wheeler().then_some(AssistMask::ALL),
        ..VehicleInput::default()
    };
    // Its wheels stand from the first tick: they do not fall onto their springs.
    let _ = world.insert(vehicle, Wheels::default());
    standing.place(world, vehicle, &damage);
    let _ = world.insert(vehicle, holds);
    let _ = sync_in_entity(world, vehicle);
    Ok(vehicle)
}

/// Where a vehicle's chassis is and how it is turned, for crates that do not know physics. None
/// for what is not a vehicle.
pub fn vehicle_pose(world: &World, vehicle: Entity) -> Option<(WorldPos, Quat)> {
    world.get::<Vehicle>(vehicle)?;
    let at = world.get::<WorldTransform>(vehicle)?;
    Some((at.position, at.rotation))
}

/// How fast a vehicle's chassis moves. None for what is not a vehicle.
pub fn vehicle_velocity(world: &World, vehicle: Entity) -> Option<Vec3> {
    world.get::<Vehicle>(vehicle)?;
    let velocity = world.get::<Velocity>(vehicle);
    Some(velocity.map_or(Vec3::ZERO, |v| v.linear))
}

/// Whether [`place_vehicles`] takes `vehicle` at all, wherever it is to go.
pub fn may_place_vehicle(world: &World, vehicle: Entity) -> Result<(), VehicleError> {
    let model = world
        .get::<Vehicle>(vehicle)
        .and_then(|v| world.resource::<VehicleModels>()?.get(v.model))
        .ok_or(VehicleError::NoChassis(vehicle))?;
    whole_enough(world, vehicle, model).map(|_| ())
}

fn whole_enough(
    world: &World,
    vehicle: Entity,
    model: &VehicleModel,
) -> Result<DamageEffects, VehicleError> {
    let no = |why| VehicleError::CannotPlace(vehicle, why);
    if world.get::<KinematicPath>(vehicle).is_some() {
        return Err(no("it follows a path"));
    }
    if world.get::<ExternalVehicle>(vehicle).is_some() {
        return Err(no("a network steps it"));
    }
    let damage = DamageEffects::in_world(world, vehicle, model);
    let phase = world.get::<VehicleDamage>(vehicle).map(|d| d.phase());
    if phase == Some(DamagePhase::Exploded) {
        return Err(no("it exploded"));
    }
    if damage.lost_wheels() > 0 {
        return Err(no("it has lost a wheel"));
    }
    Ok(damage)
}

fn standing_at(
    world: &World,
    place: &VehiclePlace,
    going: &[Entity],
) -> Result<(Standing, DamageEffects), VehicleError> {
    let vehicle = place.vehicle;
    let model: VehicleModel = world
        .get::<Vehicle>(vehicle)
        .and_then(|v| world.resource::<VehicleModels>()?.get(v.model).cloned())
        .ok_or(VehicleError::NoChassis(vehicle))?;
    let no = |why| VehicleError::CannotPlace(vehicle, why);
    let is = *world
        .get::<Vehicle>(vehicle)
        .ok_or(VehicleError::NoChassis(vehicle))?;
    let physics = world
        .resource::<PhysicsWorld>()
        .ok_or(VehicleError::NoPhysics)?;
    let asked = place.at.0;
    if ![asked.x, asked.y, asked.z, f64::from(place.yaw)]
        .iter()
        .all(|v| v.is_finite())
    {
        return Err(no("the place is not a number"));
    }
    let damage = whole_enough(world, vehicle, &model)?;
    let afloat = model.desc().wheel_count() == 0;
    let height = model.stance().ride().height_m;
    // The ground that is nearest below something above the place, or, under none, further up.
    let look = |room| Look {
        up_m: LOOK_UP_M,
        room,
        going,
    };
    let mut floor = place.at;
    if !afloat {
        let query = physics.query();
        let filter =
            QueryFilter::default().layers(physics.desc().matrix.row(model.collider().layer));
        let under = |up: f32| {
            let ray = Ray::new(place.at.offset(Vec3::Y * up), -Vec3::Y, up + OFF_M);
            look(None)
                .ground(&query, &ray, &filter)
                .map(|hit| (up, hit))
        };
        // From inside the ground nothing is under it.
        let hit = under(LIFT_M).filter(|(_, hit)| hit.distance > 0.0);
        let (up, hit) = hit
            .or_else(|| under(OFF_M).filter(|(_, hit)| hit.distance > 0.0 && !is_loose(world, hit)))
            .ok_or_else(|| no("there is no ground"))?;
        floor = place.at.offset(Vec3::Y * (up - hit.distance));
    }
    let lift = if afloat { 0.0 } else { height + LIFT_M };
    let mut at = WorldTransform {
        position: floor.offset(Vec3::Y * lift),
        rotation: Quat::from_axis_angle(Vec3::Y, place.yaw),
    };
    let mut hits = Vec::new();
    for _ in 0..ROUNDS {
        let found = stand(world, vehicle, &is, &damage, &at, look(None), &mut hits).map_err(no)?;
        if afloat && !found.floats {
            return Err(no("there is no water to float on"));
        }
        at = settled_by(&at, found.settle);
    }
    let rose = at.position.relative_to(floor).y - height;
    if !afloat && rose.abs() > UNEVEN_M {
        return Err(no("a wheel has no ground at that height"));
    }
    let mut stand = stand(
        world,
        vehicle,
        &is,
        &damage,
        &at,
        look(Some(&[])),
        &mut hits,
    )
    .map_err(no)?;
    let rest = Velocity::default();
    (stand.chassis.linear, stand.chassis.angular) = (rest.linear, rest.angular);
    Ok((Standing { at, stand }, damage))
}

/// Whether a ray met another vehicle, or something else that lies about: no ground to be lifted to.
fn is_loose(world: &World, hit: &RayHit) -> bool {
    hit.entity.is_some_and(|entity| {
        let body = world.get::<RigidBody>(entity);
        world.get::<Vehicle>(entity).is_some()
            || body.is_some_and(|body| body.kind == BodyKind::Dynamic)
    })
}

/// A chassis where it stands: its middle, its axes and half its size along them.
struct Boxed {
    at: WorldPos,
    axes: [Vec3; 3],
    half: [f32; 3],
}

fn boxed(standing: &Standing) -> Boxed {
    let turn = standing.at.rotation;
    Boxed {
        at: standing.at.position,
        axes: [Vec3::X, Vec3::Y, Vec3::Z].map(|axis| turn.rotate(axis)),
        half: standing.stand.model.desc().chassis.half_extents_m,
    }
}

/// Whether two boxes are nearer than [`APART_M`]: no axis of either, and none across one of each,
/// has them apart.
fn overlap(a: &Boxed, b: &Boxed) -> bool {
    let between = b.at.relative_to(a.at);
    let reach = |of: &Boxed, axis: Vec3| -> f32 {
        let along = of.axes.iter().zip(of.half);
        along.map(|(own, half)| own.dot(axis).abs() * half).sum()
    };
    let across = a
        .axes
        .iter()
        .flat_map(|own| b.axes.iter().map(|other| own.cross(*other)));
    let mut axes = a.axes.iter().chain(&b.axes).copied().chain(across);
    !axes.any(|axis| {
        let length = axis.length();
        length > 1e-3
            && between.dot(axis).abs() > reach(a, axis) + reach(b, axis) + APART_M * length
    })
}
