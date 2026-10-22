//! Parallel waves on kernel jobs (ECS-04).
//!
//! The ECS-01 world (moving entities in a box, respawned through commands when they leave it)
//! is built here from function systems, with two more systems that share its first wave, so a
//! parallel run really runs systems at once.

use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

use euc_ecs::{
    Commands, Component, Entity, ExecutorMode, Query, Res, ResMut, Resource, World, WorldDesc,
};
use euc_kernel::JobSystem;
use euc_math::{Rng, StreamId};
use serde::{Deserialize, Serialize};

const ENTITIES: usize = 1_000;
const TICKS: u32 = 300;
const DT: f32 = 1.0 / 60.0;
const HALF_BOX_M: f32 = 50.0;
const MAX_SPEED_M_S: f32 = 8.0;

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
struct Pos(f32, f32);
impl Component for Pos {}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
struct Vel(f32, f32);
impl Component for Vel {}

/// The direction of travel, kept by a system that shares the first wave with `integrate`.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
struct Heading(f32);
impl Component for Heading {}

struct Spawner {
    rng: Rng,
    respawned: u64,
}
impl Resource for Spawner {}

impl Spawner {
    fn next(&mut self) -> (Pos, Vel) {
        let mut coord = |scale: f32| (self.rng.f32() * 2.0 - 1.0) * scale;
        let pos = Pos(coord(HALF_BOX_M), coord(HALF_BOX_M));
        let vel = Vel(coord(MAX_SPEED_M_S), coord(MAX_SPEED_M_S));
        (pos, vel)
    }
}

/// What `census` counts each run, the third system in the first wave.
#[derive(Default)]
struct Census {
    runs: u64,
    moving: u64,
}
impl Resource for Census {}

fn spawn(world: &mut World, (pos, vel): (Pos, Vel)) {
    let entity = world.spawn();
    world.insert(entity, pos).unwrap();
    world.insert(entity, vel).unwrap();
    world.insert(entity, Heading(0.0)).unwrap();
}

fn integrate(mut bodies: Query<(&mut Pos, &Vel)>) {
    for (pos, vel) in bodies.iter_mut() {
        pos.0 += vel.0 * DT;
        pos.1 += vel.1 * DT;
    }
}

fn steer(mut bodies: Query<(&mut Heading, &Vel)>) {
    for (heading, vel) in bodies.iter_mut() {
        heading.0 = vel.1.atan2(vel.0);
    }
}

fn census(bodies: Query<&Vel>, mut census: ResMut<Census>) {
    census.runs += 1;
    census.moving += bodies.iter().filter(|vel| vel.0 != 0.0).count() as u64;
}

fn respawn(bodies: Query<(Entity, &Pos)>, mut commands: Commands) {
    for (entity, pos) in bodies.iter() {
        if pos.0.abs() > HALF_BOX_M || pos.1.abs() > HALF_BOX_M {
            commands.push(move |world| {
                world.despawn(entity).unwrap();
                let spawner = world.resource_mut::<Spawner>().unwrap();
                spawner.respawned += 1;
                let next = spawner.next();
                spawn(world, next);
            });
        }
    }
}

fn world(seed: u64) -> World {
    let mut world = World::new(WorldDesc::default());
    world.register_reflected::<Pos>("Pos");
    world.register_reflected::<Vel>("Vel");
    world.register_reflected::<Heading>("Heading");
    let mut spawner = Spawner {
        rng: Rng::stream(seed, StreamId(1)),
        respawned: 0,
    };
    for _ in 0..ENTITIES {
        let next = spawner.next();
        spawn(&mut world, next);
    }
    world.insert_resource(spawner);
    world.insert_resource(Census::default());
    world.add_fn_system(integrate).unwrap();
    world.add_fn_system(steer).unwrap();
    world.add_fn_system(census).unwrap();
    world.add_fn_system(respawn).unwrap();
    world
}

/// The snapshot hash, respawn count and census after [`TICKS`] runs.
fn run(world: &mut World) -> (blake3::Hash, u64, u64) {
    world.run_fixed_ticks(TICKS);
    let respawned = world.resource::<Spawner>().unwrap().respawned;
    let moving = world.resource::<Census>().unwrap().moving;
    (
        blake3::hash(&world.snapshot_binary().unwrap()),
        respawned,
        moving,
    )
}

#[test]
fn parallel_and_deterministic_give_same_snapshot() {
    let mut reference = world(11);
    let expected = run(&mut reference);
    assert!(expected.1 > 0, "entities left the box and were respawned");
    for workers in [1, 2, 8] {
        let mut parallel = world(11);
        parallel.set_executor(ExecutorMode::Parallel);
        parallel.set_job_system(Arc::new(JobSystem::new(workers)));
        assert_eq!(run(&mut parallel), expected, "{workers} workers");
        assert_eq!(
            parallel.last_plan()[0],
            ["integrate", "steer", "census"],
            "three systems share the first wave"
        );
    }
}

/// Two systems that each wait for the other to arrive.
struct Rendezvous {
    arrived: Mutex<u32>,
    all_here: Condvar,
    missed: AtomicBool,
}
impl Resource for Rendezvous {}

impl Rendezvous {
    fn meet(&self) {
        let mut arrived = self.arrived.lock().unwrap();
        *arrived += 1;
        self.all_here.notify_all();
        let (arrived, wait) = self
            .all_here
            .wait_timeout_while(arrived, Duration::from_secs(5), |arrived| *arrived < 2)
            .unwrap();
        if wait.timed_out() && *arrived < 2 {
            self.missed.store(true, Ordering::Relaxed);
        }
    }
}

fn meet_left(rendezvous: Res<Rendezvous>, _: Query<&Pos>) {
    rendezvous.meet();
}

fn meet_right(rendezvous: Res<Rendezvous>, _: Query<&Vel>) {
    rendezvous.meet();
}

#[test]
fn wave_systems_overlap_in_time() {
    let mut world = World::new(WorldDesc::default());
    world.insert_resource(Rendezvous {
        arrived: Mutex::new(0),
        all_here: Condvar::new(),
        missed: AtomicBool::new(false),
    });
    world.add_fn_system(meet_left).unwrap();
    world.add_fn_system(meet_right).unwrap();
    world.set_executor(ExecutorMode::Parallel);
    world.set_job_system(Arc::new(JobSystem::new(2)));
    world.run_schedule();
    assert_eq!(world.last_plan(), [vec!["meet_left", "meet_right"]]);
    let rendezvous = world.resource::<Rendezvous>().unwrap();
    assert!(
        !rendezvous.missed.load(Ordering::Relaxed),
        "each system waited 5 s for the other: they did not run at once"
    );
}

fn explode(_: Query<&Pos>) {
    panic!("boom");
}

fn bystander(_: Query<&Pos>) {}

#[test]
fn panicking_system_reports_name() {
    for mode in [ExecutorMode::Parallel, ExecutorMode::Deterministic] {
        let mut world = World::new(WorldDesc::default());
        world.add_fn_system(bystander).unwrap();
        world.add_fn_system(explode).unwrap();
        world.set_executor(mode);
        world.set_job_system(Arc::new(JobSystem::new(2)));
        let payload = catch_unwind(AssertUnwindSafe(|| world.run_schedule())).unwrap_err();
        let message = payload
            .downcast_ref::<String>()
            .cloned()
            .unwrap_or_default();
        assert_eq!(message, "system explode panicked: boom", "{mode:?}");
    }
}
