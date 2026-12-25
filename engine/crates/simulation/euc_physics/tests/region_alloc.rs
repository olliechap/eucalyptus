//! PHYS-06d: on a world of two regions, once warm, scene queries, the character mover and
//! queries on a rewound view allocate nothing, as they do in one region. PHYS-06b: with a
//! static batch in each region too. PHYS-52: and the mover on the seam. Its own test binary
//! without libtest's harness, so nothing else allocates while the counting allocator counts.

use euc_kernel::{JobSystem, TickTime};
use euc_math::{DVec3, Quat, Vec3, WorldPos};
use euc_memory::CountingAllocator;
use euc_physics::*;

#[global_allocator]
static GLOBAL: CountingAllocator = CountingAllocator::new();

/// Where two regions of a 2,048 m grid meet on x, 150 km out.
const C: f64 = 73.0 * 2048.0;

fn c(x: f64, y: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(C + x, y, C + 1000.0 + z))
}

fn main() {
    let jobs = JobSystem::new(0);
    let grid = RegionGrid::new(WorldPos::ORIGIN, 2048.0).unwrap();
    let mut w = PhysicsWorld::new(PhysicsWorldDesc {
        deterministic: true,
        gravity: Vec3::ZERO,
        rewind_ticks: 16,
        regions: Some(grid),
        ..PhysicsWorldDesc::default()
    })
    .unwrap();
    // A floor and a wall on each side of the seam, and a hitbox that walks over it.
    for side in [-1.0, 1.0] {
        let floor = w
            .create_body(&BodyDesc::fixed(c(side * 40.0, -0.5, 0.0)))
            .unwrap();
        w.attach_collider(
            floor,
            &ColliderDesc::new(ShapeRef::cuboid(Vec3::new(39.0, 0.5, 39.0))),
        )
        .unwrap();
        let wall = w
            .create_body(&BodyDesc::fixed(c(side * 20.0, 1.0, 5.0)))
            .unwrap();
        w.attach_collider(
            wall,
            &ColliderDesc::new(ShapeRef::cuboid(Vec3::new(3.0, 1.0, 0.25))),
        )
        .unwrap();
    }
    // Level terrain on one side, whose cells' lines a ray slips through (PHYS-58).
    let terrain = w
        .create_body(&BodyDesc::fixed(c(30.0, -20.0, 0.0)))
        .unwrap();
    w.attach_collider(
        terrain,
        &ColliderDesc::new(ShapeRef::HeightField {
            rows: 31,
            cols: 31,
            heights: vec![0.0; 31 * 31],
            scale: Vec3::new(50.0, 1.0, 50.0),
        }),
    )
    .unwrap();
    // A static batch of posts on each side of the seam (PHYS-06b).
    for side in [-1.0, 1.0] {
        let at = c(side * 10.0, 1.0, 10.0);
        let parts = (0..40)
            .map(|i| StaticBatchPart {
                shape: if i % 2 == 0 {
                    PartShape::Cuboid([0.2, 1.0, 0.2])
                } else {
                    PartShape::Capsule {
                        half_height: 0.8,
                        radius: 0.2,
                    }
                },
                translation: [side as f32 * (i % 8) as f32, 0.0, (i / 8) as f32 * 1.5],
                rotation: [0.0, 0.0, 0.0, 1.0],
                material: 1,
                layer: 0,
                user_tag: i,
            })
            .collect();
        let data = StaticBatchData {
            origin: [at.0.x, at.0.y, at.0.z],
            shapes: Vec::new(),
            parts,
        };
        let batch = PreparedStaticBatch::prepare(&data, Some(&grid)).unwrap();
        w.insert_static_batch(&batch).unwrap();
    }
    let walker = w
        .create_body(&BodyDesc::new(BodyKind::Kinematic, c(-3.0, 1.0, -5.0)))
        .unwrap();
    w.attach_collider(
        walker,
        &ColliderDesc {
            hit_relevant: true,
            ..ColliderDesc::new(ShapeRef::cuboid(Vec3::new(0.3, 0.9, 0.3)))
        },
    )
    .unwrap();
    for t in 1..=12 {
        w.set_kinematic_target(
            walker,
            c(-3.0 + 0.5 * f64::from(t), 1.0, -5.0),
            Quat::IDENTITY,
        )
        .unwrap();
        w.step(&jobs, 1.0 / 60.0);
    }
    assert_eq!(w.regions().count(), 2);
    let q = w.query();
    let view = w
        .rewind()
        .unwrap()
        .view_at(&q, TickTime::new(w.tick() - 6, 0.5))
        .unwrap();
    let filter = QueryFilter::default();
    let rays: Vec<Ray> = (-20..20)
        .map(|i| Ray::new(c(f64::from(i), 1.0, -20.0), Vec3::new(0.05, 0.0, 1.0), 40.0))
        .collect();
    let shots: Vec<Projectile> = (-20..20)
        .map(|i| Projectile {
            from: c(f64::from(i), 1.0, -20.0),
            velocity: Vec3::new(30.0, 0.0, 600.0),
            dt: 1.0 / 30.0,
            radius: if i % 2 == 0 { 0.0 } else { 0.05 },
        })
        .collect();
    let shape = CharacterShape::default();
    let settings = MoveSettings::default();
    // Down at the terrain's corners, under the floors.
    let corners: Vec<Ray> = (0..31 * 31)
        .map(|k| [k % 31, k / 31].map(|k| f64::from((-0.5 + (1.0 / 30.0) * k as f32) * 50.0)))
        .filter(|at| at.iter().all(|x| x.abs() < 24.0))
        .map(|[x, z]| Ray::new(c(30.0 + x, -10.0, z), -Vec3::Y, 20.0))
        .collect();
    let slipped = {
        let was = euc_physics::faults::set_exact_field_rays_off(true);
        let through = |r: &&Ray| q.raycast(r, &filter).is_none();
        let n = corners.iter().filter(through).count();
        euc_physics::faults::set_exact_field_rays_off(was);
        n
    };
    assert!(slipped > 0, "the terrain's lines are asked again");
    let (mut all, mut swept) = (Vec::new(), Vec::new());
    let mut on_seam = 0;
    let mut run = || {
        let mut hits = 0;
        for r in &rays {
            hits += usize::from(q.raycast(r, &filter).is_some());
            hits += usize::from(view.raycast(r, &filter).is_some());
            q.raycast_all(r, &filter, &mut all);
            hits += all.len();
            let s = ShapeRef::Sphere { radius: 0.3 };
            hits += usize::from(
                q.sweep(&s, r.origin, Quat::IDENTITY, r.dir, r.max_dist, &filter)
                    .is_some(),
            );
            hits += usize::from(q.raycast_exact(r, &filter).is_some());
            hits += usize::from(
                q.sweep_ball(0.3, r.origin, r.dir, r.max_dist, &filter)
                    .is_some(),
            );
            hits += usize::from(q.closest_point(r.origin, 3.0, &filter).is_some());
        }
        for r in &corners {
            assert!(q.raycast(r, &filter).is_some());
            assert!(view.raycast(r, &filter).is_some());
        }
        q.sweep_projectiles(&shots, &filter, &mut swept);
        hits += swept.iter().flatten().count();
        // The mover, a few metres from the seam on its region's side.
        let mut feet = c(-30.0, 0.0, 0.0);
        for _ in 0..30 {
            let m = move_and_slide(
                &q,
                &shape,
                feet,
                Vec3::new(0.2, -0.1, 0.05),
                &settings,
                &filter,
            );
            hits += usize::from(m.grounded.is_some());
            feet = m.position;
        }
        // And along the seam, on what both regions hold there, the walker included, now and in the view.
        for q in [&*q, &view] {
            let mut feet = c(-1.4, 0.0, -6.5);
            for _ in 0..30 {
                let m = move_and_slide(
                    q,
                    &shape,
                    feet,
                    Vec3::new(0.0, -0.1, 0.1),
                    &settings,
                    &filter,
                );
                on_seam += usize::from(m.grounded.is_some());
                feet = m.position;
            }
        }
        hits
    };
    let warm = run();
    let before = GLOBAL.report().allocations;
    let again = run();
    let allocated = GLOBAL.report().allocations - before;
    assert_eq!(warm, again, "the same answers");
    assert!(warm > 50, "{warm} hits");
    assert!(on_seam > 100, "{on_seam} grounded on the seam");
    assert_eq!(allocated, 0, "warm queries on two regions allocated");
    println!("region_alloc: {again} hits from warm queries on two regions, nothing allocated");
}
