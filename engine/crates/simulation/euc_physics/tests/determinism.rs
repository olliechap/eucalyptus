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

    let onto = |desc| PhysicsWorld::new(desc).unwrap().restore(&snapshot);
    let other = onto(PhysicsWorldDesc {
        tick_hz: 50,
        ..PhysicsWorldDesc::default()
    });
    assert!(matches!(other, Err(PhysicsError::SnapshotMismatch)));
    // Only the backend's step goes by this number.
    let other = onto(PhysicsWorldDesc {
        substeps: 2,
        ..PhysicsWorldDesc::default()
    });
    match PhysicsWorldDesc::default().in_house_step {
        true => other.unwrap(),
        false => assert!(matches!(other, Err(PhysicsError::SnapshotMismatch))),
    }
}

/// Cooked shapes, built once: a trimesh floor, a hull and a two-part compound.
fn cooked_shapes() -> &'static [CookedShapeRef; 3] {
    use euc_physics_cook::{cook_convex, cook_trimesh, ConvexMode, CookBudgets, MeshInput};
    static SHAPES: std::sync::OnceLock<[CookedShapeRef; 3]> = std::sync::OnceLock::new();
    SHAPES.get_or_init(|| {
        let budgets = CookBudgets::default();
        let floor = cook_trimesh(
            &MeshInput {
                positions: &[
                    [-30.0, 0.0, -30.0],
                    [30.0, 0.0, -30.0],
                    [30.0, 0.0, 30.0],
                    [-30.0, 0.0, 30.0],
                ],
                triangles: &[[0, 2, 1], [0, 3, 2]],
                materials: None,
            },
            &budgets,
        )
        .unwrap();
        // An octahedron, cooked as one hull.
        let hull = cook_convex(
            &MeshInput {
                positions: &[
                    [0.5, 0.0, 0.0],
                    [-0.5, 0.0, 0.0],
                    [0.0, 0.5, 0.0],
                    [0.0, -0.5, 0.0],
                    [0.0, 0.0, 0.5],
                    [0.0, 0.0, -0.5],
                ],
                triangles: &[
                    [0, 2, 4],
                    [2, 1, 4],
                    [1, 3, 4],
                    [3, 0, 4],
                    [2, 0, 5],
                    [1, 2, 5],
                    [3, 1, 5],
                    [0, 3, 5],
                ],
                materials: None,
            },
            &ConvexMode::Hull,
            &budgets,
        )
        .unwrap();
        // Two separate boxes in one mesh, decomposed.
        let (mut positions, mut triangles) = (Vec::new(), Vec::new());
        for (min, max) in [
            ([-0.6, -0.2, -0.2], [-0.2, 0.2, 0.2]),
            ([0.2, -0.2, -0.2], [0.6, 0.2, 0.2]),
        ] {
            let base = positions.len() as u32;
            for i in 0..8u32 {
                positions.push([
                    if i & 1 == 0 { min[0] } else { max[0] },
                    if i & 2 == 0 { min[1] } else { max[1] },
                    if i & 4 == 0 { min[2] } else { max[2] },
                ]);
            }
            for t in [
                [0, 2, 1],
                [1, 2, 3],
                [4, 5, 6],
                [5, 7, 6],
                [0, 1, 4],
                [1, 5, 4],
                [2, 6, 3],
                [3, 6, 7],
                [0, 4, 2],
                [2, 4, 6],
                [1, 3, 5],
                [3, 7, 5],
            ] {
                triangles.push([base + t[0], base + t[1], base + t[2]]);
            }
        }
        let compound = cook_convex(
            &MeshInput {
                positions: &positions,
                triangles: &triangles,
                materials: None,
            },
            &ConvexMode::Decompose(Default::default()),
            &budgets,
        )
        .unwrap();
        [floor, hull, compound].map(|c| CookedShapeRef::decode(&c.bytes).unwrap())
    })
}

/// A cooked floor with a pile of cooked hulls and compounds dropping on it.
fn cooked_scene() -> Scene {
    let [floor, hull, compound] = cooked_shapes().clone();
    let mut world = PhysicsWorld::new(PhysicsWorldDesc {
        deterministic: true,
        batch_ray_bucket: 5,
        ..PhysicsWorldDesc::default()
    })
    .unwrap();
    let ground = world
        .create_body(&BodyDesc::fixed(wp(0.0, 0.0, 0.0)))
        .unwrap();
    world
        .attach_collider(ground, &ColliderDesc::new(ShapeRef::Cooked(floor)))
        .unwrap();
    for i in 0..30u32 {
        let x = f64::from(i % 5) * 1.3 - 2.6;
        let y = 1.0 + f64::from(i / 5) * 1.2;
        let z = f64::from(i % 3) * 0.4;
        let body = world
            .create_body(&BodyDesc {
                rotation: Quat::from_axis_angle(Vec3::Y, i as f32 * 0.3),
                ..BodyDesc::dynamic(wp(x, y, z))
            })
            .unwrap();
        let shape = if i % 2 == 0 { &hull } else { &compound };
        world
            .attach_collider(body, &ColliderDesc::new(ShapeRef::Cooked(shape.clone())))
            .unwrap();
    }
    assert_eq!(world.cooked_shape_count(), 3);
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

#[test]
fn cooked_scene_is_bit_identical_across_worker_counts() {
    let reference = run(&mut cooked_scene(), &JobSystem::new(0), 0, 240);
    assert_ne!(reference[10], reference[200]);
    for workers in [0, 1, 2, 4] {
        let hashes = run(&mut cooked_scene(), &JobSystem::new(workers), 0, 240);
        let first = reference.iter().zip(&hashes).position(|(a, b)| a != b);
        assert_eq!(
            first, None,
            "workers {workers}: first divergence at tick {first:?}"
        );
    }
}
