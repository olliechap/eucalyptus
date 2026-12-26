//! PHYS-09c, PHYS-10b: once warm, a step with in-house detection, or all in-house, allocates no more than the backend's, on
//! bodies that move every tick, over a floor of one mesh and over two side by side (PHYS-09d). Its own test binary without libtest's harness, so nothing else allocates
//! while the counting allocator counts.

use euc_kernel::JobSystem;
use euc_math::{DVec3, Quat, Vec3, WorldPos};
use euc_memory::CountingAllocator;
use euc_physics::*;

#[global_allocator]
static GLOBAL: CountingAllocator = CountingAllocator::new();

/// The allocations of 240 warm steps of the in-house step in which 40 bodies hit a wall at 90 m/s every eighth, so that each is swept
/// and its pairs come and go (PHYS-70).
fn swept(shape: &ShapeRef, wall: &ShapeRef) -> u64 {
    let jobs = JobSystem::new(0);
    let mut w = PhysicsWorld::new(PhysicsWorldDesc {
        deterministic: true,
        rewind_ticks: 0,
        in_house_detection: true,
        in_house_step: true,
        ..PhysicsWorldDesc::default()
    })
    .unwrap();
    let place = |i: i32| WorldPos(DVec3::new(-5.0, (i % 8 - 4).into(), (i / 8 - 2).into()));
    let stands = w.create_body(&BodyDesc::fixed(WorldPos::ORIGIN));
    let wall = ColliderDesc::new(wall.clone());
    w.attach_collider(stands.unwrap(), &wall).unwrap();
    let bodies: Vec<_> = (0..40)
        .map(|i| {
            let b = w.create_body(&BodyDesc::dynamic(place(i))).unwrap();
            w.attach_collider(b, &ColliderDesc::new(shape.clone()))
                .unwrap();
            b
        })
        .collect();
    let run = |w: &mut PhysicsWorld| {
        for tick in 0..240 {
            if tick % 8 == 0 {
                for (i, b) in (0..).zip(&bodies) {
                    let turn =
                        Quat::from_axis_angle(Vec3::new(0.6, 0.0, 0.8), (i * 7 + tick) as f32);
                    w.teleport_body(*b, place(i), turn).unwrap();
                    w.set_velocity(*b, Vec3::X * 90.0, Vec3::ZERO).unwrap();
                }
            }
            w.step(&jobs, 1.0 / 60.0);
        }
    };
    run(&mut w);
    let before = GLOBAL.report().allocations;
    run(&mut w);
    GLOBAL.report().allocations - before
}

/// The allocations of 60 warm steps on a floor of so many meshes, with detection in-house, or the whole step.
fn allocations([detection, step]: [bool; 2], floors: usize) -> u64 {
    let jobs = JobSystem::new(0);
    let mut w = PhysicsWorld::new(PhysicsWorldDesc {
        deterministic: true,
        rewind_ticks: 0,
        in_house_detection: detection,
        in_house_step: step,
        ..PhysicsWorldDesc::default()
    })
    .unwrap();
    let at = |x: f32, y: f32, z: f32| WorldPos(DVec3::new(x.into(), y.into(), z.into()));
    let side = 21;
    for piece in 0..floors {
        let wide = 20.0 / floors as f32;
        let across = |i: u32| wide * (piece as f32 + (i % side) as f32 / 20.0) - 10.0;
        let vertices = (0..side * side)
            .map(|i| Vec3::new(across(i), 0.0, (i / side) as f32 - 10.0))
            .collect();
        let indices = (0..side * (side - 1))
            .filter(|i| i % side != side - 1)
            .flat_map(|i| [[i, i + side, i + 1], [i + 1, i + side, i + side + 1]])
            .collect();
        let mesh = ShapeRef::TriMesh { vertices, indices };
        let floor = w.create_body(&BodyDesc::fixed(at(0.0, 0.0, 0.0))).unwrap();
        w.attach_collider(floor, &ColliderDesc::new(mesh)).unwrap();
    }
    let corners = (0..8).map(|i| {
        let s = |bit: u32| if i & bit == 0 { -0.2 } else { 0.2 };
        Vec3::new(s(1), s(2), s(4))
    });
    let shapes = [
        ShapeRef::cuboid(Vec3::new(0.3, 0.2, 0.3)),
        ShapeRef::ConvexHull {
            points: corners.collect(),
        },
        ShapeRef::Cylinder {
            half_height: 0.2,
            radius: 0.3,
        },
    ];
    let mut bodies = Vec::new();
    for i in 0..45 {
        let place = at(
            (i % 5) as f32 - 2.0,
            0.2 + (i / 15) as f32 * 0.4,
            (i / 5 % 3) as f32,
        );
        let body = BodyDesc {
            can_sleep: false,
            rotation: Quat::IDENTITY,
            ..BodyDesc::dynamic(place)
        };
        let b = w.create_body(&body).unwrap();
        let shape = shapes[i / 15 % 3].clone();
        w.attach_collider(b, &ColliderDesc::new(shape)).unwrap();
        bodies.push(b);
    }
    let step = |w: &mut PhysicsWorld, tick: i32| {
        // A gentle push to and fro, so every pair is worked out again each tick.
        let push = if tick % 2 == 0 { 0.02 } else { -0.02 };
        for b in &bodies {
            w.set_velocity(*b, Vec3::new(push, 0.0, 0.0), Vec3::ZERO)
                .unwrap();
        }
        w.step(&jobs, 1.0 / 60.0);
    };
    for tick in 0..120 {
        step(&mut w, tick);
    }
    let before = GLOBAL.report().allocations;
    for tick in 0..60 {
        step(&mut w, tick);
    }
    GLOBAL.report().allocations - before
}

fn main() {
    for floors in [1, 2] {
        let kinds = [[false; 2], [true, false], [true; 2]];
        let [backend, detection, step] = kinds.map(|kind| allocations(kind, floors));
        println!("detection_alloc: on {floors} floors 60 warm steps allocate {detection} times with in-house detection, {step} all in-house and {backend} with the backend");
        assert!(detection <= backend && step == 0);
    }
    let corners = (0..8).map(|i| {
        let s = |bit: u32| if i & bit == 0 { -0.2 } else { 0.2 };
        Vec3::new(s(1), s(2), s(4))
    });
    let shapes = [
        ShapeRef::sphere(0.2),
        ShapeRef::cuboid(Vec3::new(0.2, 0.2, 0.2)),
        ShapeRef::ConvexHull {
            points: corners.collect(),
        },
        ShapeRef::Cylinder {
            half_height: 0.2,
            radius: 0.2,
        },
    ];
    let sheet = ShapeRef::TriMesh {
        vertices: [(-20.0, -20.0), (20.0, -20.0), (20.0, 20.0), (-20.0, 20.0)]
            .map(|(y, z)| Vec3::new(0.0, y, z))
            .to_vec(),
        indices: vec![[0, 1, 2], [0, 2, 3]],
    };
    for wall in [ShapeRef::cuboid(Vec3::new(0.05, 20.0, 20.0)), sheet] {
        for shape in &shapes {
            let count = swept(shape, &wall);
            println!("detection_alloc: 240 warm steps of 40 swept bodies allocate {count} times");
            // The backend's tree lists the pairs that come in a list of its own.
            assert!(count <= 480);
        }
    }
}
