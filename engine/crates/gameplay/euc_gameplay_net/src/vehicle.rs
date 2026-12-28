//! Networked vehicles (VEH-17): the server drives them, the player at the wheel predicts their own,
//! and everybody else sees where they are and how they look.
//!
//! - **Server.** A game spawns a vehicle as ever and calls [`make_networked_vehicle`]. An `Owner`,
//!   or `HostOwned`, puts it in that player's hands: [`HAND_OVER_VEHICLES`] keeps it at Full
//!   fidelity, and prediction's [`VEHICLE_STEP`] writes its `VehicleInput` from the player's frame.
//!   `vehicles.simulate` steps it with all the others, from its own exact state, and
//!   [`PUBLISH_VEHICLES`] writes the mirrors after the tick.
//! - **The player who drives it.** [`VEHICLE_STEP`] loads the mirrors, steps the wheels and gives
//!   the chassis their impulses, as `vehicles.simulate` does on the server; [`VEHICLE_STORE`] writes
//!   the mirrors back after the physics step. The wheels are rounded in their mirror, so the exact
//!   ones are kept beside netcode's history, and a tick simulated again from a state that nobody
//!   corrected comes out bit for bit as it did. Moving ground and other vehicles are as heavy as the
//!   world to this one: they move it, and what it does to them comes from the server.
//! - **Everybody else.** [`FOLLOW_VEHICLES`] keeps the vehicle's kinematic chassis at its newest
//!   state, and [`SHOW_VEHICLES`] works out its telemetry where it is drawn, so sound, smoke and
//!   wheels read it as they read their own.
//!
//! A client predicts a vehicle only once it has the server's model of it, unchanged
//! ([`euc_vehicles::agreement_hash`]); without that it sees its own vehicle as others do. It takes no
//! damage of its own: a burst comes from the server, and the ticks since are simulated again with
//! the wheel on its rim.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, PoisonError};

use euc_asset_db::AssetId;
use euc_ecs::{
    Component, Entity, QueryState, Resource, ScheduleLabel, SystemDesc, With, Without, World,
};
use euc_gameplay::VehicleIntent as NetVehicleIntent;
use euc_math::{Vec3, WorldPos};
use euc_netcode::{
    drawn_or, mark_teleport, HostOwned, InterpClass, InterpOptions, InterpolationBuffer,
    NetTeleport, Predicted, Prediction, PredictionContext, ServerStateOutcome, ServerStateTick,
    PROXY_LEAD_CAP_S,
};
use euc_physics::{
    sync_in_entity, BodyKind, Collider, MaterialTable, PhysicsWorld, RigidBody, Velocity,
    WorldTransform, PHYSICS_ACCESS, POSE_COLLIDERS, SYNC_OUT, TRANSFORM_ACCESS,
};
use euc_replication::{
    NetClass, NetReplicate, Owner, RegistryError, ReplicationRegistryBuilder, ViewPoint,
};
use euc_vehicles::{
    agreement_hash, repair_vehicle, rolling_wheels, show_vehicle, velocity_on_waking,
    CarriedGround, ChassisKinematics, DamageEffects, DamagePhase, ExternalVehicle, Fidelity,
    SeatRole, SurfaceGripTable, Vehicle, VehicleDamage, VehicleDesc, VehicleError, VehicleEvent,
    VehicleFocus, VehicleInput, VehicleLod, VehicleModel, VehicleModels, VehicleNetState,
    VehicleRules, VehicleSettings, VehicleShown, VehicleStepper, VehicleTelemetry, VehicleWater,
    Wheels, CHASSIS, DAMAGE, FOLLOW, LOD, TELEMETRY,
};

use crate::ride::{self, NetSeat};
use crate::vehicle_mirror::{
    NetVehicle, NetVehicleDamage, NetVehicleModel, NetVehicleRules, NetVehicleShown,
    NetVehicleWheels, REACH_M,
};
use crate::{NetPawn, NetSide};

/// The prediction system before the physics step: on the server it writes an owned vehicle's
/// input, on a client it steps the ones the client drives.
pub const VEHICLE_STEP: &str = "gameplay_net.vehicles";
/// The client's prediction system after the physics step, which writes the mirrors.
pub const VEHICLE_STORE: &str = "gameplay_net.vehicles_store";
/// The server's world system, before `vehicles.lod`, that gives a vehicle to its owner and takes it
/// back.
pub const HAND_OVER_VEHICLES: &str = "gameplay_net.hand_over_vehicles";
/// The server's world system, after `vehicles.damage`, that writes every networked vehicle's
/// mirrors.
pub const PUBLISH_VEHICLES: &str = "gameplay_net.publish_vehicles";
/// The client's world system, before `vehicles.lod`, that keeps the vehicles it does not predict at
/// their newest server state.
pub const FOLLOW_VEHICLES: &str = "gameplay_net.follow_vehicles";
/// The system before the step, on both sides, that makes every networked vehicle's collider
/// `hit_relevant`: the server records it, so a player's shot hits the vehicle, or stops at it, where
/// that player saw it (GAME-80).
pub const HIT_HULLS: &str = "gameplay_net.hit_hulls";

type Hulls = QueryState<(Entity, &'static Collider), With<NetVehicle>>;
/// The client's world system, between `vehicles.telemetry` and `vehicles.damage`, that fills their
/// telemetry.
pub const SHOW_VEHICLES: &str = "gameplay_net.show_vehicles";

/// How many of the ticks before this one the exact wheels are kept of: more than netcode's history
/// holds at its longest rewind. A tick older than that would go on from the rounded ones.
const KEPT_TICKS: usize = 32;
/// How often a second what others see of a vehicle's wheels and engine may change.
const SHOWN_HZ: f32 = 15.0;

/// What networked vehicles have done since the world began.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NetVehicleStats {
    /// Client: vehicles it does not predict because its model of them is not the server's.
    pub model_mismatches: u64,
    /// Client: vehicles it does not predict, or shows whole, because the server's bytes said
    /// nothing.
    pub refused: u64,
    /// Client: times it began to predict a vehicle.
    pub started: u64,
    /// Client: ticks that went on from the wheels' mirror and not from the exact ones: after a
    /// correction.
    pub unpacked: u64,
    /// Server: ticks a vehicle was further out than its place can be sent, ±8192 m. Others see it
    /// at the edge.
    pub out_of_reach: u64,
}

impl Resource for NetVehicleStats {}

/// Networked vehicles, one registration for both sides as [`crate::GameplayNetPlugin`]'s.
#[derive(Clone, Debug)]
pub struct NetVehiclePlugin {
    pub side: NetSide,
    pub intent: NetVehicleIntent,
}

/// A client may predict it: it has the server's model, and a body.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Ready;

impl Component for Ready {}

/// The agreement a client found it does not have: counted once. It may come to have it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Mismatched(NetVehicleModel);

impl Component for Mismatched {}

/// The agreement of a vehicle whose bytes a client refused: not predicted under it again.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Refused(NetVehicleModel);

impl Component for Refused {}

/// The damage a client's game has heard of.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Heard(VehicleDamage);

impl Component for Heard {}

/// On the server, a vehicle in a player's hands, and how it was before.
#[derive(Clone, Copy, Debug)]
struct InHand {
    fidelity: Fidelity,
    lod: Option<VehicleLod>,
}

impl Component for InHand {}

impl NetVehiclePlugin {
    pub fn new(side: NetSide, intent: NetVehicleIntent) -> Self {
        Self { side, intent }
    }

    /// Registers the mirrors with replication. `NetTeleport` is
    /// [`crate::GameplayNetPlugin::register_replication`]'s.
    pub fn register_replication(
        builder: &mut ReplicationRegistryBuilder,
    ) -> Result<(), RegistryError> {
        builder.register::<NetVehicle>()?;
        builder.register::<NetVehicleWheels>()?;
        builder.register::<NetVehicleDamage>()?;
        builder.register::<NetVehicleShown>()?;
        builder.register::<NetVehicleModel>()?;
        builder.register::<NetVehicleRules>()?;
        builder.register::<NetSeat>()?;
        Ok(())
    }

    /// Registers the predicted mirrors and the vehicles' step with `prediction`, the same on both
    /// sides. After [`crate::GameplayNetPlugin::register`], so that a driver is stepped before the
    /// vehicle.
    pub fn register(&self, prediction: &mut Prediction) {
        prediction.interpolate::<NetVehicle>();
        prediction.register::<NetVehicleWheels>();
        prediction.register::<NetVehicleDamage>();
        prediction.interpolate_only::<NetVehicleShown>();
        prediction.interpolate::<NetSeat>();
        let vehicle = InterpOptions {
            class: InterpClass::Vehicle,
            ..InterpOptions::default()
        };
        // Refused only for a multiplier, which none has.
        for refused in [
            prediction
                .interpolation_options::<NetVehicle>(vehicle)
                .err(),
            prediction.hit_relevant::<NetVehicle>().err(),
        ]
        .into_iter()
        .flatten()
        {
            tracing::warn!("gameplay_net: {refused}");
        }
        prediction.predict_while(may_predict);
        prediction.lead_stops_at(own_body);
        prediction.lead_contacts(settled_in_the_step);
        let intent = self.intent.clone();
        if self.side == NetSide::Server {
            let mut driven = Driven::default();
            prediction.add_system(VEHICLE_STEP, move |world, cx| {
                driven.drive(world, cx, &intent);
            });
            return;
        }
        let driver = Arc::new(Mutex::new(Driver::default()));
        let store = Arc::clone(&driver);
        prediction.add_system(VEHICLE_STEP, move |world, cx| {
            let mut driver = driver.lock().unwrap_or_else(PoisonError::into_inner);
            driver.step(world, cx, &intent);
        });
        // The server steps its wheels over ground that has moved as far as the last tick.
        prediction.lead_proxies_before(VEHICLE_STEP);
        prediction.add_after_physics(VEHICLE_STORE, move |world, cx| {
            let mut driver = store.lock().unwrap_or_else(PoisonError::into_inner);
            driver.store(world, cx.tick);
        });
        // On the vehicle where the tick left it.
        let rider = Mutex::new(ride::PlaceRider::default());
        prediction.add_after_physics(ride::PLACE_RIDER, move |world, _| {
            let mut rider = rider.lock().unwrap_or_else(PoisonError::into_inner);
            rider.run(world);
        });
    }

    /// Adds this side's resources and world systems. Install it after
    /// `euc_vehicles::VehiclesPlugin`. A client's vehicles take no damage of their own from here on.
    pub fn install(&self, world: &mut World) {
        world.insert_resource(NetVehicleStats::default());
        world.insert_resource(Agreements::default());
        let desc = |name| SystemDesc {
            name,
            reads: &[],
            writes: &[PHYSICS_ACCESS, TRANSFORM_ACCESS],
        };
        match self.side {
            NetSide::Server => {
                world.add_system_before(LOD, desc(HAND_OVER_VEHICLES), hand_over);
                let mut rides = ride::SyncRides::default();
                world.add_system_before(HAND_OVER_VEHICLES, desc(ride::SYNC_RIDES), move |world| {
                    rides.run(world);
                });
                let mut rides = ride::SyncRides::default();
                world.add_system_after(SYNC_OUT, desc(ride::SYNC_RIDES_LATE), move |world| {
                    rides.run(world);
                });
                let mut riders = ride::PlaceRiders::default();
                world.add_system_after(SYNC_OUT, desc(ride::PLACE_RIDERS), move |world| {
                    riders.run(world);
                });
                let (mut scratch, mut runs) = (Vec::new(), 0u32);
                world.add_system_after(DAMAGE, desc(PUBLISH_VEHICLES), move |world| {
                    runs = runs.wrapping_add(1);
                    publish(world, &mut scratch, runs);
                });
            }
            NetSide::Client => {
                if let Some(settings) = world.resource_mut::<VehicleSettings>() {
                    settings.takes_damage = false;
                }
                world.add_system_before(LOD, desc(FOLLOW_VEHICLES), follow);
                let mut rides = ride::FollowRides::default();
                world.add_system_before(LOD, desc(ride::FOLLOW_RIDES), move |world| {
                    let physics = world.resource::<PhysicsWorld>();
                    let dt = physics.map_or(0.0, |physics| physics.desc().tick_dt());
                    rides.run(world, dt);
                });
                world.add_system_between(TELEMETRY, DAMAGE, desc(SHOW_VEHICLES), show);
                let mut riders = ride::PlaceSeen::default();
                world.add_system_after(SYNC_OUT, desc(ride::PLACE_RIDERS), move |world| {
                    riders.run(world);
                });
            }
        }
        let mut hulls = None;
        world.add_system_before(POSE_COLLIDERS, desc(HIT_HULLS), move |world| {
            hit_hulls(world, &mut hulls);
        });
        // One order beside `euc_gameplay`'s systems and this crate's others, on either side and
        // whichever plugin was installed first (ECS-12e); names a world lacks are skipped. Before
        // the step: the pawns that nothing predicts, the vehicles' own preparation, then netcode's
        // step, which steps a driver's pawn before the vehicle.
        world.chain(
            ScheduleLabel::Tick,
            &[
                euc_gameplay::RIDERS,
                euc_gameplay::VEHICLE_SEATS,
                ride::SYNC_RIDES,
                euc_gameplay::MOVEMENT,
                euc_gameplay::WARPED_STARTS,
                crate::PUBLISH_RIGS,
                crate::FOLLOW_PAWNS,
                crate::sight::FOLLOW_SIGHT_BLOCKERS,
                crate::BOT_FRAMES,
                HAND_OVER_VEHICLES,
                FOLLOW_VEHICLES,
                ride::FOLLOW_RIDES,
                euc_gameplay::order::RACE_HOLD_VEHICLES,
                LOD,
                CHASSIS,
                FOLLOW,
                HIT_HULLS,
                euc_netcode::SERVER_BEFORE,
                POSE_COLLIDERS,
            ],
        );
        // After it: what the vehicles report and send, before interest looks from them and before
        // the tick's combat.
        world.chain(
            ScheduleLabel::Tick,
            &[
                SYNC_OUT,
                TELEMETRY,
                SHOW_VEHICLES,
                DAMAGE,
                PUBLISH_VEHICLES,
                ride::PLACE_RIDERS,
                crate::interest::PUBLISH_INTEREST,
                euc_gameplay_weapons::WEAPONS,
                euc_gameplay::EFFECTS,
                euc_gameplay::INTERACTION,
                euc_gameplay::CHECKPOINTS,
                euc_gameplay::RESPAWN,
                crate::RESPAWN_MIRRORS,
                ride::SYNC_RIDES_LATE,
                crate::RECORD_MOTION,
                euc_gameplay::order::RACE_FOLLOW,
                euc_gameplay::LOUDNESS,
            ],
        );
    }
}

/// Makes a vehicle a networked one of `class`, on the server. The player who gets in at its wheel
/// drives it (GAME-73), with a `Mountable` from `euc_gameplay::seats_of`; or give it an `Owner` for
/// that player to drive it without a seat. `None` for an entity that is no vehicle with a place.
pub fn make_networked_vehicle(world: &mut World, vehicle: Entity, class: NetClass) -> Option<()> {
    put_mirrors(world, vehicle)?;
    if world.get::<euc_gameplay::NetworkedSeats>(vehicle).is_none() {
        let seats = euc_gameplay::NetworkedSeats::default();
        world.insert(vehicle, seats).ok()?;
    }
    let replicate = NetReplicate {
        class,
        template: None,
    };
    world.insert(vehicle, replicate).ok()
}

/// Puts on a vehicle what everybody else sees it by, and which the game itself never reads.
pub(crate) fn put_mirrors(world: &mut World, vehicle: Entity) -> Option<()> {
    let is = *world.get::<Vehicle>(vehicle)?;
    let at = *world.get::<WorldTransform>(vehicle)?;
    let velocity = world.get::<Velocity>(vehicle).copied().unwrap_or_default();
    let mirror = NetVehicle::capture(at.position, at.rotation, velocity.linear, velocity.angular);
    world.insert(vehicle, mirror).ok()?;
    let wheels = world
        .resource::<VehicleModels>()
        .and_then(|models| models.get(is.model))
        .map_or(0, |model| model.desc().wheel_count());
    let shown = NetVehicleShown::capture(&VehicleShown::default(), wheels);
    world.insert(vehicle, shown).ok()?;
    if world.get::<NetTeleport>(vehicle).is_none() {
        world.insert(vehicle, NetTeleport::default()).ok()?;
    }
    Some(())
}

/// Puts a networked vehicle somewhere else, on the server, before
/// [`euc_vehicles::VehicleSet::PREPARE`]. It is drawn there at once, and its driver counts no
/// correction.
pub fn place_networked_vehicle(
    world: &mut World,
    vehicle: Entity,
    at: WorldTransform,
    velocity: Velocity,
) -> Result<(), VehicleError> {
    let finite = |v: Vec3| v.x.is_finite() && v.y.is_finite() && v.z.is_finite();
    let p = at.position.0;
    if ![p.x, p.y, p.z].iter().all(|x| x.is_finite())
        || !at.rotation.is_normalized()
        || !finite(velocity.linear)
        || !finite(velocity.angular)
    {
        return Err(VehicleError::InvalidSpawn(format!("{at:?} {velocity:?}")));
    }
    if world.get::<Vehicle>(vehicle).is_none() {
        return Err(VehicleError::NoChassis(vehicle));
    }
    let chassis = ChassisKinematics {
        position: at.position,
        rotation: at.rotation,
        linear: velocity.linear,
        angular: velocity.angular,
        body: None,
    };
    place(world, vehicle, &chassis);
    // Physics takes the component for where it is to be.
    let _ = world.insert(vehicle, at);
    let _ = world.insert(vehicle, velocity);
    if world.get::<Wheels>(vehicle).is_some() {
        let wheels = rolling_wheels(world, vehicle, &chassis);
        let _ = world.insert(vehicle, wheels);
    }
    mark_teleport(world, vehicle);
    Ok(())
}

/// [`repair_vehicle`] for a networked vehicle, on the server. One that is stood on its wheels again
/// is drawn there at once.
pub fn repair_networked_vehicle(world: &mut World, vehicle: Entity) -> Result<(), VehicleError> {
    let before = world.get::<WorldTransform>(vehicle).copied();
    repair_vehicle(world, vehicle)?;
    if world.get::<WorldTransform>(vehicle).copied() != before {
        mark_teleport(world, vehicle);
    }
    Ok(())
}

/// [`HIT_HULLS`]. After the vehicles got their bodies, so physics never has one without it.
fn hit_hulls(world: &mut World, hulls: &mut Option<Hulls>) {
    let hulls = hulls.get_or_insert_with(|| QueryState::new(world));
    let mut bare = hulls.iter(world).filter(|(_, hull)| !hull.hit_relevant);
    if bare.next().is_none() {
        return;
    }
    let bare: Vec<Entity> = hulls
        .iter(world)
        .filter(|(_, hull)| !hull.hit_relevant)
        .map(|(e, _)| e)
        .collect();
    for e in bare {
        if let Some(hull) = world.get_mut::<Collider>(e) {
            hull.hit_relevant = true;
        }
    }
}

fn may_predict(world: &World, entity: Entity) -> bool {
    world.get::<NetVehicleModel>(entity).is_none() && world.get::<NetVehicle>(entity).is_none()
        || world.get::<Ready>(entity).is_some()
}

/// The client's own bodies that a led proxy stops at: its pawn and its vehicle.
pub(crate) fn own_body(world: &World, e: Entity) -> Option<(WorldTransform, Collider, f32)> {
    let Some(vehicle) = world.get::<NetVehicle>(e) else {
        let seated = world
            .get::<euc_animation::RiderSeat>(e)
            .is_some_and(|seat| world.get::<NetVehicle>(seat.mount).is_some());
        return if seated {
            None
        } else {
            crate::plugin::own_pawn(world, e)
        };
    };
    // One without a dynamic body is not the client's to move.
    if world.get::<ExternalVehicle>(e) != Some(&ExternalVehicle::Stepped) {
        return None;
    }
    let at = WorldTransform {
        position: vehicle.position(),
        rotation: vehicle.rotation(),
    };
    Some((at, world.get::<Collider>(e)?.clone(), 0.0))
}

/// Whether physics settles what happens between the client's vehicle and `proxy`: with all but a
/// pawn, which walks up to a vehicle and does not push it.
fn settled_in_the_step(world: &World, own: Entity, proxy: Entity) -> bool {
    world.get::<NetVehicle>(own).is_some() && world.get::<NetPawn>(proxy).is_none()
}

/// The models' [`agreement_hash`]es, worked out once for each.
#[derive(Default)]
struct Agreements {
    surfaces: SurfaceGripTable,
    materials: Option<MaterialTable>,
    sea: Option<f64>,
    models: BTreeMap<AssetId, (Arc<VehicleDesc>, u64)>,
}

impl Resource for Agreements {}

impl Agreements {
    /// What [`Self::of`] would give, if nothing has changed since.
    fn known(&self, world: &World, id: AssetId) -> Option<u64> {
        let model = world.resource::<VehicleModels>()?.get(id)?;
        let materials = &world.resource::<PhysicsWorld>()?.desc().materials;
        let sea = world.resource::<VehicleWater>().and_then(|w| w.sea_level_m);
        let same = world.resource::<SurfaceGripTable>() == Some(&self.surfaces)
            && self.materials.as_ref() == Some(materials)
            && self.sea == sea;
        let (desc, hash) = self.models.get(&id).filter(|_| same)?;
        Arc::ptr_eq(desc, model.desc()).then_some(*hash)
    }

    /// `None` without the model.
    fn of(&mut self, world: &World, id: AssetId) -> Option<u64> {
        let model = world.resource::<VehicleModels>()?.get(id)?;
        let surfaces = world.resource::<SurfaceGripTable>()?;
        let physics = world.resource::<PhysicsWorld>()?;
        let water = world
            .resource::<VehicleWater>()
            .copied()
            .unwrap_or_default();
        let materials = &physics.desc().materials;
        if *surfaces != self.surfaces
            || self.materials.as_ref() != Some(materials)
            || self.sea != water.sea_level_m
        {
            self.models.clear();
            self.surfaces = surfaces.clone();
            self.sea = water.sea_level_m;
            self.materials = Some(materials.clone());
        }
        if let Some((desc, hash)) = self.models.get(&id)
            && Arc::ptr_eq(desc, model.desc())
        {
            return Some(*hash);
        }
        let hash = agreement_hash(model, surfaces, physics, &water)
            .inspect_err(|err| tracing::warn!("gameplay_net: vehicle model {id:?}: {err}"))
            .ok()?;
        self.models.insert(id, (Arc::clone(model.desc()), hash));
        Some(hash)
    }
}

/// The step of this tick reads the water as it is at it, on the server and on every client.
fn at_tick(world: &mut World, tick: u64) {
    if let Some(water) = world.resource_mut::<VehicleWater>() {
        water.tick = Some(tick);
    }
}

fn agreement(world: &mut World, id: AssetId) -> Option<u64> {
    let known = world.resource::<Agreements>();
    if let Some(hash) = known.and_then(|known| known.known(world, id)) {
        return Some(hash);
    }
    let mut known = world.remove_resource::<Agreements>().unwrap_or_default();
    let hash = known.of(world, id);
    world.insert_resource(known);
    hash
}

fn count(world: &mut World, add: impl FnOnce(&mut NetVehicleStats)) {
    if let Some(stats) = world.resource_mut::<NetVehicleStats>() {
        add(stats);
    }
}

fn model_of(world: &World, vehicle: Entity) -> Option<VehicleModel> {
    let is = world.get::<Vehicle>(vehicle)?;
    world.resource::<VehicleModels>()?.get(is.model).cloned()
}

/// The chassis as physics has it, or the entity's own place without a body.
fn chassis_of(world: &World, vehicle: Entity) -> Option<ChassisKinematics> {
    let physics = world.resource::<PhysicsWorld>()?;
    if let Some(body) = physics.body_of(vehicle)
        && let Some((position, rotation)) = physics.body_pose(body)
        && let Some((mut linear, mut angular)) = physics.body_velocity(body)
    {
        // A client steps one that sleeps here.
        if let Some(parked) = velocity_on_waking(world, vehicle) {
            (linear, angular) = (parked.linear, parked.angular);
        }
        return Some(ChassisKinematics {
            position,
            rotation,
            linear,
            angular,
            body: Some(body),
        });
    }
    let at = world.get::<WorldTransform>(vehicle)?;
    let velocity = world.get::<Velocity>(vehicle).copied().unwrap_or_default();
    Some(ChassisKinematics {
        position: at.position,
        rotation: at.rotation,
        linear: velocity.linear,
        angular: velocity.angular,
        body: None,
    })
}

/// Puts a vehicle's body where `chassis` says, awake.
fn place(world: &mut World, vehicle: Entity, chassis: &ChassisKinematics) {
    let Some(physics) = world.resource_mut::<PhysicsWorld>() else {
        return;
    };
    let Some(body) = physics.body_of(vehicle) else {
        return;
    };
    let placed = physics
        .teleport_body(body, chassis.position, chassis.rotation)
        .and_then(|()| physics.set_velocity(body, chassis.linear, chassis.angular))
        .and_then(|()| physics.wake_up(body));
    if let Err(err) = placed {
        tracing::warn!("gameplay_net: could not place a vehicle: {err}");
    }
}

fn set<T: Component + PartialEq>(world: &mut World, entity: Entity, value: T) {
    match world.get::<T>(entity) {
        Some(had) if *had == value => {}
        Some(_) => {
            if let Some(slot) = world.get_mut::<T>(entity) {
                *slot = value;
            }
        }
        None => {
            let _ = world.insert(entity, value);
        }
    }
}

/// [`set`] for a component that is replaced whole.
fn put<T: Component + PartialEq>(world: &mut World, entity: Entity, value: T) {
    if world.get::<T>(entity) != Some(&value) {
        let _ = world.insert(entity, value);
    }
}

fn networked(world: &mut World) -> Vec<Entity> {
    let mut out: Vec<Entity> = world
        .query_filtered::<Entity, (With<NetVehicle>, With<Vehicle>)>()
        .iter(world)
        .collect();
    out.sort_unstable_by_key(|e| e.to_bits());
    out
}

/// Where the driver of a vehicle sees from: its seat's camera, looking ahead.
pub(crate) fn view_of(world: &World, vehicle: Entity) -> Option<ViewPoint> {
    let at = world.get::<WorldTransform>(vehicle)?;
    let model = model_of(world, vehicle);
    let seat = model.as_ref().and_then(|model| {
        let seats = &model.desc().seats;
        seats.iter().find(|seat| seat.role == SeatRole::Driver)
    });
    let eye = seat.map_or(Vec3::ZERO, |seat| {
        let ([x, y, z], [cx, cy, cz]) = (seat.position, seat.camera_offset);
        Vec3::new(x + cx, y + cy, z + cz)
    });
    Some(ViewPoint {
        position: at.position.offset(at.rotation.rotate(eye)),
        direction: at.rotation.rotate(-Vec3::Z),
    })
}

// The server.

/// Whether a player drives it.
fn is_driven(world: &World, vehicle: Entity) -> bool {
    world.get::<Owner>(vehicle).is_some() || world.get::<HostOwned>(vehicle).is_some()
}

/// The server's `gameplay_net.hand_over_vehicles`, and what each vehicle is stepped with: what is
/// sent, wetness and all, and not what it was rounded from.
fn hand_over(world: &mut World) {
    let settings = world.resource::<VehicleSettings>().copied();
    for e in networked(world) {
        // Read in every pass: a mark that stayed would keep the input of some later driver.
        let parked = ride::taken_back(world, e);
        if let Some(settings) = &settings {
            let rules = VehicleRules::of(settings);
            let over = world
                .get::<VehicleInput>(e)
                .and_then(|input| input.assists_override);
            let sent = NetVehicleRules::capture(&rules, over);
            put(world, e, sent);
            if let Some(rules) = sent.load() {
                put(world, e, rules);
            }
        }
        let driven = is_driven(world, e);
        let had = world.get::<InHand>(e).copied();
        if driven && had.is_none() {
            let Some(is) = world.get::<Vehicle>(e).copied() else {
                continue;
            };
            let lod = world.get::<VehicleLod>(e).copied();
            let _ = world.remove::<VehicleLod>(e);
            let before = InHand {
                fidelity: is.fidelity,
                lod,
            };
            let _ = world.insert(e, before);
        }
        if driven {
            if let Some(is) = world.get_mut::<Vehicle>(e)
                && is.fidelity != Fidelity::Full
            {
                is.fidelity = Fidelity::Full;
            }
            continue;
        }
        let Some(before) = had else {
            continue;
        };
        let _ = world.remove::<InHand>(e);
        // Nobody is at the wheel: it rolls out, unless its driver got out and left it otherwise.
        if !parked && let Some(input) = world.get_mut::<VehicleInput>(e) {
            *input = VehicleInput {
                assists_override: input.assists_override,
                ..VehicleInput::default()
            };
        }
        match before.lod {
            // Its distance decides.
            Some(lod) => {
                let _ = world.insert(e, lod);
            }
            None => {
                if let Some(is) = world.get_mut::<Vehicle>(e) {
                    is.fidelity = before.fidelity;
                }
            }
        }
    }
}

type DrivenQuery = QueryState<Entity, (With<Predicted>, With<NetVehicle>)>;

/// The server's half of [`VEHICLE_STEP`].
#[derive(Default)]
struct Driven {
    query: Option<DrivenQuery>,
    vehicles: Vec<Entity>,
}

impl Driven {
    fn drive(&mut self, world: &mut World, cx: &PredictionContext<'_>, intent: &NetVehicleIntent) {
        at_tick(world, cx.tick);
        let query = self.query.get_or_insert_with(|| world.query_filtered());
        self.vehicles.clear();
        self.vehicles.extend(query.iter(world));
        for &e in &self.vehicles {
            let asked = intent.read_for(world, e, cx.input(world, e));
            if let Some(input) = world.get_mut::<VehicleInput>(e) {
                // Which assists a vehicle has is the server's game's to say.
                *input = VehicleInput {
                    assists_override: input.assists_override,
                    ..asked
                };
            }
        }
    }
}

/// The server's `gameplay_net.publish_vehicles`, in its `runs`th run.
fn publish(world: &mut World, scratch: &mut Vec<u8>, runs: u32) {
    let vehicles = networked(world);
    publish_all(world, &vehicles, scratch, runs, false);
}

/// Writes the mirrors of `vehicles`; what is shown of them in its own ticks, or now with
/// `shown_now`.
pub(crate) fn publish_all(
    world: &mut World,
    vehicles: &[Entity],
    scratch: &mut Vec<u8>,
    runs: u32,
    shown_now: bool,
) {
    let dt = world
        .resource::<PhysicsWorld>()
        .map_or(0.0, |physics| physics.desc().tick_dt());
    let shown_every = ((1.0 / (dt * SHOWN_HZ)).round() as u32).max(1);
    let mut out_of_reach = 0;
    for &e in vehicles {
        let (Some(chassis), Some(is)) = (chassis_of(world, e), world.get::<Vehicle>(e).copied())
        else {
            continue;
        };
        if let Some(agreement) = agreement(world, is.model) {
            put(world, e, NetVehicleModel::new(is.model, agreement));
        }
        let p = chassis.position.0;
        if [p.x, p.y, p.z].iter().any(|x| x.abs() > REACH_M) {
            out_of_reach += 1;
        }
        set(world, e, mirror(&chassis));
        let Some(model) = model_of(world, e) else {
            continue;
        };
        if let Some(damage) = world.get::<VehicleDamage>(e).copied() {
            set(world, e, NetVehicleDamage::capture(&damage, scratch));
        }
        let input = world
            .get::<VehicleInput>(e)
            .copied()
            .unwrap_or_default()
            .sanitised();
        let wheels = world.get::<Wheels>(e).copied();
        if let Some(wheels) = wheels.filter(|_| is_driven(world, e)) {
            let state = VehicleNetState::pack(&model, &chassis, dt, &wheels);
            set(world, e, NetVehicleWheels::capture(&state, scratch));
        }
        // Each in its own ticks, so that they are not all sent in the same.
        if !shown_now && !runs.wrapping_add(e.index()).is_multiple_of(shown_every) {
            continue;
        }
        // One on a path rolls along and has no engine to hear.
        let shown = wheels.map_or_else(VehicleShown::default, |wheels| {
            VehicleShown::of(&model, &wheels, input.throttle, input.brake)
        });
        let shown = NetVehicleShown::capture(&shown, model.desc().wheel_count());
        set(world, e, shown);
    }
    if out_of_reach > 0 {
        let first = world
            .resource::<NetVehicleStats>()
            .is_some_and(|stats| stats.out_of_reach == 0);
        if first {
            tracing::warn!(
                "gameplay_net: {out_of_reach} vehicles are further than {REACH_M} m from the \
                 origin; others see them at that edge"
            );
        }
        count(world, |stats| stats.out_of_reach += out_of_reach);
    }
}

fn mirror(chassis: &ChassisKinematics) -> NetVehicle {
    NetVehicle::capture(
        chassis.position,
        chassis.rotation,
        chassis.linear,
        chassis.angular,
    )
}

// The client that drives.

/// All that a predicted vehicle's next step reads beside its input.
#[derive(Clone, Copy, PartialEq)]
struct Exact {
    chassis: ChassisKinematics,
    wheels: Wheels,
    wheels_mirror: Option<NetVehicleWheels>,
    damage_mirror: Option<NetVehicleDamage>,
}

/// A vehicle that this client predicts.
struct Kept {
    /// The first tick predicted.
    from: u64,
    /// What that tick started from: a tick before it has nothing of this vehicle in the history.
    start: Exact,
    /// The mirrors are off the entity: a tick before `from` is simulated again.
    hidden: bool,
    model: VehicleModel,
    /// What each tick left, by its number.
    after: Vec<Option<(u64, Exact)>>,
}

type Drivable = QueryState<Entity, (With<Predicted>, With<Vehicle>, With<Ready>)>;
type Carriers = QueryState<(Entity, &'static RigidBody, &'static Velocity), Without<Predicted>>;

/// The client's half of [`VEHICLE_STEP`], and [`VEHICLE_STORE`].
#[derive(Default)]
struct Driver {
    vehicles: Option<Drivable>,
    carriers: Option<Carriers>,
    kept: BTreeMap<u64, Kept>,
    stepper: VehicleStepper,
    ground: Vec<CarriedGround>,
    /// This tick's vehicles, and those of them that are stepped.
    mine: Vec<Entity>,
    stepped: Vec<Entity>,
    scratch: Vec<u8>,
    /// The newest tick predicted for the first time.
    newest: Option<u64>,
}

impl Driver {
    fn step(&mut self, world: &mut World, cx: &PredictionContext<'_>, intent: &NetVehicleIntent) {
        at_tick(world, cx.tick);
        let vehicles = self.vehicles.get_or_insert_with(|| world.query_filtered());
        self.mine.clear();
        self.mine.extend(vehicles.iter(world));
        self.mine.sort_unstable_by_key(|e| e.to_bits());
        let mine = &self.mine;
        self.kept
            .retain(|bits, _| mine.binary_search_by_key(bits, |e| e.to_bits()).is_ok());
        if cx.first_time_predicted {
            if self.newest.is_none_or(|newest| newest + 1 != cx.tick) {
                // Netcode's history starts anew, and nothing before this tick is run again.
                self.kept.clear();
            }
            self.newest = Some(cx.tick);
        }
        self.stepped.clear();
        for index in 0..self.mine.len() {
            let e = self.mine[index];
            if self.load(world, e, cx) {
                let over = world
                    .get::<NetVehicleRules>(e)
                    .and_then(NetVehicleRules::assists_override);
                let input = VehicleInput {
                    assists_override: over,
                    ..intent.read_for(world, e, cx.input(world, e))
                };
                set(world, e, input);
                self.stepped.push(e);
            }
        }
        if self.stepped.is_empty() {
            return;
        }
        self.carried(world);
        self.stepper.step(world, &self.stepped, &self.ground);
    }

    /// Puts a vehicle as it was before this tick; false for one that does not run in it.
    fn load(&mut self, world: &mut World, e: Entity, cx: &PredictionContext<'_>) -> bool {
        let Some(model) = model_of(world, e) else {
            return false;
        };
        // A server state went in at the end of the tick before.
        let corrected = !cx.first_time_predicted
            && world.get::<ServerStateTick>(e).is_some_and(|state| {
                state.outcome == ServerStateOutcome::Corrected && state.tick + 1 == cx.tick
            });
        let Some(kept) = self.kept.get_mut(&e.to_bits()) else {
            return self.begin(world, e, model, cx.tick);
        };
        if cx.tick <= kept.from && corrected {
            // The server's state is from before this client had the vehicle, and better than the
            // one it started from.
            kept.hidden = false;
            kept.from = cx.tick;
            let Some(chassis) = world.get::<NetVehicle>(e).map(NetVehicle::chassis) else {
                return false;
            };
            place(world, e, &chassis);
            return match exact(world, e, &model, &chassis) {
                Ok(start) => {
                    kept.start = start;
                    apply(world, e, &model, &start)
                }
                Err(err) => refuse(world, e, &err),
            };
        }
        if cx.tick < kept.from {
            if !kept.hidden {
                kept.hidden = true;
                let _ = world.remove::<NetVehicle>(e);
                let _ = world.remove::<NetVehicleWheels>(e);
                let _ = world.remove::<NetVehicleDamage>(e);
            }
            if let Some(physics) = world.resource_mut::<PhysicsWorld>()
                && let Some(body) = physics.body_of(e)
            {
                physics.hold_body(body);
            }
            return false;
        }
        if cx.tick == kept.from {
            kept.hidden = false;
            let start = kept.start;
            place(world, e, &start.chassis);
            return apply(world, e, &model, &start);
        }
        let Some(chassis) = chassis_of(world, e) else {
            return false;
        };
        let before = kept.after[(cx.tick - 1) as usize % KEPT_TICKS]
            .filter(|(tick, _)| *tick + 1 == cx.tick)
            .map(|(_, exact)| exact);
        if let Some(before) = before
            && Arc::ptr_eq(kept.model.desc(), model.desc())
            && before.chassis == chassis
            && before.wheels_mirror == world.get::<NetVehicleWheels>(e).copied()
            && before.damage_mirror == world.get::<NetVehicleDamage>(e).copied()
        {
            return apply(world, e, &model, &before);
        }
        kept.model = model.clone();
        count(world, |stats| stats.unpacked += 1);
        match exact(world, e, &model, &chassis) {
            Ok(exact) => apply(world, e, &model, &exact),
            Err(err) => refuse(world, e, &err),
        }
    }

    /// The first tick predicted of a vehicle: from where it will be by the server's newest word of
    /// it, rolling along.
    fn begin(&mut self, world: &mut World, e: Entity, model: VehicleModel, tick: u64) -> bool {
        let Some(newest) = world.get::<NetVehicle>(e).copied() else {
            return false;
        };
        let led = world
            .get::<InterpolationBuffer<NetVehicle>>(e)
            .and_then(|states| states.sample(tick.saturating_sub(1) as f64, PROXY_LEAD_CAP_S))
            .map(|state| *state.value());
        let chassis = led.unwrap_or(newest).chassis();
        set(world, e, ExternalVehicle::Stepped);
        let _ = world.insert(e, *model.rigid_body());
        let at = WorldTransform {
            position: chassis.position,
            rotation: chassis.rotation,
        };
        set(world, e, at);
        let velocity = Velocity {
            linear: chassis.linear,
            angular: chassis.angular,
        };
        set(world, e, velocity);
        let Some(body) = sync_in_entity(world, e) else {
            return false;
        };
        place(world, e, &chassis);
        let chassis = ChassisKinematics {
            body: Some(body),
            ..chassis
        };
        let mut start = match exact(world, e, &model, &chassis) {
            Ok(start) => start,
            Err(err) => return refuse(world, e, &err),
        };
        // Whoever drove it before had the state of its wheels; this client's is old, if it has one.
        if led.is_some() || start.wheels_mirror.is_none() {
            start.wheels = rolling_wheels(world, e, &chassis);
        }
        count(world, |stats| stats.started += 1);
        let kept = Kept {
            from: tick,
            start,
            hidden: false,
            model: model.clone(),
            after: vec![None; KEPT_TICKS],
        };
        self.kept.insert(e.to_bits(), kept);
        apply(world, e, &model, &start)
    }

    /// Lists the bodies that something else moves, where they are and how fast they go.
    fn carried(&mut self, world: &mut World) {
        let carriers = self.carriers.get_or_insert_with(|| world.query_filtered());
        self.ground.clear();
        let Some(physics) = world.resource::<PhysicsWorld>() else {
            return;
        };
        for (e, rigid, velocity) in carriers.iter(world) {
            if rigid.kind != BodyKind::Kinematic {
                continue;
            }
            let Some(body) = physics.body_of(e) else {
                continue;
            };
            let Some((position, rotation)) = physics.body_pose(body) else {
                continue;
            };
            // A vehicle's velocity is its centre of mass's.
            let (com, linear, angular) = match world.get::<NetVehicle>(e) {
                Some(vehicle) => {
                    let models = world.resource::<VehicleModels>();
                    let model = world.get::<Vehicle>(e).and_then(|is| models?.get(is.model));
                    let com = model.map_or([0.0; 3], |m| m.desc().chassis.com_offset);
                    (com, vehicle.linear(), vehicle.angular())
                }
                None => ([0.0; 3], velocity.linear, velocity.angular),
            };
            let com = rotation.rotate(Vec3::new(com[0], com[1], com[2]));
            self.ground.push(CarriedGround {
                body,
                linear,
                angular,
                centre: position.offset(com),
            });
        }
        self.ground.sort_unstable_by_key(|ground| ground.body);
    }

    fn store(&mut self, world: &mut World, tick: u64) {
        let dt = world
            .resource::<PhysicsWorld>()
            .map_or(0.0, |physics| physics.desc().tick_dt());
        for &e in &self.stepped {
            let (Some(chassis), Some(wheels)) =
                (chassis_of(world, e), world.get::<Wheels>(e).copied())
            else {
                continue;
            };
            let Some(kept) = self.kept.get_mut(&e.to_bits()) else {
                continue;
            };
            let state = VehicleNetState::pack(&kept.model, &chassis, dt, &wheels);
            let wheels_mirror = NetVehicleWheels::capture(&state, &mut self.scratch);
            let damage_mirror = world
                .get::<VehicleDamage>(e)
                .map(|damage| NetVehicleDamage::capture(damage, &mut self.scratch));
            // All are there from the first tick on: a mirror that netcode's history lacks counts as
            // one that agrees.
            set(world, e, mirror(&chassis));
            set(world, e, wheels_mirror);
            if let Some(mirror) = damage_mirror {
                set(world, e, mirror);
            }
            let exact = Exact {
                chassis,
                wheels,
                wheels_mirror: Some(wheels_mirror),
                damage_mirror,
            };
            kept.after[tick as usize % KEPT_TICKS] = Some((tick, exact));
        }
        self.stepped.clear();
    }
}

/// The state that the entity's mirrors say.
fn exact(
    world: &World,
    e: Entity,
    model: &VehicleModel,
    chassis: &ChassisKinematics,
) -> Result<Exact, VehicleError> {
    let dt = world
        .resource::<PhysicsWorld>()
        .map_or(0.0, |physics| physics.desc().tick_dt());
    let wheels_mirror = world.get::<NetVehicleWheels>(e).copied();
    let wheels = match &wheels_mirror {
        Some(mirror) => mirror.load()?.unpack(model, chassis, dt)?,
        None => rolling_wheels(world, e, chassis),
    };
    Ok(Exact {
        chassis: *chassis,
        wheels,
        wheels_mirror,
        damage_mirror: world.get::<NetVehicleDamage>(e).copied(),
    })
}

/// Gives a vehicle its wheels and its damage. Its body is the caller's.
fn apply(world: &mut World, e: Entity, model: &VehicleModel, from: &Exact) -> bool {
    if world.get::<NetVehicle>(e).is_none() {
        let _ = world.insert(e, mirror(&from.chassis));
    }
    if let Some(damage) = &from.damage_mirror {
        put_back(world, e, *damage);
        match damage.load(model) {
            Ok(damage) => set(world, e, damage),
            Err(err) => return refuse(world, e, &err),
        }
    }
    if let Some(wheels) = &from.wheels_mirror {
        put_back(world, e, *wheels);
    }
    set(world, e, from.wheels);
    true
}

/// A mirror that was off the entity.
fn put_back<T: Component>(world: &mut World, e: Entity, mirror: T) {
    if world.get::<T>(e).is_none() {
        let _ = world.insert(e, mirror);
    }
}

/// The server's bytes say nothing to this client: it sees the vehicle as others do from now on.
fn refuse(world: &mut World, e: Entity, err: &VehicleError) -> bool {
    tracing::warn!("gameplay_net: a vehicle's state was refused, so it is not predicted: {err}");
    if let Some(model) = world.get::<NetVehicleModel>(e).copied() {
        let _ = world.insert(e, Refused(model));
    }
    let _ = world.remove::<Ready>(e);
    count(world, |stats| stats.refused += 1);
    false
}

// The others.

/// The client's `gameplay_net.follow_vehicles`.
fn follow(world: &mut World) {
    let mut vehicles: Vec<Entity> = world
        .query_filtered::<Entity, (With<NetVehicle>, With<NetVehicleModel>)>()
        .iter(world)
        .collect();
    vehicles.sort_unstable_by_key(|e| e.to_bits());
    for e in vehicles {
        let (Some(state), Some(sent)) = (
            world.get::<NetVehicle>(e).copied(),
            world.get::<NetVehicleModel>(e).copied(),
        ) else {
            continue;
        };
        let is = Vehicle {
            model: sent.model(),
            fidelity: Fidelity::Full,
        };
        put(world, e, is);
        if world.get::<VehicleInput>(e).is_none() {
            let _ = world.insert(e, VehicleInput::default());
        }
        if world.get::<Predicted>(e).is_none() {
            set(world, e, ExternalVehicle::Followed);
            let at = WorldTransform {
                position: state.position(),
                rotation: state.rotation(),
            };
            set(world, e, at);
            let velocity = Velocity {
                linear: state.linear(),
                angular: state.angular(),
            };
            set(world, e, velocity);
            crate::plugin::snap_teleported(world, e);
        }
        let ready = agrees(world, e, sent);
        if ready != world.get::<Ready>(e).is_some() {
            if ready {
                let _ = world.insert(e, Ready);
            } else {
                let _ = world.remove::<Ready>(e);
            }
        }
        hear(world, e);
    }
}

/// Whether this client can simulate the vehicle as the server does.
fn agrees(world: &mut World, e: Entity, sent: NetVehicleModel) -> bool {
    let rules = world
        .get::<NetVehicleRules>(e)
        .and_then(NetVehicleRules::load);
    if let Some(rules) = rules {
        put(world, e, rules);
    }
    // One that is not loaded yet is no other model.
    let Some(agreement) = agreement(world, sent.model()) else {
        return false;
    };
    if agreement != sent.agreement() {
        if world.get::<Mismatched>(e) != Some(&Mismatched(sent)) {
            tracing::warn!(
                "gameplay_net: vehicle model {:?}, its surfaces or the physics materials are not \
                 the server's, so the vehicle is not predicted",
                sent.model()
            );
            let _ = world.insert(e, Mismatched(sent));
            count(world, |stats| stats.model_mismatches += 1);
        }
        return false;
    }
    let has_body = world
        .resource::<PhysicsWorld>()
        .is_some_and(|physics| physics.body_of(e).is_some());
    rules.is_some() && has_body && world.get::<Refused>(e) != Some(&Refused(sent))
}

/// Tells the game what the server's damage says happened to a vehicle.
fn hear(world: &mut World, e: Entity) {
    let Some(model) = model_of(world, e) else {
        return;
    };
    if world.get::<Predicted>(e).is_none()
        && let Some(sent) = world.get::<NetVehicleDamage>(e).copied()
    {
        match sent.load(&model) {
            Ok(damage) => set(world, e, damage),
            // Of a model this client does not have: it is shown whole.
            Err(_) => return,
        }
    }
    let Some(now) = world.get::<VehicleDamage>(e).copied() else {
        return;
    };
    let before = world.get::<Heard>(e).map(|heard| heard.0);
    if before == Some(now) {
        return;
    }
    let _ = world.insert(e, Heard(now));
    // As it was when it came into sight.
    let Some(before) = before else {
        return;
    };
    let desc = model.desc();
    let (had, has) = (
        DamageEffects::of(desc, &before),
        DamageEffects::of(desc, &now),
    );
    for wheel in 0..desc.wheel_count() {
        if has.is_burst(wheel) && !had.is_burst(wheel) {
            world.send_event(VehicleEvent::TyreBurst {
                vehicle: e,
                wheel: wheel as u8,
            });
        }
    }
    if now.phase() != before.phase() {
        match now.phase() {
            DamagePhase::Whole => {}
            DamagePhase::Burning => world.send_event(VehicleEvent::CaughtFire { vehicle: e }),
            DamagePhase::Exploded => world.send_event(VehicleEvent::Destroyed { vehicle: e }),
        }
    }
}

/// The client's `gameplay_net.show_vehicles`.
fn show(world: &mut World) {
    let others: Vec<Entity> = world
        .query_filtered::<Entity, (
            With<NetVehicleShown>,
            With<VehicleTelemetry>,
            Without<Predicted>,
        )>()
        .iter(world)
        .collect();
    let far_m = world
        .resource::<VehicleSettings>()
        .map_or(f32::INFINITY, |settings| settings.full_lod_distance_m);
    for e in others {
        let (Some(state), Some(at)) = (
            world.get::<NetVehicle>(e),
            euc_physics::drawn_transform(world, e),
        ) else {
            continue;
        };
        let Some(shown) = drawn_or::<NetVehicleShown>(world, e).map(NetVehicleShown::load) else {
            continue;
        };
        let velocity = Velocity {
            linear: state.linear(),
            angular: state.angular(),
        };
        let far = is_far(world, at.position, far_m);
        if let Some(seen) = show_vehicle(world, e, &at, &velocity, &shown, far)
            && let Some(telemetry) = world.get_mut::<VehicleTelemetry>(e)
        {
            *telemetry = seen;
        }
    }
}

/// Further from all that look than vehicles are Full to. With nobody who says where they look from,
/// all are near.
fn is_far(world: &World, at: WorldPos, far_m: f32) -> bool {
    world.resource::<VehicleFocus>().is_some_and(|focus| {
        !focus.0.is_empty()
            && focus
                .0
                .iter()
                .all(|from| at.relative_to(*from).length() > far_m)
    })
}
