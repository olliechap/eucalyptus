//! REND-17 (R9): in steady state the record at a tick's start and the drawn pose allocate
//! nothing. The cost of each per entity is printed for the PR; nothing here asserts a time. Its
//! own test binary without libtest's harness, so nothing else allocates on another thread while
//! the counting allocator counts.

use std::time::Instant;

use euc_ecs::{Entity, World, WorldDesc};
use euc_math::{DVec3, Quat, Vec3, WorldPos};
use euc_memory::CountingAllocator;
use euc_physics::{drawn_transform, publish_tick_alpha, RigidBody, TickRecorder, WorldTransform};

#[global_allocator]
static GLOBAL: CountingAllocator = CountingAllocator::new();

fn allocations() -> u64 {
    GLOBAL.report().allocations
}

const BODIES: u32 = 10_000;

fn main() {
    let mut world = World::new(WorldDesc::default());
    let bodies: Vec<Entity> = (0..BODIES)
        .map(|i| {
            let e = world.spawn();
            let at = WorldPos(DVec3::new(f64::from(i), 0.0, 0.0));
            world.insert(e, WorldTransform::at(at)).unwrap();
            world.insert(e, RigidBody::dynamic()).unwrap();
            e
        })
        .collect();
    let turn = Quat::from_axis_angle(Vec3::Y, 0.05);
    let mut recorder = TickRecorder::new();
    let step = |world: &mut World| {
        for &e in &bodies {
            let t = world.get_mut::<WorldTransform>(e).unwrap();
            t.position.0.x += 0.1;
            // A turn about y composed with a turn about y: the half-angles add.
            let (a, b) = (turn, t.rotation);
            t.rotation = Quat {
                x: 0.0,
                y: a.w * b.y + a.y * b.w,
                z: 0.0,
                w: a.w * b.w - a.y * b.y,
            };
        }
    };
    // Three ticks: every body is tracked and the queries exist.
    for _ in 0..3 {
        recorder.record(&mut world);
        step(&mut world);
    }
    let draw = |world: &World| -> f64 {
        bodies
            .iter()
            .map(|&e| drawn_transform(world, e).unwrap().position.0.x)
            .sum()
    };
    // A wall-time measurement of the draw, outside the simulation.
    #[allow(clippy::disallowed_methods)]
    let per = |started: Instant| started.elapsed().as_nanos() as f64 / f64::from(BODIES);
    // The best of a few runs: the machine is shared.
    const RUNS: usize = 20;
    let (mut record_ns, mut blended_ns, mut plain_ns) = (f64::MAX, f64::MAX, f64::MAX);
    let (mut record_allocs, mut drawn_allocs) = (0, 0);
    let (mut blended, mut newest) = (0.0, 0.0);
    for _ in 0..RUNS {
        let before = allocations();
        #[allow(clippy::disallowed_methods)]
        let started = Instant::now();
        recorder.record(&mut world);
        record_ns = record_ns.min(per(started));
        record_allocs += allocations() - before;
        step(&mut world);

        publish_tick_alpha(&mut world, 0.5, 1, 1);
        let before = allocations();
        #[allow(clippy::disallowed_methods)]
        let started = Instant::now();
        blended = std::hint::black_box(draw(&world));
        blended_ns = blended_ns.min(per(started));
        drawn_allocs += allocations() - before;

        publish_tick_alpha(&mut world, 1.0, 1, 1);
        #[allow(clippy::disallowed_methods)]
        let started = Instant::now();
        newest = std::hint::black_box(draw(&world));
        plain_ns = plain_ns.min(per(started));
    }

    assert_eq!(record_allocs, 0, "a steady record allocated");
    assert_eq!(drawn_allocs, 0, "the drawn pose allocated");
    // Halfway between two ticks 0.1 m apart, for every body.
    let behind = (newest - blended) / f64::from(BODIES);
    assert!((behind - 0.05).abs() < 1e-6, "drawn {behind} m behind");
    println!(
        "REND-17 cost per entity over {BODIES}, best of {RUNS}: record {record_ns:.1} ns, drawn pose blended \
         {blended_ns:.1} ns, drawn pose at alpha 1 {plain_ns:.1} ns"
    );
}
