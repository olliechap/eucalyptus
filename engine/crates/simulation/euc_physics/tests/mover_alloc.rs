//! PHYS-25 PR B (R84(1)): once warm, `move_and_slide` with the mover allocates nothing, along
//! the walks of the cost row's scenes. Its own test binary without libtest's harness, so
//! nothing else allocates while the counting allocator counts.

use euc_math::{DVec3, Quat, Vec3, WorldPos};
use euc_memory::CountingAllocator;
use euc_physics::*;

#[global_allocator]
static GLOBAL: CountingAllocator = CountingAllocator::new();

fn wp(x: f64, y: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(x, y, z))
}

const V: f32 = 4.0 / 60.0;

fn world_of(bodies: &[(WorldPos, Vec3)]) -> PhysicsWorld {
    let mut w = PhysicsWorld::new(PhysicsWorldDesc {
        deterministic: true,
        ..PhysicsWorldDesc::default()
    })
    .unwrap();
    for &(at, half) in bodies {
        let b = w
            .create_body(&BodyDesc {
                rotation: Quat::IDENTITY,
                ..BodyDesc::fixed(at)
            })
            .unwrap();
        w.attach_collider(b, &ColliderDesc::new(ShapeRef::cuboid(half)))
            .unwrap();
    }
    w
}

/// Allocations over the second of two 600-tick walks, from the first walk's end.
fn walk(name: &str, bodies: &[(WorldPos, Vec3)], feet: WorldPos, wish: fn(usize) -> Vec3) -> u64 {
    let w = world_of(bodies);
    let q = w.query();
    let shape = CharacterShape::default();
    let settings = MoveSettings::default();
    let filter = QueryFilter::default();
    let mut at = feet;
    let step = |i: usize, at: &mut WorldPos| {
        *at = move_and_slide(&q, &shape, *at, wish(i), &settings, &filter).position;
    };
    for i in 0..600 {
        step(i, &mut at);
    }
    let before = GLOBAL.report().allocations;
    for i in 600..1200 {
        step(i, &mut at);
    }
    let n = GLOBAL.report().allocations - before;
    println!("mover_alloc: {name}: {n} allocations over 600 warm ticks");
    n
}

fn main() {
    let skin = f64::from(CharacterShape::default().skin);
    let mut total = 0;
    for off in [0.0, 1000.0] {
        let floor = (wp(off, -0.5, off), Vec3::new(20.0, 0.5, 20.0));
        total += walk(
            &format!("open field at {off} m"),
            &[floor],
            wp(off + f64::from(V / 0.01), skin, off),
            |i| {
                let a = 0.01 * i as f32;
                Vec3::new(-a.sin() * V, 0.0, a.cos() * V)
            },
        );
        total += walk(
            &format!("wall at {off} m"),
            &[floor, (wp(off + 1.5, 2.0, off), Vec3::new(0.5, 2.0, 10.0))],
            wp(off + 0.5, skin, off - 7.0),
            |i| {
                let s = if (i / 300).is_multiple_of(2) {
                    1.0
                } else {
                    -1.0
                };
                Vec3::new(1.0, 0.0, s) * (V * std::f32::consts::FRAC_1_SQRT_2)
            },
        );
    }
    assert_eq!(total, 0, "warm moves allocated");
}
