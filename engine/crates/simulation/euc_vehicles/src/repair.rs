//! Making a damaged vehicle whole again, and standing up one that fell.
//!
//! A wheel that comes back is longer than the rim, or the nothing, that the chassis stood on, and
//! its spring would throw the vehicle up. So the chassis is put where its springs then carry it.

use euc_ecs::{Entity, World};
use euc_math::{det, Quat, Vec3};
use euc_physics::{PhysicsWorld, Velocity, WorldTransform};

use crate::damage::{known, put};
use crate::lod::{is_upright, stand, Look, Stand, TOO_FAR_M};
use crate::net::turned_by;
use crate::plugin::Pairing;
use crate::{
    DamageEffects, Fidelity, KinematicPath, Vehicle, VehicleDamage, VehicleError, VehicleModel,
    VehicleModels, Wheels,
};

/// Rounds of putting the chassis on its springs. The ground under a wheel changes a little as the
/// chassis turns level.
pub(crate) const ROUNDS: usize = 3;
/// How far above its suspension's top a wheel looks for ground from: not over a low roof.
pub(crate) const LOOK_UP_M: f32 = 0.2;
/// How far one that lies is lifted before it looks for the ground it stood on.
pub(crate) const LIFT_M: f32 = 0.5;

/// Makes every part of a vehicle whole, puts it out if it burns, and stands it on its wheels again
/// if it had lost one or burst a tyre, or if it is a two-wheeler that had fallen: at the height and
/// the tilt its springs carry it at. It goes on as fast along the ground as it went.
///
/// Refuses one that must be stood up and cannot be where it is: a vehicle with more wheels lying on
/// its side, one without ground under a wheel, in the air, or without room, as where its nose would
/// tip into a wall it touches. A boat that lies overturned is righted where it floats, and refused
/// where it does not. Then nothing changes. Call it between ticks, or before
/// [`crate::VehicleSet::PREPARE`].
pub fn repair_vehicle(world: &mut World, vehicle: Entity) -> Result<(), VehicleError> {
    let (model, before) = known(world, vehicle)?;
    let desc = model.desc();
    let whole = VehicleDamage::whole(&model);
    let had = DamageEffects::of(desc, &before);
    let fallen = has_fallen(world, vehicle);
    let stands_wrong = (0..desc.wheel_count()).any(|w| had.is_burst(w) || had.is_lost(w));
    let overturned = desc.wheel_count() == 0
        && desc.hull.is_some()
        && world
            .get::<WorldTransform>(vehicle)
            .is_some_and(|at| !is_upright(&model, at.rotation, &Velocity::default()));
    let kinematic = world
        .get::<Vehicle>(vehicle)
        .is_none_or(|v| v.fidelity == Fidelity::Kinematic);
    // One on a path is at its whole height already.
    if !(stands_wrong || fallen || overturned)
        || kinematic && world.get::<KinematicPath>(vehicle).is_some()
    {
        put(world, vehicle, desc, &before, whole);
        return Ok(());
    }
    let stands = standing(
        world,
        vehicle,
        &model,
        &DamageEffects::default(),
        fallen || overturned,
    )?;
    put(world, vehicle, desc, &before, whole);
    stands.place(world, vehicle, &DamageEffects::default());
    Ok(())
}

/// Stands a two-wheeler that has fallen on its wheels again, at rest and pointing where it pointed,
/// for a rider to go on. What is broken stays so: it stands up on a burst tyre too. One that has not
/// fallen is left as it is.
///
/// Refuses a vehicle of another class, and one that cannot stand where it is, as
/// [`repair_vehicle`] does. Then nothing changes. Call it between ticks, or before
/// [`crate::VehicleSet::PREPARE`].
pub fn stand_up_vehicle(world: &mut World, vehicle: Entity) -> Result<(), VehicleError> {
    let model = world
        .get::<Vehicle>(vehicle)
        .and_then(|v| world.resource::<VehicleModels>()?.get(v.model).cloned())
        .ok_or(VehicleError::NoChassis(vehicle))?;
    if !model.desc().class.is_two_wheeler() {
        return Err(VehicleError::CannotRepair("it is no two-wheeler"));
    }
    if !has_fallen(world, vehicle) {
        return Ok(());
    }
    let damage = DamageEffects::in_world(world, vehicle, &model);
    if damage.lost_wheels() > 0 {
        return Err(VehicleError::CannotRepair("it has lost a wheel"));
    }
    standing(world, vehicle, &model, &damage, true)?.place(world, vehicle, &damage);
    Ok(())
}

fn has_fallen(world: &World, vehicle: Entity) -> bool {
    world
        .get::<Wheels>(vehicle)
        .is_some_and(|wheels| wheels.has_fallen())
}

/// Where a vehicle comes to stand on its springs.
pub(crate) struct Standing {
    pub at: WorldTransform,
    pub stand: Stand,
}

/// `at` moved by what [`Stand::settle`] says is left.
pub(crate) fn settled_by(at: &WorldTransform, [rise, rear, right]: [f32; 3]) -> WorldTransform {
    let up = at.rotation.rotate(Vec3::Y);
    let tilt = at.rotation.rotate(Vec3::new(-rear, 0.0, right));
    WorldTransform {
        position: at.position.offset(up * rise),
        rotation: (turned_by(tilt) * at.rotation).normalize_or_identity(),
    }
}

/// Finds it for one that is about there, or, `from_lying`, for one that lies on its side.
fn standing(
    world: &World,
    vehicle: Entity,
    model: &VehicleModel,
    damage: &DamageEffects,
    from_lying: bool,
) -> Result<Standing, VehicleError> {
    let (Some(is), Some(mut at)) = (
        world.get::<Vehicle>(vehicle).copied(),
        world.get::<WorldTransform>(vehicle).copied(),
    ) else {
        return Err(VehicleError::NoChassis(vehicle));
    };
    let velocity = world.get::<Velocity>(vehicle).copied().unwrap_or_default();
    let lay = at.position;
    if from_lying {
        let nose = at.rotation.rotate(-Vec3::Z);
        // One that stands on its nose or its tail points where its wheels do.
        let ahead = if nose.y.abs() < 0.9 {
            nose
        } else {
            at.rotation.rotate(Vec3::Y) * nose.y.signum()
        };
        let turn = Quat::from_axis_angle(Vec3::Y, det::atan2(-ahead.x, -ahead.z));
        at.rotation = turn;
        at.position = at.position.offset(Vec3::Y * LIFT_M);
    } else if !is_upright(model, at.rotation, &velocity) {
        return Err(VehicleError::CannotRepair("it does not stand upright"));
    }
    let mut hits = Vec::new();
    let mut look = |at: &WorldTransform, room: Option<&[_]>| {
        let look = Look {
            up_m: LOOK_UP_M,
            room,
            going: &[],
        };
        stand(world, vehicle, &is, damage, at, look, &mut hits)
    };
    let afloat = model.desc().wheel_count() == 0;
    // An overturned hull lies as deep as it is tall.
    let far = if afloat {
        2.0 * model.desc().chassis.half_extents_m[1]
    } else {
        TOO_FAR_M
    } + if from_lying { LIFT_M } else { 0.0 };
    for _ in 0..ROUNDS {
        let found = look(&at, None).map_err(VehicleError::CannotRepair)?;
        if afloat && !found.floats {
            return Err(VehicleError::CannotRepair("there is no water to float on"));
        }
        let [rise, rear, right] = found.settle;
        if rise < -far {
            return Err(VehicleError::CannotRepair("it is in the air"));
        }
        at = settled_by(&at, [rise, rear, right]);
    }
    // One that lay on the ground rises to less than its height over it, unless it was lifted into
    // something above, which its wheels then found.
    let rose = at.position.relative_to(lay).y;
    if from_lying && !afloat && rose > model.stance().ride().height_m {
        return Err(VehicleError::CannotRepair("something is over it"));
    }
    // Whether there is room matters where it comes to stand.
    let mut stand = look(&at, Some(&[])).map_err(VehicleError::CannotRepair)?;
    let up = at.rotation.rotate(Vec3::Y);
    let chassis = &mut stand.chassis;
    if from_lying {
        chassis.linear = Vec3::ZERO;
        chassis.angular = Vec3::ZERO;
    } else {
        // It keeps its way along the ground, and none of a fall or a sway.
        chassis.linear -= up * chassis.linear.dot(up);
        chassis.angular = up * chassis.angular.dot(up);
    }
    Ok(Standing { at, stand })
}

impl Standing {
    pub fn place(self, world: &mut World, vehicle: Entity, damage: &DamageEffects) {
        let Self { at, stand } = self;
        let velocity = Velocity {
            linear: stand.chassis.linear,
            angular: stand.chassis.angular,
        };
        let wheels = Wheels::rolling(
            &stand.model,
            &stand.chassis,
            damage,
            &stand.wheels[..stand.model.desc().wheel_count()],
            stand.dt,
        );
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
    }
}
