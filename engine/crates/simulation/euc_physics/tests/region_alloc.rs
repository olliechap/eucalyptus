//! PHYS-06d: on a world of two regions, once warm, scene queries, the character mover and
//! queries on a rewound view allocate nothing, as they do in one region. Its own test binary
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
    let mut w = PhysicsWorld::new(PhysicsWorldDesc {
        deterministic: true,
        gravity: Vec3::ZERO,
        rewind_ticks: 16,
        regions: Some(RegionGrid::new(WorldPos::ORIGIN, 2048.0).unwrap()),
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
    let (mut all, mut swept) = (Vec::new(), Vec::new());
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
            hits += usize::from(q.closest_point(r.origin, 3.0, &filter).is_some());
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
        hits
    };
    let warm = run();
    let before = GLOBAL.report().allocations;
    let again = run();
    let allocated = GLOBAL.report().allocations - before;
    assert_eq!(warm, again, "the same answers");
    assert!(warm > 50, "{warm} hits");
    assert_eq!(allocated, 0, "warm queries on two regions allocated");
    println!("region_alloc: {again} hits from warm queries on two regions, nothing allocated");
}
