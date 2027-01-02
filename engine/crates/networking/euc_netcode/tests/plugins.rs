//! NETC-13: the kernel plugins. One server and two clients, each its own `App` with the
//! transport, replication and netcode plugins, stepped frame by frame over the loopback link.
//! Input goes through the real `input` channel and the server's jitter buffers, clock sync
//! steers each client's lead from the timing reports, and the world schedule (sync_in, step,
//! sync_out) runs from a `Tick` callback at order 0, as a game runs it.
//!
//! Each client owns a pawn: a dynamic body with no gravity, driven from the owner's input before
//! the step and read back after it into `PawnState` and the pawn's `WorldTransform`. On each
//! client the other pawn is a kinematic proxy the game moves to its newest server pose.

use std::sync::{Arc, Mutex};

use euc_ecs::{Component, Entity, Resource, With, World, WorldDesc};
use euc_input::{ActionEdge, InputFrame, InputSchema, SubTick};
use euc_kernel::{App, AppDesc, AppMode, FramePhase};
use euc_math::{DVec3, Quat, Vec3, WorldPos};
use euc_netcode::{
    drawn_or, hermite, netcode_channels, Drawn, InputRequest, Interpolated, InterpolatedPose,
    InterpolationBuffer, InterpolationClock, NetVisualOffset, NetcodeClient, NetcodeClientPlugin,
    NetcodeConfig, NetcodeServer, NetcodeServerPlugin, Predicted, PredictedComponent,
    PredictedPose, PredictedSpawn, Prediction, PredictionContext, ServerStateOutcome,
    ServerStateTick, SpawnKey, SpawnKeyCheck, VisualError, SERVER_AFTER, SERVER_BEFORE,
};
use euc_physics::{
    drawn_transform, BodyDesc, BodyHandle, BodyKind, Collider, ColliderDesc, NoTickInterpolation,
    PhysicsError, PhysicsMaterial, PhysicsMaterialId, PhysicsPlugin, PhysicsWorld,
    PhysicsWorldDesc, PreviousTransform, QueryFilter, Ray, RigidBody, ShapeRef, StepMode,
    TickAlpha, TickInterpolationPlugin, VisualOffset, WorldTransform, POSE_COLLIDERS, STEP,
    SYNC_IN, SYNC_OUT,
};
use euc_reflect::Reflect;
use euc_replication::{
    replication_channels, NetClass, NetClassDesc, NetReplicate, NetRole, Owner, RelevancyMode,
    Replicated, ReplicationClient, ReplicationConfig, ReplicationHost, ReplicationPlugin,
    ReplicationRegistry, ReplicationServer,
};
use euc_transport::{
    ChannelLayout, ClientId, ConnectToken, ConnectionId, Endpoint, EndpointDesc, IoBackend,
    JitterModel, Key, LinkModel, LoopbackNet, LossModel, NetClock, NetCodec, NetConditioner,
    NetInstant, Outage, TokenMinter, TokenParams, TransportEvents, TransportPlugin,
    USER_DATA_BYTES,
};

const PROTOCOL: u64 = 0x4555_435f_4e45_5443;
const START: NetInstant = NetInstant::from_secs(1_000);
const SERVER_PORT: u16 = 40_000;
const HZ: u32 = 60;
const DT: f64 = 1.0 / 60.0;
const SPEED: f32 = 4.0;

#[derive(Reflect, NetCodec, Replicated, PredictedComponent, Clone, Copy, Debug, PartialEq)]
#[replicated(stream = snapshot, condition = All, owner_exact)]
#[predicted(pose)]
struct PawnState {
    #[net(range = -512.0..=512.0, precision = 0.001)]
    #[predict(tolerance = 0.002)]
    x: f32,
    #[net(range = -512.0..=512.0, precision = 0.001)]
    #[predict(tolerance = 0.002)]
    z: f32,
    #[net(range = -64.0..=64.0, precision = 0.01)]
    #[predict(tolerance = 0.02)]
    vx: f32,
    #[net(range = -64.0..=64.0, precision = 0.01)]
    #[predict(tolerance = 0.02)]
    vz: f32,
}
impl Component for PawnState {}

impl PredictedPose for PawnState {
    fn pose_error(old: &Self, new: &Self) -> VisualError {
        VisualError {
            translation: Vec3::new(new.x - old.x, 0.0, new.z - old.z),
            rotation: Quat::IDENTITY,
        }
    }

    fn pose_body(&self) -> Option<euc_netcode::BodyPose> {
        Some(euc_netcode::BodyPose {
            position: pos(self),
            rotation: Quat::IDENTITY,
            linear: Vec3::new(self.vx, 0.0, self.vz),
            angular: Vec3::ZERO,
        })
    }
}

impl Interpolated for PawnState {
    fn interpolate(a: &Self, b: &Self, t: f32, dt_s: f32) -> Self {
        Self {
            x: hermite(a.x, a.vx, b.x, b.vx, t, dt_s),
            z: hermite(a.z, a.vz, b.z, b.vz, t, dt_s),
            vx: a.vx + (b.vx - a.vx) * t,
            vz: a.vz + (b.vz - a.vz) * t,
        }
    }

    fn extrapolate(last: &Self, dt_s: f32) -> Self {
        Self {
            x: last.x + last.vx * dt_s,
            z: last.z + last.vz * dt_s,
            ..*last
        }
    }

    fn pose(&self) -> Option<(WorldPos, Quat)> {
        Some((pos(self), Quat::IDENTITY))
    }
}

/// A grenade (NETC-20): a predicted spawn with a dynamic body under gravity, thrown by a
/// predicted pawn under a key on both sides. Its state is read back from its body after the step.
#[derive(Reflect, NetCodec, Replicated, PredictedComponent, Clone, Copy, Debug, PartialEq)]
#[replicated(stream = snapshot, condition = All, owner_exact)]
#[predicted(pose)]
struct Grenade {
    #[net(range = -512.0..=512.0, precision = 0.001)]
    #[predict(tolerance = 0.002)]
    x: f32,
    #[net(range = -512.0..=512.0, precision = 0.001)]
    #[predict(tolerance = 0.002)]
    y: f32,
    #[net(range = -512.0..=512.0, precision = 0.001)]
    #[predict(tolerance = 0.002)]
    z: f32,
    #[net(range = -64.0..=64.0, precision = 0.01)]
    #[predict(tolerance = 0.02)]
    vy: f32,
}
impl Component for Grenade {}

impl Grenade {
    fn at(&self) -> WorldPos {
        WorldPos(DVec3::new(
            f64::from(self.x),
            f64::from(self.y),
            f64::from(self.z),
        ))
    }
}

impl PredictedPose for Grenade {
    fn pose_error(old: &Self, new: &Self) -> VisualError {
        VisualError {
            translation: new.at().relative_to(old.at()),
            rotation: Quat::IDENTITY,
        }
    }

    fn pose_body(&self) -> Option<euc_netcode::BodyPose> {
        Some(euc_netcode::BodyPose {
            position: self.at(),
            rotation: Quat::IDENTITY,
            linear: Vec3::new(0.0, self.vy, 0.0),
            angular: Vec3::ZERO,
        })
    }
}

/// On the server: the class its grenades replicate with, and how far above the client's it
/// spawns them (0, but for the test that makes every predicted spawn wrong).
#[derive(Clone, Copy)]
struct GrenadeClass(NetClass, f32);
impl Resource for GrenadeClass {}

/// Ticks between throws, and a grenade's life in ticks.
const THROW_EVERY: u64 = 60;
const GRENADE_LIFE: u64 = 30;
/// NETC-48's long route: one way, and the loss each way.
const LONG_ROUTE_MS: f32 = 100.0;
const LONG_ROUTE_LOSS: f32 = 0.1;
/// Where a grenade starts: above and beside its thrower, clear of every pawn.
const GRENADE_UP: f32 = 20.0;

/// A door nothing predicts (NETC-17): it swings on a hinge at a fixed place; its pose is the
/// hinge's turn.
#[derive(Reflect, NetCodec, Replicated, Interpolated, Clone, Copy, Debug, PartialEq)]
#[replicated(stream = snapshot, condition = All)]
#[interpolated(pose)]
struct Door {
    #[net(range = -4.0..=4.0, precision = 0.0005)]
    #[interpolate(angle)]
    hinge: f32,
}
impl Component for Door {}

const DOOR_AT: WorldPos = WorldPos(DVec3::new(0.0, 0.0, 12.0));

impl InterpolatedPose for Door {
    fn interpolated_pose(&self) -> (WorldPos, Quat) {
        (
            DOOR_AT,
            Quat::from_axis_angle(Vec3::new(0.0, 1.0, 0.0), self.hinge),
        )
    }
}

/// An NPC nothing predicts (NETC-17): it walks a circle, facing along it, and its stance steps.
#[derive(Reflect, NetCodec, Replicated, Interpolated, Clone, Copy, Debug, PartialEq)]
#[replicated(stream = snapshot, condition = All)]
#[interpolated(pose)]
struct Npc {
    #[net(range = -512.0..=512.0, precision = 0.001)]
    #[interpolate(hermite = vx)]
    x: f32,
    #[net(range = -512.0..=512.0, precision = 0.001)]
    #[interpolate(hermite = vz)]
    z: f32,
    #[net(range = -64.0..=64.0, precision = 0.01)]
    vx: f32,
    #[net(range = -64.0..=64.0, precision = 0.01)]
    vz: f32,
    #[net(range = -4.0..=4.0, precision = 0.001)]
    #[interpolate(angle)]
    yaw: f32,
    stance: u8,
}
impl Component for Npc {}

impl InterpolatedPose for Npc {
    fn interpolated_pose(&self) -> (WorldPos, Quat) {
        (
            WorldPos(DVec3::new(f64::from(self.x), 0.0, f64::from(self.z))),
            Quat::from_axis_angle(Vec3::new(0.0, 1.0, 0.0), self.yaw),
        )
    }
}

/// Where the NPC walks: a circle of `NPC_R` m about `NPC_AT`, one turn in `NPC_TURN_S` s.
const NPC_AT: (f32, f32) = (0.0, -20.0);
const NPC_R: f32 = 6.0;
const NPC_TURN_S: f32 = 8.0;

fn npc_at(tick: u64) -> Npc {
    let w = std::f32::consts::TAU / NPC_TURN_S;
    let a = w * tick as f32 / HZ as f32;
    let (s, c) = (a.sin(), a.cos());
    Npc {
        x: NPC_AT.0 + NPC_R * c,
        z: NPC_AT.1 + NPC_R * s,
        vx: -NPC_R * w * s,
        vz: NPC_R * w * c,
        yaw: euc_netcode::lerp_angle(0.0, a + std::f32::consts::FRAC_PI_2, 1.0),
        stance: ((tick / 45) % 3) as u8,
    }
}

/// Animation state with no pose (NETC-17): drawn through `Drawn<Gait>`. Its phase runs round
/// a ring of 65536 steps, 1500 a tick, so it wraps every 44 ticks.
#[derive(Reflect, NetCodec, Replicated, Interpolated, Clone, Copy, Debug, PartialEq)]
#[replicated(stream = snapshot, condition = All)]
struct Gait {
    state: u16,
    #[interpolate(phase = 65536)]
    phase: u16,
}
impl Component for Gait {}

const GAIT_STEP: u64 = 1500;

fn pos(s: &PawnState) -> WorldPos {
    WorldPos(DVec3::new(f64::from(s.x), 0.0, f64::from(s.z)))
}

fn schema() -> InputSchema {
    InputSchema::new(&["jump"], &[("move_x", 8), ("move_y", 8)]).unwrap()
}

/// Client `c`'s axes at `tick`: a different slow curve each; the pawns never meet.
fn curve(c: usize, tick: u64) -> (f32, f32) {
    let t = tick as f32 * (0.04 + 0.013 * c as f32);
    (t.sin(), (t * 0.7 + c as f32).cos())
}

fn predicted(world: &mut World) -> Vec<Entity> {
    let mut out: Vec<Entity> = world
        .query_filtered::<Entity, With<Predicted>>()
        .iter(world)
        .collect();
    out.sort_unstable_by_key(|e| e.to_bits());
    out
}

fn pawns(world: &mut World) -> Vec<Entity> {
    let mut out: Vec<Entity> = world
        .query_filtered::<Entity, With<PawnState>>()
        .iter(world)
        .collect();
    out.sort_unstable_by_key(|e| e.to_bits());
    out
}

fn body(world: &World, e: Entity) -> Option<BodyHandle> {
    world.resource::<PhysicsWorld>()?.body_of(e)
}

/// Input sets the pawn's velocity before the step; the body is read back after it, into
/// `PawnState` and the pawn's `WorldTransform`.
fn prediction() -> Prediction {
    let mut p = Prediction::new();
    p.interpolate::<PawnState>();
    props(&mut p);
    systems(&mut p);
    p
}

/// The props nothing predicts (NETC-17).
fn props(p: &mut Prediction) {
    p.interpolate_only::<Door>()
        .interpolate_only::<Npc>()
        .interpolate_only::<Gait>();
}

fn systems(p: &mut Prediction) {
    p.add_system("drive", |world: &mut World, cx: &PredictionContext<'_>| {
        for e in predicted(world) {
            let Some(mut s) = world.get::<PawnState>(e).copied() else {
                continue;
            };
            let (ax, az) = cx
                .input(world, e)
                .map_or((0.0, 0.0), |f| (f.axes[0], f.axes[1]));
            s.vx = ax * SPEED;
            s.vz = az * SPEED;
            if let Some(b) = body(world, e) {
                let physics = world.resource_mut::<PhysicsWorld>().unwrap();
                physics
                    .set_velocity(b, Vec3::new(s.vx, 0.0, s.vz), Vec3::ZERO)
                    .unwrap();
            }
            world.insert(e, s).unwrap();
        }
    });
    p.add_after_physics(
        "read_back",
        |world: &mut World, _cx: &PredictionContext<'_>| {
            for e in predicted(world) {
                if world.get::<PawnState>(e).is_none() {
                    continue;
                }
                let Some(b) = body(world, e) else { continue };
                let physics = world.resource::<PhysicsWorld>().unwrap();
                let (at, _) = physics.body_pose(b).unwrap();
                let (lin, _) = physics.body_velocity(b).unwrap();
                let s = PawnState {
                    x: at.0.x as f32,
                    z: at.0.z as f32,
                    vx: lin.x,
                    vz: lin.z,
                };
                world.insert(e, s).unwrap();
                world.insert(e, WorldTransform::at(pos(&s))).unwrap();
            }
        },
    );
}

/// How the grenade scene throws (NETC-22). A world without it throws the plain grenade: from
/// rest, above its thrower, with its body, living `GRENADE_LIFE` ticks.
#[derive(Clone, Copy, Debug)]
struct Throw {
    /// Nobody throws.
    none: bool,
    /// A downward speed set on the body in the tick it is made, after the step, while it is
    /// held; the grenade and the platform under it are bouncy.
    down: f32,
    /// The grenade gets its body this many ticks after its spawn, not with it.
    arm_after: Option<u64>,
    /// It spawns inside its thrower's body, not above it.
    at_pawn: bool,
    /// Nobody throws before this tick.
    from: u64,
    life: u64,
}
impl Resource for Throw {}

impl Default for Throw {
    fn default() -> Self {
        Self {
            none: false,
            down: 0.0,
            arm_after: None,
            at_pawn: false,
            from: 0,
            life: GRENADE_LIFE,
        }
    }
}

fn throw_of(world: &World) -> Throw {
    world.resource::<Throw>().copied().unwrap_or_default()
}

/// What the system after the physics step saw of a grenade's body in the tick it was made.
#[derive(Clone, Copy, Debug, PartialEq)]
struct BodySeen {
    key: u32,
    tick: u64,
    /// A ray down through the body hit it.
    hit: bool,
    at: [f64; 3],
    linear: Vec3,
    angular: Vec3,
}

/// In a world that has it: every [`BodySeen`], re-simulations included, and every grenade
/// body's height after each predicted step as (tick, key, height).
#[derive(Default)]
struct BodyLog {
    made: Vec<BodySeen>,
    heights: Vec<(u64, u32, f64)>,
}
impl Resource for BodyLog {}

/// The key a grenade was spawned under: the server's entity's or the client's copy's.
fn grenade_key(world: &World, e: Entity) -> Option<u32> {
    world
        .get::<SpawnKey>(e)
        .map(|k| k.key)
        .or(world.get::<PredictedSpawn>(e).map(|k| k.key))
}

/// The bouncy material of [`physics_desc`] when a scene asks for it.
const BOUNCY: PhysicsMaterialId = PhysicsMaterialId(1);
/// The top of the platform a thrown grenade bounces on.
const PLATFORM_Y: f64 = 18.0;

fn grenade_parts(t: Throw) -> (RigidBody, Collider) {
    (
        RigidBody {
            can_sleep: false,
            ..RigidBody::dynamic()
        },
        Collider {
            material: if t.down == 0.0 {
                PhysicsMaterialId::DEFAULT
            } else {
                BOUNCY
            },
            ..Collider::new(ShapeRef::sphere(0.1))
        },
    )
}

/// [`prediction`], and each predicted pawn throws a grenade every `THROW_EVERY` ticks: spawned
/// under the tick as its key, with a dynamic body, read back after the step and despawned at
/// its life's end. A world with [`GrenadeClass`] (the server's) replicates it, and a world's
/// [`Throw`] says how.
fn grenades() -> Prediction {
    let mut p = prediction();
    p.register::<Grenade>();
    p.add_system("throw", |world: &mut World, cx: &PredictionContext<'_>| {
        let t = throw_of(world);
        if t.none || cx.tick < t.from || !cx.tick.is_multiple_of(THROW_EVERY) {
            return;
        }
        for e in predicted(world) {
            let Some(s) = world.get::<PawnState>(e).copied() else {
                continue;
            };
            let Some(g) = cx.spawn(world, e, cx.tick as u32) else {
                continue;
            };
            let lift = world.resource::<GrenadeClass>().map_or(0.0, |c| c.1);
            let state = if t.at_pawn {
                Grenade {
                    x: s.x + 0.3,
                    y: 0.0,
                    z: s.z,
                    vy: 0.0,
                }
            } else {
                Grenade {
                    x: s.x,
                    y: GRENADE_UP + lift,
                    z: s.z + 2.0,
                    vy: 0.0,
                }
            };
            world.insert(g, state).unwrap();
            world.insert(g, WorldTransform::at(state.at())).unwrap();
            if t.arm_after.is_none() {
                let (rigid, shape) = grenade_parts(t);
                world.insert(g, rigid).unwrap();
                world.insert(g, shape).unwrap();
            }
            if let Some(GrenadeClass(class, _)) = world.resource::<GrenadeClass>().copied() {
                world
                    .insert(
                        g,
                        NetReplicate {
                            class,
                            template: None,
                        },
                    )
                    .unwrap();
            }
        }
    });
    // A grenade thrown with no body is given one `arm_after` ticks later, where its state says
    // it is: an existing entity given a body by a prediction system.
    p.add_system("arm", |world: &mut World, cx: &PredictionContext<'_>| {
        let t = throw_of(world);
        let Some(after) = t.arm_after else { return };
        for e in predicted(world) {
            let (Some(g), Some(key)) = (world.get::<Grenade>(e).copied(), grenade_key(world, e))
            else {
                continue;
            };
            if cx.tick != u64::from(key) + after {
                continue;
            }
            world.insert(e, WorldTransform::at(g.at())).unwrap();
            if world.get::<RigidBody>(e).is_none() {
                let (rigid, shape) = grenade_parts(t);
                world.insert(e, rigid).unwrap();
                world.insert(e, shape).unwrap();
            }
        }
    });
    p.add_system("fuse", |world: &mut World, cx: &PredictionContext<'_>| {
        let life = throw_of(world).life;
        let live: Vec<(Entity, u32)> = world
            .query_filtered::<(Entity, &SpawnKey), With<Grenade>>()
            .iter(world)
            .map(|(e, k)| (e, k.key))
            .collect();
        for (e, key) in live {
            if world.get::<Predicted>(e).is_some() && cx.tick >= u64::from(key) + life {
                cx.despawn(world, e);
            }
        }
    });
    p.add_after_physics(
        "grenade_back",
        |world: &mut World, cx: &PredictionContext<'_>| {
            let t = throw_of(world);
            // Every grenade body, predicted now or not, for the tests that watch a body a
            // rollback has taken out of prediction.
            if world.resource::<BodyLog>().is_some() {
                let all: Vec<Entity> = world
                    .query_filtered::<Entity, With<Grenade>>()
                    .iter(world)
                    .collect();
                for e in all {
                    let (Some(b), Some(key)) = (body(world, e), grenade_key(world, e)) else {
                        continue;
                    };
                    let y = world
                        .resource::<PhysicsWorld>()
                        .unwrap()
                        .body_pose(b)
                        .unwrap()
                        .0
                         .0
                        .y;
                    let log = world.resource_mut::<BodyLog>().unwrap();
                    log.heights.push((cx.tick, key, y));
                }
            }
            for e in predicted(world) {
                if world.get::<Grenade>(e).is_none() {
                    continue;
                }
                let Some(b) = body(world, e) else { continue };
                let key = grenade_key(world, e);
                let made = key.is_some_and(|k| cx.tick == u64::from(k) + t.arm_after.unwrap_or(0));
                if made {
                    let physics = world.resource_mut::<PhysicsWorld>().unwrap();
                    let (at, _) = physics.body_pose(b).unwrap();
                    let (linear, angular) = physics.body_velocity(b).unwrap();
                    let above = WorldPos(DVec3::new(at.0.x, at.0.y + 5.0, at.0.z));
                    let ray = Ray::new(above, Vec3::new(0.0, -1.0, 0.0), 10.0);
                    let hit = physics
                        .query()
                        .raycast(&ray, &QueryFilter::default())
                        .is_some_and(|h| h.entity == Some(e));
                    if t.down != 0.0 {
                        physics
                            .set_velocity(b, Vec3::new(0.0, -t.down, 0.0), Vec3::ZERO)
                            .unwrap();
                    }
                    if let Some(log) = world.resource_mut::<BodyLog>() {
                        log.made.push(BodySeen {
                            key: key.unwrap(),
                            tick: cx.tick,
                            hit,
                            at: [at.0.x, at.0.y, at.0.z],
                            linear,
                            angular,
                        });
                    }
                }
                let physics = world.resource::<PhysicsWorld>().unwrap();
                let (at, _) = physics.body_pose(b).unwrap();
                let (lin, _) = physics.body_velocity(b).unwrap();
                let g = Grenade {
                    x: at.0.x as f32,
                    y: at.0.y as f32,
                    z: at.0.z as f32,
                    vy: lin.y,
                };
                world.insert(e, g).unwrap();
            }
        },
    );
    p
}

std::thread_local! {
    /// For the scene a test builds next on this thread: leave `SpawnKey` out of the registry,
    /// and give physics the bouncy material.
    static NO_SPAWN_KEY: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static BOUNCY_WORLD: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// For the scene a test builds next on this thread: every app runs in
    /// `JobMode::Deterministic` and physics is installed on the app's pool (NETC-56).
    static DETERMINISTIC_APPS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Installs `physics` in `world`: on `app`'s pool in a [`DETERMINISTIC_APPS`] scene, else on the
/// process's shared pool.
fn install_physics(physics: PhysicsPlugin, app: &App, world: &mut World) {
    if DETERMINISTIC_APPS.get() {
        physics.install_in(app, world).unwrap();
    } else {
        physics.install(world).unwrap();
    }
}

fn physics_desc(deterministic: bool) -> PhysicsWorldDesc {
    let mut desc = PhysicsWorldDesc {
        deterministic,
        tick_hz: HZ,
        ..PhysicsWorldDesc::default()
    };
    if BOUNCY_WORLD.get() {
        let id = desc
            .materials
            .add(PhysicsMaterial {
                name: "bouncy".to_string(),
                restitution: 0.8,
                ..PhysicsMaterial::default()
            })
            .unwrap();
        assert_eq!(id, BOUNCY);
    }
    desc
}

fn add_pawn_body(world: &mut World, e: Entity, dynamic: bool) {
    let s = *world.get::<PawnState>(e).unwrap();
    let physics = world.resource_mut::<PhysicsWorld>().unwrap();
    let desc = if dynamic {
        BodyDesc::dynamic(pos(&s))
    } else {
        BodyDesc::kinematic(pos(&s))
    };
    let b = physics
        .create_body(&BodyDesc {
            gravity_scale: 0.0,
            angular_damping: 0.0,
            can_sleep: false,
            entity: Some(e),
            ..desc
        })
        .unwrap();
    physics
        .attach_collider(b, &ColliderDesc::new(ShapeRef::sphere(0.5)))
        .unwrap();
}

fn registry(world: &mut World) -> Arc<ReplicationRegistry> {
    let mut b = ReplicationRegistry::builder();
    b.register::<PawnState>().unwrap();
    b.register::<Door>().unwrap();
    b.register::<Npc>().unwrap();
    b.register::<Gait>().unwrap();
    b.register::<Grenade>().unwrap();
    // Without it no server grenade matches its client's copy (NETC-22).
    if !NO_SPAWN_KEY.get() {
        b.register::<SpawnKey>().unwrap();
    }
    b.register_class(NetClassDesc::new("pawn", 150.0)).unwrap();
    Arc::new(b.finish(world).unwrap())
}

fn layout() -> ChannelLayout {
    replication_channels(netcode_channels(ChannelLayout::builder(), &schema()))
        .build()
        .unwrap()
}

fn server_key() -> Key {
    Key::derive("euc netcode plugin tests", b"server")
}

fn addr(port: u16) -> std::net::SocketAddr {
    std::net::SocketAddr::from(([127, 0, 0, 1], port))
}

fn token_for(client: u64) -> ConnectToken {
    let mut nonce = [0u8; 24];
    nonce[..8].copy_from_slice(&client.to_le_bytes());
    TokenMinter::new(PROTOCOL, server_key())
        .mint(TokenParams {
            client_id: ClientId(client),
            server_addrs: vec![addr(SERVER_PORT)],
            created: START.as_secs(),
            expires: START.as_secs() + 30,
            timeout_s: 0,
            user_data: [client as u8; USER_DATA_BYTES],
            client_to_server_key: Key::derive("c2s", &client.to_le_bytes()),
            server_to_client_key: Key::derive("s2c", &client.to_le_bytes()),
            nonce,
        })
        .unwrap()
}

fn link(seed: u64, loss: f32) -> NetConditioner {
    link_of(seed, 30.0, loss)
}

/// [`link`] with a one-way latency of `latency_ms`.
fn link_of(seed: u64, latency_ms: f32, loss: f32) -> NetConditioner {
    NetConditioner::symmetric(
        LinkModel {
            latency_ms,
            jitter: JitterModel::Normal { sigma_ms: 4.0 },
            loss: LossModel::Random { p: loss },
            ..LinkModel::default()
        },
        seed,
    )
}

fn app() -> App {
    let mut desc = AppDesc {
        mode: AppMode::Test,
        tick_rate: HZ,
        ..AppDesc::default()
    };
    if DETERMINISTIC_APPS.get() {
        desc.job_mode = euc_kernel::JobMode::Deterministic {
            single_thread: false,
        };
        desc.workers = Some(2);
    }
    App::new(desc).unwrap()
}

/// The game's world schedule, at `Tick` order 0.
fn run_schedule(app: &mut App, world: &Arc<Mutex<World>>) {
    let world = Arc::clone(world);
    app.frame_loop_mut()
        .add_phase_callback(FramePhase::Tick, 0, "game.schedule", move |_| {
            world.lock().unwrap().run_schedule();
        });
}

/// What a client's input source was asked: (predicted tick, local tick, edges it carried).
type Asked = Arc<Mutex<Vec<(u64, u64, usize)>>>;

/// The local tick the game presses `jump` on: the clients are still connecting, so it holds.
const JUMP_AT: u64 = 3;

struct Client {
    app: App,
    endpoint: Arc<Mutex<Endpoint>>,
    world: Arc<Mutex<World>>,
    netcode: NetcodeClient,
    asked: Asked,
    /// The client's replication core: what it has heard and mapped.
    core: Arc<Mutex<ReplicationClient>>,
}

struct Scene {
    _net: LoopbackNet,
    server: App,
    server_world: Arc<Mutex<World>>,
    server_core: Arc<Mutex<ReplicationServer>>,
    server_endpoint: Arc<Mutex<Endpoint>>,
    server_netcode: NetcodeServer,
    clients: Vec<Client>,
    pawns: Vec<Entity>,
    /// Each client's request for its own time scale, every frame, after netcode's.
    forced_scale: Vec<Option<f64>>,
}

/// One frame's check on a client's world.
type Probe<'a> = &'a mut dyn FnMut(usize, &mut World);

impl Scene {
    fn new(loss: f32, forced_scale: [Option<f64>; 2], deterministic: bool) -> Self {
        Self::with_links(&|i| link(i as u64 + 7, loss), forced_scale, deterministic)
    }

    fn with_links(
        links: &dyn Fn(usize) -> NetConditioner,
        forced_scale: [Option<f64>; 2],
        deterministic: bool,
    ) -> Self {
        Self::with_prediction(links, forced_scale, deterministic, &prediction)
    }

    fn with_prediction(
        links: &dyn Fn(usize) -> NetConditioner,
        forced_scale: [Option<f64>; 2],
        deterministic: bool,
        prediction: &dyn Fn() -> Prediction,
    ) -> Self {
        let net = LoopbackNet::new();
        // Server.
        let mut desc = EndpointDesc::server(PROTOCOL, layout(), server_key());
        desc.crypto.cookie_key = Some(Key::derive("cookie", b"fixed"));
        desc.server_info = 60;
        let endpoint = Arc::new(Mutex::new(
            Endpoint::loopback(desc, &net, addr(SERVER_PORT)).unwrap(),
        ));
        let events = Arc::new(Mutex::new(TransportEvents::default()));
        let mut server = app();
        let mut world = World::new(WorldDesc::default());
        install_physics(
            PhysicsPlugin::new(physics_desc(deterministic)),
            &server,
            &mut world,
        );
        let reg = registry(&mut world);
        let class = reg.class("pawn").unwrap();
        let mut spawned = Vec::new();
        for x in [-5.0, 5.0] {
            let e = world.spawn();
            world
                .insert(
                    e,
                    NetReplicate {
                        class,
                        template: None,
                    },
                )
                .unwrap();
            world
                .insert(
                    e,
                    PawnState {
                        x,
                        z: 0.0,
                        vx: 0.0,
                        vz: 0.0,
                    },
                )
                .unwrap();
            add_pawn_body(&mut world, e, true);
            spawned.push(e);
        }
        let server_world = Arc::new(Mutex::new(world));
        let transport = TransportPlugin::new(
            Arc::clone(&endpoint),
            Arc::clone(&events),
            NetClock::Simulated { start: START },
        );
        server.add_plugin(&transport).unwrap();
        let host = ReplicationHost::new(
            Arc::clone(&server_world),
            Arc::clone(&endpoint),
            Arc::clone(&events),
            reg,
        )
        .unwrap();
        // Every entity to every client until gameplay_net writes `NetOrigin` and views (REPL-06).
        let replication = ReplicationPlugin::new(NetRole::DedicatedServer, host)
            .unwrap()
            .with_config(ReplicationConfig::default().with_relevancy(RelevancyMode::Everyone));
        server.add_plugin(&replication).unwrap();
        let netcode = NetcodeServerPlugin::new(
            &replication,
            prediction(),
            schema(),
            transport.poll_time(),
            NetcodeConfig::default(),
        )
        .unwrap();
        netcode.install(&mut server).unwrap();
        let server_netcode = netcode.handle();
        // Before a pawn has an owner, the server walks it along x, so proxies have to follow.
        let walk = Arc::clone(&server_world);
        server
            .frame_loop_mut()
            .add_phase_callback(FramePhase::Tick, -5, "game.walk", move |_| {
                let mut w = walk.lock().unwrap();
                for e in pawns(&mut w) {
                    if w.get::<Owner>(e).is_some() {
                        continue;
                    }
                    let b = body(&w, e).unwrap();
                    let physics = w.resource_mut::<PhysicsWorld>().unwrap();
                    physics
                        .set_velocity(b, Vec3::new(1.0, 0.0, 0.0), Vec3::ZERO)
                        .unwrap();
                    let (at, _) = physics.body_pose(b).unwrap();
                    let s = PawnState {
                        x: at.0.x as f32,
                        z: at.0.z as f32,
                        vx: 1.0,
                        vz: 0.0,
                    };
                    w.insert(e, s).unwrap();
                }
            });
        // The props walk, swing and play on the server's own tick count (NETC-17).
        let props = Arc::clone(&server_world);
        let mut tick = 0u64;
        server
            .frame_loop_mut()
            .add_phase_callback(FramePhase::Tick, -4, "game.props", move |_| {
                tick += 1;
                let mut w = props.lock().unwrap();
                let doors: Vec<Entity> =
                    w.query_filtered::<Entity, With<Door>>().iter(&w).collect();
                for e in doors {
                    let hinge = 1.2 * (tick as f32 * 0.05).sin();
                    w.insert(e, Door { hinge }).unwrap();
                }
                let npcs: Vec<Entity> = w.query_filtered::<Entity, With<Npc>>().iter(&w).collect();
                for e in npcs {
                    w.insert(e, npc_at(tick)).unwrap();
                }
                let gaits: Vec<Entity> =
                    w.query_filtered::<Entity, With<Gait>>().iter(&w).collect();
                for e in gaits {
                    let phase = ((tick * GAIT_STEP) % 65_536) as u16;
                    let state = ((tick / 90) % 4) as u16;
                    w.insert(e, Gait { state, phase }).unwrap();
                }
            });
        run_schedule(&mut server, &server_world);
        let server_core = replication.server().unwrap();

        // Clients.
        let mut clients = Vec::new();
        for (i, forced) in forced_scale.into_iter().enumerate() {
            let id = i as u64 + 1;
            let mut desc = EndpointDesc::client(PROTOCOL, layout());
            desc.conditioner = Some(links(i));
            let mut endpoint = Endpoint::loopback(desc, &net, addr(41_000 + i as u16)).unwrap();
            endpoint.connect(START, token_for(id)).unwrap();
            let endpoint = Arc::new(Mutex::new(endpoint));
            let events = Arc::new(Mutex::new(TransportEvents::default()));
            let mut app = app();
            let mut world = World::new(WorldDesc::default());
            install_physics(
                PhysicsPlugin::new(physics_desc(deterministic)).with_step_mode(StepMode::External),
                &app,
                &mut world,
            );
            let reg = registry(&mut world);
            let world = Arc::new(Mutex::new(world));
            let transport = TransportPlugin::new(
                Arc::clone(&endpoint),
                Arc::clone(&events),
                NetClock::Simulated { start: START },
            );
            app.add_plugin(&transport).unwrap();
            let host = ReplicationHost::new(Arc::clone(&world), Arc::clone(&endpoint), events, reg)
                .unwrap();
            let replication = ReplicationPlugin::new(NetRole::Client, host).unwrap();
            app.add_plugin(&replication).unwrap();
            // The game samples devices every kernel tick, before netcode's, and keeps the
            // edges until the source is next asked: an edge in a held tick is not lost.
            let edges: Arc<Mutex<Vec<ActionEdge>>> = Arc::default();
            let pressed = Arc::clone(&edges);
            app.frame_loop_mut().add_phase_callback(
                FramePhase::Tick,
                -20,
                "game.sample",
                move |ctx| {
                    if ctx.tick.0 == JUMP_AT {
                        pressed.lock().unwrap().push(ActionEdge {
                            button: 0,
                            pressed: true,
                            sub_tick: SubTick(128),
                        });
                    }
                },
            );
            let asked: Asked = Arc::default();
            let log = Arc::clone(&asked);
            let source = move |req: &InputRequest, out: &mut InputFrame| {
                let mut edges = edges.lock().unwrap();
                log.lock()
                    .unwrap()
                    .push((req.predicted_tick, req.local_tick, edges.len()));
                for e in edges.drain(..) {
                    out.buttons |= u64::from(e.pressed) << e.button;
                    out.edges.push(e);
                }
                let (x, z) = curve(i, req.predicted_tick);
                out.axes[0] = x;
                out.axes[1] = z;
                true
            };
            let netcode = NetcodeClientPlugin::new(
                &replication,
                prediction(),
                schema(),
                source,
                NetcodeConfig::default(),
            )
            .unwrap();
            netcode.install(&mut app).unwrap();
            // The game, after netcode's reconcile: remote pawns are kinematic proxies whose
            // `WorldTransform` is their newest server pose (drawn at the interpolated one), and a pawn the client owns, or will own, is a dynamic body.
            let repl_core = replication.client().unwrap();
            let (game, core) = (Arc::clone(&world), Arc::clone(&repl_core));
            app.frame_loop_mut().add_phase_callback(
                FramePhase::NetReceive,
                30,
                "game.proxies",
                move |_| {
                    let core = core.lock().unwrap();
                    let mut w = game.lock().unwrap();
                    for e in pawns(&mut w) {
                        let s = *w.get::<PawnState>(e).unwrap();
                        let owned = core
                            .map()
                            .net(e)
                            .and_then(|net| core.ownership(net))
                            .is_some_and(|o| o.owned || o.pending.is_some_and(|(p, _)| p));
                        let kind = body(&w, e)
                            .and_then(|b| w.resource::<PhysicsWorld>().unwrap().body_kind(b));
                        let dynamic = kind == Some(BodyKind::Dynamic);
                        if kind.is_some() && dynamic != owned {
                            let b = body(&w, e).unwrap();
                            let physics = w.resource_mut::<PhysicsWorld>().unwrap();
                            physics.destroy_body(b).unwrap();
                        }
                        match body(&w, e) {
                            None => add_pawn_body(&mut w, e, owned),
                            Some(b) if !owned => {
                                let physics = w.resource_mut::<PhysicsWorld>().unwrap();
                                physics
                                    .set_kinematic_target(b, pos(&s), Quat::IDENTITY)
                                    .unwrap();
                                w.insert(e, WorldTransform::at(pos(&s))).unwrap();
                            }
                            Some(_) => {}
                        }
                    }
                },
            );
            app.frame_loop_mut().add_phase_callback(
                FramePhase::NetReceive,
                40,
                "test.scale",
                move |ctx| {
                    if let Some(scale) = forced {
                        ctx.request_time_scale_nudge(scale);
                    }
                },
            );
            run_schedule(&mut app, &world);
            clients.push(Client {
                app,
                endpoint,
                world,
                netcode: netcode.handle(),
                asked,
                core: repl_core,
            });
        }
        Self {
            _net: net,
            server,
            server_world,
            server_core,
            server_endpoint: endpoint,
            server_netcode,
            clients,
            pawns: spawned,
            forced_scale: forced_scale.to_vec(),
        }
    }

    /// One frame on the server, then on each client, then `probe` on each client's world.
    fn frame(&mut self, probe: Probe<'_>) {
        self.server.step_frames(1, DT);
        for (i, c) in self.clients.iter_mut().enumerate() {
            c.app.step_frames(1, DT);
            probe(i, &mut c.world.lock().unwrap());
        }
    }

    fn frames(&mut self, n: u32) {
        for _ in 0..n {
            self.frame(&mut |_, _| {});
        }
    }

    fn conn(&self, i: usize) -> Option<ConnectionId> {
        let id = ClientId(i as u64 + 1);
        self.server_endpoint
            .lock()
            .unwrap()
            .connections()
            .find(|c| c.client_id() == id && c.is_connected())
            .map(|c| c.id())
    }

    /// Frames until both clients are connected and hear the server.
    fn connect(&mut self) {
        for _ in 0..300 {
            if (0..2).all(|i| self.conn(i).is_some()) && self.synced() {
                return;
            }
            self.frames(1);
        }
        let conns: Vec<bool> = (0..2).map(|i| self.conn(i).is_some()).collect();
        let syncs: Vec<_> = self
            .clients
            .iter()
            .map(|c| c.netcode.clock_sync().map(|s| (s.is_synced(), s.lead_ms())))
            .collect();
        let states: Vec<Vec<_>> = self
            .clients
            .iter()
            .map(|c| {
                c.endpoint
                    .lock()
                    .unwrap()
                    .connections()
                    .map(|c| c.state())
                    .collect()
            })
            .collect();
        let server: Vec<_> = self
            .server_endpoint
            .lock()
            .unwrap()
            .connections()
            .map(|c| c.state())
            .collect();
        panic!("the clients did not connect: {conns:?} {syncs:?} {states:?} {server:?}");
    }

    fn synced(&self) -> bool {
        self.clients
            .iter()
            .all(|c| c.netcode.clock_sync().is_some_and(|s| s.is_synced()))
    }

    /// Gives each client its pawn.
    fn own(&mut self) {
        let conns: Vec<ConnectionId> = (0..2).map(|i| self.conn(i).unwrap()).collect();
        let mut w = self.server_world.lock().unwrap();
        for (i, conn) in conns.into_iter().enumerate() {
            w.insert(self.pawns[i], Owner(conn)).unwrap();
        }
    }

    /// Spawns a door, an NPC and a separate animated entity on the server, which nothing
    /// predicts (NETC-17).
    fn spawn_props(&self) -> [Entity; 3] {
        let mut w = self.server_world.lock().unwrap();
        let class = w.get::<NetReplicate>(self.pawns[0]).unwrap().class;
        let mut out = Vec::new();
        for k in 0..3 {
            let e = w.spawn();
            w.insert(
                e,
                NetReplicate {
                    class,
                    template: None,
                },
            )
            .unwrap();
            match k {
                0 => w.insert(e, Door { hinge: 0.0 }).unwrap(),
                1 => w.insert(e, npc_at(0)).unwrap(),
                _ => w.insert(e, Gait { state: 0, phase: 0 }).unwrap(),
            }
            out.push(e);
        }
        [out[0], out[1], out[2]]
    }

    /// Client `i`'s proxy of server pawn `k`.
    fn proxy(&self, i: usize, k: usize) -> Option<Entity> {
        self.proxy_of(i, self.pawns[k])
    }

    /// Client `i`'s proxy of server entity `e`.
    fn proxy_of(&self, i: usize, e: Entity) -> Option<Entity> {
        let net = self.server_core.lock().unwrap().net_entity(e)?;
        self.clients[i]
            .netcode
            .inspect(|_, w, _| {
                w.query_filtered::<(Entity, &euc_replication::NetId), ()>()
                    .iter(w)
                    .find(|(_, id)| id.0 == net)
                    .map(|(e, _)| e)
            })
            .flatten()
    }
}

/// With nothing predicted (before any client owns a pawn, through `Hold` and `Step` ticks),
/// each remote pawn's kinematic proxy reaches its newest server pose every frame (R6).
#[test]
fn proxies_follow_replication_with_nothing_predicted() {
    let mut s = Scene::new(0.0, [None, None], true);
    let mut checked = 0u32;
    let mut held = 0u32;
    for _ in 0..240 {
        let holds: Vec<u64> = s
            .clients
            .iter()
            .map(|c| c.netcode.step_counts().holds)
            .collect();
        s.frame(&mut |_, w| {
            for e in pawns(w) {
                let Some(b) = body(w, e) else { continue };
                let target = pos(w.get::<PawnState>(e).unwrap());
                let (at, _) = w.resource::<PhysicsWorld>().unwrap().body_pose(b).unwrap();
                assert!((at.0.x - target.0.x).abs() < 1e-6, "{at:?} vs {target:?}");
                checked += 1;
            }
            assert!(predicted(w).is_empty());
        });
        for (c, before) in s.clients.iter().zip(holds) {
            if c.netcode.step_counts().holds > before {
                held += 1;
            }
        }
    }
    assert!(checked > 400, "{checked}");
    assert!(held > 0, "some frames held");
    // The proxies moved: the server walked the pawns along x.
    let w = s.clients[0].world.lock().unwrap();
    let mut w = w;
    let moved = pawns(&mut w)
        .into_iter()
        .any(|e| w.get::<PawnState>(e).unwrap().x.abs() > 5.5);
    assert!(moved);
}

/// NETC-56: in a Deterministic client, whose physics was installed on the app's pool, the held
/// ticks' physics step and the predicted ticks' (first time and re-simulated) run on the world's
/// `SimJobs` pool, the one PHYS-47's check passed, not on a Normal pool of netcode's own.
#[test]
fn a_deterministic_clients_prediction_steps_on_the_worlds_pool() {
    let deterministic = euc_kernel::JobMode::Deterministic {
        single_thread: false,
    };
    DETERMINISTIC_APPS.set(true);
    let mut s = Scene::new(0.0, [None, None], true);
    DETERMINISTIC_APPS.set(false);
    for c in &s.clients {
        let w = c.world.lock().unwrap();
        let pool = &w.resource::<euc_physics::SimJobs>().unwrap().0;
        assert!(Arc::ptr_eq(pool, c.app.shared_jobs()));
        assert_eq!(c.netcode.physics_pool_modes(), (None, None));
    }
    s.connect();
    s.own();
    s.frames(240);
    for (i, c) in s.clients.iter().enumerate() {
        let counts = c.netcode.step_counts();
        assert!(
            counts.holds > 0 && counts.steps > 0,
            "client {i}: {counts:?}"
        );
        let rollbacks = c.netcode.inspect(|p, _, _| p.stats().rollbacks).unwrap();
        assert!(rollbacks > 0, "client {i} re-simulated");
        assert_eq!(
            c.netcode.physics_pool_modes(),
            (Some(deterministic), Some(deterministic)),
            "client {i}"
        );
    }
}

/// The lead settles, ticks advance through `Hold`, `Resync` and `Step`, the source is asked
/// once per predicted tick and never on `Hold`, and each own pawn is predicted on its own
/// frame for the tick: no input delay.
#[test]
fn clients_predict_their_pawns_through_the_plugins() {
    let mut s = Scene::new(0.0, [None, None], true);
    s.connect();
    s.own();
    s.frames(240);
    // Settled: over two more seconds the lead stays put, the clock runs undilated and nothing
    // rolls back. Clock sync steers the server's margin
    // to its target; the lead it estimates sits about a frame under its target, because a
    // report waits for the client's next frame.
    let rollbacks = |s: &Scene, i: usize| {
        s.clients[i]
            .netcode
            .inspect(|p, _, _| p.stats().rollbacks)
            .unwrap()
    };
    let before: Vec<u64> = (0..2).map(|i| rollbacks(&s, i)).collect();
    let mut leads = [Vec::new(), Vec::new()];
    for _ in 0..120 {
        s.frames(1);
        for (i, c) in s.clients.iter().enumerate() {
            let sync = c.netcode.clock_sync().unwrap();
            leads[i].push(sync.lead_ms() - sync.lead_target_ms());
            assert_eq!(c.app.clock().time_scale(), 1.0, "client {i}");
        }
    }
    for (i, c) in s.clients.iter().enumerate() {
        assert_eq!(rollbacks(&s, i), before[i], "client {i}");
        let (lo, hi) = leads[i]
            .iter()
            .fold((f32::MAX, f32::MIN), |(lo, hi), l| (lo.min(*l), hi.max(*l)));
        assert!(
            lo > -34.0 && hi < 17.0 && hi - lo < 34.0,
            "client {i}: {lo}..{hi}"
        );
        let counts = c.netcode.step_counts();
        assert!(
            counts.holds > 0 && counts.resyncs > 0 && counts.steps > 300,
            "{counts:?}"
        );
        // One request per predicted tick, the predicted ticks increasing.
        let asked = c.asked.lock().unwrap();
        assert_eq!(asked.len() as u64, counts.steps + counts.resyncs);
        assert!(asked.windows(2).all(|w| w[1].0 > w[0].0));
        assert!(asked.windows(2).all(|w| w[1].1 > w[0].1));
        // The press came in a held tick and went out with the first predicted frame.
        assert!(asked[0].1 > JUMP_AT, "{:?}", asked[0]);
        assert_eq!(asked[0].2, 1);
        assert!(asked[1..].iter().all(|a| a.2 == 0));
    }
    for i in 0..2 {
        let own = s.proxy(i, i).unwrap();
        let ok = s.clients[i]
            .netcode
            .inspect(|predict, w, history| {
                assert_eq!(
                    predicted(w),
                    vec![own],
                    "client {i} predicts its own pawn only"
                );
                let newest = predict.newest_tick().unwrap();
                for p in newest - 8..=newest {
                    let frame = history.get(p).expect("the frame for the tick");
                    let state = predict.predicted_at::<PawnState>(own, p).unwrap();
                    // The tick's own frame moved the pawn: no added delay.
                    assert!((state.vx - frame.axes[0] * SPEED).abs() < 1e-3, "tick {p}");
                    assert!((state.vz - frame.axes[1] * SPEED).abs() < 1e-3, "tick {p}");
                }
                // Re-simulation from the oldest tick held is bit-identical.
                let from = newest - 10;
                let before: Vec<PawnState> = (from..=newest)
                    .map(|p| predict.predicted_at::<PawnState>(own, p).unwrap())
                    .collect();
                predict.resimulate(w, history, from).unwrap();
                let after: Vec<PawnState> = (from..=newest)
                    .map(|p| predict.predicted_at::<PawnState>(own, p).unwrap())
                    .collect();
                assert_eq!(before, after);
                true
            })
            .unwrap();
        assert!(ok);
    }
    // The server took real inputs and the clients' predictions match it at wire precision.
    let server_state: Vec<PawnState> = {
        let w = s.server_world.lock().unwrap();
        s.pawns
            .iter()
            .map(|&p| *w.get::<PawnState>(p).unwrap())
            .collect()
    };
    let server_tick = s.server.clock().tick().0;
    for (i, server) in server_state.iter().enumerate() {
        let own = s.proxy(i, i).unwrap();
        let theirs = s.clients[i]
            .netcode
            .inspect(|predict, _, _| predict.predicted_at::<PawnState>(own, server_tick))
            .unwrap()
            .expect("the server's tick is in the ring");
        assert!(
            PawnState::matches(&theirs, server),
            "client {i}: {theirs:?} vs {server:?}"
        );
    }
}

/// A client whose clock runs nudged to 1.05 still predicts what the server simulates: the
/// predicted tick's `dt` is the unscaled `1 / rate`. Physics runs with `deterministic: false`
/// here: deterministic physics steps its own fixed `dt` and ignores the one it is given, so a
/// nudge leaking into the predicted `dt` would pass unseen.
#[test]
fn a_nudged_client_predicts_what_the_server_simulates() {
    let mut s = Scene::new(0.0, [Some(1.05), None], false);
    s.connect();
    s.own();
    s.frames(240);
    let own = s.proxy(0, 0).unwrap();
    let stats = |s: &Scene| {
        s.clients[0]
            .netcode
            .inspect(|predict, _, _| predict.stats().clone())
            .unwrap()
    };
    let before = stats(&s);
    let mut compared = 0;
    for _ in 0..120 {
        s.frames(1);
        assert_eq!(s.forced_scale[0], Some(1.05));
        assert_eq!(s.clients[0].app.clock().time_scale(), 1.05);
        let server_tick = s.server.clock().tick().0;
        let server = *s
            .server_world
            .lock()
            .unwrap()
            .get::<PawnState>(s.pawns[0])
            .unwrap();
        let theirs = s.clients[0]
            .netcode
            .inspect(|predict, _, _| predict.predicted_at::<PawnState>(own, server_tick))
            .unwrap();
        if let Some(theirs) = theirs {
            assert!(
                PawnState::matches(&theirs, &server),
                "{theirs:?} vs {server:?}"
            );
            compared += 1;
        }
    }
    assert!(compared > 40, "{compared}");
    let after = stats(&s);
    assert_eq!(after.rollbacks, before.rollbacks, "{after:?}");
    // NETC-45 (`reviews/netc45-fix-ruling.md`, Addendum 1, A1): the states taken, compared or
    // skipped as older than the ring. The forced nudge walks the lead past the ring; since
    // NETC-45 a skip of such a state is not a compare.
    let taken = |s: &euc_netcode::PredictionStats| s.compared + s.too_old_skipped;
    assert!(taken(&after) > taken(&before) + 100, "{after:?}");
    let in_history = |s: &euc_netcode::PredictionStats| s.compared - s.too_old - s.ahead;
    assert!(in_history(&after) >= in_history(&before) + 50, "{after:?}");
    let ring = s.clients[0]
        .netcode
        .inspect(|predict, _, _| predict.config().ring_ticks() as u64)
        .unwrap();
    assert!(after.longest_skip_window_ticks <= ring, "{after:?}");
}

/// A correction is drawn through physics' `VisualOffset`: the drawn pose is the simulated pose
/// plus netcode's offset on every frame, and the server's teleport of a pawn shows as an offset
/// that eases.
#[test]
fn corrections_are_drawn_through_the_visual_offset() {
    let mut s = Scene::new(0.0, [None, None], true);
    s.connect();
    s.own();
    s.frames(120);
    // The server moves pawn 0 by 0.5 m: client 0 mispredicted.
    {
        let mut w = s.server_world.lock().unwrap();
        let e = s.pawns[0];
        let b = body(&w, e).unwrap();
        let physics = w.resource_mut::<PhysicsWorld>().unwrap();
        let (at, rot) = physics.body_pose(b).unwrap();
        let moved = WorldPos(DVec3::new(at.0.x + 0.5, at.0.y, at.0.z));
        physics.teleport_body(b, moved, rot).unwrap();
    }
    let own = s.proxy(0, 0).unwrap();
    let mut offsets = Vec::new();
    for _ in 0..60 {
        s.frame(&mut |i, w| {
            if i != 0 {
                return;
            }
            let net = *w.get::<NetVisualOffset>(own).unwrap();
            let drawn_offset = *w.get::<VisualOffset>(own).unwrap();
            assert_eq!(drawn_offset.translation, net.translation);
            assert_eq!(drawn_offset.rotation, net.rotation);
            let sim = *w.get::<WorldTransform>(own).unwrap();
            let drawn = drawn_transform(w, own).unwrap();
            let t = net.translation;
            assert_eq!(drawn.position.0.x, sim.position.0.x + f64::from(t.x));
            assert_eq!(drawn.position.0.z, sim.position.0.z + f64::from(t.z));
            offsets.push(t.length());
        });
    }
    let peak = offsets.iter().copied().fold(0.0f32, f32::max);
    assert!(
        peak > 0.3,
        "the correction was eased, not snapped: {offsets:?}"
    );
    assert!(*offsets.last().unwrap() < 1e-3, "it settled: {offsets:?}");
    // Settled, the offsets stay on the predicted pawn at zero.
    let w = s.clients[0].world.lock().unwrap();
    assert!(w.get::<NetVisualOffset>(own).unwrap().is_settled());
    assert_eq!(w.get::<VisualOffset>(own), Some(&VisualOffset::default()));
}

/// The server's schedule: netcode's before list, the collider-posing marker, sync_in, the step,
/// its after list, sync_out (NETC-20: the pawn and weapon step runs before sync in, as a
/// client's prediction does).
#[test]
fn the_server_schedule_runs_netcode_around_the_physics_step() {
    let mut s = Scene::new(0.0, [None, None], true);
    s.frames(2);
    let w = s.server_world.lock().unwrap();
    let order: Vec<&str> = w.last_plan().iter().flatten().copied().collect();
    let at = |name: &str| order.iter().position(|n| *n == name).unwrap();
    assert!(at(SERVER_BEFORE) < at(POSE_COLLIDERS), "{order:?}");
    assert!(at(POSE_COLLIDERS) < at(SYNC_IN), "{order:?}");
    assert!(at(SYNC_IN) < at(STEP), "{order:?}");
    assert!(at(STEP) < at(SERVER_AFTER), "{order:?}");
    assert!(at(SERVER_AFTER) < at(SYNC_OUT), "{order:?}");
}

/// NETC-20: the server's pawn and weapon step runs before physics' sync in, so a body it spawns
/// is created in the same tick; physics holds it out of that tick's step, so it is first stepped
/// at the tick after its spawn, as before the move and as on the client that predicts it. A
/// grenade under gravity spawned under key `K` (its spawn tick) has had `t - K` steps at tick `t`.
#[test]
fn a_predicted_spawn_with_a_dynamic_body_is_first_stepped_the_tick_after() {
    let mut s = Scene::with_prediction(&|i| link(i as u64 + 7, 0.0), [None, None], true, &grenades);
    {
        let mut w = s.server_world.lock().unwrap();
        let class = w.get::<NetReplicate>(s.pawns[0]).unwrap().class;
        w.insert_resource(GrenadeClass(class, 0.0));
    }
    s.connect();
    s.own();
    let g = 9.81_f32 * DT as f32;
    let mut checked = 0u32;
    let mut wrong = Vec::new();
    for _ in 0..300 {
        s.frames(1);
        let tick = s.server.clock().tick().0;
        let mut w = s.server_world.lock().unwrap();
        let live: Vec<(u32, Grenade)> = w
            .query::<(&SpawnKey, &Grenade)>()
            .iter(&w)
            .map(|(k, g)| (k.key, *g))
            .collect();
        for (key, gr) in live {
            let steps = (-gr.vy / g).round() as i64;
            checked += 1;
            if steps != tick as i64 - i64::from(key) {
                wrong.push((tick, key, steps));
            }
        }
    }
    assert!(checked >= 100, "{checked}");
    assert!(
        wrong.is_empty(),
        "(tick, key, steps): {:?}",
        &wrong[..wrong.len().min(6)]
    );
}

/// A crate the server's step drops with no key (NETC-22), with the tick it was dropped at.
#[derive(Clone, Copy)]
struct Dropped(u64);
impl Component for Dropped {}

/// On the server: what the after-physics system saw of each crate, as (age in ticks, its body's
/// height and fall speed, or `None` with no body).
#[derive(Default)]
struct DropLog(Vec<(u64, Option<(f64, f32)>)>);
impl Resource for DropLog {}

/// [`prediction`], and the server (the world with a [`DropLog`]) drops a crate every
/// `THROW_EVERY` ticks: a dynamic body spawned in the step under no key.
fn drops() -> Prediction {
    let mut p = prediction();
    p.add_system("drop", |world: &mut World, cx: &PredictionContext<'_>| {
        if world.resource::<DropLog>().is_none() || !cx.tick.is_multiple_of(THROW_EVERY) {
            return;
        }
        let e = world.spawn();
        world.insert(e, Dropped(cx.tick)).unwrap();
        let at = WorldPos(DVec3::new(40.0, f64::from(GRENADE_UP), 40.0));
        world.insert(e, WorldTransform::at(at)).unwrap();
        world
            .insert(
                e,
                RigidBody {
                    can_sleep: false,
                    ..RigidBody::dynamic()
                },
            )
            .unwrap();
        world
            .insert(e, Collider::new(ShapeRef::sphere(0.1)))
            .unwrap();
    });
    p.add_after_physics(
        "drop_log",
        |world: &mut World, cx: &PredictionContext<'_>| {
            let crates: Vec<(Entity, u64)> = world
                .query::<(Entity, &Dropped)>()
                .iter(world)
                .map(|(e, d)| (e, d.0))
                .collect();
            for (e, at) in crates {
                let seen = body(world, e).map(|b| {
                    let physics = world.resource::<PhysicsWorld>().unwrap();
                    let y = physics.body_pose(b).unwrap().0 .0.y;
                    (y, physics.body_velocity(b).unwrap().0.y)
                });
                world
                    .resource_mut::<DropLog>()
                    .unwrap()
                    .0
                    .push((cx.tick - at, seen));
                if cx.tick >= at + GRENADE_LIFE {
                    world.despawn(e).unwrap();
                }
            }
        },
    );
    p
}

/// NETC-22, the first-step rule on the server: a dynamic body the step spawns is made at that
/// tick's sync in and first stepped the tick after, whether or not it was spawned under a key.
/// In its spawn tick the systems after the physics step see it at its spawn pose, at rest.
#[test]
fn a_body_the_server_step_spawns_with_no_key_is_first_stepped_the_tick_after() {
    let mut s = Scene::with_prediction(&|i| link(i as u64 + 7, 0.0), [None, None], true, &drops);
    s.server_world
        .lock()
        .unwrap()
        .insert_resource(DropLog::default());
    s.connect();
    s.own();
    s.frames(200);
    let log = std::mem::take(
        &mut s
            .server_world
            .lock()
            .unwrap()
            .resource_mut::<DropLog>()
            .unwrap()
            .0,
    );
    let g = 9.81_f32 * DT as f32;
    assert!(
        log.iter().filter(|(age, _)| *age == 0).count() >= 3,
        "{}",
        log.len()
    );
    for (age, seen) in log {
        let (y, vy) = seen.unwrap_or_else(|| panic!("no body at age {age}"));
        assert_eq!(
            (-vy / g).round() as u64,
            age,
            "fall speed {vy} at age {age}"
        );
        if age == 0 {
            assert_eq!((y, vy), (f64::from(GRENADE_UP), 0.0));
        }
    }
}

/// The grenade scene (NETC-20) on a link with `loss`: every world has `throw` and a
/// [`BodyLog`], and the server spawns each grenade `lift` metres above where its client
/// predicts it. A scene that throws downwards has a bouncy platform under the grenades.
fn grenade_scene(loss: f32, lift: f32, throw: Throw) -> Scene {
    grenade_scene_on(30.0, loss, lift, throw)
}

/// [`grenade_scene`] on links of `latency_ms` one way.
fn grenade_scene_on(latency_ms: f32, loss: f32, lift: f32, throw: Throw) -> Scene {
    BOUNCY_WORLD.set(throw.down != 0.0);
    let s = Scene::with_prediction(
        &|i| link_of(i as u64 + 7, latency_ms, loss),
        [None, None],
        true,
        &grenades,
    );
    BOUNCY_WORLD.set(false);
    let worlds = std::iter::once(&s.server_world).chain(s.clients.iter().map(|c| &c.world));
    for world in worlds {
        let mut w = world.lock().unwrap();
        w.insert_resource(throw);
        w.insert_resource(BodyLog::default());
        if throw.down != 0.0 {
            let physics = w.resource_mut::<PhysicsWorld>().unwrap();
            let at = WorldPos(DVec3::new(0.0, PLATFORM_Y - 0.25, 0.0));
            let platform = physics.create_body(&BodyDesc::fixed(at)).unwrap();
            physics
                .attach_collider(
                    platform,
                    &ColliderDesc {
                        material: BOUNCY,
                        ..ColliderDesc::new(ShapeRef::cuboid(Vec3::new(200.0, 0.25, 200.0)))
                    },
                )
                .unwrap();
        }
    }
    {
        let mut w = s.server_world.lock().unwrap();
        let class = w.get::<NetReplicate>(s.pawns[0]).unwrap().class;
        w.insert_resource(GrenadeClass(class, lift));
    }
    s
}

/// A world's [`BodyLog`], taken.
fn take_log(world: &Arc<Mutex<World>>) -> BodyLog {
    std::mem::take(world.lock().unwrap().resource_mut::<BodyLog>().unwrap())
}

/// Every body the after-step system saw in the tick it was made was at rest where it was
/// spawned, and a ray through it did not hit it: a held body is in no step and no query.
fn assert_made_at_rest(made: &[BodySeen], y: f64, after: u64) {
    for seen in made {
        assert_eq!(seen.tick, u64::from(seen.key) + after, "{seen:?}");
        assert_eq!(seen.at[1], y, "{seen:?}");
        assert_eq!((seen.linear, seen.angular), (Vec3::ZERO, Vec3::ZERO));
        assert!(!seen.hit, "{seen:?}");
    }
}

/// Each body a client saw made, the server saw made at the same tick with the same state.
fn assert_made_alike(r: &GrenadeRun) {
    assert!(r.made_server.0.len() >= 18, "{}", r.made_server.0.len());
    for (i, made) in r.made_clients.0.iter().enumerate() {
        assert!(made.len() >= 9, "client {i}: {}", made.len());
        for seen in made {
            let same = r.made_server.0.iter().any(|s| {
                (s.at[0] - seen.at[0]).abs() < 0.002
                    && (s.at[2] - seen.at[2]).abs() < 0.002
                    && (s.key, s.tick, s.hit, s.at[1], s.linear, s.angular)
                        == (
                            seen.key,
                            seen.tick,
                            seen.hit,
                            seen.at[1],
                            seen.linear,
                            seen.angular,
                        )
            });
            assert!(same, "client {i}: {seen:?}");
        }
    }
}

/// NETC-22: a grenade thrown under a key on both sides is simulated alike by the server and the
/// client that predicts it. Each client's prediction of every grenade at each tick is what the
/// server simulated at that tick, no grenade's server state comes back `Corrected`, and the
/// server's entity takes the copy's place without a rollback. In the spawn tick both sides'
/// systems after the step see the body at its spawn pose, at rest, and a ray does not hit it.
#[test]
fn a_predicted_grenade_agrees_with_the_server() {
    let r = grenade_run(0.0, 0.0, Throw::default());
    println!("{r:?}");
    assert!(r.first.0 >= 400 && r.history.0 >= 400, "{r:?}");
    assert_eq!((r.first.1, r.history.1, r.corrected), (0, 0, 0), "{r:?}");
    assert_eq!(r.rollbacks, [0, 0], "{r:?}");
    assert_eq!(r.confirmed, r.adopted, "{r:?}");
    assert!(r.adopted.iter().all(|n| *n >= 9), "{r:?}");
    assert_eq!(r.expired, [0, 0], "{r:?}");
    assert_eq!(r.extra_bodies, 0, "{r:?}");
    assert!(r.states >= 300 && r.worst.is_empty(), "{r:?}");
    assert_made_at_rest(&r.made_server.0, f64::from(GRENADE_UP), 0);
    assert_made_alike(&r);
}

/// NETC-22 with contacts and a velocity set during the hold: each grenade is thrown downwards
/// at 6 m/s, set on its body in its spawn tick by the system after the step, and bounces on a
/// platform. The client's prediction is the server's through the bounce.
#[test]
fn a_thrown_grenade_that_bounces_agrees_with_the_server() {
    let throw = Throw {
        down: 6.0,
        ..Throw::default()
    };
    let r = grenade_run(0.0, 0.0, throw);
    println!("{r:?}");
    assert!(r.first.0 >= 400 && r.history.0 >= 400, "{r:?}");
    assert_eq!((r.first.1, r.history.1, r.corrected), (0, 0, 0), "{r:?}");
    assert_eq!(r.rollbacks, [0, 0], "{r:?}");
    assert_eq!(r.confirmed, r.adopted, "{r:?}");
    assert!(r.adopted.iter().all(|n| *n >= 9), "{r:?}");
    assert_eq!((r.expired.as_slice(), r.extra_bodies), (&[0, 0][..], 0));
    assert!(r.bounced >= 18, "{r:?}");
    let g = 9.81_f32 * DT as f32;
    for ((_, key, tick), gr) in &r.server.0 {
        // The throw is the state of the spawn tick, and gravity acts from the tick after.
        match tick - u64::from(*key) {
            0 => assert_eq!((gr.y, gr.vy), (GRENADE_UP, -6.0)),
            1 => assert!((gr.vy + 6.0 + g).abs() < 1e-4, "{gr:?}"),
            _ => {}
        }
    }
    assert_made_at_rest(&r.made_server.0, f64::from(GRENADE_UP), 0);
    assert_made_alike(&r);
}

/// NETC-22, the rule's reach: a prediction system gives a body to a grenade that has existed
/// for eight ticks (by then the server's entity has taken the copy's place). On the server and
/// on the client the body is made in that tick, held out of its step and first stepped the
/// tick after, and the two agree for the thirty ticks and more it then falls.
#[test]
fn a_body_given_to_an_existing_entity_is_first_stepped_the_tick_after_on_both_sides() {
    const ARM: u64 = 8;
    let throw = Throw {
        arm_after: Some(ARM),
        life: ARM + 32,
        ..Throw::default()
    };
    let r = grenade_run(0.0, 0.0, throw);
    println!("{r:?}");
    assert!(r.first.0 >= 500 && r.history.0 >= 500, "{r:?}");
    assert_eq!((r.first.1, r.history.1, r.corrected), (0, 0, 0), "{r:?}");
    assert_eq!(r.rollbacks, [0, 0], "{r:?}");
    assert_eq!(r.confirmed, r.adopted, "{r:?}");
    assert!(r.adopted.iter().all(|n| *n >= 9), "{r:?}");
    assert_eq!((r.expired.as_slice(), r.extra_bodies), (&[0, 0][..], 0));
    // The server: no step before the body, none in the tick it is made, one a tick after.
    let g = 9.81_f32 * DT as f32;
    let mut oldest = 0;
    for ((_, key, tick), gr) in &r.server.0 {
        let age = tick - u64::from(*key);
        oldest = oldest.max(age);
        let steps = (-gr.vy / g).round() as u64;
        assert_eq!(steps, age.saturating_sub(ARM), "age {age}: {gr:?}");
    }
    assert!(oldest >= ARM + 30, "{oldest}");
    assert_made_at_rest(&r.made_server.0, f64::from(GRENADE_UP), ARM);
    assert_made_alike(&r);
}

/// NETC-22 when the prediction is wrong: the server spawns every grenade a metre above its
/// client's copy, so each spawn is re-simulated with the server's entity in the copy's place and
/// its state written at its tick. The body goes with the server's entity: no client ever holds a
/// second body for a grenade or one with no entity, and from the correction on its history is
/// what the server simulated.
#[test]
fn a_wrong_predicted_grenade_is_corrected_with_one_body() {
    let r = grenade_run(0.0, 1.0, Throw::default());
    println!("{r:?}");
    assert!(r.first.1 > 100, "{r:?}");
    assert!(r.late.0 >= 150, "{r:?}");
    assert_eq!(r.late.1, 0, "{r:?}");
    // One rollback a grenade: the re-simulation that puts the server's entity in.
    assert_eq!(r.rollbacks, r.confirmed, "{r:?}");
    assert_eq!(r.adopted, [0, 0], "{r:?}");
    assert!(r.confirmed.iter().all(|n| *n >= 9), "{r:?}");
    assert_eq!(r.extra_bodies, 0, "{r:?}");
    assert_eq!(r.expired, [0, 0], "{r:?}");
}

/// NETC-22 on a link that loses one packet in five: spawns are adopted or re-simulated as the
/// server's states arrive. Each grenade has one body, no body is without its entity, and a
/// client rolls back at most once for each grenade it could not adopt in place.
#[test]
fn a_predicted_grenade_keeps_one_body_on_a_lossy_link() {
    let r = grenade_run(0.2, 0.0, Throw::default());
    println!("{r:?}");
    assert!(r.history.0 >= 400, "{r:?}");
    // No grenade ever has two bodies at once, and no body is without its entity.
    assert_eq!((r.history.1, r.extra_bodies), (0, 0), "{r:?}");
    // A copy expires exactly when its server entity was not on the client the spawn wait past
    // its key. The wait covers one resend past the round trip (NETC-48); on this 60 ms round
    // trip one resend lands within the ring's 16 ticks anyway (9 to 14 ticks late here), so
    // the copies that expire are the ones whose spawn needed more resends or waited behind a
    // lost older message on the ordered channel (31 and 49 ticks late on this seed, the
    // second after its grenade's life). `a_predicted_spawn_outwaits_one_resend_on_a_long_route`
    // shows the wait covering one resend where the ring does not.
    assert_eq!(r.expired, r.late_spawns, "{r:?}");
    assert!(r.confirmed.iter().all(|n| *n >= 9), "{r:?}");
    // Only grenade corrections count here: at 20% loss the pawn's lost inputs correct it too.
    for i in 0..2 {
        assert!(
            r.grenade_rollbacks[i] <= r.confirmed[i] - r.adopted[i],
            "{r:?}"
        );
    }
}

/// NETC-48: on a route whose resend timeout is past the history ring, a grenade whose spawn
/// needed one reliable resend reaches its client after the ring's window, which expired its
/// copy under NETC-07. The wait, one resend past the round trip from the connection's RTO,
/// keeps every copy until its server entity arrives.
#[test]
fn a_predicted_spawn_outwaits_one_resend_on_a_long_route() {
    let r = grenade_run_on(LONG_ROUTE_MS, LONG_ROUTE_LOSS, 0.0, Throw::default());
    println!("{r:?}");
    // The ring's window would have expired at least one copy here.
    assert!(r.ring_late.iter().sum::<u64>() > 0, "{r:?}");
    assert_eq!(r.expired, [0, 0], "{r:?}");
    assert_eq!(r.late_spawns, [0, 0], "{r:?}");
    assert_eq!(r.extra_bodies, 0, "{r:?}");
    assert!(r.confirmed.iter().all(|n| *n >= 9), "{r:?}");
}

/// NETC-22: re-simulating from before a grenade's spawn replays it exactly, while it is the
/// client's own copy and after the server's entity has taken its place. The spawn finds the
/// body still here and puts it back at its spawn pose, at rest, held out of the spawn tick's
/// step: what the system after the step sees of it in the spawn tick is what it saw of the new
/// body, and the replay leaves the history and every predicted body's pose and velocity as they
/// were.
#[test]
fn a_replay_from_before_a_grenades_spawn_is_identical() {
    let mut s = grenade_scene(0.0, 0.0, Throw::default());
    s.connect();
    s.own();
    s.frames(240);
    let mut replayed = [0u32; 2];
    for _ in 0..400 {
        s.frames(1);
        s.clients[0]
            .netcode
            .inspect(|p, w, inputs| {
                let Some(newest) = p.newest_tick() else {
                    return;
                };
                let Some((e, key, copy)) = predicted(w).into_iter().find_map(|e| {
                    w.get::<Grenade>(e)?;
                    match (w.get::<PredictedSpawn>(e), w.get::<SpawnKey>(e)) {
                        (Some(k), _) => Some((e, k.key, true)),
                        (None, Some(k)) => Some((e, k.key, false)),
                        (None, None) => None,
                    }
                }) else {
                    return;
                };
                // Once as the copy, five ticks old, and once as the server's entity, at twelve.
                if newest != u64::from(key) + if copy { 5 } else { 12 } {
                    return;
                }
                let made = |w: &World| -> Vec<BodySeen> {
                    let log = w.resource::<BodyLog>().unwrap();
                    log.made.iter().filter(|m| m.key == key).copied().collect()
                };
                let first = made(w);
                assert_eq!(first.len(), 1, "made once so far: {first:?}");
                let key = u64::from(key);
                let history = |p: &euc_netcode::PredictionClient| -> Vec<Option<Grenade>> {
                    (key..=newest)
                        .map(|t| p.predicted_at::<Grenade>(e, t))
                        .collect()
                };
                // Every predicted body's pose and velocity.
                let hash = |w: &World| {
                    let physics = w.resource::<PhysicsWorld>().unwrap();
                    let bodies = physics.bodies();
                    bodies
                        .into_iter()
                        .filter(|b| {
                            let e = physics.body_entity(*b).unwrap();
                            w.get::<Predicted>(e).is_some()
                        })
                        .map(|b| {
                            (
                                physics.body_pose(b).unwrap(),
                                physics.body_velocity(b).unwrap(),
                            )
                        })
                        .collect::<Vec<_>>()
                };
                let before = (history(p), *w.get::<Grenade>(e).unwrap(), hash(w));
                assert!(before.0.iter().all(Option::is_some), "{before:?}");
                assert!(before.1.vy < -0.5, "{before:?}");
                assert_eq!(
                    p.resimulate(w, inputs, key - 1),
                    Some((newest - key + 1) as u32)
                );
                let after = (history(p), *w.get::<Grenade>(e).unwrap(), hash(w));
                assert_eq!(after, before, "copy {copy}, key {key}");
                // The body put back for the replay was seen as the new one was.
                let again = made(w);
                assert_eq!(again, [first[0], first[0]], "copy {copy}, key {key}");
                w.resource_mut::<BodyLog>().unwrap().made.pop();
                replayed[usize::from(copy)] += 1;
            })
            .unwrap();
    }
    assert!(replayed[0] >= 3 && replayed[1] >= 3, "{replayed:?}");
}

/// NETC-24: the server despawns a predicted grenade with a body, and a rollback to a tick before
/// the despawn follows. The grenade's body is gone, so it is left out of the restore and counted
/// in `bodies_gone`; every other predicted body is restored to its state at that tick, so the
/// re-simulation ends where the prediction already was, as in a run that never held the body.
#[test]
fn a_rollback_past_a_despawned_body_restores_the_bodies_still_here() {
    let mut s = grenade_scene(0.0, 0.0, Throw::default());
    s.connect();
    s.own();
    s.frames(240);
    let mut seen: Vec<(BodyHandle, u64)> = Vec::new();
    let mut checked = 0u32;
    for _ in 0..400 {
        s.frames(1);
        s.clients[0]
            .netcode
            .inspect(|p, w, inputs| {
                let Some(newest) = p.newest_tick() else {
                    return;
                };
                let body_of =
                    |w: &World, e: Entity| w.resource::<PhysicsWorld>().unwrap().body_of(e);
                // The bodies of predicted grenades: the newest tick each was predicted at. A
                // predicted despawn only takes `Predicted` off; the body goes when the server's
                // despawn arrives (an adopted copy's body goes on with the server's entity).
                let mut gone = Vec::new();
                {
                    let physics = w.resource::<PhysicsWorld>().unwrap();
                    seen.retain(|(b, t)| {
                        let here = physics.contains_body(*b);
                        if !here {
                            gone.push(*t);
                        }
                        here
                    });
                }
                for e in predicted(w) {
                    let Some(b) = body_of(w, e).filter(|_| w.get::<Grenade>(e).is_some()) else {
                        continue;
                    };
                    match seen.iter_mut().find(|(s, _)| *s == b) {
                        Some((_, t)) => *t = newest,
                        None => seen.push((b, newest)),
                    }
                }
                // The newest tick a despawned grenade was seen at, if a rollback can reach it.
                let Some(from) = gone.into_iter().max().filter(|t| newest - t < 20) else {
                    return;
                };
                let from = from - 1;
                // Every predicted body's pose and velocity, and how many of them move.
                let hash = |w: &World| {
                    let physics = w.resource::<PhysicsWorld>().unwrap();
                    physics
                        .bodies()
                        .into_iter()
                        .filter(|b| {
                            let e = physics.body_entity(*b).unwrap();
                            w.get::<Predicted>(e).is_some()
                        })
                        .map(|b| {
                            (
                                physics.body_pose(b).unwrap(),
                                physics.body_velocity(b).unwrap(),
                            )
                        })
                        .collect::<Vec<_>>()
                };
                let before = hash(w);
                let moving = before.iter().filter(|(_, (v, _))| v.length() > 0.5).count();
                if moving == 0 {
                    return;
                }
                let gone_before = p.stats().bodies_gone;
                assert_eq!(p.resimulate(w, inputs, from), Some((newest - from) as u32));
                assert!(
                    p.stats().bodies_gone > gone_before,
                    "the despawned body is counted"
                );
                assert_eq!(hash(w), before, "from {from}, newest {newest}");
                checked += 1;
            })
            .unwrap();
    }
    assert!(checked >= 3, "{checked} despawns rolled back past");
}

/// The first `ticks` frames after the pawns are owned: the server's state of client 0's pawn
/// at each tick, what client 0's history first held for it at each tick, and the tick of the
/// first throw.
fn pawn_run(
    throw: Throw,
    ticks: u32,
) -> (
    std::collections::BTreeMap<u64, PawnState>,
    std::collections::BTreeMap<u64, PawnState>,
    Option<u64>,
) {
    let mut s = grenade_scene(0.0, 0.0, throw);
    s.connect();
    s.own();
    let (mut server, mut client) = (
        std::collections::BTreeMap::new(),
        std::collections::BTreeMap::new(),
    );
    let mut thrown: Option<u64> = None;
    for _ in 0..ticks {
        s.frames(1);
        let tick = s.server.clock().tick().0;
        {
            let mut w = s.server_world.lock().unwrap();
            server.insert(tick, *w.get::<PawnState>(s.pawns[0]).unwrap());
            let first = w
                .query::<&SpawnKey>()
                .iter(&w)
                .map(|k| u64::from(k.key))
                .min();
            thrown = thrown.or(first);
        }
        s.clients[0]
            .netcode
            .inspect(|p, w, _| {
                let Some(newest) = p.newest_tick() else {
                    return;
                };
                // A frame can predict more than one tick: the history's first word on each.
                for e in predicted(w) {
                    if w.get::<PawnState>(e).is_none() {
                        continue;
                    }
                    for tick in newest.saturating_sub(3)..=newest {
                        if let Some(state) = p.predicted_at::<PawnState>(e, tick) {
                            client.entry(tick).or_insert(state);
                        }
                    }
                }
            })
            .unwrap();
    }
    (server, client, thrown)
}

/// NETC-22, held means disabled: a grenade is spawned inside its thrower's body. In the spawn
/// tick the thrower's state, on the server and in its client's prediction, is exactly what it
/// is in a run where nobody throws: nothing collides with a held body. From the tick after,
/// the two bodies push each other apart.
#[test]
fn a_held_grenade_does_not_touch_a_body_at_its_spawn_point() {
    // By tick 180 every client predicts its pawn and the server simulates it from its input.
    let inside = Throw {
        at_pawn: true,
        from: 180,
        ..Throw::default()
    };
    let nobody = Throw {
        none: true,
        ..Throw::default()
    };
    let (server, client, thrown) = pawn_run(inside, 260);
    let (server_alone, client_alone, none) = pawn_run(nobody, 260);
    assert_eq!(none, None);
    let at = thrown.expect("a throw");
    for (name, with, alone) in [
        ("server", &server, &server_alone),
        ("client", &client, &client_alone),
    ] {
        let mut same = 0;
        for tick in at - 20..=at {
            assert_eq!(with.get(&tick), alone.get(&tick), "{name}, tick {tick}");
            same += u32::from(with.contains_key(&tick));
        }
        assert_eq!(same, 21, "{name}");
        let pushed = (at + 1..=at + 10).any(|tick| with[&tick] != alone[&tick]);
        assert!(pushed, "{name}: the grenade is solid from the tick after");
    }
}

/// NETC-22, a spawn the re-simulation does not repeat: client 0 throws a grenade the server
/// never does, inside its own pawn, then replays from before the throw without it. The copy
/// takes part in no step of the replay: its body neither moves nor is made again, and the pawn
/// is replayed as the server simulated it, with nothing in its way. The copy goes with the
/// replay and its body at the next sync. Client 1's copy waits and expires. Both clients are
/// left with the bodies they had, each with its entity.
#[test]
fn a_spawn_a_replay_does_not_repeat_leaves_no_body() {
    // By tick 180 every client predicts its pawn and the server simulates it from its input.
    let inside = Throw {
        at_pawn: true,
        from: 180,
        ..Throw::default()
    };
    let nobody = Throw {
        none: true,
        ..Throw::default()
    };
    let mut s = grenade_scene(0.0, 0.0, inside);
    s.server_world.lock().unwrap().insert_resource(nobody);
    s.connect();
    s.own();
    let count = |s: &Scene, i: usize| {
        let mut w = s.clients[i].world.lock().unwrap();
        let grenades = w.query_filtered::<Entity, With<Grenade>>().iter(&w).count();
        let physics = w.resource::<PhysicsWorld>().unwrap();
        let bodies = physics.bodies();
        for b in &bodies {
            let e = physics.body_entity(*b).expect("a body with no entity");
            assert!(w.get::<PawnState>(e).is_some() || w.get::<Grenade>(e).is_some());
        }
        (bodies.len(), grenades)
    };
    let base = [count(&s, 0), count(&s, 1)];
    assert_eq!((base[0].1, base[1].1), (0, 0));
    let mut server_pawn = std::collections::BTreeMap::new();
    let mut replayed: Option<(u64, Vec<PawnState>)> = None;
    for _ in 0..400 {
        s.frames(1);
        let tick = s.server.clock().tick().0;
        let pawn = *s
            .server_world
            .lock()
            .unwrap()
            .get::<PawnState>(s.pawns[0])
            .unwrap();
        server_pawn.insert(tick, pawn);
        if replayed.is_some() {
            continue;
        }
        replayed = s.clients[0]
            .netcode
            .inspect(|p, w, inputs| {
                let newest = p.newest_tick()?;
                let (copy, key) = predicted(w).into_iter().find_map(|e| {
                    w.get::<Grenade>(e)?;
                    Some((e, u64::from(w.get::<PredictedSpawn>(e)?.key)))
                })?;
                if newest != key + 5 {
                    return None;
                }
                let pawn = predicted(w)
                    .into_iter()
                    .find(|e| w.get::<PawnState>(*e).is_some())
                    .unwrap();
                let body = body(w, copy).expect("the copy's body");
                let y = |w: &World| {
                    let physics = w.resource::<PhysicsWorld>().unwrap();
                    physics.body_pose(body).unwrap().0 .0.y
                };
                let was = y(w);
                assert!(was < 0.0, "it had fallen: {was}");
                let log = w.resource_mut::<BodyLog>().unwrap();
                log.made.clear();
                log.heights.clear();
                w.insert_resource(nobody);
                assert_eq!(p.resimulate(w, inputs, key - 1), Some(6));
                // In no step: where it was after every replayed tick, and not made again.
                let log = w.resource::<BodyLog>().unwrap();
                assert!(log.made.is_empty(), "{:?}", log.made);
                let heights: Vec<(u64, f64)> = log.heights.iter().map(|h| (h.0, h.2)).collect();
                let held: Vec<(u64, f64)> = (key..=newest).map(|t| (t, was)).collect();
                assert_eq!(heights, held);
                assert_eq!(y(w), was);
                // The copy went with the replay.
                assert!(w.get::<Grenade>(copy).is_none());
                let history = (key..=newest)
                    .map(|t| p.predicted_at::<PawnState>(pawn, t).unwrap())
                    .collect();
                Some((key, history))
            })
            .unwrap();
        if replayed.is_some() {
            // Client 1 throws no more either; the copy it has waits for a server entity.
            s.clients[1].world.lock().unwrap().insert_resource(nobody);
            assert_eq!(count(&s, 1), (base[1].0 + 1, 1));
        }
    }
    let (key, history) = replayed.expect("a replay");
    // The pawn, replayed with the copy out of prediction, went where the server's went.
    for (i, mine) in history.iter().enumerate() {
        let theirs = server_pawn[&(key + i as u64)];
        assert!(
            (mine.x - theirs.x).abs() < 0.002 && (mine.z - theirs.z).abs() < 0.002,
            "tick {}: {mine:?} {theirs:?}",
            key + i as u64
        );
    }
    assert_eq!([count(&s, 0), count(&s, 1)], base);
    let expired = |i: usize| {
        s.clients[i]
            .netcode
            .inspect(|p, _, _| p.stats().spawns_expired)
            .unwrap()
    };
    assert_eq!((expired(0), expired(1)), (0, 1));
}

/// NETC-22: a keyed spawn made while `SpawnKey` is not registered with replication is counted
/// (and an error is logged at the first), on the server and on the client. With it registered
/// the count stays 0.
#[test]
fn a_keyed_spawn_without_spawn_key_registered_is_counted() {
    let run = |unregistered: bool| {
        NO_SPAWN_KEY.set(unregistered);
        let mut s = grenade_scene(0.0, 0.0, Throw::default());
        NO_SPAWN_KEY.set(false);
        s.connect();
        s.own();
        s.frames(200);
        let check = |w: &Arc<Mutex<World>>| *w.lock().unwrap().resource::<SpawnKeyCheck>().unwrap();
        (check(&s.server_world), check(&s.clients[0].world))
    };
    let (server, client) = run(false);
    assert!(server.registered && client.registered);
    assert_eq!(
        (server.unregistered_spawns, client.unregistered_spawns),
        (0, 0)
    );
    let (server, client) = run(true);
    assert!(!server.registered && !client.registered);
    assert!(server.unregistered_spawns >= 2, "{server:?}");
    assert!(client.unregistered_spawns >= 1, "{client:?}");
}

/// NETC-22: only a client's world lets a body move to another entity. The server plugin leaves
/// its world refusing, so no server body or rewind record is ever rewritten.
#[test]
fn only_a_clients_world_lets_a_body_move_to_another_entity() {
    let s = Scene::new(0.0, [None, None], true);
    let mut w = s.server_world.lock().unwrap();
    let spare = w.spawn();
    let physics = w.resource_mut::<PhysicsWorld>().unwrap();
    assert!(!physics.allow_rebind());
    assert!(matches!(
        physics.rebind_entity(s.pawns[0], spare, None, None),
        Err(PhysicsError::RebindNotAllowed)
    ));
    assert_eq!(
        physics.body_entity(physics.body_of(s.pawns[0]).unwrap()),
        Some(s.pawns[0])
    );
    for c in &s.clients {
        let w = c.world.lock().unwrap();
        assert!(w.resource::<PhysicsWorld>().unwrap().allow_rebind());
    }
}

/// NETC-22 with REND-17: the server's entity takes the copy's previous pose with its body.
/// Each client runs two frames a tick with tick interpolation installed, so every other frame
/// has no tick and draws about half way between the last two ticks' poses (at the frame's
/// `TickAlpha`). A falling grenade is drawn
/// there on every such frame, the frames on which the server's entity took the copy's place
/// included: it does not jump ahead to its current pose.
#[test]
fn an_adopted_grenade_is_drawn_between_ticks_where_its_copy_was() {
    let mut s = grenade_scene(0.0, 0.0, Throw::default());
    for c in &mut s.clients {
        c.app
            .add_plugin(&TickInterpolationPlugin::new(Arc::clone(&c.world)))
            .unwrap();
    }
    s.connect();
    s.own();
    s.frames(120);
    // (frames with no tick checked, those among them on which the copy was replaced)
    let mut checked = (0u32, 0u32);
    let mut last: Option<(u64, u32, bool)> = None;
    for _ in 0..600 {
        s.server.step_frames(1, DT);
        for half in 0..2 {
            for (i, c) in s.clients.iter_mut().enumerate() {
                c.app.step_frames(1, DT / 2.0);
                if i != 0 {
                    continue;
                }
                c.netcode
                    .inspect(|p, w, _| {
                        let Some(newest) = p.newest_tick() else {
                            return;
                        };
                        let Some((e, key, copy)) = predicted(w).into_iter().find_map(|e| {
                            w.get::<Grenade>(e)?;
                            let copy = w.get::<PredictedSpawn>(e).is_some();
                            Some((e, grenade_key(w, e)?, copy))
                        }) else {
                            last = None;
                            return;
                        };
                        let was = last.replace((newest, key, copy));
                        // A frame with no tick, on a grenade that has fallen for two ticks.
                        let Some((before, was_key, was_copy)) = was else {
                            return;
                        };
                        if before != newest || was_key != key || newest < u64::from(key) + 3 {
                            return;
                        }
                        let y = |t: u64| f64::from(p.predicted_at::<Grenade>(e, t).unwrap().y);
                        // About a half; netcode's clock steering moves it. A frame drawn
                        // within a tenth of the current pose could not show a jump to it.
                        let alpha = f64::from(w.resource::<TickAlpha>().unwrap().0);
                        if alpha > 0.9 {
                            return;
                        }
                        let between = y(newest - 1) + (y(newest) - y(newest - 1)) * alpha;
                        let drawn = drawn_transform(w, e).unwrap().position.0.y;
                        let replaced = was_copy && !copy;
                        assert!(
                            (drawn - between).abs() < 1e-4,
                            "half {half}, tick {newest}, key {key}, replaced {replaced}: drawn \
                             {drawn}, between {between}, current {}",
                            y(newest)
                        );
                        checked.0 += 1;
                        checked.1 += u32::from(replaced);
                    })
                    .unwrap();
            }
        }
    }
    assert!(checked.0 >= 150 && checked.1 >= 5, "{checked:?}");
}

/// Kept out of a [`GrenadeRun`]'s debug print.
struct Quiet<T>(T);

impl<T> std::fmt::Debug for Quiet<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("..")
    }
}

/// What [`grenade_run`] measured over 600 ticks.
#[derive(Debug)]
struct GrenadeRun {
    /// (compared, different): each client's first prediction of a grenade at a tick against the
    /// server's grenade at that tick.
    first: (u32, usize),
    /// The same for what the client's history last held for the tick.
    history: (u32, usize),
    /// The history again, for the last ten ticks of each grenade's life only.
    late: (u32, usize),
    /// Grenade server states the clients compared, and those that came back `Corrected`.
    states: usize,
    corrected: usize,
    rollbacks: Vec<u64>,
    adopted: Vec<u64>,
    confirmed: Vec<u64>,
    expired: Vec<u64>,
    /// Rollbacks that corrected a grenade; the rest corrected only other entities.
    grenade_rollbacks: Vec<u64>,
    /// Server grenades not on their client in a frame the client's spawn wait past their key
    /// (NETC-48): each one's predicted copy expires.
    late_spawns: Vec<u64>,
    /// The same against the history ring's window: the copies NETC-07's fixed window expired.
    ring_late: Vec<u64>,
    /// Bodies, summed over frames, with no pawn or grenade behind them, or second for a key.
    extra_bodies: u32,
    /// Grenades the server saw moving upwards.
    bounced: usize,
    worst: Vec<((usize, u32, u64), f32, f32)>,
    /// The server's grenades by (client, key, tick).
    server: Quiet<std::collections::BTreeMap<(usize, u32, u64), Grenade>>,
    /// What each side's system after the step saw of each body in the tick it was made.
    made_server: Quiet<Vec<BodySeen>>,
    made_clients: Quiet<Vec<Vec<BodySeen>>>,
}

/// The grenade scene (NETC-20) on a link with `loss`, measured. The server spawns each grenade
/// `lift` metres above where its client predicts it.
fn grenade_run(loss: f32, lift: f32, throw: Throw) -> GrenadeRun {
    grenade_run_on(30.0, loss, lift, throw)
}

/// [`grenade_run`] on links of `latency_ms` one way.
fn grenade_run_on(latency_ms: f32, loss: f32, lift: f32, throw: Throw) -> GrenadeRun {
    use std::collections::BTreeMap;
    let mut s = grenade_scene_on(latency_ms, loss, lift, throw);
    s.connect();
    s.own();
    s.frames(240);
    take_log(&s.server_world);
    for c in &s.clients {
        take_log(&c.world);
    }
    let stats = |s: &Scene, i: usize| {
        s.clients[i]
            .netcode
            .inspect(|p, _, _| p.stats().clone())
            .unwrap()
    };
    let before: Vec<_> = (0..2).map(|i| stats(&s, i)).collect();
    // (client, key, tick): the server's grenade, the client's first prediction of that tick, and
    // what its history last held for it.
    let mut server: BTreeMap<(usize, u32, u64), Grenade> = BTreeMap::new();
    let mut first: BTreeMap<(usize, u32, u64), Grenade> = BTreeMap::new();
    let mut last: BTreeMap<(usize, u32, u64), Grenade> = BTreeMap::new();
    let mut outcomes: BTreeMap<(usize, u32, u64), ServerStateOutcome> = BTreeMap::new();
    let mut extra_bodies = 0u32;
    let conns: Vec<_> = (0..2).map(|i| s.conn(i).unwrap()).collect();
    // The history ring's window: NETC-07 expired a predicted spawn in the first frame whose heard
    // server tick was a window past its key while its server entity had not reached the client.
    // NETC-48 waits the client's `spawn_wait_ticks` instead, read each frame.
    let window = s.clients[0]
        .netcode
        .inspect(|p, _, _| p.config().ring_ticks() as u64)
        .unwrap();
    // (client, key) -> the server entity's net id; and those that were not on the client in a
    // frame a window past their key.
    let mut nets = BTreeMap::new();
    let mut arrived: std::collections::BTreeSet<(usize, u32)> = Default::default();
    let mut late_keys: std::collections::BTreeSet<(usize, u32)> = Default::default();
    let mut ring_late: std::collections::BTreeSet<(usize, u32)> = Default::default();
    let mut rollbacks_seen: Vec<u64> = (0..2)
        .map(|i| {
            s.clients[i]
                .netcode
                .inspect(|p, _, _| p.stats().rollbacks)
                .unwrap()
        })
        .collect();
    let mut grenade_rollbacks = vec![0u64; 2];
    for _ in 0..600 {
        s.frames(1);
        let tick = s.server.clock().tick().0;
        {
            let mut w = s.server_world.lock().unwrap();
            let live: Vec<(Entity, u32, Owner, Grenade)> = w
                .query::<(Entity, &SpawnKey, &Owner, &Grenade)>()
                .iter(&w)
                .map(|(e, k, o, g)| (e, k.key, *o, *g))
                .collect();
            let core = s.server_core.lock().unwrap();
            for (e, key, owner, g) in live {
                let i = conns.iter().position(|c| *c == owner.0).unwrap();
                server.insert((i, key, tick), g);
                if let Some(net) = core.net_entity(e) {
                    nets.entry((i, key)).or_insert(net);
                }
            }
        }
        for (i, c) in s.clients.iter().enumerate() {
            // Rollbacks this frame, by what was mismatched: a grenade, or only other entities
            // (the pawn, whose inputs a lossy link loses).
            let (n, names) = c
                .netcode
                .inspect(|p, _, _| {
                    (
                        p.stats().rollbacks,
                        p.last_report().components_mismatched.clone(),
                    )
                })
                .unwrap();
            let new = n - rollbacks_seen[i];
            rollbacks_seen[i] = n;
            if new > 0 {
                let grenade = names.iter().any(|name| name.ends_with("Grenade"));
                if grenade {
                    grenade_rollbacks[i] += new;
                }
            }
            let wait = c.netcode.inspect(|p, _, _| p.spawn_wait_ticks()).unwrap();
            let core = c.core.lock().unwrap();
            let heard = core.server_tick().unwrap_or(0);
            for (&(ci, key), &net) in &nets {
                if ci != i || arrived.contains(&(ci, key)) {
                    continue;
                }
                if core.map().entity(net).is_some() {
                    arrived.insert((ci, key));
                    continue;
                }
                if u64::from(key) + window <= heard {
                    ring_late.insert((ci, key));
                }
                if u64::from(key) + wait <= heard {
                    late_keys.insert((ci, key));
                }
            }
        }
        for (i, c) in s.clients.iter().enumerate() {
            c.netcode
                .inspect(|p, w, _| {
                    let Some(newest) = p.newest_tick() else {
                        return;
                    };
                    // A body with no pawn or grenade behind it, or two bodies for one key. The
                    // platform is the scene's.
                    let physics = w.resource::<PhysicsWorld>().unwrap();
                    let owners: Vec<Option<Entity>> = physics
                        .bodies()
                        .into_iter()
                        .filter(|b| physics.body_kind(*b) != Some(BodyKind::Static))
                        .map(|b| physics.body_entity(b))
                        .collect();
                    let mut keys = Vec::new();
                    for e in owners {
                        let Some(e) = e else {
                            extra_bodies += 1;
                            continue;
                        };
                        let key = grenade_key(w, e);
                        match (w.get::<Grenade>(e), key) {
                            (Some(_), Some(key)) if keys.contains(&key) => extra_bodies += 1,
                            (Some(_), Some(key)) => keys.push(key),
                            (Some(_), None) => extra_bodies += 1,
                            (None, _) if w.get::<PawnState>(e).is_none() => extra_bodies += 1,
                            (None, _) => {}
                        }
                    }
                    for e in predicted(w) {
                        let Some(g) = w.get::<Grenade>(e).copied() else {
                            continue;
                        };
                        let Some(key) = grenade_key(w, e) else {
                            continue;
                        };
                        first.entry((i, key, newest)).or_insert(g);
                        for t in u64::from(key)..=newest {
                            if let Some(g) = p.predicted_at::<Grenade>(e, t) {
                                last.insert((i, key, t), g);
                            }
                        }
                        if let Some(st) = w.get::<ServerStateTick>(e).copied() {
                            outcomes.insert((i, key, st.tick), st.outcome);
                        }
                    }
                })
                .unwrap();
        }
    }
    let differs = |a: &Grenade, b: &Grenade| {
        (a.x - b.x).abs() > 0.002
            || (a.y - b.y).abs() > 0.002
            || (a.z - b.z).abs() > 0.002
            || (a.vy - b.vy).abs() > 0.02
    };
    let mut worst = Vec::new();
    let mut judge = |mine: &BTreeMap<(usize, u32, u64), Grenade>, from: u64| {
        let mut compared = 0u32;
        let mut wrong = 0usize;
        for (k, sg) in &server {
            if k.2 < u64::from(k.1) + from {
                continue;
            }
            if let Some(cg) = mine.get(k) {
                compared += 1;
                if differs(sg, cg) {
                    wrong += 1;
                    if worst.len() < 6 {
                        worst.push((*k, sg.y, cg.y));
                    }
                }
            }
        }
        (compared, wrong)
    };
    let first = judge(&first, 0);
    let history = judge(&last, 0);
    let late = judge(&last, throw.life - 10);
    let after: Vec<_> = (0..2).map(|i| stats(&s, i)).collect();
    let d = |f: fn(&euc_netcode::PredictionStats) -> u64| -> Vec<u64> {
        (0..2).map(|i| f(&after[i]) - f(&before[i])).collect()
    };
    let mut up: Vec<(usize, u32)> = server
        .iter()
        .filter(|(_, g)| g.vy > 0.5)
        .map(|(k, _)| (k.0, k.1))
        .collect();
    up.dedup();
    GrenadeRun {
        first,
        history,
        late,
        states: outcomes.len(),
        corrected: outcomes
            .values()
            .filter(|o| **o == ServerStateOutcome::Corrected)
            .count(),
        rollbacks: d(|s| s.rollbacks),
        adopted: d(|s| s.spawns_adopted),
        confirmed: d(|s| s.spawns_confirmed),
        expired: d(|s| s.spawns_expired),
        grenade_rollbacks,
        late_spawns: (0..2)
            .map(|i| late_keys.iter().filter(|(c, _)| *c == i).count() as u64)
            .collect(),
        ring_late: (0..2)
            .map(|i| ring_late.iter().filter(|(c, _)| *c == i).count() as u64)
            .collect(),
        extra_bodies,
        bounced: up.len(),
        worst,
        server: Quiet(server),
        made_server: Quiet(take_log(&s.server_world).made),
        made_clients: Quiet(s.clients.iter().map(|c| take_log(&c.world).made).collect()),
    }
}

/// Review R2 (NETC-46): a client refuses a delay multiplier whose `delay_max × m` passes its
/// history or, at the worst case of a state every tick, its buffer of 8 × ⌈m⌉ states; a live
/// ceiling past either is held down to it, and each hold counted.
#[test]
fn a_multiplier_past_the_buffer_or_history_is_refused_and_a_live_ceiling_held() {
    use euc_reflect::settings::{Catalogue, ModuleSettings, SettingValue, Values};
    let net = LoopbackNet::new();
    let mut port = 43_000u16;
    let mut client = |m: f32, max_rewind_ms: u32, delay_max_ms: f32| {
        port += 1;
        let endpoint =
            Endpoint::loopback(EndpointDesc::client(PROTOCOL, layout()), &net, addr(port)).unwrap();
        let mut world = World::new(WorldDesc::default());
        PhysicsPlugin::new(physics_desc(true))
            .with_step_mode(StepMode::External)
            .install(&mut world)
            .unwrap();
        let reg = registry(&mut world);
        let host = ReplicationHost::new(
            Arc::new(Mutex::new(world)),
            Arc::new(Mutex::new(endpoint)),
            Arc::default(),
            reg,
        )
        .unwrap();
        let replication = ReplicationPlugin::new(NetRole::Client, host).unwrap();
        let mut p = prediction();
        p.interpolation_options::<Npc>(euc_netcode::InterpOptions {
            delay_multiplier: m,
            ..euc_netcode::InterpOptions::default()
        })
        .unwrap();
        let mut config = NetcodeConfig::default();
        config.prediction.max_rewind_ms = max_rewind_ms;
        config.interpolation.delay_max_ms = delay_max_ms;
        NetcodeClientPlugin::new(
            &replication,
            p,
            schema(),
            |_: &InputRequest, _: &mut InputFrame| false,
            config,
        )
    };
    // 3× at 60 Hz: a buffer of 24 states holds 23 ticks, 127.8 ms of delay; the history of
    // 1000 ms holds 333 ms. 200 ms is refused by the buffer, 120 ms taken.
    let buffer = client(3.0, 1000, 200.0).unwrap_err().to_string();
    assert!(buffer.contains("than their buffer holds"), "{buffer}");
    // 4× within its 32 states (129 ms) but past a 250 ms history (62.5 ms): refused by that.
    let history = client(4.0, 250, 100.0).unwrap_err().to_string();
    assert!(history.contains("netcode.max_rewind_ms"), "{history}");
    let plugin = client(3.0, 1000, 120.0).unwrap();
    // A live 200 ms ceiling is held at the buffer's, counted; 100 ms is taken as it is.
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../../../docs/game-engine/modules/networking/prediction-lag-compensation.settings.ron"
    );
    let module = ModuleSettings::from_ron(&std::fs::read_to_string(path).unwrap()).unwrap();
    let catalogue = Catalogue::new(vec![module]);
    let c = plugin.handle();
    let live = |max: i64| {
        let mut values = Values::new();
        values.set("netcode.interp_delay_max_ms", SettingValue::Int(max));
        c.apply_settings(&catalogue.resolve(&values, None));
        c.inspect(|_, w, _| {
            let clock = w.resource::<InterpolationClock>().unwrap();
            (clock.config().delay_max_ms, clock.stats().delay_max_clamped)
        })
        .unwrap()
    };
    let (held, clamped) = live(200);
    assert!((held - 23.0 * 1000.0 / 180.0).abs() < 1e-3, "{held}");
    assert_eq!(clamped, 1);
    assert_eq!(live(100), (100.0, 1));
    // Its buffers are sized for it: 24 states.
    assert_eq!(
        c.inspect(|_, w, _| w
            .resource::<InterpolationClock>()
            .unwrap()
            .buffer_states_of(<Npc as euc_replication::Replicated>::NAME))
            .unwrap(),
        24
    );
}

/// TRAN-54: IO threads with inboxes for 60 ticks a second drop datagrams on a server at 30, so it does
/// not start, and says what to set. An endpoint with no IO threads has no inboxes.
#[test]
fn a_server_with_inboxes_for_a_faster_tick_is_refused() {
    let server = |io_backend, server_tick_hz| {
        let mut world = World::new(WorldDesc::default());
        PhysicsPlugin::new(PhysicsWorldDesc {
            tick_hz: 30,
            ..physics_desc(true)
        })
        .install(&mut world)
        .unwrap();
        let reg = registry(&mut world);
        let mut desc = EndpointDesc::server(PROTOCOL, layout(), server_key());
        desc.config.io_backend = io_backend;
        desc.config.server_tick_hz = server_tick_hz;
        let endpoint = Endpoint::bind_udp(desc, "127.0.0.1:0".parse().unwrap()).unwrap();
        let host = ReplicationHost::new(
            Arc::new(Mutex::new(world)),
            Arc::new(Mutex::new(endpoint)),
            Arc::default(),
            reg,
        )
        .unwrap();
        let replication = ReplicationPlugin::new(NetRole::DedicatedServer, host).unwrap();
        NetcodeServerPlugin::new(
            &replication,
            prediction(),
            schema(),
            Arc::new(Mutex::new(START)),
            NetcodeConfig::at_tick_hz(30),
        )
        .map(|_| ())
        .map_err(|e| e.to_string())
    };
    let refused = server(IoBackend::Batched, 60).unwrap_err();
    assert!(refused.contains("server_tick_hz to 30"), "{refused}");
    assert_eq!(server(IoBackend::Batched, 30), Ok(()));
    assert_eq!(server(IoBackend::Portable, 60), Ok(()));
}

/// Install refuses a client world whose physics steps itself, and rates that differ.
#[test]
fn install_refuses_full_physics_and_mismatched_rates() {
    let net = LoopbackNet::new();
    let client_with = |mode: StepMode, physics_hz: u32, press: u64| {
        let endpoint = Endpoint::loopback(
            EndpointDesc::client(PROTOCOL, layout()),
            &net,
            addr(42_000 + physics_hz as u16 + mode as u16),
        )
        .unwrap();
        let mut world = World::new(WorldDesc::default());
        PhysicsPlugin::new(PhysicsWorldDesc {
            tick_hz: physics_hz,
            ..physics_desc(true)
        })
        .with_step_mode(mode)
        .install(&mut world)
        .unwrap();
        let reg = registry(&mut world);
        let host = ReplicationHost::new(
            Arc::new(Mutex::new(world)),
            Arc::new(Mutex::new(endpoint)),
            Arc::default(),
            reg,
        )
        .unwrap();
        let replication = ReplicationPlugin::new(NetRole::Client, host).unwrap();
        NetcodeClientPlugin::new(
            &replication,
            prediction(),
            schema(),
            |_: &InputRequest, _: &mut InputFrame| false,
            {
                let mut config = NetcodeConfig::default();
                config.view_press_buttons = press;
                config
            },
        )
    };
    let client = |mode: StepMode, physics_hz: u32| client_with(mode, physics_hz, 0);
    // NETC-18: a press button past the schema's (one button) is refused; its one is taken.
    let press = client_with(StepMode::External, HZ, 0b10)
        .unwrap_err()
        .to_string();
    assert!(press.contains("past the input schema's 1"), "{press}");
    assert!(client_with(StepMode::External, HZ, 0b1).is_ok());
    let full = client(StepMode::Full, HZ).unwrap_err().to_string();
    assert!(full.contains("StepMode::External"), "{full}");
    let rate = client(StepMode::External, 30).unwrap_err().to_string();
    assert!(rate.contains("30 Hz"), "{rate}");
    // The kernel's rate is checked at install.
    let plugin = client(StepMode::External, HZ).unwrap();
    let mut slow = App::new(AppDesc {
        mode: AppMode::Test,
        tick_rate: 30,
        ..AppDesc::default()
    })
    .unwrap();
    let kernel = plugin.install(&mut slow).unwrap_err().to_string();
    assert!(kernel.contains("kernel ticks at 30 Hz"), "{kernel}");
    // A server world that never steps is refused.
    let mut world = World::new(WorldDesc::default());
    PhysicsPlugin::new(physics_desc(true))
        .with_step_mode(StepMode::External)
        .install(&mut world)
        .unwrap();
    let reg = registry(&mut world);
    let mut desc = EndpointDesc::server(PROTOCOL, layout(), server_key());
    desc.crypto.cookie_key = Some(Key::derive("cookie", b"fixed"));
    let endpoint = Endpoint::loopback(desc, &net, addr(SERVER_PORT)).unwrap();
    let host = ReplicationHost::new(
        Arc::new(Mutex::new(world)),
        Arc::new(Mutex::new(endpoint)),
        Arc::default(),
        reg,
    )
    .unwrap();
    // Every entity to every client until gameplay_net writes `NetOrigin` and views (REPL-06).
    let replication = ReplicationPlugin::new(NetRole::DedicatedServer, host)
        .unwrap()
        .with_config(ReplicationConfig::default().with_relevancy(RelevancyMode::Everyone));
    let server = NetcodeServerPlugin::new(
        &replication,
        prediction(),
        schema(),
        Arc::new(Mutex::new(START)),
        NetcodeConfig::default(),
    )
    .unwrap_err()
    .to_string();
    assert!(
        server.contains("server's physics must be StepMode::Full"),
        "{server}"
    );
    // A server whose physics keeps less history than the 250 ms rewind window is refused.
    let mut world = World::new(WorldDesc::default());
    PhysicsPlugin::new(PhysicsWorldDesc {
        rewind_ticks: 21,
        ..physics_desc(true)
    })
    .install(&mut world)
    .unwrap();
    let reg = registry(&mut world);
    let mut desc = EndpointDesc::server(PROTOCOL, layout(), server_key());
    desc.crypto.cookie_key = Some(Key::derive("cookie", b"fixed"));
    let endpoint = Endpoint::loopback(desc, &net, addr(SERVER_PORT + 1)).unwrap();
    let host = ReplicationHost::new(
        Arc::new(Mutex::new(world)),
        Arc::new(Mutex::new(endpoint)),
        Arc::default(),
        reg,
    )
    .unwrap();
    // Every entity to every client until gameplay_net writes `NetOrigin` and views (REPL-06).
    let replication = ReplicationPlugin::new(NetRole::DedicatedServer, host)
        .unwrap()
        .with_config(ReplicationConfig::default().with_relevancy(RelevancyMode::Everyone));
    let server = NetcodeServerPlugin::new(
        &replication,
        prediction(),
        schema(),
        Arc::new(Mutex::new(START)),
        NetcodeConfig::default(),
    )
    .unwrap_err()
    .to_string();
    assert!(
        server.contains("physics.rewind_ticks is 21") && server.contains("at least 22"),
        "{server}"
    );
    // A cover grace longer than the rewind window is refused (NETC-07).
    let mut world = World::new(WorldDesc::default());
    PhysicsPlugin::new(physics_desc(true))
        .install(&mut world)
        .unwrap();
    let reg = registry(&mut world);
    let mut desc = EndpointDesc::server(PROTOCOL, layout(), server_key());
    desc.crypto.cookie_key = Some(Key::derive("cookie", b"fixed"));
    let endpoint = Endpoint::loopback(desc, &net, addr(SERVER_PORT + 2)).unwrap();
    let host = ReplicationHost::new(
        Arc::new(Mutex::new(world)),
        Arc::new(Mutex::new(endpoint)),
        Arc::default(),
        reg,
    )
    .unwrap();
    // Every entity to every client until gameplay_net writes `NetOrigin` and views (REPL-06).
    let replication = ReplicationPlugin::new(NetRole::DedicatedServer, host)
        .unwrap()
        .with_config(ReplicationConfig::default().with_relevancy(RelevancyMode::Everyone));
    let mut config = NetcodeConfig::default();
    config.lag_compensation.cover_grace_ms = config.lag_compensation.server_rewind_ms + 1;
    let server = NetcodeServerPlugin::new(
        &replication,
        prediction(),
        schema(),
        Arc::new(Mutex::new(START)),
        config,
    )
    .unwrap_err()
    .to_string();
    assert!(
        server.contains("netcode.cover_grace_ms is 351 ms")
            && server.contains("at most netcode.server_rewind_ms (350 ms)"),
        "{server}"
    );
}

/// At 5% loss each way, inputs and snapshots go missing: the server fills in inputs, the clients
/// roll back through the plugins, and every client still predicts what the server simulates once
/// the corrections are in.
#[test]
fn clients_recover_from_loss_through_rollback() {
    let mut s = Scene::new(0.05, [None, None], true);
    s.connect();
    s.own();
    s.frames(600);
    for i in 0..2 {
        let stats = s.clients[i]
            .netcode
            .inspect(|predict, _, _| predict.stats().clone())
            .unwrap();
        assert!(
            stats.rollbacks > 0 && stats.ticks_resimulated > 0,
            "client {i}: {stats:?}"
        );
    }
    // Each client's prediction at the server's tick matches what the server simulated.
    let mut checked = 0;
    let server_tick = s.server.clock().tick().0;
    for i in 0..2 {
        let server = *s
            .server_world
            .lock()
            .unwrap()
            .get::<PawnState>(s.pawns[i])
            .unwrap();
        let own = s.proxy(i, i).unwrap();
        if let Some(theirs) = s.clients[i]
            .netcode
            .inspect(|predict, _, _| predict.predicted_at::<PawnState>(own, server_tick))
            .unwrap()
        {
            assert!(
                PawnState::matches(&theirs, &server),
                "client {i}: {theirs:?} vs {server:?}"
            );
            checked += 1;
        }
    }
    assert_eq!(checked, 2);
}

/// The ring of client `i`'s remote pawn's drawn and simulated poses, one entry a frame.
#[derive(Default)]
struct Path {
    drawn: Vec<(f64, f64)>,
    simulated: Vec<(f64, f64)>,
}

impl Path {
    fn push(&mut self, w: &World, e: Entity) {
        let d = drawn_transform(w, e).unwrap().position.0;
        let t = w.get::<WorldTransform>(e).unwrap().position.0;
        self.drawn.push((d.x, d.z));
        self.simulated.push((t.x, t.z));
    }

    /// Mean size of the frame-to-frame change in velocity: how unevenly the path moves.
    fn roughness(path: &[(f64, f64)]) -> f64 {
        let n = path.len().saturating_sub(2).max(1);
        path.windows(3)
            .map(|w| {
                let ax = w[2].0 - 2.0 * w[1].0 + w[0].0;
                let az = w[2].1 - 2.0 * w[1].1 + w[0].1;
                (ax * ax + az * az).sqrt()
            })
            .sum::<f64>()
            / n as f64
    }
}

/// NETC-05 on the `cross_continent` profile (75 ms each way, 6 ms jitter, burst loss up, 1% loss
/// down) for a minute: each client draws the other's pawn from its interpolation buffer, render
/// time starves on at most 1% of frames (the spec's budget), the delay stays within its bounds,
/// and the drawn path is far smoother than the newest-state path the proxy simulates.
#[test]
fn remote_pawns_are_interpolated_on_cross_continent() {
    let mut s = Scene::with_links(
        &|i| NetConditioner {
            seed: 7 + i as u64,
            ..NetConditioner::profile("cross_continent").unwrap()
        },
        [None, None],
        true,
    );
    s.connect();
    s.frames(60);
    s.own();
    let remote: Vec<Entity> = (0..2).map(|i| s.proxy(i, 1 - i).unwrap()).collect();
    let mut paths = [Path::default(), Path::default()];
    for _ in 0..3600 {
        s.frame(&mut |i, w| {
            paths[i].push(w, remote[i]);
        });
    }
    for (i, c) in s.clients.iter().enumerate() {
        let (stats, delay) = c
            .netcode
            .inspect(|_, w, _| {
                let clock = w.resource::<InterpolationClock>().unwrap();
                (clock.stats(), clock.delay_ms())
            })
            .unwrap();
        assert!(stats.frames > 3000, "client {i}: {stats:?}");
        assert!(
            stats.starved_fraction() <= 0.01,
            "client {i}: starved on {:.2}% of frames: {stats:?}, delay {delay} ms",
            stats.starved_fraction() * 100.0
        );
        assert!((16.0..=100.0).contains(&delay), "client {i}: {delay}");
        assert!(stats.samples >= 3600, "client {i}: {stats:?}");
        // Skip the first second after taking ownership.
        let (drawn, simulated) = (
            Path::roughness(&paths[i].drawn[60..]),
            Path::roughness(&paths[i].simulated[60..]),
        );
        assert!(
            drawn < simulated * 0.25,
            "client {i}: drawn {drawn} vs simulated {simulated}"
        );
    }
}

/// The rotation `q` makes about +y, in radians.
fn yaw_of(q: Quat) -> f32 {
    2.0 * q.y.atan2(q.w)
}

/// NETC-17 on `cross_continent`: a door, an NPC and an animated entity that nothing predicts come
/// through the interpolation sink. Each prop with a pose simulates at its newest server pose
/// (`WorldTransform`, which the sink applies) and is drawn at render time through its
/// `VisualOffset`, on the server's path; the NPC's stance (a field of a type with a pose) is drawn
/// at its newest value; the animation state, which has no pose, is drawn through `Drawn<Gait>`,
/// its phase wrapping the short way round.
#[test]
fn doors_and_npcs_nothing_predicts_are_drawn_on_the_servers_path() {
    let mut s = Scene::with_links(
        &|i| NetConditioner {
            seed: 11 + i as u64,
            ..NetConditioner::profile("cross_continent").unwrap()
        },
        [None, None],
        true,
    );
    let [door, npc, gait] = s.spawn_props();
    s.connect();
    s.frames(60);
    let (door, npc, gait) = (
        s.proxy_of(0, door).unwrap(),
        s.proxy_of(0, npc).unwrap(),
        s.proxy_of(0, gait).unwrap(),
    );
    let mut path = Path::default();
    let mut last_phase: Option<u16> = None;
    let (mut checked, mut wrapped, mut stances) = (0u32, 0u32, std::collections::BTreeSet::new());
    let mut blending = 0u32;
    // Review R7: the current blend-out's frames and last offset, and the blend-outs counted when
    // it was last seen, so a new one is told from the old one going on.
    let (mut run, mut last_offset, mut blends_seen) = (0u32, f64::INFINITY, 0u64);
    let (mut longest, mut blends) = (0u32, 0u32);
    let max_run = (euc_netcode::EXTRAPOLATION_BLEND_S / DT).ceil() as u32 + 1;
    for _ in 0..1800 {
        s.frame(&mut |i, w| {
            if i != 0 {
                return;
            }
            let clock = w.resource::<InterpolationClock>().unwrap();
            let (Some(rt), cap) = (clock.render_tick(), clock.extrapolate_cap_s()) else {
                return;
            };
            // The NPC: simulated at its newest state, drawn at render time.
            let buffer = w.get::<InterpolationBuffer<Npc>>(npc).unwrap();
            let newest = buffer.newest().unwrap().interpolated_pose();
            let sampled = buffer.sample(rt, cap).unwrap().value().interpolated_pose();
            let wt = *w.get::<WorldTransform>(npc).unwrap();
            assert_eq!((wt.position, wt.rotation), newest, "the newest server pose");
            let drawn = drawn_transform(w, npc).unwrap();
            // After a run-on the error blends out over 150 ms (NETC-46): drawn off the sample
            // by what is left of it, a few centimetres at most on this walk.
            let (tol, yaw_tol) = if buffer.is_blending_out() {
                blending += 1;
                let offset = drawn.position.distance(sampled.0);
                let began = clock.stats().blend_outs;
                if began != blends_seen || run == 0 {
                    // A new blend-out (of this or another type: counted together).
                    blends_seen = began;
                    blends += 1;
                    run = 0;
                } else {
                    assert!(
                        offset <= last_offset + 1e-6,
                        "the blend-out grew from {last_offset} to {offset}"
                    );
                }
                run += 1;
                longest = longest.max(run);
                assert!(run <= max_run, "a blend-out lasted {run} frames");
                last_offset = offset;
                (0.05, 0.05)
            } else {
                run = 0;
                (1e-3, 1e-3)
            };
            assert!(
                drawn.position.distance(sampled.0) < tol,
                "drawn {:?} sampled {:?}",
                drawn.position,
                sampled.0
            );
            assert!((yaw_of(drawn.rotation) - yaw_of(sampled.1)).abs() < yaw_tol);
            // On the circle the server walks.
            let d = drawn.position.0;
            let r =
                ((d.x - f64::from(NPC_AT.0)).powi(2) + (d.z - f64::from(NPC_AT.1)).powi(2)).sqrt();
            assert!((r - f64::from(NPC_R)).abs() < 0.02, "{r} m from the centre");
            path.push(w, npc);
            // The stance is drawn at its newest value: no `Drawn<Npc>`.
            assert!(w.get::<Drawn<Npc>>(npc).is_none());
            let now = w.get::<Npc>(npc).unwrap();
            assert_eq!(drawn_or::<Npc>(w, npc).unwrap().stance, now.stance);
            stances.insert(now.stance);
            // The door: turned to its newest hinge, drawn at the sampled one.
            let buffer = w.get::<InterpolationBuffer<Door>>(door).unwrap();
            let newest = buffer.newest().unwrap().hinge;
            let sampled = buffer.sample(rt, cap).unwrap().value().hinge;
            let wt = *w.get::<WorldTransform>(door).unwrap();
            assert_eq!(wt.position, DOOR_AT);
            assert!((yaw_of(wt.rotation) - newest).abs() < 1e-4);
            let drawn = drawn_transform(w, door).unwrap();
            assert!((yaw_of(drawn.rotation) - sampled).abs() < 1e-3);
            assert!(drawn.position.distance(DOOR_AT) < 1e-4);
            // The animation state: drawn through `Drawn<Gait>` at render time.
            let buffer = w.get::<InterpolationBuffer<Gait>>(gait).unwrap();
            let want = *buffer.sample(rt, cap).unwrap().value();
            let drawn = w.get::<Drawn<Gait>>(gait).unwrap().0;
            assert_eq!(drawn, want);
            assert_eq!(*drawn_or::<Gait>(w, gait).unwrap(), want);
            if let Some(last) = last_phase {
                // Forward by under a tick and a half's run each frame, never back the long way.
                let step = drawn.phase.wrapping_sub(last);
                assert!(
                    u64::from(step) <= GAIT_STEP * 3 / 2,
                    "{last} -> {}",
                    drawn.phase
                );
                wrapped += u32::from(drawn.phase < last);
            }
            last_phase = Some(drawn.phase);
            checked += 1;
        });
    }
    assert!(checked > 1700, "{checked}");
    // Blend-outs follow the rare starved frames on this profile: a small share of the run.
    assert!(
        blending < checked / 10,
        "{blending} of {checked} frames blending out"
    );
    assert!(
        blends > 0 && longest <= max_run,
        "{blends} blend-outs, the longest {longest} frames"
    );
    assert!(wrapped > 30, "the phase wrapped {wrapped} times");
    assert_eq!(stances.len(), 3, "{stances:?}");
    let (drawn, simulated) = (
        Path::roughness(&path.drawn[60..]),
        Path::roughness(&path.simulated[60..]),
    );
    assert!(
        drawn < simulated * 0.25,
        "drawn {drawn} vs simulated {simulated}"
    );
    let taken = s.clients[0]
        .netcode
        .inspect(|p, _, _| p.interpolated_only_values())
        .unwrap();
    assert!(taken > 3 * 1500, "{taken}");
}

/// NETC-17's review rule: a type registered both predicted and interpolated-only, in either
/// order, is predicted, and only the prediction sink takes it.
#[test]
fn a_type_registered_both_ways_goes_only_through_the_prediction_sink() {
    for only_first in [true, false] {
        let make = move || {
            let mut p = Prediction::new();
            if only_first {
                p.interpolate_only::<PawnState>();
                p.interpolate::<PawnState>();
            } else {
                p.interpolate::<PawnState>();
                p.interpolate_only::<PawnState>();
            }
            assert!(p.interpolates::<PawnState>());
            assert!(!p.interpolates_only::<PawnState>());
            props(&mut p);
            systems(&mut p);
            p
        };
        let mut s = Scene::with_prediction(&|i| link(i as u64 + 7, 0.0), [None, None], true, &make);
        s.connect();
        s.frames(60);
        s.own();
        s.frames(120);
        for (i, c) in s.clients.iter().enumerate() {
            let remote = s.proxy(i, 1 - i).unwrap();
            let (taken, samples, buffered) = c
                .netcode
                .inspect(|p, w, _| {
                    (
                        p.interpolated_only_values(),
                        w.resource::<InterpolationClock>().unwrap().stats().samples,
                        w.get::<InterpolationBuffer<PawnState>>(remote).is_some(),
                    )
                })
                .unwrap();
            assert_eq!(taken, 0, "only_first {only_first}, client {i}");
            assert!(
                samples > 100 && buffered,
                "only_first {only_first}, client {i}"
            );
        }
    }
}

/// When a client takes over a pawn it was drawing from its buffer, the drawn pose eases from
/// where it was drawn (behind the server) to the predicted pose (ahead of it) instead of
/// jumping, and settles there.
#[test]
fn taking_over_a_remote_pawn_eases_its_drawn_pose() {
    let mut s = Scene::with_links(
        &|i| NetConditioner {
            seed: 7 + i as u64,
            ..NetConditioner::profile("cross_continent").unwrap()
        },
        [None, None],
        true,
    );
    s.connect();
    s.frames(120);
    let own: Vec<Entity> = (0..2).map(|i| s.proxy(i, i).unwrap()).collect();
    let mut paths = [Path::default(), Path::default()];
    let mut took: [Option<usize>; 2] = [None, None];
    s.own();
    for f in 0..240 {
        s.frame(&mut |i, w| {
            paths[i].push(w, own[i]);
            if took[i].is_none() && w.get::<Predicted>(own[i]).is_some() {
                took[i] = Some(f);
                assert!(w.get::<NetVisualOffset>(own[i]).is_some());
            }
        });
    }
    for (i, p) in paths.iter().enumerate() {
        let k = took[i].expect("the client took its pawn over");
        let dist =
            |a: (f64, f64), b: (f64, f64)| ((a.0 - b.0).powi(2) + (a.1 - b.1).powi(2)).sqrt();
        // Drawn at the predicted pose at once, it would have jumped this far.
        let jump = dist(p.simulated[k], p.drawn[k - 1]);
        let step = dist(p.drawn[k], p.drawn[k - 1]);
        assert!(
            jump > 0.03,
            "client {i}: the predicted pose is ahead: {jump}"
        );
        assert!(
            step < 1e-3,
            "client {i}: drawn {step} m on the frame it took over"
        );
        let settled = dist(*p.drawn.last().unwrap(), *p.simulated.last().unwrap());
        assert!(settled < 1e-3, "client {i}: {settled}");
    }
}

/// A 300 ms outage of the server's stream: render time runs past the newest server tick for
/// most of it, every such frame counts as starved, the delay goes to its ceiling within 100 ms,
/// and once states flow again it shrinks back slowly.
#[test]
fn an_outage_starves_and_the_delay_grows_to_its_ceiling() {
    let mut s = Scene::with_links(
        &|i| {
            let mut c = link(i as u64 + 7, 0.0);
            c.downstream.outages = vec![Outage {
                start_s: 6.0,
                duration_s: 0.3,
            }];
            c
        },
        [None, None],
        true,
    );
    s.connect();
    let mut delays: [Vec<f32>; 2] = [Vec::new(), Vec::new()];
    for _ in 0..600 {
        s.frame(&mut |i, w| {
            delays[i].push(w.resource::<InterpolationClock>().unwrap().delay_ms());
        });
    }
    for (i, c) in s.clients.iter().enumerate() {
        let stats = c
            .netcode
            .inspect(|_, w, _| w.resource::<InterpolationClock>().unwrap().stats())
            .unwrap();
        // 300 ms is 18 frames, less the delay of about 30 ms.
        assert!(
            (12..=20).contains(&stats.starved_frames),
            "client {i}: {stats:?}"
        );
        let d = &delays[i];
        let peak = d
            .iter()
            .position(|&x| x >= 99.99)
            .expect("reached the ceiling");
        let before = d[..peak].iter().rposition(|&x| x < 60.0).unwrap();
        assert!(
            peak - before <= 7,
            "client {i}: grew over {} frames",
            peak - before
        );
        let last = *d.last().unwrap();
        assert!(
            last < 100.0 && last > 90.0,
            "client {i}: shrinking slowly: {last}"
        );
    }
}

/// The other way: when the server takes a pawn back from a client, the client draws it from
/// where it last drew its prediction (ahead of the server) and eases to the interpolated pose
/// (behind it), instead of jumping back.
#[test]
fn giving_a_pawn_back_eases_its_drawn_pose() {
    let mut s = Scene::with_links(
        &|i| NetConditioner {
            seed: 7 + i as u64,
            ..NetConditioner::profile("cross_continent").unwrap()
        },
        [None, None],
        true,
    );
    s.connect();
    s.own();
    s.frames(240);
    let own = s.proxy(0, 0).unwrap();
    {
        let mut w = s.server_world.lock().unwrap();
        w.remove::<Owner>(s.pawns[0]).unwrap();
    }
    let mut path = Path::default();
    let mut predicted = Vec::new();
    // NETC-46: the buffer the hand-back starts is seeded from server states only: at most 8,
    // none newer than the newest server tick heard (a predicted state would be ahead of it).
    let mut seeded: Option<(usize, u64, u64)> = None;
    for _ in 0..240 {
        s.frame(&mut |i, w| {
            if i == 0 {
                path.push(w, own);
                predicted.push(w.get::<Predicted>(own).is_some());
                if seeded.is_none()
                    && let Some(b) = w.get::<InterpolationBuffer<PawnState>>(own)
                {
                    let heard = w
                        .resource::<InterpolationClock>()
                        .unwrap()
                        .newest_tick()
                        .unwrap();
                    seeded = Some((b.len(), b.newest_tick().unwrap(), heard));
                }
            }
        });
    }
    let stats = s.clients[0]
        .netcode
        .inspect(|_, w, _| w.resource::<InterpolationClock>().unwrap().stats())
        .unwrap();
    assert!(
        (1..=8).contains(&stats.seeded_states),
        "seeded {} states",
        stats.seeded_states
    );
    let (len, newest, heard) = seeded.expect("a buffer after the hand-back");
    assert!(
        len >= 2,
        "the first draw interpolates along the server's path: {len} states"
    );
    assert!(
        newest <= heard,
        "a state at {newest}, past the server's {heard}"
    );
    let k = predicted
        .iter()
        .position(|p| !p)
        .expect("the client gave it back");
    assert!(k > 0, "{predicted:?}");
    let dist = |a: (f64, f64), b: (f64, f64)| ((a.0 - b.0).powi(2) + (a.1 - b.1).powi(2)).sqrt();
    // Drawn at the server's pose at once, it would jump this far: the client predicted ahead.
    let jump = dist(path.drawn[k - 1], path.simulated[k + 1]);
    assert!(jump > 0.3, "{jump}");
    // It holds where it was drawn until its first sample, then eases with the smoothing
    // half-life (50 ms): no frame moves it more than a fraction of the jump.
    let step = (k..k + 30)
        .map(|f| dist(path.drawn[f - 1], path.drawn[f]))
        .fold(0.0, f64::max);
    assert!(
        step < 0.3 * jump,
        "drawn {step} m in a frame of a {jump} m handover"
    );
    assert!(
        dist(path.drawn[k - 1], path.drawn[k]) < 1e-3,
        "held on the handover frame"
    );
    let w = s.clients[0].world.lock().unwrap();
    assert!(w.get::<VisualOffset>(own).is_some());
    drop(w);
    // Settled on the interpolated pose: behind the newest by about the delay at 1 m/s.
    let settled = dist(*path.drawn.last().unwrap(), *path.simulated.last().unwrap());
    assert!(settled < 0.1, "{settled}");
}

// ---------- NETC-46: interpolation follow-ups ----------

/// A remote proxy of an opted-in type that the server despawns, through either netcode sink
/// (a predicted type's, and an interpolated-only one's), is drawn on as an afterimage that
/// carries no gameplay component, ends when render time reaches the despawn, and yields one
/// render-time cue.
#[test]
fn despawned_proxies_are_drawn_on_to_render_time_with_one_cue_each() {
    let make = || {
        let mut p = prediction();
        p.linger::<PawnState>().unwrap();
        p.linger::<Npc>().unwrap();
        p
    };
    let mut s = Scene::with_prediction(&|i| link(i as u64 + 7, 0.0), [None, None], true, &make);
    let [_, npc, _] = s.spawn_props();
    s.connect();
    s.frames(120);
    {
        let mut w = s.server_world.lock().unwrap();
        w.despawn(s.pawns[1]).unwrap();
        w.despawn(npc).unwrap();
    }
    let mut lived = [0u32; 2];
    for _ in 0..60 {
        s.frame(&mut |i, w| {
            let mut q = euc_ecs::QueryState::<Entity, With<euc_netcode::Lingering>>::new(w);
            let images: Vec<Entity> = q.iter(w).collect();
            lived[i] += images.len() as u32;
            for e in images {
                assert!(w.get::<PawnState>(e).is_none() && w.get::<Npc>(e).is_none());
                assert!(w.get::<Collider>(e).is_none() && w.get::<RigidBody>(e).is_none());
                assert!(w.get::<VisualOffset>(e).is_some());
            }
        });
    }
    for (i, c) in s.clients.iter().enumerate() {
        let (stats, mut cues) = c
            .netcode
            .inspect(|_, w, _| {
                let a = w.resource_mut::<euc_netcode::Afterimages>().unwrap();
                let cues: Vec<_> = a.drain_despawns().map(|d| d.component).collect();
                (a.stats(), cues)
            })
            .unwrap();
        assert_eq!(
            (stats.spawned, stats.ended),
            (2, 2),
            "client {i}: {stats:?}"
        );
        assert!(lived[i] >= 2, "client {i}: drawn {} frames", lived[i]);
        cues.sort_unstable();
        assert_eq!(cues.len(), 2, "client {i}: {cues:?}");
        assert!(
            cues[0].ends_with("Npc") && cues[1].ends_with("PawnState"),
            "{cues:?}"
        );
        assert!(c
            .netcode
            .inspect(|_, w, _| w.resource::<euc_netcode::Afterimages>().unwrap().is_empty())
            .unwrap());
    }
}

/// The four interpolation settings are read live, within their ranges, a ceiling below the
/// floor raised to it; a client's live delay ceiling is held where every type's
/// `delay × multiplier` stays within its history.
#[test]
fn interpolation_settings_are_read_live() {
    use euc_reflect::settings::{Catalogue, ModuleSettings, SettingValue, Values};
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../../../docs/game-engine/modules/networking/prediction-lag-compensation.settings.ron"
    );
    let module = ModuleSettings::from_ron(&std::fs::read_to_string(path).unwrap()).unwrap();
    let catalogue = Catalogue::new(vec![module]);
    let mut config = NetcodeConfig::default();
    let mut values = Values::new();
    for (key, v) in [
        ("netcode.interp_delay_min_ms", 20),
        ("netcode.interp_delay_max_ms", 200),
        ("netcode.extrapolate_cap_ms.pawn", 150),
        ("netcode.extrapolate_cap_ms.vehicle", 400),
    ] {
        values.set(key, SettingValue::Int(v));
    }
    let r = catalogue.resolve(&values, None);
    config.apply_settings(&r);
    let i = config.interpolation;
    assert_eq!(
        (
            i.delay_min_ms,
            i.delay_max_ms,
            i.extrapolate_cap_ms,
            i.extrapolate_cap_vehicle_ms
        ),
        (20.0, 200.0, 150.0, 400.0)
    );

    // NPCs drawn two delays behind: a 200 ms ceiling would put them 400 ms back, past the
    // 250 ms history, so the client holds it at 125 ms.
    let make = || {
        let mut p = prediction();
        p.interpolation_options::<Npc>(euc_netcode::InterpOptions {
            delay_multiplier: 2.0,
            ..euc_netcode::InterpOptions::default()
        })
        .unwrap();
        p
    };
    let mut s = Scene::with_prediction(&|i| link(i as u64 + 7, 0.0), [None, None], true, &make);
    s.connect();
    s.frames(10);
    let c = &s.clients[0].netcode;
    c.apply_settings(&r);
    let live = c
        .inspect(|_, w, _| *w.resource::<InterpolationClock>().unwrap().config())
        .unwrap();
    assert_eq!(
        (
            live.delay_min_ms,
            live.delay_max_ms,
            live.extrapolate_cap_ms,
            live.extrapolate_cap_vehicle_ms
        ),
        (20.0, 125.0, 150.0, 400.0)
    );
    let clamped = c
        .inspect(|_, w, _| w.resource::<InterpolationClock>().unwrap().stats())
        .unwrap()
        .delay_max_clamped;
    assert_eq!(clamped, 1);
}

// ---------- NETC-08: captures and the agent surface ----------

/// Whether `hay` holds any `n` bytes in a row of `secret` (`n` is at most the secret's length).
fn holds(hay: &[u8], secret: &[u8], n: usize) -> bool {
    let n = n.min(secret.len());
    secret.windows(n).any(|w| hay.windows(n).any(|x| x == w))
}

/// The settled duel: both clients connected, each owning its pawn, 4 s on.
fn duel() -> Scene {
    let mut s = Scene::new(0.0, [None, None], true);
    s.connect();
    s.own();
    s.frames(240);
    s
}

/// A client's capture of the scripted duel holds every predicted tick of the last two seconds
/// with its input, clock sample, reconcile counts and predicted and server states, matches the
/// golden record stream, and holds no secret: not the connect token, the server, session or
/// derived keys, the join data, an address or port, or a transport connection id, raw or
/// compressed.
#[test]
fn a_capture_of_the_duel_matches_its_golden_and_holds_no_secret() {
    let s = duel();
    let c = &s.clients[0].netcode;
    let bytes = c.capture(Some(2.0)).unwrap();
    let mut file = euc_netcode::read_capture(&bytes).unwrap();
    assert_eq!(file.tick_hz, HZ);
    assert_eq!(file.schema_hash, schema().hash());
    assert_eq!(file.build, env!("CARGO_PKG_VERSION"));
    assert_eq!(file.records.len(), 120, "two seconds at 60 Hz");
    assert!(file.records.windows(2).all(|w| w[1].tick > w[0].tick));
    let own = s
        .server_core
        .lock()
        .unwrap()
        .net_entity(s.pawns[0])
        .unwrap()
        .to_bits();
    let pawn = euc_netcode::name_hash(PawnState::NAME);
    assert!(file
        .components
        .iter()
        .any(|(h, n)| *h == pawn && n == PawnState::NAME));
    for r in &file.records {
        assert_eq!(r.flags & euc_netcode::RECORD_TRUNCATED, 0);
        assert!(!r.input.is_empty());
        assert!(r.lead_ms > 0.0);
        let p = r
            .predicted
            .iter()
            .find(|p| p.net_id == own && p.component == pawn)
            .expect("the owned pawn's predicted state");
        let state = PawnState::decode(&mut euc_math::BitReader::new(&p.bytes)).unwrap();
        let held = c
            .inspect(|predict, w, _| {
                let e = w
                    .query_filtered::<(Entity, &euc_replication::NetId), ()>()
                    .iter(w)
                    .find(|(_, id)| id.0.to_bits() == own)
                    .map(|(e, _)| e)
                    .unwrap();
                predict.predicted_at::<PawnState>(e, r.tick)
            })
            .unwrap();
        if let Some(held) = held {
            assert!(PawnState::matches(&held, &state), "tick {}", r.tick);
        }
        assert!(r.server.iter().all(|p| p.tick < r.tick));
    }
    // A reconcile a frame: its server states go with the frame's first recorded tick.
    let with_server = file
        .records
        .iter()
        .filter(|r| {
            r.server
                .iter()
                .any(|p| p.net_id == own && p.component == pawn)
        })
        .count();
    assert!(with_server > 100, "{with_server} of 120 ticks");
    // The record stream, decoded, against the golden (zstd's own bytes are not compared, so a
    // zstd update does not churn it). `EUC_BLESS=1` rewrites it.
    // Re-pinned for INPUT_FRAME_VERSION 3 (ACHT-21, the aim-assist target as a net id): only the
    // header's input schema hash moved, 0xeceac69b1278bb1b to 0x75e08daa1929b558; every record
    // is the same.
    file.build = "golden".into();
    let dump = file.dump();
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/golden/duel.mnetcap.txt");
    if std::env::var_os("EUC_BLESS").is_some() {
        std::fs::create_dir_all(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/golden")).unwrap();
        std::fs::write(path, &dump).unwrap();
    }
    let golden = std::fs::read_to_string(path).expect("run with EUC_BLESS=1 to write the golden");
    assert!(
        golden == dump,
        "the duel's capture changed; run with EUC_BLESS=1 and review the diff"
    );
    // A second run of the same duel records the same stream.
    let again = duel();
    let mut second =
        euc_netcode::read_capture(&again.clients[0].netcode.capture(Some(2.0)).unwrap()).unwrap();
    second.build = "golden".into();
    assert_eq!(second.dump(), dump);

    // No secret, raw or decompressed.
    let body = &file.body;
    for id in 1..=2u64 {
        let t = token_for(id);
        let keys = [
            server_key().0,
            t.public.client_to_server_key.0,
            t.public.server_to_client_key.0,
            Key::derive("c2s", &id.to_le_bytes()).0,
            Key::derive("s2c", &id.to_le_bytes()).0,
            Key::derive("cookie", b"fixed").0,
        ];
        for hay in [&bytes[..], &body[..]] {
            for k in &keys {
                assert!(!holds(hay, k, 8), "a key's bytes are in the capture");
            }
            assert!(!holds(hay, &t.private_sealed[..], 8), "the sealed token");
            // The token's public part (its nonce, times and addresses) is in the clear on the
            // wire; its sealed part, which carries the keys and the join data, is checked here,
            // and the keys and join data on their own.
            assert!(
                !holds(hay, &[id as u8; USER_DATA_BYTES], 16),
                "the join data"
            );
            for port in [SERVER_PORT, 41_000 + id as u16 - 1] {
                for a in [
                    [&[127u8, 0, 0, 1][..], &port.to_be_bytes()[..]].concat(),
                    [&[127u8, 0, 0, 1][..], &port.to_le_bytes()[..]].concat(),
                    format!("127.0.0.1:{port}").into_bytes(),
                ] {
                    assert!(!holds(hay, &a, a.len()), "an address");
                }
            }
        }
        let conn = s.conn(id as usize - 1).unwrap().0;
        assert!(
            !holds(body, format!("{conn}").as_bytes(), 8)
                && !file.records.iter().any(|r| {
                    r.predicted
                        .iter()
                        .chain(&r.server)
                        .any(|p| p.net_id == conn)
                }),
            "a connection id"
        );
    }
}

/// NETC-64: every tick rate a mode may choose today is one netcode runs at, and every one it runs at
/// is offered.
#[test]
fn the_tick_rate_choices_are_the_ones_netcode_runs_at() {
    use euc_reflect::settings::{Kind, ModuleSettings};
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../../../docs/game-engine/modules/networking/prediction-lag-compensation.settings.ron"
    );
    let module = ModuleSettings::from_ron(&std::fs::read_to_string(path).unwrap()).unwrap();
    let setting = module
        .settings
        .iter()
        .find(|s| s.key == "netcode.tick_hz")
        .expect("netcode.tick_hz is declared");
    let Kind::Choice(choices) = &setting.kind else {
        panic!("netcode.tick_hz is a choice");
    };
    let offered: Vec<u32> = choices
        .iter()
        .filter(|c| c.phase.is_none())
        .map(|c| c.value.parse().expect("a tick rate in Hz"))
        .collect();
    assert_eq!(offered, euc_netcode::TICK_RATES);
}

/// `netcode.capture_seconds` is read live: a change reallocates the ring once, at the change,
/// and the ring then records at its new length; 0 records nothing.
#[test]
fn capture_seconds_is_read_live() {
    use euc_reflect::settings::{Catalogue, ModuleSettings, SettingValue, Values};
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../../../docs/game-engine/modules/networking/prediction-lag-compensation.settings.ron"
    );
    let module = ModuleSettings::from_ron(&std::fs::read_to_string(path).unwrap()).unwrap();
    let catalogue = Catalogue::new(vec![module]);
    for key in euc_netcode::SETTING_KEYS {
        assert!(catalogue.setting(key).is_some(), "{key} is not declared");
    }
    let mut config = NetcodeConfig::default();
    config.apply_settings(&catalogue.resolve(&Values::new(), None));
    assert_eq!(config.capture_seconds, 10);
    let mut values = Values::new();
    values.set("netcode.capture_seconds", SettingValue::Int(1));
    let one = catalogue.resolve(&values, None);
    config.apply_settings(&one);
    assert_eq!(config.capture_seconds, 1);

    let mut s = Scene::new(0.0, [None, None], true);
    s.connect();
    s.own();
    s.frames(30);
    let c = &s.clients[0].netcode;
    let (stats, seconds, _) = c.capture_status().unwrap();
    assert_eq!((seconds, stats.resizes), (10, 0));
    assert!(c.apply_settings(&one));
    assert!(!c.apply_settings(&one), "the same length changes nothing");
    s.frames(120);
    let c = &s.clients[0].netcode;
    let (stats, seconds, held) = c.capture_status().unwrap();
    assert_eq!((seconds, stats.resizes, held), (1, 1, 60));
    values.set("netcode.capture_seconds", SettingValue::Int(0));
    assert!(c.apply_settings(&catalogue.resolve(&values, None)));
    s.frames(30);
    let c = &s.clients[0].netcode;
    assert_eq!(c.capture_status().unwrap().2, 0);
    let file = euc_netcode::read_capture(&c.capture(None).unwrap()).unwrap();
    assert!(file.records.is_empty());
}

#[cfg(feature = "tools")]
mod surface {
    use super::*;
    use euc_agent_surface::{check_contract, AgentSurface, Grants, Permission, Registry};
    use euc_netcode::NetcodeSurface;
    use serde_json::{json, Value};

    fn call(r: &mut Registry, tool: &str, args: Value) -> Result<Value, String> {
        r.call(tool, &args, &euc_agent_surface::CallContext::new("test"))
            .map(|o| o.value)
            .map_err(|e| e.to_string())
    }

    fn registry(surface: NetcodeSurface, grants: Grants) -> Registry {
        let mut r = Registry::new(grants);
        r.register(surface).unwrap();
        r
    }

    /// Every tool's schema, permission and examples; and with nothing attached, as in the
    /// engine's MCP server, each answers `not_found`.
    #[test]
    fn the_tools_keep_their_contract_and_refuse_with_nothing_attached() {
        let surface = NetcodeSurface::new();
        let tools = surface.tools();
        let perms: Vec<(&str, Permission)> = tools.iter().map(|t| (t.name, t.permission)).collect();
        assert_eq!(
            perms,
            [
                ("netcode_clock", Permission::WorldRead),
                ("netcode_buffers", Permission::WorldRead),
                ("netcode_prediction", Permission::WorldRead),
                ("netcode_hit", Permission::WorldRead),
                ("netcode_inject_latency", Permission::NetSimulate),
                ("netcode_capture", Permission::Capture),
                ("netcode_hitreg_scenario", Permission::NetSimulate),
            ]
        );
        for t in &tools {
            assert!(
                check_contract(t).is_empty(),
                "{}: {:?}",
                t.name,
                check_contract(t)
            );
        }
        let mut r = registry(surface, Grants::all());
        for (tool, args) in [
            ("netcode_clock", json!({})),
            ("netcode_buffers", json!({})),
            ("netcode_buffers", json!({ "connection": 1 })),
            ("netcode_prediction", json!({})),
            ("netcode_hit", json!({ "match_tick": 1 })),
            ("netcode_inject_latency", json!({ "profile": "lan" })),
            ("netcode_capture", json!({})),
            (
                "netcode_hitreg_scenario",
                json!({ "scenario": "strafe_chest" }),
            ),
        ] {
            let err = call(&mut r, tool, args).unwrap_err();
            assert!(
                err.contains("not found") || err.contains("attached no"),
                "{tool}: {err}"
            );
        }
    }

    /// A runner that records what it was asked and answers a fixed report.
    struct Stub(Arc<Mutex<Vec<euc_netcode::HitregRequest>>>);

    impl euc_netcode::HitregRunner for Stub {
        fn scenarios(&self) -> Vec<&'static str> {
            vec!["strafe_chest"]
        }

        fn run(
            &mut self,
            request: &euc_netcode::HitregRequest,
        ) -> Result<euc_netcode::HitregReport, euc_netcode::HitregError> {
            self.0.lock().unwrap().push(request.clone());
            if request.tick_hz == 128 {
                return Err(euc_netcode::HitregError::Unsupported("60 Hz only".into()));
            }
            Ok(euc_netcode::HitregReport {
                ticks: request.max_ticks,
                truncated: true,
                ..Default::default()
            })
        }
    }

    /// NETC-19: the surface checks the profile, the tick rate and the P7 gate before a runner
    /// sees a call, and caps the ticks.
    #[test]
    fn hitreg_scenarios_keep_the_p7_gate_and_their_bounds() {
        let asked = Arc::new(Mutex::new(Vec::new()));
        let surface = NetcodeSurface::new().with_hitreg(Box::new(Stub(Arc::clone(&asked))));
        let mut r = registry(surface, Grants::all());
        let ok = call(
            &mut r,
            "netcode_hitreg_scenario",
            json!({ "scenario": "strafe_chest", "profile": "lan", "max_ticks": 120 }),
        )
        .unwrap();
        assert_eq!(ok["ticks"], 120);
        assert_eq!(ok["truncated"], true);
        assert_eq!(ok["players"], 4);
        assert_eq!(ok["tick_hz"], 60);
        // The gate: 128 Hz past 48 players needs phase P7, and the runner never sees the call.
        let gate = call(
            &mut r,
            "netcode_hitreg_scenario",
            json!({ "scenario": "strafe_chest", "tick_hz": 128, "players": 64 }),
        )
        .unwrap_err();
        assert!(gate.contains("P7"), "{gate}");
        assert_eq!(asked.lock().unwrap().len(), 1);
        let p7 = call(
            &mut r,
            "netcode_hitreg_scenario",
            json!({ "scenario": "strafe_chest", "tick_hz": 128, "players": 64, "phase": "P7" }),
        )
        .unwrap_err();
        assert!(p7.contains("not supported yet"), "{p7}");
        assert_eq!(asked.lock().unwrap().len(), 2);
        for args in [
            json!({ "scenario": "strafe_chest", "profile": "dialup" }),
            json!({ "scenario": "strafe_chest", "tick_hz": 20 }),
            json!({ "scenario": "strafe_chest", "max_ticks": 100000 }),
        ] {
            assert!(call(&mut r, "netcode_hitreg_scenario", args).is_err());
        }
        assert_eq!(asked.lock().unwrap().len(), 2);
        // Without `net.simulate` it is refused.
        let mut r = registry(
            NetcodeSurface::new().with_hitreg(Box::new(Stub(Arc::default()))),
            Grants::only([Permission::WorldRead]),
        );
        assert!(call(
            &mut r,
            "netcode_hitreg_scenario",
            json!({ "scenario": "strafe_chest" })
        )
        .is_err());
    }

    #[test]
    fn the_tools_read_a_running_duel() {
        let mut s = duel();
        let dir = std::env::temp_dir().join(format!("euc_netcode_surface_{}", std::process::id()));
        let surface = NetcodeSurface::new()
            .with_client("client", s.clients[0].netcode.clone())
            .with_client("client_2", s.clients[1].netcode.clone())
            .with_server("server", s.server_netcode.clone())
            .with_endpoint("client", Arc::clone(&s.clients[0].endpoint))
            .with_capture_dir(&dir);
        let mut r = registry(surface, Grants::all());
        let clock = call(&mut r, "netcode_clock", json!({ "client": "client" })).unwrap();
        assert_eq!(clock["synced"], true);
        assert!(clock["lead_ms"].as_f64().unwrap() > 0.0);
        assert!(clock["interpolation"]["delay_ms"].as_f64().unwrap() > 0.0);
        let err = call(&mut r, "netcode_clock", json!({})).unwrap_err();
        assert!(err.contains("more than one client"), "{err}");
        let err = call(&mut r, "netcode_clock", json!({ "client": "nobody" })).unwrap_err();
        assert!(err.contains("not found"), "{err}");

        let b = call(&mut r, "netcode_buffers", json!({ "client": "client" })).unwrap();
        assert!(b["redundancy"].as_u64().unwrap() >= 1);
        assert!(b["interpolation"]["frames"].as_u64().unwrap() > 0);
        let conn = s.conn(0).unwrap().0;
        let sb = call(&mut r, "netcode_buffers", json!({ "connection": conn })).unwrap();
        assert!(sb["real"].as_u64().unwrap() > 100, "{sb}");
        assert_eq!(sb["malformed"], 0);

        let p = call(&mut r, "netcode_prediction", json!({ "client": "client" })).unwrap();
        assert!(
            p["totals"]["predicted_ticks"].as_u64().unwrap() > 200,
            "{p}"
        );
        // NETC-28: a clean duel never snaps.
        assert_eq!(p["totals"]["snaps"], 0, "{p}");
        assert!(p["totals"]["before_history"].is_u64(), "{p}");
        assert!(p["last_reconcile"]["before_history"].is_u64(), "{p}");
        let own = s.proxy(0, 0).unwrap();
        let pe = call(
            &mut r,
            "netcode_prediction",
            json!({ "client": "client", "entity": own.to_bits() }),
        )
        .unwrap();
        assert_eq!(pe["entity"]["id"], own.to_bits());

        // A tick the server ran: no hits in this duel, so an empty list; one long gone is not
        // found.
        let tick = s.server.clock().tick().0 - 1;
        let h = call(&mut r, "netcode_hit", json!({ "match_tick": tick })).unwrap();
        assert_eq!(h["hits"], json!([]));
        assert!(call(&mut r, "netcode_hit", json!({ "match_tick": 1 })).is_err());

        let err = call(
            &mut r,
            "netcode_inject_latency",
            json!({ "profile": "moon" }),
        )
        .unwrap_err();
        assert!(err.contains("cross_continent"), "{err}");
        let l = call(
            &mut r,
            "netcode_inject_latency",
            json!({ "profile": "cross_continent" }),
        )
        .unwrap();
        assert_eq!(l["applied"], true);
        s.frames(30);

        let cap = call(
            &mut r,
            "netcode_capture",
            json!({ "client": "client", "seconds": 1 }),
        )
        .unwrap();
        assert_eq!(cap["ticks"].as_u64().unwrap(), 60, "{cap}");
        let written = std::fs::read(cap["path"].as_str().unwrap()).unwrap();
        assert_eq!(
            euc_netcode::read_capture(&written).unwrap().records.len(),
            60
        );
        let _ = std::fs::remove_dir_all(&dir);

        // Without the permissions, the conditioner and the capture are refused.
        let surface = NetcodeSurface::new()
            .with_client("client", s.clients[0].netcode.clone())
            .with_endpoint("client", Arc::clone(&s.clients[0].endpoint));
        let mut r = registry(surface, Grants::only([Permission::WorldRead]));
        assert!(call(&mut r, "netcode_clock", json!({})).is_ok());
        for (tool, args) in [
            ("netcode_inject_latency", json!({ "profile": "lan" })),
            ("netcode_capture", json!({})),
        ] {
            let err = call(&mut r, tool, args).unwrap_err();
            assert!(
                err.contains("net.simulate") || err.contains("capture"),
                "{tool}: {err}"
            );
        }
    }
}

/// The hit log is kept only with `tools`: a build without it has no log type, no field and no
/// tool, which this test, built without `tools` (`cargo test -p euc_netcode`), shows by what it
/// can name.
#[cfg(not(feature = "tools"))]
#[test]
fn a_build_without_tools_keeps_no_hit_log() {
    // `NetcodeServer::hits_at`, `HIT_LOG_TICKS` and `NetcodeSurface` exist only with `tools`;
    // naming any of them here would not compile. The server still runs and resolves nothing
    // into a log.
    let mut s = duel();
    s.frames(10);
    assert!(s.server_netcode.connections().len() == 2);
}

/// REND-17 (R3): a remote pawn is drawn in the past by interpolation and never between ticks
/// as well. With tick interpolation installed on a client, and a game that asks to track every
/// pawn, a remote pawn is drawn bit for bit as without it and carries no previous pose; a pawn
/// the client takes over is tracked while it predicts it, and kept out again once it is given
/// back.
#[test]
fn a_remote_pawn_is_never_tick_interpolated() {
    // Each frame on client 0: the other pawn's drawn pose, and its own pawn's
    // (predicted, tracked, kept out).
    let run = |installed: bool| {
        let mut s = Scene::new(0.0, [None, None], true);
        if installed {
            for c in &mut s.clients {
                c.app
                    .add_plugin(&TickInterpolationPlugin::new(Arc::clone(&c.world)))
                    .unwrap();
            }
        }
        s.connect();
        s.frames(60);
        let (own, other) = (s.proxy(0, 0).unwrap(), s.proxy(0, 1).unwrap());
        let mut drawn = Vec::new();
        let mut states = Vec::new();
        for f in 0..420 {
            if f == 60 {
                s.own();
            }
            if f == 240 {
                let mut w = s.server_world.lock().unwrap();
                w.remove::<Owner>(s.pawns[0]).unwrap();
            }
            s.frame(&mut |i, w| {
                if i != 0 {
                    return;
                }
                drawn.push(drawn_transform(w, other).unwrap());
                assert!(w.get::<PreviousTransform>(other).is_none(), "frame {f}");
                states.push((
                    w.get::<Predicted>(own).is_some(),
                    w.get::<PreviousTransform>(own).is_some(),
                    w.get::<NoTickInterpolation>(own).is_some(),
                ));
                if installed {
                    PreviousTransform::track(w, own);
                    PreviousTransform::track(w, other);
                }
            });
        }
        (drawn, states)
    };
    let (plain, _) = run(false);
    let (drawn, states) = run(true);
    assert_eq!(drawn, plain);
    let took = states.iter().position(|s| s.0).expect("it took its pawn");
    let gave = took
        + states[took..]
            .iter()
            .position(|s| !s.0)
            .expect("it gave it back");
    assert!(states[took..].len() > 100 && gave < states.len() - 30);
    for (f, &(predicted, tracked, out)) in states.iter().enumerate() {
        if !predicted {
            assert!(!tracked && out, "remote on frame {f}: {tracked} {out}");
        } else if f > took {
            assert!(tracked && !out, "predicted on frame {f}: {tracked} {out}");
        }
    }
}

/// NETC-32 review M8: a hit confirm that reaches a client on a frame running two ticks is in its
/// `HitConfirmInbox` after the frame, once, though the `HitConfirmed` event is gone by then
/// (each tick flips the event buffers). Fire events go in on the server every few frames; the
/// client alternates frames of two ticks with frames of none, keeping pace with the server.
#[test]
fn a_confirm_on_a_frame_of_two_ticks_reaches_the_inbox_once() {
    use euc_netcode::{FireHits, FireOutcome, HitConfirmInbox, HitConfirmed};
    let mut s = Scene::new(0.0, [None, None], true);
    s.connect();
    s.own();
    s.frames(60);
    let conn = s.conn(0).expect("client 0 connected");
    let mut sent = Vec::new();
    let mut drained: Vec<u8> = Vec::new();
    let (mut events_after_frame, mut two_tick_arrivals) = (0usize, 0usize);
    for k in 0..240u32 {
        if k % 6 == 0 && sent.len() < 30 {
            let tick = s.server_core.lock().unwrap().last_send_tick().unwrap_or(0) + 1;
            let first_seq = 3 * k;
            s.server_world.lock().unwrap().send_event(FireOutcome {
                shooter: conn,
                slot: 0,
                first_seq,
                tick,
                hits: FireHits::default(),
            });
            sent.push(first_seq as u8);
        }
        s.server.step_frames(1, DT);
        let dt = if k % 2 == 1 { 2.0 * DT } else { 0.0 };
        for c in &mut s.clients {
            c.app.step_frames(1, dt);
        }
        let mut w = s.clients[0].world.lock().unwrap();
        events_after_frame += w.read_events::<HitConfirmed>().len();
        let inbox = w
            .resource_mut::<HitConfirmInbox>()
            .expect("the client's inbox");
        let before = drained.len();
        drained.extend(inbox.drain().map(|c| c.shot));
        if dt > 0.0 {
            two_tick_arrivals += drained.len() - before;
        }
    }
    assert_eq!(sent.len(), 30);
    assert_eq!(drained, sent, "every confirm once, in order");
    assert!(
        two_tick_arrivals > 0,
        "some confirms arrived on a frame of two ticks"
    );
    assert!(
        events_after_frame < sent.len(),
        "a reader of the event after the frame misses those: {events_after_frame} of {}",
        sent.len()
    );
    let w = s.clients[0].world.lock().unwrap();
    assert_eq!(w.resource::<HitConfirmInbox>().unwrap().dropped(), 0);
}

/// The inbox is bounded: past `HIT_CONFIRM_INBOX_CAP` undrained the oldest goes, counted.
#[test]
fn an_undrained_inbox_drops_its_oldest() {
    use euc_netcode::{HitConfirmInbox, HitConfirmed, HIT_CONFIRM_INBOX_CAP};
    let mut inbox = HitConfirmInbox::default();
    for k in 0..HIT_CONFIRM_INBOX_CAP + 3 {
        inbox.push(HitConfirmed {
            slot: 0,
            shot: k as u8,
            hits: 0,
            zone: None,
            server_tick: k as u64,
        });
    }
    assert_eq!((inbox.len(), inbox.dropped()), (HIT_CONFIRM_INBOX_CAP, 3));
    assert_eq!(inbox.drain().next().map(|c| c.shot), Some(3));
}

/// PHYS-47: netcode refuses physics on a pool outside the app's job mode, before it adds its
/// plugin. In a Deterministic app: physics installed with `PhysicsPlugin::install(world)`, on
/// the process's shared Normal pool, is refused naming `install_in` and `with_jobs`; a world
/// whose `SimJobs` was removed (it then steps on a Normal pool) is refused too; physics installed
/// with `install_in` passes. In a Normal app, a world given a Deterministic pool is refused. Both
/// the server's and the client's plugin check it.
#[test]
fn netcode_refuses_physics_on_a_pool_outside_the_apps_job_mode() {
    use euc_kernel::{JobMode, JobSystem};
    use euc_physics::SimJobs;
    let deterministic = JobMode::Deterministic {
        single_thread: false,
    };
    #[derive(Clone, Copy, PartialEq)]
    enum Physics {
        /// `PhysicsPlugin::install(world)`: the process's shared Normal pool.
        Detached,
        /// `PhysicsPlugin::install_in(app, world)`: the app's pool.
        InApp,
        /// `install_in`, then the world's `SimJobs` removed.
        NoJobs,
        /// `PhysicsPlugin::with_jobs` naming a Deterministic pool, installed detached.
        DeterministicPool,
    }
    let app_in = |job_mode: JobMode| {
        App::new(AppDesc {
            mode: AppMode::Test,
            tick_rate: HZ,
            job_mode,
            workers: Some(2),
            ..AppDesc::default()
        })
        .unwrap()
    };
    // One networked app in `job_mode`: its transport and replication, with physics installed
    // as `how` says. Returns the install's result and whether the app holds netcode's plugin.
    let networked = |server: bool, job_mode: JobMode, how: Physics| -> (Result<(), String>, bool) {
        let mut app = app_in(job_mode);
        let net = LoopbackNet::new();
        let (desc, port) = if server {
            let mut desc = EndpointDesc::server(PROTOCOL, layout(), server_key());
            desc.crypto.cookie_key = Some(Key::derive("cookie", b"fixed"));
            (desc, SERVER_PORT)
        } else {
            (EndpointDesc::client(PROTOCOL, layout()), 41_000)
        };
        let endpoint = Arc::new(Mutex::new(
            Endpoint::loopback(desc, &net, addr(port)).unwrap(),
        ));
        let events = Arc::new(Mutex::new(TransportEvents::default()));
        let mut world = World::new(WorldDesc::default());
        let physics = PhysicsPlugin::new(physics_desc(true)).with_step_mode(if server {
            StepMode::Full
        } else {
            StepMode::External
        });
        match how {
            Physics::Detached => physics.install(&mut world).unwrap(),
            Physics::InApp => physics.install_in(&app, &mut world).unwrap(),
            Physics::NoJobs => {
                physics.install_in(&app, &mut world).unwrap();
                world.remove_resource::<SimJobs>();
            }
            Physics::DeterministicPool => physics
                .with_jobs(Arc::new(JobSystem::with_mode(2, deterministic)))
                .install(&mut world)
                .unwrap(),
        }
        let reg = registry(&mut world);
        let world = Arc::new(Mutex::new(world));
        let transport = TransportPlugin::new(
            Arc::clone(&endpoint),
            Arc::clone(&events),
            NetClock::Simulated { start: START },
        );
        app.add_plugin(&transport).unwrap();
        let host = ReplicationHost::new(world, endpoint, events, reg).unwrap();
        let role = if server {
            NetRole::DedicatedServer
        } else {
            NetRole::Client
        };
        let replication = ReplicationPlugin::new(role, host).unwrap();
        app.add_plugin(&replication).unwrap();
        let installed = if server {
            NetcodeServerPlugin::new(
                &replication,
                prediction(),
                schema(),
                transport.poll_time(),
                NetcodeConfig::default(),
            )
            .unwrap()
            .install(&mut app)
        } else {
            NetcodeClientPlugin::new(
                &replication,
                prediction(),
                schema(),
                |_: &InputRequest, _: &mut InputFrame| true,
                NetcodeConfig::default(),
            )
            .unwrap()
            .install(&mut app)
        };
        let added = app.plugins().contains(&euc_netcode::NETCODE_PLUGIN);
        (installed.map_err(|e| e.to_string()), added)
    };
    for server in [true, false] {
        for how in [Physics::Detached, Physics::NoJobs] {
            let (refused, added) = networked(server, deterministic, how);
            let refused = refused.unwrap_err();
            assert!(refused.contains("install_in"), "{refused}");
            assert!(refused.contains("with_jobs"), "{refused}");
            assert!(refused.contains("JobMode::Normal pool"), "{refused}");
            // Refused before netcode added its plugin.
            assert!(!added);
        }
        assert_eq!(
            networked(server, deterministic, Physics::InApp),
            (Ok(()), true)
        );
        assert_eq!(
            networked(server, JobMode::Normal, Physics::Detached),
            (Ok(()), true)
        );
    }
    // Every mismatch is refused, not only a Normal pool in a Deterministic app.
    let (refused, added) = networked(true, JobMode::Normal, Physics::DeterministicPool);
    let refused = refused.unwrap_err();
    assert!(refused.contains("JobMode::Deterministic"), "{refused}");
    assert!(!added);
}

/// KERN-52: a client's ticks keep the server's time, whatever its game asks for.
#[test]
fn a_client_never_slows_its_own_clock() {
    let mut scene = Scene::new(0.0, [None, None], true);
    let flow = scene.clients[0].app.time_flow_mut();
    assert!(flow.held());
    flow.set_speed(0.25, 0.0);
    flow.freeze(0.5);
    assert_eq!(flow.advance(0.1), 0.1);
}
