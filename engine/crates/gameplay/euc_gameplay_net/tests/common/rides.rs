//! The scene that the seat tests share (GAME-73): a car with seats, and players at its doors.

#![allow(dead_code)]

use std::f32::consts::FRAC_PI_2;

use super::cars::*;
use super::common::*;
use euc_ecs::{Entity, World};
use euc_gameplay::{
    seats_of, CombatPlugin, InteractAction, Interactable, Interactor, Mountable, Riding, SeatFit,
};
use euc_math::WorldPos;
use euc_physics::{drawn_transform, Velocity};
use euc_reflect::LocKey;
use euc_replication::{Owner, ReplicationRegistry};

pub type Script = fn(usize, u64) -> &'static [&'static str];

/// Beside the car's doors: the driver's on its left, a passenger's on its right.
pub fn doors(i: usize) -> (WorldPos, f32) {
    let x = if i == 0 { 28.4 } else { 31.6 };
    let yaw = if i == 0 { -FRAC_PI_2 } else { FRAC_PI_2 };
    (at(x, 0.0, 0.0), yaw)
}

/// The course, and pawns that use what they look at.
pub fn using(world: &mut World) {
    stage(world);
    CombatPlugin.install(world);
}

pub fn open_car(world: &mut World, reg: &ReplicationRegistry, pawns: &[Entity]) {
    using(world);
    park_car(world, reg, pawns);
}

/// A car with seats, and pawns that may use it.
pub fn park_car(world: &mut World, reg: &ReplicationRegistry, pawns: &[Entity]) {
    let vehicle = spawn_car(world, reg, at(30.0, RIDE_M, 0.0), 0.0);
    world
        .insert(vehicle, seats_of(&car(), &SeatFit::default()))
        .unwrap();
    let door = Interactable {
        prompt: LocKey::from_id("vehicle.enter"),
        hold_secs: 0.0,
        range_m: 3.0,
        required_tags: Vec::new(),
        action: InteractAction::Use,
        enabled: true,
    };
    world.insert(vehicle, door).unwrap();
    for &pawn in pawns {
        // It looks straight ahead, and the seat is lower.
        let interactor = Interactor {
            focus_cos: 0.5,
            ..Interactor::default()
        };
        world.insert(pawn, interactor).unwrap();
    }
}

pub fn riding_along(script_for: Script) -> Setup {
    Setup {
        server: open_car,
        client: using,
        place: Some(doors),
        ..driving(script_for)
    }
}

pub fn seated(world: &World, pawn: Entity) -> Option<(Entity, u8)> {
    let riding = world.get::<Riding>(pawn)?;
    Some((riding.mount, riding.seat))
}

/// How far a client draws `pawn` from its seat in `vehicle`, both the server's.
pub fn off_seat(scene: &Scene, i: usize, pawn: Entity, vehicle: Entity) -> Option<f32> {
    let (pawn, vehicle) = (here(scene, i, pawn)?, here(scene, i, vehicle)?);
    let w = scene.clients[i].world.lock().unwrap();
    let (_, seat) = seated(&w, pawn)?;
    let offset = w.get::<Mountable>(vehicle)?.seats[usize::from(seat)].offset;
    let (is, on) = (drawn_transform(&w, pawn)?, drawn_transform(&w, vehicle)?);
    let want = on.position.offset(on.rotation.rotate(offset.translation));
    Some(is.position.relative_to(want).length())
}

pub struct Ride {
    pub scene: Scene,
    pub car: Entity,
}

impl Ride {
    pub fn new(clients: usize, link: Link, setup: Setup) -> Self {
        let mut scene = Scene::with(clients, link, false, setup);
        scene.connect_and_own();
        let car = vehicles(&mut scene.server_world.lock().unwrap())[0];
        Self { scene, car }
    }

    pub fn server<R>(&self, f: impl FnOnce(&mut World) -> R) -> R {
        f(&mut self.scene.server_world.lock().unwrap())
    }

    pub fn pawn(&self, i: usize) -> Entity {
        self.scene.pawns[i]
    }

    pub fn rides(&self, i: usize) -> Option<u8> {
        self.server(|w| seated(w, self.pawn(i)).map(|(_, seat)| seat))
    }

    pub fn owner(&self) -> Option<usize> {
        let owner = self.server(|w| w.get::<Owner>(self.car).copied())?;
        (0..self.scene.clients.len()).find(|&i| self.scene.conn(i) == Some(owner.0))
    }

    pub fn speed(&self) -> f32 {
        self.server(|w| w.get::<Velocity>(self.car).unwrap().linear.length())
    }
}
