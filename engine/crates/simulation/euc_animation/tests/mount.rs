//! Mounts (ANIM-09): `anim.mounts` seats a rider on a socket of its mount after
//! `anim.evaluate`, and leans it into the mount's acceleration.

use std::sync::Arc;

use euc_animation::fixture::{biped, biped_pose};
use euc_animation::*;
use euc_ecs::{Entity, ExecutorMode, World, WorldDesc};
use euc_math::{DVec3, Quat, Transform, Vec3, WorldPos};
use euc_physics::{PhysicsPlugin, PhysicsWorldDesc, SimJobs, WorldTransform};

const DT: f32 = 1.0 / 60.0;

const GRAPH: &str = r#"(
    version: 1,
    name: "stand",
    nodes: [(name: "idle", node: Clip((clip: "idle")))],
    root: "idle",
)"#;

// The seat: 30 cm above the spine joint, turned a little about +Y.
const RIG: &str = r#"(
    sockets: [(name: "saddle", joint: "spine", translation: (0.0, 0.3, 0.0), rotation: (0.0, 0.0998334, 0.0, 0.9950042))],
)"#;

fn wp(x: f64, y: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(x, y, z))
}

fn graph() -> Arc<BoundGraph> {
    let mut skel = Skeleton::from_ir(&biped()).unwrap();
    skel.apply_rig(&SkeletonRig::from_ron(RIG).unwrap())
        .unwrap();
    let skel = Arc::new(skel);
    let idle = Arc::new(AnimClip::from_ir(&biped_pose("idle", 1.0, 0.2, 0.1), &skel).unwrap());
    AnimGraph::from_ron(GRAPH)
        .unwrap()
        .bind(skel, |_| Some(Arc::clone(&idle)))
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

fn set(world: &mut World, e: Entity, at: WorldPos, yaw: f32) {
    world
        .insert(
            e,
            WorldTransform {
                position: at,
                rotation: Quat::from_axis_angle(Vec3::UP, yaw),
            },
        )
        .unwrap();
}

fn transform(world: &World, e: Entity) -> WorldTransform {
    *world.get::<WorldTransform>(e).unwrap()
}

fn qclose(a: Quat, b: Quat) -> bool {
    (a.x * b.x + a.y * b.y + a.z * b.z + a.w * b.w).abs() > 1.0 - 1e-6
}

#[test]
fn rider_follows_the_seat_socket() {
    let mut w = world(0);
    let mount = character(&mut w, wp(1.0, 0.0, 4.0), 0.4);
    let rider = character(&mut w, wp(0.0, 0.0, 0.0), 0.0);
    // The rider's rig faces the other way from its entity.
    w.insert(rider, ModelFacing(std::f32::consts::PI)).unwrap();
    let mut seat = RiderSeat::new(mount, SocketAttach::SocketName("saddle".into()));
    seat.blend_s = 0.0;
    w.insert(rider, seat).unwrap();
    for tick in 0..30 {
        let yaw = 0.4 + tick as f32 * 0.02;
        set(&mut w, mount, wp(1.0 + tick as f64 * 0.05, 0.0, 4.0), yaw);
        w.run_schedule();
        let want = seat_placement(
            &w,
            mount,
            &SocketAttach::SocketName("saddle".into()),
            &Transform::IDENTITY,
        )
        .unwrap();
        // The rider's model frame sits on the seat.
        let got = placement_of(&w, rider);
        assert!(
            got.position.relative_to(want.position).length() < 1e-5,
            "tick {tick}"
        );
        assert!(qclose(got.rotation, want.rotation), "tick {tick}");
        // The seat is the spine plus 30 cm, turned 0.2 rad more than the mount.
        let model_seat = want.rotation;
        assert!(qclose(
            model_seat,
            Quat::from_axis_angle(Vec3::UP, yaw + 0.2)
        ));
        assert!(w.get::<RiderSeat>(rider).unwrap().seated());
    }
    assert_eq!(w.resource::<AnimStats>().unwrap().mount_errors, 0);
}

#[test]
fn rider_blends_onto_the_seat() {
    let mut w = world(0);
    let mount = character(&mut w, wp(0.0, 0.0, 0.0), 0.0);
    let rider = character(&mut w, wp(2.0, 0.0, 0.0), 1.0);
    let mut seat = RiderSeat::new(mount, SocketAttach::SocketName("saddle".into()));
    seat.blend_s = 0.5;
    w.insert(rider, seat.clone()).unwrap();
    let saddle = |w: &World| seat_placement(w, mount, &seat.seat, &Transform::IDENTITY).unwrap();
    let mut last = f32::INFINITY;
    for tick in 1..=30 {
        w.run_schedule();
        let d = transform(&w, rider)
            .position
            .relative_to(saddle(&w).position)
            .length();
        assert!(d < last || d < 1e-6, "tick {tick}: {d} after {last}");
        last = d;
        if tick == 15 {
            assert!(d > 0.5 && d < 1.5, "half way: {d}");
            assert!(!w.get::<RiderSeat>(rider).unwrap().seated());
        }
    }
    assert!(last < 1e-5, "{last}");
    assert!(w.get::<RiderSeat>(rider).unwrap().seated());
    assert!(qclose(transform(&w, rider).rotation, saddle(&w).rotation));
}

/// A mount on a circle of radius 5 m at 5 m/s, counter-clockwise from above, facing along its
/// path; a rider seated with a lean on spine and head. Returns the rider's transform, pose
/// hash and tilt each tick.
fn ride(workers: usize, ticks: usize) -> (World, Entity, Vec<(WorldTransform, u64, Vec3)>) {
    let mut w = world(workers);
    let mount = character(&mut w, wp(5.0, 0.0, 0.0), std::f32::consts::PI);
    let rider = character(&mut w, wp(5.0, 1.0, 0.0), std::f32::consts::PI);
    let skel = Arc::clone(&w.get::<AnimGraphInstance>(rider).unwrap().graph().skeleton);
    let mut seat = RiderSeat::new(mount, SocketAttach::SocketName("saddle".into()));
    seat.blend_s = 0.0;
    w.insert(rider, seat).unwrap();
    w.insert(
        rider,
        RiderLean::new(&skel, &[("spine", 2.0), ("head", 1.0)]).unwrap(),
    )
    .unwrap();
    let omega = 1.0f64;
    let mut out = Vec::new();
    for tick in 0..ticks {
        let t = tick as f64 * f64::from(DT);
        let a = omega * t;
        set(
            &mut w,
            mount,
            wp(5.0 * a.cos(), 0.0, -5.0 * a.sin()),
            (a + std::f64::consts::PI) as f32,
        );
        w.run_schedule();
        out.push((
            transform(&w, rider),
            w.get::<Pose>(rider).unwrap().hash(),
            w.get::<RiderLean>(rider).unwrap().tilt(),
        ));
    }
    (w, rider, out)
}

#[test]
fn rider_leans_into_a_turn() {
    let (w, rider, out) = ride(0, 90);
    let lean = w.get::<RiderLean>(rider).unwrap();
    let tilt = lean.tilt();
    // 5 m/s on 5 m is 5 m/s² toward the centre, about 0.51 g: 0.18 rad at 0.35 rad per g.
    let want = 0.35 * 5.0 / 9.80665;
    assert!((tilt.length() - want).abs() < 0.01, "tilt {tilt:?}");
    assert!(tilt.length() <= lean.max_angle + 1e-6);
    // Toward the centre of the circle, in the world.
    let placement = placement_of(&w, rider);
    let world_tilt = placement.rotation.rotate(tilt);
    let to_centre = WorldPos::ORIGIN.relative_to(placement.position);
    let to_centre = Vec3::new(to_centre.x, 0.0, to_centre.z).normalize_or_zero();
    assert!(
        world_tilt.normalize_or_zero().dot(to_centre) > 0.99,
        "{world_tilt:?}"
    );
    // The head moved toward the centre from where the clip put it.
    let skel = Arc::clone(&w.get::<AnimGraphInstance>(rider).unwrap().graph().skeleton);
    let mut model = vec![Transform::IDENTITY; skel.len()];
    w.get::<Pose>(rider)
        .unwrap()
        .model_transforms(&skel, &mut model);
    let mut plain = Pose::rest(&skel);
    w.get::<AnimGraphInstance>(rider)
        .unwrap()
        .clone()
        .evaluate(DT, &mut plain, &mut Vec::new())
        .unwrap();
    let mut unleant = vec![Transform::IDENTITY; skel.len()];
    plain.model_transforms(&skel, &mut unleant);
    let head = skel.find("head").unwrap() as usize;
    let moved = model[head].translation - unleant[head].translation;
    assert!(
        moved.dot(tilt.normalize_or_zero()) > 0.05,
        "head moved {moved:?}"
    );
    // At the start the mount had no history, so the rider did not lean.
    assert_eq!(out[0].2, Vec3::ZERO);
}

#[test]
fn a_mount_error_keeps_the_rider_and_counts() {
    let mut w = world(0);
    let mount = character(&mut w, wp(0.0, 0.0, 0.0), 0.0);
    let rider = character(&mut w, wp(3.0, 0.0, 1.0), 0.5);
    w.insert(
        rider,
        RiderSeat::new(mount, SocketAttach::SocketName("missing".into())),
    )
    .unwrap();
    let before = transform(&w, rider);
    w.run_schedule();
    assert_eq!(transform(&w, rider), before);
    let stats = w.resource::<AnimStats>().unwrap();
    assert_eq!(stats.mount_errors, 1);
    assert!(stats.last_error.as_deref().unwrap().contains("missing"));
    // A joint index past the skeleton is the same error; a joint inside it seats.
    w.insert(rider, RiderSeat::new(mount, SocketAttach::Joint(99)))
        .unwrap();
    w.run_schedule();
    assert_eq!(w.resource::<AnimStats>().unwrap().mount_errors, 1);
    w.insert(rider, RiderSeat::new(mount, SocketAttach::Joint(8)))
        .unwrap();
    for _ in 0..20 {
        w.run_schedule();
    }
    assert_eq!(w.resource::<AnimStats>().unwrap().mount_errors, 0);
    assert!(
        transform(&w, rider)
            .position
            .relative_to(wp(0.0, 1.1, 0.0))
            .length()
            < 1e-5
    );
}

#[test]
fn mounts_are_deterministic_across_worker_counts() {
    let (_, _, one) = ride(0, 60);
    let (_, _, four) = ride(4, 60);
    for (k, (a, b)) in one.iter().zip(&four).enumerate() {
        assert_eq!(a, b, "tick {k}");
    }
}

#[test]
fn lean_refuses_bad_joints() {
    let skel = Skeleton::from_ir(&biped()).unwrap();
    assert!(RiderLean::new(&skel, &[]).is_err());
    assert!(RiderLean::new(&skel, &[("nope", 1.0)]).is_err());
    assert!(RiderLean::new(&skel, &[("spine", 1.0), ("spine", 1.0)]).is_err());
    assert!(RiderLean::new(&skel, &[("spine", 0.0)]).is_err());
    let lean = RiderLean::new(&skel, &[("head", 1.0), ("spine", 3.0)]).unwrap();
    // Parent first, shares normalised.
    assert_eq!(lean.joints(), &[(8, 0.75), (9, 0.25)]);
}
