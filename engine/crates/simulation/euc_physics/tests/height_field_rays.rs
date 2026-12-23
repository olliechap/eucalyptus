//! PHYS-58: a ray meets a height field on the lines between its cells and triangles too, where
//! parry's slips through, on every road a ray takes: one ray, all hits, a batch, a projectile
//! without a radius, a rewound view, a static batch and a world of regions. What parry hits keeps
//! its bits. `bench_height_field_rays` is what it costs.

use euc_kernel::{JobSystem, TickTime};
use euc_math::{DVec3, Vec3, WorldPos};
use euc_physics::faults::set_cell_lines_off;
use euc_physics::*;
use euc_verify_harness::bench::{exclusive, record, sample_count};

fn at(origin: DVec3, v: [f64; 3]) -> WorldPos {
    WorldPos(DVec3::new(
        origin.x + v[0],
        origin.y + v[1],
        origin.z + v[2],
    ))
}

struct Lcg(u64);

impl Lcg {
    /// Uniform in `[-1, 1)`.
    fn sym(&mut self) -> f64 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (self.0 >> 11) as f64 / (1u64 << 53) as f64 * 2.0 - 1.0
    }
}

/// A field of `rows` by `cols` heights over `extent` metres, unturned, with its middle at `middle`.
struct Field {
    rows: u32,
    cols: u32,
    extent: Vec3,
    middle: DVec3,
    heights: Vec<f32>,
}

impl Field {
    /// Hills up to `tall` either way with bumps on them.
    fn new(rows: u32, cols: u32, extent: [f32; 2], tall: f64, middle: [f64; 3]) -> Self {
        let mut rnd = Lcg(u64::from(rows * cols));
        let heights = (0..rows * cols)
            .map(|k| {
                let (i, j) = (f64::from(k / cols), f64::from(k % cols));
                // A parabola a wave long, not a sine: the test's numbers are the same everywhere.
                let wave = |x: f64| {
                    let x = x.fract() * 2.0 - 1.0;
                    4.0 * x * (1.0 - x.abs())
                };
                let hill = wave(i / 37.0) + wave(j / 29.0);
                (tall * (0.4 * hill + 0.1 * rnd.sym())) as f32
            })
            .collect();
        Self {
            rows,
            cols,
            extent: Vec3::new(extent[0], 1.0, extent[1]),
            middle: DVec3::new(middle[0], middle[1], middle[2]),
            heights,
        }
    }

    fn shape(&self) -> ShapeRef {
        ShapeRef::HeightField {
            rows: self.rows,
            cols: self.cols,
            heights: self.heights.clone(),
            scale: self.extent,
        }
    }

    /// The corner on row `i` and column `j` as the field has it, from its middle.
    fn corner(&self, i: u32, j: u32) -> [f64; 3] {
        let line = |k: u32, n: u32, extent: f32| {
            f64::from((-0.5 + (1.0 / (n as f32 - 1.0)) * k as f32) * extent)
        };
        [
            line(j, self.cols, self.extent.x),
            f64::from(self.heights[(i * self.cols + j) as usize]),
            line(i, self.rows, self.extent.z),
        ]
    }

    /// Points on every kind of line: at corners, and on the sides and the diagonal of a cell. The
    /// field's border is left out, since a point on it rounds to beside the field.
    fn on_lines(&self, rnd: &mut Lcg, most: usize) -> Vec<[f64; 3]> {
        let mut out = Vec::new();
        for i in 1..self.rows - 1 {
            for j in 1..self.cols - 1 {
                let a = self.corner(i, j);
                out.push(a);
                for (di, dj) in [(0, 1), (1, 0)] {
                    let (b, s) = (self.corner(i + di, j + dj), 0.5 * (rnd.sym() + 1.0));
                    out.push([0, 1, 2].map(|k| a[k] + s * (b[k] - a[k])));
                }
                // The diagonal joins (i + 1, j) and (i, j + 1).
                let (a, b) = (self.corner(i + 1, j), self.corner(i, j + 1));
                let s = 0.5 * (rnd.sym() + 1.0);
                out.push([0, 1, 2].map(|k| a[k] + s * (b[k] - a[k])));
            }
        }
        let every = out.len().div_ceil(most);
        out.into_iter().step_by(every).collect()
    }

    fn collider(&self) -> ColliderDesc {
        ColliderDesc {
            user_tag: 7,
            ..ColliderDesc::new(self.shape())
        }
    }

    fn put(&self, world: &mut PhysicsWorld) -> BodyHandle {
        let body = world
            .create_body(&BodyDesc::fixed(WorldPos(self.middle)))
            .unwrap();
        world.attach_collider(body, &self.collider()).unwrap();
        body
    }
}

fn fields() -> Vec<Field> {
    vec![
        // Cells that are powers of two, and cells that are not.
        Field::new(33, 33, [32.0, 32.0], 1.0, [0.0; 3]),
        Field::new(33, 33, [32.0, 32.0], 0.0, [0.0; 3]),
        Field::new(101, 81, [200.0, 173.0], 6.0, [0.0; 3]),
        Field::new(101, 81, [200.0, 173.0], 6.0, [1234.5, 30.0, -987.25]),
        Field::new(64, 128, [1000.0, 700.0], 40.0, [310.0, -5.0, 77.7]),
        Field::new(9, 7, [0.9, 1.1], 0.1, [2.0, 1.0, -3.0]),
    ]
}

fn world_with(rewind_ticks: u16, regions: Option<RegionGrid>) -> PhysicsWorld {
    PhysicsWorld::new(PhysicsWorldDesc {
        deterministic: true,
        rewind_ticks,
        regions,
        ..PhysicsWorldDesc::default()
    })
    .unwrap()
}

fn world() -> PhysicsWorld {
    world_with(0, None)
}

/// With what parry misses left as a miss.
fn before<T>(ask: impl FnOnce() -> T) -> T {
    let was = set_cell_lines_off(true);
    let out = ask();
    set_cell_lines_off(was);
    out
}

/// Straight down and straight up at points on the lines, and at a slant.
fn rays(field: &Field, rnd: &mut Lcg, most: usize) -> Vec<(Ray, bool)> {
    let above = f64::from(field.extent.x).min(20.0);
    let mut out = Vec::new();
    for (k, p) in field.on_lines(rnd, most).into_iter().enumerate() {
        for up in [1.0, -1.0] {
            // Clear of the hills on either side.
            let from = [p[0], p[1] + up * 6.0 * above, p[2]];
            let dir = Vec3::new(0.0, -up as f32, 0.0);
            let reach = 7.0 * above as f32;
            out.push((Ray::new(at(field.middle, from), dir, reach), true));
        }
        // Along the lines of one axis, or across both.
        let side = |on: bool, rnd: &mut Lcg| if on { above * rnd.sym() } else { 0.0 };
        let (x, z) = (side(k % 3 != 0, rnd), side(k % 3 != 1, rnd));
        let slant = [p[0] + x, p[1] + above, p[2] + z];
        let dir = Vec3::new(-x as f32, -above as f32, -z as f32);
        let ray = Ray::new(at(field.middle, slant), dir, 4.0 * above as f32);
        out.push((ray, false));
    }
    out
}

fn bits(hit: &RayHit) -> ([u64; 3], [u32; 4], u64, u32, u32) {
    let (p, n) = (hit.position.0, hit.normal);
    (
        [p.x, p.y, p.z].map(f64::to_bits),
        [n.x, n.y, n.z, hit.distance].map(f32::to_bits),
        hit.collider.to_bits(),
        hit.feature,
        hit.part,
    )
}

#[test]
fn a_ray_at_a_line_between_cells_meets_the_field() {
    let jobs = JobSystem::new(2);
    let filter = QueryFilter::default();
    let mut slipped = 0;
    for (kind, field) in fields().iter().enumerate() {
        let mut w = world();
        field.put(&mut w);
        let q = w.query();
        let mut rnd = Lcg(58);
        let rays = rays(field, &mut rnd, 4000);
        let plain: Vec<Ray> = rays.iter().map(|r| r.0).collect();
        let mut batch = vec![None; plain.len()];
        q.batch_raycast(&jobs, &plain, &filter, &mut batch);
        let (mut missed, mut later, mut all) = (0, 0, Vec::new());
        for ((ray, upright), batched) in rays.iter().zip(&batch) {
            let Some(hit) = q.raycast(ray, &filter) else {
                panic!("field {kind}: {ray:?} went through");
            };
            let exact = q.raycast_exact(ray, &filter).unwrap();
            match before(|| q.raycast(ray, &filter)) {
                // What parry hits is what it hit before.
                Some(old) => assert_eq!(bits(&old), bits(&hit), "field {kind}"),
                None => {
                    missed += 1;
                    assert_eq!(bits(&exact), bits(&hit), "field {kind}");
                    assert_eq!((hit.user_tag, hit.part), (7, NO_PART));
                }
            }
            // parry can slip through the first slope a slanted ray meets and hit the next.
            let off = f64::from(hit.distance - exact.distance).abs();
            if *upright {
                assert!(off < 2e-3, "field {kind}: {hit:?} {exact:?}");
            } else {
                later += u32::from(off > 1e-2);
            }
            assert_eq!(batched.as_ref().map(bits), Some(bits(&hit)));
            q.raycast_all(ray, &filter, &mut all);
            assert_eq!(all.iter().map(bits).collect::<Vec<_>>(), [bits(&hit)]);
            let shot = q.sweep_projectile(
                &Projectile {
                    from: ray.origin,
                    velocity: ray.dir.normalize_or_zero() * ray.max_dist,
                    dt: 1.0,
                    radius: 0.0,
                },
                &filter,
            );
            assert!(shot.is_some_and(|s| (s.distance - hit.distance).abs() < 2e-3));
        }
        println!(
            "field {kind}: {} rays, parry misses {missed}, and hits a later slope {later}",
            rays.len()
        );
        slipped += missed;
    }
    assert!(slipped > 1000, "{slipped}");
}

/// The same through a rewound view (the field live, and taken away since), a static batch and a
/// world whose regions the field lies across.
#[test]
fn every_kind_of_world_closes_the_lines() {
    let jobs = JobSystem::new(0);
    let filter = QueryFilter::default();
    let field = Field::new(101, 81, [200.0, 173.0], 6.0, [0.0; 3]);
    let mut rnd = Lcg(6);
    let rays = rays(&field, &mut rnd, 2000);
    let check = |q: &SceneQuery, name: &str| {
        let mut slipped = 0;
        for (ray, _) in &rays {
            assert!(q.raycast(ray, &filter).is_some(), "{name}: {ray:?}");
            slipped += u32::from(before(|| q.raycast(ray, &filter)).is_none());
        }
        println!("{name}: {slipped} of {} slipped", rays.len());
        assert!(slipped > 50, "{name}: {slipped}");
    };

    let mut w = world_with(16, None);
    let body = field.put(&mut w);
    for _ in 0..8 {
        w.step(&jobs, 1.0 / 60.0);
    }
    let past = TickTime::new(w.tick() - 4, 0.5);
    check(
        &w.rewind().unwrap().view_at(&w.query(), past).unwrap(),
        "rewound",
    );
    w.destroy_body(body).unwrap();
    w.step(&jobs, 1.0 / 60.0);
    let live = w.query();
    assert!(rays.iter().all(|r| live.raycast(&r.0, &filter).is_none()));
    check(
        &w.rewind().unwrap().view_at(&live, past).unwrap(),
        "rewound, since taken away",
    );

    let mut w = world_with(0, Some(RegionGrid::new(WorldPos::ORIGIN, 2048.0).unwrap()));
    field.put(&mut w);
    check(&w.query(), "on the corner of four regions");

    // A batch takes cooked shapes, whose heights are quantised: its own rays, down at the corners.
    let n = 100u16;
    let middle = DVec3::new(1205.3, 0.0, -705.1);
    let cooked = euc_physics_format::CookedShape::HeightField(euc_physics_format::HeightField {
        rows: u32::from(n),
        cols: u32::from(n),
        scale: [90.0, 1.0, 90.0],
        height_min: 0.0,
        height_step: 0.01,
        heights: (0..n * n).map(|i| i % 97).collect(),
        holes: None,
        materials: None,
    });
    let data = StaticBatchData {
        origin: [middle.x, middle.y, middle.z],
        shapes: vec![euc_physics_format::encode(&cooked, [0; 16]).unwrap()],
        parts: vec![StaticBatchPart {
            shape: PartShape::Cooked(0),
            translation: [0.0; 3],
            rotation: [0.0, 0.0, 0.0, 1.0],
            material: 1,
            layer: 0,
            user_tag: 3,
        }],
    };
    let mut w = world();
    let batch = PreparedStaticBatch::prepare(&data, None).unwrap();
    w.insert_static_batch(&batch).unwrap();
    let q = w.query();
    let mut slipped = 0;
    for k in 0..u32::from((n - 2) * (n - 2)) {
        let line = |k: u32| f64::from((-0.5 + (1.0 / 99.0) * k as f32) * 90.0);
        let (i, j) = (1 + k / 98, 1 + k % 98);
        let from = at(middle, [line(j), 9.0, line(i)]);
        let ray = Ray::new(from, -Vec3::Y, 20.0);
        let hit = q.raycast(&ray, &filter).unwrap();
        assert_eq!((hit.part, hit.user_tag), (0, 3));
        slipped += u32::from(before(|| q.raycast(&ray, &filter)).is_none());
    }
    println!("a static batch: {slipped} of 9604 slipped");
    assert!(slipped > 50);
}

/// Rays anywhere, past the field, along it, from on it and under it, among other shapes: a hit
/// before is the same hit now, and a new one is the exact ray's.
#[test]
fn what_a_ray_hit_before_it_hits_still() {
    let filter = QueryFilter::default();
    let mut rnd = Lcg(3);
    let (mut same, mut new, mut none) = (0, 0, 0);
    for field in fields().iter().take(5) {
        let mut w = world();
        field.put(&mut w);
        let q = w.query();
        let half = f64::from(field.extent.x) * 0.6;
        for k in 0..6000 {
            let mut p = |up: f64| {
                let v = [half * rnd.sym(), up * rnd.sym(), half * rnd.sym()];
                at(field.middle, v)
            };
            let (from, to) = (p(20.0), p(20.0));
            let mut ray = Ray::new(from, to.relative_to(from), 0.5 * half as f32);
            if k % 4 == 0 {
                // On from where another met the field, as a ricochet goes.
                if let Some(hit) = q.raycast(&ray, &filter) {
                    let dir = ray.dir.normalize_or_zero();
                    ray.origin = hit.position;
                    ray.dir = dir - hit.normal * (2.0 * dir.dot(hit.normal));
                }
            }
            let (old, now) = (
                before(|| q.raycast(&ray, &filter)),
                q.raycast(&ray, &filter),
            );
            match (old, now) {
                (Some(old), Some(now)) => {
                    same += 1;
                    assert_eq!(bits(&old), bits(&now));
                }
                (None, Some(now)) => {
                    new += 1;
                    let exact = q.raycast_exact(&ray, &filter).unwrap();
                    // One that starts on the field and leaves it is not stopped where it starts.
                    if exact.feature == 0 || exact.distance > 1e-3 {
                        assert_eq!(bits(&exact), bits(&now));
                    }
                    assert!(now.feature == 0 || now.distance > 1e-6);
                }
                (Some(old), None) => panic!("{old:?} is gone"),
                (None, None) => none += 1,
            }
        }
    }
    println!("{same} the same, {new} new, {none} meet nothing");
    assert!(same > 3000 && none > 3000);

    // With no height field in the way nothing asks the exact ray.
    let mut w = world();
    for (k, shape) in [
        ShapeRef::cuboid(Vec3::new(1.0, 0.5, 2.0)),
        ShapeRef::sphere(1.0),
        ShapeRef::capsule(0.5, 0.4),
        ShapeRef::TriMesh {
            vertices: vec![
                Vec3::new(-3.0, 0.0, -3.0),
                Vec3::new(3.0, 0.0, -3.0),
                Vec3::new(0.0, 0.0, 3.0),
            ],
            indices: vec![[0, 1, 2]],
        },
    ]
    .into_iter()
    .enumerate()
    {
        let place = DVec3::new(3.0 * k as f64, 0.0, 0.0);
        let body = w.create_body(&BodyDesc::fixed(WorldPos(place))).unwrap();
        w.attach_collider(body, &ColliderDesc::new(shape)).unwrap();
    }
    let q = w.query();
    for _ in 0..4000 {
        let mut p = || [12.0 * rnd.sym(), 4.0 * rnd.sym(), 4.0 * rnd.sym()];
        let (from, to) = (at(WorldPos::ORIGIN.0, p()), at(WorldPos::ORIGIN.0, p()));
        let ray = Ray::new(from, to.relative_to(from), 20.0);
        let (old, now) = (
            before(|| q.raycast(&ray, &filter)),
            q.raycast(&ray, &filter),
        );
        assert_eq!(old.as_ref().map(bits), now.as_ref().map(bits));
    }
}

/// A shot that ricochets, cast on from where it met the field: closing the lines stops no more of
/// them where they start than parry did, which is about half on level ground.
#[test]
fn a_ricochet_is_not_stopped_where_it_starts() {
    let filter = QueryFilter::default();
    let mut rnd = Lcg(9);
    for (kind, field) in fields().iter().enumerate().take(5) {
        let mut w = world();
        field.put(&mut w);
        let q = w.query();
        let half = f64::from(field.extent.x) * 0.5;
        let (mut shots, mut old, mut now) = (0, 0, 0);
        for _ in 0..4000 {
            let mut p = |y: f64| at(field.middle, [half * rnd.sym(), y, half * rnd.sym()]);
            let (from, to) = (p(45.0), p(-10.0));
            let dir = to.relative_to(from).normalize_or_zero();
            let Some(hit) = q.raycast(&Ray::new(from, dir, 4.0 * half as f32), &filter) else {
                continue;
            };
            let off = dir - hit.normal * (2.0 * dir.dot(hit.normal));
            let on = Ray::new(hit.position, off, 5.0);
            let stopped = |h: Option<RayHit>| u32::from(h.is_some_and(|h| h.distance < 1e-3));
            shots += 1;
            old += stopped(before(|| q.raycast(&on, &filter)));
            now += stopped(q.raycast(&on, &filter));
        }
        println!("field {kind}: {shots} ricochets, {old} stopped before, {now} now");
        assert!(shots > 500 && now <= old + shots / 200);
    }
}

/// Two tiles that share a border: a ray down at it meets one of them.
#[test]
fn a_ray_at_the_border_of_two_tiles_meets_one() {
    let filter = QueryFilter::default();
    for (n, extent) in [(65u32, 64.0f32), (51, 73.3)] {
        let mut w = world();
        for x in [0.0, 1.0] {
            let middle = [100.0 + x * f64::from(extent), 0.0, 40.0];
            Field::new(n, n, [extent, extent], 0.0, middle).put(&mut w);
        }
        let q = w.query();
        let border = 100.0 + 0.5 * f64::from(extent);
        for i in 1..n - 1 {
            let z = 40.0 + f64::from((-0.5 + (1.0 / (n as f32 - 1.0)) * i as f32) * extent);
            let from = WorldPos(DVec3::new(border, 5.0, z));
            let ray = Ray::new(from, -Vec3::Y, 9.0);
            assert!(q.raycast(&ray, &filter).is_some(), "{extent} m, {z}");
        }
    }
}

/// `cargo test --release -p euc_physics --test height_field_rays -- --ignored --nocapture`: 500
/// rays over 256 m of hills in cells of 1 m, with parry's misses left as misses and closed, turn
/// about in each round. Prints the medians and the median of the rounds' ratios.
#[test]
#[ignore = "a benchmark"]
fn bench_height_field_rays() {
    let _alone = exclusive();
    let field = Field::new(257, 257, [256.0, 256.0], 8.0, [0.0; 3]);
    let mut w = world();
    field.put(&mut w);
    let q = w.query();
    let filter = QueryFilter::default();
    let mut rnd = Lcg(1);
    let mut row = |name: &str, ray: &mut dyn FnMut(&mut Lcg) -> Ray| {
        let rays: Vec<Ray> = (0..500).map(|_| ray(&mut rnd)).collect();
        let hits = |q: &SceneQuery| {
            rays.iter()
                .filter(|r| q.raycast(r, &filter).is_some())
                .count()
        };
        let exact = |q: &SceneQuery| {
            rays.iter()
                .filter(|r| q.raycast_exact(r, &filter).is_some())
                .count()
        };
        let (mut old, mut now, mut all) = (Vec::new(), Vec::new(), Vec::new());
        let mut found = (0, 0);
        for round in 0..=2 * sample_count() {
            // Wall time measures the queries; it never steers the simulation.
            #[allow(clippy::disallowed_methods)]
            let time = |f: &mut dyn FnMut() -> usize| {
                let started = std::time::Instant::now();
                let n = std::hint::black_box(f());
                (started.elapsed().as_secs_f64() * 1e6 / 500.0, n)
            };
            let (a, n) = before(|| time(&mut || hits(&q)));
            let (b, m) = time(&mut || hits(&q));
            let (c, _) = time(&mut || exact(&q));
            found = (n, m);
            if round > 0 {
                old.push(a);
                now.push(b);
                all.push(c);
            }
        }
        let mut ratio: Vec<f64> = now.iter().zip(&old).map(|(b, a)| b / a).collect();
        ratio.sort_by(f64::total_cmp);
        println!(
            "{name}: {} then {} of 500 hit, x{:.2}",
            found.0,
            found.1,
            ratio[ratio.len() / 2]
        );
        record(&format!("{name}, before, a ray"), "us", &old);
        record(&format!("{name}, now, a ray"), "us", &now);
        record(&format!("{name}, exact, a ray"), "us", &all);
    };
    let spot =
        |rnd: &mut Lcg, y: f64| WorldPos(DVec3::new(120.0 * rnd.sym(), y, 120.0 * rnd.sym()));
    row("100 m, down into the hills", &mut |rnd| {
        let dir = Vec3::new(rnd.sym() as f32, -0.15, rnd.sym() as f32);
        Ray::new(spot(rnd, 9.0), dir, 100.0)
    });
    row("100 m, level between the hills", &mut |rnd| {
        let dir = Vec3::new(rnd.sym() as f32, 0.0, rnd.sym() as f32);
        Ray::new(spot(rnd, 5.5), dir, 100.0)
    });
    row("100 m, level just over them", &mut |rnd| {
        let dir = Vec3::new(rnd.sym() as f32, 0.0, rnd.sym() as f32);
        Ray::new(spot(rnd, 6.99), dir, 100.0)
    });
    row("20 m, up from the ground", &mut |rnd| {
        let dir = Vec3::new(rnd.sym() as f32, 0.6, rnd.sym() as f32);
        Ray::new(spot(rnd, 5.0), dir, 20.0)
    });
    row("20 m, straight down", &mut |rnd| {
        Ray::new(spot(rnd, 9.0), -Vec3::Y, 20.0)
    });
}
