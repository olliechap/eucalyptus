//! A recorded drive, and a world to watch it in: the scene of `euc_gameplay_net`'s seat tests.

#![allow(dead_code)]

use std::sync::OnceLock;

pub mod common {
    pub use euc_gameplay_net::harness::*;
}
#[path = "../../../euc_gameplay_net/tests/common/cars.rs"]
pub mod cars;
#[path = "../../../euc_gameplay_net/tests/common/rides.rs"]
pub mod rides;

use cars::*;
use common::*;
use euc_ecs::{Entity, World};
use euc_gameplay::camera::{
    ActiveView, CameraParams, CameraView, FreeCameraInput, ViewArbiter, ViewCandidate, ViewKind,
};
use euc_gameplay::{CameraPresentation, FramePresenter};
use euc_gameplay_net::{place_networked_vehicle, NetPawn};
use euc_gameplay_replay::ReplayViewer;
use euc_kernel::TickClock;
use euc_math::WorldPos;
use euc_netcode::mark_teleport;
use euc_physics::{publish_tick_alpha, Velocity, WorldTransform};
use euc_replication::{NetEntity, NetId, NetReplicate};
use euc_vehicles::{spawn_vehicle, VehicleSpawn};
use rides::*;

/// Ticks between keyframes.
pub const CHUNK: u32 = 120;
/// What the server does, in ticks after the recording started.
pub const PUT: u64 = 420;
pub const LATE: u64 = 450;
pub const END: u64 = 540;

/// Both get in, one drives, brakes, and both get out and walk.
fn drive_out(_: usize, t: u64) -> &'static [&'static str] {
    match t {
        10..14 => &["use"],
        60..150 => &["slot_1"],
        150..260 => &["slot_2"],
        270..274 => &["use"],
        340..380 => &["move_forward"],
        _ => &[],
    }
}

pub fn setup() -> Setup {
    riding_along(drive_out)
}

pub struct Recorded {
    pub file: Vec<u8>,
    /// By tick from the first: where the pawns and the car stood on the server.
    pub places: Vec<[WorldPos; 3]>,
}

/// The file every test here plays: a keyframe every [`CHUNK`] ticks. At [`PUT`] the server puts the
/// first pawn and the car somewhere else, and at [`LATE`] a second car comes.
pub fn recorded() -> &'static Recorded {
    static FILE: OnceLock<Recorded> = OnceLock::new();
    FILE.get_or_init(|| {
        let mut ride = Ride::new(2, clean(0.0), setup());
        let writer = record_replay(&ride.scene, CHUNK);
        let mut places = Vec::new();
        for frame in 0..END {
            if frame == PUT {
                ride.server(|w| {
                    let pawn = ride.pawn(0);
                    let mut is = *w.get::<NetPawn>(pawn).unwrap();
                    (is.x, is.z) = (-30.0, -30.0);
                    w.insert(pawn, is).unwrap();
                    w.insert(pawn, WorldTransform::at(at(-30.0, 0.0, -30.0)))
                        .unwrap();
                    mark_teleport(w, pawn);
                    let there = WorldTransform::at(at(60.0, RIDE_M, 60.0));
                    place_networked_vehicle(w, ride.car, there, Velocity::default()).unwrap();
                });
            }
            if frame == LATE {
                ride.server(|w| {
                    let class = w.get::<NetReplicate>(ride.car).unwrap().class;
                    let spawn = VehicleSpawn::at(CAR, at(20.0, RIDE_M, 20.0));
                    let car = spawn_vehicle(w, &spawn).unwrap();
                    euc_gameplay_net::make_networked_vehicle(w, car, class).unwrap();
                });
            }
            ride.scene.frame();
            places.push(ride.server(|w| {
                [ride.pawn(0), ride.pawn(1), ride.car]
                    .map(|e| w.get::<WorldTransform>(e).unwrap().position)
            }));
        }
        let file = writer.finish(&ride.scene);
        Recorded { file, places }
    })
}

/// A game that watches the file: its world, its loop and its viewer.
pub struct Watching {
    pub play: Playback,
    pub viewer: ReplayViewer,
    pub presenter: FramePresenter,
    pub clock: TickClock,
    pub input: FreeCameraInput,
    /// The game's own camera, that has the view without the viewer.
    pub own: Entity,
    pub ran: u32,
}

pub fn ready(world: &mut World) -> Entity {
    world.insert_resource(ViewArbiter::default());
    world.insert_resource(CameraPresentation::Frame);
    let own = world.spawn();
    world
        .insert(own, ViewCandidate::new(ViewKind::Gameplay))
        .unwrap();
    let view = CameraView::looking_at(at(0.0, 50.0, 0.0), at(0.0, 0.0, -1.0), 60.0);
    world.insert(own, view).unwrap();
    own
}

impl Watching {
    pub fn new() -> Self {
        Self::of(recorded().file.clone())
    }

    pub fn of(file: Vec<u8>) -> Self {
        Self::playing(Playback::new(&setup(), file))
    }

    pub fn playing(play: Playback) -> Self {
        let mut w = play.world.lock().unwrap();
        let own = ready(&mut w);
        let viewer = ReplayViewer::new(&mut w, play.player.clone(), CameraParams::default());
        drop(w);
        Self {
            play,
            viewer: viewer.unwrap(),
            presenter: FramePresenter::new(),
            clock: TickClock::new(HZ).unwrap(),
            input: FreeCameraInput::default(),
            own,
            ran: 0,
        }
    }

    /// One frame of `dt` seconds, as the guide has it.
    pub fn frame_of(&mut self, dt: f64) {
        let due = self.clock.advance(dt);
        self.ran = self.viewer.ticks(due);
        self.play.app.step_ticks(self.ran);
        let mut w = self.play.world.lock().unwrap();
        publish_tick_alpha(&mut w, self.clock.alpha(), self.ran, due);
        self.viewer
            .update(&mut w, &mut self.presenter, &self.input, dt as f32);
    }

    pub fn frame(&mut self) {
        self.frame_of(DT);
    }

    pub fn frames(&mut self, n: u32) {
        for _ in 0..n {
            self.frame();
        }
    }

    pub fn world<R>(&self, f: impl FnOnce(&mut World) -> R) -> R {
        f(&mut self.play.world.lock().unwrap())
    }

    pub fn active(&self) -> ActiveView {
        self.world(|w| *w.resource::<ActiveView>().unwrap())
    }

    pub fn entity(&self, id: NetEntity) -> Option<Entity> {
        self.play.player.lock().unwrap().client().map().entity(id)
    }

    /// The state that the file holds, as the client has it.
    pub fn state(&self) -> euc_replication::ReplicatedState {
        let player = self.play.player.lock().unwrap();
        self.world(|w| player.client().state(w))
    }

    /// Every vehicle by its id, in order.
    pub fn cars(&self) -> Vec<NetEntity> {
        let mut cars: Vec<NetEntity> = self.world(|w| {
            let cars = vehicles(w);
            cars.iter().map(|e| w.get::<NetId>(*e).unwrap().0).collect()
        });
        cars.sort_unstable();
        cars
    }

    pub fn go(&mut self, tick: u64) {
        self.viewer.seek(tick);
        self.frame();
    }
}
