//! PHYS-09d in the step, with the in-house detection: a box slides over the ridge between two terrain tiles
//! as over one field, on one side of a region's edge or on both, and a step, a wall and a lip that are
//! colliders of their own still stop it.

use euc_kernel::JobSystem;
use euc_math::{DVec3, Vec3, WorldPos};
use euc_physics::*;

const DT: f64 = 1.0 / 60.0;
/// Half of the box.
const HALF: f32 = 0.5;

/// A world about `origin` in which nothing has friction.
fn world(origin: WorldPos, regions: Option<RegionGrid>) -> PhysicsWorld {
    let mut materials = MaterialTable::new();
    let ice = PhysicsMaterial {
        dynamic_friction: 0.0,
        friction_combine: CombineMode::Min,
        ..PhysicsMaterial::default()
    };
    assert_eq!(materials.add(ice).unwrap(), PhysicsMaterialId(1));
    PhysicsWorld::new(PhysicsWorldDesc {
        deterministic: true,
        in_house_detection: true,
        materials,
        origin,
        regions,
        ..PhysicsWorldDesc::default()
    })
    .unwrap()
}

fn add(w: &mut PhysicsWorld, body: &BodyDesc, shape: ShapeRef) -> BodyHandle {
    let b = w.create_body(body).unwrap();
    let mut collider = ColliderDesc::new(shape);
    collider.material = PhysicsMaterialId(1);
    w.attach_collider(b, &collider).unwrap();
    b
}

/// Terrain of 1 m cells from `x0` to `x1`, 16 m wide, that rises to a ridge at `x = 0` and falls again.
fn tile(w: &mut PhysicsWorld, origin: WorldPos, x0: i32, x1: i32, slope: f32) {
    let (rows, cols) = (17, (x1 - x0) as u32 + 1);
    let heights = (0..rows * cols)
        .map(|i| -slope * (x0 + (i % cols) as i32).abs() as f32)
        .collect();
    let field = ShapeRef::HeightField {
        rows,
        cols,
        heights,
        scale: Vec3::new((x1 - x0) as f32, 1.0, 16.0),
    };
    let middle = Vec3::new((x0 + x1) as f32 * 0.5, 0.0, 0.0);
    add(w, &BodyDesc::fixed(origin.offset(middle)), field);
}

/// Where a box is each tick, and how fast, as it slides up to the ridge and down.
fn slide(mut w: PhysicsWorld, origin: WorldPos, z: f32) -> Vec<(Vec3, Vec3)> {
    let jobs = JobSystem::new(0);
    let up = Vec3::new(-0.1, 1.0, 0.0).normalize_or_zero();
    let start = Vec3::new(-6.0, -0.6, z) + up * HALF;
    let body = BodyDesc {
        rotation: euc_math::Quat::from_axis_angle(Vec3::Z, 0.1f32.atan()),
        linear_velocity: Vec3::new(1.0, 0.1, 0.0).normalize_or_zero() * 6.0,
        ..BodyDesc::dynamic(origin.offset(start))
    };
    let b = add(&mut w, &body, ShapeRef::cuboid(Vec3::new(HALF, HALF, HALF)));
    (0..130)
        .map(|_| {
            w.step(&jobs, DT);
            let at = w.body_pose(b).unwrap().0.relative_to(origin);
            (at, w.body_velocity(b).unwrap().0)
        })
        .collect()
}

#[test]
fn a_box_slides_over_the_ridge_of_two_tiles_as_over_one() {
    let edge = WorldPos(DVec3::new(1_024.0, 0.0, 300.0));
    let grid = RegionGrid::new(WorldPos::ORIGIN, 2_048.0).unwrap();
    for (origin, regions) in [(WorldPos::ORIGIN, None), (edge, Some(grid))] {
        for z in [0.0, 0.3, 0.77] {
            let mut whole = world(origin, regions);
            tile(&mut whole, origin, -16, 16, 0.1);
            let whole = slide(whole, origin, z);
            let mut tiles = world(origin, regions);
            tile(&mut tiles, origin, -16, 0, 0.1);
            tile(&mut tiles, origin, 0, 16, 0.1);
            let tiles = slide(tiles, origin, z);
            assert!(whole.last().unwrap().0.x > 4.0, "{:?}", whole.last());
            let each = whole.iter().zip(&tiles);
            let off = each.map(|(a, b)| (a.0 - b.0).length()).fold(0.0, f32::max);
            let ends = [&whole, &tiles].map(|t| t.last().unwrap().1);
            let faster = (ends[0] - ends[1]).length();
            println!("{regions:?} z {z}: {off} m from one field, at the end {faster} m/s");
            assert!(off < 0.01 && faster < 0.05, "{off} {faster}");
        }
    }
}

/// How fast a box still goes along `x` that slid at 4 m/s from a slab whose top is at 0 toward a second one of
/// `half` at `middle`.
fn slides_into(half: Vec3, middle: Vec3) -> f32 {
    let mut w = world(WorldPos::ORIGIN, None);
    let slab = Vec3::new(5.0, 0.5, 5.0);
    let at = |p: Vec3| WorldPos::ORIGIN.offset(p);
    let floor = BodyDesc::fixed(at(Vec3::new(-5.0, -0.5, 0.0)));
    add(&mut w, &floor, ShapeRef::cuboid(slab));
    add(&mut w, &BodyDesc::fixed(at(middle)), ShapeRef::cuboid(half));
    let body = BodyDesc {
        linear_velocity: Vec3::X * 4.0,
        ..BodyDesc::dynamic(at(Vec3::new(-2.0, HALF, 0.1)))
    };
    let b = add(&mut w, &body, ShapeRef::cuboid(Vec3::new(HALF, HALF, HALF)));
    let jobs = JobSystem::new(0);
    for _ in 0..40 {
        w.step(&jobs, DT);
    }
    w.body_velocity(b).unwrap().0.x
}

#[test]
fn a_step_a_wall_and_a_lip_of_their_own_stop_a_box() {
    let slab = Vec3::new(5.0, 0.5, 5.0);
    // Flush, it goes on.
    let flush = slides_into(slab, Vec3::new(5.0, -0.5, 0.0));
    assert!((flush - 4.0).abs() < 0.01, "{flush}");
    for (name, half, middle) in [
        ("step", slab, Vec3::new(5.0, -0.3, 0.0)),
        ("lip", slab, Vec3::new(5.0, -0.47, 0.0)),
        ("wall", Vec3::new(0.2, 2.0, 5.0), Vec3::new(0.2, 2.0, 0.0)),
    ] {
        let speed = slides_into(half, middle);
        println!("{name}: {speed} m/s");
        assert!(speed < 2.0, "{name}: {speed}");
    }
}
