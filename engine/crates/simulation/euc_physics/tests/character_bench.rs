//! PHYS-21, PHYS-22 and PHYS-24 cost: `move_and_slide` in an open field, along a wall, in a
//! pinch and in a crowd of 16 pawns in contact, now and as main had it before them (the
//! `test-faults` switches; PHYS-24's both with its clip off and before its core query). Run with
//! `--ignored --nocapture`; each sample is 1,000 moves (the crowd: 100 ticks of 16).

use euc_math::{DVec3, Quat, Vec3, WorldPos};
use euc_physics::*;
use euc_verify_harness::bench::measure;

fn wp(x: f64, y: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(x, y, z))
}

fn world() -> PhysicsWorld {
    let mut world = PhysicsWorld::new(PhysicsWorldDesc {
        deterministic: true,
        ..PhysicsWorldDesc::default()
    })
    .unwrap();
    let floor = world
        .create_body(&BodyDesc::fixed(wp(0.0, -0.5, 0.0)))
        .unwrap();
    world
        .attach_collider(
            floor,
            &ColliderDesc::new(ShapeRef::cuboid(Vec3::new(50.0, 0.5, 50.0))),
        )
        .unwrap();
    world
}

fn character(world: &mut PhysicsWorld, x: f64, z: f64) -> BodyHandle {
    let shape = CharacterShape::default();
    let b = world
        .create_body(&BodyDesc::kinematic(wp(
            x,
            f64::from(shape.center_height()),
            z,
        )))
        .unwrap();
    world
        .attach_collider(
            b,
            &ColliderDesc {
                character: true,
                ..ColliderDesc::new(ShapeRef::capsule(shape.half_height, shape.radius))
            },
        )
        .unwrap();
    b
}

fn wall(world: &mut PhysicsWorld, face_x: f64) {
    let b = world
        .create_body(&BodyDesc {
            rotation: Quat::IDENTITY,
            ..BodyDesc::fixed(wp(face_x + 0.5, 1.0, 0.0))
        })
        .unwrap();
    world
        .attach_collider(
            b,
            &ColliderDesc::new(ShapeRef::cuboid(Vec3::new(0.5, 2.0, 20.0))),
        )
        .unwrap();
}

fn both(name: &str, mut body: impl FnMut()) {
    measure(&format!("euc_physics::{name}"), &mut body);
    // PHYS-24: the core query with no clip or hull frame, and without the core query.
    let was = euc_physics::faults::set_cuboid_clip_off(true);
    measure(&format!("euc_physics::{name}_unclipped"), &mut body);
    euc_physics::faults::set_cuboid_clip_off(was);
    let was = euc_physics::faults::set_core_query_off(true);
    measure(&format!("euc_physics::{name}_before_phys24"), &mut body);
    euc_physics::faults::set_core_query_off(was);
    let was_static_last = euc_physics::faults::set_static_last_off(true);
    let was_pair = euc_physics::faults::set_capsule_pair_off(true);
    measure(&format!("euc_physics::{name}_before"), &mut body);
    euc_physics::faults::set_static_last_off(was_static_last);
    euc_physics::faults::set_capsule_pair_off(was_pair);
}

fn moves(q: &SceneQuery, from: WorldPos, step: Vec3) {
    let shape = CharacterShape::default();
    for _ in 0..1_000 {
        std::hint::black_box(move_and_slide(
            q,
            &shape,
            from,
            step,
            &MoveSettings::default(),
            &QueryFilter::default(),
        ));
    }
}

#[test]
#[ignore = "a benchmark"]
fn bench_move_and_slide_open_field() {
    // Alone in this process for the whole bench (VER-26).
    let _alone = euc_verify_harness::bench::exclusive();
    let w = world();
    let q = w.query();
    both("bench_move_and_slide_open_field", || {
        moves(&q, wp(0.0, 0.0, 0.0), Vec3::new(0.07, 0.0, 0.0))
    });
}

#[test]
#[ignore = "a benchmark"]
fn bench_move_and_slide_along_a_wall() {
    // Alone in this process for the whole bench (VER-26).
    let _alone = euc_verify_harness::bench::exclusive();
    let mut w = world();
    wall(&mut w, 0.37);
    let q = w.query();
    both("bench_move_and_slide_along_a_wall", || {
        moves(&q, wp(0.0, 0.0, 0.0), Vec3::new(0.0, 0.0, 0.07))
    });
}

#[test]
#[ignore = "a benchmark"]
fn bench_move_and_slide_pinch() {
    // Alone in this process for the whole bench (VER-26).
    let _alone = euc_verify_harness::bench::exclusive();
    let mut w = world();
    wall(&mut w, 0.35);
    character(&mut w, -0.6, 0.0);
    let q = w.query();
    both("bench_move_and_slide_pinch", || {
        moves(&q, wp(0.0, 0.0, 0.0), Vec3::new(0.0, 0.0, 0.07))
    });
}

#[test]
#[ignore = "a benchmark"]
fn bench_move_and_slide_crowd_16() {
    // Alone in this process for the whole bench (VER-26).
    let _alone = euc_verify_harness::bench::exclusive();
    let mut w = world();
    let mut at = Vec::new();
    for i in 0..4 {
        for j in 0..4 {
            let (x, z) = (f64::from(i) * 0.65, f64::from(j) * 0.65);
            at.push((character(&mut w, x, z), wp(x, 0.0, z)));
        }
    }
    let q = w.query();
    let shape = CharacterShape::default();
    both("bench_move_and_slide_crowd_16", || {
        for _ in 0..100 {
            for (body, from) in &at {
                std::hint::black_box(move_and_slide(
                    &q,
                    &shape,
                    *from,
                    Vec3::new(0.05, 0.0, 0.03),
                    &MoveSettings::default(),
                    &QueryFilter::default().exclude_body(*body),
                ));
            }
        }
    });
}

/// PHYS-29 (D10): a floor and a wall of 2 m triangles, as one trimesh collider each.
fn trimesh_world(wall_x: Option<f64>) -> PhysicsWorld {
    let mut world = PhysicsWorld::new(PhysicsWorldDesc {
        deterministic: true,
        ..PhysicsWorldDesc::default()
    })
    .unwrap();
    fn grid(n: u32, cell: f32, at: impl Fn(f32, f32) -> Vec3) -> ShapeRef {
        let l = n as f32 * cell * 0.5;
        let mut vertices = Vec::new();
        for i in 0..=n {
            for j in 0..=n {
                vertices.push(at(-l + j as f32 * cell, -l + i as f32 * cell));
            }
        }
        let id = |i: u32, j: u32| i * (n + 1) + j;
        let mut indices = Vec::new();
        for i in 0..n {
            for j in 0..n {
                indices.push([id(i, j), id(i + 1, j + 1), id(i, j + 1)]);
                indices.push([id(i, j), id(i + 1, j), id(i + 1, j + 1)]);
            }
        }
        ShapeRef::TriMesh { vertices, indices }
    }
    let floor = world
        .create_body(&BodyDesc::fixed(wp(0.0, 0.0, 0.0)))
        .unwrap();
    world
        .attach_collider(
            floor,
            &ColliderDesc::new(grid(50, 2.0, |a, b| Vec3::new(a, 0.0, b))),
        )
        .unwrap();
    if let Some(x) = wall_x {
        let wall = world
            .create_body(&BodyDesc::fixed(wp(x, 0.0, 0.0)))
            .unwrap();
        world
            .attach_collider(
                wall,
                &ColliderDesc::new(grid(20, 2.0, |a, b| Vec3::new(0.0, a, b))),
            )
            .unwrap();
    }
    world
}

/// PHYS-29 against PHYS-24's composite path (`rebase` off).
fn against_phys24(name: &str, mut body: impl FnMut()) {
    measure(&format!("euc_physics::{name}"), &mut body);
    let was = euc_physics::faults::set_rebase_off(true);
    measure(&format!("euc_physics::{name}_phys24"), &mut body);
    euc_physics::faults::set_rebase_off(was);
}

#[test]
#[ignore = "a benchmark"]
fn bench_move_and_slide_on_a_trimesh_floor() {
    // Alone in this process for the whole bench (VER-26).
    let _alone = euc_verify_harness::bench::exclusive();
    let w = trimesh_world(None);
    let q = w.query();
    against_phys24("bench_move_and_slide_on_a_trimesh_floor", || {
        moves(&q, wp(0.37, 0.0, -0.81), Vec3::new(0.07, 0.0, 0.0))
    });
}

#[test]
#[ignore = "a benchmark"]
fn bench_move_and_slide_along_a_trimesh_wall() {
    // Alone in this process for the whole bench (VER-26).
    let _alone = euc_verify_harness::bench::exclusive();
    let w = trimesh_world(Some(0.37));
    let q = w.query();
    against_phys24("bench_move_and_slide_along_a_trimesh_wall", || {
        moves(&q, wp(0.0, 0.0, -0.81), Vec3::new(0.0, 0.0, 0.07))
    });
}
