//! VEH-17: `gameplay_net.vehicles` and `gameplay_net.vehicles_store` allocate nothing in steady
//! state, on either side, in a tick predicted for the first time or simulated again.
//!
//! One client drives, once with its pawn beside the car and once in its seat (GAME-73), over a clean link. Probes bracket the two systems in the prediction lists, so
//! that only their own allocations are counted, not netcode's or the rest of the session's.
//!
//! Its own test binary without libtest's harness, so nothing else allocates on another thread
//! while the counting allocator counts.

#[path = "common/cars.rs"]
mod cars;
mod common;
#[path = "common/rides.rs"]
mod rides;

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use cars::*;
use common::*;
use euc_ecs::{Entity, World};
use euc_gameplay_net::NetSide;
use euc_math::Vec3;
use euc_memory::CountingAllocator;
use euc_netcode::{Prediction, PredictionContext};
use euc_physics::PhysicsWorld;

#[global_allocator]
static GLOBAL: CountingAllocator = CountingAllocator::new();

/// The count when the probe before a system ran.
static BEFORE: AtomicU64 = AtomicU64::new(0);
static ARMED: AtomicBool = AtomicBool::new(false);
/// By kind (the server's, a client's first time, a client's again): systems run, and allocations.
static ROWS: [[AtomicU64; 2]; 3] = [const { [const { AtomicU64::new(0) }; 2] }; 3];

fn allocations() -> u64 {
    GLOBAL.report().allocations
}

/// What physics allocates for the first impulse on a body in a tick is not the plugin's: it has
/// one already.
fn mark(world: &mut World, _: &PredictionContext<'_>) {
    let cars = vehicles(world);
    let physics = world.resource_mut::<PhysicsWorld>().unwrap();
    for car in cars {
        let Some(body) = physics.body_of(car) else {
            continue;
        };
        let (at, _) = physics.body_pose(body).unwrap();
        // One that something else moves takes none.
        let _ = physics.apply_impulse(body, Vec3::ZERO, at);
    }
    BEFORE.store(allocations(), Ordering::Relaxed);
}

fn before(p: &mut Prediction, _: NetSide) {
    p.add_system("test.before_step", mark);
    p.add_after_physics("test.before_store", mark);
}

fn after(p: &mut Prediction, side: NetSide) {
    let count = move |_: &mut World, cx: &PredictionContext<'_>| {
        let used = allocations() - BEFORE.load(Ordering::Relaxed);
        if ARMED.load(Ordering::Relaxed) {
            let kind = match side {
                NetSide::Server => 0,
                NetSide::Client => 1 + usize::from(!cx.first_time_predicted),
            };
            ROWS[kind][0].fetch_add(1, Ordering::Relaxed);
            ROWS[kind][1].fetch_add(used, Ordering::Relaxed);
        }
    };
    p.add_system("test.after_step", count);
    p.add_after_physics("test.after_store", count);
}

fn main() {
    let setup = Setup {
        before_anim_predict: Some(before),
        anim_predict: Some(after),
        ..driving(drive)
    };
    let (scene, car, log) = drive_alone(clean(50.0), setup);
    steady("beside it", scene, car, log);
    let setup = Setup {
        before_anim_predict: Some(before),
        anim_predict: Some(after),
        ..rides::riding_along(drive)
    };
    let ride = rides::Ride::new(1, clean(50.0), setup);
    ride.server(|w| euc_gameplay::start_mount_on(w, ride.pawn(0), ride.car, 0))
        .unwrap();
    steady("in it", ride.scene, ride.car, Log::default());
}

fn steady(who: &str, mut scene: Scene, car: Entity, mut log: Log) {
    for count in ROWS.iter().flatten() {
        count.store(0, Ordering::Relaxed);
    }
    run(&mut scene, &mut log, car, 60);
    let again = |scene: &Scene| {
        scene.clients[0]
            .netcode
            .inspect(|p, w, history| {
                let from = p.newest_tick().unwrap() - 12;
                p.resimulate(w, history, from).unwrap()
            })
            .unwrap()
    };
    // What a re-simulation keeps is made in the first.
    again(&scene);
    let corrected = scene.rollbacks(0);
    ARMED.store(true, Ordering::Relaxed);
    for _ in 0..60 {
        scene.frame();
        again(&scene);
    }
    ARMED.store(false, Ordering::Relaxed);
    for (row, what) in ROWS.iter().zip(["server", "client", "client, again"]) {
        let [runs, used] = [0, 1].map(|i| row[i].load(Ordering::Relaxed));
        println!("vehicle_alloc: {who}, {what}: {used} allocations in {runs} runs");
        assert!(runs >= 100, "{who}, {what}: {runs}");
        assert_eq!(used, 0, "{who}, {what}");
    }
    assert_eq!(scene.rollbacks(0), corrected);
}
