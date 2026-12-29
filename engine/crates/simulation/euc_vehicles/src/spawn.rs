//! The [`Vehicle`] component and the spawner.

use euc_asset_db::AssetId;
use euc_ecs::{Component, Entity, SpawnCommands, World};
use euc_math::{Quat, WorldPos};
use euc_physics::{BodyHandle, PhysicsWorld, Velocity, WorldTransform};
use euc_reflect::Reflect;
use serde::{Deserialize, Serialize};

use crate::{Fidelity, VehicleError, VehicleInput, VehicleModel, VehicleModels};

/// Marks an entity as a vehicle: which model it is, and how much of the model it runs.
///
/// It is all a vehicle needs beside a `WorldTransform`: [`crate::VehiclesPlugin`] gives the
/// entity its chassis body from it, so a vehicle that arrives from a snapshot, a cell or an
/// editor is as complete as one from [`spawn_vehicle`]. Its body's handle is physics' to keep
/// ([`chassis_body`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, Reflect)]
#[reflect(path = "euc_vehicles::Vehicle")]
pub struct Vehicle {
    /// The [`VehicleModel`] in [`VehicleModels`].
    pub model: AssetId,
    pub fidelity: Fidelity,
}

impl Component for Vehicle {}

/// Where and how a vehicle starts.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VehicleSpawn {
    pub model: AssetId,
    pub position: WorldPos,
    pub rotation: Quat,
    /// The speed its body starts with.
    pub velocity: Velocity,
    pub fidelity: Fidelity,
}

impl VehicleSpawn {
    /// Standing still and upright at `position`, facing −Z, at full fidelity.
    pub fn at(model: AssetId, position: WorldPos) -> Self {
        Self {
            model,
            position,
            rotation: Quat::IDENTITY,
            velocity: Velocity::default(),
            fidelity: Fidelity::Full,
        }
    }

    /// The model, once the start is known to be one physics accepts.
    fn check<'a>(&self, models: &'a VehicleModels) -> Result<&'a VehicleModel, VehicleError> {
        let model = models
            .get(self.model)
            .ok_or(VehicleError::UnknownModel(self.model))?;
        let (p, q) = (self.position.0, self.rotation);
        let (v, w) = (self.velocity.linear, self.velocity.angular);
        let finite = [p.x, p.y, p.z].iter().all(|x| x.is_finite())
            && [v.x, v.y, v.z, w.x, w.y, w.z].iter().all(|x| x.is_finite());
        if !finite || !q.is_normalized() {
            return Err(VehicleError::InvalidSpawn(format!("{self:?}")));
        }
        Ok(model)
    }

    /// The world's model of it, checked.
    fn model_in(&self, world: &World) -> Result<VehicleModel, VehicleError> {
        let models = world
            .resource::<VehicleModels>()
            .ok_or(VehicleError::UnknownModel(self.model))?;
        self.check(models).cloned()
    }

    fn build(self, model: &VehicleModel, world: &mut World, entity: Entity) {
        // Inserting on a live entity cannot fail, and one despawned before its commands ran
        // needs nothing.
        let _ = world.insert(
            entity,
            Vehicle {
                model: self.model,
                fidelity: self.fidelity,
            },
        );
        let _ = world.insert(entity, VehicleInput::default());
        let _ = world.insert(
            entity,
            WorldTransform {
                position: self.position,
                rotation: self.rotation,
            },
        );
        let _ = world.insert(entity, self.velocity);
        if self.fidelity != Fidelity::Kinematic {
            let _ = world.insert(entity, *model.rigid_body());
            let _ = world.insert(entity, model.collider().clone());
        }
    }
}

/// Spawns a vehicle. Its chassis body exists after the tick's `physics.sync_in`. Despawning the
/// entity destroys the body in the next one.
pub fn spawn_vehicle(world: &mut World, spawn: &VehicleSpawn) -> Result<Entity, VehicleError> {
    let model = spawn.model_in(world)?;
    let entity = world.spawn();
    spawn.build(&model, world, entity);
    Ok(entity)
}

/// Makes a live entity a vehicle, as [`spawn_vehicle`] makes a new one. It replaces the entity's
/// place and velocity. Refuses what [`spawn_vehicle`] refuses, and an entity that is not alive;
/// then nothing has changed.
pub fn make_vehicle(
    world: &mut World,
    entity: Entity,
    spawn: &VehicleSpawn,
) -> Result<(), VehicleError> {
    let model = spawn.model_in(world)?;
    if !world.is_alive(entity) {
        return Err(VehicleError::InvalidSpawn(format!(
            "{entity:?} is not alive"
        )));
    }
    spawn.build(&model, world, entity);
    Ok(())
}

/// [`spawn_vehicle`] from a function system: the id is good now, the vehicle is there once the
/// system's commands have run.
pub fn spawn_vehicle_with(
    commands: &mut SpawnCommands<'_, '_>,
    models: &VehicleModels,
    spawn: &VehicleSpawn,
) -> Result<Entity, VehicleError> {
    let model = spawn.check(models)?.clone();
    let spawn = *spawn;
    Ok(commands.spawn_with(move |world, entity| spawn.build(&model, world, entity)))
}

/// The chassis body of a vehicle, for a query filter or an impulse. The handle is physics' own
/// record: it changes when the model is reloaded with another mass or the fidelity changes, so
/// ask each time.
pub fn chassis_body(world: &World, vehicle: Entity) -> Result<BodyHandle, VehicleError> {
    world
        .get::<Vehicle>(vehicle)
        .and_then(|_| world.resource::<PhysicsWorld>()?.body_of(vehicle))
        .ok_or(VehicleError::NoChassis(vehicle))
}
