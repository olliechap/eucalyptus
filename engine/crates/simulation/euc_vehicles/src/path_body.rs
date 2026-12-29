//! A chassis body for a vehicle on its path (POP-28): kinematic, so that people, shots and loose
//! things meet it, while the path alone says where it goes. Whoever owns the vehicle asks for it.

use euc_ecs::{Component, Entity, World};
use euc_math::Quat;
use euc_physics::{BodyKind, PhysicsWorld, QueryFilter, Velocity, WorldTransform};
use serde::{Deserialize, Serialize};

use crate::damage::DamageEffects;
use crate::follow::Follow;
use crate::lod::{is_still, is_upright, stand, Look};
use crate::plugin::{KeptCollider, KeptWheels, Pairing};
use crate::repair::settled_by;
use crate::{
    ExternalVehicle, Fidelity, KinematicPath, Vehicle, VehicleError, VehicleInput, VehicleModel,
    VehicleModels, Wheels,
};

/// A Kinematic vehicle with this has a kinematic chassis body. On one of another fidelity it says
/// nothing.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct PathBody;

impl Component for PathBody {}

/// Gives a Kinematic vehicle a chassis body that goes where its path takes it, from this tick on.
/// What is dynamic is pushed by it, and it is pushed by nothing. Call it before
/// [`crate::VehicleSet::PREPARE`].
///
/// Refuses one that is not Kinematic, that a network moves, or whose model is not loaded, and a
/// place where something that moves, or may, stands already. Nothing happens to one that has it.
pub fn give_path_body(world: &mut World, vehicle: Entity) -> Result<(), VehicleError> {
    if world.get::<PathBody>(vehicle).is_some() {
        return Ok(());
    }
    let is = *world
        .get::<Vehicle>(vehicle)
        .ok_or(VehicleError::NoChassis(vehicle))?;
    let no = |why| Err(VehicleError::CannotPlace(vehicle, why));
    if is.fidelity != Fidelity::Kinematic {
        return no("it has a body of its own");
    }
    if world.get::<ExternalVehicle>(vehicle).is_some() {
        return no("a network moves it");
    }
    let model = world
        .resource::<VehicleModels>()
        .and_then(|models| models.get(is.model))
        .ok_or(VehicleError::UnknownModel(is.model))?;
    if is_in_the_way(world, vehicle, model)? {
        return no("something is in the way");
    }
    let _ = world.insert(vehicle, PathBody);
    Ok(())
}

/// Whether something that moves, or may, is where a vehicle is.
fn is_in_the_way(
    world: &World,
    vehicle: Entity,
    model: &VehicleModel,
) -> Result<bool, VehicleError> {
    let physics = world
        .resource::<PhysicsWorld>()
        .ok_or(VehicleError::NoPhysics)?;
    let at = world
        .get::<WorldTransform>(vehicle)
        .ok_or(VehicleError::NoChassis(vehicle))?;
    let collider = world
        .get::<KeptCollider>(vehicle)
        .map_or(model.collider(), |kept| &kept.0);
    let filter = QueryFilter::default().layers(physics.desc().matrix.row(collider.layer));
    let middle = at.rotation.rotate(collider.local.translation);
    let turn: Quat = at.rotation * collider.local.rotation;
    let mut hits = Vec::new();
    physics.query().overlap(
        &collider.shape,
        at.position.offset(middle),
        turn,
        &filter,
        &mut hits,
    );
    // It never touches what is static, and a bump under it must not keep it out.
    Ok(hits.iter().any(|hit| {
        let is_static = physics.body_kind(hit.body) == Some(BodyKind::Static);
        !is_static && !hit.sensor && hit.entity != Some(vehicle)
    }))
}

/// Takes the body of [`give_path_body`] away again. Nothing happens to a vehicle without one.
pub fn take_path_body(world: &mut World, vehicle: Entity) {
    let _ = world.remove::<PathBody>(vehicle);
}

/// Whether a vehicle has been given a body on its path.
pub fn has_path_body(world: &World, vehicle: Entity) -> bool {
    world.get::<PathBody>(vehicle).is_some()
}

/// Lets a vehicle go from its path: it is Reduced from this tick on, with a dynamic body that goes
/// on as it went, its wheels rolling, and `input` in place of whatever it had. Call it before
/// [`crate::VehicleSet::PREPARE`].
///
/// Refuses one that is not Kinematic or that a network moves, and one with a wheel that has no
/// ground within 20 m below it. Then nothing has changed. It does not ask for room. One whose path
/// runs below the ground is put up to where it stands; one above it drops.
pub fn leave_path(
    world: &mut World,
    vehicle: Entity,
    input: VehicleInput,
) -> Result<(), VehicleError> {
    let is = *world
        .get::<Vehicle>(vehicle)
        .ok_or(VehicleError::NoChassis(vehicle))?;
    let no = |why| VehicleError::CannotPlace(vehicle, why);
    if is.fidelity != Fidelity::Kinematic {
        return Err(no("it has a body of its own"));
    }
    if world.get::<ExternalVehicle>(vehicle).is_some() {
        return Err(no("a network moves it"));
    }
    let model = world
        .resource::<VehicleModels>()
        .and_then(|models| models.get(is.model))
        .ok_or(VehicleError::UnknownModel(is.model))?;
    let damage = DamageEffects::in_world(world, vehicle, model);
    let at = *world
        .get::<WorldTransform>(vehicle)
        .ok_or(VehicleError::NoChassis(vehicle))?;
    // From where a wheel hangs: whoever strikes it may be over its bonnet already.
    let look = Look {
        up_m: 0.0,
        room: None,
        going: &[],
    };
    let stand = stand(world, vehicle, &is, &damage, &at, look, &mut Vec::new()).map_err(no)?;
    let stands = &stand.wheels[..stand.model.desc().wheel_count()];
    let wheels = Wheels::rolling(&stand.model, &stand.chassis, &damage, stands, stand.dt);
    // A path may run below the ground. Springs pressed far past their stops would throw it up.
    if stand.settle[0] > 0.0 {
        let _ = world.insert(vehicle, settled_by(&at, stand.settle));
    }
    let _ = world.insert(vehicle, wheels);
    let _ = world.insert(vehicle, input);
    let _ = world.remove::<KeptWheels>(vehicle);
    let _ = world.remove::<KinematicPath>(vehicle);
    let _ = world.remove::<PathBody>(vehicle);
    if let Some(vehicle) = world.get_mut::<Vehicle>(vehicle) {
        vehicle.fidelity = Fidelity::Reduced;
    }
    Ok(())
}

/// Lets a vehicle with a body of its own go along a path: it is Kinematic from this tick on, with a
/// body that its path moves, as after [`give_path_body`]. It goes on from where it is; what it is off
/// the path fades. Call it before [`crate::VehicleSet::PREPARE`]. In this tick physics tells the
/// velocity 0 for its body, as after [`give_path_body`].
///
/// Refuses one that is Kinematic, that a network moves, that is too broken to follow a path, that
/// does not stand or roll upright on its wheels or stands on something that moves, that is too far
/// off the path, and a place where something that moves, or may, is in the way. A Reduced one that
/// rolls is refused every other tick. Then nothing has changed.
pub fn take_path(
    world: &mut World,
    vehicle: Entity,
    mut path: KinematicPath,
) -> Result<(), VehicleError> {
    let is = *world
        .get::<Vehicle>(vehicle)
        .ok_or(VehicleError::NoChassis(vehicle))?;
    let no = |why| Err(VehicleError::CannotPlace(vehicle, why));
    if is.fidelity == Fidelity::Kinematic {
        return no("it has no body of its own");
    }
    if world.get::<ExternalVehicle>(vehicle).is_some() {
        return no("a network moves it");
    }
    let model = world
        .resource::<VehicleModels>()
        .and_then(|models| models.get(is.model))
        .ok_or(VehicleError::UnknownModel(is.model))?;
    let at = world
        .get::<WorldTransform>(vehicle)
        .ok_or(VehicleError::NoChassis(vehicle))?;
    let damage = DamageEffects::in_world(world, vehicle, model);
    if damage.is_crippled() {
        return no("it is too broken");
    }
    // What gravity does in a tick to one that stands is no motion.
    let had = world.get::<Velocity>(vehicle).copied().unwrap_or_default();
    let velocity = if is_still(&had) {
        Velocity::default()
    } else {
        had
    };
    let wheels = world.get::<Wheels>(vehicle);
    let stands = wheels.is_some_and(|wheels| {
        !wheels.has_fallen() && wheels.grounded() == model.desc().wheel_count()
    });
    if !stands || !is_upright(model, at.rotation, &had) {
        return no("it is not on its wheels");
    }
    if wheels.is_some_and(Wheels::on_moving_ground) {
        return no("it stands on something that moves");
    }
    if velocity != Velocity::default() && world.get::<Pairing>(vehicle).is_some_and(Pairing::waits)
    {
        return no("it is between two steps");
    }
    let dt = world
        .resource::<PhysicsWorld>()
        .ok_or(VehicleError::NoPhysics)?
        .desc()
        .tick_dt();
    let Some(follow) = Follow::taking_over(&model.stance(), &mut path, at, &velocity, dt) else {
        return no("it is too far off the path");
    };
    if is_in_the_way(world, vehicle, model)? {
        return no("something is in the way");
    }
    let _ = world.insert(vehicle, follow);
    let _ = world.insert(vehicle, path);
    let _ = world.insert(vehicle, PathBody);
    if let Some(vehicle) = world.get_mut::<Vehicle>(vehicle) {
        vehicle.fidelity = Fidelity::Kinematic;
    }
    Ok(())
}

/// Whether a vehicle is whole enough to follow a path: not with a burst tyre, a lost wheel or a dead
/// engine, nor exploded. False for what is no vehicle, or has no model that is loaded.
pub fn can_follow_path(world: &World, vehicle: Entity) -> bool {
    let model = world.get::<Vehicle>(vehicle).and_then(|is| {
        let models = world.resource::<VehicleModels>()?;
        models.get(is.model)
    });
    model.is_some_and(|model| !DamageEffects::in_world(world, vehicle, model).is_crippled())
}
