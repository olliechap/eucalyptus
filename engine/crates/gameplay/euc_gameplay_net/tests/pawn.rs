//! GAME-13: a networked pawn. One server and one or two clients, each its own `App` with the
//! transport, replication and netcode plugins, stepped frame by frame over the loopback link, as
//! NETC-13's plugin tests run them. Every world has gameplay and the standard traversal course;
//! the server's pawns are gameplay pawns made networked, and each client predicts its own.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use euc_ecs::{Entity, Event, With, Without, World, WorldDesc};
use euc_gameplay::camera::{CameraRig, Shake};
use euc_gameplay::harness::{standard_course, Course, FACE_PLUS_X};
use euc_gameplay::{
    spawn_player, CharacterMovement, ControllerKind, ExternalStep, GameplayPlugin, IntentBindings,
    MovementMode, MovementParams, PlayerId, RespawnRules, ShakeAt, ShakeTriggers,
};
use euc_gameplay_net::{
    make_networked, GameplayNetPlugin, NetAimStance, NetIntent, NetMode, NetPawn, NetPawnMotion,
    NetPawnRig, NetSide,
};
use euc_input::{ActionId, ActionMap, InputAction, InputFrame, InputFrameAssembler};
use euc_kernel::{App, AppDesc, AppMode, FramePhase};
use euc_netcode::{
    netcode_channels, InputRequest, NetcodeClient, NetcodeClientPlugin, NetcodeConfig,
    NetcodeServerPlugin, Predicted, PredictedComponent, Prediction, PredictionContext,
};
use euc_physics::{PhysicsPlugin, PhysicsWorldDesc, StepMode};
use euc_replication::{
    replication_channels, NetClassDesc, NetRole, Owner, ReplicationHost, ReplicationPlugin,
    ReplicationRegistry,
};
use euc_transport::{
    ChannelLayout, ClientId, ConnectToken, ConnectionId, Endpoint, EndpointDesc, JitterModel, Key,
    LinkModel, LoopbackNet, LossModel, NetClock, NetConditioner, NetInstant, TokenMinter,
    TokenParams, TransportEvents, TransportPlugin, USER_DATA_BYTES,
};

const PROTOCOL: u64 = 0x4555_435f_4741_4d45;
const START: NetInstant = NetInstant::from_secs(1_000);
const SERVER_PORT: u16 = 42_000;
const HZ: u32 = 60;
const DT: f64 = 1.0 / 60.0;
/// The scripted course, in ticks after the script starts.
const SCRIPT: u64 = 600;

fn actions() -> ActionMap {
    ActionMap::new(&[
        InputAction::button("move_forward"),
        InputAction::button("move_back"),
        InputAction::button("move_left"),
        InputAction::button("move_right"),
        InputAction::button("jump"),
        InputAction::button("crouch"),
        InputAction::button("sprint"),
        InputAction::button("aim"),
    ])
}

fn intent() -> NetIntent {
    NetIntent {
        layout: InputFrameAssembler::from_map(&actions(), 8).unwrap(),
        bindings: IntentBindings::default(),
    }
}

/// The buttons held at script tick `t`: sprint, jump, crouch and crouch-walk, then walk to the
/// ladder, climb it and mantle onto the platform, jump on top, aim, step back and stand still.
fn held(t: u64) -> &'static [&'static str] {
    match t {
        0..20 => &["move_forward", "sprint"],
        20..26 => &["jump"],
        26..70 => &[],
        70..100 => &["crouch"],
        100..130 => &["move_forward", "crouch"],
        130..400 => &["move_forward"],
        400..406 => &["move_forward", "jump"],
        406..450 => &["aim"],
        450..470 => &["move_back"],
        _ => &[],
    }
}

fn plugin(side: NetSide) -> GameplayNetPlugin {
    GameplayNetPlugin::new(side, intent(), MovementParams::default())
}

/// Each side's mirrors after every tick it simulated (a re-simulated tick keeps its last).
type Record = Arc<Mutex<BTreeMap<u64, Vec<(NetPawn, Option<NetPawnMotion>, NetAimStance)>>>>;

fn prediction(side: NetSide, record: &Record) -> Prediction {
    let mut p = Prediction::new();
    plugin(side).register(&mut p);
    let record = Arc::clone(record);
    p.add_system(
        "test.record",
        move |world: &mut World, cx: &PredictionContext<'_>| {
            let mut pawns: Vec<Entity> = world
                .query_filtered::<Entity, (With<Predicted>, With<NetPawn>)>()
                .iter(world)
                .collect();
            pawns.sort_unstable_by_key(|e| e.to_bits());
            let rows = pawns
                .into_iter()
                .filter_map(|e| {
                    Some((
                        *world.get::<NetPawn>(e)?,
                        world.get::<NetPawnMotion>(e).copied(),
                        *world.get::<NetAimStance>(e)?,
                    ))
                })
                .collect();
            record.lock().unwrap().insert(cx.tick, rows);
        },
    );
    p
}

fn physics_desc() -> PhysicsWorldDesc {
    PhysicsWorldDesc {
        deterministic: true,
        tick_hz: HZ,
        ..PhysicsWorldDesc::default()
    }
}

/// A world with physics, gameplay and the standard course.
fn game_world(step: Option<StepMode>) -> (World, Course) {
    let mut world = World::new(WorldDesc::default());
    let mut physics = PhysicsPlugin::new(physics_desc());
    if let Some(mode) = step {
        physics = physics.with_step_mode(mode);
    }
    physics.install(&mut world).unwrap();
    let params = MovementParams::default();
    let (builder, course) = standard_course(&params);
    GameplayPlugin {
        respawn: RespawnRules {
            kill_height: course.kill_height,
        },
    }
    .install(&mut world)
    .unwrap();
    builder.spawn(&mut world);
    (world, course)
}

fn registry(world: &mut World) -> Arc<ReplicationRegistry> {
    let mut b = ReplicationRegistry::builder();
    GameplayNetPlugin::register_replication(&mut b).unwrap();
    b.register_class(NetClassDesc::new("pawn", 150.0)).unwrap();
    Arc::new(b.finish(world).unwrap())
}

fn layout() -> ChannelLayout {
    let schema = intent().layout.schema().clone();
    replication_channels(netcode_channels(ChannelLayout::builder(), &schema))
        .build()
        .unwrap()
}

fn server_key() -> Key {
    Key::derive("euc gameplay net tests", b"server")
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

/// A link of `latency_ms` each way with `loss`.
fn link(seed: u64, latency_ms: f32, loss: f32) -> NetConditioner {
    NetConditioner::symmetric(
        LinkModel {
            latency_ms,
            jitter: JitterModel::Normal { sigma_ms: 2.0 },
            loss: LossModel::Random { p: loss },
            ..LinkModel::default()
        },
        seed,
    )
}

fn app() -> App {
    App::new(AppDesc {
        mode: AppMode::Test,
        tick_rate: HZ,
        ..AppDesc::default()
    })
    .unwrap()
}

fn run_schedule(app: &mut App, world: &Arc<Mutex<World>>) {
    let world = Arc::clone(world);
    app.frame_loop_mut()
        .add_phase_callback(FramePhase::Tick, 0, "game.schedule", move |_| {
            world.lock().unwrap().run_schedule();
        });
}

/// The predicted tick each client's script starts at; `None` holds still.
type ScriptStart = Arc<Mutex<Option<u64>>>;

/// Shakes the client's camera when sent.
#[derive(Clone, Copy, Debug)]
struct Boom;

impl Event for Boom {}

struct Client {
    app: App,
    _endpoint: Arc<Mutex<Endpoint>>,
    world: Arc<Mutex<World>>,
    netcode: NetcodeClient,
    start: ScriptStart,
    record: Record,
}

struct Scene {
    _net: LoopbackNet,
    server: App,
    server_world: Arc<Mutex<World>>,
    server_endpoint: Arc<Mutex<Endpoint>>,
    server_record: Record,
    clients: Vec<Client>,
    pawns: Vec<Entity>,
}

struct Link {
    latency_ms: f32,
    loss: f32,
}

const CLEAN: Link = Link {
    latency_ms: 30.0,
    loss: 0.0,
};

impl Scene {
    fn new(clients: usize, link_model: Link, shake: bool) -> Self {
        let net = LoopbackNet::new();
        // Server.
        let mut desc = EndpointDesc::server(PROTOCOL, layout(), server_key());
        desc.crypto.cookie_key = Some(Key::derive("cookie", b"fixed"));
        desc.server_info = 60;
        let endpoint = Arc::new(Mutex::new(
            Endpoint::loopback(desc, &net, addr(SERVER_PORT)).unwrap(),
        ));
        let events = Arc::new(Mutex::new(TransportEvents::default()));
        let (mut world, course) = game_world(None);
        plugin(NetSide::Server).install(&mut world);
        let reg = registry(&mut world);
        let class = reg.class("pawn").unwrap();
        let mut pawns = Vec::new();
        for i in 0..clients {
            // Lane C, the ladder, for the first pawn; the others a lane over.
            let feet = course
                .ladder
                .offset(euc_math::Vec3::new(0.0, 0.0, 6.0 * i as f32));
            let (_, pawn) = spawn_player(
                &mut world,
                PlayerId(i as u64 + 1),
                ControllerKind::Bot,
                MovementParams::default(),
                feet,
                FACE_PLUS_X,
            )
            .unwrap();
            make_networked(&mut world, pawn, class).unwrap();
            pawns.push(pawn);
        }
        let server_world = Arc::new(Mutex::new(world));
        let mut server = app();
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
        let replication = ReplicationPlugin::new(NetRole::DedicatedServer, host).unwrap();
        server.add_plugin(&replication).unwrap();
        let server_record = Record::default();
        let netcode = NetcodeServerPlugin::new(
            &replication,
            prediction(NetSide::Server, &server_record),
            intent().layout.schema().clone(),
            transport.poll_time(),
            NetcodeConfig::default(),
        )
        .unwrap();
        netcode.install(&mut server).unwrap();
        run_schedule(&mut server, &server_world);

        // Clients.
        let mut out = Vec::new();
        for i in 0..clients {
            let id = i as u64 + 1;
            let mut desc = EndpointDesc::client(PROTOCOL, layout());
            desc.conditioner = Some(link(i as u64 + 11, link_model.latency_ms, link_model.loss));
            let mut endpoint = Endpoint::loopback(desc, &net, addr(43_000 + i as u16)).unwrap();
            endpoint.connect(START, token_for(id)).unwrap();
            let endpoint = Arc::new(Mutex::new(endpoint));
            let events = Arc::new(Mutex::new(TransportEvents::default()));
            let (mut world, _) = game_world(Some(StepMode::External));
            plugin(NetSide::Client).install(&mut world);
            if shake {
                let mut triggers = ShakeTriggers::default();
                triggers.on::<Boom>(|_| {
                    Some(ShakeAt {
                        target: None,
                        shake: Shake {
                            rotation_deg: 4.0,
                            translation_m: 0.1,
                            seed: 3,
                            ..Shake::default()
                        },
                    })
                });
                world.insert_resource(triggers);
            }
            let reg = registry(&mut world);
            let world = Arc::new(Mutex::new(world));
            let mut app = app();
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
            let start = ScriptStart::default();
            let script = Arc::clone(&start);
            let layout = intent().layout;
            let source = move |req: &InputRequest, out: &mut InputFrame| {
                out.view.yaw = FACE_PLUS_X;
                if let Some(t0) = *script.lock().unwrap()
                    && req.predicted_tick >= t0
                {
                    for name in held(req.predicted_tick - t0) {
                        let b = layout.button_of(ActionId::from_name(name)).unwrap();
                        out.set_button(b, true);
                    }
                }
                true
            };
            let record = Record::default();
            let netcode = NetcodeClientPlugin::new(
                &replication,
                prediction(NetSide::Client, &record),
                intent().layout.schema().clone(),
                source,
                NetcodeConfig::default(),
            )
            .unwrap();
            netcode.install(&mut app).unwrap();
            run_schedule(&mut app, &world);
            out.push(Client {
                app,
                _endpoint: endpoint,
                world,
                netcode: netcode.handle(),
                start,
                record,
            });
        }
        Self {
            _net: net,
            server,
            server_world,
            server_endpoint: endpoint,
            server_record,
            clients: out,
            pawns,
        }
    }

    fn frame(&mut self) {
        self.server.step_frames(1, DT);
        for c in &mut self.clients {
            c.app.step_frames(1, DT);
        }
    }

    fn frames(&mut self, n: u64) {
        for _ in 0..n {
            self.frame();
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

    fn synced(&self) -> bool {
        self.clients
            .iter()
            .all(|c| c.netcode.clock_sync().is_some_and(|s| s.is_synced()))
    }

    /// Connects every client, gives each its pawn and waits until each predicts it.
    fn connect_and_own(&mut self) {
        for _ in 0..400 {
            if (0..self.clients.len()).all(|i| self.conn(i).is_some()) && self.synced() {
                break;
            }
            self.frames(1);
        }
        assert!(
            self.synced(),
            "the clients did not connect: {:?} {:?} {:?} server {:?}",
            (0..self.clients.len())
                .map(|i| self.conn(i))
                .collect::<Vec<_>>(),
            self.clients
                .iter()
                .map(|c| c.netcode.clock_sync().map(|s| (s.is_synced(), s.lead_ms())))
                .collect::<Vec<_>>(),
            self.clients
                .iter()
                .map(|c| c
                    ._endpoint
                    .lock()
                    .unwrap()
                    .connections()
                    .map(|c| c.state())
                    .collect::<Vec<_>>())
                .collect::<Vec<_>>(),
            self.server_endpoint
                .lock()
                .unwrap()
                .connections()
                .map(|c| c.state())
                .collect::<Vec<_>>(),
        );
        let conns: Vec<ConnectionId> = (0..self.clients.len())
            .map(|i| self.conn(i).unwrap())
            .collect();
        {
            let mut w = self.server_world.lock().unwrap();
            for (i, conn) in conns.into_iter().enumerate() {
                w.insert(self.pawns[i], Owner(conn)).unwrap();
            }
        }
        for _ in 0..200 {
            if (0..self.clients.len()).all(|i| self.own_pawn(i).is_some()) {
                break;
            }
            self.frames(1);
        }
        for i in 0..self.clients.len() {
            assert!(
                self.own_pawn(i).is_some(),
                "client {i} does not predict its pawn"
            );
        }
        // Let clock sync settle the lead, then start every script a little ahead of the newest
        // predicted tick.
        self.frames(180);
        for c in &self.clients {
            let now = c.netcode.newest_tick().unwrap();
            *c.start.lock().unwrap() = Some(now + 5);
        }
    }

    /// Client `i`'s predicted pawn.
    fn own_pawn(&self, i: usize) -> Option<Entity> {
        let mut w = self.clients[i].world.lock().unwrap();
        w.query_filtered::<Entity, (With<Predicted>, With<NetPawn>)>()
            .iter(&w)
            .next()
    }

    fn rollbacks(&self, i: usize) -> u64 {
        self.clients[i]
            .netcode
            .inspect(|p, _, _| p.stats().rollbacks)
            .unwrap()
    }

    /// The ticks both client `i` and the server simulated, with each side's mirrors of the
    /// client's pawn.
    fn shared_ticks(&self, i: usize) -> Vec<(u64, PawnRow, PawnRow)> {
        let client = self.clients[i].record.lock().unwrap();
        let server = self.server_record.lock().unwrap();
        client
            .iter()
            .filter_map(|(tick, rows)| {
                let c = *rows.first()?;
                let s = *server.get(tick)?.get(i)?;
                Some((*tick, c, s))
            })
            .collect()
    }
}

type PawnRow = (NetPawn, Option<NetPawnMotion>, NetAimStance);

/// Runs the script and the idle after it.
fn run_script(scene: &mut Scene) {
    scene.connect_and_own();
    scene.frames(SCRIPT + 60);
}

#[test]
fn pawn_prediction_is_consistent() {
    let mut scene = Scene::new(1, CLEAN, false);
    run_script(&mut scene);
    // The pawn went up the ladder and onto the platform: the script exercised the course.
    let top = scene
        .server_record
        .lock()
        .unwrap()
        .values()
        .filter_map(|rows| rows.first())
        .map(|r| r.0.y)
        .fold(f32::MIN, f32::max);
    assert!(top > 2.9, "the pawn reached the platform: top {top}");
    let modes: Vec<NetMode> = scene
        .server_record
        .lock()
        .unwrap()
        .values()
        .filter_map(|rows| rows.first())
        .map(|r| r.0.mode)
        .collect();
    for mode in [
        NetMode::Sprinting,
        NetMode::Falling,
        NetMode::Crouching,
        NetMode::Ladder,
        NetMode::Mantling,
        NetMode::Walking,
    ] {
        assert!(
            modes.contains(&mode),
            "the script never reached {mode:?}: {modes:?}"
        );
    }
    assert!(
        scene
            .server_record
            .lock()
            .unwrap()
            .values()
            .filter_map(|rows| rows.first())
            .any(|r| r.0.crouched),
        "the pawn crouched"
    );
    assert_eq!(scene.rollbacks(0), 0, "a clean link mispredicts nothing");
    let shared = scene.shared_ticks(0);
    assert!(
        shared.len() as u64 >= SCRIPT,
        "{} shared ticks",
        shared.len()
    );
    for (tick, (cp, cm, ca), (sp, sm, sa)) in shared {
        assert!(NetPawn::matches(&cp, &sp), "tick {tick}: {cp:?} {sp:?}");
        assert_eq!(cm, sm, "tick {tick}");
        assert!(NetAimStance::matches(&ca, &sa), "tick {tick}");
    }
}

#[test]
fn a_lossy_link_converges_once_input_stops() {
    let mut scene = Scene::new(
        1,
        Link {
            latency_ms: 50.0,
            loss: 0.05,
        },
        false,
    );
    run_script(&mut scene);
    let shared = scene.shared_ticks(0);
    let last: Vec<_> = shared.iter().rev().take(20).collect();
    assert_eq!(last.len(), 20);
    for (tick, (cp, cm, ca), (sp, sm, sa)) in last {
        assert!(NetPawn::matches(cp, sp), "tick {tick}: {cp:?} {sp:?}");
        assert_eq!(cm, sm, "tick {tick}");
        assert!(NetAimStance::matches(ca, sa), "tick {tick}");
    }
}

#[test]
fn a_server_push_corrects_the_pawn() {
    let mut scene = Scene::new(1, CLEAN, false);
    scene.connect_and_own();
    scene.frames(20);
    assert_eq!(scene.rollbacks(0), 0);
    // The server shoves the pawn sideways, as a hit or an explosion would.
    {
        let mut w = scene.server_world.lock().unwrap();
        let mut p = *w.get::<NetPawn>(scene.pawns[0]).unwrap();
        p.z += 0.5;
        w.insert(scene.pawns[0], p).unwrap();
    }
    scene.frames(SCRIPT);
    assert!(scene.rollbacks(0) >= 1, "the push mispredicted");
    let shared = scene.shared_ticks(0);
    for (tick, (cp, cm, _), (sp, sm, _)) in shared.iter().rev().take(60) {
        assert!(NetPawn::matches(cp, sp), "tick {tick}: {cp:?} {sp:?}");
        assert_eq!(cm, sm, "tick {tick}");
    }
}

#[test]
fn shake_never_reaches_predicted_state() {
    let run = |shake: bool| {
        let mut scene = Scene::new(1, CLEAN, shake);
        scene.connect_and_own();
        // A camera on the client's pawn.
        let pawn = scene.own_pawn(0).unwrap();
        {
            let mut w = scene.clients[0].world.lock().unwrap();
            let cam = w.spawn();
            w.insert(
                cam,
                CameraRig {
                    target: Some(pawn),
                    ..CameraRig::default()
                },
            )
            .unwrap();
        }
        for f in 0..SCRIPT {
            if shake && f % 15 == 0 {
                scene.clients[0].world.lock().unwrap().send_event(Boom);
            }
            scene.frame();
        }
        if shake {
            let w = scene.clients[0].world.lock().unwrap();
            let rig = w.get::<CameraRig>(cam_of(&w)).unwrap();
            assert!(!rig.shakes.is_empty(), "the camera shook");
        }
        scene.clients[0].record.lock().unwrap().clone()
    };
    let plain = run(false);
    let shaken = run(true);
    assert!(plain.len() as u64 >= SCRIPT / 2);
    assert_eq!(plain.len(), shaken.len());
    for ((ta, a), (tb, b)) in plain.iter().zip(shaken.iter()) {
        assert_eq!(ta, tb);
        // Bit for bit: shake is cosmetic.
        assert_eq!(a, b, "tick {ta}");
    }
}

#[test]
fn remote_pawn_sees_no_owner_only_state() {
    let mut scene = Scene::new(2, CLEAN, false);
    run_script(&mut scene);
    let mut w = scene.clients[1].world.lock().unwrap();
    let all: Vec<Entity> = w
        .query_filtered::<Entity, With<NetPawn>>()
        .iter(&w)
        .collect();
    assert_eq!(all.len(), 2, "both pawns replicated");
    let remote: Vec<Entity> = all
        .iter()
        .copied()
        .filter(|e| w.get::<Predicted>(*e).is_none())
        .collect();
    let own: Vec<Entity> = all
        .iter()
        .copied()
        .filter(|e| w.get::<Predicted>(*e).is_some())
        .collect();
    assert_eq!((remote.len(), own.len()), (1, 1));
    let r = remote[0];
    assert!(w.get::<NetAimStance>(r).is_some());
    assert!(w.get::<NetPawnRig>(r).is_some());
    assert!(
        w.get::<NetPawnMotion>(r).is_none(),
        "owner-only state reached another client"
    );
    assert!(w.get::<NetPawnMotion>(own[0]).is_some());
    // At rest after the script, the proxy stands where the server's pawn does.
    let at = w.get::<euc_physics::WorldTransform>(r).unwrap().position;
    let net = *w.get::<NetPawn>(r).unwrap();
    assert_eq!(at, net.feet());
}

/// Lifts the server's pawn `i` three metres off the ground, falling.
fn lift(scene: &Scene, i: usize) -> f64 {
    let mut w = scene.server_world.lock().unwrap();
    let e = scene.pawns[i];
    let mut t = *w.get::<euc_physics::WorldTransform>(e).unwrap();
    let ground = t.position.0.y;
    t.position.0.y += 3.0;
    w.insert(e, t).unwrap();
    let mut m = w.get::<CharacterMovement>(e).unwrap().clone();
    m.grounded = false;
    m.mode = MovementMode::Falling;
    w.insert(e, m).unwrap();
    ground
}

fn server_pawn(scene: &Scene, i: usize) -> (NetPawn, bool) {
    let w = scene.server_world.lock().unwrap();
    let e = scene.pawns[i];
    (
        *w.get::<NetPawn>(e).unwrap(),
        w.get::<ExternalStep>(e).is_some(),
    )
}

#[test]
fn a_pawn_with_no_owner_is_stepped_by_gameplay() {
    let mut scene = Scene::new(1, CLEAN, false);
    // Before anyone owns it, gameplay steps it: it falls, and its mirror follows.
    let (_, external) = server_pawn(&scene, 0);
    assert!(!external, "an unowned pawn is left to prediction");
    let ground = lift(&scene, 0);
    scene.frames(90);
    let (pawn, _) = server_pawn(&scene, 0);
    assert!(
        (f64::from(pawn.y) - ground).abs() < 0.05 && pawn.grounded,
        "the unowned pawn did not fall: {pawn:?}, ground {ground}"
    );
    // Owned, prediction steps it.
    scene.connect_and_own();
    assert!(
        server_pawn(&scene, 0).1,
        "an owned pawn is stepped by prediction"
    );
    // Its owner gone, gameplay steps it again: it falls, and the client follows it.
    {
        let mut w = scene.server_world.lock().unwrap();
        w.remove::<Owner>(scene.pawns[0]).unwrap();
    }
    scene.frames(2);
    assert!(
        !server_pawn(&scene, 0).1,
        "a pawn that lost its owner stays external"
    );
    let ground = lift(&scene, 0);
    scene.frames(90);
    let (pawn, _) = server_pawn(&scene, 0);
    assert!(
        (f64::from(pawn.y) - ground).abs() < 0.05 && pawn.grounded,
        "the pawn froze when its owner left: {pawn:?}, ground {ground}"
    );
    let mut w = scene.clients[0].world.lock().unwrap();
    let seen: Vec<NetPawn> = w
        .query_filtered::<&NetPawn, Without<Predicted>>()
        .iter(&w)
        .copied()
        .collect();
    assert_eq!(seen, vec![pawn], "the client follows the unowned pawn");
}

#[test]
fn the_gameplay_crates_stay_net_free() {
    for krate in [
        "euc_gameplay",
        "euc_gameplay_weapons",
        "euc_gameplay_camera",
    ] {
        let path = format!("{}/../{krate}/Cargo.toml", env!("CARGO_MANIFEST_DIR"));
        let toml = std::fs::read_to_string(&path).unwrap();
        for net in [
            "euc_netcode",
            "euc_replication",
            "euc_transport",
            "euc_gameplay_net",
        ] {
            assert!(!toml.contains(net), "{krate} depends on {net}");
        }
    }
}

/// The one camera rig in a client's world.
fn cam_of(world: &World) -> Entity {
    #[allow(deprecated)]
    world.entities_with::<CameraRig>()[0]
}
