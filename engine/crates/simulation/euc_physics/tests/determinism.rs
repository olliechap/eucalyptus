//! Replay tests: the same scene and inputs give bit-identical state hashes on every run, with
//! every worker count, and after a snapshot restore.

use euc_kernel::JobSystem;
use euc_math::{DVec3, Quat, Transform, Vec3, WorldPos};
use euc_physics::*;

fn wp(x: f64, y: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(x, y, z))
}

struct Scene {
    world: PhysicsWorld,
    mover: BodyHandle,
    rays: Vec<Ray>,
}

/// A pile of boxes and balls, a hinged plank, a kinematic sweeper and a ring of probe rays.
fn scene() -> Scene {
    let mut world = PhysicsWorld::new(PhysicsWorldDesc {
        deterministic: true,
        batch_ray_bucket: 5,
        ..PhysicsWorldDesc::default()
    })
    .unwrap();
    let ground = world
        .create_body(&BodyDesc::fixed(wp(0.0, -0.5, 0.0)))
        .unwrap();
    world
        .attach_collider(
            ground,
            &ColliderDesc::new(ShapeRef::cuboid(Vec3::new(30.0, 0.5, 30.0))),
        )
        .unwrap();
    for i in 0..40u32 {
        let x = f64::from(i % 5) * 1.05 - 2.0;
        let y = 0.6 + f64::from(i / 5) * 1.1;
        let z = f64::from(i % 3) * 0.3;
        let body = world
            .create_body(&BodyDesc {
                rotation: Quat::from_axis_angle(Vec3::Y, i as f32 * 0.1),
                ..BodyDesc::dynamic(wp(x, y, z))
            })
            .unwrap();
        let shape = if i % 4 == 0 {
            ShapeRef::sphere(0.45)
        } else if i % 4 == 1 {
            ShapeRef::capsule(0.2, 0.3)
        } else {
            ShapeRef::cuboid(Vec3::new(0.5, 0.5, 0.5))
        };
        world
            .attach_collider(body, &ColliderDesc::new(shape))
            .unwrap();
    }
    let plank = world
        .create_body(&BodyDesc::dynamic(wp(6.0, 2.0, 0.0)))
        .unwrap();
    world
        .attach_collider(
            plank,
            &ColliderDesc::new(ShapeRef::cuboid(Vec3::new(1.5, 0.1, 0.4))),
        )
        .unwrap();
    world
        .create_joint(&JointDesc {
            frame_a: Transform {
                translation: Vec3::new(-1.5, 0.0, 0.0),
                ..Transform::IDENTITY
            },
            frame_b: Transform {
                translation: Vec3::new(4.5, 2.0, 0.0),
                ..Transform::IDENTITY
            },
            ..JointDesc::new(
                plank,
                None,
                JointKind::Revolute {
                    axis: Vec3::Z,
                    limits: None,
                },
            )
        })
        .unwrap();
    let mover = world
        .create_body(&BodyDesc::kinematic(wp(-8.0, 0.6, 0.0)))
        .unwrap();
    world
        .attach_collider(mover, &ColliderDesc::new(ShapeRef::capsule(0.5, 0.5)))
        .unwrap();
    let rays = (0..37)
        .map(|i| {
            let a = i as f32 * 0.17;
            Ray::new(wp(0.0, 1.0, 0.0), Vec3::new(a.cos(), -0.05, a.sin()), 20.0)
        })
        .collect();
    Scene { world, mover, rays }
}

/// Runs `ticks` ticks and returns a hash per tick of the physics state and the batch rays.
fn run(scene: &mut Scene, jobs: &JobSystem, from: u32, ticks: u32) -> Vec<u64> {
    let mut hashes = Vec::new();
    let mut out = vec![None; scene.rays.len()];
    for t in from..from + ticks {
        let x = -8.0 + f64::from(t) * 0.05;
        scene
            .world
            .set_kinematic_target(scene.mover, wp(x, 0.6, 0.0), Quat::IDENTITY)
            .unwrap();
        scene.world.step(jobs, 1.0 / 60.0);
        let q = scene.world.query();
        q.batch_raycast(jobs, &scene.rays, &QueryFilter::default(), &mut out);
        let mut h = scene.world.state_hash();
        for hit in out.iter().flatten() {
            h = h.rotate_left(5) ^ u64::from(hit.distance.to_bits()) ^ hit.collider.to_bits();
        }
        hashes.push(h);
    }
    hashes
}

#[test]
fn replay_is_bit_identical_across_runs_and_worker_counts() {
    let reference = run(&mut scene(), &JobSystem::new(0), 0, 400);
    assert_eq!(reference.len(), 400);
    // The scene moves: hashes change over time.
    assert_ne!(reference[10], reference[200]);
    for workers in [0, 1, 2, 4] {
        let jobs = JobSystem::new(workers);
        for run_index in 0..2 {
            let hashes = run(&mut scene(), &jobs, 0, 400);
            let first = reference.iter().zip(&hashes).position(|(a, b)| a != b);
            assert_eq!(
                first, None,
                "workers {workers}, run {run_index}: first divergence at tick {first:?}"
            );
        }
    }
}

#[test]
fn rollback_resimulates_bit_identically() {
    let jobs = JobSystem::new(2);
    let mut s = scene();
    run(&mut s, &jobs, 0, 60);
    let snapshot = s.world.snapshot();
    assert_eq!(snapshot.tick(), 60);
    let first = run(&mut s, &jobs, 60, 16);
    s.world.restore(&snapshot).unwrap();
    assert_eq!(s.world.tick(), 60);
    let second = run(&mut s, &jobs, 60, 16);
    assert_eq!(first, second);

    let other = PhysicsWorld::new(PhysicsWorldDesc {
        substeps: 2,
        ..PhysicsWorldDesc::default()
    });
    assert!(matches!(
        other.unwrap().restore(&snapshot),
        Err(PhysicsError::SnapshotMismatch)
    ));
}
