//! The scene GAME-13's, GAME-38's and GAME-39's tests share, and NETC-19's hit-registration
//! scenarios run (only with the `tools` feature): one server and its clients, each its own `App`
//! with the transport, replication and netcode plugins, stepped frame by frame over a loopback
//! network of their own, as NETC-13's plugin tests run them. Every world has gameplay and the
//! standard traversal course; the server's pawns are gameplay pawns made networked, and each
//! client predicts its own. The keys and tokens here are fixed test values derived from strings,
//! for the loopback link only.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use euc_ecs::{Entity, Event, With, World, WorldDesc};
use euc_gameplay::camera::Shake;
use euc_gameplay::harness::{standard_course, Course, FACE_PLUS_X};
use euc_gameplay::{
    spawn_player, ControllerKind, GameplayPlugin, IntentBindings, MovementParams, PlayerId,
    RespawnRules, ShakeAt, ShakeTriggers,
};
use euc_gameplay_net::{
    make_networked, GameplayNetPlugin, NetAimStance, NetIntent, NetLoadout, NetPawn, NetPawnMotion,
    NetProjectile, NetProjectileSpec, NetSide, NetWeapon, NetWeaponBinding, NetWeaponOf,
};
use euc_input::{ActionId, ActionMap, InputAction, InputFrame, InputFrameAssembler};
use euc_kernel::{App, AppDesc, AppMode, FramePhase};
use euc_netcode::{
    netcode_channels, InputRequest, NetcodeClient, NetcodeClientPlugin, NetcodeConfig,
    NetcodeServerPlugin, Predicted, PredictedSpawn, Prediction, PredictionContext, SpawnKey,
};
use euc_physics::{PhysicsPlugin, PhysicsWorldDesc, StepMode, TickInterpolationPlugin};
use euc_replication::{
    replication_channels, ComponentNetId, NetClassDesc, NetRole, Owner, RegisteredComponent,
    Replicated, ReplicationHost, ReplicationPlugin, ReplicationRegistry, ReplicationSink,
    SinkRemoval, SinkValue,
};
use euc_transport::{
    ChannelLayout, ChannelLayoutBuilder, ClientId, ConnectToken, ConnectionId, Endpoint,
    EndpointDesc, JitterModel, Key, LinkModel, LoopbackNet, LossModel, NetClock, NetConditioner,
    NetInstant, TokenMinter, TokenParams, TransportEvents, TransportPlugin, USER_DATA_BYTES,
};

pub const PROTOCOL: u64 = 0x4555_435f_4741_4d45;
pub const START: NetInstant = NetInstant::from_secs(1_000);
pub const SERVER_PORT: u16 = 42_000;
pub const HZ: u32 = 60;
pub const DT: f64 = 1.0 / 60.0;
/// The scripted course, in ticks after the script starts.
pub const SCRIPT: u64 = 600;

pub fn actions() -> ActionMap {
    ActionMap::new(&[
        InputAction::button("move_forward"),
        InputAction::button("move_back"),
        InputAction::button("move_left"),
        InputAction::button("move_right"),
        InputAction::button("jump"),
        InputAction::button("crouch"),
        InputAction::button("sprint"),
        InputAction::button("aim"),
        InputAction::button("fire"),
        InputAction::button("reload"),
        InputAction::button("slot_0"),
        InputAction::button("slot_1"),
        InputAction::button("slot_2"),
    ])
}

pub fn intent() -> NetIntent {
    NetIntent {
        layout: InputFrameAssembler::from_map(&actions(), 8).unwrap(),
        bindings: IntentBindings::default(),
        slots: ["slot_0", "slot_1", "slot_2"]
            .map(ActionId::from_name)
            .to_vec(),
    }
}

/// The buttons held at script tick `t`: sprint, jump, crouch and crouch-walk, then walk to the
/// ladder, climb it and mantle onto the platform, jump on top, aim, step back and stand still.
pub fn held(t: u64) -> &'static [&'static str] {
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

pub fn plugin(side: NetSide) -> GameplayNetPlugin {
    GameplayNetPlugin::new(side, intent(), MovementParams::default())
}

/// Each side's mirrors after every tick it simulated (a re-simulated tick keeps its last).
pub type Record = Arc<Mutex<BTreeMap<u64, Vec<(NetPawn, Option<NetPawnMotion>, NetAimStance)>>>>;
/// Each side's predicted weapons' mirrors (in slot order) and pawns' loadouts after every tick
/// it simulated.
pub type WeaponRecord = Arc<Mutex<BTreeMap<u64, (Vec<NetWeapon>, Vec<NetLoadout>)>>>;

/// Each tick a side simulated: the networked projectiles it stepped after the tick's physics,
/// by key (the server's `SpawnKey`, a client's `PredictedSpawn` or matched `SpawnKey`).
pub type ProjectileRecord = Arc<Mutex<BTreeMap<u64, BTreeMap<u32, NetProjectile>>>>;

/// Each owned value of a weapon or a projectile a client received: (server tick, entity,
/// component name). Recorded through `NetWeaponBinding` and `NetProjectileSpec`, which no other
/// sink routes and which an owned entity's every snapshot entry carries.
pub type Receipts = Arc<Mutex<Vec<(u64, Entity, &'static str)>>>;

struct ReceiptSink(Receipts);

impl ReplicationSink for ReceiptSink {
    fn accepts(&self, component: &RegisteredComponent, owned: bool) -> bool {
        owned && [NetWeaponBinding::NAME, NetProjectileSpec::NAME].contains(&component.name)
    }

    fn receive(&mut self, world: &mut World, entity: Entity, tick: u64, value: SinkValue<'_>) {
        // A routed component is the sink's to write.
        if let Some(b) = value.downcast_ref::<NetWeaponBinding>() {
            let _ = world.insert(entity, *b);
        }
        if let Some(p) = value.downcast_ref::<NetProjectileSpec>() {
            let _ = world.insert(entity, *p);
        }
        self.0
            .lock()
            .unwrap()
            .push((tick, entity, value.component().name));
    }

    fn remove(
        &mut self,
        _world: &mut World,
        _entity: Entity,
        _tick: u64,
        _component: ComponentNetId,
        _why: SinkRemoval,
    ) {
        // Replication removes a component the server removed.
    }
}

/// The records a side's prediction writes.
#[derive(Clone, Default)]
pub struct Records {
    pub pawns: Record,
    pub weapons: WeaponRecord,
    pub projectiles: ProjectileRecord,
}

/// A client's look (yaw, pitch) from its world, by client index.
pub type AimFn = fn(&mut World, usize) -> Option<(f32, f32)>;

/// What a scene's worlds get beyond the pawns: the script each client holds, and the server's
/// and clients' extra setup.
#[derive(Clone, Copy)]
pub struct Setup {
    pub script: fn(u64) -> &'static [&'static str],
    /// The server world, its registry and the pawns, before anything connects.
    pub server: fn(&mut World, &ReplicationRegistry, &[Entity]),
    pub client: fn(&mut World),
    /// Each pawn's feet and yaw by index; `None` lines them up on lane C facing +X.
    pub place: Option<fn(usize) -> (euc_math::WorldPos, f32)>,
    /// Each client's script by index; `None` runs `script` on every client.
    pub script_for: Option<fn(usize, u64) -> &'static [&'static str]>,
    /// Each client's look by index, from its world after the frame's remote entities are drawn
    /// (`Extract`), held into the next frame's input; `None` keeps the pawn's start yaw.
    pub aim: Option<AimFn>,
    /// The server's netcode configuration; `None` is the default.
    pub server_netcode: Option<fn() -> NetcodeConfig>,
    /// Each client's netcode configuration; `None` is the default.
    pub client_netcode: Option<fn() -> NetcodeConfig>,
    /// Frames each client draws per server tick (a 240 Hz screen on a 60 Hz tick is 4).
    pub frames_per_tick: u32,
    /// Whether a client stamps its fire presses (NETC-18): the fire button's press takes its
    /// view time from the frame on screen at the press. The test's pump presses in the first
    /// frame after the tick before the one the script fires on, and the look sent is the one
    /// at the press.
    pub press_views: bool,
    /// With `press_views`: the presses are stamped and the look sent is the press's, but netcode
    /// is not told the fire button (the mutation: the frame keeps the view at its build).
    pub press_ignored: bool,
    /// Whether the server (as a listen host would) and every client install
    /// `TickInterpolationPlugin` (REND-17). Setting `EUC_HARNESS_TICK_INTERPOLATION` in the
    /// environment turns it on for every scene, to run the whole suite with it.
    pub tick_interpolation: bool,
    /// Whether every client presents its camera each frame (GAME-28): tick interpolation, the
    /// presentation record as each tick begins, `CameraPresentation::Frame`, a first-person rig
    /// on the client's own pawn once it predicts one, and `present_cameras` each frame. Each
    /// frame's follow pose and drawn feet are kept in [`Client::presented`].
    pub frame_presentation: bool,
    /// With `frame_presentation`: the rig each client's camera starts as, following its own
    /// pawn; `None` is a first-person rig with no lag.
    pub camera: Option<fn() -> euc_gameplay::camera::CameraRig>,
    /// Channels and schemas both ends add after replication's and netcode's (anti-cheat's
    /// `anticheat_channels`, ACHT-10); `None` adds none, and the layout hash is as it was.
    pub channels: Option<fn(ChannelLayoutBuilder) -> ChannelLayoutBuilder>,
    /// Plugins the server adds after netcode's, beside replication and transport.
    pub server_plugins: Option<PluginsFn>,
    /// Plugins each client adds after netcode's.
    pub client_plugins: Option<PluginsFn>,
}

/// Adds plugins to an app that already has transport, replication and netcode.
pub type PluginsFn = fn(&mut App, &ReplicationPlugin, &TransportPlugin);

impl Setup {
    pub fn pawn() -> Self {
        Self {
            script: held,
            server: |_, _, _| {},
            client: |_| {},
            place: None,
            script_for: None,
            aim: None,
            server_netcode: None,
            client_netcode: None,
            frames_per_tick: 1,
            press_views: false,
            press_ignored: false,
            tick_interpolation: false,
            frame_presentation: false,
            camera: None,
            channels: None,
            server_plugins: None,
            client_plugins: None,
        }
    }
}

pub fn prediction(side: NetSide, records: &Records) -> Prediction {
    let mut p = Prediction::new();
    plugin(side).register(&mut p);
    p.interpolate_only::<TestNpc>();
    let weapon_record = Arc::clone(&records.weapons);
    let record = Arc::clone(&records.pawns);
    let projectiles = Arc::clone(&records.projectiles);
    let server = side == NetSide::Server;
    p.add_after_physics(
        "test.projectiles",
        move |world: &mut World, cx: &PredictionContext<'_>| {
            let rows: BTreeMap<u32, NetProjectile> = world
                .query::<(Entity, &NetProjectile)>()
                .iter(world)
                .filter(|(e, _)| server || world.get::<Predicted>(*e).is_some())
                .filter_map(|(e, n)| {
                    let key = world
                        .get::<PredictedSpawn>(e)
                        .map(|k| k.key)
                        .or_else(|| world.get::<SpawnKey>(e).map(|k| k.key))?;
                    Some((key, *n))
                })
                .collect();
            projectiles.lock().unwrap().insert(cx.tick, rows);
        },
    );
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
            let mut weapons: Vec<Entity> = world
                .query_filtered::<Entity, (With<Predicted>, With<NetWeapon>)>()
                .iter(world)
                .collect();
            weapons.sort_unstable_by_key(|e| e.to_bits());
            let mut loadouts: Vec<Entity> = world
                .query_filtered::<Entity, (With<Predicted>, With<NetLoadout>)>()
                .iter(world)
                .collect();
            loadouts.sort_unstable_by_key(|e| e.to_bits());
            // In slot order: the two sides' weapon entities differ.
            weapons.sort_by_key(|e| world.get::<NetWeaponBinding>(*e).map(|b| b.slot));
            let row = (
                weapons
                    .iter()
                    .filter_map(|e| world.get::<NetWeapon>(*e).copied())
                    .collect(),
                loadouts
                    .iter()
                    .filter_map(|e| world.get::<NetLoadout>(*e).copied())
                    .collect(),
            );
            weapon_record.lock().unwrap().insert(cx.tick, row);
        },
    );
    p
}

pub fn physics_desc() -> PhysicsWorldDesc {
    PhysicsWorldDesc {
        deterministic: true,
        tick_hz: HZ,
        ..PhysicsWorldDesc::default()
    }
}

/// A world with physics, gameplay and the standard course.
pub fn game_world(step: Option<StepMode>) -> (World, Course) {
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

/// An NPC that nothing predicts (NETC-17): the server walks it, and clients draw it between
/// received states through netcode's interpolation sink. Its pose is its centre.
#[derive(
    euc_reflect::Reflect,
    euc_transport::NetCodec,
    Replicated,
    euc_netcode::Interpolated,
    Clone,
    Copy,
    Debug,
    PartialEq,
)]
#[replicated(stream = snapshot, condition = All)]
#[interpolated(pose)]
pub struct TestNpc {
    #[net(range = -1024.0..=1023.9990234375, bits = 21)]
    #[interpolate(hermite = vx)]
    pub x: f32,
    #[net(range = -1024.0..=1023.9990234375, bits = 21)]
    pub y: f32,
    #[net(range = -1024.0..=1023.9990234375, bits = 21)]
    #[interpolate(hermite = vz)]
    pub z: f32,
    #[net(range = -64.0..=63.998046875, bits = 16)]
    pub vx: f32,
    #[net(range = -64.0..=63.998046875, bits = 16)]
    pub vz: f32,
}

impl euc_ecs::Component for TestNpc {}

impl euc_netcode::InterpolatedPose for TestNpc {
    fn interpolated_pose(&self) -> (euc_math::WorldPos, euc_math::Quat) {
        (
            euc_math::WorldPos(euc_math::DVec3::new(
                f64::from(self.x),
                f64::from(self.y),
                f64::from(self.z),
            )),
            euc_math::Quat::IDENTITY,
        )
    }
}

/// A value only the owning pawn's team may read (GAME-41's `TeamOnly` test): the server puts it
/// on a pawn with a `NetTeam`.
#[derive(
    euc_reflect::Reflect, euc_transport::NetCodec, Replicated, Clone, Copy, Debug, PartialEq,
)]
#[replicated(stream = snapshot, condition = TeamOnly)]
pub struct TeamBadge {
    pub value: u32,
}

impl euc_ecs::Component for TeamBadge {}

pub fn registry(world: &mut World) -> Arc<ReplicationRegistry> {
    let mut b = ReplicationRegistry::builder();
    GameplayNetPlugin::register_replication(&mut b).unwrap();
    b.register::<TestNpc>().unwrap();
    b.register::<TeamBadge>().unwrap();
    b.register_class(NetClassDesc::new("pawn", 150.0)).unwrap();
    b.register_class(NetClassDesc::new("prop", 150.0)).unwrap();
    b.register_class(NetClassDesc::new("weapon", 150.0))
        .unwrap();
    b.register_class(NetClassDesc::new("projectile", 150.0))
        .unwrap();
    Arc::new(b.finish(world).unwrap())
}

pub fn layout() -> ChannelLayout {
    layout_with(None)
}

/// [`layout`], then the channels `extra` adds.
pub fn layout_with(
    extra: Option<fn(ChannelLayoutBuilder) -> ChannelLayoutBuilder>,
) -> ChannelLayout {
    let schema = intent().layout.schema().clone();
    let base = replication_channels(netcode_channels(ChannelLayout::builder(), &schema));
    match extra {
        Some(extra) => extra(base),
        None => base,
    }
    .build()
    .unwrap()
}

pub fn server_key() -> Key {
    Key::derive("euc gameplay net tests", b"server")
}

pub fn addr(port: u16) -> std::net::SocketAddr {
    std::net::SocketAddr::from(([127, 0, 0, 1], port))
}

pub fn token_for(client: u64) -> ConnectToken {
    token_at(client, START, 0)
}

/// A token for `client` made at `now`, the `nth` it has had: a client that connects again
/// later in a scene needs one that has not expired and has not been used.
pub fn token_at(client: u64, now: NetInstant, nth: u64) -> ConnectToken {
    let mut nonce = [0u8; 24];
    nonce[..8].copy_from_slice(&client.to_le_bytes());
    nonce[8..16].copy_from_slice(&nth.to_le_bytes());
    TokenMinter::new(PROTOCOL, server_key())
        .mint(TokenParams {
            client_id: ClientId(client),
            server_addrs: vec![addr(SERVER_PORT)],
            created: now.as_secs(),
            expires: now.as_secs() + 30,
            timeout_s: 0,
            user_data: [client as u8; USER_DATA_BYTES],
            client_to_server_key: Key::derive("c2s", &client.to_le_bytes()),
            server_to_client_key: Key::derive("s2c", &client.to_le_bytes()),
            nonce,
        })
        .unwrap()
}

/// A link of `latency_ms` each way with `loss`.
pub fn link(seed: u64, latency_ms: f32, loss: f32) -> NetConditioner {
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

pub fn app() -> App {
    App::new(AppDesc {
        mode: AppMode::Test,
        tick_rate: HZ,
        ..AppDesc::default()
    })
    .unwrap()
}

pub fn run_schedule(app: &mut App, world: &Arc<Mutex<World>>) {
    let world = Arc::clone(world);
    app.frame_loop_mut()
        .add_phase_callback(FramePhase::Tick, 0, "game.schedule", move |_| {
            world.lock().unwrap().run_schedule();
        });
}

/// The predicted tick each client's script starts at; `None` holds still.
pub type ScriptStart = Arc<Mutex<Option<u64>>>;

/// Shakes the client's camera when sent.
#[derive(Clone, Copy, Debug)]
pub struct Boom;

impl Event for Boom {}

pub struct Client {
    pub app: App,
    pub _endpoint: Arc<Mutex<Endpoint>>,
    pub world: Arc<Mutex<World>>,
    pub netcode: NetcodeClient,
    pub start: ScriptStart,
    pub record: Record,
    pub weapons: WeaponRecord,
    pub projectiles: ProjectileRecord,
    pub receipts: Receipts,
    /// With [`Setup::frame_presentation`]: each frame's follow pose and the drawn feet of the
    /// pawn it frames.
    pub presented: Presented,
    /// The rig's yaw on each of those frames: behind the pose's look while it lags, equal to it
    /// on a cut.
    pub presented_yaw: Arc<Mutex<Vec<f32>>>,
}

/// Each presented frame's camera follow pose and the drawn position of the pawn it frames.
pub type Presented = Arc<Mutex<Vec<(euc_gameplay::camera::CameraPose, euc_math::WorldPos)>>>;

/// What GAME-29's plugin will do for a windowed client, wired by hand: the presentation
/// record as each tick begins, before netcode's prediction steps the pawn, and the rigs moved
/// once a frame after the frame's alpha is published.
fn present_each_frame(
    app: &mut App,
    world: &Arc<Mutex<World>>,
    presented: &Presented,
    yaws: &Arc<Mutex<Vec<f32>>>,
    camera: Option<fn() -> euc_gameplay::camera::CameraRig>,
    dt: f32,
) {
    use euc_gameplay::camera::{CameraMode, CameraRig};
    world
        .lock()
        .unwrap()
        .insert_resource(euc_gameplay::CameraPresentation::Frame);
    let w = Arc::clone(world);
    app.frame_loop_mut().add_phase_callback(
        FramePhase::Tick,
        euc_gameplay::RECORD_PRESENTATION_ORDER,
        "test.record_presentation",
        move |_| euc_gameplay::record_presentation(&mut w.lock().unwrap()),
    );
    let (w, presented, yaws) = (Arc::clone(world), Arc::clone(presented), Arc::clone(yaws));
    let mut rig = None;
    app.frame_loop_mut().add_phase_callback(
        FramePhase::LateLatch,
        100,
        "test.present_cameras",
        move |_| {
            let mut w = w.lock().unwrap();
            if rig.is_none() {
                let own = w
                    .query_filtered::<Entity, (With<euc_netcode::Predicted>, With<NetPawn>)>()
                    .iter(&w)
                    .next();
                let Some(own) = own else {
                    return;
                };
                let e = w.spawn();
                let start = camera.map_or_else(
                    || CameraRig {
                        mode: CameraMode::FirstPerson,
                        ..CameraRig::default()
                    },
                    |camera| camera(),
                );
                let _ = w.insert(
                    e,
                    CameraRig {
                        target: Some(own),
                        ..start
                    },
                );
                rig = Some(e);
            }
            euc_gameplay::present_cameras(&mut w, dt, None);
            let Some(rig) = rig else {
                return;
            };
            let target = w.get::<CameraRig>(rig).and_then(|r| r.target);
            if let (Some(pose), Some(drawn)) = (
                euc_gameplay::camera_follow_pose(&w, rig, None),
                target.and_then(|t| euc_physics::drawn_transform(&w, t)),
            ) {
                presented.lock().unwrap().push((pose, drawn.position));
                let yaw = w.get::<CameraRig>(rig).map_or(0.0, |r| r.yaw);
                yaws.lock().unwrap().push(yaw);
            }
        },
    );
}

pub struct Scene {
    pub _net: LoopbackNet,
    pub server: App,
    pub server_world: Arc<Mutex<World>>,
    pub server_endpoint: Arc<Mutex<Endpoint>>,
    pub server_record: Record,
    pub server_weapons: WeaponRecord,
    pub server_projectiles: ProjectileRecord,
    pub clients: Vec<Client>,
    pub pawns: Vec<Entity>,
    pub frames_per_tick: u32,
    /// Frames run since the scene was built; [`now`] is the simulated time they add up to.
    pub frames_run: u64,
    /// The server's replication core, for relevancy checks.
    pub replication: Arc<Mutex<euc_replication::ReplicationServer>>,
}

/// Whether `EUC_HARNESS_TICK_INTERPOLATION` is set: every scene installs
/// `TickInterpolationPlugin`, whatever its [`Setup`] says.
pub fn tick_interpolation_forced() -> bool {
    std::env::var_os("EUC_HARNESS_TICK_INTERPOLATION").is_some()
}

pub struct Link {
    pub latency_ms: f32,
    pub loss: f32,
}

pub const CLEAN: Link = Link {
    latency_ms: 30.0,
    loss: 0.0,
};

impl Scene {
    pub fn new(clients: usize, link_model: Link, shake: bool) -> Self {
        Self::with(clients, link_model, shake, Setup::pawn())
    }

    pub fn with(clients: usize, link_model: Link, shake: bool, setup: Setup) -> Self {
        let Link { latency_ms, loss } = link_model;
        Self::with_conditioners(
            clients,
            |i| link(i as u64 + 11, latency_ms, loss),
            shake,
            setup,
        )
    }

    /// [`Scene::with`], with client `i`'s link given by `conditioner(i)`.
    pub fn with_conditioners(
        clients: usize,
        conditioner: impl Fn(usize) -> NetConditioner,
        shake: bool,
        setup: Setup,
    ) -> Self {
        let net = LoopbackNet::new();
        // Server.
        let mut desc = EndpointDesc::server(PROTOCOL, layout_with(setup.channels), server_key());
        desc.crypto.cookie_key = Some(Key::derive("cookie", b"fixed"));
        desc.server_info = 60;
        let endpoint = Arc::new(Mutex::new(
            Endpoint::loopback(desc, &net, addr(SERVER_PORT)).unwrap(),
        ));
        let events = Arc::new(Mutex::new(TransportEvents::default()));
        let (mut world, course) = game_world(None);
        plugin(NetSide::Server).install(&mut world);
        let reg = registry(&mut world);
        world.insert_resource(crate::NetProjectileClass(reg.class("projectile").unwrap()));
        let class = reg.class("pawn").unwrap();
        let mut pawns = Vec::new();
        for i in 0..clients {
            // Lane C, the ladder, for the first pawn; the others a lane over.
            let (feet, yaw) = setup.place.map_or_else(
                || {
                    let feet = course
                        .ladder
                        .offset(euc_math::Vec3::new(0.0, 0.0, 6.0 * i as f32));
                    (feet, FACE_PLUS_X)
                },
                |place| place(i),
            );
            let (_, pawn) = spawn_player(
                &mut world,
                PlayerId(i as u64 + 1),
                ControllerKind::Bot,
                MovementParams::default(),
                feet,
                yaw,
            )
            .unwrap();
            make_networked(&mut world, pawn, class).unwrap();
            pawns.push(pawn);
        }
        (setup.server)(&mut world, &reg, &pawns);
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
        // Spatial relevancy, fed by `gameplay_net.publish_interest` (GAME-41).
        let replication = ReplicationPlugin::new(NetRole::DedicatedServer, host).unwrap();
        server.add_plugin(&replication).unwrap();
        let replication_server = replication.server().expect("a server plugin");
        let server_records = Records::default();
        let netcode = NetcodeServerPlugin::new(
            &replication,
            prediction(NetSide::Server, &server_records),
            intent().layout.schema().clone(),
            transport.poll_time(),
            setup
                .server_netcode
                .map_or_else(NetcodeConfig::default, |f| f()),
        )
        .unwrap();
        netcode.install(&mut server).unwrap();
        let tick_interpolation =
            setup.tick_interpolation || setup.frame_presentation || tick_interpolation_forced();
        if tick_interpolation {
            server
                .add_plugin(&TickInterpolationPlugin::new(Arc::clone(&server_world)))
                .unwrap();
        }
        if let Some(plugins) = setup.server_plugins {
            plugins(&mut server, &replication, &transport);
        }
        run_schedule(&mut server, &server_world);

        // Clients.
        let mut out = Vec::new();
        for i in 0..clients {
            let id = i as u64 + 1;
            let mut desc = EndpointDesc::client(PROTOCOL, layout_with(setup.channels));
            desc.conditioner = Some(conditioner(i));
            let mut endpoint = Endpoint::loopback(desc, &net, addr(43_000 + i as u16)).unwrap();
            endpoint.connect(START, token_for(id)).unwrap();
            let endpoint = Arc::new(Mutex::new(endpoint));
            let events = Arc::new(Mutex::new(TransportEvents::default()));
            let (mut world, _) = game_world(Some(StepMode::External));
            plugin(NetSide::Client).install(&mut world);
            (setup.client)(&mut world);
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
            let receipts = Receipts::default();
            replication
                .client()
                .unwrap()
                .lock()
                .unwrap()
                .add_sink(Box::new(ReceiptSink(Arc::clone(&receipts))))
                .unwrap();
            app.add_plugin(&replication).unwrap();
            if tick_interpolation {
                app.add_plugin(&TickInterpolationPlugin::new(Arc::clone(&world)))
                    .unwrap();
            }
            let presented = Presented::default();
            let presented_yaw: Arc<Mutex<Vec<f32>>> = Arc::default();
            if setup.frame_presentation {
                present_each_frame(
                    &mut app,
                    &world,
                    &presented,
                    &presented_yaw,
                    setup.camera,
                    DT as f32 / setup.frames_per_tick.max(1) as f32,
                );
            }
            let start = ScriptStart::default();
            let script = Arc::clone(&start);
            let layout = intent().layout;
            let yaw0 = setup.place.map_or(FACE_PLUS_X, |place| place(i).1);
            let look: Arc<Mutex<Option<(f32, f32)>>> = Arc::default();
            if let Some(aim) = setup.aim {
                let look = Arc::clone(&look);
                let world = Arc::clone(&world);
                app.frame_loop_mut().add_phase_callback(
                    FramePhase::Extract,
                    0,
                    "test.aim",
                    move |_| {
                        let mut w = world.lock().unwrap();
                        *look.lock().unwrap() = aim(&mut w, i);
                    },
                );
            }
            // NETC-18's press: armed when the script's next tick presses fire, stamped by the
            // next frame's pump with the look then on screen.
            let armed: Arc<Mutex<bool>> = Arc::default();
            let press_look: Arc<Mutex<Option<(f32, f32)>>> = Arc::default();
            let fire = layout.button_of(ActionId::from_name("fire")).unwrap();
            if setup.press_views {
                let (armed, press_look, look, world) = (
                    Arc::clone(&armed),
                    Arc::clone(&press_look),
                    Arc::clone(&look),
                    Arc::clone(&world),
                );
                app.frame_loop_mut().add_phase_callback(
                    FramePhase::InputSample,
                    0,
                    "test.press",
                    move |_| {
                        if !std::mem::take(&mut *armed.lock().unwrap()) {
                            return;
                        }
                        let mut w = world.lock().unwrap();
                        if let Some(p) = w.resource_mut::<euc_netcode::PressViews>() {
                            p.record(fire);
                        }
                        *press_look.lock().unwrap() = *look.lock().unwrap();
                    },
                );
            }
            let press_views = setup.press_views;
            let source = move |req: &InputRequest, out: &mut InputFrame| {
                out.view.yaw = yaw0;
                if let Some((yaw, pitch)) = *look.lock().unwrap() {
                    out.view.yaw = yaw;
                    out.view.pitch = pitch;
                }
                if let Some(t0) = *script.lock().unwrap()
                    && req.predicted_tick + 1 >= t0
                {
                    let names_at = |t: u64| match setup.script_for {
                        Some(f) => f(i, t),
                        None => (setup.script)(t),
                    };
                    let fires = |t: Option<u64>| t.is_some_and(|t| names_at(t).contains(&"fire"));
                    let t = req.predicted_tick.checked_sub(t0);
                    if let Some(t) = t {
                        for name in names_at(t) {
                            let b = layout.button_of(ActionId::from_name(name)).unwrap();
                            out.set_button(b, true);
                        }
                    }
                    if press_views {
                        let prev = t.and_then(|t| t.checked_sub(1));
                        if fires(t) && !fires(prev) {
                            // The player pressed looking at the frame stamped with the press.
                            if let Some((yaw, pitch)) = press_look.lock().unwrap().take() {
                                out.view.yaw = yaw;
                                out.view.pitch = pitch;
                            }
                        }
                        let next = Some(t.map_or(0, |t| t + 1));
                        if fires(next) && !fires(t) {
                            *armed.lock().unwrap() = true;
                        }
                    }
                }
                true
            };
            let records = Records::default();
            let mut config = setup
                .client_netcode
                .map_or_else(NetcodeConfig::default, |f| f());
            if setup.press_views && !setup.press_ignored {
                config.view_press_buttons = intent().press_buttons();
            }
            let netcode = NetcodeClientPlugin::new(
                &replication,
                prediction(NetSide::Client, &records),
                intent().layout.schema().clone(),
                source,
                config,
            )
            .unwrap();
            netcode.install(&mut app).unwrap();
            if let Some(plugins) = setup.client_plugins {
                plugins(&mut app, &replication, &transport);
            }
            run_schedule(&mut app, &world);
            out.push(Client {
                app,
                _endpoint: endpoint,
                world,
                netcode: netcode.handle(),
                start,
                record: records.pawns,
                weapons: records.weapons,
                projectiles: records.projectiles,
                receipts,
                presented,
                presented_yaw,
            });
        }
        Self {
            _net: net,
            server,
            server_world,
            server_endpoint: endpoint,
            server_record: server_records.pawns,
            server_weapons: server_records.weapons,
            server_projectiles: server_records.projectiles,
            clients: out,
            pawns,
            frames_per_tick: setup.frames_per_tick,
            frames_run: 0,
            replication: replication_server,
        }
    }

    pub fn frame(&mut self) {
        self.server.step_frames(1, DT);
        let n = self.frames_per_tick.max(1);
        for c in &mut self.clients {
            for _ in 0..n {
                c.app.step_frames(1, DT / f64::from(n));
            }
        }
        self.frames_run += 1;
    }

    pub fn frames(&mut self, n: u64) {
        for _ in 0..n {
            self.frame();
        }
    }

    pub fn conn(&self, i: usize) -> Option<ConnectionId> {
        let id = ClientId(i as u64 + 1);
        self.server_endpoint
            .lock()
            .unwrap()
            .connections()
            .find(|c| c.client_id() == id && c.is_connected())
            .map(|c| c.id())
    }

    pub fn synced(&self) -> bool {
        self.clients
            .iter()
            .all(|c| c.netcode.clock_sync().is_some_and(|s| s.is_synced()))
    }

    /// Connects every client, gives each its pawn and waits until each predicts it.
    ///
    /// # Panics
    ///
    /// When a client does not connect, sync or predict its pawn in time.
    pub fn connect_and_own(&mut self) {
        if let Err(why) = self.try_connect_and_own() {
            panic!("{why}");
        }
    }

    /// [`Scene::connect_and_own`], with the reason when a client does not get there in time.
    pub fn try_connect_and_own(&mut self) -> Result<(), String> {
        for _ in 0..400 {
            if (0..self.clients.len()).all(|i| self.conn(i).is_some()) && self.synced() {
                break;
            }
            self.frames(1);
        }
        if !self.synced() {
            return Err(format!(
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
            ));
        }
        let conns: Vec<ConnectionId> = (0..self.clients.len())
            .filter_map(|i| self.conn(i))
            .collect();
        if conns.len() != self.clients.len() {
            return Err("a client lost its connection after syncing".into());
        }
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
        if let Some(i) = (0..self.clients.len()).find(|&i| self.own_pawn(i).is_none()) {
            return Err(format!("client {i} does not predict its pawn"));
        }
        // Let clock sync settle the lead, then start every script a little ahead of the newest
        // predicted tick.
        self.frames(180);
        for c in &self.clients {
            let now = c
                .netcode
                .newest_tick()
                .ok_or("a client has no predicted tick")?;
            *c.start.lock().unwrap() = Some(now + 5);
        }
        Ok(())
    }

    /// Client `i`'s predicted pawn.
    pub fn own_pawn(&self, i: usize) -> Option<Entity> {
        let mut w = self.clients[i].world.lock().unwrap();
        w.query_filtered::<Entity, (With<Predicted>, With<NetPawn>)>()
            .iter(&w)
            .next()
    }

    pub fn rollbacks(&self, i: usize) -> u64 {
        self.clients[i]
            .netcode
            .inspect(|p, _, _| p.stats().rollbacks)
            .unwrap()
    }

    /// The ticks both client `i` and the server simulated, with each side's mirrors of the
    /// client's pawn.
    pub fn shared_ticks(&self, i: usize) -> Vec<(u64, PawnRow, PawnRow)> {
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

pub type PawnRow = (NetPawn, Option<NetPawnMotion>, NetAimStance);

/// Runs the script and the idle after it.
pub fn run_script(scene: &mut Scene) {
    scene.connect_and_own();
    scene.frames(SCRIPT + 60);
}

/// The scene's simulated time: [`START`] and a tick for every frame run.
pub fn now(scene: &Scene) -> NetInstant {
    START.add_micros(scene.frames_run * 1_000_000 / u64::from(HZ))
}

/// The server's newest simulated tick.
pub fn server_tick(scene: &Scene) -> u64 {
    scene
        .server_weapons
        .lock()
        .unwrap()
        .keys()
        .next_back()
        .copied()
        .unwrap_or(0)
}

/// The predicted tick client 0's script starts at.
pub fn script_start(scene: &Scene) -> u64 {
    scene.clients[0].start.lock().unwrap().unwrap()
}

/// Steps until the server has simulated `tick - 1`, so a change now is in its state at `tick`.
pub fn until_server_before(scene: &mut Scene, tick: u64) {
    for _ in 0..600 {
        if server_tick(scene) + 1 >= tick {
            break;
        }
        scene.frame();
    }
    assert_eq!(
        server_tick(scene) + 1,
        tick,
        "the server passed tick {tick}"
    );
}

/// The server's weapon in `slot` of pawn 0.
pub fn server_weapon(world: &mut World, slot: u8) -> Entity {
    world
        .query::<(Entity, &NetWeaponOf)>()
        .iter(world)
        .find(|(_, of)| of.slot == slot)
        .map(|(e, _)| e)
        .unwrap()
}

/// Client 0's weapon in `slot`.
pub fn client_weapon(world: &mut World, slot: u8) -> Entity {
    world
        .query::<(Entity, &NetWeaponBinding)>()
        .iter(world)
        .find(|(_, b)| b.slot == slot)
        .map(|(e, _)| e)
        .unwrap()
}
