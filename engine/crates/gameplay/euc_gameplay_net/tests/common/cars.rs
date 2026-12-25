//! The scene that the vehicle tests share (VEH-17): a floor high above the pawns' course, a
//! platform on it for the pawns, and cars.

#![allow(dead_code)]

use std::collections::BTreeMap;

use super::common::*;
use euc_asset_db::AssetId;
use euc_ecs::{Entity, With, World};
use euc_gameplay_net::{make_networked_vehicle, NetVehicle, NetVehicleStats};
use euc_math::{DVec3, Vec3, WorldPos};
use euc_netcode::PredictionStats;
use euc_physics::{Collider, PhysicsWorld, ShapeRef, Velocity, WorldTransform};
use euc_replication::{NetId, Owner, ReplicationRegistry};
use euc_vehicles::{
    examples, spawn_vehicle, VehicleDesc, VehicleModel, VehicleModels, VehicleSpawn,
};

pub const CAR: AssetId = AssetId(0x1_0000_0000_0000_0007);
/// The vehicles' ground, high above the pawns' course.
pub const FLOOR_Y: f64 = 100.0;

pub fn at(x: f64, y: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(x, FLOOR_Y + y, z))
}

pub fn slab(world: &mut World, place: WorldPos, half: Vec3) -> Entity {
    let e = world.spawn();
    world.insert(e, WorldTransform::at(place)).unwrap();
    world
        .insert(e, Collider::new(ShapeRef::cuboid(half)))
        .unwrap();
    e
}

pub fn car() -> VehicleDesc {
    examples::car().unwrap()
}

pub const BIKE: AssetId = AssetId(0x1_0000_0000_0000_0008);

/// The example motorbike, that shifts by itself: nothing in these scenes shifts for it.
pub fn bike() -> VehicleDesc {
    let mut desc = examples::motorbike().unwrap();
    desc.gearbox.as_mut().unwrap().automatic = true;
    desc
}

/// The ground, a platform for the pawns to stand on, and the car's model.
pub fn stage(world: &mut World) {
    slab(world, at(0.0, -1.0, 0.0), Vec3::new(500.0, 1.0, 500.0));
    slab(world, at(0.0, 9.0, 0.0), Vec3::new(20.0, 1.0, 20.0));
    let models = world.resource_mut::<VehicleModels>().unwrap();
    models.insert(CAR, VehicleModel::new(car()).unwrap());
    models.insert(BIKE, VehicleModel::new(bike()).unwrap());
}

/// A pawn on the platform.
pub fn platform(i: usize) -> (WorldPos, f32) {
    (at(i as f64 * 1.5 - 6.0, 10.0, 0.0), 0.0)
}

/// How high the car's origin rides over the ground.
pub const RIDE_M: f64 = 0.62;

pub fn spawn_car(
    world: &mut World,
    reg: &ReplicationRegistry,
    place: WorldPos,
    speed: f32,
) -> Entity {
    spawn_model(world, reg, CAR, place, speed)
}

pub fn spawn_model(
    world: &mut World,
    reg: &ReplicationRegistry,
    model: AssetId,
    place: WorldPos,
    speed: f32,
) -> Entity {
    let spawn = VehicleSpawn {
        velocity: Velocity {
            linear: Vec3::new(0.0, 0.0, -speed),
            angular: Vec3::ZERO,
        },
        ..VehicleSpawn::at(model, place)
    };
    let e = spawn_vehicle(world, &spawn).unwrap();
    make_networked_vehicle(world, e, reg.class("vehicle").unwrap()).unwrap();
    e
}

/// A car for each pawn, side by side.
pub fn cars(world: &mut World, reg: &ReplicationRegistry, pawns: &[Entity]) {
    stage(world);
    for i in 0..pawns.len() {
        spawn_car(world, reg, at(30.0 + 6.0 * i as f64, RIDE_M, 0.0), 0.0);
    }
}

pub fn driving(script_for: fn(usize, u64) -> &'static [&'static str]) -> Setup {
    Setup {
        vehicles: true,
        script_for: Some(script_for),
        place: Some(platform),
        server: cars,
        client: stage,
        ..Setup::pawn()
    }
}

/// The same with a motorbike.
pub fn riding(script_for: fn(usize, u64) -> &'static [&'static str]) -> Setup {
    Setup {
        server: |world, reg, _| {
            stage(world);
            spawn_model(world, reg, BIKE, at(30.0, 0.66, 0.0), 0.0);
        },
        ..driving(script_for)
    }
}

/// Off the line, a bend each way, the brake, and on.
pub fn drive(_: usize, t: u64) -> &'static [&'static str] {
    match t {
        0..120 => &["slot_1"],
        120..180 => &["slot_1", "aim"],
        180..260 => &["slot_1", "reload"],
        260..300 => &["slot_2"],
        300..340 => &["slot_2", "aim"],
        340..460 => &["slot_1"],
        _ => &["slot_2"],
    }
}

pub fn vehicles(world: &mut World) -> Vec<Entity> {
    let mut out: Vec<Entity> = world
        .query_filtered::<Entity, With<NetVehicle>>()
        .iter(world)
        .collect();
    out.sort_unstable_by_key(|e| e.to_bits());
    out
}

/// Client `i`'s entity for a server's.
pub fn here(scene: &Scene, i: usize, server: Entity) -> Option<Entity> {
    let id = *scene.server_world.lock().unwrap().get::<NetId>(server)?;
    let mut w = scene.clients[i].world.lock().unwrap();
    w.query::<(Entity, &NetId)>()
        .iter(&w)
        .find(|(_, n)| **n == id)
        .map(|(e, _)| e)
}

pub fn own(scene: &Scene, i: usize, vehicle: Entity) {
    let conn = scene.conn(i).unwrap();
    let mut w = scene.server_world.lock().unwrap();
    w.insert(vehicle, Owner(conn)).unwrap();
}

/// What both sides had of a vehicle, tick by tick.
#[derive(Default)]
pub struct Log {
    pub server: BTreeMap<u64, NetVehicle>,
    /// As first predicted.
    pub client: BTreeMap<u64, NetVehicle>,
    pub corrections: Vec<(u64, f32)>,
    rollbacks: Option<u64>,
}

impl Log {
    pub fn frame(&mut self, scene: &mut Scene, i: usize, vehicle: Entity) {
        scene.frame();
        self.look(scene, i, vehicle);
    }

    /// Notes what the last frame left.
    pub fn look(&mut self, scene: &Scene, i: usize, vehicle: Entity) {
        let state = *scene
            .server_world
            .lock()
            .unwrap()
            .get::<NetVehicle>(vehicle)
            .unwrap();
        self.server.insert(server_tick(scene), state);
        let before = self
            .rollbacks
            .replace(scene.rollbacks(i))
            .unwrap_or_default();
        let Some(e) = here(scene, i, vehicle) else {
            return;
        };
        let (tick, now, count, size) = scene.clients[i]
            .netcode
            .inspect(|p, _, _| {
                let tick = p.newest_tick().unwrap_or(0);
                let size = p.last_report().max_position_error_m;
                (
                    tick,
                    p.predicted_at::<NetVehicle>(e, tick),
                    p.stats().rollbacks,
                    size,
                )
            })
            .unwrap();
        if let Some(now) = now {
            self.client.insert(tick, now);
        }
        if count != before {
            self.corrections.push((tick, size));
        }
    }

    /// The furthest apart from `from` on, in metres and degrees.
    pub fn apart(&self, from: u64) -> (f32, f32) {
        let mut most = (0.0f32, 0.0f32);
        for (tick, c) in self.client.range(from..) {
            let Some(s) = self.server.get(tick) else {
                continue;
            };
            let (d, a) = difference(c, s);
            most = (most.0.max(d), most.1.max(a));
        }
        most
    }
}

pub fn stats(scene: &Scene, i: usize) -> NetVehicleStats {
    let w = scene.clients[i].world.lock().unwrap();
    *w.resource::<NetVehicleStats>().unwrap()
}

pub fn clean(latency_ms: f32) -> Link {
    Link {
        latency_ms,
        loss: 0.0,
    }
}

/// Client `i`'s prediction totals.
pub fn totals(scene: &Scene, i: usize) -> PredictionStats {
    scene.clients[i]
        .netcode
        .inspect(|p, _, _| p.stats().clone())
        .unwrap()
}

/// What client `i` last predicted of a server's vehicle, and what the server had at that tick.
/// Steps the server up to it.
pub fn now_apart(scene: &mut Scene, log: &mut Log, i: usize, vehicle: Entity) -> (f32, f32) {
    let (&tick, _) = log.client.last_key_value().expect("it was predicted");
    let mine = log.client[&tick];
    for _ in 0..120 {
        if server_tick(scene) >= tick {
            break;
        }
        log.frame(scene, i, vehicle);
    }
    let theirs = log.server[&tick];
    difference(&mine, &theirs)
}

/// In metres and degrees.
pub fn difference(a: &NetVehicle, b: &NetVehicle) -> (f32, f32) {
    (
        a.position().relative_to(b.position()).length(),
        euc_math::quant::quat_angle_degrees(a.rotation(), b.rotation()),
    )
}

/// Moves the server's body of a vehicle and tells nobody.
pub fn shove(scene: &Scene, vehicle: Entity, by: Vec3, faster: Vec3) {
    let mut w = scene.server_world.lock().unwrap();
    let physics = w.resource_mut::<PhysicsWorld>().unwrap();
    let body = physics.body_of(vehicle).unwrap();
    let (at, rotation) = physics.body_pose(body).unwrap();
    let (linear, angular) = physics.body_velocity(body).unwrap();
    physics
        .teleport_body(body, at.offset(by), rotation)
        .unwrap();
    physics
        .set_velocity(body, linear + faster, angular)
        .unwrap();
}

/// The one car of a scene with one client, driven by it.
pub fn drive_alone(link: Link, setup: Setup) -> (Scene, Entity, Log) {
    let mut scene = Scene::with(1, link, false, setup);
    scene.connect_and_own();
    let car = vehicles(&mut scene.server_world.lock().unwrap())[0];
    own(&scene, 0, car);
    (scene, car, Log::default())
}

/// Frames of a drive, logged.
pub fn run(scene: &mut Scene, log: &mut Log, vehicle: Entity, frames: u64) {
    for _ in 0..frames {
        log.frame(scene, 0, vehicle);
    }
}

/// Client `i` has no pawn of its own any more, so that it sees from the vehicle it drives, and
/// what is near that comes to it at its full rate.
pub fn leave_pawn(scene: &Scene, i: usize) {
    let mut w = scene.server_world.lock().unwrap();
    w.remove::<Owner>(scene.pawns[i]).unwrap();
}
