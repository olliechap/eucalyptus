//! Making a damaged vehicle whole again.
//!
//! A wheel that comes back is longer than the rim, or the nothing, that the chassis stood on, and
//! its spring would throw the vehicle up. So the chassis is put where its springs then carry it.

use euc_ecs::{Entity, World};
use euc_math::Vec3;
use euc_physics::{PhysicsWorld, Velocity, WorldTransform};

use crate::damage::{known, put};
use crate::lod::{stand, Look, TOO_FAR_M, UPRIGHT};
use crate::net::turned_by;
use crate::plugin::Pairing;
use crate::{DamageEffects, Fidelity, KinematicPath, Vehicle, VehicleDamage, VehicleError, Wheels};

/// Rounds of putting the chassis on its springs. The ground under a wheel changes a little as the
/// chassis turns level.
const ROUNDS: usize = 3;
/// How far above its suspension's top a wheel looks for ground from: not over a low roof.
const LOOK_UP_M: f32 = 0.2;

/// Makes every part of a vehicle whole, puts it out if it burns, and stands it on its wheels again
/// if it had lost one or burst a tyre: at the height and the tilt its springs carry it at. It goes
/// on as fast along the ground as it went.
///
/// Refuses one that must be stood up and cannot be where it is: lying on its side, without ground
/// under a wheel, in the air, or without room, as where its nose would tip into a wall it touches.
/// Then nothing changes. Call it between ticks, or before
/// [`crate::VehicleSet::PREPARE`].
pub fn repair_vehicle(world: &mut World, vehicle: Entity) -> Result<(), VehicleError> {
    let (model, before) = known(world, vehicle)?;
    let desc = model.desc();
    let whole = VehicleDamage::whole(&model);
    let had = DamageEffects::of(desc, &before);
    let stands_wrong = (0..desc.wheel_count()).any(|w| had.is_burst(w) || had.is_lost(w));
    let kinematic = world
        .get::<Vehicle>(vehicle)
        .is_none_or(|v| v.fidelity == Fidelity::Kinematic);
    // One on a path is at its whole height already.
    if !stands_wrong || kinematic && world.get::<KinematicPath>(vehicle).is_some() {
        put(world, vehicle, desc, &before, whole);
        return Ok(());
    }
    let (Some(is), Some(mut at)) = (
        world.get::<Vehicle>(vehicle).copied(),
        world.get::<WorldTransform>(vehicle).copied(),
    ) else {
        return Err(VehicleError::NoDamage(vehicle));
    };
    if at.rotation.rotate(Vec3::Y).y < UPRIGHT {
        return Err(VehicleError::CannotRepair("it does not stand upright"));
    }
    let mut hits = Vec::new();
    let mut look = |world: &World, at: &WorldTransform, room: Option<&[_]>| {
        let look = Look {
            up_m: LOOK_UP_M,
            room,
        };
        let fresh = DamageEffects::default();
        stand(world, vehicle, &is, &fresh, at, look, &mut hits)
    };
    for _ in 0..ROUNDS {
        let [rise, rear, right] = match look(world, &at, None) {
            Ok(stand) => stand.settle,
            Err(why) => return Err(VehicleError::CannotRepair(why)),
        };
        if rise < -TOO_FAR_M {
            return Err(VehicleError::CannotRepair("it is in the air"));
        }
        let up = at.rotation.rotate(Vec3::Y);
        let tilt = at.rotation.rotate(Vec3::new(-rear, 0.0, right));
        at = WorldTransform {
            position: at.position.offset(up * rise),
            rotation: (turned_by(tilt) * at.rotation).normalize_or_identity(),
        };
    }
    // Whether there is room matters where it comes to stand.
    let mut stands = look(world, &at, Some(&[])).map_err(VehicleError::CannotRepair)?;
    // It keeps its way along the ground, and none of a fall or a sway.
    let up = at.rotation.rotate(Vec3::Y);
    let chassis = &mut stands.chassis;
    chassis.linear -= up * chassis.linear.dot(up);
    chassis.angular = up * chassis.angular.dot(up);
    let velocity = Velocity {
        linear: chassis.linear,
        angular: chassis.angular,
    };
    let wheels = Wheels::rolling(
        &model,
        &stands.chassis,
        &DamageEffects::default(),
        &stands.wheels[..desc.wheel_count()],
        stands.dt,
    );
    put(world, vehicle, desc, &before, whole);
    if let Some(slot) = world.get_mut::<WorldTransform>(vehicle) {
        *slot = at;
    }
    if let Some(slot) = world.get_mut::<Velocity>(vehicle) {
        *slot = velocity;
    }
    if let Some(slot) = world.get_mut::<Wheels>(vehicle) {
        *slot = wheels;
    }
    if let Some(pairing) = world.get_mut::<Pairing>(vehicle) {
        pairing.forget();
    }
    if let Some(physics) = world.resource_mut::<PhysicsWorld>()
        && let Some(body) = physics.body_of(vehicle)
    {
        // The pose reaches it with the component, in the next `physics.sync_in`.
        let _ = physics.set_velocity(body, velocity.linear, velocity.angular);
    }
    Ok(())
}
