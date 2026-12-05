//! GAME-56: `gameplay.anim_lod_pin` allocates nothing on steady offline ticks.
//!
//! An offline world with a camera 20 m above two pinned characters (the pawn
//! `gameplay.movement` steps, and a box a hit zone is posed from), a character with a game's
//! own pin, and cosmetic characters that drop a rate. Two probe systems bracket the pin system,
//! so only its own allocations are counted. After a warm-up, every tick of it allocates
//! nothing.
//!
//! Its own test binary without libtest's harness, so nothing else allocates on another thread
//! while the counting allocator counts.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use euc_animation::fixture::{biped, biped_cycle};
use euc_animation::{
    AnimClip, AnimGraph, AnimGraphInstance, AnimLod, AnimLodPin, AnimLodState, AnimLodViewer,
    AnimationPlugin, BoundGraph, Pose, Skeleton, ANIM_ACCESS,
};
use euc_ecs::{Entity, SystemDesc, World};
use euc_gameplay::camera::{CameraMode, CameraView};
use euc_gameplay::harness::{TraversalHarness, FACE_PLUS_X};
use euc_gameplay::{
    hit_zone_collider, HitZone, HitZoneCollider, MoveIntent, MovementParams, ANIM_LOD_PIN,
};
use euc_math::{Quat, Vec3, WorldPos};
use euc_memory::CountingAllocator;
use euc_physics::{RigidBody, ShapeRef, WorldTransform};

#[global_allocator]
static GLOBAL: CountingAllocator = CountingAllocator::new();

fn allocations() -> u64 {
    GLOBAL.report().allocations
}

/// The count when the probe before the pin system ran.
static BEFORE: AtomicU64 = AtomicU64::new(0);
/// Whether the warm-up is over and the probes record.
static ARMED: AtomicBool = AtomicBool::new(false);
/// Each armed run's allocations.
static ROWS: Mutex<Vec<u64>> = Mutex::new(Vec::new());

const WARM_UP: u32 = 60;
const TICKS: u32 = 300;
const COSMETIC: usize = 8;

/// A walk cycle with footsteps and no root motion.
const WALKER: &str = r#"(
    version: 1,
    name: "walker",
    nodes: [(name: "walk", node: Clip((clip: "walk", notifies: [
        (time: 0.25, kind: Footstep("foot_l")),
        (time: 0.75, kind: Footstep("foot_r")),
    ])))],
    root: "walk",
)"#;

fn walker() -> Arc<BoundGraph> {
    let skel = Arc::new(Skeleton::from_ir(&biped()).unwrap());
    let clips: BTreeMap<String, Arc<AnimClip>> = [biped_cycle("walk", 0.9, 0.5, 0.0)]
        .iter()
        .map(|c| {
            (
                c.name.clone(),
                Arc::new(AnimClip::from_ir(c, &skel).unwrap()),
            )
        })
        .collect();
    AnimGraph::from_ron(WALKER)
        .unwrap()
        .bind(skel, |n| clips.get(n).cloned())
        .unwrap()
}

fn animate(world: &mut World, e: Entity, graph: &Arc<BoundGraph>) {
    world
        .insert(e, AnimGraphInstance::new(Arc::clone(graph)))
        .unwrap();
    world.insert(e, Pose::default()).unwrap();
}

fn character(world: &mut World, at: WorldPos, graph: &Arc<BoundGraph>) -> Entity {
    let e = world.spawn();
    world.insert(e, WorldTransform::at(at)).unwrap();
    animate(world, e, graph);
    e
}

fn probe(name: &'static str) -> SystemDesc {
    SystemDesc {
        name,
        reads: &[],
        writes: &[ANIM_ACCESS],
    }
}

fn idle() -> MoveIntent {
    MoveIntent {
        look_yaw: FACE_PLUS_X,
        ..MoveIntent::default()
    }
}

fn main() {
    let (mut h, _) =
        TraversalHarness::on_course(0, MovementParams::default(), |c| c.short_wall).unwrap();
    for _ in 0..30 {
        if h.movement().is_some_and(|m| m.grounded) {
            break;
        }
        h.step(idle());
    }
    assert!(h.movement().is_some_and(|m| m.grounded));
    AnimationPlugin::default().install(&mut h.world);
    h.world.add_system_between(
        euc_gameplay::anim::ANIM_PARAMS,
        ANIM_LOD_PIN,
        probe("test.anim_lod_pin_alloc_before"),
        |_: &mut World| {
            // The last thing it does, so nothing of its own is counted.
            BEFORE.store(allocations(), Ordering::Relaxed);
        },
    );
    h.world.add_system_between(
        ANIM_LOD_PIN,
        euc_animation::EVALUATE,
        probe("test.anim_lod_pin_alloc_after"),
        |_: &mut World| {
            let used = allocations() - BEFORE.load(Ordering::Relaxed);
            if ARMED.load(Ordering::Relaxed) {
                // Capacity reserved before arming, so the push allocates nothing.
                ROWS.lock().unwrap().push(used);
            }
        },
    );

    let graph = walker();
    let pawn = h.pawn;
    animate(&mut h.world, pawn, &graph);
    let feet = h.position();
    // A box with a head zone, posed from its animation: pinned.
    let body = character(&mut h.world, feet.offset(Vec3::new(1.5, 0.9, 0.0)), &graph);
    h.world.insert(body, RigidBody::fixed()).unwrap();
    let head = h.world.spawn();
    h.world
        .insert(
            head,
            WorldTransform::at(feet.offset(Vec3::new(1.5, 2.0, 0.0))),
        )
        .unwrap();
    h.world.insert(head, RigidBody::fixed()).unwrap();
    h.world
        .insert(
            head,
            hit_zone_collider(ShapeRef::cuboid(Vec3::new(0.2, 0.2, 0.2))),
        )
        .unwrap();
    h.world
        .insert(
            head,
            HitZoneCollider {
                owner: body,
                zone: HitZone::Head,
            },
        )
        .unwrap();
    // A game's own pin, at Half: left alone.
    let game_pinned = character(&mut h.world, feet.offset(Vec3::new(-1.5, 0.0, 0.0)), &graph);
    h.world
        .insert(game_pinned, AnimLodPin(AnimLod::Half))
        .unwrap();
    // Cosmetic characters, which the camera slows.
    let cosmetic: Vec<Entity> = (0..COSMETIC)
        .map(|i| {
            let at = feet.offset(Vec3::new(0.0, 0.0, 3.0 + i as f32));
            character(&mut h.world, at, &graph)
        })
        .collect();
    let camera = h.world.spawn();
    h.world
        .insert(
            camera,
            CameraView {
                position: feet.offset(Vec3::new(0.0, 20.0, 0.0)),
                rotation: Quat::IDENTITY,
                fov_deg: 70.0,
                mode: CameraMode::ThirdPerson,
            },
        )
        .unwrap();

    for _ in 0..WARM_UP {
        h.step(idle());
    }
    let w = &h.world;
    assert!(w.resource::<AnimLodViewer>().is_some(), "no viewer");
    for e in [pawn, body] {
        assert_eq!(w.get::<AnimLodPin>(e), Some(&AnimLodPin(AnimLod::Full)));
    }
    assert_eq!(
        w.get::<AnimLodPin>(game_pinned),
        Some(&AnimLodPin(AnimLod::Half))
    );
    for &e in &cosmetic {
        assert!(
            w.get::<AnimLodState>(e)
                .is_some_and(|s| s.lod != AnimLod::Full),
            "a cosmetic character stayed at Full"
        );
    }

    ROWS.lock().unwrap().reserve(2 * TICKS as usize);
    ARMED.store(true, Ordering::Relaxed);
    for _ in 0..TICKS {
        h.step(idle());
    }
    ARMED.store(false, Ordering::Relaxed);
    let rows = std::mem::take(&mut *ROWS.lock().unwrap());
    assert_eq!(rows.len(), TICKS as usize, "{} runs", rows.len());
    let used: u64 = rows.iter().sum();
    println!("{ANIM_LOD_PIN}: {} runs, {used} allocations", rows.len());
    assert_eq!(used, 0, "{ANIM_LOD_PIN} allocated in steady state");
    println!("anim_lod_pin_alloc: ok");
}
