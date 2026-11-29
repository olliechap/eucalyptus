//! A warm `perceive` allocates nothing (BEH-20, invariant 3): 64 observers and 64 hostile
//! targets in view, some behind a wall (synced into physics, so rays hit it), with targets
//! moving every tick, the ray budget deferring some candidates and memories filling as targets
//! become known. The plugin's system keeps a [`Perceiver`]; this runs one the same way.

use euc_behavior::*;
use euc_ecs::{Entity, World, WorldDesc};
use euc_math::{DVec3, Vec3, WorldPos};
use euc_memory::CountingAllocator;
use euc_physics::{
    Collider, PhysicsPlugin, PhysicsWorld, PhysicsWorldDesc, QueryFilter, Ray, RigidBody, ShapeRef,
    WorldTransform,
};

#[global_allocator]
static GLOBAL: CountingAllocator = CountingAllocator::new();

fn wp(x: f64, y: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(x, y, z))
}

fn main() {
    let mut w = World::new(WorldDesc::default());
    PhysicsPlugin::new(PhysicsWorldDesc {
        deterministic: true,
        ..PhysicsWorldDesc::default()
    })
    .install(&mut w)
    .unwrap();
    BehaviorPlugin.install(&mut w);
    let wall = w.spawn();
    w.insert(wall, WorldTransform::at(wp(0.0, 2.0, 8.0)))
        .unwrap();
    w.insert(wall, RigidBody::fixed()).unwrap();
    w.insert(
        wall,
        Collider::new(ShapeRef::cuboid(Vec3::new(0.25, 2.0, 8.0))),
    )
    .unwrap();
    let mut targets: Vec<Entity> = Vec::new();
    let mut first = None;
    for i in 0..64 {
        let o = w.spawn();
        first.get_or_insert(o);
        w.insert(o, WorldTransform::at(wp(-30.0, 0.0, f64::from(i) - 32.0)))
            .unwrap();
        w.insert(
            o,
            Perception {
                look_dir: Vec3::new(1.0, 0.0, 0.0),
                sight_m: 80.0,
                ..Perception::default()
            },
        )
        .unwrap();
        let t = w.spawn();
        w.insert(
            t,
            WorldTransform::at(wp(
                20.0 + f64::from(i % 8),
                0.0,
                f64::from(i / 8) * 3.0 - 12.0,
            )),
        )
        .unwrap();
        w.insert(
            t,
            Perceivable {
                faction: FactionId(1),
                ..Perceivable::default()
            },
        )
        .unwrap();
        targets.push(t);
    }
    // One tick of the schedule syncs physics, so the wall is a collider the rays hit.
    w.run_schedule();
    let mut perceiver = Perceiver::default();
    let (mut allocs, mut frees, mut rays, mut deferred) = (0, 0, 0, 0);
    for round in 0..60u32 {
        // Targets step sideways each tick (no allocation: the transform is written in place).
        for (k, &t) in targets.iter().enumerate() {
            if let Some(at) = w.get_mut::<WorldTransform>(t) {
                let dz = if (round + k as u32).is_multiple_of(2) {
                    0.05
                } else {
                    -0.05
                };
                at.position = at.position.offset(Vec3::new(0.0, 0.0, dz));
            }
        }
        let before = GLOBAL.report();
        perceiver.run(&mut w);
        let after = GLOBAL.report();
        let stats = *w.resource::<PerceptionStats>().unwrap();
        if round >= 5 {
            allocs += after.allocations - before.allocations;
            frees += after.frees - before.frees;
        }
        rays += stats.rays;
        deferred += stats.deferred;
    }
    assert!(rays > 0 && deferred > 0, "rays {rays}, deferred {deferred}");
    let through_the_wall = w.resource::<PhysicsWorld>().unwrap().query().raycast(
        &Ray::new(wp(-30.0, 1.0, 8.0), Vec3::new(1.0, 0.0, 0.0), 60.0),
        &QueryFilter::default(),
    );
    assert!(through_the_wall.is_some(), "the wall is in physics");
    let known = w
        .get::<PerceptionMemory>(first.unwrap())
        .map_or(0, |m| m.records.len());
    assert!(known > 0, "the observers remember what they saw");
    assert_eq!(
        (allocs, frees),
        (0, 0),
        "a warm perceive allocated or freed"
    );
    // A game that replaces the simulation's jobs: the perceiver reserves the new pool on its
    // first tick there (BEH-23), so from the second on it allocates nothing again. Its batch is
    // no bigger than the old pool's, so only noticing the new pool reserves it: an unreserved
    // pool grows to the peaks it meets, which depend on how the threads are scheduled.
    w.insert_resource(euc_physics::SimJobs::new(2));
    let pool = std::sync::Arc::clone(&w.resource::<euc_physics::SimJobs>().unwrap().0);
    assert_eq!(
        pool.reserved(),
        euc_kernel::Reservation::default(),
        "a new pool is not reserved"
    );
    let (mut allocs, mut frees) = (0, 0);
    for round in 0..20u32 {
        let before = GLOBAL.report();
        perceiver.run(&mut w);
        let after = GLOBAL.report();
        if round == 0 {
            let euc_kernel::Reservation {
                queue_depth: depth,
                scope_states: states,
            } = pool.reserved();
            assert!(
                depth > 0 && states > 0,
                "the perceiver reserved the replaced pool on its first tick there: {depth}, {states}"
            );
        } else {
            allocs += after.allocations - before.allocations;
            frees += after.frees - before.frees;
        }
    }
    assert_eq!(
        (allocs, frees),
        (0, 0),
        "a warm perceive on a replaced pool allocated or freed"
    );
    println!("perceive_alloc: ok ({rays} rays, {deferred} deferred over 55 warm ticks)");
}
