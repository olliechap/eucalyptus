//! The crowd step of `anim.evaluate` allocates nothing per character in a steady tick
//! (ANIM-11): it keeps its queries and scratch lists between ticks. Its own test binary without
//! libtest's harness, so nothing else allocates on another thread while the counting allocator
//! counts. The tick's other work allocates the same whatever the crowd's size, so a world of
//! 1,000 crowd characters must allocate exactly as much as a world of one.

use std::sync::Arc;

use euc_animation::fixture::{biped, biped_cycle, walker};
use euc_animation::*;
use euc_ecs::{ExecutorMode, World, WorldDesc};
use euc_math::{DVec3, WorldPos};
use euc_memory::CountingAllocator;
use euc_physics::WorldTransform;

#[global_allocator]
static GLOBAL: CountingAllocator = CountingAllocator::new();

const WARM_UP: usize = 60;
const TICKS: usize = 600;

fn world(crowd: &CrowdAnim, n: usize) -> World {
    let mut world = World::new(WorldDesc::default());
    world.set_executor(ExecutorMode::Deterministic);
    AnimationPlugin {
        config: AnimConfig {
            deterministic: true,
            ..AnimConfig::default()
        },
    }
    .install(&mut world);
    world.insert_resource(AnimLodViewer(WorldPos::ORIGIN));
    for i in 0..n {
        // 100 to 299 m out: every one stays a phase.
        let angle = i as f64 * 2.399_963;
        let d = 100.0 + (i % 200) as f64;
        let e = world.spawn();
        world
            .insert(
                e,
                WorldTransform::at(WorldPos(DVec3::new(d * angle.cos(), 0.0, d * angle.sin()))),
            )
            .unwrap();
        world.insert(e, crowd.clone()).unwrap();
        world
            .insert(e, crowd.phase_only((i as f32 * 0.37).fract()))
            .unwrap();
    }
    world
}

/// Allocations over `TICKS` ticks after a warm-up.
fn steady(world: &mut World) -> u64 {
    for _ in 0..WARM_UP {
        world.run_schedule();
    }
    let before = GLOBAL.report().allocations;
    for _ in 0..TICKS {
        world.run_schedule();
    }
    GLOBAL.report().allocations - before
}

fn main() {
    let (graph, _) = walker();
    let skel = Skeleton::from_ir(&biped()).unwrap();
    let clip = Arc::new(AnimClip::from_ir(&biped_cycle("walk", 1.0, 0.5, 0.0), &skel).unwrap());
    let crowd = CrowdAnim::new(graph, "moves", clip, 1.0)
        .unwrap()
        .with_param("speed", ParamValue::Float(1.4))
        .unwrap();
    let mut one = world(&crowd, 1);
    let mut many = world(&crowd, 1000);
    let base = steady(&mut one);
    let with = steady(&mut many);
    let stats = many.resource::<AnimStats>().unwrap();
    assert_eq!(
        (stats.lods[3], stats.crowd_promoted, stats.evaluated),
        (1000, 0, 0)
    );
    assert_eq!(
        with,
        base,
        "1,000 crowd characters allocated {} more times than one over {TICKS} ticks",
        with as i64 - base as i64
    );
    println!(
        "crowd step: 1,000 characters over {TICKS} ticks allocated what one does ({base} \
         allocations in the tick)"
    );
}
