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
    NetProjectile, NetProjectileSpec, NetSide, NetSprint, NetWeapon, NetWeaponBinding, NetWeaponOf,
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
        InputAction::button("use"),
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
/// Each side's predicted pawns' sprint meters (GAME-53) after every tick it simulated, in the
/// order of [`Record`]'s rows: `None` for a pawn without one.
pub type SprintRecord = Arc<Mutex<BTreeMap<u64, Vec<Option<NetSprint>>>>>;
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
    pub sprint: SprintRecord,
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
    /// Whether each client's physics take the step that the server's do not (`physics.backend`), for which it is refused (NETC-59).
    pub client_on_other_step: bool,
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
    /// How many clients may join at once (`net.handshake_burst`); `None` is the default. A
    /// scene's clients all share one address, so one with many raises it (TRAN-53).
    pub joins_at_once: Option<u32>,
    /// The server app's worker threads, as a dedicated server has (REPL-12); `None` gives it
    /// none, as the clients have.
    pub server_workers: Option<usize>,
    /// The server's tick rate, and the clients' (NETC-64).
    pub tick_hz: u32,
    /// Clients that run at another rate than the server, for which they are refused; `None` is the
    /// server's.
    pub client_tick_hz: Option<u32>,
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
    /// Whether every client presents its camera each frame: `FramePresentationPlugin`
    /// (GAME-29) and a first-person rig on the client's own pawn once it predicts one. Each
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
    /// Networked animation (ANIM-08): every world installs `AnimationPlugin` and
    /// [`crate::NetAnimPlugin`] and registers its components and prediction system. The `server` and
    /// `client` setups give the pawns their graphs and the clients their library.
    pub anim: bool,
    /// With `anim`: only the server registers networked animation, as a client built without
    /// it would (the schema hash then refuses the connection).
    pub anim_server_only: bool,
    /// With `anim`: prediction systems a test adds on each side after networked animation's
    /// (ANIM-20b): an input-started montage before the physics step, a record after it.
    pub anim_predict: Option<fn(&mut Prediction, NetSide)>,
    /// With `anim`: prediction systems a test adds on each side just before networked
    /// animation's, after every other system of the list it joins (ANIM-23's probes).
    pub before_anim_predict: Option<fn(&mut Prediction, NetSide)>,
    /// Prediction systems a test adds on each side before gameplay's own, as a game's flow
    /// does (GAME-68).
    pub before_predict: Option<fn(&mut Prediction, NetSide)>,
    /// Networked vehicles (VEH-17): every world installs `VehiclesPlugin` and
    /// [`crate::NetVehiclePlugin`], and there is a class `vehicle`. The `server` and `client` setups
    /// bring the models and the ground, and `server` the vehicles. The script's names drive with
    /// [`vehicle_intent`]'s bindings, and a name that is new this tick is a press. Without `anim`,
    /// `before_anim_predict` and `anim_predict` go round the vehicles' prediction systems.
    pub vehicles: bool,
    /// Whether the brake of those vehicles backs (INPUT-10).
    pub backs: bool,
    /// A listen server: what the player at the server's own machine holds down at each of its
    /// ticks, for whatever is `HostOwned`.
    pub host_script: Option<fn(u64) -> &'static [&'static str]>,
}

/// Adds plugins to an app that already has transport, replication and netcode.
pub type PluginsFn = fn(&mut App, &ReplicationPlugin, &TransportPlugin);

impl Setup {
    pub fn pawn() -> Self {
        Self {
            script: held,
            server: |_, _, _| {},
            client: |_| {},
            client_on_other_step: false,
            place: None,
            script_for: None,
            aim: None,
            server_netcode: None,
            client_netcode: None,
            joins_at_once: None,
            server_workers: None,
            tick_hz: HZ,
            client_tick_hz: None,
            frames_per_tick: 1,
            press_views: false,
            press_ignored: false,
            tick_interpolation: false,
            frame_presentation: false,
            camera: None,
            channels: None,
            server_plugins: None,
            client_plugins: None,
            anim: false,
            anim_server_only: false,
            anim_predict: None,
            before_anim_predict: None,
            before_predict: None,
            vehicles: false,
            backs: false,
            host_script: None,
        }
    }
}

/// How the harness's vehicles are driven: with buttons that do nothing for a pawn without a
/// weapon.
pub fn vehicle_intent(backs: bool) -> crate::NetVehicleIntent {
    let id = ActionId::from_name;
    crate::NetVehicleIntent {
        layout: intent().layout,
        bindings: crate::VehicleBindings {
            throttle: id("slot_1"),
            brake: id("slot_2"),
            steer_left: id("aim"),
            steer_right: id("reload"),
            handbrake: id("slot_0"),
            gear_up: id("fire"),
            gear_down: id("crouch"),
            ..crate::VehicleBindings::default()
        },
        backs,
    }
}

fn install_vehicles(world: &mut World, side: NetSide, setup: &Setup) {
    euc_vehicles::VehiclesPlugin.install(world).unwrap();
    crate::NetVehiclePlugin::new(side, vehicle_intent(setup.backs)).install(world);
}

pub fn prediction(
    side: NetSide,
    records: &Records,
    before: Option<fn(&mut Prediction, NetSide)>,
) -> Prediction {
    let mut p = Prediction::new();
    if let Some(before) = before {
        before(&mut p, side);
    }
    plugin(side).register(&mut p);
    p.interpolate_only::<TestNpc>();
    let weapon_record = Arc::clone(&records.weapons);
    let record = Arc::clone(&records.pawns);
    let sprint = Arc::clone(&records.sprint);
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
            let rows: Vec<_> = pawns
                .iter()
                .filter(|e| {
                    world.get::<NetPawn>(**e).is_some() && world.get::<NetAimStance>(**e).is_some()
                })
                .map(|&e| world.get::<NetSprint>(e).copied())
                .collect();
            sprint.lock().unwrap().insert(cx.tick, rows);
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

fn install_anim(world: &mut World, side: crate::NetAnimSide) {
    euc_animation::AnimationPlugin::default().install(world);
    crate::NetAnimPlugin { side }.install(world);
}

fn anim_prediction(mut p: Prediction, anim: bool, side: NetSide, setup: &Setup) -> Prediction {
    if setup.vehicles {
        let probes = |probe: Option<fn(&mut Prediction, NetSide)>| probe.filter(|_| !anim);
        if let Some(before) = probes(setup.before_anim_predict) {
            before(&mut p, side);
        }
        crate::NetVehiclePlugin::new(side, vehicle_intent(setup.backs)).register(&mut p);
        if let Some(extra) = probes(setup.anim_predict) {
            extra(&mut p, side);
        }
    }
    if anim {
        let anim_side = match side {
            NetSide::Server => crate::NetAnimSide::Server,
            NetSide::Client => crate::NetAnimSide::Client,
        };
        if let Some(before) = setup.before_anim_predict {
            before(&mut p, side);
        }
        crate::NetAnimPlugin { side: anim_side }.register(&mut p);
        if let Some(extra) = setup.anim_predict {
            extra(&mut p, side);
        }
    }
    p
}

pub fn physics_desc() -> PhysicsWorldDesc {
    physics_desc_at(HZ)
}

fn physics_desc_at(tick_hz: u32) -> PhysicsWorldDesc {
    PhysicsWorldDesc {
        deterministic: true,
        tick_hz,
        ..PhysicsWorldDesc::default()
    }
}

/// A world with physics, gameplay and the standard course.
pub fn game_world(step: Option<StepMode>) -> (World, Course) {
    game_world_of(physics_desc(), step)
}

fn game_world_of(desc: PhysicsWorldDesc, step: Option<StepMode>) -> (World, Course) {
    let mut world = World::new(WorldDesc::default());
    let mut physics = PhysicsPlugin::new(desc);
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
    registry_with(world, false)
}

/// [`registry`], with networked animation's components when `anim` is set.
pub fn registry_with(world: &mut World, anim: bool) -> Arc<ReplicationRegistry> {
    registry_of(world, anim, false)
}

fn registry_of(world: &mut World, anim: bool, vehicles: bool) -> Arc<ReplicationRegistry> {
    let mut b = ReplicationRegistry::builder();
    GameplayNetPlugin::register_replication(&mut b).unwrap();
    if anim {
        crate::NetAnimPlugin::register_replication(&mut b).unwrap();
    }
    if vehicles {
        crate::NetVehiclePlugin::register_replication(&mut b).unwrap();
        b.register_class(NetClassDesc::new("vehicle", 400.0).with_rates(2.0, 30.0))
            .unwrap();
    }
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
///
/// Its packet keys are fixed per client on purpose: the loopback form is in memory and
/// deterministic, and replays to the same bytes. Real sockets use [`udp_token`], whose keys
/// differ for every connection.
pub fn token_at(client: u64, now: NetInstant, nth: u64) -> ConnectToken {
    mint(
        &server_key(),
        addr(SERVER_PORT),
        client,
        now,
        nth,
        [
            Key::derive("c2s", &client.to_le_bytes()),
            Key::derive("s2c", &client.to_le_bytes()),
        ],
    )
}

/// A token for `client` of a UDP session ([`Net::Udp`]) made at `now`, the `nth` it has had,
/// for the server at 127.0.0.1 `server_port`, sealed with the session's `key`. The client's
/// packet keys are derived from that key, the client and `nth`, so they differ for every
/// connection: a reconnect starts its packet sequence at 0 again, and the transport's AEAD
/// nonce (the sequence, type and direction) must never repeat under one key. The caller gives
/// each connection of a client its own `nth`.
pub fn udp_token(
    key: &Key,
    server_port: u16,
    client: u64,
    now: NetInstant,
    nth: u64,
) -> ConnectToken {
    let mut seed = key.0.to_vec();
    seed.extend_from_slice(&client.to_le_bytes());
    seed.extend_from_slice(&nth.to_le_bytes());
    mint(
        key,
        addr(server_port),
        client,
        now,
        nth,
        [
            Key::derive("euc harness udp c2s", &seed),
            Key::derive("euc harness udp s2c", &seed),
        ],
    )
}

fn mint(
    key: &Key,
    server: std::net::SocketAddr,
    client: u64,
    now: NetInstant,
    nth: u64,
    [c2s, s2c]: [Key; 2],
) -> ConnectToken {
    let mut nonce = [0u8; 24];
    nonce[..8].copy_from_slice(&client.to_le_bytes());
    nonce[8..16].copy_from_slice(&nth.to_le_bytes());
    TokenMinter::new(PROTOCOL, *key)
        .mint(TokenParams {
            client_id: ClientId(client),
            server_addrs: vec![server],
            created: now.as_secs(),
            expires: now.as_secs() + 30,
            timeout_s: 0,
            user_data: [client as u8; USER_DATA_BYTES],
            client_to_server_key: c2s,
            server_to_client_key: s2c,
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
    app_with(0, HZ)
}

/// [`app`] with a job pool of `workers` threads, at `tick_rate`.
pub fn app_with(workers: usize, tick_rate: u32) -> App {
    App::new(AppDesc {
        mode: AppMode::Test,
        workers: Some(workers),
        tick_rate,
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

/// The file that a server writes, from [`record_replay`] until [`ReplayBytes::finish`], or a
/// recorder.
#[derive(Clone, Default)]
pub struct ReplayBytes(Arc<Mutex<Vec<u8>>>);

impl std::io::Write for ReplayBytes {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// Starts a recording on `scene`'s server with a keyframe every `chunk_ticks` ticks.
pub fn record_replay(scene: &Scene, chunk_ticks: u32) -> ReplayBytes {
    let file = ReplayBytes::default();
    let mut desc = euc_replication::ReplayDesc::new(77);
    desc.when_behind = euc_replication::WhenBehind::Wait;
    desc.chunk_ticks = Some(chunk_ticks);
    let mut server = scene.replication.lock().unwrap();
    server.start_replay(desc, Box::new(file.clone())).unwrap();
    file
}

impl ReplayBytes {
    /// Ends the recording and gives the file.
    pub fn finish(self, scene: &Scene) -> Vec<u8> {
        let mut server = scene.replication.lock().unwrap();
        server.finish_replay().unwrap().unwrap();
        self.take()
    }

    /// The file of a recording that has ended.
    pub fn take(self) -> Vec<u8> {
        std::mem::take(&mut *self.0.lock().unwrap())
    }
}

/// A world that plays a file (GAME-77): gameplay's client side with no connection and no
/// prediction, so physics steps in its schedule, drawn between ticks.
pub struct Playback {
    pub app: App,
    pub world: Arc<Mutex<World>>,
    pub player: Arc<Mutex<euc_replication::ReplayPlayer>>,
}

impl Playback {
    /// With `setup`'s client world, and `file` open.
    pub fn new(setup: &Setup, file: Vec<u8>) -> Self {
        let (mut world, _) = game_world(None);
        plugin(NetSide::Client).install(&mut world);
        if setup.vehicles {
            install_vehicles(&mut world, NetSide::Client, setup);
        }
        (setup.client)(&mut world);
        let registry = registry_of(&mut world, false, setup.vehicles);
        let world = Arc::new(Mutex::new(world));
        let desc = EndpointDesc::client(PROTOCOL, layout_with(setup.channels));
        // The host has to hold one; playback never uses it.
        let endpoint = Endpoint::loopback(desc, &LoopbackNet::new(), addr(43_900)).unwrap();
        let host = ReplicationHost::new(
            Arc::clone(&world),
            Arc::new(Mutex::new(endpoint)),
            Arc::new(Mutex::new(TransportEvents::default())),
            registry,
        )
        .unwrap();
        let replication = ReplicationPlugin::new(NetRole::ReplayPlayback, host).unwrap();
        let mut app = app();
        app.add_plugin(&replication).unwrap();
        app.add_plugin(&TickInterpolationPlugin::new(Arc::clone(&world)))
            .unwrap();
        run_schedule(&mut app, &world);
        let player = replication.player().unwrap();
        let source = euc_replication::ReplaySource::Bytes(file.into());
        player.lock().unwrap().open(source).unwrap();
        Self { app, world, player }
    }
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
    /// The client's replication core, for comparing what it holds with the server's view
    /// (VER-13).
    pub replication: Arc<Mutex<euc_replication::ReplicationClient>>,
    pub start: ScriptStart,
    pub record: Record,
    pub sprint: SprintRecord,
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

/// A presenting client with no game code for it: `FramePresentationPlugin` (GAME-29) alone
/// records as each tick begins and moves the rigs once a frame. The harness only gives the
/// client's own pawn a rig once it predicts one (`camera`, or a first-person rig with no
/// lag), and keeps what each frame showed.
fn present_each_frame(
    app: &mut App,
    world: &Arc<Mutex<World>>,
    presented: &Presented,
    yaws: &Arc<Mutex<Vec<f32>>>,
    camera: Option<fn() -> euc_gameplay::camera::CameraRig>,
) {
    use euc_gameplay::camera::{CameraMode, CameraRig};
    app.add_plugin(&euc_gameplay::FramePresentationPlugin::new(
        Arc::clone(world),
        None,
    ))
    .unwrap();
    let rig: Arc<Mutex<Option<Entity>>> = Arc::default();
    let (w, made) = (Arc::clone(world), Arc::clone(&rig));
    app.frame_loop_mut().add_phase_callback(
        FramePhase::LateLatch,
        euc_gameplay::PRESENT_ORDER - 1,
        "test.camera_rig",
        move |_| {
            let mut w = w.lock().unwrap();
            let mut made = made.lock().unwrap();
            if made.is_some() {
                return;
            }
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
            *made = Some(e);
        },
    );
    let (w, presented, yaws) = (Arc::clone(world), Arc::clone(presented), Arc::clone(yaws));
    app.frame_loop_mut().add_phase_callback(
        FramePhase::LateLatch,
        euc_gameplay::PRESENT_ORDER + 1,
        "test.presented",
        move |_| {
            let w = w.lock().unwrap();
            let Some(rig) = *rig.lock().unwrap() else {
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

/// Where a scene's endpoints live (MCP-23). `Loopback` is the in-memory network a [`Scene`]
/// steps on simulated time, as every test runs it. `Udp` is real sockets on wall time, for a
/// server and its clients each in a process of its own: every part binds 127.0.0.1 port 0 (no
/// address is taken, so nothing binds past the loopback interface), and a client is told the
/// server's port. `key` is the session's connect key, from the OS and never logged; every token
/// and per-client key is derived from it.
#[derive(Clone, Copy)]
pub enum Net<'a> {
    Loopback(&'a LoopbackNet),
    Udp {
        /// The server's port on 127.0.0.1; a client part needs it, a server part ignores it.
        server_port: Option<u16>,
        key: Key,
    },
}

impl std::fmt::Debug for Net<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Loopback(_) => f.write_str("Net::Loopback"),
            Self::Udp { server_port, .. } => f
                .debug_struct("Net::Udp")
                .field("server_port", server_port)
                .finish_non_exhaustive(),
        }
    }
}

impl Net<'_> {
    /// Simulated time from [`START`] on loopback; the host's clock on UDP.
    pub fn clock(&self) -> NetClock {
        match self {
            Self::Loopback(_) => NetClock::Simulated { start: START },
            Self::Udp { .. } => NetClock::Wall,
        }
    }

    /// The time a part starts at: [`START`] on loopback, now on UDP.
    fn now(&self) -> NetInstant {
        match self {
            Self::Loopback(_) => START,
            Self::Udp { .. } => NetInstant::now(),
        }
    }

    /// An endpoint on this network: at `port` on loopback, at 127.0.0.1 port 0 on UDP.
    fn bind(&self, desc: EndpointDesc, port: u16) -> Result<Endpoint, PartError> {
        let endpoint = match self {
            Self::Loopback(net) => Endpoint::loopback(desc, net, addr(port))?,
            #[cfg(not(target_arch = "wasm32"))]
            Self::Udp { .. } => Endpoint::bind_udp(desc, addr(0))?,
            // A browser has no UDP: its client is built on its WebTransport endpoint
            // (`ClientPart::build_on`, VER-34).
            #[cfg(target_arch = "wasm32")]
            Self::Udp { .. } => {
                return Err(PartError::Transport(euc_transport::TransportError::Config(
                    "no UDP sockets in a browser".into(),
                )))
            }
        };
        let local = endpoint.local_addr();
        if !local.ip().is_loopback() || !local.is_ipv4() {
            return Err(PartError::NotLoopback(local));
        }
        Ok(endpoint)
    }
}

/// Why a scene part was not built.
#[derive(Debug)]
pub enum PartError {
    Transport(euc_transport::TransportError),
    /// A UDP client part was built without the server's port.
    NoServerPort,
    /// The socket is not on IPv4 loopback.
    NotLoopback(std::net::SocketAddr),
}

impl std::fmt::Display for PartError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Transport(err) => write!(f, "the endpoint did not open: {err}"),
            Self::NoServerPort => f.write_str("a UDP client needs the server's port"),
            Self::NotLoopback(at) => write!(f, "the socket is at {at}, not on 127.0.0.1"),
        }
    }
}

impl std::error::Error for PartError {}

impl From<euc_transport::TransportError> for PartError {
    fn from(err: euc_transport::TransportError) -> Self {
        Self::Transport(err)
    }
}

/// Whether a scene's server and clients install `TickInterpolationPlugin`.
fn tick_interpolation(setup: &Setup) -> bool {
    setup.tick_interpolation || setup.frame_presentation || tick_interpolation_forced()
}

/// A scene's server: its `App` with transport, replication and netcode, its world with a pawn
/// for each client, and what its prediction records. [`Scene`] builds one on loopback; a server
/// process builds one on UDP and steps it on its own.
pub struct ServerPart {
    pub app: App,
    pub world: Arc<Mutex<World>>,
    pub endpoint: Arc<Mutex<Endpoint>>,
    pub records: Records,
    /// Client `i`'s pawn, unowned until something gives it an [`Owner`].
    pub pawns: Vec<Entity>,
    /// The server's replication core, for relevancy checks.
    pub replication: Arc<Mutex<euc_replication::ReplicationServer>>,
    /// The server's netcode, for its per-connection status (NETC-32's confirm counts).
    pub netcode: euc_netcode::NetcodeServer,
}

impl ServerPart {
    /// The server for `clients` clients, with `setup`'s worlds and plugins, on `net`.
    pub fn build(clients: usize, setup: Setup, net: Net<'_>) -> Result<Self, PartError> {
        Self::build_with_session(clients, setup, net, None)
    }

    /// As [`Self::build`], with a session's values applied to the server's endpoint
    /// (`EndpointDesc::apply_session`): `net.trusted_gateways` names the WebTransport gateway a
    /// mixed session's browser clients reach it through (TRAN-41, VER-34).
    pub fn build_with_session(
        clients: usize,
        setup: Setup,
        net: Net<'_>,
        session: Option<&euc_reflect::settings::SessionValues>,
    ) -> Result<Self, PartError> {
        let key = match net {
            Net::Loopback(_) => server_key(),
            Net::Udp { key, .. } => key,
        };
        let mut desc = EndpointDesc::server(PROTOCOL, layout_with(setup.channels), key);
        desc.crypto.cookie_key = Some(match net {
            Net::Loopback(_) => Key::derive("cookie", b"fixed"),
            Net::Udp { key, .. } => Key::derive("euc harness udp cookie", &key.0),
        });
        desc.server_info = u64::from(setup.tick_hz);
        desc.config.server_tick_hz = setup.tick_hz;
        if let Some(burst) = setup.joins_at_once {
            desc.config.handshake_burst = burst;
        }
        if let Some(session) = session {
            desc.apply_session(session)?;
        }
        let endpoint = Arc::new(Mutex::new(net.bind(desc, SERVER_PORT)?));
        let events = Arc::new(Mutex::new(TransportEvents::default()));
        let (mut world, course) = game_world_of(physics_desc_at(setup.tick_hz), None);
        plugin(NetSide::Server).install(&mut world);
        if setup.anim {
            install_anim(&mut world, crate::NetAnimSide::Server);
        }
        if setup.vehicles {
            install_vehicles(&mut world, NetSide::Server, &setup);
        }
        let reg = registry_of(&mut world, setup.anim, setup.vehicles);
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
        let mut server = app_with(setup.server_workers.unwrap_or(0), setup.tick_hz);
        let transport =
            TransportPlugin::new(Arc::clone(&endpoint), Arc::clone(&events), net.clock());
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
            anim_prediction(
                prediction(NetSide::Server, &server_records, setup.before_predict),
                setup.anim,
                NetSide::Server,
                &setup,
            ),
            intent().layout.schema().clone(),
            transport.poll_time(),
            setup
                .server_netcode
                .map_or_else(NetcodeConfig::default, |f| f())
                .with_tick_hz(setup.tick_hz),
        )
        .unwrap();
        let netcode = match setup.host_script {
            None => netcode,
            Some(names_at) => {
                let layout = intent().layout;
                netcode.with_host_input(move |req: &InputRequest, out: &mut InputFrame| {
                    for name in names_at(req.predicted_tick) {
                        out.set_button(layout.button_of(ActionId::from_name(name)).unwrap(), true);
                    }
                    true
                })
            }
        };
        netcode.install(&mut server).unwrap();
        if tick_interpolation(&setup) {
            server
                .add_plugin(&TickInterpolationPlugin::new(Arc::clone(&server_world)))
                .unwrap();
        }
        if let Some(plugins) = setup.server_plugins {
            plugins(&mut server, &replication, &transport);
        }
        run_schedule(&mut server, &server_world);
        Ok(Self {
            app: server,
            world: server_world,
            endpoint,
            records: server_records,
            pawns,
            replication: replication_server,
            netcode: netcode.handle(),
        })
    }

    /// The port the server's endpoint is bound to.
    pub fn port(&self) -> u16 {
        self.endpoint.lock().unwrap().local_addr().port()
    }
}

/// A scene's client: [`ClientPart::build`] makes client `i` of a scene and starts its connect.
pub struct ClientPart;

impl ClientPart {
    /// Client `i` with `setup`'s world, script and plugins, on `net`, connecting to the server
    /// through `conditioner` when one is given. On loopback it connects at [`START`] with
    /// [`token_for`]; on UDP it connects now, to 127.0.0.1 at `server_port`, with a token made
    /// from the session's key.
    pub fn build(
        i: usize,
        setup: Setup,
        net: Net<'_>,
        conditioner: Option<NetConditioner>,
        shake: bool,
    ) -> Result<Client, PartError> {
        let id = i as u64 + 1;
        let token = match net {
            Net::Loopback(_) => token_for(id),
            Net::Udp { server_port, key } => {
                let port = server_port.ok_or(PartError::NoServerPort)?;
                udp_token(&key, port, id, net.now(), 0)
            }
        };
        let endpoint = net.bind(Self::endpoint_desc(&setup, conditioner), 43_000 + i as u16)?;
        Self::build_on(i, setup, endpoint, token, net.now(), net.clock(), shake)
    }

    /// The description of client `i`'s endpoint for `setup`: its channel layout, and
    /// `conditioner` on its link. A host that opens the endpoint itself (a browser's WebTransport
    /// session, VER-34) makes it from this, then calls [`Self::build_on`].
    pub fn endpoint_desc(setup: &Setup, conditioner: Option<NetConditioner>) -> EndpointDesc {
        let mut desc = EndpointDesc::client(PROTOCOL, layout_with(setup.channels));
        desc.conditioner = conditioner;
        desc
    }

    /// Client `i` on an endpoint its host opened ([`Self::endpoint_desc`]), connecting at `now`
    /// with `token`, which its host minted and handed it; the part never sees a session key
    /// (VER-34: a browser client behind the WebTransport gateway, on [`NetClock::Wall`]).
    pub fn build_on(
        i: usize,
        setup: Setup,
        mut endpoint: Endpoint,
        token: ConnectToken,
        now: NetInstant,
        clock: NetClock,
        shake: bool,
    ) -> Result<Client, PartError> {
        endpoint.connect(now, token)?;
        let endpoint = Arc::new(Mutex::new(endpoint));
        let events = Arc::new(Mutex::new(TransportEvents::default()));
        let tick_hz = setup.client_tick_hz.unwrap_or(setup.tick_hz);
        let mut desc = physics_desc_at(tick_hz);
        if setup.client_on_other_step {
            desc.in_house_step = !desc.in_house_step;
            desc.in_house_detection = desc.in_house_step;
        }
        let (mut world, _) = game_world_of(desc, Some(StepMode::External));
        plugin(NetSide::Client).install(&mut world);
        let anim = setup.anim && !setup.anim_server_only;
        if anim {
            install_anim(&mut world, crate::NetAnimSide::Client);
        }
        if setup.vehicles {
            install_vehicles(&mut world, NetSide::Client, &setup);
        }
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
        let reg = registry_of(&mut world, anim, setup.vehicles);
        let world = Arc::new(Mutex::new(world));
        let mut app = app_with(0, tick_hz);
        let transport = TransportPlugin::new(Arc::clone(&endpoint), Arc::clone(&events), clock);
        app.add_plugin(&transport).unwrap();
        let host =
            ReplicationHost::new(Arc::clone(&world), Arc::clone(&endpoint), events, reg).unwrap();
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
        if tick_interpolation(&setup) {
            app.add_plugin(&TickInterpolationPlugin::new(Arc::clone(&world)))
                .unwrap();
        }
        let presented = Presented::default();
        let presented_yaw: Arc<Mutex<Vec<f32>>> = Arc::default();
        if setup.frame_presentation {
            present_each_frame(&mut app, &world, &presented, &presented_yaw, setup.camera);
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
                        let new = t.checked_sub(1).is_none_or(|t| !names_at(t).contains(name));
                        if setup.vehicles && new {
                            out.edges.push(euc_input::ActionEdge {
                                button: b,
                                pressed: true,
                                sub_tick: euc_input::SubTick::default(),
                            });
                        }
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
            .map_or_else(NetcodeConfig::default, |f| f())
            .with_tick_hz(tick_hz);
        if setup.press_views && !setup.press_ignored {
            config.view_press_buttons = intent().press_buttons();
        }
        let netcode = NetcodeClientPlugin::new(
            &replication,
            anim_prediction(
                prediction(NetSide::Client, &records, setup.before_predict),
                setup.anim && !setup.anim_server_only,
                NetSide::Client,
                &setup,
            ),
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
        Ok(Client {
            app,
            _endpoint: endpoint,
            world,
            netcode: netcode.handle(),
            replication: replication.client().unwrap(),
            start,
            record: records.pawns,
            sprint: records.sprint,
            weapons: records.weapons,
            projectiles: records.projectiles,
            receipts,
            presented,
            presented_yaw,
        })
    }
}

pub struct Scene {
    pub _net: LoopbackNet,
    pub server: App,
    pub server_world: Arc<Mutex<World>>,
    pub server_endpoint: Arc<Mutex<Endpoint>>,
    pub server_record: Record,
    pub server_sprint: SprintRecord,
    pub server_weapons: WeaponRecord,
    pub server_projectiles: ProjectileRecord,
    pub clients: Vec<Client>,
    pub pawns: Vec<Entity>,
    pub frames_per_tick: u32,
    /// Frames run since the scene was built; [`now`] is the simulated time they add up to.
    pub frames_run: u64,
    /// The server's tick rate.
    pub tick_hz: u32,
    /// The server's replication core, for relevancy checks.
    pub replication: Arc<Mutex<euc_replication::ReplicationServer>>,
    /// The server's netcode, for its per-connection status (NETC-32's confirm counts).
    pub server_netcode: euc_netcode::NetcodeServer,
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
        let server = ServerPart::build(clients, setup, Net::Loopback(&net))
            .unwrap_or_else(|err| panic!("{err}"));
        let out = (0..clients)
            .map(|i| {
                ClientPart::build(i, setup, Net::Loopback(&net), Some(conditioner(i)), shake)
                    .unwrap_or_else(|err| panic!("{err}"))
            })
            .collect();
        Self {
            _net: net,
            server: server.app,
            server_world: server.world,
            server_endpoint: server.endpoint,
            server_record: server.records.pawns,
            server_sprint: server.records.sprint,
            server_weapons: server.records.weapons,
            server_projectiles: server.records.projectiles,
            clients: out,
            pawns: server.pawns,
            frames_per_tick: setup.frames_per_tick,
            frames_run: 0,
            tick_hz: setup.tick_hz,
            replication: server.replication,
            server_netcode: server.netcode,
        }
    }

    pub fn frame(&mut self) {
        let dt = 1.0 / f64::from(self.tick_hz);
        self.server.step_frames(1, dt);
        let n = self.frames_per_tick.max(1);
        for c in &mut self.clients {
            for _ in 0..n {
                c.app.step_frames(1, dt / f64::from(n));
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
        self.try_connect_and_own_watched(|_| {})
    }

    /// [`Scene::try_connect_and_own`], calling `watch` after each of its frames: the net soak
    /// follows each client's prediction from its first tick (NETC-28).
    pub fn try_connect_and_own_watched(
        &mut self,
        mut watch: impl FnMut(&Self),
    ) -> Result<(), String> {
        for _ in 0..400 {
            if (0..self.clients.len()).all(|i| self.conn(i).is_some()) && self.synced() {
                break;
            }
            self.frames(1);
            watch(self);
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
            watch(self);
        }
        if let Some(i) = (0..self.clients.len()).find(|&i| self.own_pawn(i).is_none()) {
            return Err(format!("client {i} does not predict its pawn"));
        }
        // Let clock sync settle the lead, then start every script a little ahead of the newest
        // predicted tick.
        for _ in 0..180 {
            self.frames(1);
            watch(self);
        }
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

impl Scene {
    /// The ticks both client `i` and the server simulated, with each side's sprint meter of the
    /// client's pawn (GAME-53).
    pub fn shared_sprint(&self, i: usize) -> Vec<(u64, Option<NetSprint>, Option<NetSprint>)> {
        let client = self.clients[i].sprint.lock().unwrap();
        let server = self.server_sprint.lock().unwrap();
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

/// Runs the script and the idle after it.
pub fn run_script(scene: &mut Scene) {
    scene.connect_and_own();
    scene.frames(SCRIPT + 60);
}

/// The scene's simulated time: [`START`] and a tick for every frame run.
pub fn now(scene: &Scene) -> NetInstant {
    START.add_micros(scene.frames_run * 1_000_000 / u64::from(scene.tick_hz))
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

pub use crate::anim::{net_pawn_graph, net_pawn_root_graph, NET_PAWN_GRAPH};
