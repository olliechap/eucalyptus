//! PHYS-06d: scene queries, the mover and rewound views across regions. Every scene sits at a
//! corner where four regions of a 2,048 m grid meet, 150 km out, and is built twice: on the grid,
//! and without one at an origin on that corner, where every local coordinate stays small. Each
//! grid world's answer is checked against the one-region world's.

use euc_kernel::{JobSystem, TickTime};
use euc_math::{DVec3, Quat, Vec3, WorldPos};
use euc_physics::*;

/// Where four regions meet: 73 regions of 2,048 m from the anchor on x and z.
const C: f64 = 73.0 * 2048.0;

fn wp(x: f64, y: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(x, y, z))
}

/// A point at `(x, y, z)` from the corner.
fn c(x: f64, y: f64, z: f64) -> WorldPos {
    wp(C + x, y, C + z)
}

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    /// Uniform in `[-r, r)`.
    fn sym(&mut self, r: f64) -> f64 {
        ((self.next() >> 11) as f64 / (1u64 << 53) as f64 * 2.0 - 1.0) * r
    }

    fn unit(&mut self) -> Vec3 {
        loop {
            let v = Vec3::new(
                self.sym(1.0) as f32,
                self.sym(1.0) as f32,
                self.sym(1.0) as f32,
            );
            if v.length() > 0.2 && v.length() < 1.0 {
                return v.normalize_or_zero();
            }
        }
    }
}

/// The grid world and the one-region world with the same scene, and each collider's handle in
/// both, grid first.
struct Pair {
    grid: PhysicsWorld,
    one: PhysicsWorld,
    colliders: Vec<(ColliderHandle, ColliderHandle)>,
    bodies: Vec<(BodyHandle, BodyHandle)>,
}

impl Pair {
    fn new(rewind_ticks: u16) -> Self {
        let base = PhysicsWorldDesc {
            deterministic: true,
            gravity: Vec3::ZERO,
            rewind_ticks,
            ..PhysicsWorldDesc::default()
        };
        let grid = PhysicsWorld::new(PhysicsWorldDesc {
            regions: Some(RegionGrid::new(WorldPos::ORIGIN, 2048.0).unwrap()),
            ..base.clone()
        })
        .unwrap();
        let one = PhysicsWorld::new(PhysicsWorldDesc {
            origin: c(0.0, 0.0, 0.0),
            ..base
        })
        .unwrap();
        Pair {
            grid,
            one,
            colliders: Vec::new(),
            bodies: Vec::new(),
        }
    }

    fn add(&mut self, body: &BodyDesc, collider: &ColliderDesc) -> (BodyHandle, ColliderHandle) {
        let a = self.grid.create_body(body).unwrap();
        let b = self.one.create_body(body).unwrap();
        let ca = self.grid.attach_collider(a, collider).unwrap();
        let cb = self.one.attach_collider(b, collider).unwrap();
        self.bodies.push((a, b));
        self.colliders.push((ca, cb));
        (a, ca)
    }

    fn one_collider(&self, grid: ColliderHandle) -> ColliderHandle {
        self.colliders
            .iter()
            .find(|(a, _)| *a == grid)
            .map(|(_, b)| *b)
            .expect("a collider of the scene")
    }

    fn one_body(&self, grid: BodyHandle) -> BodyHandle {
        self.bodies
            .iter()
            .find(|(a, _)| *a == grid)
            .map(|(_, b)| *b)
            .expect("a body of the scene")
    }

    fn step(&mut self, jobs: &JobSystem) {
        self.grid.step(jobs, 1.0 / 60.0);
        self.one.step(jobs, 1.0 / 60.0);
    }
}

/// Boxes, balls and capsules, static and dynamic, within 250 m of the corner, some astride a
/// seam, and a floor tile under each quarter.
fn scene(seed: u64, n: usize) -> Pair {
    let mut p = Pair::new(0);
    let mut rng = Rng(seed);
    for i in 0..n {
        let at = c(rng.sym(250.0), rng.sym(20.0), rng.sym(250.0));
        let rotation = Quat::from_axis_angle(rng.unit(), rng.sym(3.0) as f32);
        let kind = if i % 3 == 0 {
            BodyKind::Dynamic
        } else {
            BodyKind::Static
        };
        let shape = match i % 3 {
            0 => ShapeRef::cuboid(Vec3::new(
                0.5 + rng.sym(0.4) as f32,
                2.0 + rng.sym(1.5) as f32,
                0.5 + rng.sym(0.4) as f32,
            )),
            1 => ShapeRef::sphere(0.3 + rng.sym(0.25).abs() as f32),
            _ => ShapeRef::capsule(1.0 + rng.sym(0.5) as f32, 0.4),
        };
        p.add(
            &BodyDesc {
                rotation,
                ..BodyDesc::new(kind, at)
            },
            &ColliderDesc::new(shape),
        );
    }
    // A long wall astride the x seam, and tiles that cross both seams.
    p.add(
        &BodyDesc::fixed(c(0.5, 0.0, 30.0)),
        &ColliderDesc::new(ShapeRef::cuboid(Vec3::new(40.0, 3.0, 0.5))),
    );
    for (x, z) in [(-1.0, -1.0), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)] {
        p.add(
            &BodyDesc::fixed(c(x * 60.0, -30.0, z * 60.0)),
            &ColliderDesc::new(ShapeRef::cuboid(Vec3::new(59.5, 0.5, 59.5))),
        );
    }
    p
}

/// How far apart two hits may be across the surface they hit, in metres. A grid world holds
/// each collider's pose in its region's `f32` frame, whose centre is up to 1,300 m from these
/// scenes, so a pose is rounded to about 6e-5 m on each axis there (against about 1e-6 m in the
/// one-region world at the corner): up to 1.1e-4 m across a surface. Along a ray that meets
/// the surface at a grazing angle the same offset is a longer distance, so hits are compared
/// across the surface.
const SURFACE: f32 = 2e-4;

/// The distance between `a` and `b` along unit `n`.
fn along(a: WorldPos, b: WorldPos, n: Vec3) -> f32 {
    let d = a.relative_to(b);
    d.dot(n).abs()
}

fn same_ray(p: &Pair, a: Option<RayHit>, b: Option<RayHit>, what: &str) {
    match (a, b) {
        (None, None) => {}
        (Some(a), Some(b)) => {
            assert_eq!(
                p.one_collider(a.collider),
                b.collider,
                "{what}: same collider"
            );
            assert_eq!(p.one_body(a.body), b.body, "{what}: same body");
            let gap = along(a.position, b.position, b.normal);
            assert!(
                gap <= SURFACE,
                "{what}: hit points {gap} m apart across the surface ({} against {})",
                a.distance,
                b.distance
            );
        }
        (a, b) => panic!("{what}: grid {a:?}, one region {b:?}"),
    }
}

#[test]
fn ray_across_three_regions_matches_one_region_world() {
    let p = scene(0x06d1, 600);
    assert_eq!(
        p.grid.regions().count(),
        4,
        "the scene spans the four regions"
    );
    let (qa, qb) = (p.grid.query(), p.one.query());
    assert_eq!(qa.collider_count(), qb.collider_count());
    let mut rng = Rng(77);
    let filter = QueryFilter::default();
    let (mut hits, mut crossing) = (0, 0);
    let (mut all_a, mut all_b) = (Vec::new(), Vec::new());
    for i in 0..5_000 {
        let from = c(rng.sym(260.0), rng.sym(25.0), rng.sym(260.0));
        let dir = rng.unit();
        let ray = Ray::new(from, dir, 150.0 + rng.sym(140.0) as f32);
        let end = WorldPos(DVec3::new(
            from.0.x + f64::from(dir.x * ray.max_dist),
            0.0,
            from.0.z + f64::from(dir.z * ray.max_dist),
        ));
        if (from.0.x < C) != (end.0.x < C) || (from.0.z < C) != (end.0.z < C) {
            crossing += 1;
        }
        let (a, b) = (qa.raycast(&ray, &filter), qb.raycast(&ray, &filter));
        hits += usize::from(a.is_some());
        same_ray(&p, a, b, &format!("ray {i}"));
        let (a, b) = (
            qa.raycast_exact(&ray, &filter),
            qb.raycast_exact(&ray, &filter),
        );
        same_ray(&p, a, b, &format!("exact ray {i}"));
        if i % 10 == 0 {
            qa.raycast_all(&ray, &filter, &mut all_a);
            qb.raycast_all(&ray, &filter, &mut all_b);
            assert_eq!(all_a.len(), all_b.len(), "ray {i}: every hit");
            for (a, b) in all_a.iter().zip(&all_b) {
                assert_eq!(p.one_collider(a.collider), b.collider);
                assert!(along(a.position, b.position, b.normal) <= SURFACE);
            }
        }
    }
    assert!(
        hits > 300 && crossing > 1_000,
        "{hits} hits, {crossing} crossing a seam"
    );
    // A filter's bodies are named by engine handle on either side of a seam.
    let ray = Ray::new(c(-40.0, 0.0, 30.0), Vec3::new(1.0, 0.0, 0.0), 100.0);
    let wall = qa.raycast(&ray, &filter);
    if let Some(w) = wall {
        let past = qa.raycast(&ray, &QueryFilter::default().exclude_body(w.body));
        let only = qa.raycast(&ray, &QueryFilter::default().only_body(w.body));
        assert_ne!(past.map(|h| h.body), Some(w.body));
        assert_eq!(only.map(|h| h.collider), Some(w.collider));
        let info = qa.collider_info(w.collider).unwrap();
        assert_eq!(info.body, w.body);
        let one = qb.collider_info(p.one_collider(w.collider)).unwrap();
        assert!(info.position.distance(one.position) < 1e-4);
    }
}

#[test]
fn sweep_and_overlap_at_a_corner() {
    let p = scene(0x06d2, 300);
    let (qa, qb) = (p.grid.query(), p.one.query());
    let mut rng = Rng(5);
    let filter = QueryFilter::default();
    let (mut swept, mut overlaps) = (0, 0);
    let (mut oa, mut ob) = (Vec::new(), Vec::new());
    let (mut grid_worst, mut own_worst) = (0f32, 0f32);
    for i in 0..1_500 {
        let from = c(rng.sym(60.0), rng.sym(10.0), rng.sym(60.0));
        let dir = rng.unit();
        let shape = match i % 3 {
            0 => ShapeRef::sphere(0.4),
            1 => ShapeRef::capsule(0.6, 0.3),
            _ => ShapeRef::cuboid(Vec3::new(0.3, 0.5, 0.4)),
        };
        let rot = Quat::from_axis_angle(rng.unit(), rng.sym(3.0) as f32);
        let dist = 80.0;
        let a = qa.sweep(&shape, from, rot, dir, dist, &filter);
        let b = qb.sweep(&shape, from, rot, dir, dist, &filter);
        match (a, b) {
            (None, None) => {}
            (Some(a), Some(b)) => {
                swept += 1;
                assert_eq!(
                    p.one_collider(a.collider),
                    b.collider,
                    "sweep {i}: {a:?} against {b:?}"
                );
                // The shape's travel to contact, measured across the surface it meets. A shape
                // cast's own result moves by millimetres with where along the same path it
                // starts (a ball cast 21 m onto a box gives times 3 mm apart from starts 2 m
                // apart, in one world), so the grid's difference is held to the backend's own:
                // the one-region world's cast started halfway along, against its first.
                let n = dir.dot(b.normal).abs();
                grid_worst = grid_worst.max((a.distance - b.distance).abs() * n);
                let half = f64::from(b.distance * 0.5);
                let mid = WorldPos(DVec3::new(
                    from.0.x + f64::from(dir.x) * half,
                    from.0.y + f64::from(dir.y) * half,
                    from.0.z + f64::from(dir.z) * half,
                ));
                if let Some(m) = qb.sweep(&shape, mid, rot, dir, dist, &filter)
                    && m.collider == b.collider
                {
                    let again = half as f32 + m.distance;
                    own_worst = own_worst.max((again - b.distance).abs() * n);
                }
                assert_eq!(a.penetrating, b.penetrating);
            }
            (a, b) => panic!("sweep {i}: grid {a:?}, one region {b:?}"),
        }
        qa.overlap(&shape, from, rot, &filter, &mut oa);
        qb.overlap(&shape, from, rot, &filter, &mut ob);
        let mut mapped: Vec<ColliderHandle> =
            oa.iter().map(|h| p.one_collider(h.collider)).collect();
        mapped.sort();
        let theirs: Vec<ColliderHandle> = ob.iter().map(|h| h.collider).collect();
        assert_eq!(mapped, theirs, "overlap {i}");
        assert!(
            oa.windows(2).all(|w| w[0].collider < w[1].collider),
            "handle order"
        );
        overlaps += oa.len();
        let a = qa.closest_point(from, 15.0, &filter);
        let b = qb.closest_point(from, 15.0, &filter);
        assert_eq!(a.is_some(), b.is_some(), "closest {i}");
        if let (Some(a), Some(b)) = (a, b) {
            assert!((a.distance - b.distance).abs() <= 1e-4, "closest {i}");
        }
    }
    assert!(
        swept > 300 && overlaps > 0,
        "{swept} sweeps hit, {overlaps} overlaps"
    );
    println!(
        "sweeps: grid against one region {grid_worst} m, the backend against itself {own_worst} m"
    );
    assert!(
        grid_worst <= 2.0 * own_worst + SURFACE,
        "the grid's sweeps are {grid_worst} m from the one-region world's, the backend's own \
         spread is {own_worst} m"
    );
    // A projectile batch across the corner, in input order.
    let batch: Vec<Projectile> = (0..400)
        .map(|_| Projectile {
            from: c(rng.sym(50.0), rng.sym(5.0), rng.sym(50.0)),
            velocity: rng.unit() * 900.0,
            dt: 1.0 / 30.0,
            radius: if rng.next().is_multiple_of(2) {
                0.0
            } else {
                0.05
            },
        })
        .collect();
    let (mut pa, mut pb) = (Vec::new(), Vec::new());
    qa.sweep_projectiles(&batch, &filter, &mut pa);
    qb.sweep_projectiles(&batch, &filter, &mut pb);
    for (i, (a, b)) in pa.iter().zip(&pb).enumerate() {
        assert_eq!(
            a.map(|h| p.one_collider(h.collider)),
            b.map(|h| h.collider),
            "projectile {i}"
        );
    }
    // Triangles in a box over the corner.
    let (mut ta, mut tb) = (Vec::new(), Vec::new());
    let (lo, hi, at) = (c(-8.0, -31.0, -8.0), c(8.0, -29.0, 8.0), c(0.0, 0.0, 0.0));
    qa.triangles(lo, hi, at, &filter, &mut ta);
    qb.triangles(lo, hi, at, &filter, &mut tb);
    assert_eq!(ta.len(), tb.len());
    assert!(!ta.is_empty());
}

#[test]
fn batch_rays_are_in_input_order_on_any_worker_count() {
    let p = scene(0x06d3, 300);
    let q = p.grid.query();
    let mut rng = Rng(9);
    let rays: Vec<Ray> = (0..3_000)
        .map(|_| {
            Ray::new(
                c(rng.sym(200.0), rng.sym(20.0), rng.sym(200.0)),
                rng.unit(),
                300.0,
            )
        })
        .collect();
    let filter = QueryFilter::default();
    let serial: Vec<Option<RayHit>> = rays.iter().map(|r| q.raycast(r, &filter)).collect();
    for workers in [0, 1, 3, 7] {
        let jobs = JobSystem::new(workers);
        let mut out = vec![None; rays.len() + 5];
        q.batch_raycast(&jobs, &rays, &filter, &mut out);
        assert_eq!(&out[..rays.len()], &serial[..], "{workers} workers");
        assert!(out[rays.len()..].iter().all(Option::is_none));
    }
}

#[test]
fn mover_walks_across_a_seam() {
    let mut p = Pair::new(0);
    // A floor of 2 m tiles over the corner, as cell batches would lay it, and a step and a
    // wall past the x seam.
    for i in -10..10 {
        for k in -10..10 {
            p.add(
                &BodyDesc::fixed(c(f64::from(i) * 2.0 + 1.0, -0.25, f64::from(k) * 2.0 + 1.0)),
                &ColliderDesc::new(ShapeRef::cuboid(Vec3::new(1.0, 0.25, 1.0))),
            );
        }
    }
    p.add(
        &BodyDesc::fixed(c(4.0, 0.1, 0.0)),
        &ColliderDesc::new(ShapeRef::cuboid(Vec3::new(1.0, 0.1, 6.0))),
    );
    p.add(
        &BodyDesc::fixed(c(12.0, 1.0, 0.0)),
        &ColliderDesc::new(ShapeRef::cuboid(Vec3::new(0.25, 1.0, 6.0))),
    );
    assert_eq!(p.grid.regions().count(), 4);
    let shape = CharacterShape::default();
    let settings = MoveSettings::default();
    let filter = QueryFilter::default();
    let (qa, qb) = (p.grid.query(), p.one.query());
    for (start, step) in [
        (c(-9.0, 0.0, 0.3), Vec3::new(0.35, -0.1, 0.0)),
        (c(0.3, 0.0, -9.0), Vec3::new(0.0, -0.1, 0.35)),
        (c(-6.0, 0.0, -6.0), Vec3::new(0.3, -0.1, 0.3)),
    ] {
        let (mut a, mut b) = (start, start);
        let mut crossed = false;
        for t in 0..60 {
            let ra = move_and_slide(&qa, &shape, a, step, &settings, &filter);
            let rb = move_and_slide(&qb, &shape, b, step, &settings, &filter);
            // The mover runs in the frame of the region it stands in (or of the merged view at
            // a seam), about 1 km from these feet: its rounding there walks the feet a little
            // apart from the one-region world's over 60 moves, never by a step.
            assert!(
                ra.position.distance(rb.position) < 5e-3,
                "tick {t}: {:?} against {:?}",
                ra.position,
                rb.position
            );
            assert_eq!(
                ra.grounded.is_some(),
                rb.grounded.is_some(),
                "tick {t}: grounded"
            );
            if let (Some(ga), Some(gb)) = (ra.grounded, rb.grounded) {
                assert_eq!(p.one_collider(ga.collider), gb.collider, "tick {t}: ground");
                assert_eq!(p.one_body(ga.body), gb.body);
            }
            assert_eq!(ra.hits.len(), rb.hits.len(), "tick {t}: hits");
            for (ha, hb) in ra.hits.iter().zip(rb.hits.iter()) {
                assert_eq!(p.one_collider(ha.collider), hb.collider);
            }
            assert_eq!(ra.stepped_up, rb.stepped_up);
            crossed |= (a.0.x < C) != (ra.position.0.x < C) || (a.0.z < C) != (ra.position.0.z < C);
            a = ra.position;
            b = rb.position;
        }
        assert!(crossed, "the walk from {start:?} crossed a seam");
    }
}

#[test]
fn rewound_ray_across_a_seam_hits_the_past_pose() {
    let jobs = JobSystem::new(0);
    let mut p = Pair::new(32);
    let hitbox = ColliderDesc {
        hit_relevant: true,
        ..ColliderDesc::new(ShapeRef::cuboid(Vec3::new(0.25, 0.25, 0.25)))
    };
    // A kinematic box that walks over the x seam, and one teleported into the next region.
    let (walker, _) = p.add(
        &BodyDesc::new(BodyKind::Kinematic, c(-5.0, 1.0, 0.0)),
        &hitbox,
    );
    let (jumper, jumper_c) = p.add(
        &BodyDesc::new(BodyKind::Kinematic, c(-100.0, 1.0, 5.0)),
        &hitbox,
    );
    // Cover astride the seam, removed inside the window.
    let (cover, _) = p.add(
        &BodyDesc::fixed(c(0.0, 1.0, -5.0)),
        &ColliderDesc {
            hit_relevant: true,
            ..ColliderDesc::new(ShapeRef::cuboid(Vec3::new(1.0, 1.0, 0.25)))
        },
    );
    let walker_one = p.one_body(walker);
    let jumper_one = p.one_body(jumper);
    let cover_one = p.one_body(cover);
    for t in 1..=20u64 {
        let x = -5.0 + 0.5 * t as f64;
        p.grid
            .set_kinematic_target(walker, c(x, 1.0, 0.0), Quat::IDENTITY)
            .unwrap();
        p.one
            .set_kinematic_target(walker_one, c(x, 1.0, 0.0), Quat::IDENTITY)
            .unwrap();
        if t == 10 {
            p.grid
                .teleport_body(jumper, c(100.0, 1.0, 5.0), Quat::IDENTITY)
                .unwrap();
            p.one
                .teleport_body(jumper_one, c(100.0, 1.0, 5.0), Quat::IDENTITY)
                .unwrap();
            p.grid.destroy_body(cover).unwrap();
            p.one.destroy_body(cover_one).unwrap();
        }
        p.step(&jobs);
    }
    assert_ne!(
        p.grid.body_region(jumper),
        Some(RegionId { x: 72, z: 73 }),
        "the jumper moved to another region"
    );
    let (ra, rb) = (p.grid.rewind().unwrap(), p.one.rewind().unwrap());
    assert_eq!(ra.newest_tick(), rb.newest_tick());
    assert_eq!(ra.oldest_tick(), rb.oldest_tick());
    let (la, lb) = (p.grid.query(), p.one.query());
    let filter = QueryFilter::default();
    let mut checked = 0;
    for tick in ra.oldest_tick()..ra.newest_tick() {
        for fraction in [0.0, 0.25, 0.5, 0.75] {
            let time = TickTime::new(tick, fraction);
            let (va, vb) = (
                ra.view_at(&la, time).unwrap(),
                rb.view_at(&lb, time).unwrap(),
            );
            // Down onto the walker's path, from both sides of the seam; along z through the
            // jumper's two places; and through the cover.
            let mut rays: Vec<Ray> = (-12..=12)
                .map(|i| {
                    Ray::new(
                        c(f64::from(i) * 0.25, 5.0, 0.0),
                        Vec3::new(0.0, -1.0, 0.0),
                        10.0,
                    )
                })
                .collect();
            rays.push(Ray::new(
                c(-100.0, 1.0, -5.0),
                Vec3::new(0.0, 0.0, 1.0),
                20.0,
            ));
            rays.push(Ray::new(
                c(100.0, 1.0, -5.0),
                Vec3::new(0.0, 0.0, 1.0),
                20.0,
            ));
            rays.push(Ray::new(c(-3.0, 1.2, -5.0), Vec3::new(1.0, 0.0, 0.0), 6.0));
            for ray in &rays {
                let (a, b) = (va.raycast(ray, &filter), vb.raycast(ray, &filter));
                same_ray(&p, a, b, &format!("view {tick}+{fraction}"));
                checked += usize::from(a.is_some());
            }
            if let Some((pa, _)) = ra.pose_at(jumper_c, time) {
                let (pb, _) = rb.pose_at(p.one_collider(jumper_c), time).unwrap();
                assert!(pa.distance(pb) < 1e-4);
            }
        }
    }
    assert!(checked > 100, "{checked} rewound hits");
    let (sa, sb) = (ra.stats(), rb.stats());
    assert_eq!(sa.slots, sb.slots);
    assert_eq!(sa.colliders, sb.colliders);
    assert_eq!(sa.removed_cover, sb.removed_cover);
}

/// A record is carried along the same in both, also in the tick that its body crosses a seam.
#[test]
fn a_record_is_carried_along_across_a_seam() {
    let jobs = JobSystem::new(0);
    let mut p = Pair::new(32);
    let hitbox = ColliderDesc {
        hit_relevant: true,
        ..ColliderDesc::new(ShapeRef::cuboid(Vec3::new(0.25, 0.25, 0.25)))
    };
    let (rider, collider) = p.add(
        &BodyDesc::new(BodyKind::Kinematic, c(-2.0, 1.0, 0.0)),
        &hitbox,
    );
    let one = p.one_body(rider);
    let turned = Quat::from_axis_angle(Vec3::UP, 0.2);
    let mut halves = 0;
    for t in 1..=10u64 {
        let x = -2.0 + 0.4 * t as f64;
        let (was, is) = (c(x, 1.0, 0.0), c(x + 0.4, 1.0, 0.1));
        p.grid
            .set_kinematic_target(rider, was, Quat::IDENTITY)
            .unwrap();
        p.one
            .set_kinematic_target(one, was, Quat::IDENTITY)
            .unwrap();
        p.step(&jobs);
        for (world, body) in [(&mut p.grid, rider), (&mut p.one, one)] {
            assert!(world.carry_recorded(body, (was, Quat::IDENTITY), (is, turned)));
        }
        let collider_one = p.one_collider(collider);
        for (world, collider) in [(&p.grid, collider), (&p.one, collider_one)] {
            let rewind = world.rewind().unwrap();
            let newest = TickTime::new(rewind.newest_tick(), 0.0);
            let (at, _) = rewind.pose_at(collider, newest).unwrap();
            assert!(at.distance(is) < 1e-3, "tick {t}: {at:?}");
        }
        // On the way there too, over the seam as well.
        let half = TickTime::new(p.one.rewind().unwrap().newest_tick() - 1, 0.5);
        let at = |world: &PhysicsWorld, collider| world.rewind().unwrap().pose_at(collider, half);
        if let Some((want, _)) = at(&p.one, collider_one) {
            let (at, _) = at(&p.grid, collider).unwrap();
            assert!(at.distance(want) < 1e-3, "tick {t}: {at:?}, not {want:?}");
            halves += 1;
        }
    }
    assert_eq!(halves, 9);
}

#[test]
fn a_dropped_region_keeps_its_past_in_rewound_views() {
    let jobs = JobSystem::new(0);
    let mut p = Pair::new(16);
    let hitbox = ColliderDesc {
        hit_relevant: true,
        ..ColliderDesc::new(ShapeRef::cuboid(Vec3::new(0.5, 0.5, 0.5)))
    };
    let (keep, _) = p.add(
        &BodyDesc::new(BodyKind::Kinematic, c(-5.0, 1.0, 0.0)),
        &hitbox,
    );
    let (gone, _) = p.add(
        &BodyDesc::new(BodyKind::Kinematic, c(500.0, 1.0, 0.0)),
        &hitbox,
    );
    let _ = keep;
    for _ in 0..4 {
        p.step(&jobs);
    }
    assert_eq!(p.grid.regions().count(), 2);
    p.grid.destroy_body(gone).unwrap();
    for _ in 0..3 {
        p.step(&jobs);
    }
    assert_eq!(p.grid.regions().count(), 1, "the emptied region is dropped");
    let rewind = p.grid.rewind().unwrap();
    let live = p.grid.query();
    let ray = Ray::new(c(500.0, 5.0, 0.0), Vec3::new(0.0, -1.0, 0.0), 10.0);
    let filter = QueryFilter::default();
    let before = rewind.view_at(&live, TickTime::new(3, 0.0)).unwrap();
    assert!(
        before.raycast(&ray, &filter).is_some(),
        "there before it went"
    );
    let after = rewind
        .view_at(&live, TickTime::new(rewind.newest_tick(), 0.0))
        .unwrap();
    assert!(after.raycast(&ray, &filter).is_none());
    assert!(live.raycast(&ray, &filter).is_none());
}

/// A hitbox removed inside the window and another made in its slot: the backend and the engine
/// both reuse the slot's index with a new generation, so a view of the past must name the old
/// handles and the live query the new ones.
#[test]
fn a_reused_slot_names_the_old_body_in_the_past_and_the_new_one_live() {
    let jobs = JobSystem::new(0);
    let mut p = Pair::new(16);
    let hitbox = ColliderDesc {
        hit_relevant: true,
        ..ColliderDesc::new(ShapeRef::cuboid(Vec3::new(0.5, 0.5, 0.5)))
    };
    let desc = BodyDesc::new(BodyKind::Kinematic, c(5.0, 1.0, 5.0));
    let (old, old_c) = p.add(&desc, &hitbox);
    // Keeps the region alive between the two.
    p.add(
        &BodyDesc::new(BodyKind::Kinematic, c(50.0, 1.0, 50.0)),
        &hitbox,
    );
    for _ in 0..4 {
        p.step(&jobs);
    }
    p.grid.destroy_body(old).unwrap();
    p.step(&jobs);
    let (new, new_c) = p.add(&desc, &hitbox);
    for _ in 0..3 {
        p.step(&jobs);
    }
    assert_eq!(old.index(), new.index(), "the slot is reused");
    assert_eq!(old_c.index(), new_c.index());
    assert_ne!(old, new);
    let ray = Ray::new(c(5.0, 5.0, 5.0), Vec3::new(0.0, -1.0, 0.0), 10.0);
    let filter = QueryFilter::default();
    let (rewind, live) = (p.grid.rewind().unwrap(), p.grid.query());
    let named = |q: &SceneQuery| q.raycast(&ray, &filter).map(|h| (h.body, h.collider));
    assert_eq!(named(&live), Some((new, new_c)));
    let view = |tick| rewind.view_at(&live, TickTime::new(tick, 0.0)).unwrap();
    assert_eq!(named(&view(3)), Some((old, old_c)));
    assert_eq!(named(&view(rewind.newest_tick())), Some((new, new_c)));
    // Leaving the new body out of a query leaves the old one, in the same slot, in it.
    let without = filter.exclude_body(new);
    assert!(live.raycast(&ray, &without).is_none());
    let past = view(3).raycast(&ray, &without).map(|h| h.body);
    assert_eq!(past, Some(old));
}
