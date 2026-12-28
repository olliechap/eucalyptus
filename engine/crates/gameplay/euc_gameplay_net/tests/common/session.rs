//! A game with no network (GAME-79): the seat tests' cars, a script that plays it, and a file of it.
//! Shared with `euc_gameplay_replay`'s tests.

#![allow(dead_code)]

use std::sync::{Arc, Mutex};

use super::cars::*;
use super::common::*;
use euc_ecs::{Entity, World};
use euc_gameplay::{
    seats_of, spawn_player, CombatPlugin, ControllerInput, ControllerKind, MoveIntent,
    MovementParams, PlayerId, SeatFit,
};
use euc_gameplay_net::{
    make_networked, make_networked_vehicle, record_pawn, record_vehicle, NetSide, NetVehiclePlugin,
    SessionRecordPlugin,
};
use euc_kernel::App;
use euc_math::{Vec2, WorldPos};
use euc_physics::{TickInterpolationPlugin, Velocity, WorldTransform};
use euc_replication::{
    NetClass, NetClassDesc, NetRole, RecorderPlugin, ReplayDesc, ReplayPlayer, ReplaySource,
    ReplicationConfig, ReplicationHost, ReplicationPlugin, ReplicationRecorder,
    ReplicationRegistry, ReplicationRegistryBuilder, WhenBehind,
};
use euc_transport::{Endpoint, EndpointDesc, LoopbackNet, TransportEvents};
use euc_vehicles::{spawn_vehicle, VehicleInput, VehicleSpawn, VehiclesPlugin};

pub type Extra = fn(&mut ReplicationRegistryBuilder);

pub fn nothing(_: &mut ReplicationRegistryBuilder) {}

/// How a [`Session`]'s world is made.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    /// The game alone.
    Bare,
    /// With [`SessionRecordPlugin`] and a recorder.
    Recordable,
    /// The control: the game's world made a server's.
    Server,
}

/// The same registration for the game's world and for the one that watches.
pub fn session_registry(world: &mut World, extra: Extra) -> Arc<ReplicationRegistry> {
    let mut b = ReplicationRegistry::builder();
    SessionRecordPlugin::register_replication(&mut b).unwrap();
    extra(&mut b);
    b.register_class(NetClassDesc::new("pawn", 150.0)).unwrap();
    b.register_class(NetClassDesc::new("vehicle", 400.0))
        .unwrap();
    Arc::new(b.finish(world).unwrap())
}

pub struct Session {
    pub kind: Kind,
    pub app: App,
    pub world: Arc<Mutex<World>>,
    pub registry: Arc<ReplicationRegistry>,
    pub recorder: Option<Arc<Mutex<ReplicationRecorder>>>,
}

impl Session {
    pub fn new(kind: Kind) -> Self {
        Self::with(kind, false, nothing)
    }

    /// `drawn`: with tick interpolation, as a game that draws has.
    pub fn with(kind: Kind, drawn: bool, extra: Extra) -> Self {
        let (mut world, _) = game_world(None);
        VehiclesPlugin.install(&mut world).unwrap();
        CombatPlugin.install(&mut world);
        // It puts riders on their seats where no network does.
        euc_animation::AnimationPlugin::default().install(&mut world);
        stage(&mut world);
        match kind {
            Kind::Bare => {}
            Kind::Recordable => SessionRecordPlugin.install(&mut world).unwrap(),
            Kind::Server => {
                plugin(NetSide::Server).install(&mut world);
                NetVehiclePlugin::new(NetSide::Server, vehicle_intent(false)).install(&mut world);
            }
        }
        let registry = session_registry(&mut world, extra);
        let world = Arc::new(Mutex::new(world));
        let mut app = app();
        let recorder = (kind == Kind::Recordable).then(|| {
            let config = ReplicationConfig::default();
            let recorder = ReplicationRecorder::new(Arc::clone(&registry), &config).unwrap();
            let plugin = RecorderPlugin::new(Arc::clone(&world), recorder);
            app.add_plugin(&plugin).unwrap();
            plugin.recorder()
        });
        if drawn {
            app.add_plugin(&TickInterpolationPlugin::new(Arc::clone(&world)))
                .unwrap();
        }
        run_schedule(&mut app, &world);
        Self {
            kind,
            app,
            world,
            registry,
            recorder,
        }
    }

    pub fn world<R>(&self, f: impl FnOnce(&mut World) -> R) -> R {
        f(&mut self.world.lock().unwrap())
    }

    fn class(&self, name: &str) -> NetClass {
        self.registry.class(name).unwrap()
    }

    /// A player: controller and pawn.
    pub fn player(&self, at: WorldPos, yaw: f32) -> (Entity, Entity) {
        let (controller, pawn) = self.unnamed_player(at, yaw);
        self.name_pawn(pawn);
        (controller, pawn)
    }

    /// Records the pawn, or makes it networked.
    pub fn name_pawn(&self, pawn: Entity) {
        let class = self.class("pawn");
        self.world(|w| match self.kind {
            Kind::Bare => {}
            Kind::Recordable => record_pawn(w, pawn, class).unwrap(),
            Kind::Server => make_networked(w, pawn, class).unwrap(),
        });
    }

    /// Records the car, or makes it networked.
    pub fn name_car(&self, car: Entity) {
        let class = self.class("vehicle");
        self.world(|w| match self.kind {
            Kind::Bare => {}
            Kind::Recordable => record_vehicle(w, car, class).unwrap(),
            Kind::Server => make_networked_vehicle(w, car, class).unwrap(),
        });
    }

    /// A player that the game has not named to the recording.
    pub fn unnamed_player(&self, at: WorldPos, yaw: f32) -> (Entity, Entity) {
        self.world(|w| {
            let n = w.query::<Entity>().iter(w).count() as u64;
            let params = MovementParams::default();
            let made = spawn_player(w, PlayerId(n), ControllerKind::LocalHuman, params, at, yaw);
            made.unwrap()
        })
    }

    /// A car with seats, that points down -Z.
    pub fn car(&self, at: WorldPos, speed: f32) -> Entity {
        let car = self.unnamed_car(at, speed);
        self.name_car(car);
        car
    }

    pub fn unnamed_car(&self, at: WorldPos, speed: f32) -> Entity {
        self.world(|w| {
            let spawn = VehicleSpawn {
                velocity: Velocity {
                    linear: euc_math::Vec3::new(0.0, 0.0, -speed),
                    angular: euc_math::Vec3::ZERO,
                },
                ..VehicleSpawn::at(CAR, at)
            };
            let e = spawn_vehicle(w, &spawn).unwrap();
            w.insert(e, seats_of(&car(), &SeatFit::default())).unwrap();
            e
        })
    }

    pub fn start(&self, desc: ReplayDesc) -> ReplayBytes {
        let file = ReplayBytes::default();
        let recorder = self.recorder.as_ref().unwrap();
        let out = Box::new(file.clone());
        recorder.lock().unwrap().start(desc, out).unwrap();
        file
    }

    /// Starts a file with a keyframe every `chunk` ticks.
    pub fn record(&self, chunk: u32) -> ReplayBytes {
        let mut desc = ReplayDesc::new(79);
        desc.when_behind = WhenBehind::Wait;
        desc.chunk_ticks = Some(chunk);
        self.start(desc)
    }

    pub fn finish(&self, file: ReplayBytes) -> Vec<u8> {
        let recorder = self.recorder.as_ref().unwrap();
        recorder.lock().unwrap().finish().unwrap().unwrap();
        file.take()
    }

    pub fn tick(&mut self) {
        self.app.step_ticks(1);
    }

    pub fn ticks(&mut self, n: u32) {
        self.app.step_ticks(n);
    }

    pub fn place(&self, e: Entity) -> WorldTransform {
        self.world(|w| *w.get::<WorldTransform>(e).unwrap())
    }
}

pub fn drive_car(world: &mut World, car: Entity, throttle: f32, brake: f32, steer: f32) {
    if let Some(input) = world.get_mut::<VehicleInput>(car) {
        *input = VehicleInput {
            throttle,
            brake,
            steer,
            ..VehicleInput::default()
        };
    }
}

pub fn walk(world: &mut World, controller: Entity, yaw: f32, forward: f32) {
    let intent = MoveIntent {
        move_axis: Vec2::new(0.0, forward),
        ..MoveIntent::idle_at(yaw)
    };
    world.insert(controller, ControllerInput(intent)).unwrap();
}

/// A world that plays `file`, with the registration that wrote it.
pub fn watch(file: Vec<u8>, extra: Extra) -> Playback {
    let (mut world, _) = game_world(None);
    plugin(NetSide::Client).install(&mut world);
    VehiclesPlugin.install(&mut world).unwrap();
    NetVehiclePlugin::new(NetSide::Client, vehicle_intent(false)).install(&mut world);
    CombatPlugin.install(&mut world);
    stage(&mut world);
    let registry = session_registry(&mut world, extra);
    let world = Arc::new(Mutex::new(world));
    let desc = EndpointDesc::client(PROTOCOL, layout());
    let endpoint = Endpoint::loopback(desc, &LoopbackNet::new(), addr(43_901)).unwrap();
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
    let player: Arc<Mutex<ReplayPlayer>> = replication.player().unwrap();
    player
        .lock()
        .unwrap()
        .open(ReplaySource::Bytes(file.into()))
        .unwrap();
    Playback { app, world, player }
}
