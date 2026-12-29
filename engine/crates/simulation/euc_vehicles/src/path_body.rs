//! A chassis body for a vehicle on its path (POP-28): kinematic, so that people, shots and loose
//! things meet it, while the path alone says where it goes. Whoever owns the vehicle asks for it.

use euc_ecs::{Component, Entity, World};
use euc_math::Quat;
use euc_physics::{BodyKind, PhysicsWorld, QueryFilter, WorldTransform};
use serde::{Deserialize, Serialize};

use crate::plugin::KeptCollider;
use crate::{ExternalVehicle, Fidelity, Vehicle, VehicleError, VehicleModels};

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
    let is_in_the_way = hits.iter().any(|hit| {
        let is_static = physics.body_kind(hit.body) == Some(BodyKind::Static);
        !is_static && !hit.sensor && hit.entity != Some(vehicle)
    });
    if is_in_the_way {
        return no("something is in the way");
    }
    let _ = world.insert(vehicle, PathBody);
    Ok(())
}

/// Takes the body of [`give_path_body`] away again. Nothing happens to a vehicle without one.
pub fn take_path_body(world: &mut World, vehicle: Entity) {
    let _ = world.remove::<PathBody>(vehicle);
}

/// Whether a vehicle has been given a body on its path.
pub fn has_path_body(world: &World, vehicle: Entity) -> bool {
    world.get::<PathBody>(vehicle).is_some()
}
