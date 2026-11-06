//! NETC-03: client prediction and reconciliation, with the server running the same systems.
//!
//! One server and two clients in one process over the loopback link. Each client owns a pawn:
//! a dynamic body with no gravity that a prediction system drives from the owner's input, with
//! a second system reading the body back into the replicated `PawnState`. The server runs the
//! same two systems around its own physics step. Input reaches the server through a test queue
//! with a chosen delay, so a late frame (the server repeats the last one it had) is what makes a
//! misprediction. A third entity, the vehicle, has no body and changes owner on a schedule.

use std::collections::BTreeMap;
use std::sync::Arc;

use euc_ecs::{Component, Entity, With, World, WorldDesc};
use euc_input::{InputFrame, InputSchema};
use euc_math::{DVec3, Quat, Vec3, WorldPos};
use euc_netcode::{
    send_timing_report, take_timing_report, HostOwned, InputHistory, Predicted, PredictedComponent,
    PredictedStep, Prediction, PredictionClient, PredictionConfig, PredictionContext,
    PredictionServer, ServerTimingReport, VisualError,
};
use euc_physics::{BodyDesc, BodyHandle, PhysicsWorld, PhysicsWorldDesc};
use euc_reflect::Reflect;
use euc_replication::{
    replication_channels, NetClassDesc, NetReplicate, Owner, Replicated, ReplicationChannels,
    ReplicationClient, ReplicationCommandsExt, ReplicationRegistry, ReplicationServer,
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
const POS_STEP: f32 = 0.001;
const VEL_STEP: f32 = 0.01;

#[derive(Reflect, NetCodec, Replicated, Clone, Copy, Debug, PartialEq)]
#[replicated(stream = snapshot, condition = All)]
struct PawnState {
    #[net(range = -512.0..=512.0, precision = 0.001)]
    x: f32,
    #[net(range = -512.0..=512.0, precision = 0.001)]
    z: f32,
    #[net(range = -64.0..=64.0, precision = 0.01)]
    vx: f32,
    #[net(range = -64.0..=64.0, precision = 0.01)]
    vz: f32,
}
impl Component for PawnState {}

impl PredictedComponent for PawnState {
    /// Within two codec steps: server state arrives quantised and prediction runs at full
    /// precision, so a correct prediction is up to half a step off, and after a correction the
    /// client carries the server's quantisation error too.
    fn matches(p: &Self, s: &Self) -> bool {
        (p.x - s.x).abs() <= 2.0 * POS_STEP
            && (p.z - s.z).abs() <= 2.0 * POS_STEP
            && (p.vx - s.vx).abs() <= 2.0 * VEL_STEP
            && (p.vz - s.vz).abs() <= 2.0 * VEL_STEP
    }

    fn visual_error(old: &Self, new: &Self) -> Option<VisualError> {
        Some(VisualError {
            translation: Vec3::new(new.x - old.x, 0.0, new.z - old.z),
        })
    }

    fn body_pose(&self) -> Option<euc_netcode::BodyPose> {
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

/// Client `c`'s input for `tick`: a different curve per client, quantised as the wire carries it.
fn script(c: usize, tick: u64, schema: &InputSchema) -> InputFrame {
    let mut f = InputFrame::new(tick, 2);
    let t = tick as f32 * (0.04 + 0.013 * c as f32);
    f.axes[0] = t.sin();
    f.axes[1] = (t * 0.7 + c as f32).cos();
    f.quantized(schema)
}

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
    p
}

fn physics() -> PhysicsWorld {
    PhysicsWorld::new(PhysicsWorldDesc {
        deterministic: true,
        ..PhysicsWorldDesc::default()
    })
    .unwrap()
}

fn add_body(world: &mut World, e: Entity) {
    let s = *world.get::<PawnState>(e).unwrap();
    let physics = world.resource_mut::<PhysicsWorld>().unwrap();
    physics
        .create_body(&BodyDesc {
            gravity_scale: 0.0,
            angular_damping: 0.0,
            can_sleep: false,
            entity: Some(e),
            ..BodyDesc::dynamic(WorldPos(DVec3::new(f64::from(s.x), 0.0, f64::from(s.z))))
        })
        .unwrap();
}

fn registry(world: &mut World) -> Arc<ReplicationRegistry> {
    let mut b = ReplicationRegistry::builder();
    b.register::<PawnState>().unwrap();
    b.register_class(NetClassDesc::new("pawn", 150.0)).unwrap();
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
        let net = LoopbackNet::new();
        let mut desc = EndpointDesc::server(PROTOCOL, layout(), server_key());
        desc.crypto.cookie_key = Some(Key::derive("cookie", b"fixed"));
        desc.server_info = 60;
        let server_endpoint = Endpoint::loopback(desc, &net, addr(SERVER_PORT)).unwrap();
        let mut server_world = World::new(WorldDesc::default());
        let reg = registry(&mut server_world);
        server_world.insert_resource(physics());
        let channels = ReplicationChannels::from_layout(server_endpoint.layout()).unwrap();
        let server = ReplicationServer::new(Arc::clone(&reg), channels);
        let mut clients = Vec::new();
        for i in 0..2 {
            let id = i as u64 + 1;
            let mut desc = EndpointDesc::client(PROTOCOL, layout());
            desc.conditioner = Some(conditioner(i));
            let mut endpoint = Endpoint::loopback(desc, &net, addr(41_000 + i as u16)).unwrap();
            endpoint.connect(START, token_for(id)).unwrap();
            let mut world = World::new(WorldDesc::default());
            let reg = registry(&mut world);
            world.insert_resource(physics());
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
            c.endpoint.flush(now).unwrap();
        }
        // Server.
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
                .position(|(at, c, f)| *c == i && f.tick == tick && *at <= tick);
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
        // Clients.
        let vehicle_net = self.server.net_entity(self.vehicle);
        for (i, c) in self.clients.iter_mut().enumerate() {
            c.endpoint.poll(now, &mut c.events).unwrap();
            c.core
                .receive(&mut c.world, &mut c.endpoint, &c.events)
                .unwrap();
            c.predict.reconcile(&mut c.world, &c.history);
            // A predicted pawn gets its body the tick after it is first predicted.
            for e in predicted(&mut c.world) {
                let is_vehicle = c.core.map().net(e) == vehicle_net;
                if body(&c.world, e).is_none() && !is_vehicle {
                    add_body(&mut c.world, e);
                }
            }
            let p = tick + LEAD;
            let frame = script(i, p, &self.schema);
            c.history.push(frame.clone()).unwrap();
            let at = tick + 2 + (self.input_delay)(p);
            self.queue.push((at, i, frame.clone()));
            c.predict.predict(&mut c.world, &c.core, p, Some(&frame));
            let vehicle = vehicle_net.and_then(|n| c.core.map().entity(n));
            let on = vehicle.is_some_and(|v| c.world.get::<Predicted>(v).is_some());
            c.vehicle_log.push((p, on));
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
                .predicted_at::<PawnState>(proxy, self.tick)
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
        assert!(body(w, other).is_none());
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
        tick_hz: 60,
        max_rewind_ms: 50,
    };
    let mut s = Scene::new(clean, config);
    s.run(100);
    let st = s.clients[0].predict.stats();
    assert!(st.too_old > 0, "{st:?}");
    assert_eq!(st.rollbacks, 0, "{st:?}");
}

#[test]
fn ring_matches_the_rewind_window() {
    assert_eq!(PredictionConfig::default().ring_ticks(), 16);
    let c = PredictionConfig {
        tick_hz: 60,
        max_rewind_ms: 100,
    };
    assert_eq!(c.ring_ticks(), 7);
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
    let (mut s, from) = resim_scene();
    let c = &mut s.clients[0];
    euc_verify_harness::bench::measure("euc_netcode::bench_resim_window", || {
        std::hint::black_box(c.predict.resimulate(&mut c.world, &c.history, from));
    });
}
