//! `anim.sockets` allocates nothing in steady state: it keeps its queries and scratch lists
//! across ticks. Its own test binary without libtest's harness, so nothing else allocates on
//! another thread while the counting allocator counts.
//!
//! The tick also runs physics and `anim.evaluate`, so the test runs two worlds with the same
//! characters and child entities, whose children are socket followers in one only, and checks
//! the one with followers allocates exactly as much: what `anim.sockets` adds is nothing.

use std::collections::BTreeMap;
use std::sync::Arc;

use euc_animation::fixture::{biped, biped_cycle};
use euc_animation::*;
use euc_ecs::{ChildOf, Entity, ExecutorMode, World, WorldDesc};
use euc_math::{DVec3, Quat, Transform, Vec3, WorldPos};
use euc_memory::CountingAllocator;
use euc_physics::{PhysicsPlugin, PhysicsWorldDesc, SimJobs, WorldTransform};

#[global_allocator]
static GLOBAL: CountingAllocator = CountingAllocator::new();

const GRAPH: &str = r#"(
    version: 1,
    name: "walker",
    nodes: [(name: "walk", node: Clip((clip: "walk")))],
    root: "walk",
)"#;

const RIG: &str = r#"(
    sockets: [(name: "toe", joint: "foot_l", translation: (0.0, -0.05, 0.12), rotation: (0.0, 0.3826834, 0.0, 0.9238795))],
)"#;

const CHARACTERS: usize = 8;
const TICKS: usize = 240;

fn graph() -> Arc<BoundGraph> {
    let mut skel = Skeleton::from_ir(&biped()).unwrap();
    skel.apply_rig(&SkeletonRig::from_ron(RIG).unwrap())
        .unwrap();
    let skel = Arc::new(skel);
    let clips: BTreeMap<String, Arc<AnimClip>> = [biped_cycle("walk", 1.0, 0.5, 0.0)]
        .iter()
        .map(|c| {
            (
                c.name.clone(),
                Arc::new(AnimClip::from_ir(c, &skel).unwrap()),
            )
        })
        .collect();
    AnimGraph::from_ron(GRAPH)
        .unwrap()
        .bind(skel, |n| clips.get(n).cloned())
        .unwrap()
}

/// A world with `CHARACTERS` walking characters, each with two child entities: socket
/// followers (a socket, and a joint with an offset) when `followers` is set, else the same
/// children with a transform and no `SocketFollower`, so the two worlds differ only in what
/// `anim.sockets` does.
fn world(graph: &Arc<BoundGraph>, followers: bool) -> (World, Vec<Entity>) {
    let mut world = World::new(WorldDesc::default());
    world.set_executor(ExecutorMode::Deterministic);
    world.insert_resource(SimJobs::new(0));
    PhysicsPlugin::new(PhysicsWorldDesc {
        deterministic: true,
        ..PhysicsWorldDesc::default()
    })
    .install(&mut world)
    .unwrap();
    AnimationPlugin::default().install(&mut world);
    let mut all = Vec::new();
    for i in 0..CHARACTERS {
        let c = world.spawn();
        world
            .insert(
                c,
                WorldTransform {
                    position: WorldPos(DVec3::new(i as f64 * 2.0, 0.0, 0.0)),
                    rotation: Quat::from_axis_angle(Vec3::UP, i as f32 * 0.3),
                },
            )
            .unwrap();
        world
            .insert(c, AnimGraphInstance::new(Arc::clone(graph)))
            .unwrap();
        world.insert(c, Pose::default()).unwrap();
        {
            for follow in [
                SocketFollower::socket("toe"),
                SocketFollower {
                    attach: SocketAttach::Joint(9),
                    offset: Transform {
                        translation: Vec3::new(0.0, 0.1, 0.0),
                        ..Transform::IDENTITY
                    },
                },
            ] {
                let f = world.spawn();
                world.insert(f, ChildOf(c)).unwrap();
                if followers {
                    world.insert(f, follow).unwrap();
                } else {
                    // The same child entity with a transform, which nothing places.
                    world.insert(f, WorldTransform::default()).unwrap();
                }
                all.push(f);
            }
        }
    }
    (world, all)
}

/// Allocations over `TICKS` ticks after a warm-up.
fn steady(world: &mut World) -> u64 {
    for _ in 0..8 {
        world.run_schedule();
    }
    let before = GLOBAL.report().allocations;
    for _ in 0..TICKS {
        world.run_schedule();
    }
    GLOBAL.report().allocations - before
}

fn main() {
    let graph = graph();
    let (mut plain, children) = world(&graph, false);
    assert_eq!(children.len(), CHARACTERS * 2);
    let (mut followed, followers) = world(&graph, true);
    let base = steady(&mut plain);
    let with = steady(&mut followed);
    // Only `anim.sockets` gives a follower a transform: every one was placed.
    assert!(followers
        .iter()
        .all(|f| followed.get::<WorldTransform>(*f).is_some()));
    let stats = followed.resource::<AnimStats>().unwrap();
    assert_eq!(stats.socket_errors, 0);
    assert_eq!(
        with,
        base,
        "anim.sockets allocated {} times over {TICKS} ticks with {} followers",
        with as i64 - base as i64,
        followers.len()
    );
    println!(
        "anim.sockets: {} followers over {TICKS} ticks allocated nothing ({base} allocations \
         in the rest of the tick)",
        followers.len()
    );
}
