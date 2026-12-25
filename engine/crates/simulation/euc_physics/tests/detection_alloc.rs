//! PHYS-09c: once warm, a step with in-house detection allocates no more than one with the backend's, on
//! bodies that move every tick. Its own test binary without libtest's harness, so nothing else allocates
//! while the counting allocator counts.

use euc_kernel::JobSystem;
use euc_math::{DVec3, Quat, Vec3, WorldPos};
use euc_memory::CountingAllocator;
use euc_physics::*;

#[global_allocator]
static GLOBAL: CountingAllocator = CountingAllocator::new();

/// The allocations of 60 warm steps.
fn allocations(in_house: bool) -> u64 {
    let jobs = JobSystem::new(0);
    let mut w = PhysicsWorld::new(PhysicsWorldDesc {
        deterministic: true,
        rewind_ticks: 0,
        in_house_detection: in_house,
        ..PhysicsWorldDesc::default()
    })
    .unwrap();
    let at = |x: f32, y: f32, z: f32| WorldPos(DVec3::new(x.into(), y.into(), z.into()));
    let floor = w.create_body(&BodyDesc::fixed(at(0.0, 0.0, 0.0))).unwrap();
    let side = 21;
    let vertices = (0..side * side)
        .map(|i| Vec3::new((i % side) as f32 - 10.0, 0.0, (i / side) as f32 - 10.0))
        .collect();
    let indices = (0..side * (side - 1))
        .filter(|i| i % side != side - 1)
        .flat_map(|i| [[i, i + side, i + 1], [i + 1, i + side, i + side + 1]])
        .collect();
    let mesh = ShapeRef::TriMesh { vertices, indices };
    w.attach_collider(floor, &ColliderDesc::new(mesh)).unwrap();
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
    let [backend, in_house] = [false, true].map(allocations);
    println!("detection_alloc: 60 warm steps allocate {in_house} times, with the backend's detection {backend}");
    assert!(in_house <= backend);
}
