//! The vehicles' systems allocate nothing on a tick that changes no fidelity (VEH-09), and what a
//! change allocates is printed. Its own test binary without libtest's harness, and physics without
//! workers, so nothing else allocates while the counter runs.

#[path = "support/traffic.rs"]
mod traffic;

use std::sync::atomic::{AtomicU64, Ordering};

use euc_ecs::{Entity, SystemDesc, World};
use euc_math::Vec3;
use euc_memory::CountingAllocator;
use euc_physics::{PhysicsWorld, RigidBody, SimJobs, POSE_COLLIDERS, STEP, SYNC_IN, SYNC_OUT};
use euc_vehicles::{VehicleLodStats, FOLLOW, LOD, SIMULATE, TELEMETRY};
use traffic::Traffic;

#[global_allocator]
static GLOBAL: CountingAllocator = CountingAllocator::new();

/// Allocations between the probes that open and those that close.
static OWN: AtomicU64 = AtomicU64::new(0);

fn count(open: bool) {
    let now = GLOBAL.report().allocations;
    if open {
        OWN.fetch_sub(now, Ordering::Relaxed);
    } else {
        OWN.fetch_add(now, Ordering::Relaxed);
    }
}

/// What physics allocates for the tick's first query and for the first impulse on each body is not
/// the vehicles'.
fn warm_physics(world: &mut World) {
    let mut bodies = world.query::<(Entity, &'static RigidBody)>();
    let bodies: Vec<Entity> = bodies.iter(world).map(|(entity, _)| entity).collect();
    let physics = world.resource_mut::<PhysicsWorld>().unwrap();
    std::hint::black_box(physics.query());
    for body in bodies
        .iter()
        .filter_map(|b| physics.body_of(*b))
        .collect::<Vec<_>>()
    {
        let (at, _) = physics.body_pose(body).unwrap();
        physics.apply_impulse(body, Vec3::ZERO, at).unwrap();
    }
}

fn main() {
    let mut traffic = Traffic::new(150, false, 0);
    let settings = traffic.settings();
    (settings.max_full, settings.max_reduced) = (32, 60);
    // The pool allocates twice a job and once a batch, even without workers: not what this counts.
    traffic.world.remove_resource::<SimJobs>();
    let probe = |name| SystemDesc {
        name,
        reads: &[],
        writes: &[],
    };
    let world = &mut traffic.world;
    world.add_system_before(LOD, probe("probe.prepare"), |_| count(true));
    world.add_system_between(FOLLOW, POSE_COLLIDERS, probe("probe.prepared"), |_| {
        count(false);
    });
    world.add_system_between(SYNC_IN, SIMULATE, probe("probe.simulate"), |world| {
        warm_physics(world);
        count(true);
    });
    world.add_system_between(SIMULATE, STEP, probe("probe.simulated"), |_| count(false));
    world.add_system_between(SYNC_OUT, TELEMETRY, probe("probe.report"), |_| count(true));
    world.add_system_after(TELEMETRY, probe("probe.reported"), |_| count(false));

    let (mut quiet, mut changed) = ((0, 0), (0, 0));
    for tick in 0..720 {
        // The player drives along, and then jumps up and down the road.
        let jump = if tick < 480 || tick / 40 % 2 == 0 {
            0.0
        } else {
            120.0
        };
        OWN.store(0, Ordering::Relaxed);
        traffic.tick(Traffic::middle(15, tick) + jump);
        let own = OWN.load(Ordering::Relaxed);
        let stats = *traffic.world.resource::<VehicleLodStats>().unwrap();
        if tick < 240 {
            continue;
        }
        if stats.changes > 0 {
            changed = (changed.0 + u64::from(stats.changes), changed.1 + own);
        } else if tick < 480 {
            assert!(traffic.is_split(), "{stats:?}");
            quiet = (quiet.0 + 1, quiet.1 + own);
            // Both ways of stepping are in the count.
            assert!(tick != 479 || traffic.steps_every_other_tick() >= 30);
        }
    }
    println!(
        "lod_alloc: {} allocations in {} ticks without a change; {} in {} changes",
        quiet.1, quiet.0, changed.1, changed.0
    );
    assert!(quiet.0 > 100 && changed.0 > 50);
    assert_eq!(quiet.1, 0);
}
