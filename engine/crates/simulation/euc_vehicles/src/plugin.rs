//! The plugin: components, resources and the vehicles' place in the `Tick` schedule.

use euc_ecs::{
    Component, Entity, QueryState, Resource, ScheduleLabel, SystemDesc, SystemSet, World,
};
use euc_math::{Quat, Vec3};
use euc_physics::{
    BodyHandle, Collider, CollisionLayer, PhysicsWorld, QueryFilter, RigidBody, SimJobs, StepMode,
    Velocity, WorldTransform, PHYSICS_ACCESS, POSE_COLLIDERS, STEP, SYNC_IN, SYNC_OUT,
    TRANSFORM_ACCESS,
};
use euc_reflect::settings::{Resolved, SettingValue};
use serde::{Deserialize, Serialize};

use crate::damage::{DamageSystem, StopBlows};
use crate::external::{CarriedGround, ExternalVehicle, VehicleRules};
use crate::follow::{Follow, FollowSystem};
use crate::ground::{push_vehicles, MovingGround};
use crate::hull::{tick_of, StepWater, VehicleWater, WorldWater};
use crate::lean::RiderMotions;
use crate::lod::{is_still, LodSystem, VehicleFocus, VehicleLod, VehicleLodStats};
use crate::model::vec3;
use crate::path_body::PathBody;
use crate::rest::{is_at_rest, stands, Asked, Held, Rest, Resting};
use crate::telemetry::{TelemetrySystem, VehicleTelemetry};
use crate::wheels::{
    step_vehicle, ChassisForces, ChassisKinematics, VehicleStepContext, Wheels, LARGEST_DRIFT_MPS,
};
use crate::{
    AssistMask, DamageEffects, Fidelity, GearRequest, KinematicPath, PursuitState,
    SurfaceGripTable, TyreModelKind, Vehicle, VehicleDamage, VehicleError, VehicleInput,
    VehicleModel, VehicleModels, MAX_WHEELS,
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

/// Sets the fidelity of every vehicle with a [`crate::VehicleLod`], before [`CHASSIS`].
pub const LOD: &str = "vehicles.lod";
/// Moves Kinematic vehicles along their paths, after [`CHASSIS`] and before
/// `physics.pose_colliders`.
pub const FOLLOW: &str = "vehicles.follow";
/// Damages what was struck and what burns, after [`TELEMETRY`]. The next tick's step feels it.
pub const DAMAGE: &str = "vehicles.damage";

/// The sets vehicles' systems are in, for ordering against all of them. Whatever writes a
/// [`VehicleInput`], a [`Vehicle`] or spawns one this tick runs before [`VehicleSet::PREPARE`].
pub struct VehicleSet;

impl VehicleSet {
    /// Fidelity follows distance, and bodies follow models and fidelity.
    pub const PREPARE: SystemSet = SystemSet::new("vehicles.prepare");
    /// Everything between the input and the physics step.
    pub const SIMULATE: SystemSet = SystemSet::new("vehicles.simulation");
    /// What the tick did, for whoever reads telemetry in the same tick to run after.
    pub const REPORT: SystemSet = SystemSet::new("vehicles.report");
}

/// The settings this crate reads.
pub const SETTING_KEYS: [&str; 14] = [
    "vehicles.full_lod_distance_m",
    "vehicles.reduced_lod_distance_m",
    "vehicles.max_full",
    "vehicles.max_reduced",
    "vehicles.max_lod_changes_per_tick",
    "vehicles.substeps",
    "vehicles.tyre_model",
    "vehicles.assists_default.abs",
    "vehicles.assists_default.tcs",
    "vehicles.assists_default.esc",
    "vehicles.assists_default.steering",
    "vehicles.assists_default.countersteer",
    "vehicles.assists_default.balance",
    "vehicles.impact_damage_scale",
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
    /// `vehicles.full_lod_distance_m` and `vehicles.reduced_lod_distance_m` (live): how near to a
    /// [`crate::VehicleFocus`] a vehicle with a [`crate::VehicleLod`] is Full, and Reduced, where
    /// its description does not say.
    pub full_lod_distance_m: f32,
    pub reduced_lod_distance_m: f32,
    /// `vehicles.max_full` and `vehicles.max_reduced` (live): the most vehicles at each at once.
    pub max_full: u32,
    pub max_reduced: u32,
    /// `vehicles.max_lod_changes_per_tick` (live): the most bodies made or removed for distance in
    /// a tick.
    pub max_lod_changes_per_tick: u32,
    /// `vehicles.impact_damage_scale` (live): how much of its damage an impact does. 0 for a game
    /// whose vehicles are damaged only by what it says ([`crate::damage_vehicle`]).
    pub impact_damage_scale: f32,
    /// Whether vehicles are damaged in this world. Not a setting: a client whose server decides
    /// switches it off, and writes the [`VehicleDamage`] it is sent.
    pub takes_damage: bool,
}

impl Default for VehicleSettings {
    fn default() -> Self {
        Self {
            tyre_model: TyreModelKind::default(),
            substeps: 4,
            assists: AssistMask::ALL,
            wetness: 0.0,
            full_lod_distance_m: 150.0,
            reduced_lod_distance_m: 400.0,
            max_full: 64,
            max_reduced: 300,
            max_lod_changes_per_tick: 4,
            impact_damage_scale: 1.0,
            takes_damage: true,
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
        if let Some(SettingValue::Float(scale)) = values.get("vehicles.impact_damage_scale") {
            let scale = *scale as f32;
            self.impact_damage_scale = if scale.is_finite() {
                scale.max(0.0)
            } else {
                1.0
            };
        }
        let whole = |key: &str| match values.get(key) {
            Some(SettingValue::Int(value)) => u32::try_from(*value).ok(),
            _ => None,
        };
        for (key, distance) in [
            (
                "vehicles.full_lod_distance_m",
                &mut self.full_lod_distance_m,
            ),
            (
                "vehicles.reduced_lod_distance_m",
                &mut self.reduced_lod_distance_m,
            ),
        ] {
            if let Some(value) = whole(key) {
                *distance = value as f32;
            }
        }
        for (key, most) in [
            ("vehicles.max_full", &mut self.max_full),
            ("vehicles.max_reduced", &mut self.max_reduced),
            (
                "vehicles.max_lod_changes_per_tick",
                &mut self.max_lod_changes_per_tick,
            ),
        ] {
            if let Some(value) = whole(key) {
                *most = value;
            }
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
            (
                "vehicles.assists_default.balance",
                &mut self.assists.balance,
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
    /// Inserts [`VehicleModels`], [`SurfaceGripTable`], [`VehicleSettings`], [`VehicleWater`] and an
    /// empty [`VehicleFocus`] unless the world has them, registers the components, and adds the systems. Install `PhysicsPlugin` first.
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
        if world.resource::<VehicleFocus>().is_none() {
            world.insert_resource(VehicleFocus::default());
        }
        if world.resource::<VehicleWater>().is_none() {
            world.insert_resource(VehicleWater::default());
        }
        world.insert_resource(VehicleLodStats::default());
        world.insert_resource(NewBodies::default());
        world.insert_resource(RiderMotions::default());
        world.insert_resource(StopBlows::default());
        world.register_reflect::<Vehicle>();
        world.register_reflect::<VehicleInput>();
        world.register_reflected::<Wheels>("euc_vehicles::Wheels");
        world.register_reflected::<KeptCollider>("euc_vehicles::KeptCollider");
        world.register_reflected::<KeptWheels>("euc_vehicles::KeptWheels");
        world.register_reflected::<Pairing>("euc_vehicles::Pairing");
        world.register_reflected::<Rest>("euc_vehicles::Rest");
        world.register_reflected::<ExternalVehicle>("euc_vehicles::ExternalVehicle");
        world.register_reflected::<VehicleRules>("euc_vehicles::VehicleRules");
        world.register_reflected::<VehicleLod>("euc_vehicles::VehicleLod");
        world.register_reflected::<KinematicPath>("euc_vehicles::KinematicPath");
        world.register_reflected::<Follow>("euc_vehicles::Follow");
        world.register_reflected::<PathBody>("euc_vehicles::PathBody");
        world.register_reflected::<VehicleDamage>("euc_vehicles::VehicleDamage");
        world.register_reflected::<PursuitState>("euc_vehicles::PursuitState");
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
        let mut lod = LodSystem::default();
        world.add_system_before(
            CHASSIS,
            SystemDesc {
                name: LOD,
                reads: &[],
                writes: access,
            },
            move |world| lod.run(world),
        );
        world.add_to_set(ScheduleLabel::Tick, LOD, VehicleSet::PREPARE);
        let mut follow = FollowSystem::default();
        world.add_system_between(
            CHASSIS,
            POSE_COLLIDERS,
            SystemDesc {
                name: FOLLOW,
                reads: &[],
                writes: access,
            },
            move |world| follow.run(world),
        );
        world.add_to_set(ScheduleLabel::Tick, FOLLOW, VehicleSet::PREPARE);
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
        let mut damage = DamageSystem::default();
        world.add_system_after(
            TELEMETRY,
            SystemDesc {
                name: DAMAGE,
                reads: &[],
                writes: access,
            },
            move |world| damage.run(world),
        );
        world.add_to_set(ScheduleLabel::Tick, DAMAGE, VehicleSet::REPORT);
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
pub(crate) struct KeptCollider(pub Collider);

impl Component for KeptCollider {}

/// The wheels of a vehicle that parked and became Kinematic without a path. It has not moved when
/// it gets a body again, so its tyres still hold it as they did.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct KeptWheels {
    pub wheels: Wheels,
    /// Where it stood. Moved from there it has other ground under it.
    pub at: WorldTransform,
}

impl Component for KeptWheels {}

/// A Reduced vehicle's place in the pair of ticks that one of its steps covers. The chassis gets
/// half of the step's impulse on each: given whole, it would bob by a tick of gravity.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub(crate) struct Pairing {
    /// Which of two ticks it steps on. Half the vehicles take each.
    odd: bool,
    /// How many of its steps in a row had it rolling along, up to [`CALM_STEPS`].
    calm: u8,
    waiting: Option<Half>,
}

impl Component for Pairing {}

impl Pairing {
    /// Whether half of a step's impulse has yet to be given.
    pub fn waits(&self) -> bool {
        self.waiting.is_some()
    }

    pub fn waiting(&self) -> Option<&Half> {
        self.waiting.as_ref()
    }

    /// Has it step every tick until it has rolled along for a while. A half that waits is still
    /// given: it is of a step that was taken.
    pub fn unsettle(&mut self) {
        self.calm = 0;
    }

    /// The same, and nothing waits: the vehicle was put somewhere.
    pub fn forget(&mut self) {
        self.calm = 0;
        self.waiting = None;
    }
}

/// The second half of a step's impulses.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct Half {
    /// Where the chassis stood at the first.
    from: WorldTransform,
    count: u8,
    /// Each impulse, and where on the chassis it acts, from its origin in world axes.
    impulses: [([f32; 3], [f32; 3]); MAX_WHEELS + 1],
}

impl Half {
    /// Halves `forces`, and keeps the other half.
    fn of(forces: &mut ChassisForces, chassis: &ChassisKinematics) -> Self {
        let mut half = Self {
            from: WorldTransform {
                position: chassis.position,
                rotation: chassis.rotation,
            },
            count: 0,
            impulses: Default::default(),
        };
        forces.halve();
        for (slot, (impulse, at)) in half.impulses.iter_mut().zip(forces.impulses()) {
            let at = at.relative_to(chassis.position);
            *slot = ([impulse.x, impulse.y, impulse.z], [at.x, at.y, at.z]);
            half.count += 1;
        }
        half
    }

    /// The impulses on the chassis where it is a tick later. Nothing if it did not go there by
    /// itself: they are not those of the place it was put.
    pub fn forces(&self, chassis: &ChassisKinematics, com: Vec3, dt: f32) -> Option<ChassisForces> {
        let went = |at: Vec3, rotation: Quat| at + rotation.rotate(com);
        let moved = went(
            chassis.position.relative_to(self.from.position),
            chassis.rotation,
        ) - went(Vec3::ZERO, self.from.rotation);
        let off = (moved - chassis.linear * dt).length();
        // Also for one that is not a number.
        if off.is_nan() || off > LARGEST_DRIFT_MPS * dt {
            return None;
        }
        let turned = chassis.rotation * self.from.rotation.inverse();
        let mut out = ChassisForces::default();
        for (impulse, at) in &self.impulses[..usize::from(self.count).min(MAX_WHEELS + 1)] {
            out.push(
                vec3(*impulse),
                chassis.position.offset(turned.rotate(vec3(*at))),
                None,
            );
        }
        Some(out)
    }
}

/// A Reduced vehicle steps every other tick once it has rolled along for this many. After a landing
/// or a crash its springs swing on for a while.
const CALM_STEPS: u8 = 15;
/// No vehicle whose stiffest corner swings through more than this of its spring's own rate in two
/// ticks steps every other one: `VehicleModel::stiffest` times their square. A step holds a spring
/// to what it can follow, so a stiff one would sag.
const SOFTEST_STEP: f32 = 0.6;
/// The longest tick at which a Reduced vehicle steps every other one.
const LONGEST_PAIRED_S: f32 = 1.0 / 59.0;

/// Whether one step may cover two ticks of this length for a vehicle of this model. One that a
/// rider balances falls within a few of them, and a hull is to be slammed by waves on any tick.
pub(crate) fn pairs(model: &VehicleModel, tick_dt: f32) -> bool {
    !model.desc().class.is_two_wheeler()
        && model.desc().hull.is_none()
        && tick_dt < LONGEST_PAIRED_S
        && model.stiffest() * 4.0 * tick_dt * tick_dt < SOFTEST_STEP
}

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

/// Whether something else than physics moves a vehicle that has a body: whoever is marked as its
/// mover, or its path.
fn is_followed(
    vehicle: &Vehicle,
    external: Option<&ExternalVehicle>,
    path_body: Option<&PathBody>,
) -> bool {
    match vehicle.fidelity {
        Fidelity::Kinematic => path_body.is_some(),
        _ => external == Some(&ExternalVehicle::Followed),
    }
}

/// The body a vehicle has: kinematic where something else moves it.
fn chassis_rigid(model: &VehicleModel, followed: bool) -> &RigidBody {
    if followed {
        model.followed_body()
    } else {
        model.rigid_body()
    }
}

/// What a vehicle's components lack.
enum Change {
    Body,
    Shape,
    Wheels,
    /// Something else moves it.
    NoWheels,
    Telemetry,
    /// Has none yet, or one for other parts: its model was reloaded.
    Damage,
    NoBody,
    /// Joins the vehicles that step every other tick, or leaves them.
    Pair,
    Unpair,
    /// Has a body, and no longer follows a path.
    Unfollow,
}

/// All that the system looks at of a vehicle, read at once: most ticks change nothing.
type Parts = (
    (
        Entity,
        &'static Vehicle,
        Option<&'static ExternalVehicle>,
        Option<&'static PathBody>,
    ),
    (
        Option<&'static VehicleTelemetry>,
        Option<&'static VehicleDamage>,
        Option<&'static Wheels>,
        Option<&'static Pairing>,
        Option<&'static Follow>,
    ),
    (
        Option<&'static RigidBody>,
        Option<&'static Collider>,
        Option<&'static WorldTransform>,
        Option<&'static Velocity>,
    ),
);

#[derive(Default)]
struct ChassisSystem {
    vehicles: Option<QueryState<Parts>>,
    changes: Vec<(Entity, Change)>,
}

impl ChassisSystem {
    fn run(&mut self, world: &mut World) {
        let vehicles = self.vehicles.get_or_insert_with(|| world.query());
        self.changes.clear();
        // How many Reduced vehicles step on even ticks, and how many on odd ones.
        let mut phases = [0u32; 2];
        let mut started = take_started(world);
        started.clear();
        if let (Some(models), Some(physics)) = (
            world.resource::<VehicleModels>(),
            world.resource::<PhysicsWorld>(),
        ) {
            for (vehicle, own, physical) in vehicles.iter(world) {
                let (entity, vehicle, external, path_body) = vehicle;
                let (telemetry, damage, wheels, pairing, follow) = own;
                let (rigid, collider, at, velocity) = physical;
                if telemetry.is_none() {
                    self.changes.push((entity, Change::Telemetry));
                }
                if let Some(model) = models.get(vehicle.model) {
                    let had = damage.map(VehicleDamage::layout);
                    let named = !model.desc().damage.components.is_empty();
                    if had != named.then(|| model.damage_layout()) {
                        self.changes.push((entity, Change::Damage));
                    }
                }
                // What steps it from outside steps every tick.
                let fidelity = match external {
                    Some(_) if pairing.is_none_or(|p| !p.waits()) => Fidelity::Full,
                    _ => vehicle.fidelity,
                };
                match (fidelity, pairing) {
                    (Fidelity::Reduced, Some(pairing)) => phases[usize::from(pairing.odd)] += 1,
                    (Fidelity::Reduced, None) => self.changes.push((entity, Change::Pair)),
                    // What waits is given first.
                    (Fidelity::Full, Some(pairing)) if pairing.waits() => {}
                    (_, Some(_)) => self.changes.push((entity, Change::Unpair)),
                    (_, None) => {}
                }
                if vehicle.fidelity != Fidelity::Kinematic && follow.is_some() {
                    self.changes.push((entity, Change::Unfollow));
                }
                let model = models.get(vehicle.model);
                let followed = is_followed(vehicle, external, path_body);
                if vehicle.fidelity == Fidelity::Kinematic && !(followed && model.is_some()) {
                    if rigid.is_some() || collider.is_some() {
                        self.changes.push((entity, Change::NoBody));
                    }
                    continue;
                }
                // An unloaded model leaves the vehicle as it is until the loader brings one.
                let Some(model) = model else {
                    continue;
                };
                let new_rigid = rigid != Some(chassis_rigid(model, followed));
                if new_rigid {
                    self.changes.push((entity, Change::Body));
                }
                if followed {
                    if wheels.is_some() {
                        self.changes.push((entity, Change::NoWheels));
                    }
                } else if wheels.is_none() {
                    self.changes.push((entity, Change::Wheels));
                }
                if collider.map(|c| &c.shape) != Some(&model.collider().shape) {
                    self.changes.push((entity, Change::Shape));
                }
                if (new_rigid || physics.body_of(entity).is_none()) && !followed && at.is_some() {
                    let velocity = velocity.copied().unwrap_or_default();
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
                // One that stands goes on as it stood; one that moved would keep its spin.
                if let Some(wheels) = world.get::<Wheels>(entity).copied()
                    && world.get::<KinematicPath>(entity).is_none()
                    && world.get::<Velocity>(entity).is_none_or(is_still)
                    && let Some(at) = world.get::<WorldTransform>(entity).copied()
                {
                    let _ = world.insert(entity, KeptWheels { wheels, at });
                }
                let _ = world.remove::<Wheels>(entity);
                continue;
            }
            match change {
                Change::Telemetry => {
                    // A fall from before is no news.
                    let mut new = VehicleTelemetry::default();
                    new.fallen = world
                        .get::<Wheels>(entity)
                        .is_some_and(|wheels| wheels.has_fallen());
                    let _ = world.insert(entity, new);
                    continue;
                }
                Change::Pair => {
                    let odd = phases[1] < phases[0];
                    phases[usize::from(odd)] += 1;
                    let _ = world.insert(
                        entity,
                        Pairing {
                            odd,
                            ..Pairing::default()
                        },
                    );
                    continue;
                }
                Change::Unpair => {
                    let _ = world.remove::<Pairing>(entity);
                    continue;
                }
                Change::NoWheels => {
                    let _ = world.remove::<Wheels>(entity);
                    continue;
                }
                Change::Unfollow => {
                    let _ = world.remove::<Follow>(entity);
                    continue;
                }
                _ => {}
            }
            let model = world
                .get::<Vehicle>(entity)
                .and_then(|v| world.resource::<VehicleModels>()?.get(v.model).cloned());
            let Some(model) = model else { continue };
            let _ = match change {
                Change::Damage if model.desc().damage.components.is_empty() => {
                    let _ = world.remove::<VehicleDamage>(entity);
                    Ok(())
                }
                Change::Damage => world.insert(entity, VehicleDamage::whole(&model)),
                Change::Body => {
                    // An impulse on the body it had is not the new one's.
                    if let Some(pairing) = world.get_mut::<Pairing>(entity) {
                        pairing.waiting = None;
                    }
                    let followed = world.get::<Vehicle>(entity).is_some_and(|vehicle| {
                        let external = world.get::<ExternalVehicle>(entity);
                        is_followed(vehicle, external, world.get::<PathBody>(entity))
                    });
                    world.insert(entity, *chassis_rigid(&model, followed))
                }
                Change::Wheels => {
                    let at = world.get::<WorldTransform>(entity);
                    let kept = world
                        .get::<KeptWheels>(entity)
                        .filter(|kept| Some(&kept.at) == at)
                        .map(|kept| kept.wheels);
                    let _ = world.remove::<KeptWheels>(entity);
                    world.insert(entity, kept.unwrap_or_default())
                }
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
const VEHICLES_PER_JOB: usize = 8;

/// One vehicle's step: what it reads, copied out of the world, and what it answers.
struct Work {
    entity: Entity,
    body: BodyHandle,
    model: VehicleModel,
    fidelity: Fidelity,
    damage: DamageEffects,
    layer: CollisionLayer,
    input: VehicleInput,
    chassis: ChassisKinematics,
    wheels: Wheels,
    rules: Option<VehicleRules>,
    forces: ChassisForces,
    /// Its step covers two ticks.
    paired: bool,
    /// It rolls along: see [`Pairing`].
    calm: bool,
    rest: Sleep,
    /// It stood still since its last step.
    stands: bool,
}

/// How a vehicle's step has to do with rest.
#[derive(Clone, Copy)]
enum Sleep {
    /// Somebody else says when this one sleeps, or it carries another.
    Never,
    Awake,
    /// It has stood still for a while. The step answers with what it stands on.
    Looks(Option<Held>),
    /// It has stood still for long enough, since this. The step answers with what it then rests on,
    /// if that is the same.
    Asks(Option<Held>),
    /// It rests, unless the step finds that something changed.
    Asleep(Held),
    /// The step found that.
    Woken,
}

/// A vehicle between its steps.
struct Between {
    entity: Entity,
    body: BodyHandle,
    forces: ChassisForces,
}

/// What moves under the wheels.
#[derive(Clone, Copy)]
pub(crate) enum Ground<'a> {
    /// Every dynamic body that the coming physics step moves, and the wheels push it.
    Pushed,
    /// Something else moves these, in body order.
    Carried(&'a [CarriedGround]),
}

#[derive(Default)]
pub(crate) struct SimulateSystem {
    vehicles: Option<QueryState<(Entity, &'static Vehicle, Option<&'static ExternalVehicle>)>>,
    /// Those it steps this tick, in entity order.
    order: Vec<(Entity, Vehicle)>,
    work: Vec<Work>,
    between: Vec<Between>,
    /// How many wheels stood on each dynamic body after the last tick, in body order.
    stood: Vec<(BodyHandle, u32)>,
}

impl SimulateSystem {
    fn run(&mut self, world: &mut World) {
        start_new_bodies(world);
        self.run_these(world, None, Ground::Pushed);
    }

    /// Steps only `vehicles`, sorted.
    pub fn run_only(&mut self, world: &mut World, vehicles: &[Entity], ground: Ground<'_>) {
        self.run_these(world, Some(vehicles), ground);
    }

    fn run_these(&mut self, world: &mut World, only: Option<&[Entity]>, ground: Ground<'_>) {
        self.gather(world, only);
        self.step(world, ground);
        self.wake(world);
        self.apply(world);
        self.settle(world);
        for work in &self.work {
            if let Some(wheels) = world.get_mut::<Wheels>(work.entity) {
                *wheels = work.wheels;
            }
        }
        if let Some(stops) = world.resource_mut::<StopBlows>() {
            for work in &self.work {
                stops.note(work.entity, work.fidelity, &work.forces);
            }
        }
        let settings = world.resource::<VehicleSettings>().copied();
        if let Some(motions) = world.resource_mut::<RiderMotions>() {
            let or = settings.unwrap_or_default().assists;
            for work in &self.work {
                let allowed = work.rules.map_or(or, |rules| rules.assists);
                motions.note(
                    work.entity,
                    work.model.desc(),
                    allowed,
                    &work.input,
                    &work.chassis,
                );
            }
        }
        self.work.clear();
    }

    /// Gives what wakes the velocity it goes on with. Over ground that was taken away no wheel would
    /// push it awake.
    fn wake(&self, world: &mut World) {
        let Some(physics) = world.resource_mut::<PhysicsWorld>() else {
            return;
        };
        for work in &self.work {
            if matches!(work.rest, Sleep::Woken) {
                let (linear, angular) = (work.chassis.linear, work.chassis.angular);
                let _ = physics.set_velocity(work.body, linear, angular);
            }
        }
    }

    /// Puts to sleep what has stood still for long enough, and counts the ticks of what stands.
    fn settle(&mut self, world: &mut World) {
        let Some(tick_dt) = world.resource::<PhysicsWorld>().map(|p| p.desc().tick_dt()) else {
            return;
        };
        for work in &mut self.work {
            let was = world.get::<Rest>(work.entity).copied().unwrap_or_default();
            let ticks = if work.paired { 2 } else { 1 };
            let now = match work.rest {
                Sleep::Asleep(_) => Rest {
                    sleep: Asked::Sleeps,
                    ..was
                },
                Sleep::Never => Rest::default(),
                Sleep::Asks(Some(held)) if work.stands => {
                    work.wheels.stop_in_the_air();
                    Rest {
                        held: Some(held),
                        sleep: Asked::Now,
                        ..was
                    }
                }
                Sleep::Looks(held @ Some(_)) if work.stands => Rest {
                    ticks: was.ticks.saturating_add(ticks),
                    held,
                    sleep: Asked::Nothing,
                },
                Sleep::Asks(None) if work.stands => Rest::again(tick_dt),
                // What it touches kept it awake if it did not sleep when asked: it asks again soon.
                Sleep::Awake if work.stands && was.sleep != Asked::Sleeps => Rest {
                    ticks: was.ticks.saturating_add(ticks),
                    sleep: Asked::Nothing,
                    ..was
                },
                _ => Rest::default(),
            };
            if let Some(physics) = world.resource_mut::<PhysicsWorld>() {
                if now.sleep == Asked::Now {
                    let _ = physics.put_to_sleep(work.body);
                } else if now.sleep == Asked::Nothing && was.sleep != Asked::Nothing {
                    // It may say that it sleeps while something holds it awake.
                    let _ = physics.wake_up(work.body);
                }
            }
            if was == now {
                continue;
            }
            match world.get_mut::<Rest>(work.entity) {
                Some(slot) => *slot = now,
                None => {
                    let _ = world.insert(work.entity, now);
                }
            }
        }
    }

    /// Halves the impulses of the steps that cover two ticks, keeps the second halves, and gives
    /// every chassis its impulses in entity order (module invariant 4).
    fn apply(&mut self, world: &mut World) {
        for work in self.work.iter_mut().filter(|work| work.paired) {
            if let Some(pairing) = world.get_mut::<Pairing>(work.entity) {
                pairing.waiting = Some(Half::of(&mut work.forces, &work.chassis));
            }
        }
        let Some(physics) = world.resource_mut::<PhysicsWorld>() else {
            return;
        };
        // Both are in entity order, and so is what they make together.
        let (mut work, mut between) = (
            self.work
                .iter()
                .map(|w| (w.entity, w.body, &w.forces))
                .peekable(),
            self.between
                .iter()
                .map(|b| (b.entity, b.body, &b.forces))
                .peekable(),
        );
        let next = std::iter::from_fn(|| {
            let first = |b: &(Entity, BodyHandle, &ChassisForces)| {
                let work = work.peek();
                work.is_none_or(|work| b.0.to_bits() < work.0.to_bits())
            };
            let next = between.next_if(first).or_else(|| work.next());
            next.map(|(_, body, forces)| (body, forces))
        });
        let pushed = push_vehicles(physics, next);
        for work in &mut self.work {
            if work.wheels.on_moving_ground() {
                pushed.keep(physics, &mut work.wheels);
            }
        }
    }

    fn gather(&mut self, world: &mut World, only: Option<&[Entity]>) {
        self.work.clear();
        self.between.clear();
        self.read(world, only);
        self.count_stood();
        for between in &self.between {
            if let Some(pairing) = world.get_mut::<Pairing>(between.entity) {
                pairing.waiting = None;
            }
            // Its step is over, and the next would not see what is asked for now.
            let asked = world
                .get::<VehicleInput>(between.entity)
                .map_or(GearRequest::None, |input| input.gear_request);
            if asked != GearRequest::None
                && let Some(wheels) = world.get_mut::<Wheels>(between.entity)
            {
                wheels.drivetrain.asked = asked;
            }
        }
        for work in &self.work {
            let Some(had) = world.get::<Pairing>(work.entity) else {
                continue;
            };
            let calm = if work.calm {
                had.calm.saturating_add(1).min(CALM_STEPS)
            } else {
                0
            };
            // Whatever still waits was not this body's any more.
            if (calm != had.calm || had.waits())
                && let Some(pairing) = world.get_mut::<Pairing>(work.entity)
            {
                pairing.calm = calm;
                pairing.waiting = None;
            }
        }
    }

    /// Counts the wheels on each dynamic body, and has what carries a vehicle step every tick.
    fn count_stood(&mut self) {
        self.stood.clear();
        for work in &self.work {
            let on = (0..work.wheels.states().len()).filter_map(|w| work.wheels.stood_on(w));
            self.stood.extend(on.map(|body| (body, 1)));
        }
        if self.stood.is_empty() {
            return;
        }
        self.stood.sort_unstable();
        self.stood.dedup_by(|next, kept| {
            let same = next.0 == kept.0;
            if same {
                kept.1 += next.1;
            }
            same
        });
        for work in &mut self.work {
            let found = self
                .stood
                .binary_search_by_key(&work.body, |(body, _)| *body);
            if found.is_ok() {
                work.calm = false;
                work.paired = false;
                work.rest = Sleep::Never;
            }
        }
    }

    /// Reads `only` these vehicles, or all that nothing else steps.
    fn read(&mut self, world: &mut World, only: Option<&[Entity]>) {
        let vehicles = self.vehicles.get_or_insert_with(|| world.query());
        let (Some(models), Some(physics)) = (
            world.resource::<VehicleModels>(),
            world.resource::<PhysicsWorld>(),
        ) else {
            return;
        };
        let dt = physics.desc().tick_dt();
        let odd = physics.tick() & 1 == 1;
        // Something else decides what sleeps where it steps only some of the bodies.
        let sleeps = only.is_none() && physics.step_mode() == StepMode::Full;
        // In entity order, whatever order they are stored in: what is read of them is large to sort.
        self.order.clear();
        self.order.extend(
            vehicles
                .iter(world)
                .filter(|(_, vehicle, _)| vehicle.fidelity != Fidelity::Kinematic)
                .filter(|(entity, _, external)| match only {
                    Some(only) => only
                        .binary_search_by_key(&entity.to_bits(), |e| e.to_bits())
                        .is_ok(),
                    None => external.is_none(),
                })
                .map(|(entity, vehicle, _)| (entity, *vehicle)),
        );
        self.order
            .sort_unstable_by_key(|(entity, _)| entity.to_bits());
        for &(entity, vehicle) in &self.order {
            let mut step = || {
                let model = models.get(vehicle.model)?;
                let body = physics.body_of(entity)?;
                if physics.is_held_from_next_step(body) {
                    return None;
                }
                let (position, rotation) = physics.body_pose(body)?;
                let (linear, angular) = physics.body_velocity(body)?;
                let chassis = ChassisKinematics {
                    position,
                    rotation,
                    linear,
                    angular,
                    body: Some(body),
                };
                let pairing = world.get::<Pairing>(entity);
                if let Some(half) = pairing.and_then(|pairing| pairing.waiting.as_ref()) {
                    let com = vec3(model.desc().chassis.com_offset);
                    if let Some(forces) = half.forces(&chassis, com, dt) {
                        self.between.push(Between {
                            entity,
                            body,
                            forces,
                        });
                        return None;
                    }
                }
                let wheels = *world.get::<Wheels>(entity)?;
                let rest = world.get::<Rest>(entity).copied().unwrap_or_default();
                let due = sleeps && rest.is_due(dt);
                let rest = match (rest.sleep, rest.held) {
                    _ if !sleeps => Sleep::Never,
                    (Asked::Now | Asked::Sleeps, Some(held)) if is_at_rest(physics, body) => {
                        Sleep::Asleep(held)
                    }
                    (Asked::Nothing, held) if due && Rest::asks(physics.tick()) => {
                        Sleep::Asks(held)
                    }
                    _ if rest.looks(dt) => Sleep::Looks(None),
                    _ => Sleep::Awake,
                };
                // One that is out of its turn, as after a hold, steps a tick at a time until it is.
                // So does one that is not rolling along: a landing or a crash changes too much
                // within two ticks.
                let paired = vehicle.fidelity == Fidelity::Reduced
                    && pairs(model, dt)
                    && pairing.is_some_and(|p| p.odd == odd && p.calm >= CALM_STEPS);
                let calm = pairing.is_some() && wheels.is_calm(&model.desc().chassis, &chassis, dt);
                let input = world
                    .get::<VehicleInput>(entity)
                    .copied()
                    .unwrap_or_default();
                let damage = DamageEffects::in_world(world, entity, model);
                Some(Work {
                    entity,
                    body,
                    model: model.clone(),
                    fidelity: vehicle.fidelity,
                    damage,
                    layer: world.get::<Collider>(entity)?.layer,
                    input,
                    chassis,
                    wheels,
                    rules: world.get::<VehicleRules>(entity).copied(),
                    forces: ChassisForces::default(),
                    // The half that waits would wake it, and those that are due ask together.
                    paired: paired && calm && !due,
                    calm,
                    rest,
                    stands: stands(&chassis, &wheels, &input, &damage),
                })
            };
            let work = step();
            self.work.extend(work);
        }
    }

    fn step(&mut self, world: &World, moves: Ground<'_>) {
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
        let tick_dt = desc.tick_dt();
        // Something else steps some of the bodies, and leaves the others where they are.
        let ground = match moves {
            Ground::Pushed => (physics.step_mode() == StepMode::Full)
                .then(|| MovingGround::new(physics, &self.stood)),
            Ground::Carried(carried) => Some(MovingGround::carried(physics, carried)),
        };
        let world_rules = VehicleRules::of(settings);
        let water = WorldWater::of(world, desc.tick_hz);
        let tick = tick_of(world, physics.tick());
        let water = water
            .as_ref()
            .map(|water| StepWater::new(water, tick, desc));
        let step = |_: usize, part: &mut [Work]| {
            for work in part {
                let rules = work.rules.unwrap_or(world_rules);
                let mut ctx = VehicleStepContext {
                    query: &query,
                    filter: QueryFilter::default().layers(desc.matrix.row(work.layer)),
                    materials: &desc.materials,
                    surfaces,
                    tyres: rules.tyre_model,
                    wetness: rules.wetness,
                    substeps: rules.substeps,
                    assists: rules.assists,
                    damage: work.damage,
                    ground,
                    water,
                    dt: if work.paired { 2.0 * tick_dt } else { tick_dt },
                    tick_dt,
                };
                let resting = Resting {
                    physics,
                    ctx: &ctx,
                    model: &work.model,
                    fidelity: work.fidelity,
                    input: &work.input,
                    rules,
                    chassis: &work.chassis,
                    wheels: &work.wheels,
                };
                match work.rest {
                    Sleep::Asleep(held) if resting.rests(&held) => {
                        work.paired = false;
                        continue;
                    }
                    Sleep::Asleep(held) => {
                        work.rest = Sleep::Woken;
                        [work.chassis.linear, work.chassis.angular] = held.velocity();
                    }
                    Sleep::Looks(_) => work.rest = Sleep::Looks(resting.hold()),
                    Sleep::Asks(held) => {
                        work.rest = Sleep::Asks(held.and_then(|held| resting.still(&held)));
                    }
                    Sleep::Never | Sleep::Awake | Sleep::Woken => {}
                }
                let before = work.paired.then_some(work.wheels);
                let step = |ctx: &VehicleStepContext<'_>, wheels: &mut Wheels| {
                    let (model, chassis) = (&work.model, &work.chassis);
                    step_vehicle(ctx, model, work.fidelity, &work.input, chassis, wheels)
                };
                work.forces = step(&ctx, &mut work.wheels);
                // Ground that gives way changes too much within two ticks.
                if let Some(before) = before.filter(|_| work.wheels.on_moving_ground()) {
                    ctx.dt = tick_dt;
                    work.wheels = before;
                    work.forces = step(&ctx, &mut work.wheels);
                    work.paired = false;
                }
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
