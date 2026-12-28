//! Recording a game that has no network (GAME-79), for `euc_gameplay_replay`'s viewer.
//!
//! `euc_replication`'s [`ReplicationRecorder`](euc_replication::ReplicationRecorder) writes what is
//! registered with replication. Here the pawns and vehicles that the game names get the mirrors that
//! a server's have, and [`SESSION_RECORD`] copies the game's own state into them, after the tick has
//! moved everything and while a file is written. It reads the game and writes components that no
//! system of the game reads: no pawn is stepped by anything else, no seat is anybody's but the
//! game's, and no system is added to or taken from it.
//!
//! What is left out is what only prediction needs (a pawn's own motion, a vehicle's exact wheels and
//! rules), and weapons and shots.

use euc_ecs::{Component, Entity, QueryState, Resource, ScheduleLabel, SystemDesc, With, World};
use euc_gameplay::{AimStance, CharacterMovement, MovementParams, GAMEPLAY_ACCESS};
use euc_math::WorldPos;
use euc_netcode::NetTeleport;
use euc_physics::{
    PhysicsWorld, PreviousTransform, WorldTransform, PHYSICS_ACCESS, SYNC_OUT, TRANSFORM_ACCESS,
};
use euc_replication::{
    NetClass, NetReplicate, Recording, RegistryError, ReplicationRegistryBuilder,
};
use euc_vehicles::Vehicle;

use crate::vehicle::{publish_all, put_mirrors, NetVehicleStats};
use crate::{
    GameplayNetPlugin, NetAimStance, NetCarried, NetMovementParams, NetPawn, NetPawnParams,
    NetPawnRig, NetSeat, NetVehicle, NetVehicleDamage, NetVehicleModel, NetVehiclePlugin,
    NetVehicleShown,
};

/// The world system after the tick's damage, seats and respawns that writes what is recorded of the
/// pawns and vehicles.
pub const SESSION_RECORD: &str = "gameplay_net.session_record";

/// `euc_narrative`'s system that follows the racers and puts out who breaks a rule. It declares that
/// it writes places, so it needs an order against [`SESSION_RECORD`]. This crate does not depend on
/// that one; `every_kind_of_world_builds_its_schedule` fails when the name changes.
const RACE_FOLLOW: &str = "race.follow";

/// How far from the origin a pawn on foot is recorded where it is.
const PAWN_REACH_M: f64 = 1024.0;
/// What moved further in a tick than this and twice what its speed takes it was put there.
const JUMP_M: f32 = 2.0;

/// Why [`SessionRecordPlugin::install`] refuses a world.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum SessionRecordError {
    /// It has [`GameplayNetPlugin`]. Its server records by itself:
    /// `ReplicationServer::start_replay`.
    Networked,
    AlreadyInstalled,
}

impl std::fmt::Display for SessionRecordError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Networked => {
                "the world is networked: record it with its server's `ReplicationServer::start_replay`"
            }
            Self::AlreadyInstalled => "the world already has a `SessionRecordPlugin`",
        })
    }
}

impl std::error::Error for SessionRecordError {}

struct Installed;

impl Resource for Installed {}

/// Lets a game without a network be recorded. It changes nothing that the game reads.
#[derive(Clone, Copy, Debug, Default)]
pub struct SessionRecordPlugin;

impl SessionRecordPlugin {
    /// The same registration as a networked game's, vehicles included, for the game's world and for
    /// the one that the file is watched in. A game adds its classes and its own components after it,
    /// alike in both.
    pub fn register_replication(
        builder: &mut ReplicationRegistryBuilder,
    ) -> Result<(), RegistryError> {
        GameplayNetPlugin::register_replication(builder)?;
        NetVehiclePlugin::register_replication(builder)
    }

    /// Adds [`SESSION_RECORD`]. Install it after `euc_physics::PhysicsPlugin`, and after
    /// `euc_gameplay::GameplayPlugin` and `euc_vehicles::VehiclesPlugin` where the game has them.
    pub fn install(&self, world: &mut World) -> Result<(), SessionRecordError> {
        if world.resource::<NetPawnParams>().is_some() {
            return Err(SessionRecordError::Networked);
        }
        if world.resource::<Installed>().is_some() {
            return Err(SessionRecordError::AlreadyInstalled);
        }
        world.insert_resource(Installed);
        world.insert_resource(NetVehicleStats::default());
        let desc = SystemDesc {
            name: SESSION_RECORD,
            reads: &[PHYSICS_ACCESS, TRANSFORM_ACCESS, GAMEPLAY_ACCESS],
            writes: &[],
        };
        let mut recorded = Recorded::default();
        world.add_system_after(SYNC_OUT, desc, move |world| recorded.run(world));
        // Its place in the one order of the tick after the step (ECS-12e), as `RECORD_MOTION` has it
        // on a server; names a world lacks are skipped.
        world.chain(
            ScheduleLabel::Tick,
            &[
                SYNC_OUT,
                euc_vehicles::TELEMETRY,
                euc_vehicles::DAMAGE,
                euc_gameplay_weapons::WEAPONS,
                euc_gameplay::EFFECTS,
                euc_gameplay::DAMAGE,
                euc_gameplay::INTERACTION,
                euc_gameplay::CHECKPOINTS,
                euc_gameplay::RESPAWN,
                RACE_FOLLOW,
                SESSION_RECORD,
                euc_gameplay_weapons::WEAPON_LOUDNESS,
                euc_gameplay::LOUDNESS,
                euc_gameplay::CAMERA_SHAKE,
                euc_gameplay::CAMERA,
            ],
        );
        // Mounts, sockets and motion matching write places after it.
        world.chain(
            ScheduleLabel::Tick,
            &[SESSION_RECORD, euc_animation::EVALUATE],
        );
        Ok(())
    }
}

/// From now on `pawn` is in what is recorded, as one of `class`. `None` for an entity that is no
/// pawn with a place.
pub fn record_pawn(world: &mut World, pawn: Entity, class: NetClass) -> Option<()> {
    let m = world.get::<CharacterMovement>(pawn)?.clone();
    let feet = world.get::<WorldTransform>(pawn)?.position;
    world.insert(pawn, NetPawn::capture(&m, feet)).ok()?;
    world.insert(pawn, NetTeleport::default()).ok()?;
    world.insert(pawn, NetSeat::default()).ok()?;
    follow_pawn(world, pawn);
    let replicate = NetReplicate {
        class,
        template: None,
    };
    world.insert(pawn, replicate).ok()
}

/// From now on `vehicle` is in what is recorded, as one of `class`. `None` for an entity that is no
/// vehicle with a place.
pub fn record_vehicle(world: &mut World, vehicle: Entity, class: NetClass) -> Option<()> {
    put_mirrors(world, vehicle)?;
    let replicate = NetReplicate {
        class,
        template: None,
    };
    world.insert(vehicle, replicate).ok()
}

/// Takes a pawn or a vehicle out of what is recorded. In the file it is gone from here on. One that
/// is despawned needs no call.
pub fn stop_recording(world: &mut World, entity: Entity) {
    if world.get::<NetPawn>(entity).is_none() && world.get::<NetVehicle>(entity).is_none() {
        return;
    }
    let _ = world.remove::<NetReplicate>(entity);
    let _ = world.remove::<NetPawn>(entity);
    let _ = world.remove::<NetPawnRig>(entity);
    let _ = world.remove::<NetAimStance>(entity);
    let _ = world.remove::<NetMovementParams>(entity);
    let _ = world.remove::<NetCarried>(entity);
    let _ = world.remove::<NetSeat>(entity);
    let _ = world.remove::<NetVehicle>(entity);
    let _ = world.remove::<NetVehicleShown>(entity);
    let _ = world.remove::<NetVehicleDamage>(entity);
    let _ = world.remove::<NetVehicleModel>(entity);
    let _ = world.remove::<NetTeleport>(entity);
    let _ = world.remove::<LastTick>(entity);
}

/// Where a recorded entity was in the last recorded tick.
#[derive(Clone, Copy, Debug)]
struct LastTick {
    tick: u64,
    at: WorldPos,
    speed_mps: f32,
    snaps: Option<u32>,
}

impl Component for LastTick {}

/// Whether something put `e` where it is, since the last recorded tick.
fn jumped(world: &mut World, e: Entity, tick: u64, speed_mps: f32, dt: f32) -> bool {
    let Some(at) = world.get::<WorldTransform>(e).map(|t| t.position) else {
        return false;
    };
    let now = LastTick {
        tick,
        at,
        speed_mps,
        snaps: world.get::<PreviousTransform>(e).map(|p| p.snaps),
    };
    let was = world.get::<LastTick>(e).copied();
    let _ = world.insert(e, now);
    let Some(was) = was.filter(|was| was.tick + 1 == tick) else {
        return false;
    };
    let snapped = was.snaps.is_some() && now.snaps.is_some() && was.snaps != now.snaps;
    let most = JUMP_M + 2.0 * was.speed_mps.max(speed_mps) * dt;
    snapped || at.relative_to(was.at).length() > most
}

fn stamp(world: &mut World, e: Entity, tick: u64) {
    let stamp = world.get::<NetTeleport>(e).copied().unwrap_or_default();
    let _ = world.insert(e, stamp.bumped(tick));
}

fn put<T: Component + PartialEq>(world: &mut World, e: Entity, value: T) {
    if world.get::<T>(e) != Some(&value) {
        let _ = world.insert(e, value);
    }
}

/// Writes a pawn's mirrors from its gameplay components. The place of one in a vehicle is its
/// seat's, and stands still.
fn follow_pawn(world: &mut World, pawn: Entity) {
    crate::plugin::publish_rig(world, pawn);
    let known = world
        .get::<NetMovementParams>(pawn)
        .map(NetMovementParams::load);
    let own = world.get::<MovementParams>(pawn);
    if known.as_ref() != own || known.is_none() {
        let net = NetMovementParams::capture(&own.cloned().unwrap_or_default());
        put(world, pawn, net);
    }
    if crate::ride::is_seated(world, pawn) {
        return;
    }
    let (Some(m), Some(at)) = (
        world.get::<CharacterMovement>(pawn),
        world.get::<WorldTransform>(pawn),
    ) else {
        return;
    };
    let (net, carried) = (NetPawn::capture(m, at.position), m.carried);
    put(world, pawn, net);
    let stance = world.get::<AimStance>(pawn).copied().unwrap_or_default();
    put(world, pawn, NetAimStance::capture(&stance));
    crate::plugin::publish_carried(world, pawn, carried);
}

type RecordedVehicle = (With<NetVehicle>, With<Vehicle>);

/// [`SESSION_RECORD`], with its queries and lists kept between ticks.
#[derive(Default)]
struct Recorded {
    pawns: Option<QueryState<Entity, With<NetPawn>>>,
    vehicles: Option<QueryState<Entity, RecordedVehicle>>,
    list: Vec<Entity>,
    scratch: Vec<u8>,
    last: Option<u64>,
    warned: bool,
}

impl Recorded {
    fn run(&mut self, world: &mut World) {
        let Some(&Recording(Some(tick))) = world.resource::<Recording>() else {
            return;
        };
        let first = self.last.is_none_or(|last| last + 1 != tick);
        self.last = Some(tick);
        let dt = world
            .resource::<PhysicsWorld>()
            .map_or(0.0, |physics| physics.desc().tick_dt());

        let vehicles = self.vehicles.get_or_insert_with(|| QueryState::new(world));
        self.list.clear();
        self.list.extend(vehicles.iter(world));
        self.list.sort_unstable_by_key(|e| e.to_bits());
        publish_all(world, &self.list, &mut self.scratch, tick as u32, first);
        for &e in &self.list {
            let speed = world
                .get::<NetVehicle>(e)
                .map_or(0.0, |v| v.linear().length());
            if jumped(world, e, tick, speed, dt) {
                stamp(world, e, tick);
            }
        }

        let pawns = self.pawns.get_or_insert_with(|| QueryState::new(world));
        self.list.clear();
        self.list.extend(pawns.iter(world));
        self.list.sort_unstable_by_key(|e| e.to_bits());
        for &e in &self.list {
            let got_out = crate::ride::record_seat(world, e);
            follow_pawn(world, e);
            let speed = world
                .get::<CharacterMovement>(e)
                .map_or(0.0, |m| m.velocity.length());
            let jumped = jumped(world, e, tick, speed, dt);
            if crate::ride::is_seated(world, e) {
                continue;
            }
            if got_out || jumped {
                stamp(world, e, tick);
            }
            let out = world.get::<WorldTransform>(e).is_some_and(|at| {
                let p = at.position.0;
                [p.x, p.y, p.z].iter().any(|x| x.abs() > PAWN_REACH_M)
            });
            if out && !self.warned {
                self.warned = true;
                tracing::warn!(
                    "gameplay_net: a pawn on foot is further than {PAWN_REACH_M} m from the origin; \
                     it is recorded at that edge"
                );
            }
        }
    }
}
