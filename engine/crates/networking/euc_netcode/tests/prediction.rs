//! NETC-03: client prediction and reconciliation, with the server running the same systems.
//!
//! One server and two clients in one process over the loopback link. Each client owns a pawn:
//! a dynamic body with no gravity that a prediction system drives from the owner's input, with
//! a second system reading the body back into the replicated `PawnState`. The server runs the
//! same two systems around its own physics step. Input reaches the server through a test queue
//! with a chosen delay, so a late frame (the server repeats the last one it had) makes a
//! misprediction, and so does contact: on each client the other pawn is a kinematic proxy at its
//! last server pose, while on the server both pawns are dynamic and push each other. A static
//! wall stands in both worlds, and each client's physics world has an awake dynamic ball that
//! nothing predicts, which the live predicted tick must leave alone (it steps with
//! `step_subset`). A third entity, the vehicle, has no body and changes owner on a schedule.

use std::collections::BTreeMap;
use std::sync::Arc;

use euc_ecs::{ChildOf, Component, Entity, Resource, With, World, WorldDesc};
use euc_input::{InputFrame, InputSchema};
use euc_math::{DVec3, Quat, Vec3, WorldPos};
use euc_netcode::{
    decay_visual_offsets, send_timing_report, take_timing_report, HostOwned, InputHistory,
    NetVisualOffset, NoVisualSmoothing, Predicted, PredictedComponent, PredictedDespawn,
    PredictedPose, PredictedSpawn, PredictedStep, Prediction, PredictionClient, PredictionConfig,
    PredictionContext, PredictionServer, ServerStateOutcome, ServerStateTick, ServerTimingReport,
    SmoothingConfig, SpawnKey, VisualError,
};
use euc_physics::{
    drawn_transform, publish_tick_alpha, BodyDesc, BodyHandle, ColliderDesc, PhysicsWorld,
    PhysicsWorldDesc, PreviousTransform, ShapeRef, TickRecorder, VisualOffset, WorldTransform,
};
use euc_reflect::Reflect;
use euc_replication::{
    replication_channels, NetClass, NetClassDesc, NetReplicate, Owner, RelevancyMode, Replicated,
    ReplicationChannels, ReplicationClient, ReplicationCommandsExt, ReplicationRegistry,
    ReplicationServer,
};
use euc_transport::{
    Channel, ChannelLayout, ClientId, ConnectToken, ConnectionId, Endpoint, EndpointDesc,
    JitterModel, Key, LinkModel, LoopbackNet, LossModel, NetCodec, NetConditioner, NetInstant,
    TokenMinter, TokenParams, TransportEvents, USER_DATA_BYTES,
};

const PROTOCOL: u64 = 0x4555_435f_4e45_5443;
const TICK_US: u64 = 16_667;
const START: NetInstant = NetInstant::from_secs(1_000);
const SERVER_PORT: u16 = 40_000;
const DT: f64 = 1.0 / 60.0;
/// Ticks the clients predict ahead of the server.
const LEAD: u64 = 6;
/// The pawn's speed at full input, m/s.
const SPEED: f32 = 4.0;

/// The pawn, derived (NETC-12); `tests/derive.rs` keeps the hand-written impl as the reference.
/// Tolerances are two codec steps: server state arrives quantised and prediction runs at full
/// precision, so a correct prediction is up to half a step off, and after a correction the
/// client carries the server's quantisation error too.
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
            position: WorldPos(DVec3::new(f64::from(self.x), 0.0, f64::from(self.z))),
            rotation: Quat::IDENTITY,
            linear: Vec3::new(self.vx, 0.0, self.vz),
            angular: Vec3::ZERO,
        })
    }
}

fn schema() -> InputSchema {
    InputSchema::new(&[], &[("move_x", 8), ("move_y", 8)]).unwrap()
}

/// An input script: client and tick to the two move axes.
type Script = Box<dyn Fn(usize, u64) -> (f32, f32)>;

/// The default script: a different slow curve per client; the pawns never meet.
fn curves() -> Script {
    Box::new(|c, tick| {
        let t = tick as f32 * (0.04 + 0.013 * c as f32);
        (t.sin(), (t * 0.7 + c as f32).cos())
    })
}

/// A generated script: per client, axes held for 10 to 40 ticks at random values.
fn random_script(seed: u64) -> Script {
    let mut plan: Vec<Vec<(u64, f32, f32)>> = Vec::new();
    for c in 0..2u64 {
        let mut rng = Xs(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ (c + 1));
        let mut t = 0;
        let mut row = Vec::new();
        while t < 2000 {
            row.push((t, rng.axis(), rng.axis()));
            t += 10 + rng.below(31);
        }
        plan.push(row);
    }
    Box::new(move |c, tick| {
        let row = &plan[c];
        let k = row
            .partition_point(|(t, _, _)| *t <= tick)
            .saturating_sub(1);
        (row[k].1, row[k].2)
    })
}

/// xorshift64.
struct Xs(u64);

impl Xs {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
    fn axis(&mut self) -> f32 {
        (self.below(201) as f32 - 100.0) / 100.0
    }
}

fn frame(axes: (f32, f32), tick: u64, schema: &InputSchema) -> InputFrame {
    let mut f = InputFrame::new(tick, 2);
    f.axes[0] = axes.0;
    f.axes[1] = axes.1;
    f.quantized(schema)
}

/// Client `c`'s default input for `tick`, quantised as the wire carries it.
fn script(c: usize, tick: u64, schema: &InputSchema) -> InputFrame {
    frame(curves()(c, tick), tick, schema)
}

/// A predicted shot (NETC-14): spawned under a key every `FIRE_EVERY` ticks by each predicted
/// pawn, flying along x, and despawned at `SHOT_LIFE` ticks old.
#[derive(Reflect, NetCodec, Replicated, PredictedComponent, Clone, Copy, Debug, PartialEq)]
#[replicated(stream = snapshot, condition = All, owner_exact)]
#[predicted]
struct Shot {
    #[net(range = -512.0..=512.0, precision = 0.001)]
    #[predict(tolerance = 0.002)]
    x: f32,
    age: u16,
}
impl Component for Shot {}

/// A second predicted component a shot may carry (NETC-16): set at the spawn and never changed,
/// so the server sends it once.
#[derive(Reflect, NetCodec, Replicated, PredictedComponent, Clone, Copy, Debug, PartialEq)]
#[replicated(stream = snapshot, condition = All)]
#[predicted]
struct ShotTag {
    n: u8,
}
impl Component for ShotTag {}

/// A predicted component on the snapshot stream that no system changes: only the server does
/// (NETC-28, NETC-31). A predicted component on the event stream does not compile (NETC-31).
#[derive(Reflect, NetCodec, Replicated, PredictedComponent, Clone, Copy, Debug, PartialEq)]
#[replicated(stream = snapshot, condition = All)]
#[predicted]
struct Rank {
    n: u8,
}
impl Component for Rank {}

const FIRE_EVERY: u64 = 40;
const SHOT_LIFE: u16 = 20;

/// Whether a world fires shots, and how: only scenes that insert it do.
#[derive(Clone, Copy)]
struct Shots {
    /// The server's world: shots get `NetReplicate` and the pawn's `Owner`.
    server: Option<NetClass>,
    spawn: bool,
    despawn: bool,
    /// Added to a shot's x at its spawn: a server whose spawn differs from the prediction.
    skew: f32,
    /// A `ShotTag` each shot gets at its spawn.
    tag: Option<u8>,
}
impl Resource for Shots {}

/// The keys a client fired the first time it predicted them: one-shot effects play once a key.
#[derive(Default)]
struct Fired(Vec<u32>);
impl Resource for Fired {}

fn predicted(world: &mut World) -> Vec<Entity> {
    let mut out: Vec<Entity> = world
        .query_filtered::<Entity, With<Predicted>>()
        .iter(world)
        .collect();
    out.sort_unstable_by_key(|e| e.to_bits());
    out
}

fn body(world: &World, e: Entity) -> Option<BodyHandle> {
    world.resource::<PhysicsWorld>()?.body_of(e)
}

/// The game's prediction: input sets the pawn's velocity before the step (or moves a pawn with
/// no body), and the body is read back after it.
fn prediction() -> Prediction {
    let mut p = Prediction::new();
    p.register::<PawnState>();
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
            match body(world, e) {
                Some(b) => {
                    let physics = world.resource_mut::<PhysicsWorld>().unwrap();
                    physics
                        .set_velocity(b, Vec3::new(s.vx, 0.0, s.vz), Vec3::ZERO)
                        .unwrap();
                }
                None => {
                    s.x += s.vx * DT as f32;
                    s.z += s.vz * DT as f32;
                }
            }
            world.insert(e, s).unwrap();
        }
    });
    p.register::<Shot>();
    p.register::<ShotTag>();
    p.register::<Rank>();
    p.add_system("fire", |world: &mut World, cx: &PredictionContext<'_>| {
        let Some(rules) = world.resource::<Shots>().copied() else {
            return;
        };
        if !cx.tick.is_multiple_of(FIRE_EVERY) || !rules.spawn {
            return;
        }
        for e in predicted(world) {
            let Some(s) = world.get::<PawnState>(e).copied() else {
                continue;
            };
            // The key a game would derive from the input tick and the weapon slot.
            let key = cx.tick as u32;
            let Some(shot) = cx.spawn(world, e, key) else {
                continue;
            };
            world
                .insert(
                    shot,
                    Shot {
                        x: s.x + rules.skew,
                        age: 0,
                    },
                )
                .unwrap();
            if let Some(n) = rules.tag {
                world.insert(shot, ShotTag { n }).unwrap();
            }
            if let Some(class) = rules.server {
                // The spawn carries the pawn's owner already.
                assert_eq!(world.get::<Owner>(shot), world.get::<Owner>(e));
                world
                    .insert(
                        shot,
                        NetReplicate {
                            class,
                            template: None,
                        },
                    )
                    .unwrap();
            } else if cx.first_time_predicted
                && let Some(log) = world.resource_mut::<Fired>()
            {
                log.0.push(key);
            }
        }
    });
    p.add_system("fly", |world: &mut World, cx: &PredictionContext<'_>| {
        let Some(rules) = world.resource::<Shots>().copied() else {
            return;
        };
        for e in predicted(world) {
            let Some(mut shot) = world.get::<Shot>(e).copied() else {
                continue;
            };
            shot.x += 0.25;
            shot.age += 1;
            world.insert(e, shot).unwrap();
            if shot.age >= SHOT_LIFE && rules.despawn {
                cx.despawn(world, e);
            }
        }
    });
    p.add_after_physics(
        "read_back",
        |world: &mut World, _cx: &PredictionContext<'_>| {
            for e in predicted(world) {
                let Some(b) = body(world, e) else { continue };
                let physics = world.resource::<PhysicsWorld>().unwrap();
                let (pos, _) = physics.body_pose(b).unwrap();
                let (lin, _) = physics.body_velocity(b).unwrap();
                let s = PawnState {
                    x: pos.0.x as f32,
                    z: pos.0.z as f32,
                    vx: lin.x,
                    vz: lin.z,
                };
                world.insert(e, s).unwrap();
            }
        },
    );
    p.add_after_physics(
        "footsteps",
        |world: &mut World, cx: &PredictionContext<'_>| {
            if cx.first_time_predicted
                && let Some(steps) = world.resource_mut::<Footsteps>()
            {
                steps.0.push(cx.tick);
            }
        },
    );
    p
}

/// The one-shot effect the clients record: one footstep a predicted tick, first time only.
#[derive(Default)]
struct Footsteps(Vec<u64>);
impl Resource for Footsteps {}

/// The drawn position of `e` (x, z): its simulated state plus its visual offset.
fn drawn(world: &World, e: Entity) -> Option<(f32, f32)> {
    let s = world.get::<PawnState>(e)?;
    let o = world.get::<NetVisualOffset>(e).copied().unwrap_or_default();
    Some((s.x + o.translation.x, s.z + o.translation.z))
}

fn physics() -> PhysicsWorld {
    PhysicsWorld::new(PhysicsWorldDesc {
        deterministic: true,
        ..PhysicsWorldDesc::default()
    })
    .unwrap()
}

const PAWN_RADIUS: f32 = 0.5;

fn pos(s: &PawnState) -> WorldPos {
    WorldPos(DVec3::new(f64::from(s.x), 0.0, f64::from(s.z)))
}

/// A pawn's body: dynamic for a pawn its world simulates, kinematic for a remote one.
fn add_pawn_body(world: &mut World, e: Entity, dynamic: bool) {
    // An owned entity with no pawn state (a held weapon) has no body.
    let Some(&s) = world.get::<PawnState>(e) else {
        return;
    };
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
        .attach_collider(b, &ColliderDesc::new(ShapeRef::sphere(PAWN_RADIUS)))
        .unwrap();
}

fn add_body(world: &mut World, e: Entity) {
    add_pawn_body(world, e, true);
}

/// The wall pawns are pushed into: a static slab at x = -8.
const WALL_X: f64 = -8.0;

fn add_wall(physics: &mut PhysicsWorld) {
    let b = physics
        .create_body(&BodyDesc::fixed(WorldPos(DVec3::new(
            WALL_X - 0.5,
            0.0,
            0.0,
        ))))
        .unwrap();
    physics
        .attach_collider(
            b,
            &ColliderDesc::new(ShapeRef::cuboid(Vec3::new(0.5, 2.0, 30.0))),
        )
        .unwrap();
}

/// Where each client's cosmetic ball starts: far from everything, moving at 1 m/s.
const BALL_AT: f64 = 60.0;

fn add_ball(physics: &mut PhysicsWorld) -> BodyHandle {
    let b = physics
        .create_body(&BodyDesc {
            gravity_scale: 0.0,
            can_sleep: false,
            linear_velocity: Vec3::new(1.0, 0.0, 0.0),
            ..BodyDesc::dynamic(WorldPos(DVec3::new(0.0, 0.0, BALL_AT)))
        })
        .unwrap();
    physics
        .attach_collider(b, &ColliderDesc::new(ShapeRef::sphere(0.5)))
        .unwrap();
    b
}

fn registry(world: &mut World) -> Arc<ReplicationRegistry> {
    let mut b = ReplicationRegistry::builder();
    b.register::<PawnState>().unwrap();
    b.register::<Shot>().unwrap();
    b.register::<SpawnKey>().unwrap();
    b.register::<ShotTag>().unwrap();
    b.register::<Rank>().unwrap();
    b.register::<euc_netcode::NetTeleport>().unwrap();
    b.register_class(NetClassDesc::new("pawn", 150.0)).unwrap();
    b.register_class(NetClassDesc::new("shot", 150.0)).unwrap();
    Arc::new(b.finish(world).unwrap())
}

fn layout() -> ChannelLayout {
    replication_channels(ChannelLayout::builder().channel("input", Channel::Unreliable, 10))
        .build()
        .unwrap()
}

fn server_key() -> Key {
    Key::derive("euc netcode tests", b"server")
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

struct Client {
    id: u64,
    world: World,
    endpoint: Endpoint,
    events: TransportEvents,
    core: ReplicationClient,
    predict: PredictionClient,
    history: InputHistory,
    /// Each predicted tick, whether the vehicle was predicted after it.
    vehicle_log: Vec<(u64, bool)>,
    /// Each predicted tick, the vehicle's state in the client world after it.
    vehicle_states: Vec<(u64, Option<PawnState>)>,
    /// The awake dynamic body nothing predicts.
    ball: BodyHandle,
    /// Each reconcile's largest correction, in metres.
    corrections: Vec<f32>,
    /// Each correction to the own pawn: how far its drawn position moved at that instant.
    drawn_jumps: Vec<f32>,
    /// Each frame: how far the own pawn's drawn position moved, beyond its simulated move.
    drawn_easing: Vec<f32>,
    /// The own pawn's simulated state after each predicted tick.
    sim_log: Vec<PawnState>,
    /// REND-17: when set, the own pawn is tick-interpolated by hand, as a game stepping its
    /// world does, and each reconcile runs on a frame between two ticks.
    tick_interp: Option<TickRecorder>,
    /// With `tick_interp`: each reconcile that corrected the own pawn.
    corrected_frames: Vec<CorrectedFrame>,
    /// NETC-28: the client neither predicts nor sends input before this server tick, so its
    /// prediction starts with its lead already built.
    hold_until: u64,
    /// NETC-28: the next predicted tick goes through a clock sync `Resync`.
    resync_next: bool,
    /// NETC-45: steps left with the client's frame stalled: it neither sends, receives,
    /// reconciles nor predicts, and then predicts every tick it missed at once.
    frozen: u64,
    /// The newest tick the client predicted.
    predicted_to: Option<u64>,
    /// NETC-45: a tick the client steps past without predicting it, so its history has no slot
    /// for it.
    unpredicted: Option<u64>,
    /// NETC-45, with the scene's `count`: the reconciles that only skipped states older than
    /// the ring and the most one allocated, and the fewest allocations of a reconcile that
    /// compared inside the history and corrected nothing.
    skip_reconciles: u64,
    skip_allocations: u64,
    plain_allocations: u64,
    /// NETC-41 review C1: written over the own pawn's `NetTeleport` in the client world after
    /// each receive, before the reconcile, so the world holds a stamp no state carried.
    world_stamp: Option<euc_netcode::NetTeleport>,
}

/// A frame between two ticks on which a reconcile corrected the own pawn (REND-17).
#[derive(Clone, Copy, Debug)]
struct CorrectedFrame {
    alpha: f32,
    /// The correction, in metres.
    moved: f32,
    /// How far the drawn pose moved along x on the frame, tick interpolation on.
    drawn: f64,
    /// How far it moves without tick interpolation: the simulated pose plus its offset.
    plain: f64,
    /// Whether the drawn pose after the correction is the newest pose plus its offset exactly.
    at_newest: bool,
    teleport: bool,
}

/// The game's part of REND-17 in this scene: the pawn's `WorldTransform` follows its state.
fn mirror_pose(world: &mut World, e: Entity) {
    if let Some(s) = world.get::<PawnState>(e).copied() {
        world.insert(e, WorldTransform::at(pos(&s))).unwrap();
    }
}

/// `e`'s pose without tick interpolation: simulated plus its offset.
fn plain_pose(world: &World, e: Entity) -> WorldTransform {
    world
        .get::<WorldTransform>(e)
        .unwrap()
        .drawn(world.get::<VisualOffset>(e))
}

/// The input queue to the server: (server tick it arrives at, client, frame).
type Queue = Vec<(u64, usize, InputFrame)>;

struct Scene {
    /// Keeps the loopback network alive.
    _net: LoopbackNet,
    schema: InputSchema,
    server_world: World,
    server_endpoint: Endpoint,
    server_events: TransportEvents,
    server: ReplicationServer,
    prediction: PredictionServer,
    clients: Vec<Client>,
    pawns: Vec<Entity>,
    vehicle: Entity,
    queue: Queue,
    /// The newest frame the server had, per client.
    last: BTreeMap<usize, InputFrame>,
    now: NetInstant,
    tick: u64,
    /// Extra input delay in ticks, beyond the 2-tick base, for one frame: `(tick) -> extra`.
    input_delay: Box<dyn FnMut(u64) -> u64>,
    /// Server ticks whose input for some client arrived late and was repeated.
    late_inputs: u32,
    timing: Option<ServerTimingReport>,
    script: Script,
    /// The server's state of each pawn after each tick.
    server_log: BTreeMap<u64, [PawnState; 2]>,
    /// The server's newest tick: `tick` unless the server stalled and has not caught up.
    server_tick: u64,
    /// NETC-45: steps left with the server stalled: it neither receives, ticks nor sends.
    server_silent: u64,
    /// The most server ticks a step runs while the server catches up after a stall.
    catch_up: u64,
    /// The process's allocation count, when `tests/alloc.rs` runs the scene (NETC-45).
    count: Option<fn() -> u64>,
}

fn link(seed: u64, loss: f32, latency_ms: f32) -> NetConditioner {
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

impl Scene {
    fn new(conditioner: impl Fn(usize) -> NetConditioner, config: PredictionConfig) -> Self {
        Self::scripted(conditioner, config, curves())
    }

    /// A scene whose clients follow `script` from the first tick.
    fn scripted(
        conditioner: impl Fn(usize) -> NetConditioner,
        config: PredictionConfig,
        script: Script,
    ) -> Self {
        Self::held(conditioner, config, script, [0, 0])
    }

    /// A scene whose client `i` predicts only from server tick `hold[i]` (NETC-28).
    fn held(
        conditioner: impl Fn(usize) -> NetConditioner,
        config: PredictionConfig,
        script: Script,
        hold: [u64; 2],
    ) -> Self {
        let net = LoopbackNet::new();
        let mut desc = EndpointDesc::server(PROTOCOL, layout(), server_key());
        desc.crypto.cookie_key = Some(Key::derive("cookie", b"fixed"));
        desc.server_info = 60;
        let server_endpoint = Endpoint::loopback(desc, &net, addr(SERVER_PORT)).unwrap();
        let mut server_world = World::new(WorldDesc::default());
        let reg = registry(&mut server_world);
        let mut ph = physics();
        add_wall(&mut ph);
        server_world.insert_resource(ph);
        let channels = ReplicationChannels::from_layout(server_endpoint.layout()).unwrap();
        let mut server = ReplicationServer::new(Arc::clone(&reg), channels);
        server.set_relevancy_mode(RelevancyMode::Everyone);
        let mut clients = Vec::new();
        for (i, &hold_until) in hold.iter().enumerate() {
            let id = i as u64 + 1;
            let mut desc = EndpointDesc::client(PROTOCOL, layout());
            desc.conditioner = Some(conditioner(i));
            let mut endpoint = Endpoint::loopback(desc, &net, addr(41_000 + i as u16)).unwrap();
            endpoint.connect(START, token_for(id)).unwrap();
            let mut world = World::new(WorldDesc::default());
            let reg = registry(&mut world);
            let mut ph = physics();
            add_wall(&mut ph);
            let ball = add_ball(&mut ph);
            world.insert_resource(ph);
            world.insert_resource(Footsteps::default());
            let channels = ReplicationChannels::from_layout(endpoint.layout()).unwrap();
            let mut core = ReplicationClient::new(reg, channels);
            let predict = PredictionClient::new(prediction(), config);
            predict.install(&mut core).unwrap();
            clients.push(Client {
                id,
                world,
                endpoint,
                events: TransportEvents::default(),
                core,
                predict,
                history: InputHistory::new(128),
                vehicle_log: Vec::new(),
                vehicle_states: Vec::new(),
                ball,
                corrections: Vec::new(),
                drawn_jumps: Vec::new(),
                drawn_easing: Vec::new(),
                sim_log: Vec::new(),
                tick_interp: None,
                corrected_frames: Vec::new(),
                hold_until,
                resync_next: false,
                frozen: 0,
                predicted_to: None,
                unpredicted: None,
                skip_reconciles: 0,
                skip_allocations: 0,
                plain_allocations: u64::MAX,
                world_stamp: None,
            });
        }
        let class = reg.class("pawn").unwrap();
        let spawn = |world: &mut World, x: f32| {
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
            // NETC-41: every entity the server may teleport carries the stamp from its spawn.
            world
                .insert(e, euc_netcode::NetTeleport::default())
                .unwrap();
            e
        };
        let pawns = vec![
            spawn(&mut server_world, -5.0),
            spawn(&mut server_world, 5.0),
        ];
        let vehicle = spawn(&mut server_world, 20.0);
        for &p in &pawns {
            add_body(&mut server_world, p);
        }
        let mut scene = Self {
            _net: net,
            schema: schema(),
            server_world,
            server_endpoint,
            server_events: TransportEvents::default(),
            server,
            prediction: PredictionServer::new(prediction()),
            clients,
            pawns,
            vehicle,
            queue: Vec::new(),
            last: BTreeMap::new(),
            now: START,
            tick: 0,
            input_delay: Box::new(|_| 0),
            late_inputs: 0,
            timing: None,
            script,
            server_log: BTreeMap::new(),
            server_tick: 0,
            server_silent: 0,
            catch_up: 1,
            count: None,
        };
        scene.connect();
        scene
    }

    fn conn(&self, i: usize) -> Option<ConnectionId> {
        let id = ClientId(self.clients[i].id);
        self.server_endpoint
            .connections()
            .find(|c| c.client_id() == id && c.is_connected())
            .map(|c| c.id())
    }

    /// Steps until both clients connect, gives each its pawn, and lets ownership arrive.
    fn connect(&mut self) {
        for _ in 0..200 {
            if self.clients.iter().all(|c| c.core.server_tick().is_some())
                && (0..2).all(|i| self.conn(i).is_some())
            {
                break;
            }
            self.step();
        }
        for i in 0..2 {
            let conn = self.conn(i).expect("client connected");
            self.server_world
                .insert(self.pawns[i], Owner(conn))
                .unwrap();
        }
        self.run(30);
    }

    fn proxy(&self, i: usize, e: Entity) -> Option<Entity> {
        let net = self.server.net_entity(e)?;
        self.clients[i].core.map().entity(net)
    }

    /// One server tick: the server receives, takes this tick's input, runs the prediction
    /// systems around its physics step and sends; each client receives, reconciles and predicts
    /// `tick + LEAD`.
    fn step(&mut self) {
        self.now = self.now.add_micros(TICK_US);
        self.tick += 1;
        let (now, tick) = (self.now, self.tick);
        for c in &mut self.clients {
            if c.frozen == 0 {
                c.endpoint.flush(now).unwrap();
            }
        }
        // Server: one tick a step, none while it is stalled, and up to `catch_up` after.
        let runs = if self.server_silent > 0 {
            self.server_silent -= 1;
            0
        } else {
            (tick - self.server_tick).min(self.catch_up.max(1))
        };
        for _ in 0..runs {
            self.server_tick += 1;
            self.server_step(now, tick, self.server_tick);
        }
        self.client_step(now, tick);
    }

    /// One server tick `tick` at the scene's step `step`: the server receives, takes the tick's
    /// input, runs the prediction systems around its physics step and sends.
    fn server_step(&mut self, now: NetInstant, step: u64, tick: u64) {
        self.server_endpoint
            .poll(now, &mut self.server_events)
            .unwrap();
        self.server
            .receive(
                &mut self.server_world,
                &mut self.server_endpoint,
                &self.server_events,
                tick,
            )
            .unwrap();
        let mut by_connection = BTreeMap::new();
        for i in 0..self.clients.len() {
            let Some(conn) = self.conn(i) else { continue };
            let arrived = self
                .queue
                .iter()
                .position(|(at, c, f)| *c == i && f.tick == tick && *at <= step);
            match arrived {
                Some(k) => {
                    let (_, _, f) = self.queue.swap_remove(k);
                    self.last.insert(i, f);
                }
                None => {
                    if self.last.contains_key(&i) {
                        self.late_inputs += 1;
                    }
                }
            }
            self.queue.retain(|(_, c, f)| *c != i || f.tick > tick);
            if let Some(f) = self.last.get(&i) {
                by_connection.insert(conn, f.clone());
            }
        }
        let conns: Vec<Option<ConnectionId>> =
            (0..self.clients.len()).map(|i| self.conn(i)).collect();
        let w = &mut self.server_world;
        self.prediction
            .run_before_physics(w, tick, &by_connection, None);
        let bodies: Vec<BodyHandle> = self.pawns.iter().filter_map(|&p| body(w, p)).collect();
        let jobs = euc_kernel::JobSystem::new(0);
        w.resource_mut::<PhysicsWorld>()
            .unwrap()
            .step_subset(&jobs, DT, &bodies)
            .unwrap();
        self.prediction
            .run_after_physics(w, tick, &by_connection, None);
        let states = [0, 1].map(|k| *w.get::<PawnState>(self.pawns[k]).unwrap());
        self.server_log.insert(tick, states);
        if let Some(report) = &self.timing {
            for conn in conns.iter().flatten() {
                {
                    let conn = *conn;
                    send_timing_report(&mut self.server, conn, report).unwrap();
                }
            }
        }
        self.server
            .send(w, &mut self.server_endpoint, tick)
            .unwrap();
        self.server_endpoint.flush(now).unwrap();
    }

    /// The clients' part of step `tick`: each receives, reconciles and predicts `tick + LEAD`.
    fn client_step(&mut self, now: NetInstant, tick: u64) {
        let count = self.count;
        let vehicle_net = self.server.net_entity(self.vehicle);
        let pawn_nets: Vec<_> = self
            .pawns
            .iter()
            .map(|&p| self.server.net_entity(p))
            .collect();
        for (i, c) in self.clients.iter_mut().enumerate() {
            if c.frozen > 0 {
                c.frozen -= 1;
                continue;
            }
            c.endpoint.poll(now, &mut c.events).unwrap();
            c.core
                .receive(&mut c.world, &mut c.endpoint, &c.events)
                .unwrap();
            let own = pawn_nets[i].and_then(|n| c.core.map().entity(n));
            if let (Some(e), Some(stamp)) = (own, c.world_stamp) {
                c.world.insert(e, stamp).unwrap();
            }
            let drawn_before = own.and_then(|e| drawn(&c.world, e));
            // REND-17: a frame between two ticks, a quarter or three quarters of the way.
            let alpha = if tick.is_multiple_of(2) { 0.25 } else { 0.75 };
            let between = own.filter(|_| c.tick_interp.is_some()).map(|e| {
                mirror_pose(&mut c.world, e);
                PreviousTransform::track(&mut c.world, e);
                publish_tick_alpha(&mut c.world, alpha, 0, 0);
                (
                    e,
                    drawn_transform(&c.world, e).unwrap(),
                    plain_pose(&c.world, e),
                )
            });
            let counted = count.map(|f| f());
            let report = c.predict.reconcile(&mut c.world, &c.history);
            if let (Some(f), Some(before)) = (count, counted) {
                let allocated = f() - before;
                let r = &report;
                if r.too_old_skipped > 0 && r.compared == 0 {
                    c.skip_allocations = c.skip_allocations.max(allocated);
                    c.skip_reconciles += 1;
                } else if r.too_old_skipped == 0
                    && r.compared > r.too_old + r.ahead
                    && r.rollbacks == 0
                    && r.max_position_error_m == 0.0
                {
                    c.plain_allocations = c.plain_allocations.min(allocated);
                }
            }
            if let Some((e, drawn0, plain0)) = between {
                // The game's re-simulation leaves the pawn's transform at its corrected state.
                mirror_pose(&mut c.world, e);
                if report.max_position_error_m > 0.0 {
                    let drawn1 = drawn_transform(&c.world, e).unwrap();
                    let plain1 = plain_pose(&c.world, e);
                    c.corrected_frames.push(CorrectedFrame {
                        alpha,
                        moved: report.max_position_error_m,
                        drawn: drawn1.position.0.x - drawn0.position.0.x,
                        plain: plain1.position.0.x - plain0.position.0.x,
                        at_newest: drawn1 == plain1,
                        teleport: c.world.get::<PreviousTransform>(e).unwrap().teleport,
                    });
                }
            }
            c.corrections.push(report.max_position_error_m);
            if report.max_position_error_m > 0.0
                && let (Some(a), Some(b)) = (drawn_before, own.and_then(|e| drawn(&c.world, e)))
            {
                c.drawn_jumps
                    .push(((b.0 - a.0).powi(2) + (b.1 - a.1).powi(2)).sqrt());
            }
            // The other pawn is a kinematic proxy moved to its newest server pose.
            for (j, net) in pawn_nets.iter().enumerate() {
                let Some(e) = net.and_then(|n| c.core.map().entity(n)) else {
                    continue;
                };
                if j == i || c.world.get::<Predicted>(e).is_some() {
                    continue;
                }
                let Some(s) = c.world.get::<PawnState>(e).copied() else {
                    continue;
                };
                match body(&c.world, e) {
                    None => add_pawn_body(&mut c.world, e, false),
                    Some(b) => c
                        .world
                        .resource_mut::<PhysicsWorld>()
                        .unwrap()
                        .set_kinematic_target(b, pos(&s), Quat::IDENTITY)
                        .unwrap(),
                }
            }
            if tick < c.hold_until {
                continue;
            }
            // A predicted pawn gets its body the tick after it is first predicted.
            for e in predicted(&mut c.world) {
                let is_vehicle = c.core.map().net(e) == vehicle_net;
                if body(&c.world, e).is_none() && !is_vehicle {
                    add_body(&mut c.world, e);
                }
            }
            // Every tick since the last predicted one: one, or the ticks a stalled frame missed.
            let to = tick + LEAD;
            let from = match c.predicted_to {
                Some(last) if last < to => last + 1,
                _ => to,
            };
            c.predicted_to = Some(to);
            for p in from..=to {
                let frame = frame((self.script)(i, p), p, &self.schema);
                c.history.push(frame.clone()).unwrap();
                let at = tick + 2 + (self.input_delay)(p);
                self.queue.push((at, i, frame.clone()));
                let sim_before = own.and_then(|e| c.world.get::<PawnState>(e).copied());
                let drawn_prev = own.and_then(|e| drawn(&c.world, e));
                if let Some(recorder) = &mut c.tick_interp {
                    recorder.record(&mut c.world);
                }
                if c.unpredicted == Some(p) {
                    continue;
                }
                if std::mem::take(&mut c.resync_next) {
                    c.predict.advance(
                        &mut c.world,
                        &mut c.core,
                        PredictedStep::Resync { tick: p },
                        Some(&frame),
                    );
                } else {
                    c.predict.predict(&mut c.world, &c.core, p, Some(&frame));
                }
                if let (Some(e), true) = (own, c.tick_interp.is_some()) {
                    mirror_pose(&mut c.world, e);
                }
                // One render frame a tick: the offsets ease.
                decay_visual_offsets(&mut c.world, DT as f32);
                if let Some(e) = own
                    && let (Some(s0), Some(s1)) = (sim_before, c.world.get::<PawnState>(e).copied())
                    && let (Some(d0), Some(d1)) = (drawn_prev, drawn(&c.world, e))
                {
                    let ex = (d1.0 - d0.0) - (s1.x - s0.x);
                    let ez = (d1.1 - d0.1) - (s1.z - s0.z);
                    c.drawn_easing.push((ex * ex + ez * ez).sqrt());
                    c.sim_log.push(s1);
                }
                let vehicle = vehicle_net.and_then(|n| c.core.map().entity(n));
                let on = vehicle.is_some_and(|v| c.world.get::<Predicted>(v).is_some());
                c.vehicle_log.push((p, on));
                c.vehicle_states.push((
                    p,
                    vehicle.and_then(|v| c.world.get::<PawnState>(v).copied()),
                ));
            }
        }
    }

    fn run(&mut self, ticks: u64) {
        for _ in 0..ticks {
            self.step();
        }
    }

    /// Client `i`'s predicted state of the server entity `e` at the server's tick, and the
    /// server's.
    fn pair(&self, i: usize, e: Entity) -> (PawnState, PawnState) {
        let proxy = self.proxy(i, e).expect("proxy");
        (
            self.clients[i]
                .predict
                .predicted_at::<PawnState>(proxy, self.server_tick)
                .expect("the server's tick is in the ring"),
            *self.server_world.get::<PawnState>(e).unwrap(),
        )
    }
}

fn clean(seed: usize) -> NetConditioner {
    link(seed as u64, 0.0, 30.0)
}

#[test]
fn each_client_predicts_only_its_own_pawn() {
    let mut s = Scene::new(clean, PredictionConfig::default());
    s.run(20);
    for i in 0..2 {
        let own = s.proxy(i, s.pawns[i]).unwrap();
        let other = s.proxy(i, s.pawns[1 - i]).unwrap();
        let w = &mut s.clients[i].world;
        assert_eq!(predicted(w), vec![own], "client {i}");
        // The other pawn is a kinematic proxy.
        let b = body(w, other).unwrap();
        let kind = w.resource::<PhysicsWorld>().unwrap().body_kind(b);
        assert_eq!(kind, Some(euc_physics::BodyKind::Kinematic));
    }
    // The server predicts both owned pawns and not the unowned vehicle.
    let mut on = predicted(&mut s.server_world);
    on.sort_unstable_by_key(|e| e.to_bits());
    let mut want = s.pawns.clone();
    want.sort_unstable_by_key(|e| e.to_bits());
    assert_eq!(on, want);
}

#[test]
fn a_clean_link_never_rolls_back() {
    let mut s = Scene::new(clean, PredictionConfig::default());
    s.run(60);
    let before: Vec<_> = s
        .clients
        .iter()
        .map(|c| c.predict.stats().clone())
        .collect();
    s.run(300);
    for (i, c) in s.clients.iter().enumerate() {
        let st = c.predict.stats();
        let compared = st.compared - before[i].compared;
        // Two states can arrive in one receive; only the newest is compared.
        assert!(compared >= 200, "client {i} compared {compared}");
        assert_eq!(st.rollbacks, before[i].rollbacks, "client {i}: {st:?}");
        assert_eq!(st.too_old, before[i].too_old);
    }
    assert_eq!(s.late_inputs, 0);
}

#[test]
fn late_input_rolls_back_and_the_client_converges() {
    for seed in 0..4u64 {
        let mut s = Scene::new(
            |i| link(seed * 7 + i as u64, 0.05, 30.0),
            PredictionConfig::default(),
        );
        s.run(30);
        // Frames arrive up to 8 ticks late from here on: the server repeats the last it had.
        let mut rng = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
        s.input_delay = Box::new(move |_| {
            rng ^= rng << 13;
            rng ^= rng >> 7;
            rng ^= rng << 17;
            if rng % 100 < 10 {
                4 + rng % 5
            } else {
                0
            }
        });
        let mut worst = 0.0f32;
        for _ in 0..400 {
            s.step();
            for c in &s.clients {
                worst = worst.max(c.predict.last_report().max_position_error_m);
            }
        }
        let rollbacks: u64 = s.clients.iter().map(|c| c.predict.stats().rollbacks).sum();
        assert!(s.late_inputs > 0, "seed {seed}");
        assert!(rollbacks > 0, "seed {seed}: late input caused no rollback");
        // Late input moves a pawn by at most 8 ticks at full speed.
        assert!(
            worst < 8.0 * SPEED * DT as f32 * 1.5,
            "seed {seed}: {worst}"
        );
        println!("seed {seed}: {rollbacks} rollbacks, largest correction {worst:.3} m");
        // Input on time again: once the late ticks leave the ring, nothing rolls back and each
        // client's pawn leads the server's by its lead along its velocity.
        s.input_delay = Box::new(|_| 0);
        s.run(60);
        let before: Vec<u64> = s
            .clients
            .iter()
            .map(|c| c.predict.stats().rollbacks)
            .collect();
        s.run(120);
        for (i, before) in before.iter().enumerate() {
            assert_eq!(
                s.clients[i].predict.stats().rollbacks,
                *before,
                "seed {seed}"
            );
            let (c, sv) = s.pair(i, s.pawns[i]);
            assert!(
                PawnState::matches(&c, &sv),
                "seed {seed} client {i}: {c:?} {sv:?}"
            );
        }
    }
}

/// The ruled check: with nothing changed, a re-simulation from any tick in the ring reproduces
/// the history and the world bit for bit.
#[test]
fn resimulation_without_a_server_change_is_bit_identical() {
    let mut s = Scene::new(clean, PredictionConfig::default());
    s.run(40);
    let c = &mut s.clients[0];
    let own = predicted(&mut c.world)[0];
    let b = body(&c.world, own).expect("pawn has a body");
    let state = *c.world.get::<PawnState>(own).unwrap();
    let pose = c
        .world
        .resource::<PhysicsWorld>()
        .unwrap()
        .body_pose(b)
        .unwrap();
    let vel = c
        .world
        .resource::<PhysicsWorld>()
        .unwrap()
        .body_velocity(b)
        .unwrap();
    let newest = c.predict.newest_tick().unwrap();
    let ring = c.predict.config().ring_ticks() as u64;
    for back in [1, 5, ring - 1] {
        let ticks = c
            .predict
            .resimulate(&mut c.world, &c.history, newest - back)
            .expect("in the ring");
        assert_eq!(u64::from(ticks), back);
        let again = *c.world.get::<PawnState>(own).unwrap();
        let physics = c.world.resource::<PhysicsWorld>().unwrap();
        assert_eq!(
            [state.x, state.z, state.vx, state.vz].map(f32::to_bits),
            [again.x, again.z, again.vx, again.vz].map(f32::to_bits),
            "back {back}"
        );
        assert_eq!(physics.body_pose(b).unwrap(), pose, "back {back}");
        assert_eq!(physics.body_velocity(b).unwrap(), vel, "back {back}");
    }
    assert!(c
        .predict
        .resimulate(&mut c.world, &c.history, newest - ring)
        .is_none());
    // The live tick steps only the predicted bodies: the awake ball nothing predicts has not
    // moved in 40-odd predicted ticks, though it has a velocity.
    let physics = c.world.resource::<PhysicsWorld>().unwrap();
    let (ball, _) = physics.body_pose(c.ball).unwrap();
    assert_eq!(ball, WorldPos(DVec3::new(0.0, 0.0, BALL_AT)));
}

/// The server moves a pawn by the code the client predicts with: replaying the server's inputs
/// through the client's systems gives the server's state.
#[test]
fn the_server_runs_the_same_systems() {
    let mut s = Scene::new(clean, PredictionConfig::default());
    s.run(200);
    for i in 0..2 {
        // What client i predicted for the server's current tick is the server's state, within
        // wire precision.
        let (c, sv) = s.pair(i, s.pawns[i]);
        assert!(PawnState::matches(&c, &sv), "client {i}: {c:?} {sv:?}");
        // The server state moved: input drives it on the server too.
        assert!(sv.x != if i == 0 { -5.0 } else { 5.0 } || sv.z != 0.0);
    }
}

#[test]
fn a_state_older_than_the_ring_snaps() {
    // A 50 ms window is 4 ticks: a state arrives about 2 ticks after the server sent it, and
    // the client predicts 6 ahead, so every state is older than the history.
    let config = PredictionConfig {
        max_rewind_ms: 50,
        ..PredictionConfig::default()
    };
    let mut s = Scene::new(clean, config);
    s.run(100);
    let st = s.clients[0].predict.stats();
    assert!(st.too_old > 0, "{st:?}");
    assert_eq!(st.rollbacks, 0, "{st:?}");
    // After a snap the history holds the snapped state at the tick before the newest: one of the
    // server's recent states, which the pawn (moving every tick) never predicted on its own.
    let mut checked = 0;
    for _ in 0..20 {
        s.step();
        if s.clients[0].predict.last_report().too_old == 0 {
            // No state arrived this tick.
            continue;
        }
        checked += 1;
        let c = &s.clients[0];
        let own = s.proxy(0, s.pawns[0]).unwrap();
        let newest = c.predict.newest_tick().unwrap();
        let snapped = c
            .predict
            .predicted_at::<PawnState>(own, newest - 1)
            .unwrap();
        let recent = s.server_log.range(s.tick - 12..=s.tick);
        assert!(
            recent
                .into_iter()
                .any(|(_, st)| PawnState::matches(&snapped, &st[0])),
            "{snapped:?}"
        );
    }
    assert!(checked >= 10, "{checked}");
}

#[test]
fn ring_matches_the_rewind_window() {
    assert_eq!(PredictionConfig::default().ring_ticks(), 16);
    let c = PredictionConfig {
        max_rewind_ms: 100,
        ..PredictionConfig::default()
    };
    assert_eq!(c.ring_ticks(), 7);
    // NETC-64: three ticks more at 30 Hz, for what is counted in ticks and lasts longer there.
    let at = |tick_hz| PredictionConfig {
        tick_hz,
        ..PredictionConfig::default()
    };
    assert_eq!((at(30).ring_ticks(), at(128).ring_ticks()), (11, 33));
}

/// A scheduled vehicle entry and exit start and stop prediction at the change's tick on the
/// predicted timeline, ahead of the server stream.
#[test]
fn vehicle_entry_and_exit_follow_the_predicted_timeline() {
    let mut s = Scene::new(clean, PredictionConfig::default());
    let late = s.clients[0].predict.stats().late_ownership;
    let conn = s.conn(0).unwrap();
    let enter = s.tick + 20;
    let leave = s.tick + 60;
    s.server_world.set_owner(s.vehicle, Some(conn), Some(enter));
    s.run(30);
    s.server_world.set_owner(s.vehicle, None, Some(leave));
    s.run(60);
    let log = &s.clients[0].vehicle_log;
    let first_on = log.iter().find(|(_, on)| *on).map(|(t, _)| *t);
    assert_eq!(first_on, Some(enter), "{log:?}");
    let first_off = log
        .iter()
        .find(|(t, on)| *t > enter && !*on)
        .map(|(t, _)| *t);
    assert_eq!(first_off, Some(leave), "{log:?}");
    assert!(log.iter().all(|(t, on)| *on == (*t >= enter && *t < leave)));
    // Client 1 never predicts it.
    assert!(s.clients[1].vehicle_log.iter().all(|(_, on)| !on));
    assert_eq!(s.clients[0].predict.stats().late_ownership, late);
    // While client 0 drove it, the vehicle moved on the server.
    let v = *s.server_world.get::<PawnState>(s.vehicle).unwrap();
    assert!(v.x != 20.0 || v.z != 0.0);
}

/// A change whose tick the predicted timeline has already passed starts prediction at once and
/// is counted.
#[test]
fn a_late_ownership_change_starts_at_once_and_counts() {
    let mut s = Scene::new(clean, PredictionConfig::default());
    let late = s.clients[0].predict.stats().late_ownership;
    let conn = s.conn(0).unwrap();
    let at = s.tick + 1;
    s.server_world.set_owner(s.vehicle, Some(conn), Some(at));
    s.run(10);
    let log = &s.clients[0].vehicle_log;
    let first_on = log.iter().find(|(_, on)| *on).map(|(t, _)| *t).unwrap();
    assert!(first_on > at + 1, "{log:?}");
    assert_eq!(s.clients[0].predict.stats().late_ownership, late + 1);
}

/// A notice that arrives with its `at_tick` already behind the predicted tick, but before the
/// server stream reaches it: prediction starts at once, ahead of the stream, and counts once.
#[test]
fn a_late_notice_starts_at_once_and_counts() {
    let mut s = Scene::new(clean, PredictionConfig::default());
    let late = s.clients[0].predict.stats().late_ownership;
    let conn = s.conn(0).unwrap();
    let at = s.tick + 4;
    s.server_world.set_owner(s.vehicle, Some(conn), Some(at));
    let mut seen_pending = false;
    let mut first_on = None;
    for _ in 0..12 {
        s.step();
        let c = &s.clients[0];
        let net = s.server.net_entity(s.vehicle).unwrap();
        let pending = c.core.ownership(net).unwrap().pending;
        let on = c.vehicle_log.last().unwrap();
        if pending.is_some() {
            seen_pending = true;
            // The notice is here, its tick behind the predicted one: already predicted.
            assert!(on.0 > at);
            assert!(on.1, "pending {pending:?} at predicted tick {}", on.0);
        }
        if on.1 && first_on.is_none() {
            first_on = Some(s.tick);
        }
    }
    assert!(
        seen_pending,
        "the notice came with the state that applied it"
    );
    assert!(
        first_on.unwrap() < at,
        "started at server tick {first_on:?}, at_tick {at}"
    );
    assert_eq!(s.clients[0].predict.stats().late_ownership, late + 1);
}

/// The world write for entities the client does not predict: a remote pawn follows the server,
/// and a still entity's component is not rewritten every tick.
#[test]
fn entities_not_predicted_follow_the_server() {
    let mut s = Scene::new(clean, PredictionConfig::default());
    s.run(20);
    for _ in 0..20 {
        s.step();
        let other = s.proxy(0, s.pawns[1]).unwrap();
        let seen = *s.clients[0].world.get::<PawnState>(other).unwrap();
        let recent = s.server_log.range(s.tick - 6..=s.tick);
        assert!(
            recent
                .into_iter()
                .any(|(_, st)| PawnState::matches(&seen, &st[1])),
            "{seen:?}"
        );
    }
    let vehicle = s.proxy(0, s.vehicle).unwrap();
    let since = s.clients[0].world.advance_change_tick();
    s.run(10);
    assert!(!s.clients[0].world.changed::<PawnState>(vehicle, since));
}

/// After a vehicle exit on the predicted timeline, and before the server stream gets there, a
/// still vehicle's world value becomes the server's though no value changed.
#[test]
fn a_released_vehicle_takes_the_server_value() {
    let mut s = Scene::new(clean, PredictionConfig::default());
    // Client 0 never moves anything.
    s.script = Box::new(|c, tick| {
        if c == 0 {
            (0.0, 0.0)
        } else {
            curves()(c, tick)
        }
    });
    let conn = s.conn(0).unwrap();
    let enter = s.tick + 20;
    let leave = s.tick + 60;
    s.server_world.set_owner(s.vehicle, Some(conn), Some(enter));
    s.run(30);
    s.server_world.set_owner(s.vehicle, None, Some(leave));
    let vehicle = s.proxy(0, s.vehicle).unwrap();
    loop {
        s.step();
        if s.clients[0].vehicle_log.last().unwrap().0 >= leave {
            break;
        }
    }
    assert!(s.tick < leave, "the stream is still behind the exit");
    let bogus = PawnState {
        x: 99.0,
        z: 0.0,
        vx: 0.0,
        vz: 0.0,
    };
    s.clients[0].world.insert(vehicle, bogus).unwrap();
    s.run(2);
    assert!(s.tick < leave);
    let seen = *s.clients[0].world.get::<PawnState>(vehicle).unwrap();
    let server = *s.server_world.get::<PawnState>(s.vehicle).unwrap();
    assert!(PawnState::matches(&seen, &server), "{seen:?} {server:?}");
    // The owned route still hands over the unchanged state every tick until the stream reaches
    // the exit; none of it is written again.
    let since = s.clients[0].world.advance_change_tick();
    s.run(2);
    assert!(s.tick < leave);
    assert!(!s.clients[0].world.changed::<PawnState>(vehicle, since));
}

/// A vehicle that client 1 drove until it passes to client 0: the server states from before the
/// change, still arriving after client 0 started predicting, do not overwrite its prediction.
#[test]
fn states_from_before_the_entry_leave_the_prediction_alone() {
    let mut s = Scene::new(clean, PredictionConfig::default());
    s.script = Box::new(|c, _| if c == 0 { (0.0, 1.0) } else { (1.0, 0.0) });
    let (c0, c1) = (s.conn(0).unwrap(), s.conn(1).unwrap());
    s.server_world.set_owner(s.vehicle, Some(c1), None);
    s.run(30);
    let enter = s.tick + 20;
    s.server_world.set_owner(s.vehicle, Some(c0), Some(enter));
    s.run(30);
    let states: Vec<PawnState> = s.clients[0]
        .vehicle_states
        .iter()
        .filter(|(t, _)| *t >= enter && *t <= enter + 6)
        .map(|(_, st)| st.unwrap())
        .collect();
    assert_eq!(states.len(), 7);
    let step = SPEED * DT as f32;
    for w in states.windows(2) {
        // Client 0 drives it along z only, one tick's distance a tick.
        assert_eq!(w[1].x, w[0].x, "{states:?}");
        assert!((w[1].z - w[0].z - step).abs() < 1e-4, "{states:?}");
    }
}

/// Generated input scripts at 0% and 5% loss with jitter, the pawns free to meet and to hit the
/// wall. Each run: a re-simulation with no server change is bit-identical, and once the input
/// is on time and the pawns stop, each client's history equals the server at wire precision
/// and nothing rolls back.
#[test]
fn generated_scripts_converge() {
    let mut rollbacks = [0u64; 2];
    for (k, loss) in [0.0f32, 0.05].into_iter().enumerate() {
        for seed in 0..32u64 {
            let mut s = Scene::new(
                |i| link(seed * 4 + i as u64, loss, 30.0),
                PredictionConfig::default(),
            );
            s.script = random_script(seed);
            if loss > 0.0 {
                let mut rng = Xs(seed | 1);
                s.input_delay = Box::new(move |_| {
                    if rng.below(100) < 5 {
                        4 + rng.below(5)
                    } else {
                        0
                    }
                });
            }
            s.run(240);
            // A re-simulation from history cannot repeat a correction made after its start, so
            // the check starts once no client has corrected for 20 ticks (at most 60 more):
            // where a correction lands depends on the link's timing (TRAN-24's J9 moved seed 9's
            // into the last 10 ticks).
            let counts = |s: &Scene| -> Vec<u64> {
                s.clients
                    .iter()
                    .map(|c| c.predict.stats().rollbacks)
                    .collect()
            };
            let mut quiet = 0;
            for _ in 0..60 {
                if quiet >= 20 {
                    break;
                }
                let before = counts(&s);
                s.run(1);
                quiet = if counts(&s) == before { quiet + 1 } else { 0 };
            }
            assert!(quiet >= 20, "seed {seed} loss {loss}: still correcting");
            for c in &mut s.clients {
                let newest = c.predict.newest_tick().unwrap();
                let own = predicted(&mut c.world)[0];
                let before = *c.world.get::<PawnState>(own).unwrap();
                c.predict
                    .resimulate(&mut c.world, &c.history, newest - 10)
                    .unwrap();
                let again = *c.world.get::<PawnState>(own).unwrap();
                assert_eq!(
                    [before.x, before.z, before.vx, before.vz].map(f32::to_bits),
                    [again.x, again.z, again.vx, again.vz].map(f32::to_bits),
                    "seed {seed} loss {loss}"
                );
            }
            rollbacks[k] += s
                .clients
                .iter()
                .map(|c| c.predict.stats().rollbacks)
                .sum::<u64>();
            s.input_delay = Box::new(|_| 0);
            s.script = Box::new(|_, _| (0.0, 0.0));
            s.run(60);
            let before: Vec<u64> = s
                .clients
                .iter()
                .map(|c| c.predict.stats().rollbacks)
                .collect();
            s.run(40);
            for (i, before) in before.iter().enumerate() {
                assert_eq!(
                    s.clients[i].predict.stats().rollbacks,
                    *before,
                    "seed {seed} loss {loss}"
                );
                let (c, sv) = s.pair(i, s.pawns[i]);
                assert!(
                    PawnState::matches(&c, &sv),
                    "seed {seed} loss {loss} client {i}: {c:?} {sv:?}"
                );
            }
        }
    }
    println!(
        "rollbacks over 32 scripts: {} at 0% loss, {} at 5%",
        rollbacks[0], rollbacks[1]
    );
}

/// The misprediction rows: client 1 drives its pawn into client 0's, which stands still and is
/// pushed into the wall. Each client sees the other pawn as a kinematic proxy at its last
/// server pose, so contact mispredicts. Reports the corrections against the budget's row
/// (under 5 cm for 99% of ticks).
#[test]
fn misprediction_rows_with_a_remote_pawn_pushing() {
    let mut s = Scene::scripted(
        clean,
        PredictionConfig::default(),
        Box::new(|c, _| if c == 0 { (0.0, 0.0) } else { (-1.0, 0.0) }),
    );
    for c in &mut s.clients {
        c.corrections.clear();
    }
    s.run(300);
    // The push happened: client 0's pawn, which never moved itself, is against the wall.
    let p0 = *s.server_world.get::<PawnState>(s.pawns[0]).unwrap();
    assert!(p0.x < WALL_X as f32 + PAWN_RADIUS + 0.05, "{p0:?}");
    let mut rows = Vec::new();
    for (i, c) in s.clients.iter().enumerate() {
        let mut ticks = c.corrections.clone();
        ticks.sort_by(f32::total_cmp);
        let p99 = ticks[ticks.len() * 99 / 100];
        let mut corrections: Vec<f32> = ticks.iter().copied().filter(|e| *e > 0.0).collect();
        corrections.sort_by(f32::total_cmp);
        let worst = corrections.last().copied().unwrap_or(0.0);
        let within = corrections.iter().filter(|e| **e < 0.05).count();
        println!(
            "client {i}: {} ticks, {} corrections ({} under 5 cm), p99 per tick {:.3} m, worst {:.3} m",
            ticks.len(),
            corrections.len(),
            within,
            p99,
            worst
        );
        rows.push(p99);
    }
    // Reported, not gated: the pushed pawn's row is over 5 cm (each tick of the push corrects
    // by about one tick's travel), so it goes to a person's check rather than a looser bound.
    // Both clients mispredicted and corrected.
    assert_eq!(rows.len(), 2);
    for c in &s.clients {
        assert!(c.predict.stats().rollbacks > 10);
    }
}

#[test]
fn resync_drops_the_history() {
    let mut s = Scene::new(clean, PredictionConfig::default());
    s.run(10);
    let c = &mut s.clients[0];
    let newest = c.predict.newest_tick().unwrap();
    c.predict
        .advance(&mut c.world, &mut c.core, PredictedStep::Hold, None);
    assert_eq!(c.predict.newest_tick(), Some(newest));
    let frame = script(0, newest + 50, &s.schema);
    c.predict.advance(
        &mut c.world,
        &mut c.core,
        PredictedStep::Resync { tick: newest + 50 },
        Some(&frame),
    );
    assert_eq!(c.predict.newest_tick(), Some(newest + 50));
    assert_eq!(c.predict.stats().resyncs, 1);
    assert!(c
        .predict
        .resimulate(&mut c.world, &c.history, newest)
        .is_none());
}

#[test]
fn timing_reports_ride_the_owner_slot() {
    let mut s = Scene::new(clean, PredictionConfig::default());
    let report = ServerTimingReport {
        server_tick: 1234,
        last_input_tick_applied: 1230,
        input_buffer_occupancy_ticks: Some(1.5),
        input_buffer_target_ticks: 2.0,
        inputs_late: 3,
        inputs_dropped: 1,
        confirms: euc_netcode::HitConfirms::NONE,
        server_ticks_dropped: 0,
    };
    s.timing = Some(report);
    s.run(5);
    for c in &mut s.clients {
        let got = take_timing_report(&mut c.core).expect("a report").unwrap();
        assert_eq!(got, report);
        assert!(take_timing_report(&mut c.core).is_none());
    }
}

#[test]
fn the_host_pawn_takes_the_host_input() {
    let mut world = World::new(WorldDesc::default());
    let _ = registry(&mut world);
    let e = world.spawn();
    world
        .insert(
            e,
            PawnState {
                x: 0.0,
                z: 0.0,
                vx: 0.0,
                vz: 0.0,
            },
        )
        .unwrap();
    world.insert(e, HostOwned).unwrap();
    let mut server = PredictionServer::new(prediction());
    let schema = schema();
    let mut host = InputFrame::new(1, 2);
    host.axes[0] = 1.0;
    let host = host.quantized(&schema);
    server.run_before_physics(&mut world, 1, &BTreeMap::new(), Some(&host));
    assert!(world.get::<Predicted>(e).is_some());
    let s = world.get::<PawnState>(e).unwrap();
    assert_eq!(s.vx, SPEED * host.axes[0]);
    world.remove::<HostOwned>(e).unwrap();
    server.update_predicted(&mut world);
    assert!(world.get::<Predicted>(e).is_none());
}

/// The scene for `bench_resim_window`: client 0 predicting its pawn and the vehicle, a full
/// 15-tick window. Its physics world has one body, the pawn: no awake unlisted dynamic body.
fn resim_scene() -> (Scene, u64) {
    let mut s = Scene::new(clean, PredictionConfig::default());
    let conn = s.conn(0).unwrap();
    s.server_world.set_owner(s.vehicle, Some(conn), None);
    s.run(40);
    let c = &mut s.clients[0];
    assert_eq!(predicted(&mut c.world).len(), 2, "pawn and vehicle");
    let from = c.predict.newest_tick().unwrap() - 15;
    (s, from)
}

#[test]
fn resim_window_smoke() {
    let (mut s, from) = resim_scene();
    let c = &mut s.clients[0];
    assert_eq!(
        c.predict.resimulate(&mut c.world, &c.history, from),
        Some(15)
    );
}

/// Module spec, Performance budgets: "Client reconcile + re-simulate, worst case (owned pawn +
/// vehicle, full window: 15 ticks at 60 Hz)", ≤ 0.8 ms (hard 1.5 ms). Reported here; NETC-10
/// gates it.
#[test]
#[ignore = "a benchmark"]
fn bench_resim_window() {
    // Alone in this process for the whole bench (VER-26).
    let _alone = euc_verify_harness::bench::exclusive();
    let (mut s, from) = resim_scene();
    let c = &mut s.clients[0];
    euc_verify_harness::bench::measure("euc_netcode::bench_resim_window", || {
        std::hint::black_box(c.predict.resimulate(&mut c.world, &c.history, from));
    });
}

// NETC-04: smoothing and first-time events.

/// Late input makes rollbacks; each predicted tick plays its footstep once, never again in
/// re-simulation.
#[test]
fn a_resimulated_tick_plays_no_second_footstep() {
    let mut s = Scene::new(|i| link(i as u64, 0.05, 30.0), PredictionConfig::default());
    let mut rng = Xs(7);
    s.input_delay = Box::new(move |_| {
        if rng.below(100) < 10 {
            4 + rng.below(5)
        } else {
            0
        }
    });
    s.run(300);
    for c in &mut s.clients {
        let st = c.predict.stats().clone();
        assert!(st.rollbacks > 10, "{st:?}");
        let steps = &c.world.resource::<Footsteps>().unwrap().0;
        assert_eq!(steps.len() as u64, st.predicted_ticks);
        assert!(
            steps.windows(2).all(|w| w[1] > w[0]),
            "a tick stepped twice"
        );
    }
}

/// The push scene of NETC-03: simulation corrections near 7 cm a tick, drawn through the
/// offset. Each correction moves the drawn pawn under 5 cm for 99% of corrections, and the
/// easing per frame is reported.
#[test]
fn corrections_are_drawn_smoothly_in_the_push_scene() {
    let mut s = Scene::scripted(
        clean,
        PredictionConfig::default(),
        Box::new(|c, _| if c == 0 { (0.0, 0.0) } else { (-1.0, 0.0) }),
    );
    s.run(300);
    let c = &s.clients[0];
    let mut sim: Vec<f32> = c.corrections.iter().copied().filter(|e| *e > 0.0).collect();
    sim.sort_by(f32::total_cmp);
    let mut jumps = c.drawn_jumps.clone();
    jumps.sort_by(f32::total_cmp);
    let mut easing = c.drawn_easing.clone();
    easing.sort_by(f32::total_cmp);
    assert!(jumps.len() > 30, "{} corrections", jumps.len());
    let p99 = jumps[jumps.len() * 99 / 100];
    println!(
        "push scene: {} corrections, simulation worst {:.3} m, drawn jump p99 {:.4} m, easing per frame worst {:.3} m",
        jumps.len(),
        sim.last().unwrap(),
        p99,
        easing.last().unwrap()
    );
    assert!(
        *sim.last().unwrap() > 0.05,
        "the scene corrects by more than 5 cm"
    );
    assert!(p99 < 0.05, "drawn jump p99 {p99} m");
}

/// Smoothing is drawn only: the same scene with smoothing off simulates bit for bit the same.
#[test]
fn smoothing_never_affects_the_simulation() {
    let run = |half_life_ms| {
        let config = PredictionConfig {
            smoothing: SmoothingConfig {
                half_life_ms,
                ..SmoothingConfig::default()
            },
            ..PredictionConfig::default()
        };
        let mut s = Scene::scripted(
            clean,
            config,
            Box::new(|c, _| if c == 0 { (0.0, 0.0) } else { (-1.0, 0.0) }),
        );
        s.run(250);
        let log = &s.clients[0].sim_log;
        log.iter()
            .map(|p| [p.x, p.z, p.vx, p.vz].map(f32::to_bits))
            .collect::<Vec<_>>()
    };
    let smoothed = run(50);
    assert_eq!(smoothed, run(0));
}

fn error(x: f32) -> VisualError {
    VisualError {
        translation: Vec3::new(x, 0.0, 0.0),
        rotation: Quat::IDENTITY,
    }
}

#[test]
fn the_offset_eases_snaps_and_ignores() {
    let config = SmoothingConfig::default();
    let mut o = NetVisualOffset::default();
    // A 7 cm correction: the drawn pose stays where it was, then halves every 50 ms.
    assert!(o.add(&error(0.07), &config));
    assert_eq!(o.translation.x, -0.07);
    o.decay(0.05);
    assert!((o.translation.x + 0.035).abs() < 1e-6);
    // Under a millimetre: nothing drawn.
    let before = o;
    o.add(&error(0.0005), &config);
    assert_eq!(o, before);
    // Over 2 m (a teleport): the offset clears and the drawn pose snaps.
    assert!(!o.add(&error(3.0), &config));
    assert!(o.is_settled());
    // A rotation correction eases back to identity.
    let turn = VisualError {
        translation: Vec3::ZERO,
        rotation: Quat::from_axis_angle(Vec3::new(0.0, 1.0, 0.0), 0.2),
    };
    o.add(&turn, &config);
    assert!(!o.is_settled());
    let (_, drawn) = o.render(WorldPos(DVec3::new(0.0, 0.0, 0.0)), turn.rotation);
    assert!(
        (drawn.w - 1.0).abs() < 1e-5,
        "drawn at the old rotation: {drawn:?}"
    );
    for _ in 0..60 {
        o.decay(1.0 / 60.0);
    }
    assert!(o.is_settled(), "{o:?}");
}

#[test]
fn camera_attached_entities_never_smooth() {
    let mut s = Scene::scripted(
        clean,
        PredictionConfig::default(),
        Box::new(|c, _| if c == 0 { (0.0, 0.0) } else { (-1.0, 0.0) }),
    );
    let own = s.proxy(0, s.pawns[0]).unwrap();
    s.clients[0].world.insert(own, NoVisualSmoothing).unwrap();
    s.run(250);
    let c = &s.clients[0];
    assert!(c.corrections.iter().any(|e| *e > 0.05));
    // It has no offset at all (NETC-15): a zero one would stop the drawn pose of anything under
    // it at the simulated pose.
    assert!(c.world.get::<NetVisualOffset>(own).is_none());
    assert!(c.world.get::<euc_physics::VisualOffset>(own).is_none());
    // Unsmoothed, the drawn pose jumps by the whole correction.
    assert!(c.drawn_jumps.iter().any(|j| *j > 0.05));
}

/// Runs the push scene with two owned entities of client 0 that have no pose of their own (a
/// held weapon, and one on the camera with `NoVisualSmoothing`), hung under its pawn, until the
/// pawn's drawn pose is off its simulated one. Returns the client's pawn and the two.
fn owned_children() -> (Scene, Entity, Entity, Entity) {
    let mut s = Scene::scripted(
        clean,
        PredictionConfig::default(),
        Box::new(|c, _| if c == 0 { (0.0, 0.0) } else { (-1.0, 0.0) }),
    );
    let class = registry(&mut World::new(WorldDesc::default()))
        .class("pawn")
        .unwrap();
    let conn = s.conn(0).unwrap();
    let mut owned = || {
        let e = s.server_world.spawn();
        s.server_world
            .insert(
                e,
                NetReplicate {
                    class,
                    template: None,
                },
            )
            .unwrap();
        s.server_world.insert(e, Owner(conn)).unwrap();
        e
    };
    let (held, sight) = (owned(), owned());
    s.run(30);
    let own = s.proxy(0, s.pawns[0]).unwrap();
    let held = s.proxy(0, held).unwrap();
    let sight = s.proxy(0, sight).unwrap();
    let w = &mut s.clients[0].world;
    w.insert(sight, NoVisualSmoothing).unwrap();
    for (e, x) in [(own, 0.0), (held, 0.5), (sight, 0.25)] {
        w.insert(
            e,
            euc_physics::WorldTransform::at(WorldPos(DVec3::new(x, 1.5, 0.0))),
        )
        .unwrap();
    }
    w.insert(held, euc_ecs::ChildOf(own)).unwrap();
    w.insert(sight, euc_ecs::ChildOf(own)).unwrap();
    for _ in 0..300 {
        s.step();
        let w = &s.clients[0].world;
        let off = w
            .get::<euc_physics::VisualOffset>(own)
            .copied()
            .unwrap_or_default();
        if off.translation.length() > 0.01 {
            break;
        }
    }
    (s, own, held, sight)
}

/// NETC-15: an owned entity with no pose of its own gets no offset, so it is drawn with the
/// smoothed pawn it hangs from.
#[test]
fn an_owned_child_is_drawn_with_its_smoothed_pawn() {
    let (s, own, held, _) = owned_children();
    let w = &s.clients[0].world;
    assert!(w.get::<Predicted>(held).is_some(), "owned, so predicted");
    assert!(
        w.get::<euc_physics::VisualOffset>(held).is_none(),
        "no pose of its own"
    );
    let off = w.get::<euc_physics::VisualOffset>(own).copied().unwrap();
    assert!(
        off.translation.length() > 0.01,
        "the pawn is being smoothed: {off:?}"
    );
    let pawn = euc_physics::drawn_transform(w, own).unwrap().position;
    let drawn = euc_physics::drawn_transform(w, held).unwrap().position;
    let sim = w.get::<euc_physics::WorldTransform>(held).unwrap().position;
    assert!(
        (drawn.relative_to(sim) - off.translation).length() < 1e-5,
        "{drawn:?}"
    );
    // It keeps its place on the drawn pawn.
    let arm = drawn.relative_to(pawn);
    assert!((arm - Vec3::new(0.5, 0.0, 0.0)).length() < 1e-5, "{arm:?}");
}

/// NETC-15: a camera-attached weapon (`NoVisualSmoothing`) follows the smoothed camera: it is
/// drawn with its pawn, which the camera frames at its drawn pose.
#[test]
fn a_camera_attached_weapon_follows_the_smoothed_camera() {
    let (s, own, _, sight) = owned_children();
    let w = &s.clients[0].world;
    assert!(w.get::<euc_physics::VisualOffset>(sight).is_none());
    let off = w.get::<euc_physics::VisualOffset>(own).copied().unwrap();
    // The camera moves its eye by the pawn's drawn offset (`euc_gameplay`'s `frame_rig`); the
    // weapon moves by the same.
    let camera_shift = euc_physics::drawn_transform(w, own)
        .unwrap()
        .position
        .relative_to(w.get::<euc_physics::WorldTransform>(own).unwrap().position);
    let weapon_shift = euc_physics::drawn_transform(w, sight)
        .unwrap()
        .position
        .relative_to(
            w.get::<euc_physics::WorldTransform>(sight)
                .unwrap()
                .position,
        );
    assert!(off.translation.length() > 0.01);
    assert!(
        (weapon_shift - camera_shift).length() < 1e-5,
        "{weapon_shift:?} {camera_shift:?}"
    );
}

// ------------------------------------------------------------- NETC-14: predicted spawns

impl Scene {
    /// Turns shots on: the clients predict them, and the server spawns and despawns them as
    /// told.
    fn shots(&mut self, server_spawns: bool, server_despawns: bool) {
        // Registration order fixes class ids, so any world's registry names the same class.
        let class = registry(&mut World::new(WorldDesc::default()))
            .class("shot")
            .expect("registered");
        self.server_world.insert_resource(Shots {
            server: Some(class),
            spawn: server_spawns,
            despawn: server_despawns,
            skew: 0.0,
            tag: None,
        });
        for c in &mut self.clients {
            c.world.insert_resource(Shots {
                server: None,
                spawn: true,
                despawn: true,
                skew: 0.0,
                tag: None,
            });
            c.world.insert_resource(Fired::default());
        }
    }
}

/// Each key among the client's own shots: local predicted spawns and owned server shots.
fn own_shot_keys(world: &mut World) -> Vec<u32> {
    let mut keys: Vec<u32> = world
        .query::<(Entity, &PredictedSpawn)>()
        .iter(world)
        .map(|(_, s)| s.key)
        .collect();
    let owned: Vec<(Entity, u32)> = world
        .query::<(Entity, &SpawnKey)>()
        .iter(world)
        .map(|(e, k)| (e, k.key))
        .collect();
    for (e, k) in owned {
        if world.get::<Predicted>(e).is_some() || world.get::<PredictedDespawn>(e).is_some() {
            keys.push(k);
        }
    }
    keys.sort_unstable();
    keys
}

/// Spawned under its key on both sides, the server's shot replaces the client's prediction,
/// which is never matched by `Entity`; the server's despawn confirms the predicted one.
#[test]
fn a_predicted_shot_is_confirmed_by_its_key() {
    let mut s = Scene::new(clean, PredictionConfig::default());
    s.shots(true, true);
    s.run(200);
    // Mid-life: each client's newest shot is on the server and has reached the client.
    while s.tick % FIRE_EVERY != 12 {
        s.step();
    }
    let ring = s.clients[0].predict.config().ring_ticks() as u64;
    for i in 0..2 {
        let tick = s.tick;
        let conn = s.conn(i).unwrap();
        let c = &mut s.clients[i];
        let stats = c.predict.stats().clone();
        assert!(stats.spawns_confirmed >= 4, "client {i}: {stats:?}");
        assert_eq!(stats.spawns_expired, 0, "client {i}");
        // Shots take no ownership change: a predicted despawn keeps the client's own.
        assert_eq!(stats.late_ownership, 0, "client {i}: {stats:?}");
        // One own shot per key: a prediction and the server's shot are never both here.
        let mut keys = own_shot_keys(&mut c.world);
        let n = keys.len();
        keys.dedup();
        assert_eq!(keys.len(), n, "client {i}: {keys:?}");
        // A local shot left is one the server has not sent yet: it waits until the server is
        // heard a window past it.
        let newest = c.predict.newest_tick().unwrap();
        let heard = c.core.server_tick().unwrap();
        for (_, p) in c.world.query::<(Entity, &PredictedSpawn)>().iter(&c.world) {
            assert!(p.tick + ring > heard, "client {i}: {p:?}");
        }
        // Every despawn the client predicted, the server confirmed.
        for (_, d) in c
            .world
            .query::<(Entity, &PredictedDespawn)>()
            .iter(&c.world)
        {
            assert!(d.tick + ring > newest, "client {i}: {d:?}");
        }
        // Each live server shot this client owns is predicted, and what the client predicted
        // for the server's tick is the server's state.
        let server_shots: Vec<(Entity, Shot)> = s
            .server_world
            .query::<(Entity, &Shot)>()
            .iter(&s.server_world)
            .map(|(e, sh)| (e, *sh))
            .collect();
        let mut checked = 0;
        for (e, sv) in server_shots {
            if s.server_world.get::<Owner>(e) != Some(&Owner(conn)) {
                continue;
            }
            let Some(proxy) = s.proxy(i, e) else { continue };
            let c = &s.clients[i];
            assert!(c.world.get::<Predicted>(proxy).is_some(), "client {i}");
            if let Some(p) = c.predict.predicted_at::<Shot>(proxy, tick) {
                assert!(Shot::matches(&p, &sv), "client {i}: {p:?} {sv:?}");
                checked += 1;
            }
        }
        assert!(checked >= 1, "client {i}");
    }
}

/// NETC-07: past the prediction window, a shot's server entity arrives after the window has
/// passed its tick. Expiry waits for the server to be heard past it, so the shot is confirmed by
/// its key, never expired and spawned again.
///
/// The link is derived, not chosen: a client predicts `LEAD` ticks ahead of the server and hears
/// it one way later, so its lead is `LEAD` plus the one-way delay in ticks. One way is set to
/// the window plus 3 ticks less `LEAD`, so the lead clears the window with margin (TRAN-21: the
/// lead used to be inflated by a round-trip estimate that never followed a long route).
#[test]
fn a_shot_at_a_long_round_trip_is_confirmed_not_expired() {
    let ring = PredictionConfig::default().ring_ticks() as u64;
    let one_way_ms = ((ring + 3 - LEAD) * TICK_US) as f32 / 1_000.0;
    let mut s = Scene::new(
        move |seed| link(seed as u64, 0.0, one_way_ms),
        PredictionConfig::default(),
    );
    s.shots(true, true);
    s.run(100);
    // The first round trip's packets are declared lost before the first sample and taken back
    // when their acks arrive (N1 seeds the estimate from the handshake); none after that.
    let warm: Vec<u64> = (0..2)
        .map(|i| {
            let conn = s.conn(i).expect("connected");
            let t = s.server_endpoint.connection(conn).unwrap().stats();
            t.spurious_losses
        })
        .collect();
    s.run(200);
    for (i, c) in s.clients.iter().enumerate() {
        let lead = c.predict.newest_tick().unwrap() - c.core.server_tick().unwrap();
        assert!(
            lead >= ring + 2,
            "client {i}: lead {lead}, window {ring}, {one_way_ms} ms each way"
        );
        let stats = c.predict.stats();
        assert!(stats.spawns_confirmed >= 2, "client {i}: {stats:?}");
        assert_eq!(stats.spawns_expired, 0, "client {i}: {stats:?}");
        // The transport's estimate follows the route, and nothing it heard late counted as lost.
        let conn = s.conn(i).expect("connected");
        let t = s.server_endpoint.connection(conn).unwrap().stats();
        let rtt = 2.0 * one_way_ms;
        assert!(
            (t.srtt_ms - rtt).abs() <= rtt * 0.1,
            "client {i}: srtt {} ms on a {rtt} ms route",
            t.srtt_ms
        );
        assert_eq!(
            t.spurious_losses, warm[i],
            "client {i}: none after warm-up, {t:?}"
        );
        println!(
            "client {i}: {one_way_ms} ms each way, lead {lead}, window {ring}, srtt {} ms, \
             {} spurious in warm-up",
            t.srtt_ms, warm[i]
        );
    }
}

/// A shot the server never spawns is removed once the server is heard a window past its tick.
#[test]
fn a_shot_the_server_never_spawns_is_removed_after_the_window() {
    let mut s = Scene::new(clean, PredictionConfig::default());
    s.shots(false, true);
    s.run(200);
    let ring = s.clients[0].predict.config().ring_ticks() as u64;
    for (i, c) in s.clients.iter_mut().enumerate() {
        let stats = c.predict.stats().clone();
        assert!(stats.spawns_expired >= 4, "client {i}: {stats:?}");
        assert_eq!(stats.spawns_confirmed, 0, "client {i}");
        let heard = c.core.server_tick().unwrap();
        for (_, p) in c.world.query::<(Entity, &PredictedSpawn)>().iter(&c.world) {
            assert!(p.tick + ring > heard, "client {i}: {p:?}");
        }
        // Expiry waits for the server a window past the shot: at most two shots left.
        assert!(own_shot_keys(&mut c.world).len() <= 2, "client {i}");
    }
}

/// A rollback past a predicted spawn takes it out of prediction, and re-simulation spawns it
/// again under its key: the same entity, bit-identical.
#[test]
fn a_rollback_past_a_predicted_spawn_keeps_its_entity() {
    let mut s = Scene::new(clean, PredictionConfig::default());
    // No server shots, so nothing matches the prediction while it is checked.
    s.shots(false, true);
    while s.clients[0].predict.newest_tick().unwrap() % FIRE_EVERY != 4 {
        s.step();
    }
    let c = &mut s.clients[0];
    let newest = c.predict.newest_tick().unwrap();
    let find = |world: &mut World| -> Vec<(Entity, PredictedSpawn, Shot)> {
        world
            .query::<(Entity, &PredictedSpawn, &Shot)>()
            .iter(world)
            .map(|(e, p, sh)| (e, *p, *sh))
            .collect()
    };
    let before = find(&mut c.world);
    assert_eq!(before.len(), 1, "{before:?}");
    assert_eq!(before[0].1.tick, newest - 4);
    let ticks = c
        .predict
        .resimulate(&mut c.world, &c.history, newest - 6)
        .expect("in the ring");
    assert_eq!(ticks, 6);
    let after = find(&mut c.world);
    assert_eq!(after.len(), 1, "{after:?}");
    assert_eq!(after[0].0, before[0].0, "the same entity");
    assert!(c.world.get::<Predicted>(after[0].0).is_some());
    assert_eq!(after[0].1, before[0].1);
    assert_eq!(after[0].2.x.to_bits(), before[0].2.x.to_bits());
    assert_eq!(after[0].2.age, before[0].2.age);
    // A rollback that stays after the spawn keeps the entity.
    c.predict
        .resimulate(&mut c.world, &c.history, newest - 2)
        .expect("in the ring");
    assert_eq!(find(&mut c.world)[0].0, after[0].0);
}

/// The server keeps a shot the client predicted gone: its state at or after the despawn tick
/// overrules the despawn, and the client predicts the shot on from it.
#[test]
fn a_predicted_despawn_the_server_overrules() {
    let mut s = Scene::new(clean, PredictionConfig::default());
    s.shots(true, false);
    s.run(200);
    for i in 0..2 {
        let conn = s.conn(i).unwrap();
        let stats = s.clients[i].predict.stats().clone();
        assert!(stats.despawns_overruled >= 1, "client {i}: {stats:?}");
        assert_eq!(stats.late_ownership, 0, "client {i}: {stats:?}");
        // Every server shot this client owns, older than its life, is still on the client.
        let old: Vec<Entity> = s
            .server_world
            .query::<(Entity, &Shot)>()
            .iter(&s.server_world)
            .filter(|(_, sh)| sh.age > SHOT_LIFE + 10)
            .map(|(e, _)| e)
            .collect();
        let mut seen = 0;
        for e in old {
            if s.server_world.get::<Owner>(e) != Some(&Owner(conn)) {
                continue;
            }
            let proxy = s.proxy(i, e).expect("the client keeps the shot");
            assert!(s.clients[i].world.is_alive(proxy));
            seen += 1;
        }
        assert!(seen >= 2, "client {i}: {seen}");
    }
}

/// After every step, each client holds one own shot per key, a server shot under a key waits out
/// of prediction until it replaces the local one, and each key fired its one-shot effect once.
#[test]
fn one_own_shot_per_key_on_every_step() {
    let mut s = Scene::new(clean, PredictionConfig::default());
    s.shots(true, true);
    let mut matched = 0;
    for step in 0..400 {
        s.step();
        for (i, c) in s.clients.iter_mut().enumerate() {
            let mut keys = own_shot_keys(&mut c.world);
            let n = keys.len();
            keys.dedup();
            assert_eq!(keys.len(), n, "client {i}, step {step}: {keys:?}");
            matched += c.predict.last_report().spawns_matched.len();
            for m in &c.predict.last_report().spawns_matched {
                assert!(!c.world.is_alive(m.local), "client {i}: {m:?}");
                assert!(
                    c.world.get::<Predicted>(m.server).is_some(),
                    "client {i}: {m:?}"
                );
            }
        }
    }
    assert!(matched >= 8, "{matched}");
    for (i, c) in s.clients.iter().enumerate() {
        let fired = &c.world.resource::<Fired>().unwrap().0;
        let mut once = fired.clone();
        once.dedup();
        assert_eq!(&once, fired, "client {i}: a key fired twice");
        assert!(fired.len() >= 8, "client {i}: {fired:?}");
    }
}

/// NETC-16: on a clean link the server's shot equals the prediction at its tick, so each match
/// adopts the server's entity in place, history and all, with no rollback; the copy leaves no
/// history behind.
#[test]
fn matched_shots_are_adopted_without_rolling_back() {
    let mut s = Scene::new(clean, PredictionConfig::default());
    // Past the start's settling, as `a_clean_link_never_rolls_back` measures.
    s.run(60);
    let base: Vec<u64> = s
        .clients
        .iter()
        .map(|c| c.predict.stats().rollbacks)
        .collect();
    s.shots(true, true);
    let mut adopted = 0;
    for _ in 0..400 {
        s.step();
        for (i, c) in s.clients.iter_mut().enumerate() {
            let newest = c.predict.newest_tick().unwrap();
            for m in c.predict.last_report().spawns_matched.clone() {
                adopted += 1;
                // The key is the spawn tick here: the server's entity holds the copy's history
                // from it to the newest tick, and the copy holds none.
                let at = u64::from(m.key);
                for t in at..=newest {
                    assert!(
                        c.predict.predicted_at::<Shot>(m.server, t).is_some(),
                        "client {i}, tick {t}: {m:?}"
                    );
                    assert!(c.predict.predicted_at::<Shot>(m.local, t).is_none());
                }
                assert!(!c.world.is_alive(m.local));
                assert!(c.world.get::<Predicted>(m.server).is_some());
                assert_eq!(
                    c.world.get::<ServerStateTick>(m.server).map(|s| s.outcome),
                    Some(ServerStateOutcome::Matched)
                );
            }
        }
    }
    assert!(adopted >= 8, "{adopted}");
    for (i, c) in s.clients.iter().enumerate() {
        let stats = c.predict.stats();
        assert!(stats.spawns_confirmed >= 4, "client {i}: {stats:?}");
        assert_eq!(stats.spawns_adopted, stats.spawns_confirmed, "client {i}");
        assert_eq!(stats.rollbacks, base[i], "client {i}: {stats:?}");
        // Each key still fired its one-shot effect once.
        let fired = &c.world.resource::<Fired>().unwrap().0;
        let mut once = fired.clone();
        once.dedup();
        assert_eq!(&once, fired, "client {i}");
    }
}

/// NETC-16: a server shot that differs from the prediction at its tick is not adopted: the
/// client re-simulates from before the spawn with the server's state written at its tick, and
/// predicts the server's shot from then on.
#[test]
fn a_matched_shot_that_differs_still_resimulates() {
    let mut s = Scene::new(clean, PredictionConfig::default());
    s.run(60);
    let base: Vec<u64> = s
        .clients
        .iter()
        .map(|c| c.predict.stats().rollbacks)
        .collect();
    s.shots(true, true);
    s.server_world.resource_mut::<Shots>().unwrap().skew = 1.0;
    let mut corrected = 0;
    for _ in 0..400 {
        s.step();
        for c in &s.clients {
            let r = c.predict.last_report();
            for m in &r.spawns_matched {
                assert!(r.rollbacks >= 1, "{r:?}");
                assert_eq!(
                    c.world.get::<ServerStateTick>(m.server).map(|s| s.outcome),
                    Some(ServerStateOutcome::Corrected)
                );
                corrected += 1;
            }
        }
    }
    assert!(corrected >= 8, "{corrected}");
    // Mid-life: each client's newest shot is on the server and has reached the client.
    while s.tick % FIRE_EVERY != 12 {
        s.step();
    }
    for (i, base) in base.into_iter().enumerate() {
        let conn = s.conn(i).unwrap();
        let stats = s.clients[i].predict.stats().clone();
        assert_eq!(stats.spawns_adopted, 0, "client {i}: {stats:?}");
        // One rollback a match: the server's state is written at its tick in that re-simulation.
        assert_eq!(
            stats.rollbacks - base,
            stats.spawns_confirmed,
            "client {i}: {stats:?}"
        );
        let tick = s.tick;
        let server_shots: Vec<(Entity, Shot)> = s
            .server_world
            .query::<(Entity, &Shot)>()
            .iter(&s.server_world)
            .map(|(e, sh)| (e, *sh))
            .collect();
        let mut checked = 0;
        for (e, sv) in server_shots {
            if s.server_world.get::<Owner>(e) != Some(&Owner(conn)) {
                continue;
            }
            let Some(proxy) = s.proxy(i, e) else { continue };
            if let Some(p) = s.clients[i].predict.predicted_at::<Shot>(proxy, tick) {
                assert!(Shot::matches(&p, &sv), "client {i}: {p:?} {sv:?}");
                checked += 1;
            }
        }
        assert!(checked >= 1, "client {i}");
    }
}

/// What presentation hung on a predicted shot, a trail, and the shot's visual offset reach the
/// server's shot that replaces it (NETC-16), whether it is adopted or re-simulated: the trail
/// lives on as its child, and the offset carries on easing from where it was.
#[test]
fn what_presentation_attached_moves_to_the_server_entity() {
    for skew in [0.0, 1.0] {
        let mut s = Scene::new(clean, PredictionConfig::default());
        s.run(60);
        s.shots(true, true);
        s.server_world.resource_mut::<Shots>().unwrap().skew = skew;
        // Per client: each copy's trail, and its offset after the last step.
        let mut trails: Vec<BTreeMap<u64, Entity>> = vec![BTreeMap::new(); 2];
        let mut offsets: Vec<BTreeMap<u64, NetVisualOffset>> = vec![BTreeMap::new(); 2];
        let mut moved = 0;
        for _ in 0..400 {
            s.step();
            for (i, c) in s.clients.iter_mut().enumerate() {
                for m in c.predict.last_report().spawns_matched.clone() {
                    let trail = trails[i][&m.local.to_bits()];
                    assert!(c.world.is_alive(trail), "skew {skew}: {m:?}");
                    assert_eq!(c.world.get::<ChildOf>(trail), Some(&ChildOf(m.server)));
                    let mut eased = offsets[i][&m.local.to_bits()];
                    if !eased.is_settled() {
                        eased.decay(DT as f32);
                    }
                    assert_eq!(
                        c.world.get::<NetVisualOffset>(m.server),
                        Some(&eased),
                        "skew {skew}"
                    );
                    moved += 1;
                }
                let copies: Vec<Entity> = c
                    .world
                    .query::<(Entity, &PredictedSpawn)>()
                    .iter(&c.world)
                    .map(|(e, _)| e)
                    .collect();
                for copy in copies {
                    trails[i].entry(copy.to_bits()).or_insert_with(|| {
                        let trail = c.world.spawn();
                        c.world.insert(trail, ChildOf(copy)).unwrap();
                        let offset = NetVisualOffset {
                            translation: Vec3::new(0.0, 0.3, 0.0),
                            ..NetVisualOffset::default()
                        };
                        c.world.insert(copy, offset).unwrap();
                        c.world.insert(copy, VisualOffset::default()).unwrap();
                        trail
                    });
                    offsets[i].insert(
                        copy.to_bits(),
                        *c.world.get::<NetVisualOffset>(copy).unwrap(),
                    );
                }
            }
        }
        assert!(moved >= 8, "skew {skew}: {moved}");
    }
}

/// NETC-16: a shot is adopted only when every predicted component its copy holds was compared.
/// One whose second component differs only in its first state (sent once) is corrected, never
/// adopted; one whose server never sends the second component is not adopted either.
#[test]
fn a_component_the_server_did_not_send_blocks_adoption() {
    let mut s = Scene::new(clean, PredictionConfig::default());
    s.run(60);
    s.shots(true, true);
    s.server_world.resource_mut::<Shots>().unwrap().tag = Some(2);
    for c in &mut s.clients {
        c.world.resource_mut::<Shots>().unwrap().tag = Some(1);
    }
    let mut checked = 0;
    for _ in 0..400 {
        s.step();
        for (i, c) in s.clients.iter().enumerate() {
            // Every server shot the client predicts holds the server's tag.
            for m in &c.predict.last_report().spawns_matched {
                assert_eq!(
                    c.world.get::<ShotTag>(m.server),
                    Some(&ShotTag { n: 2 }),
                    "client {i}"
                );
                checked += 1;
            }
        }
    }
    assert!(checked >= 8, "{checked}");
    for (i, c) in s.clients.iter().enumerate() {
        let stats = c.predict.stats();
        assert!(stats.spawns_confirmed >= 8, "client {i}: {stats:?}");
        assert_eq!(stats.spawns_adopted, 0, "client {i}: {stats:?}");
    }
    // A server whose state never carries the tag: the tag is never compared, so nothing is
    // adopted on the strength of `Shot` alone.
    let mut s = Scene::new(clean, PredictionConfig::default());
    s.run(60);
    s.shots(true, true);
    for c in &mut s.clients {
        c.world.resource_mut::<Shots>().unwrap().tag = Some(1);
    }
    s.run(400);
    for (i, c) in s.clients.iter().enumerate() {
        let stats = c.predict.stats();
        assert!(stats.spawns_confirmed >= 8, "client {i}: {stats:?}");
        assert_eq!(stats.spawns_adopted, 0, "client {i}: {stats:?}");
    }
}

/// The server refuses a second live spawn under the same owner and key.
#[test]
fn the_server_refuses_a_second_spawn_under_one_key() {
    let mut s = Scene::new(clean, PredictionConfig::default());
    let conns = BTreeMap::new();
    let w = &mut s.server_world;
    let pawn = s.pawns[0];
    let mut p = Prediction::new();
    let spawned = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let out = std::sync::Arc::clone(&spawned);
    p.add_system(
        "twice",
        move |world: &mut World, cx: &PredictionContext<'_>| {
            for _ in 0..2 {
                out.lock().unwrap().push(cx.spawn(world, pawn, 7));
            }
        },
    );
    let mut server = PredictionServer::new(p);
    server.run_before_physics(w, 1, &conns, None);
    let got = spawned.lock().unwrap().clone();
    assert!(got[0].is_some() && got[1].is_none(), "{got:?}");
    let e = got[0].unwrap();
    assert_eq!(w.get::<Owner>(e), w.get::<Owner>(pawn));
    assert_eq!(w.get::<SpawnKey>(e), Some(&SpawnKey { key: 7 }));
}

/// Client 0's `ServerStateTick` on its own pawn after each step that brought a new server state
/// of it, with that step's report counts: (outcome, rollbacks, too old or ahead).
fn own_outcomes(s: &mut Scene, steps: u64) -> Vec<(ServerStateOutcome, u32, u32)> {
    let own = s.proxy(0, s.pawns[0]).unwrap();
    let mut last: Option<ServerStateTick> = None;
    let mut out = Vec::new();
    for _ in 0..steps {
        s.step();
        let st = s.clients[0].world.get::<ServerStateTick>(own).copied();
        if let Some(now) = st.filter(|_| st != last) {
            let r = s.clients[0].predict.last_report();
            out.push((now.outcome, r.rollbacks, r.too_old + r.ahead));
        }
        last = st;
    }
    out
}

/// GAME-38's review (PR #365): gameplay decides its prediction keys from the outcome `reconcile`
/// labels each server state with, so the labels must follow what reconcile did.
#[test]
fn reconcile_labels_each_server_state() {
    // A clean link: every state matches the prediction.
    let mut s = Scene::new(clean, PredictionConfig::default());
    s.run(60);
    let clean_run = own_outcomes(&mut s, 120);
    assert!(clean_run.len() >= 60, "{}", clean_run.len());
    assert!(
        clean_run
            .iter()
            .all(|(o, ..)| *o == ServerStateOutcome::Matched),
        "{clean_run:?}"
    );
    // Late input: the server repeats a frame, the state differs inside the history, and
    // reconcile restores and re-simulates.
    let mut s = Scene::new(|i| link(i as u64, 0.05, 30.0), PredictionConfig::default());
    s.run(30);
    let mut rng = 0x9E37_79B9_7F4A_7C15u64;
    s.input_delay = Box::new(move |_| {
        rng ^= rng << 13;
        rng ^= rng >> 7;
        rng ^= rng << 17;
        if rng % 100 < 10 {
            4 + rng % 5
        } else {
            0
        }
    });
    let late = own_outcomes(&mut s, 300);
    let corrected: Vec<_> = late
        .iter()
        .filter(|(o, ..)| *o == ServerStateOutcome::Corrected)
        .collect();
    assert!(!corrected.is_empty(), "{late:?}");
    assert!(
        corrected.iter().all(|(_, rollbacks, _)| *rollbacks > 0),
        "{late:?}"
    );
    assert!(
        late.iter().any(|(o, ..)| *o == ServerStateOutcome::Matched),
        "{late:?}"
    );
    assert!(late
        .iter()
        .all(|(o, _, snaps)| *snaps == 0 && *o != ServerStateOutcome::Snapped));
    // A 50 ms window: every state is older than the history and snaps.
    let config = PredictionConfig {
        max_rewind_ms: 50,
        ..PredictionConfig::default()
    };
    let mut s = Scene::new(clean, config);
    s.run(30);
    let old = own_outcomes(&mut s, 60);
    assert!(old.len() >= 20, "{}", old.len());
    assert!(
        old.iter()
            .all(|(o, _, snaps)| *o == ServerStateOutcome::Snapped && *snaps > 0),
        "{old:?}"
    );
}

/// Moves the server's pawn `i` by `dx` metres along x outside its step, so its client
/// mispredicted by that much.
fn shove(s: &mut Scene, i: usize, dx: f32) {
    let e = s.pawns[i];
    let b = body(&s.server_world, e).unwrap();
    let physics = s.server_world.resource_mut::<PhysicsWorld>().unwrap();
    let (at, rot) = physics.body_pose(b).unwrap();
    let moved = WorldPos(DVec3::new(at.0.x + f64::from(dx), at.0.y, at.0.z));
    physics.teleport_body(b, moved, rot).unwrap();
    let state = s.server_world.get_mut::<PawnState>(e).unwrap();
    state.x = moved.0.x as f32;
}

/// Client 1 strafes at full speed with its pawn tick-interpolated; the server shoves the pawn
/// by `dx` four times, an odd number of ticks apart. Returns the corrected frames of about
/// that size.
fn corrected_between_ticks(
    smoothing: SmoothingConfig,
    dx: f32,
    unsmoothed: bool,
) -> Vec<CorrectedFrame> {
    let config = PredictionConfig {
        smoothing,
        ..PredictionConfig::default()
    };
    // Both strafe along z, apart, so only the shoves correct along x.
    let mut s = Scene::scripted(clean, config, Box::new(|_, _| (0.0, 1.0)));
    let own = s.proxy(1, s.pawns[1]).unwrap();
    if unsmoothed {
        s.clients[1].world.insert(own, NoVisualSmoothing).unwrap();
    }
    s.clients[1].tick_interp = Some(TickRecorder::new());
    s.run(40);
    for _ in 0..4 {
        shove(&mut s, 1, dx);
        s.run(41);
    }
    let c = &s.clients[1];
    // The pawn moves between ticks: a snap is not a shift here.
    let moving = c.sim_log.windows(2).all(|w| (w[1].z - w[0].z).abs() > 0.05);
    assert!(moving, "the pawn strafes");
    let frames: Vec<CorrectedFrame> = c
        .corrected_frames
        .iter()
        .copied()
        .filter(|f| (f.moved - dx.abs()).abs() < 0.25 * dx.abs())
        .collect();
    assert!(frames.iter().any(|f| f.alpha == 0.25), "{frames:?}");
    assert!(frames.iter().any(|f| f.alpha == 0.75), "{frames:?}");
    frames
}

/// REND-17 (R5): a correction on a frame between two ticks moves the drawn pose exactly as it
/// does without tick interpolation, a quarter and three quarters of the way through the tick:
/// not at all when it is smoothed, and by the whole correction when it is not.
#[test]
fn a_correction_between_ticks_is_drawn_as_without_tick_interpolation() {
    let smoothed = corrected_between_ticks(SmoothingConfig::default(), 0.5, false);
    for f in &smoothed {
        assert!((f.drawn - f.plain).abs() < 1e-5, "{f:?}");
        assert!(
            f.plain.abs() < 1e-5,
            "the offset holds the drawn pose: {f:?}"
        );
        assert!(!f.teleport, "{f:?}");
    }
    // Under `ignore_below_m`, with `NoVisualSmoothing` and with smoothing off, the drawn pose
    // jumps by the correction, and by no more: the pawn is still drawn between its ticks.
    let ignored = SmoothingConfig {
        ignore_below_m: 0.05,
        ..SmoothingConfig::default()
    };
    let off = SmoothingConfig {
        half_life_ms: 0,
        ..SmoothingConfig::default()
    };
    for (smoothing, dx, unsmoothed) in [
        (ignored, 0.03, false),
        (SmoothingConfig::default(), 0.5, true),
        (off, 0.5, false),
    ] {
        for f in corrected_between_ticks(smoothing, dx, unsmoothed) {
            assert!((f.drawn - f.plain).abs() < 1e-5, "{f:?}");
            assert!(
                (f.plain - f64::from(dx)).abs() < 0.25 * f64::from(dx),
                "{f:?}"
            );
            assert!(!f.teleport && !f.at_newest, "{f:?}");
        }
    }
}

/// REND-17 (R5): a correction past `netcode.snap_distance_m` is a discontinuity. The pawn is
/// drawn at its newest pose on that frame, with no frame in between.
#[test]
fn a_correction_past_the_snap_distance_draws_no_in_between_frame() {
    for f in corrected_between_ticks(SmoothingConfig::default(), 3.0, false) {
        assert!(f.teleport && f.at_newest, "{f:?}");
    }
}

// NETC-28: a server state inside the window from before the current history began is skipped,
// not snapped. Before NETC-28 the first such state snapped and dropped the ring, the next state
// (as old, by the lag) found no slot and snapped again, and the client never compared again.

/// A link with no jitter and no loss: one state a tick, each `latency_ms` late.
fn steady(latency_ms: f32) -> NetConditioner {
    NetConditioner::symmetric(
        LinkModel {
            latency_ms,
            jitter: JitterModel::None,
            loss: LossModel::Random { p: 0.0 },
            ..LinkModel::default()
        },
        1,
    )
}

/// Client `i`'s newest server state tick of its own pawn.
fn own_state_tick(s: &Scene, i: usize) -> Option<u64> {
    let net = s.server.net_entity(s.pawns[i])?;
    s.clients[i].core.map().state_tick(net)
}

/// Compares inside the history: the states compared less the ones snapped.
fn in_history(st: &euc_netcode::PredictionStats) -> u64 {
    st.compared - st.too_old - st.ahead
}

/// One step of client 0 after its prediction starts or restarts: the report, its own pawn's
/// state tick and label, and the history's first tick.
#[derive(Clone, Debug)]
struct Seen {
    report: euc_netcode::ReconcileReport,
    state_tick: Option<u64>,
    label: Option<ServerStateTick>,
    history_from: Option<u64>,
    /// The newest predicted tick.
    newest: Option<u64>,
}

impl Seen {
    fn of(s: &Scene, i: usize) -> Self {
        let own = s.proxy(i, s.pawns[i]).unwrap();
        let c = &s.clients[i];
        Self {
            report: c.predict.last_report().clone(),
            state_tick: own_state_tick(s, i),
            label: c.world.get::<ServerStateTick>(own).copied(),
            history_from: c.predict.history_from(),
            newest: c.predict.newest_tick(),
        }
    }
}

fn watch(s: &mut Scene, steps: u64) -> Vec<Seen> {
    (0..steps)
        .map(|_| {
            s.step();
            Seen::of(s, 0)
        })
        .collect()
}

/// [`watch`] for both clients.
fn watch_both(s: &mut Scene, steps: u64) -> [Vec<Seen>; 2] {
    let mut seen = [Vec::new(), Vec::new()];
    for _ in 0..steps {
        s.step();
        for (i, v) in seen.iter_mut().enumerate() {
            v.push(Seen::of(s, i));
        }
    }
    seen
}

/// The lag in ticks between the newest predicted tick and the newest state: `LEAD` plus the
/// two ticks the state takes to arrive at 30 ms.
const LAG: u64 = LEAD + 2;

/// NETC-28 (a): prediction that starts with its lead already built, while states for ticks
/// before its first predicted tick are in flight (client 9 in the MCP-23 UDP runs).
#[test]
fn prediction_that_starts_with_its_lead_built_skips_the_older_states() {
    let mut s = Scene::held(clean, PredictionConfig::default(), curves(), [u64::MAX, 0]);
    // Client 0 owns its pawn and takes its states, but has predicted nothing.
    assert!(s.clients[0].predict.newest_tick().is_none());
    assert!(own_state_tick(&s, 0).is_some());
    s.clients[0].hold_until = 0;
    let start = s.tick + 1 + LEAD;
    let seen = watch(&mut s, 240);
    for (k, v) in seen.iter().enumerate() {
        assert_eq!(
            (v.report.too_old, v.report.ahead),
            (0, 0),
            "step {k}: {v:?}"
        );
    }
    assert_eq!(seen[0].history_from, Some(start));
    let st = s.clients[0].predict.stats().clone();
    assert!(st.before_history > 0, "{st:?}");
    // Compares resume within two lags of the start, and go on whenever a state arrives (about
    // four ticks in five here).
    let resumed = seen.iter().position(|v| v.report.compared > 0).unwrap();
    assert!(resumed as u64 <= 2 * LAG, "{resumed}");
    assert!(in_history(&st) >= 150, "{st:?}");
    assert_eq!(st.rollbacks, 0, "{st:?}");
    let (predicted, server) = s.pair(0, s.pawns[0]);
    assert!(
        PawnState::matches(&predicted, &server),
        "{predicted:?} {server:?}"
    );
}

/// NETC-28 (e) and N2: on a steady link, the state at exactly the history's first tick is
/// compared, and the one before it is skipped with no side effects: no label, no correction,
/// nothing compared.
#[test]
fn the_first_state_of_the_history_is_compared_and_the_one_before_is_skipped() {
    let mut s = Scene::held(
        |_| steady(30.0),
        PredictionConfig::default(),
        curves(),
        [u64::MAX, 0],
    );
    s.clients[0].hold_until = 0;
    let start = s.tick + 1 + LEAD;
    let seen = watch(&mut s, 60);
    let at = |t: u64| {
        seen.iter()
            .find(|v| v.state_tick == Some(t))
            .unwrap_or_else(|| panic!("no step took the state of tick {t}: {seen:?}"))
    };
    let before = at(start - 1);
    assert_eq!(
        (before.report.before_history, before.report.compared),
        (1, 0),
        "{before:?}"
    );
    let first = at(start);
    assert_eq!(
        (first.report.before_history, first.report.compared),
        (0, 1),
        "{first:?}"
    );
    assert_eq!(first.label.map(|l| l.tick), Some(start), "{first:?}");
    // Every skip left the label as it was (none yet) and corrected nothing.
    let skipped: Vec<&Seen> = seen
        .iter()
        .filter(|v| v.report.before_history > 0)
        .collect();
    assert!(skipped.len() >= LAG as usize - 2, "{seen:?}");
    for v in &skipped {
        assert_eq!(v.label, None, "{v:?}");
        assert_eq!(v.report.compared, 0, "{v:?}");
        assert_eq!(v.report.rollbacks, 0, "{v:?}");
        assert_eq!(v.report.max_position_error_m, 0.0, "{v:?}");
    }
}

/// Client 0's link stalls for `ms` milliseconds for two ticks, then is clean again.
fn spike(s: &mut Scene, ms: f32) {
    s.clients[0].endpoint.set_conditioner(&link(9, 0.0, ms));
    s.run(2);
    s.clients[0].endpoint.set_conditioner(&clean(0));
}

/// After a disturbance: the step of the last snap, and whether compares inside the history
/// resumed within two lags of it.
fn recovers(seen: &[Seen]) -> Option<usize> {
    let last_snap = seen
        .iter()
        .rposition(|v| v.report.too_old + v.report.ahead > 0)
        .map_or(0, |k| k + 1);
    let resumed = seen[last_snap..]
        .iter()
        .position(|v| v.report.compared > v.report.too_old + v.report.ahead)?;
    (resumed as u64 <= 2 * LAG).then_some(last_snap)
}

/// After a skip window opens: its first step, and whether compares inside the history went on
/// within two lags of it.
fn recovers_from_skip(seen: &[Seen]) -> Option<usize> {
    let opened = seen.iter().position(|v| v.report.too_old_skipped > 0)?;
    let resumed = seen[opened..]
        .iter()
        .position(|v| v.report.compared > v.report.too_old + v.report.ahead)?;
    (resumed as u64 <= 2 * LAG).then_some(opened)
}

/// NETC-28 (b), NETC-45: a 400 ms spike delivers a burst of states older than the ring. After
/// the compares inside the history before it, they are skipped, not snapped to; compares go on
/// and the client converges. The other client is untouched.
#[test]
fn a_latency_spike_skips_the_old_states_and_the_client_compares_again() {
    let mut s = Scene::new(clean, PredictionConfig::default());
    s.run(60);
    let before = s.clients[0].predict.stats().clone();
    spike(&mut s, 400.0);
    let seen = watch(&mut s, 360);
    let st = s.clients[0].predict.stats().clone();
    let snaps = (st.too_old - before.too_old) + (st.ahead - before.ahead);
    assert_eq!(snaps, 0, "{st:?}");
    // No state ahead, as on main.
    assert_eq!(st.ahead, before.ahead, "{st:?}");
    assert_eq!(st.snaps, before.snaps, "{st:?}");
    assert!(st.too_old_skipped > before.too_old_skipped, "{st:?}");
    let opened = recovers_from_skip(&seen).unwrap_or_else(|| panic!("{seen:?}"));
    assert!(opened as u64 <= 2 * 400 / 16 + 2 * LAG, "{opened}");
    assert_eq!(st.skip_windows - before.skip_windows, 1, "{st:?}");
    assert_eq!(
        st.skip_windows_recovered - before.skip_windows_recovered,
        1,
        "{st:?}"
    );
    // The rest of the run compares inside the history and never snaps.
    assert!(
        in_history(&st) - in_history(&before) >= 250,
        "{before:?} {st:?}"
    );
    let (predicted, server) = s.pair(0, s.pawns[0]);
    assert!(
        PawnState::matches(&predicted, &server),
        "{predicted:?} {server:?}"
    );
    let other = s.clients[1].predict.stats();
    assert_eq!(
        (
            other.too_old,
            other.ahead,
            other.before_history,
            other.too_old_skipped
        ),
        (0, 0, 0, 0),
        "{other:?}"
    );
}

/// NETC-28 (d), NETC-45: two spikes 120 ticks apart; each is skipped, and each recovers.
#[test]
fn two_latency_spikes_each_skip_and_recover() {
    let mut s = Scene::new(clean, PredictionConfig::default());
    s.run(60);
    for n in 0..2 {
        let before = s.clients[0].predict.stats().clone();
        spike(&mut s, 400.0);
        let seen = watch(&mut s, 118);
        let st = s.clients[0].predict.stats().clone();
        assert_eq!(
            (st.too_old, st.ahead),
            (before.too_old, before.ahead),
            "spike {n}: {st:?}"
        );
        assert!(
            st.too_old_skipped > before.too_old_skipped,
            "spike {n}: {st:?}"
        );
        recovers_from_skip(&seen).unwrap_or_else(|| panic!("spike {n}: {seen:?}"));
        assert!(
            in_history(&st) - in_history(&before) >= 60,
            "spike {n}: {before:?} {st:?}"
        );
    }
}

/// NETC-45: a spike held past the skip window's deadline: no state inside the ring came within
/// `ring_ticks` of the first skip, so the next too-old state snaps, as before NETC-45, and the
/// client recovers from the snap.
#[test]
fn a_latency_spike_held_past_the_window_snaps_and_the_client_compares_again() {
    let ring = PredictionConfig::default().ring_ticks() as u64;
    let mut s = Scene::new(clean, PredictionConfig::default());
    s.run(60);
    let before = s.clients[0].predict.stats().clone();
    s.clients[0].endpoint.set_conditioner(&link(9, 0.0, 400.0));
    s.run(2 * ring + 25);
    s.clients[0].endpoint.set_conditioner(&clean(0));
    let seen = watch(&mut s, 240);
    let st = s.clients[0].predict.stats().clone();
    assert!(st.too_old > before.too_old, "{st:?}");
    assert_eq!(st.skip_windows - before.skip_windows, 1, "{st:?}");
    assert_eq!(
        st.skip_windows_recovered, before.skip_windows_recovered,
        "{st:?}"
    );
    recovers(&seen).unwrap_or_else(|| panic!("{seen:?}"));
    let (predicted, server) = s.pair(0, s.pawns[0]);
    assert!(
        PawnState::matches(&predicted, &server),
        "{predicted:?} {server:?}"
    );
}

/// NETC-45: the server stalls for `steps` steps, sending nothing while the clients predict on,
/// then catches up `catch_up` ticks a step.
fn stall_server(s: &mut Scene, steps: u64, catch_up: u64) {
    s.server_silent = steps;
    s.catch_up = catch_up;
}

/// NETC-45, R3: across a second 200 ms server stall (the first warms every buffer), on both
/// clients, by `count`: the reconciles that only skipped states older than the ring, the most
/// one of them allocated, and the fewest a reconcile that compared inside the history and
/// corrected nothing allocated. `tests/alloc.rs` runs it with the counting allocator.
pub(crate) fn skip_allocations(count: fn() -> u64) -> (u64, u64, u64) {
    let mut s = Scene::new(clean, PredictionConfig::default());
    s.run(60);
    stall_server(&mut s, 12, 2);
    s.run(72);
    s.count = Some(count);
    stall_server(&mut s, 12, 2);
    s.run(72);
    s.clients.iter().fold((0, 0, u64::MAX), |(r, a, p), c| {
        (
            r + c.skip_reconciles,
            a.max(c.skip_allocations),
            p.min(c.plain_allocations),
        )
    })
}

/// NETC-45 review, C1: a client predicts its pawn and a vehicle, and only the vehicle's states
/// stay older than the ring. The pawn's compares inside the history close the client's skip
/// window on every reconcile, but the bound is per entity: the vehicle snaps within
/// `ring_ticks` of its first skip, while the pawn compared inside the history all along. Once
/// the vehicle's states arrive in time again, the client compares without snapping.
#[test]
fn a_vehicle_whose_states_stay_older_than_the_ring_snaps_within_a_ring_of_its_first_skip() {
    let ring = PredictionConfig::default().ring_ticks() as u64;
    let mut s = Scene::new(clean, PredictionConfig::default());
    let conn = s.conn(0).unwrap();
    let enter = s.tick + 10;
    s.server_world.set_owner(s.vehicle, Some(conn), Some(enter));
    s.run(60);
    let vehicle = s.proxy(0, s.vehicle).unwrap();
    assert!(s.clients[0].world.get::<Predicted>(vehicle).is_some());
    let before = s.clients[0].predict.stats().clone();
    assert_eq!(
        (before.too_old, before.too_old_skipped),
        (0, 0),
        "{before:?}"
    );
    s.clients[0].predict.lag_states(vehicle, ring);
    let mut first_skip = None;
    let mut snapped = None;
    // Reconciles in which the pawn compared inside the history while the vehicle skipped.
    let mut pawn_compares = 0;
    for _ in 0..4 * ring {
        s.step();
        let c = &s.clients[0];
        let r = c.predict.last_report();
        let newest = c.predict.newest_tick().unwrap();
        if r.too_old > 0 {
            snapped = Some(newest);
            break;
        }
        if r.too_old_skipped > 0 {
            first_skip.get_or_insert(newest);
            if r.compared > 0 {
                pawn_compares += 1;
            }
        }
    }
    let st = s.clients[0].predict.stats().clone();
    let first_skip = first_skip.unwrap_or_else(|| panic!("nothing skipped: {st:?}"));
    let snapped = snapped.unwrap_or_else(|| panic!("the vehicle never snapped: {st:?}"));
    assert!(
        snapped - first_skip <= ring,
        "{first_skip} {snapped} {st:?}"
    );
    assert_eq!(
        s.clients[0]
            .world
            .get::<ServerStateTick>(vehicle)
            .map(|l| l.outcome),
        Some(ServerStateOutcome::Snapped)
    );
    // The pawn's compares closed the client's window: more than one opened, each recovered.
    assert!(pawn_compares >= ring / 2, "{pawn_compares} {st:?}");
    assert!(st.skip_windows - before.skip_windows > 1, "{st:?}");
    assert_eq!(st.ahead, before.ahead, "{st:?}");
    s.clients[0].predict.lag_states(vehicle, 0);
    s.run(60);
    let settled = s.clients[0].predict.stats().clone();
    s.run(60);
    let st = s.clients[0].predict.stats();
    assert_eq!(
        (st.too_old, st.ahead, st.too_old_skipped),
        (settled.too_old, settled.ahead, settled.too_old_skipped),
        "{st:?}"
    );
    assert!(in_history(st) - in_history(&settled) >= 60, "{st:?}");
    let (predicted, server) = s.pair(0, s.pawns[0]);
    assert!(
        PawnState::matches(&predicted, &server),
        "{predicted:?} {server:?}"
    );
}

/// The scene `tests/alloc.rs` counts: a skip-only reconcile on each client.
#[test]
fn the_allocation_scene_skips_on_each_client() {
    let (reconciles, ..) = skip_allocations(|| 0);
    assert!(reconciles >= 2, "{reconciles}");
}

/// NETC-45: what one client saw across a stall that started at step 0 and ended at `resumed`:
/// no snap, a skip, compares inside the history again within two lags of `resumed`, the ring
/// never dropped, and the pawn matching the server.
fn skipped_the_stall(
    s: &Scene,
    i: usize,
    before: &euc_netcode::PredictionStats,
    from: Option<u64>,
    seen: &[Seen],
    resumed: usize,
) {
    let st = s.clients[i].predict.stats();
    let ring = s.clients[i].predict.config().ring_ticks() as u64;
    assert_eq!(
        (st.too_old - before.too_old, st.ahead - before.ahead),
        (0, 0),
        "client {i}: {st:?}"
    );
    assert!(
        st.too_old_skipped > before.too_old_skipped,
        "client {i}: {st:?}"
    );
    assert_eq!(
        st.skip_windows - before.skip_windows,
        1,
        "client {i}: {st:?}"
    );
    assert_eq!(
        st.skip_windows_recovered - before.skip_windows_recovered,
        1,
        "client {i}: {st:?}"
    );
    assert!(st.longest_skip_window_ticks <= ring, "client {i}: {st:?}");
    let back = seen[resumed..]
        .iter()
        .position(|v| v.report.compared > 0)
        .unwrap_or_else(|| panic!("client {i}: {seen:?}"));
    assert!(back as u64 <= 2 * LAG, "client {i}: {back}");
    for (k, v) in seen.iter().enumerate() {
        assert_eq!(v.history_from, from, "client {i} step {k}: {v:?}");
    }
    let (predicted, server) = s.pair(i, s.pawns[i]);
    assert!(
        PawnState::matches(&predicted, &server),
        "client {i}: {predicted:?} {server:?}"
    );
}

/// The ticks the first state skipped was behind the newest predicted tick.
fn first_skip_lag(seen: &[Seen]) -> u64 {
    let v = seen
        .iter()
        .find(|v| v.report.too_old_skipped > 0)
        .unwrap_or_else(|| panic!("nothing skipped: {seen:?}"));
    v.newest.unwrap() - v.state_tick.unwrap()
}

/// NETC-45 (run 4's shape): the server stalls for 12 steps, so 13 ticks, about 200 ms, pass
/// between two of its sends while both clients predict on; it then catches up two ticks a step. The first states back are 16 to 20
/// ticks behind each client's newest, older than the ring: each client skips them, compares
/// again inside its history, and never snaps or drops its ring.
#[test]
fn a_server_stall_past_the_ring_skips_the_old_states_and_compares_again() {
    let mut s = Scene::new(clean, PredictionConfig::default());
    s.run(60);
    let before = [0, 1].map(|i| s.clients[i].predict.stats().clone());
    let from = [0, 1].map(|i| s.clients[i].predict.history_from());
    stall_server(&mut s, 12, 2);
    let seen = watch_both(&mut s, 12 + 60);
    for i in 0..2 {
        let lag = first_skip_lag(&seen[i]);
        assert!((16..=20).contains(&lag), "client {i}: {lag}");
        skipped_the_stall(&s, i, &before[i], from[i], &seen[i], 12);
    }
}

/// NETC-45 (run 4's ticks 27560 to 27568): the whole host stalls. The server sends nothing for
/// 10 ticks, and client 0's frame stalls for the last 8 of them; the client then steps the 8
/// ticks it missed at once, with the states from before the stall still to come. It skips the
/// ones older than the ring and compares again.
#[test]
fn a_client_frame_stall_skips_the_states_in_flight() {
    let mut s = Scene::new(clean, PredictionConfig::default());
    s.run(60);
    let before = s.clients[0].predict.stats().clone();
    let from = s.clients[0].predict.history_from();
    stall_server(&mut s, 10, 2);
    let mut seen = watch(&mut s, 2);
    s.clients[0].frozen = 8;
    seen.extend(watch(&mut s, 70));
    // The step the client came back on predicted the 8 ticks it missed and its own.
    let stepped: Vec<u64> = seen
        .windows(2)
        .map(|w| w[1].newest.unwrap() - w[0].newest.unwrap())
        .collect();
    assert_eq!(stepped.iter().max(), Some(&9), "{stepped:?}");
    skipped_the_stall(&s, 0, &before, from, &seen, 10);
}

/// NETC-45: server stalls of 500 ms and of 1 s, each caught up eight ticks a step. Raising the
/// ring could not cover these; the skip window does, with no snap.
#[test]
fn a_stall_longer_than_the_window_still_does_not_snap() {
    for ticks in [30, 60] {
        let mut s = Scene::new(clean, PredictionConfig::default());
        s.run(60);
        let before = [0, 1].map(|i| s.clients[i].predict.stats().clone());
        let from = [0, 1].map(|i| s.clients[i].predict.history_from());
        stall_server(&mut s, ticks, 8);
        let seen = watch_both(&mut s, ticks + 60);
        for i in 0..2 {
            assert!(
                first_skip_lag(&seen[i]) > ticks,
                "{ticks} ticks, client {i}"
            );
            skipped_the_stall(&s, i, &before[i], from[i], &seen[i], ticks as usize);
        }
    }
}

/// NETC-45: the latency steps up past the ring and stays there. One skip window opens, holds for
/// at most `ring_ticks`, finds no state inside the ring and ends in a snap; from then on the
/// client is unarmed and snaps as before NETC-45, with no skip, until a compare inside the
/// history arms it again.
#[test]
fn a_skip_window_that_finds_no_state_inside_the_ring_snaps_once() {
    let ring = PredictionConfig::default().ring_ticks() as u64;
    let mut s = Scene::new(clean, PredictionConfig::default());
    s.run(60);
    let before = s.clients[0].predict.stats().clone();
    s.clients[0].endpoint.set_conditioner(&link(9, 0.0, 400.0));
    let seen = watch(&mut s, 120);
    let st = s.clients[0].predict.stats().clone();
    assert_eq!(st.skip_windows - before.skip_windows, 1, "{st:?}");
    assert_eq!(
        st.skip_windows_recovered, before.skip_windows_recovered,
        "{st:?}"
    );
    let opened = seen
        .iter()
        .position(|v| v.report.too_old_skipped > 0)
        .unwrap_or_else(|| panic!("{seen:?}"));
    let snapped = seen
        .iter()
        .position(|v| v.report.too_old > 0)
        .unwrap_or_else(|| panic!("{seen:?}"));
    assert!(opened < snapped, "{opened} {snapped}");
    let deadline = seen[opened].newest.unwrap() + ring;
    // Every skip inside the window; the snap is the first too-old state at its deadline.
    for v in &seen[..snapped] {
        assert_eq!((v.report.too_old, v.report.ahead), (0, 0), "{v:?}");
        if v.report.too_old_skipped > 0 {
            assert!(v.newest.unwrap() < deadline, "{v:?}");
        }
    }
    assert!(
        seen[snapped].newest.unwrap() >= deadline,
        "{:?}",
        seen[snapped]
    );
    assert_eq!(
        seen[snapped].report.too_old_skipped, 0,
        "{:?}",
        seen[snapped]
    );
    // Unarmed: the states after it snap, as before NETC-45.
    for v in &seen[snapped..] {
        assert_eq!(v.report.too_old_skipped, 0, "{v:?}");
    }
    assert!(st.too_old - before.too_old > 1, "{st:?}");
    // Back on the clean link the client compares inside its history, which arms it again: a
    // server stall is then skipped.
    s.clients[0].endpoint.set_conditioner(&clean(0));
    let seen = watch(&mut s, 120);
    recovers(&seen).unwrap_or_else(|| panic!("{seen:?}"));
    let armed = s.clients[0].predict.stats().clone();
    stall_server(&mut s, 12, 2);
    s.run(60);
    let st = s.clients[0].predict.stats();
    assert_eq!(st.too_old, armed.too_old, "{st:?}");
    assert!(st.too_old_skipped > armed.too_old_skipped, "{st:?}");
}

/// NETC-45, as NETC-28's N2: a skipped state older than the ring has no side effects. It labels
/// nothing (so decides no GAME-38 key), writes nothing, overrules no predicted despawn, keeps
/// nothing for later and drops no ring slot. A change the server makes after the first skip
/// comes through on the first state inside the ring.
#[test]
fn a_skipped_old_state_has_no_side_effects() {
    let mut s = Scene::new(clean, PredictionConfig::default());
    s.shots(true, false);
    s.run(60);
    let own = s.proxy(0, s.pawns[0]).unwrap();
    let from = s.clients[0].predict.history_from();
    stall_server(&mut s, 12, 2);
    let (mut skips, mut shoved) = (0, false);
    let mut first_compare = None;
    for k in 0..80 {
        let c = &s.clients[0];
        let label = c.world.get::<ServerStateTick>(own).copied();
        let overruled = c.predict.stats().despawns_overruled;
        s.step();
        let c = &s.clients[0];
        let r = c.predict.last_report().clone();
        if r.too_old_skipped > 0 && r.compared == 0 {
            skips += 1;
            let now = c.world.get::<ServerStateTick>(own).copied();
            assert_eq!(now, label, "step {k}: {r:?}");
            assert_eq!(
                (r.rollbacks, r.max_position_error_m, r.before_history),
                (0, 0.0, 0),
                "step {k}: {r:?}"
            );
            assert!(r.components_mismatched.is_empty(), "step {k}: {r:?}");
            assert_eq!(c.predict.kept_entities(), 0, "step {k}");
            assert_eq!(c.predict.history_from(), from, "step {k}");
            assert_eq!(c.predict.stats().despawns_overruled, overruled, "step {k}");
            if !shoved {
                shove(&mut s, 0, 3.0);
                shoved = true;
            }
        } else if shoved && r.compared > 0 && first_compare.is_none() {
            first_compare = Some((k, r));
        }
    }
    assert!(skips > 0, "{:?}", s.clients[0].predict.stats());
    let (k, r) = first_compare.unwrap_or_else(|| panic!("{:?}", s.clients[0].predict.stats()));
    // The shove came through on the first state inside the ring.
    assert!(r.max_position_error_m > 2.0, "step {k}: {r:?}");
    assert_eq!((r.too_old, r.ahead), (0, 0), "step {k}: {r:?}");
    let label = s.clients[0].world.get::<ServerStateTick>(own).copied();
    assert!(label.is_some_and(|l| Some(l.tick) >= from), "{label:?}");
    s.run(30);
    let (predicted, server) = s.pair(0, s.pawns[0]);
    assert!(
        PawnState::matches(&predicted, &server),
        "{predicted:?} {server:?}"
    );
}

/// NETC-45: the skip is for states older than the ring only. A state inside the ring whose slot
/// is missing (the client stepped past its tick without predicting it) still snaps at once,
/// armed or not; so does a too-old state forced down that branch while a skip window is open.
#[test]
fn a_missing_slot_inside_the_window_and_a_forced_too_old_still_snap_at_once() {
    let ring = PredictionConfig::default().ring_ticks() as u64;
    // A missing slot, on an armed client.
    let mut s = Scene::new(clean, PredictionConfig::default());
    s.run(60);
    let before = s.clients[0].predict.stats().clone();
    let missing = s.tick + 3 + LEAD;
    s.clients[0].unpredicted = Some(missing);
    let seen = watch(&mut s, 30);
    let k = seen
        .iter()
        .position(|v| v.report.too_old > 0)
        .unwrap_or_else(|| panic!("{seen:?}"));
    let v = &seen[k];
    assert_eq!(v.state_tick, Some(missing), "{v:?}");
    assert!(v.newest.unwrap() - missing < ring, "{v:?}");
    assert_eq!(
        v.label.map(|l| l.outcome),
        Some(ServerStateOutcome::Snapped),
        "{v:?}"
    );
    let st = s.clients[0].predict.stats();
    assert_eq!(st.too_old_skipped, before.too_old_skipped, "{st:?}");
    // A forced too-old state while a skip window is open.
    let mut s = Scene::new(clean, PredictionConfig::default());
    s.run(60);
    let own = s.proxy(0, s.pawns[0]).unwrap();
    stall_server(&mut s, 12, 2);
    for _ in 0..40 {
        s.step();
        if s.clients[0].predict.skip_window().is_some() {
            break;
        }
    }
    assert!(s.clients[0].predict.skip_window().is_some());
    let before = s.clients[0].predict.stats().clone();
    s.clients[0].predict.force_too_old(own);
    let r = loop {
        s.step();
        let r = s.clients[0].predict.last_report().clone();
        if r.too_old + r.too_old_skipped + r.compared > 0 {
            break r;
        }
    };
    assert_eq!((r.too_old, r.too_old_skipped), (1, 0), "{r:?}");
    assert_eq!(s.clients[0].predict.skip_window(), None);
    assert_eq!(s.clients[0].predict.stats().too_old, before.too_old + 1);
}

/// NETC-28 (c): a forward resync mid-session drops the history, and the states in flight are
/// from before the new one. They are skipped, not snapped, and compares resume. A second
/// resync, standing for a reconnect's first step, does the same.
#[test]
fn a_resync_mid_session_skips_the_states_in_flight() {
    let mut s = Scene::new(clean, PredictionConfig::default());
    s.run(60);
    for n in 0..2 {
        let before = s.clients[0].predict.stats().clone();
        s.clients[0].resync_next = true;
        let start = s.tick + 1 + LEAD;
        let seen = watch(&mut s, 60);
        let st = s.clients[0].predict.stats().clone();
        assert_eq!(st.resyncs, before.resyncs + 1, "resync {n}");
        assert_eq!(seen[0].history_from, Some(start), "resync {n}");
        assert_eq!(
            (st.too_old, st.ahead),
            (before.too_old, before.ahead),
            "resync {n}: {st:?}"
        );
        assert!(
            st.before_history > before.before_history,
            "resync {n}: {st:?}"
        );
        let resumed = seen.iter().position(|v| v.report.compared > 0).unwrap();
        assert!(resumed as u64 <= 2 * LAG, "resync {n}: {resumed}");
        assert!(
            in_history(&st) - in_history(&before) >= 40,
            "resync {n}: {before:?} {st:?}"
        );
    }
    let (predicted, server) = s.pair(0, s.pawns[0]);
    assert!(
        PawnState::matches(&predicted, &server),
        "{predicted:?} {server:?}"
    );
}

/// NETC-31, in place of NETC-28 N3's event-stream case, which the refusal at registration makes
/// unreachable: a predicted component on the snapshot stream changes once, in a state the client
/// skips. Every later state carries it again, so the first state inside the history compares it:
/// the client ends with the server's value and, once it has it, never goes back to the old one.
#[test]
fn a_change_in_a_skipped_state_arrives_with_the_next_state() {
    let mut s = Scene::held(clean, PredictionConfig::default(), curves(), [u64::MAX, 0]);
    let pawn = s.pawns[0];
    s.server_world.insert(pawn, Rank { n: 1 }).unwrap();
    s.run(20);
    let own = s.proxy(0, pawn).unwrap();
    assert_eq!(s.clients[0].world.get::<Rank>(own), Some(&Rank { n: 1 }));
    // Prediction starts; the server changes the rank on the next tick, a state the client
    // takes from before its history.
    s.clients[0].hold_until = 0;
    s.step();
    s.server_world.insert(pawn, Rank { n: 7 }).unwrap();
    let mut seen = Vec::new();
    let mut values = Vec::new();
    for _ in 0..60 {
        seen.extend(watch(&mut s, 1));
        values.push(s.clients[0].world.get::<Rank>(own).copied());
    }
    let skipped_change = seen
        .iter()
        .position(|v| v.report.before_history > 0 && v.state_tick > Some(s.tick - 61))
        .is_some();
    assert!(skipped_change, "{seen:?}");
    let first = values
        .iter()
        .position(|v| *v == Some(Rank { n: 7 }))
        .unwrap_or_else(|| panic!("{values:?}"));
    assert!(
        values[first..].iter().all(|v| *v == Some(Rank { n: 7 })),
        "{values:?}"
    );
    let newest = s.clients[0].predict.newest_tick().unwrap();
    assert_eq!(
        s.clients[0].predict.predicted_at::<Rank>(own, newest),
        Some(Rank { n: 7 })
    );
}

/// NETC-28: kept values are let go once the first state inside the history has compared them,
/// and when the entity leaves prediction while they wait.
#[test]
fn kept_values_are_released() {
    let start = |s: &mut Scene| {
        s.clients[0].hold_until = 0;
        for _ in 0..LAG {
            s.step();
            if s.clients[0].predict.kept_entities() > 0 {
                return;
            }
        }
        panic!("nothing was skipped: {:?}", s.clients[0].predict.stats());
    };
    // Released after the first compare inside the history.
    let mut s = Scene::held(clean, PredictionConfig::default(), curves(), [u64::MAX, 0]);
    start(&mut s);
    let seen = watch(&mut s, 3 * LAG);
    assert!(seen.iter().any(|v| v.report.compared > 0), "{seen:?}");
    assert_eq!(s.clients[0].predict.kept_entities(), 0);
    // Released when the entity leaves prediction before any state inside the history.
    let mut s = Scene::held(clean, PredictionConfig::default(), curves(), [u64::MAX, 0]);
    start(&mut s);
    let own = s.proxy(0, s.pawns[0]).unwrap();
    let c = &mut s.clients[0];
    c.world.remove::<Predicted>(own).unwrap();
    let _ = c.predict.reconcile(&mut c.world, &c.history);
    assert_eq!(c.predict.kept_entities(), 0);
}

/// NETC-28 N2: a server state that would overrule a predicted despawn but is from before the
/// history is skipped like any other: the overrule waits for a state inside the history, and
/// labels it.
#[test]
fn a_despawn_overrule_from_before_the_history_waits_for_the_history() {
    let mut s = Scene::new(clean, PredictionConfig::default());
    s.shots(true, false);
    // A shot is fired every FIRE_EVERY ticks and its predicted despawn is SHOT_LIFE ticks later:
    // step to the first one.
    let mut despawning: Vec<Entity> = Vec::new();
    for _ in 0..3 * FIRE_EVERY {
        s.step();
        despawning = s.clients[0]
            .world
            .query::<(Entity, &PredictedDespawn)>()
            .iter(&s.clients[0].world)
            .map(|(e, _)| e)
            .collect();
        if !despawning.is_empty() {
            break;
        }
    }
    assert!(!despawning.is_empty(), "no predicted despawn to overrule");
    // A resync now: the server states in flight for the shot, at or after its despawn tick,
    // are from before the new history.
    s.clients[0].resync_next = true;
    let before = s.clients[0].predict.stats().despawns_overruled;
    let mut overruled = false;
    for _ in 0..4 * LAG {
        s.step();
        let c = &s.clients[0];
        if c.predict.stats().despawns_overruled > before && !overruled {
            overruled = true;
            let from = c.predict.history_from().unwrap();
            // The overrule labels the state it came from; the rollback may predict the
            // despawn again, so the entity need not be `Predicted` now.
            for &e in &despawning {
                if !c.world.is_alive(e) {
                    continue;
                }
                let label = c.world.get::<ServerStateTick>(e).copied();
                assert!(
                    label.is_some_and(|l| l.tick >= from),
                    "overruled by a state from before the history at {from}: {label:?}"
                );
            }
        }
    }
    assert!(overruled, "{:?}", s.clients[0].predict.stats());
    assert!(s.clients[0].predict.stats().before_history > 0);
}

/// VER-14: the trace the determinism step compares across two builds. One networked scene, the
/// long-round-trip shot scene above (a server and two predicting clients over the loopback link
/// with a seeded conditioner and a virtual clock), run for `EUC_DETERMINISM_TRACE_TICKS` ticks
/// (`xtask determinism-net` sets it from `verify.cross_build_ticks`; 600 without). Each tick it
/// writes one line to the file `EUC_DETERMINISM_TRACE` names: the tick, a hash of the server
/// world's state, of each client world's predicted state, and of the packets each client's
/// connection carried both ways in the last two seconds, from the server's packet log (header
/// fields, acks, message counts per channel and the first plaintext bytes of each payload).
/// Without that variable it does nothing.
#[test]
#[ignore = "xtask determinism runs it in two builds and compares the traces (VER-14)"]
fn prediction_trace() {
    use std::hash::{DefaultHasher, Hash, Hasher};
    use std::io::Write;

    let Ok(path) = std::env::var("EUC_DETERMINISM_TRACE") else {
        return;
    };
    let ticks: u64 = std::env::var("EUC_DETERMINISM_TRACE_TICKS")
        .ok()
        .and_then(|t| t.parse().ok())
        .unwrap_or(600);
    // A fixed hasher: SipHash with zero keys, the same in every build.
    let hash = |bytes: &[u8]| {
        let mut h = DefaultHasher::new();
        bytes.hash(&mut h);
        h.finish()
    };
    let ring = PredictionConfig::default().ring_ticks() as u64;
    let one_way_ms = ((ring + 3 - LEAD) * TICK_US) as f32 / 1_000.0;
    let mut s = Scene::new(
        move |seed| link(seed as u64, 0.02, one_way_ms),
        PredictionConfig::default(),
    );
    s.shots(true, true);
    let mut out = std::io::BufWriter::new(std::fs::File::create(&path).unwrap());
    for _ in 0..ticks {
        s.run(1);
        let server = hash(&s.server_world.snapshot_binary().unwrap());
        let mut line = format!("{} state {server:016x}", s.tick);
        for (i, c) in s.clients.iter().enumerate() {
            let predicted = hash(&c.world.snapshot_binary().unwrap());
            let packets = s
                .conn(i)
                .and_then(|conn| {
                    s.server_endpoint
                        .packet_log(conn, euc_transport::PACKET_LOG_WINDOW_US)
                })
                .map_or(0, |log| hash(&log.to_bytes()));
            line.push_str(&format!(
                " client{i} {predicted:016x} packets{i} {packets:016x}"
            ));
        }
        writeln!(out, "{line}").unwrap();
    }
    out.flush().unwrap();
}

/// NETC-41: the server teleports pawn `i` by `dx` metres along x and bumps its stamp, in the
/// tick it is about to run.
fn teleport(s: &mut Scene, i: usize, dx: f32) {
    shove(s, i, dx);
    let tick = s.server_tick + 1;
    euc_netcode::mark_teleport_at(&mut s.server_world, s.pawns[i], tick);
}

/// NETC-41, ruling A4: the client misses three steps right after a teleport, so one reconcile
/// takes several states, the teleport's the older ones. The stamp judged is the newest state's,
/// which carries the bump: one teleport, no correction of 20 m.
#[test]
fn two_states_between_reconciles_with_the_teleport_in_the_older_one() {
    let mut s = Scene::new(clean, PredictionConfig::default());
    s.run(60);
    let before = s.clients[0].predict.stats().clone();
    let from = s.clients[0].corrections.len();
    teleport(&mut s, 0, 20.0);
    s.run(1);
    s.clients[0].frozen = 3;
    let seen = watch(&mut s, 120);
    let st = s.clients[0].predict.stats().clone();
    assert_eq!(st.teleports - before.teleports, 1, "{st:?}");
    assert_eq!(st.teleport_snaps, before.teleport_snaps, "{st:?}");
    assert_eq!(st.snaps, before.snaps, "{st:?}");
    // The reconcile that took it took more than one state since the last.
    let k = seen
        .iter()
        .position(|v| v.report.teleports > 0)
        .unwrap_or_else(|| panic!("{seen:?}"));
    assert!(k >= 3, "taken after the client's three missed steps: {k}");
    // No reconcile read the 20 m move as an error.
    let worst = s.clients[0].corrections[from..]
        .iter()
        .copied()
        .fold(0.0f32, f32::max);
    assert!(worst < 5.0, "{worst}");
    let (predicted, server) = s.pair(0, s.pawns[0]);
    assert!(
        PawnState::matches(&predicted, &server),
        "{predicted:?} {server:?}"
    );
    // The other client predicts nothing of pawn 0.
    assert_eq!(s.clients[1].predict.stats().teleports, 0);
}

/// NETC-41, ruling A4: a teleport whose state arrives older than the ring is skipped with the
/// burst a latency spike delivers; the stamp last accepted does not move with it. The first
/// state back inside the ring carries the bump and is taken as the teleport: no snap, no
/// correction of 20 m.
#[test]
fn a_skipped_too_old_teleport_is_taken_from_the_first_state_inside_the_ring() {
    let mut s = Scene::new(clean, PredictionConfig::default());
    s.run(60);
    let before = s.clients[0].predict.stats().clone();
    let from = s.clients[0].corrections.len();
    s.clients[0].endpoint.set_conditioner(&link(9, 0.0, 400.0));
    teleport(&mut s, 0, 20.0);
    s.run(2);
    s.clients[0].endpoint.set_conditioner(&clean(0));
    let seen = watch(&mut s, 360);
    let st = s.clients[0].predict.stats().clone();
    assert!(st.too_old_skipped > before.too_old_skipped, "{st:?}");
    assert_eq!(st.teleports - before.teleports, 1, "{st:?}");
    assert_eq!(st.teleport_snaps, before.teleport_snaps, "{st:?}");
    assert_eq!(st.snaps, before.snaps, "{st:?}");
    let skipped = seen
        .iter()
        .position(|v| v.report.too_old_skipped > 0)
        .unwrap_or_else(|| panic!("{seen:?}"));
    let taken = seen
        .iter()
        .position(|v| v.report.teleports > 0)
        .unwrap_or_else(|| panic!("{seen:?}"));
    assert!(taken > skipped, "skipped at {skipped}, taken at {taken}");
    let worst = s.clients[0].corrections[from..]
        .iter()
        .copied()
        .fold(0.0f32, f32::max);
    assert!(worst < 5.0, "{worst}");
    let (predicted, server) = s.pair(0, s.pawns[0]);
    assert!(
        PawnState::matches(&predicted, &server),
        "{predicted:?} {server:?}"
    );
}

/// NETC-41, ruling A6: a teleport whose state lands older than the ring (a 50 ms window, so
/// every state does) is snapped to and counted in `teleports` and in `teleport_snaps`, never in
/// `too_old` or the snaps.
#[test]
fn a_teleport_that_lands_too_old_is_counted_apart() {
    let config = PredictionConfig {
        max_rewind_ms: 50,
        ..PredictionConfig::default()
    };
    let mut s = Scene::new(clean, config);
    s.run(100);
    let before = s.clients[0].predict.stats().clone();
    assert!(before.too_old > 0, "{before:?}");
    teleport(&mut s, 0, 20.0);
    let seen = watch(&mut s, 30);
    let st = s.clients[0].predict.stats().clone();
    assert_eq!(st.teleports - before.teleports, 1, "{st:?}");
    assert_eq!(st.teleport_snaps - before.teleport_snaps, 1, "{st:?}");
    let k = seen
        .iter()
        .position(|v| v.report.teleports > 0)
        .unwrap_or_else(|| panic!("{seen:?}"));
    let r = &seen[k].report;
    assert_eq!((r.teleport_snaps, r.too_old), (1, 0), "{r:?}");
    // Every other state of the run snapped as too old, counted as before.
    let others: u64 = seen.iter().map(|v| u64::from(v.report.too_old)).sum();
    assert_eq!(st.too_old - before.too_old, others, "{st:?}");
    assert_eq!(st.snaps - before.snaps, others, "{st:?}");
}

/// NETC-41 review C1 (ruling A4): the client world's `NetTeleport` differs from the stamp the
/// compared state carried. For 30 steps a stamp no state carried is written into the world after
/// each receive, before the reconcile: the states compared then carry the unchanged stamp and
/// count no teleport. Then the server teleports the pawn while the world still holds that
/// stamp: the state carrying the bump counts one teleport and no correction. Reading the world's
/// stamp instead fails both halves.
#[test]
fn the_stamp_judged_is_the_states_not_the_worlds() {
    let mut s = Scene::new(clean, PredictionConfig::default());
    s.run(60);
    let before = s.clients[0].predict.stats().clone();
    let foreign = euc_netcode::NetTeleport {
        seq: 200,
        tick: 4321,
    };
    s.clients[0].world_stamp = Some(foreign);
    s.run(30);
    let st = s.clients[0].predict.stats().clone();
    assert_eq!(st.teleports, before.teleports, "{st:?}");
    assert!(in_history(&st) > in_history(&before), "{st:?}");
    // The teleport, with the world still holding the foreign stamp.
    let from = s.clients[0].corrections.len();
    teleport(&mut s, 0, 20.0);
    s.run(60);
    let st = s.clients[0].predict.stats().clone();
    assert_eq!(st.teleports - before.teleports, 1, "{st:?}");
    let worst = s.clients[0].corrections[from..]
        .iter()
        .copied()
        .fold(0.0f32, f32::max);
    assert!(worst < 5.0, "{worst}");
    s.clients[0].world_stamp = None;
}
