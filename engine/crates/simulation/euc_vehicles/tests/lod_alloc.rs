//! The vehicles' systems allocate nothing on a tick that changes no fidelity (VEH-09), with damaged
//! and burning vehicles among them (VEH-12), and what a change allocates is printed. Its own test binary without libtest's harness, and physics without
//! workers, so nothing else allocates while the counter runs.

mod support;
#[path = "support/traffic.rs"]
mod traffic;

use std::sync::atomic::{AtomicU64, Ordering};

use euc_ecs::{Entity, SystemDesc, World};
use euc_math::Vec3;
use euc_memory::CountingAllocator;
use euc_physics::{PhysicsWorld, RigidBody, SimJobs, POSE_COLLIDERS, STEP, SYNC_IN, SYNC_OUT};
use euc_vehicles::{
    damage_vehicle, DamageComponentId, DamagePhase, VehicleDamage, VehicleLodStats, DAMAGE, FOLLOW,
    LOD, SIMULATE, TELEMETRY,
};
use traffic::{Stream, Traffic, CITY, SANDBOX};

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

/// Bends the steering of every fifth vehicle and wears its engine, and sets one on fire.
fn damage_some(world: &mut World, count: usize) {
    let mut vehicles = world.query::<(Entity, &'static VehicleDamage)>();
    let vehicles: Vec<Entity> = vehicles.iter(world).map(|(entity, _)| entity).collect();
    assert_eq!(vehicles.len(), count);
    for (index, vehicle) in vehicles.iter().enumerate().step_by(5) {
        for (component, amount) in [(0, 30.0), (5, 6.0)] {
            damage_vehicle(world, *vehicle, DamageComponentId(component), amount, None).unwrap();
        }
        if index == 0 {
            // It burns for longer than this test.
            let models = world.resource::<euc_vehicles::VehicleModels>().unwrap();
            let after = models
                .iter()
                .next()
                .unwrap()
                .1
                .desc()
                .damage
                .explode_after_s;
            assert!(after > 0.0);
            damage_vehicle(world, *vehicle, DamageComponentId(6), 1e3, None).unwrap();
            let damage = world.get::<VehicleDamage>(*vehicle).unwrap();
            assert_eq!(damage.phase(), DamagePhase::Burning);
        }
    }
}

fn main() {
    drives_past(SANDBOX);
    drives_past(CITY);
    asleep();
}

fn drives_past(stream: Stream) {
    let mut traffic = Traffic::of(stream, false, 0);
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
    world.add_system_after(DAMAGE, probe("probe.reported"), |_| count(false));

    let (mut quiet, mut changed) = ((0, 0), (0, 0));
    for tick in 0..720 {
        // The player drives along, and then jumps up and down the road.
        let jump = if tick < 480 || tick / 40 % 2 == 0 {
            0.0
        } else {
            120.0
        };
        OWN.store(0, Ordering::Relaxed);
        traffic.tick(Traffic::middle(stream, tick) + jump);
        let own = OWN.load(Ordering::Relaxed);
        if tick == 60 {
            damage_some(&mut traffic.world, stream.cars);
        }
        let stats = *traffic.world.resource::<VehicleLodStats>().unwrap();
        if tick < 240 {
            continue;
        }
        if stats.changes > 0 {
            changed = (changed.0 + u64::from(stats.changes), changed.1 + own);
        } else if tick < 480 {
            assert!(traffic.is_split(stream), "{stats:?}");
            quiet = (quiet.0 + 1, quiet.1 + own);
            // Both ways of stepping are in the count.
            assert!(tick != 479 || traffic.steps_every_other_tick() * 2 >= stream.reduced as usize);
        }
    }
    println!(
        "lod_alloc: {} cars: {} allocations in {} ticks without a change; {} in {} changes",
        stream.cars, quiet.1, quiet.0, changed.1, changed.0
    );
    assert!(quiet.0 > 100 && changed.0 > 50);
    assert_eq!(quiet.1, 0);
}

/// Nor for a vehicle that sleeps (VEH-18).
fn asleep() {
    let desc = euc_vehicles::examples::car().unwrap();
    let mut drive = support::Drive::new(&desc, support::Ground::Slabs, 0.0);
    drive.world.remove_resource::<SimJobs>();
    let probe = |name| SystemDesc {
        name,
        reads: &[],
        writes: &[],
    };
    let world = &mut drive.world;
    world.add_system_between(SYNC_IN, SIMULATE, probe("probe.simulate"), |world| {
        std::hint::black_box(world.resource::<PhysicsWorld>().unwrap().query());
        count(true);
    });
    world.add_system_between(SIMULATE, STEP, probe("probe.simulated"), |_| count(false));
    let input = euc_vehicles::VehicleInput {
        handbrake: true,
        ..Default::default()
    };
    (0..200).for_each(|_| drive.step(input));
    let physics = drive.world.resource::<PhysicsWorld>().unwrap();
    assert_eq!(physics.is_sleeping(drive.body()), Some(true));
    OWN.store(0, Ordering::Relaxed);
    (0..60).for_each(|_| drive.step(input));
    let own = OWN.load(Ordering::Relaxed);
    println!("lod_alloc: {own} allocations in 60 ticks asleep");
    assert_eq!(own, 0);
}
