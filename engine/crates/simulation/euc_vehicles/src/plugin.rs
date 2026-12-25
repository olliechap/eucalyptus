//! The plugin: components, resources and the vehicles' place in the `Tick` schedule.

use euc_ecs::{
    Component, Entity, QueryState, Resource, ScheduleLabel, SystemDesc, SystemSet, World,
};
use euc_physics::{
    BodyHandle, Collider, CollisionLayer, PhysicsWorld, QueryFilter, RigidBody, SimJobs, Velocity,
    WorldTransform, PHYSICS_ACCESS, POSE_COLLIDERS, STEP, SYNC_IN, SYNC_OUT, TRANSFORM_ACCESS,
};
use euc_reflect::settings::{Resolved, SettingValue};
use serde::{Deserialize, Serialize};

use crate::telemetry::{TelemetrySystem, VehicleTelemetry};
use crate::wheels::{step_vehicle, ChassisForces, ChassisKinematics, VehicleStepContext, Wheels};
use crate::{
    AssistMask, Fidelity, SurfaceGripTable, TyreModelKind, Vehicle, VehicleError, VehicleInput,
    VehicleModel, VehicleModels,
};

/// Gives each vehicle the body its model and fidelity call for, before
/// `physics.pose_colliders` and so before `physics.sync_in`. The
/// `RigidBody` of a vehicle is this system's; of its `Collider` only the shape is, with the offset
/// and the triangle materials that belong to it, so a game may set the rest. What it set stays
/// through a reloaded shape and through a time as Kinematic, without a body.
pub const CHASSIS: &str = "vehicles.chassis";
/// Steps every vehicle's wheels and applies their impulses to the chassis bodies, between
/// `physics.sync_in` and `physics.step`.
pub const SIMULATE: &str = "vehicles.simulate";

/// Fills each vehicle's [`VehicleTelemetry`] and sends the [`crate::VehicleEvent`]s, after
/// `physics.sync_out`.
pub const TELEMETRY: &str = "vehicles.telemetry";

/// The sets vehicles' systems are in, for ordering against all of them. Whatever writes a
/// [`VehicleInput`], a [`Vehicle`] or spawns one this tick runs before [`VehicleSet::PREPARE`].
pub struct VehicleSet;

impl VehicleSet {
    /// Bodies follow models and fidelity.
    pub const PREPARE: SystemSet = SystemSet::new("vehicles.prepare");
    /// Everything between the input and the physics step.
    pub const SIMULATE: SystemSet = SystemSet::new("vehicles.simulation");
    /// What the tick did, for whoever reads telemetry in the same tick to run after.
    pub const REPORT: SystemSet = SystemSet::new("vehicles.report");
}

/// The settings this crate reads.
pub const SETTING_KEYS: [&str; 7] = [
    "vehicles.substeps",
    "vehicles.tyre_model",
    "vehicles.assists_default.abs",
    "vehicles.assists_default.tcs",
    "vehicles.assists_default.esc",
    "vehicles.assists_default.steering",
    "vehicles.assists_default.countersteer",
];

/// How a world's vehicles are simulated, beside what each model says.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VehicleSettings {
    /// `vehicles.tyre_model` (live).
    pub tyre_model: TyreModelKind,
    /// `vehicles.substeps` (live): how many the drivetrain and the tyres are solved in at Full
    /// fidelity, 1 to 16.
    pub substeps: u32,
    /// `vehicles.assists_default.*` (live): the assists a vehicle may use where its input does not
    /// say. One that its description has switched off stays off.
    pub assists: AssistMask,
    /// How wet the ground is, 0 to 1. Not a setting: gameplay writes it from the weather
    /// (module decision VEH-D6).
    pub wetness: f32,
}

impl Default for VehicleSettings {
    fn default() -> Self {
        Self {
            tyre_model: TyreModelKind::default(),
            substeps: 4,
            assists: AssistMask::ALL,
            wetness: 0.0,
        }
    }
}

impl Resource for VehicleSettings {}

impl VehicleSettings {
    /// Applies the settings in [`SETTING_KEYS`] that `values` holds.
    pub fn apply_settings(&mut self, values: &Resolved) {
        if let Some(SettingValue::Text(key)) = values.get("vehicles.tyre_model")
            && let Some(kind) = TyreModelKind::from_key(key)
        {
            self.tyre_model = kind;
        }
        if let Some(SettingValue::Int(substeps)) = values.get("vehicles.substeps") {
            self.substeps = (*substeps).clamp(1, 16) as u32;
        }
        for (key, on) in [
            ("vehicles.assists_default.abs", &mut self.assists.abs),
            ("vehicles.assists_default.tcs", &mut self.assists.tcs),
            ("vehicles.assists_default.esc", &mut self.assists.esc),
            (
                "vehicles.assists_default.steering",
                &mut self.assists.steering,
            ),
            (
                "vehicles.assists_default.countersteer",
                &mut self.assists.countersteer,
            ),
        ] {
            if let Some(SettingValue::Bool(value)) = values.get(key) {
                *on = *value;
            }
        }
    }
}

/// Registers vehicles on a world that has physics.
#[derive(Clone, Copy, Debug, Default)]
pub struct VehiclesPlugin;

impl VehiclesPlugin {
    /// Inserts [`VehicleModels`], [`SurfaceGripTable`] and [`VehicleSettings`] unless the world
    /// has them, registers the components, and adds the systems. Install `PhysicsPlugin` first.
    pub fn install(&self, world: &mut World) -> Result<(), VehicleError> {
        if world.resource::<PhysicsWorld>().is_none() {
            return Err(VehicleError::NoPhysics);
        }
        if world.resource::<VehicleModels>().is_none() {
            world.insert_resource(VehicleModels::default());
        }
        if world.resource::<SurfaceGripTable>().is_none() {
            world.insert_resource(SurfaceGripTable::default());
        }
        if world.resource::<VehicleSettings>().is_none() {
            world.insert_resource(VehicleSettings::default());
        }
        world.insert_resource(NewBodies::default());
        world.register_reflect::<Vehicle>();
        world.register_reflect::<VehicleInput>();
        world.register_reflected::<Wheels>("euc_vehicles::Wheels");
        world.register_reflected::<KeptCollider>("euc_vehicles::KeptCollider");
        // Read out of the rest, so it adds nothing to a state's hash.
        world.register_reflected_cosmetic::<VehicleTelemetry>("euc_vehicles::VehicleTelemetry");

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
        let mut simulate = SimulateSystem::default();
        world.add_system_between(
            SYNC_IN,
            STEP,
            SystemDesc {
                name: SIMULATE,
                reads: &[],
                writes: access,
            },
            move |world| simulate.run(world),
        );
        world.add_to_set(ScheduleLabel::Tick, SIMULATE, VehicleSet::SIMULATE);
        let mut telemetry = TelemetrySystem::default();
        world.add_system_after(
            SYNC_OUT,
            SystemDesc {
                name: TELEMETRY,
                reads: &[],
                writes: access,
            },
            move |world| telemetry.run(world),
        );
        world.add_to_set(ScheduleLabel::Tick, TELEMETRY, VehicleSet::REPORT);
        Ok(())
    }
}

/// Bodies made this tick and the speed each starts with: a new body starts at rest, so
/// [`start_new_bodies`] gives the vehicle's own velocity to it once `physics.sync_in` has made it.
#[derive(Default)]
struct NewBodies(Vec<(Entity, Velocity)>);

impl Resource for NewBodies {}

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

/// The collider a vehicle had when it became Kinematic, for the settings a game gave it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct KeptCollider(Collider);

impl Component for KeptCollider {}

/// A vehicle's collider for its model's shape: what the game set on the one it has, or had,
/// round that shape.
fn chassis_collider(model: &VehicleModel, had: Option<Collider>) -> Collider {
    let own = model.collider();
    match had {
        Some(had) if had.shape == own.shape => had,
        Some(had) => Collider {
            shape: own.shape.clone(),
            local: own.local,
            triangle_materials: own.triangle_materials.clone(),
            ..had
        },
        None => own.clone(),
    }
}

/// What a vehicle's components lack.
enum Change {
    Body,
    Shape,
    Wheels,
    Telemetry,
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
                if world.get::<VehicleTelemetry>(entity).is_none() {
                    self.changes.push((entity, Change::Telemetry));
                }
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
                if world.get::<Wheels>(entity).is_none() {
                    self.changes.push((entity, Change::Wheels));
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
                if let Some(collider) = world.get::<Collider>(entity).cloned() {
                    let _ = world.insert(entity, KeptCollider(collider));
                    let _ = world.remove::<Collider>(entity);
                }
                let _ = world.remove::<Wheels>(entity);
                continue;
            }
            if matches!(change, Change::Telemetry) {
                let _ = world.insert(entity, VehicleTelemetry::default());
                continue;
            }
            let model = world
                .get::<Vehicle>(entity)
                .and_then(|v| world.resource::<VehicleModels>()?.get(v.model).cloned());
            let Some(model) = model else { continue };
            let _ = match change {
                Change::Body => world.insert(entity, *model.rigid_body()),
                Change::Wheels => world.insert(entity, Wheels::default()),
                _ => {
                    let kept = world.get::<KeptCollider>(entity).map(|kept| &kept.0);
                    let had = world.get::<Collider>(entity).or(kept).cloned();
                    let _ = world.remove::<KeptCollider>(entity);
                    world.insert(entity, chassis_collider(&model, had))
                }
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

/// Vehicles one job steps.
const VEHICLES_PER_JOB: usize = 16;

/// One vehicle's step: what it reads, copied out of the world, and what it answers.
struct Work {
    entity: Entity,
    body: BodyHandle,
    model: VehicleModel,
    fidelity: Fidelity,
    layer: CollisionLayer,
    input: VehicleInput,
    chassis: ChassisKinematics,
    wheels: Wheels,
    forces: ChassisForces,
}

#[derive(Default)]
struct SimulateSystem {
    vehicles: Option<QueryState<(Entity, &'static Vehicle)>>,
    work: Vec<Work>,
}

impl SimulateSystem {
    fn run(&mut self, world: &mut World) {
        start_new_bodies(world);
        self.gather(world);
        self.step(world);
        if let Some(physics) = world.resource_mut::<PhysicsWorld>() {
            for work in &self.work {
                for (impulse, at) in work.forces.impulses() {
                    // The body was there when its pose was read, and the step answers only with
                    // numbers.
                    let _ = physics.apply_impulse(work.body, *impulse, *at);
                }
            }
        }
        for work in &self.work {
            if let Some(wheels) = world.get_mut::<Wheels>(work.entity) {
                *wheels = work.wheels;
            }
        }
        self.work.clear();
    }

    fn gather(&mut self, world: &mut World) {
        let vehicles = self
            .vehicles
            .get_or_insert_with(|| world.query::<(Entity, &'static Vehicle)>());
        self.work.clear();
        let (Some(models), Some(physics)) = (
            world.resource::<VehicleModels>(),
            world.resource::<PhysicsWorld>(),
        ) else {
            return;
        };
        for (entity, vehicle) in vehicles.iter(world) {
            let step = || {
                let model = models.get(vehicle.model)?;
                let body = physics.body_of(entity)?;
                if vehicle.fidelity == Fidelity::Kinematic || physics.is_held_from_next_step(body) {
                    return None;
                }
                let (position, rotation) = physics.body_pose(body)?;
                let (linear, angular) = physics.body_velocity(body)?;
                Some(Work {
                    entity,
                    body,
                    model: model.clone(),
                    fidelity: vehicle.fidelity,
                    layer: world.get::<Collider>(entity)?.layer,
                    input: world
                        .get::<VehicleInput>(entity)
                        .copied()
                        .unwrap_or_default(),
                    chassis: ChassisKinematics {
                        position,
                        rotation,
                        linear,
                        angular,
                        body: Some(body),
                    },
                    wheels: *world.get::<Wheels>(entity)?,
                    forces: ChassisForces::default(),
                })
            };
            self.work.extend(step());
        }
        // Impulses are applied in entity order whatever order the vehicles were stored in
        // (module invariant 4).
        self.work.sort_unstable_by_key(|work| work.entity.to_bits());
    }

    fn step(&mut self, world: &World) {
        if self.work.is_empty() {
            return;
        }
        let (Some(physics), Some(surfaces), Some(settings)) = (
            world.resource::<PhysicsWorld>(),
            world.resource::<SurfaceGripTable>(),
            world.resource::<VehicleSettings>(),
        ) else {
            return;
        };
        let query = physics.query();
        let desc = physics.desc();
        let step = |_: usize, part: &mut [Work]| {
            for work in part {
                let ctx = VehicleStepContext {
                    query: &query,
                    filter: QueryFilter::default().layers(desc.matrix.row(work.layer)),
                    materials: &desc.materials,
                    surfaces,
                    tyres: settings.tyre_model,
                    wetness: settings.wetness,
                    substeps: settings.substeps,
                    assists: settings.assists,
                    dt: desc.tick_dt(),
                };
                work.forces = step_vehicle(
                    &ctx,
                    &work.model,
                    work.fidelity,
                    &work.input,
                    &work.chassis,
                    &mut work.wheels,
                );
            }
        };
        match world.resource::<SimJobs>() {
            Some(jobs) => jobs
                .0
                .parallel_chunks_mut(&mut self.work, VEHICLES_PER_JOB, step),
            None => step(0, &mut self.work),
        }
    }
}

/// Gives each body made this tick its vehicle's speed.
fn start_new_bodies(world: &mut World) {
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
