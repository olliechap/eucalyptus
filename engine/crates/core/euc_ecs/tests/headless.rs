//! A headless world on a kernel app: 10,000 fixed ticks with no window, GPU or audio, and the
//! same state hash from the same seed (ECS-01).
//!
//! The world holds 1,000 moving entities in a box. Each tick one system integrates position by
//! velocity, and another despawns the entities that left the box and spawns replacements
//! through deferred commands, so structural changes are part of every run.

use std::sync::{Arc, Mutex};

use euc_ecs::{Component, Entity, Resource, SystemDesc, World, WorldDesc};
use euc_kernel::{App, AppDesc, AppMode, FramePhase};
use euc_math::{Rng, StreamId};
use serde::{Deserialize, Serialize};

const ENTITIES: usize = 1_000;
const TICK_HZ: u32 = 60;
const HALF_BOX_M: f32 = 50.0;
const MAX_SPEED_M_S: f32 = 8.0;

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
struct Pos(f32, f32);
impl Component for Pos {}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
struct Vel(f32, f32);
impl Component for Vel {}

/// Where new entities come from: the seeded stream, and how many replaced one that left.
struct Spawner {
    rng: Rng,
    respawned: u64,
}
impl Resource for Spawner {}

impl Spawner {
    /// The next entity's position in the box and its velocity.
    fn next(&mut self) -> (Pos, Vel) {
        let mut coord = |scale: f32| (self.rng.f32() * 2.0 - 1.0) * scale;
        let pos = Pos(coord(HALF_BOX_M), coord(HALF_BOX_M));
        let vel = Vel(coord(MAX_SPEED_M_S), coord(MAX_SPEED_M_S));
        (pos, vel)
    }
}

fn spawn(world: &mut World, (pos, vel): (Pos, Vel)) {
    let entity = world.spawn();
    world.insert(entity, pos).unwrap();
    world.insert(entity, vel).unwrap();
}

fn integrate(world: &mut World) {
    let dt = 1.0 / TICK_HZ as f32;
    for entity in world.entities_with_both::<Pos, Vel>() {
        let vel = *world.get::<Vel>(entity).unwrap();
        let pos = world.get_mut::<Pos>(entity).unwrap();
        pos.0 += vel.0 * dt;
        pos.1 += vel.1 * dt;
    }
}

fn respawn_outside(world: &mut World) {
    let outside: Vec<Entity> = world
        .entities_with::<Pos>()
        .into_iter()
        .filter(|entity| {
            let pos = world.get::<Pos>(*entity).unwrap();
            pos.0.abs() > HALF_BOX_M || pos.1.abs() > HALF_BOX_M
        })
        .collect();
    for entity in outside {
        // Structural changes go through the deferred command path, never inside iteration.
        world.defer(move |world| {
            world.despawn(entity).unwrap();
            let spawner = world.resource_mut::<Spawner>().unwrap();
            spawner.respawned += 1;
            let next = spawner.next();
            spawn(world, next);
        });
    }
}

/// A headless world with [`ENTITIES`] entities from `seed`.
fn world(seed: u64) -> World {
    let mut world = World::new(WorldDesc::default());
    world.register_reflected::<Pos>("Pos");
    world.register_reflected::<Vel>("Vel");
    let mut spawner = Spawner {
        rng: Rng::stream(seed, StreamId(1)),
        respawned: 0,
    };
    for _ in 0..ENTITIES {
        let next = spawner.next();
        spawn(&mut world, next);
    }
    world.insert_resource(spawner);
    world.add_system_with(
        SystemDesc {
            name: "headless.integrate",
            reads: &["Vel"],
            writes: &["Pos"],
        },
        integrate,
    );
    world.add_system_after(
        "headless.integrate",
        SystemDesc {
            name: "headless.respawn",
            reads: &["Pos"],
            writes: &[],
        },
        respawn_outside,
    );
    world
}

/// A kernel app in headless mode whose `Tick` phase runs the world's tick schedule.
struct Headless {
    app: App,
    world: Arc<Mutex<World>>,
}

impl Headless {
    fn new(seed: u64, workers: usize) -> Self {
        let mut app = App::new(AppDesc {
            mode: AppMode::Headless,
            workers: Some(workers),
            tick_rate: TICK_HZ,
        })
        .unwrap();
        let world = Arc::new(Mutex::new(world(seed)));
        let ticked = Arc::clone(&world);
        app.frame_loop_mut()
            .add_phase_callback(FramePhase::Tick, 0, "headless.world", move |_| {
                ticked.lock().unwrap().run_fixed_ticks(1);
            });
        Self { app, world }
    }

    fn run(&mut self, ticks: u32) {
        self.app.step_ticks(ticks);
    }

    /// blake3 of the world's binary snapshot.
    fn hash(&self) -> blake3::Hash {
        blake3::hash(&self.world.lock().unwrap().snapshot_binary().unwrap())
    }
}

fn run_hash(seed: u64, ticks: u32) -> blake3::Hash {
    let mut run = Headless::new(seed, 0);
    run.run(ticks);
    run.hash()
}

#[test]
fn headless_world_runs_ten_thousand_ticks() {
    let mut run = Headless::new(7, 0);
    run.run(10_000);
    assert_eq!(run.app.clock().tick().0, 10_000);
    let world = run.world.lock().unwrap();
    assert_eq!(world.alive_count(), ENTITIES);
    // Entities left the box and were replaced, so structural changes were exercised.
    assert!(world.resource::<Spawner>().unwrap().respawned > 100);
}

#[test]
fn same_seed_same_hash() {
    assert_eq!(run_hash(7, 10_000), run_hash(7, 10_000));
}

#[test]
fn different_seed_different_hash() {
    assert_ne!(run_hash(7, 10_000), run_hash(8, 10_000));
}
