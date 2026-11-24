//! Socket followers (ANIM-19): `anim.sockets` writes a follower's `WorldTransform` from its
//! character's pose after `anim.evaluate`.

use std::collections::BTreeMap;
use std::sync::Arc;

use euc_animation::fixture::{biped, biped_cycle};
use euc_animation::*;
use euc_ecs::{ChildOf, Entity, ExecutorMode, World, WorldDesc};
use euc_math::{DVec3, Quat, Transform, Vec3, WorldPos};
use euc_physics::{PhysicsPlugin, PhysicsWorldDesc, SimJobs, WorldTransform};

const GRAPH: &str = r#"(
    version: 1,
    name: "walker",
    nodes: [(name: "walk", node: Clip((clip: "walk")))],
    root: "walk",
)"#;

const RIG: &str = r#"(
    sockets: [(name: "toe", joint: "foot_l", translation: (0.0, -0.05, 0.12), rotation: (0.0, 0.3826834, 0.0, 0.9238795))],
)"#;

fn wp(x: f64, y: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(x, y, z))
}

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

fn world(workers: usize) -> World {
    let mut world = World::new(WorldDesc::default());
    world.set_executor(ExecutorMode::Deterministic);
    world.insert_resource(SimJobs::new(workers));
    PhysicsPlugin::new(PhysicsWorldDesc {
        deterministic: true,
        ..PhysicsWorldDesc::default()
    })
    .install(&mut world)
    .unwrap();
    AnimationPlugin::default().install(&mut world);
    world
}

fn character(world: &mut World, at: WorldPos, yaw: f32) -> Entity {
    let e = world.spawn();
    world
        .insert(
            e,
            WorldTransform {
                position: at,
                rotation: Quat::from_axis_angle(Vec3::UP, yaw),
            },
        )
        .unwrap();
    world.insert(e, AnimGraphInstance::new(graph())).unwrap();
    world.insert(e, Pose::default()).unwrap();
    e
}

fn follower(world: &mut World, of: Entity, follow: SocketFollower) -> Entity {
    let f = world.spawn();
    world.insert(f, ChildOf(of)).unwrap();
    world.insert(f, follow).unwrap();
    f
}

fn transform(world: &World, e: Entity) -> WorldTransform {
    *world.get::<WorldTransform>(e).unwrap()
}

#[test]
fn follower_tracks_socket() {
    let mut w = world(0);
    let c = character(&mut w, wp(3.0, 0.0, -2.0), 0.7);
    let toe = follower(&mut w, c, SocketFollower::socket("toe"));
    // A joint with an offset of its own: 10 cm along the joint's +Y.
    let offset = Transform {
        translation: Vec3::new(0.0, 0.1, 0.0),
        ..Transform::IDENTITY
    };
    let head = follower(
        &mut w,
        c,
        SocketFollower {
            attach: SocketAttach::Joint(9),
            offset,
        },
    );
    let mut moved = 0.0f32;
    let mut last = None;
    for tick in 0..60 {
        // The character walks, so the follower follows both the clip and the capsule.
        let at = wp(3.0 + tick as f64 * 0.02, 0.0, -2.0);
        let rot = transform(&w, c).rotation;
        w.insert(
            c,
            WorldTransform {
                position: at,
                rotation: rot,
            },
        )
        .unwrap();
        w.run_schedule();
        let skel = Arc::clone(&w.get::<AnimGraphInstance>(c).unwrap().graph().skeleton);
        let pose = w.get::<Pose>(c).unwrap().clone();
        let placement = placement_of(&w, c);
        let (want, want_rot) = skel.socket_world("toe", &pose, placement).unwrap();
        let got = transform(&w, toe);
        let err = got.position.relative_to(want).length();
        assert!(err < 1e-4, "tick {tick}: toe {err} m off");
        let dot = got.rotation.x * want_rot.x
            + got.rotation.y * want_rot.y
            + got.rotation.z * want_rot.z
            + got.rotation.w * want_rot.w;
        assert!(dot.abs() > 0.99999, "tick {tick}: toe rotation {dot}");
        // The head joint plus 10 cm along its own +Y.
        let mut model = vec![Transform::IDENTITY; skel.len()];
        pose.model_transforms(&skel, &mut model);
        let j = model[9];
        let local = j.translation + j.rotation.rotate(Vec3::new(0.0, 0.1, 0.0) * j.scale.y);
        let want_head = placement.to_world(local);
        let err = transform(&w, head).position.relative_to(want_head).length();
        assert!(err < 1e-4, "tick {tick}: head {err} m off");
        if let Some(l) = last {
            moved += got.position.relative_to(l).length();
        }
        last = Some(got.position);
    }
    assert!(moved > 0.5, "the toe moved only {moved} m");
    let stats = w.resource::<AnimStats>().unwrap();
    assert_eq!(stats.socket_errors, 0);
}

#[test]
fn follower_with_missing_socket_keeps_last_transform_and_counts_an_error() {
    let mut w = world(0);
    let c = character(&mut w, wp(0.0, 0.0, 0.0), 0.0);
    let missing = follower(&mut w, c, SocketFollower::socket("no_such_socket"));
    let bad_joint = follower(&mut w, c, SocketFollower::joint(200));
    let kept = WorldTransform::at(wp(5.0, 6.0, 7.0));
    w.insert(missing, kept).unwrap();
    for _ in 0..3 {
        w.run_schedule();
        assert_eq!(transform(&w, missing), kept);
        assert!(w.get::<WorldTransform>(bad_joint).is_none());
        let stats = w.resource::<AnimStats>().unwrap();
        assert_eq!(stats.socket_errors, 2, "{stats:?}");
        assert!(stats.last_error.is_some());
    }
    // The socket appears (a reload with a rig that has it): the follower moves to it.
    w.insert(missing, SocketFollower::socket("toe")).unwrap();
    w.run_schedule();
    assert_ne!(transform(&w, missing), kept);
    assert_eq!(w.resource::<AnimStats>().unwrap().socket_errors, 1);
}

fn run(workers: usize) -> u64 {
    let mut w = world(workers);
    let mut followers = Vec::new();
    for i in 0..40 {
        let c = character(
            &mut w,
            wp(i as f64 * 1.5, 0.0, (i % 5) as f64),
            i as f32 * 0.3,
        );
        followers.push(follower(&mut w, c, SocketFollower::socket("toe")));
        followers.push(follower(&mut w, c, SocketFollower::joint((i % 10) as u16)));
    }
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    let mut mix = |v: u64| {
        h ^= v;
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    };
    for _ in 0..30 {
        w.run_schedule();
        for f in &followers {
            let t = transform(&w, *f);
            let p = t.position.0;
            for v in [p.x, p.y, p.z] {
                mix(v.to_bits());
            }
            for v in [t.rotation.x, t.rotation.y, t.rotation.z, t.rotation.w] {
                mix(u64::from(v.to_bits()));
            }
        }
    }
    h
}

#[test]
fn followers_hash_the_same_across_worker_counts() {
    let one = run(0);
    assert_eq!(run(1), one);
    assert_eq!(run(4), one);
}
