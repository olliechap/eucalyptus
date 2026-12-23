//! Motion matching allocates nothing in steady state (ANIM-10): `query`, `search` and
//! `advance` with crossfades, and `anim.motion_match` over 16 matched characters allocates what
//! it does over 1. Its own test binary without libtest's harness, so nothing else allocates on
//! another thread while the counting allocator counts.

use std::sync::Arc;

use euc_animation::fixture::{biped, biped_locomotion};
use euc_animation::*;
use euc_ecs::{ExecutorMode, World, WorldDesc};
use euc_math::{DVec3, WorldPos};
use euc_memory::CountingAllocator;
use euc_physics::WorldTransform;

#[global_allocator]
static GLOBAL: CountingAllocator = CountingAllocator::new();

const DT: f32 = 1.0 / 60.0;

fn database() -> Arc<MotionDatabase> {
    let skel = Arc::new(Skeleton::from_ir(&biped()).unwrap());
    let clip = |ir, looping| MotionClip {
        clip: Arc::new(AnimClip::from_ir(&ir, &skel).unwrap()),
        looping,
    };
    let clips = vec![
        clip(biped_locomotion("walk", 1.0, 0.28, 1.4, 1.4, 0.0), true),
        clip(biped_locomotion("run", 0.7, 0.49, 3.5, 3.5, 0.0), true),
        clip(
            biped_locomotion("turn_l", 1.0, 0.28, 1.4, 1.4, std::f32::consts::FRAC_PI_2),
            true,
        ),
        clip(
            biped_locomotion("turn_r", 1.0, 0.28, 1.4, 1.4, -std::f32::consts::FRAC_PI_2),
            true,
        ),
        clip(biped_locomotion("idle", 2.0, 0.0, 0.0, 0.0, 0.0), true),
        clip(biped_locomotion("start", 1.5, 0.28, 0.0, 1.4, 0.0), false),
        clip(biped_locomotion("stop", 1.5, 0.28, 1.4, 0.0, 0.0), false),
    ];
    let mut desc = MotionDbDesc::new("foot_l", "foot_r", "pelvis");
    desc.weights = MotionWeights {
        foot_velocity: 0.5,
        hip_velocity: 0.5,
        future_position: 3.0,
        future_facing: 2.0,
        ..MotionWeights::default()
    };
    Arc::new(MotionDatabase::build(skel, &clips, &desc).unwrap())
}

/// Goals that change often enough to switch and to interrupt fades.
fn goal(i: usize) -> MotionGoal {
    let speeds = [0.0, 1.4, 3.5, 1.4];
    let turns = [0.0, 0.0, 0.0, 1.5];
    let k = (i / 7) % 4;
    MotionGoal::steady([0.0, speeds[k]], turns[k])
}

fn allocations(body: impl FnOnce()) -> u64 {
    let before = GLOBAL.report().allocations;
    body();
    GLOBAL.report().allocations - before
}

fn world(db: &Arc<MotionDatabase>, characters: usize) -> World {
    let mut world = World::new(WorldDesc::default());
    world.set_executor(ExecutorMode::Deterministic);
    AnimationPlugin::default().install(&mut world);
    let idle = db.find_clip("idle").unwrap();
    for i in 0..characters {
        let e = world.spawn();
        world
            .insert(
                e,
                WorldTransform::at(WorldPos(DVec3::new(i as f64, 0.0, 0.0))),
            )
            .unwrap();
        world
            .insert(
                e,
                MotionMatcher::new(Arc::clone(db), MotionMatchConfig::default(), idle, 0.0)
                    .unwrap(),
            )
            .unwrap();
        world.insert(e, goal(i * 3)).unwrap();
    }
    world
}

fn steady(world: &mut World) -> u64 {
    for _ in 0..30 {
        world.run_schedule();
    }
    allocations(|| {
        for _ in 0..600 {
            world.run_schedule();
        }
    })
}

fn main() {
    let db = database();
    let walk = db.find_clip("walk").unwrap();
    let mut m =
        MotionMatcher::new(Arc::clone(&db), MotionMatchConfig::default(), walk, 0.0).unwrap();
    let mut pose = Pose::default();
    let queries: Vec<MotionQuery> = (0..1000).map(|i| m.query_for(&goal(i))).collect();
    // Warm-up: the pose and the matcher's scratch reach the skeleton's size.
    for i in 0..60 {
        m.search(&goal(i));
        m.advance(DT, true, &mut pose).unwrap();
    }

    let queried = allocations(|| {
        for q in &queries {
            std::hint::black_box(db.query(q));
        }
    });
    assert_eq!(queried, 0, "1,000 queries allocated {queried} times");

    let mut switches = 0;
    let searched = allocations(|| {
        for i in 0..1000 {
            if let MatchDecision::Switch { .. } = m.search(&goal(i)) {
                switches += 1;
            }
        }
    });
    assert_eq!(searched, 0, "1,000 searches allocated {searched} times");

    let mut fading = 0;
    let advanced = allocations(|| {
        for i in 0..600 {
            if i % 5 == 0 {
                m.search(&goal(i));
            }
            m.advance(DT, i % 2 == 0, &mut pose).unwrap();
            if m.fade_weight() < 1.0 {
                fading += 1;
            }
        }
    });
    assert_eq!(advanced, 0, "600 advances allocated {advanced} times");
    assert!(
        switches > 0 && fading > 0,
        "{switches} switches, {fading} fading ticks"
    );

    let mut one = world(&db, 1);
    let mut sixteen = world(&db, 16);
    let base = steady(&mut one);
    let with = steady(&mut sixteen);
    let stats = sixteen.resource::<AnimStats>().unwrap();
    assert_eq!(stats.motion_matched, 16);
    assert_eq!(stats.errors, 0, "{:?}", stats.last_error);
    assert_eq!(
        with,
        base,
        "anim.motion_match allocated {} more times over 600 ticks with 16 characters than 1",
        with as i64 - base as i64
    );
    println!(
        "motion matching allocated nothing: 1,000 queries, 1,000 searches ({switches} switches), \
         600 advances ({fading} fading ticks); 16 matched characters over 600 ticks allocated \
         {with} times, as 1 did"
    );
}
