//! The plugin: components, resources and the vehicles' place in the `Tick` schedule.

use euc_ecs::{Entity, QueryState, ScheduleLabel, SystemDesc, SystemSet, World};
use euc_physics::{
    Collider, PhysicsWorld, RigidBody, Velocity, WorldTransform, PHYSICS_ACCESS, POSE_COLLIDERS,
    STEP, SYNC_IN, TRANSFORM_ACCESS,
};

use crate::{Fidelity, Vehicle, VehicleError, VehicleInput, VehicleModels};

/// Gives each vehicle the body its model and fidelity call for, before
/// `physics.pose_colliders` and so before `physics.sync_in`. The
/// `RigidBody` of a vehicle is this system's; of its `Collider` only the shape is, so a game may
/// set the rest.
pub const CHASSIS: &str = "vehicles.chassis";
/// Applies the vehicles' forces to their bodies. Between `physics.sync_in` and `physics.step`.
pub const SIMULATE: &str = "vehicles.simulate";

/// The sets vehicles' systems are in, for ordering against all of them. Whatever writes a
/// [`VehicleInput`], a [`Vehicle`] or spawns one this tick runs before [`VehicleSet::PREPARE`].
pub struct VehicleSet;

impl VehicleSet {
    /// Bodies follow models and fidelity.
    pub const PREPARE: SystemSet = SystemSet::new("vehicles.prepare");
    /// Everything between the input and the physics step.
    pub const SIMULATE: SystemSet = SystemSet::new("vehicles.simulation");
}

/// Registers vehicles on a world that has physics.
#[derive(Clone, Copy, Debug, Default)]
pub struct VehiclesPlugin;

impl VehiclesPlugin {
    /// Inserts [`VehicleModels`] unless the world has one, registers the components, and adds
    /// the systems. Install `PhysicsPlugin` first.
    pub fn install(&self, world: &mut World) -> Result<(), VehicleError> {
        if world.resource::<PhysicsWorld>().is_none() {
            return Err(VehicleError::NoPhysics);
        }
        if world.resource::<VehicleModels>().is_none() {
            world.insert_resource(VehicleModels::default());
        }
        world.insert_resource(NewBodies::default());
        world.register_reflect::<Vehicle>();
        world.register_reflect::<VehicleInput>();

        let access = &[PHYSICS_ACCESS, TRANSFORM_ACCESS];
        let mut chassis = ChassisSystem::default();
        world.add_system_before(
            POSE_COLLIDERS,
            SystemDesc {
                name: CHASSIS,
                reads: &[],
                writes: access,
            },
            move |world| chassis.run(world),
        );
        world.add_to_set(ScheduleLabel::Tick, CHASSIS, VehicleSet::PREPARE);
        world.add_system_between(
            SYNC_IN,
            STEP,
            SystemDesc {
                name: SIMULATE,
                reads: &[],
                writes: access,
            },
            simulate,
        );
        world.add_to_set(ScheduleLabel::Tick, SIMULATE, VehicleSet::SIMULATE);
        Ok(())
    }
}

/// Bodies made this tick and the speed each starts with: a new body starts at rest, so
/// [`simulate`] gives the vehicle's own velocity to it once `physics.sync_in` has made it.
#[derive(Default)]
struct NewBodies(Vec<(Entity, Velocity)>);

impl euc_ecs::Resource for NewBodies {}

/// Takes the list out of its resource, storage and all, so filling it allocates only to grow.
fn take_started(world: &mut World) -> Vec<(Entity, Velocity)> {
    world
        .resource_mut::<NewBodies>()
        .map(|new| std::mem::take(&mut new.0))
        .unwrap_or_default()
}

fn put_started(world: &mut World, started: Vec<(Entity, Velocity)>) {
    if let Some(new) = world.resource_mut::<NewBodies>() {
        new.0 = started;
    }
}

/// What a vehicle's components lack.
enum Change {
    Body,
    Shape,
    NoBody,
}

#[derive(Default)]
struct ChassisSystem {
    vehicles: Option<QueryState<(Entity, &'static Vehicle)>>,
    changes: Vec<(Entity, Change)>,
}

impl ChassisSystem {
    fn run(&mut self, world: &mut World) {
        let vehicles = self
            .vehicles
            .get_or_insert_with(|| world.query::<(Entity, &'static Vehicle)>());
        self.changes.clear();
        let mut started = take_started(world);
        started.clear();
        if let (Some(models), Some(physics)) = (
            world.resource::<VehicleModels>(),
            world.resource::<PhysicsWorld>(),
        ) {
            for (entity, vehicle) in vehicles.iter(world) {
                let rigid = world.get::<RigidBody>(entity);
                let collider = world.get::<Collider>(entity);
                if vehicle.fidelity == Fidelity::Kinematic {
                    if rigid.is_some() || collider.is_some() {
                        self.changes.push((entity, Change::NoBody));
                    }
                    continue;
                }
                // An unloaded model leaves the vehicle as it is until the loader brings one.
                let Some(model) = models.get(vehicle.model) else {
                    continue;
                };
                let new_rigid = rigid != Some(model.rigid_body());
                if new_rigid {
                    self.changes.push((entity, Change::Body));
                }
                if collider.map(|c| &c.shape) != Some(&model.collider().shape) {
                    self.changes.push((entity, Change::Shape));
                }
                if (new_rigid || physics.body_of(entity).is_none())
                    && world.get::<WorldTransform>(entity).is_some()
                {
                    let velocity = world.get::<Velocity>(entity).copied().unwrap_or_default();
                    started.push((entity, velocity));
                }
            }
        }
        // Entity order, so a rerun of the tick makes bodies in the same order.
        self.changes.sort_by_key(|(entity, _)| entity.to_bits());
        started.sort_by_key(|(entity, _)| entity.to_bits());
        for (entity, change) in self.changes.drain(..) {
            if matches!(change, Change::NoBody) {
                let _ = world.remove::<RigidBody>(entity);
                let _ = world.remove::<Collider>(entity);
                continue;
            }
            let model = world
                .get::<Vehicle>(entity)
                .and_then(|v| world.resource::<VehicleModels>()?.get(v.model).cloned());
            let Some(model) = model else { continue };
            let _ = match change {
                Change::Body => world.insert(entity, *model.rigid_body()),
                _ => world.insert(entity, model.collider().clone()),
            };
        }
        // Physics writes the velocity back only where there is a component for it.
        for (entity, velocity) in &started {
            if world.get::<Velocity>(*entity).is_none() {
                let _ = world.insert(*entity, *velocity);
            }
        }
        put_started(world, started);
    }
}

fn simulate(world: &mut World) {
    let started = take_started(world);
    if let Some(physics) = world.resource_mut::<PhysicsWorld>() {
        for (entity, velocity) in &started {
            if let Some(body) = physics.body_of(*entity)
                && *velocity != Velocity::default()
            {
                // Refused only for a non-finite velocity, which leaves the body at rest.
                let _ = physics.set_velocity(body, velocity.linear, velocity.angular);
            }
        }
    }
    put_started(world, started);
}
