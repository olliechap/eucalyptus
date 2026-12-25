//! PHYS-58: every ray meets a height field by the exact ray, on the lines between its cells and
//! triangles too, where parry's slips through: one ray, all hits, a batch, a projectile without a
//! radius, a rewound view, a static batch and a world of regions. What parry hits is met within
//! 1e-4 m of it, from the same side. `bench_height_field_rays` is what it costs.

use euc_kernel::{JobSystem, TickTime};
use euc_math::{DVec3, Quat, Vec3, WorldPos};
use euc_physics::faults::set_exact_field_rays_off;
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
        self.put_turned(world, Quat::IDENTITY)
    }

    fn put_turned(&self, world: &mut PhysicsWorld, rotation: Quat) -> BodyHandle {
        let mut desc = BodyDesc::fixed(WorldPos(self.middle));
        desc.rotation = rotation;
        let body = world.create_body(&desc).unwrap();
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

/// With parry's ray.
fn before<T>(ask: impl FnOnce() -> T) -> T {
    let was = set_exact_field_rays_off(true);
    let out = ask();
    set_exact_field_rays_off(was);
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

/// How far apart, in metres along the ray, parry's hit and the exact one may be on a clear hit.
const BAR: f64 = 1e-4;
/// The least cosine between a ray and the normal for its hit to be clear: a ray 17 degrees or more
/// off the surface. Nearer to it the same error off the plane is a longer way along the ray, so
/// there the bar holds for the distance off the plane.
const CLEAR: f64 = 0.3;

/// parry's hit on a field and the exact one are one hit: from the same side, with the same feature
/// and names, and as far. `Err` says what differs. The second is how far apart they are.
fn same_hit(dir: Vec3, old: &RayHit, now: &RayHit) -> (Result<(), String>, f64) {
    let dir = dir.normalize_or_zero();
    let (a, b) = (dir.dot(old.normal), dir.dot(now.normal));
    let off = f64::from(old.distance - now.distance).abs();
    let steep = f64::from(b.abs());
    let names = |h: &RayHit| {
        (
            h.collider, h.body, h.entity, h.material, h.feature, h.user_tag,
        )
    };
    let same = if a * b < 0.0 {
        Err("another side")
    } else if names(old) != names(now) || old.part != now.part {
        Err("another name")
    } else if off * steep > BAR || (steep >= CLEAR && off > BAR) {
        Err("another distance")
    } else {
        Ok(())
    };
    (same.map_err(|e| format!("{e}: {old:?} {now:?}")), off)
}

#[test]
fn a_ray_at_a_line_between_cells_meets_the_field() {
    let jobs = JobSystem::new(2);
    let filter = QueryFilter::default();
    let (mut slipped, mut apart) = (0, Vec::new());
    for (kind, field) in fields().iter().enumerate() {
        let mut w = world();
        field.put(&mut w);
        let q = w.query();
        let mut rnd = Lcg(58);
        let rays = rays(field, &mut rnd, 4000);
        let plain: Vec<Ray> = rays.iter().map(|r| r.0).collect();
        let mut batch = vec![None; plain.len()];
        q.batch_raycast(&jobs, &plain, &filter, &mut batch);
        let (mut missed, mut all) = (0, Vec::new());
        for ((ray, upright), batched) in rays.iter().zip(&batch) {
            let Some(hit) = q.raycast(ray, &filter) else {
                panic!("field {kind}: {ray:?} went through");
            };
            let exact = q.raycast_exact(ray, &filter).unwrap();
            assert_eq!(bits(&exact), bits(&hit), "field {kind}");
            assert_eq!((hit.user_tag, hit.part), (7, NO_PART));
            match before(|| q.raycast(ray, &filter)) {
                Some(old) => {
                    if same_hit(ray.dir, &old, &hit).0.is_err() {
                        assert!(!upright, "field {kind}: {old:?} {hit:?}");
                        apart.push((kind, old.feature, old.distance - hit.distance));
                    }
                }
                None => missed += 1,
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
        println!("field {kind}: {} rays, parry misses {missed}", rays.len());
        slipped += missed;
    }
    assert!(slipped > 1000, "{slipped}");
    // Every hit of parry's that is not the exact one: through the line and into the hill, stopped
    // by its inside; on the triangle beside, 0.2 mm early on a field of 1 km; and through the first
    // slope, stopped 10.6 m on by the next.
    println!("apart: {apart:?}");
    let listed = [(2, 1, 1.07e-4), (4, 0, -2.02e-4), (4, 0, 10.65)];
    assert_eq!(apart.len(), listed.len());
    for (is, was) in apart.iter().zip(listed) {
        assert!((is.0, is.1) == (was.0, was.1) && (is.2 - was.2).abs() < 0.02 * was.2.abs());
    }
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

/// Rays anywhere, past the field, along it and under it, turned and not: parry's hit and the exact
/// one are the same hit.
#[test]
fn what_a_ray_hit_before_it_hits_still() {
    let filter = QueryFilter::default();
    let mut rnd = Lcg(3);
    let tilt = Quat::from_axis_angle(Vec3::new(0.3, 0.8, -0.2).normalize_or_zero(), 0.7);
    let (mut same, mut new, mut none, mut wide) = (0, 0, 0, 0);
    for (kind, field) in fields().iter().enumerate() {
        for turn in [Quat::IDENTITY, tilt] {
            let mut w = world();
            field.put_turned(&mut w, turn);
            let q = w.query();
            let half = f64::from(field.extent.x) * 0.6;
            let up = half.min(20.0);
            let (mut clear, mut grazing) = (0f64, 0f64);
            for _ in 0..6000 {
                let mut p = || [half * rnd.sym(), up * rnd.sym(), half * rnd.sym()];
                let (from, to) = (at(field.middle, p()), at(field.middle, p()));
                let ray = Ray::new(from, to.relative_to(from), 0.5 * half as f32);
                let old = before(|| q.raycast(&ray, &filter));
                match (old, q.raycast(&ray, &filter)) {
                    (Some(old), Some(now)) => {
                        same += 1;
                        let (one, off) = same_hit(ray.dir, &old, &now);
                        if let Err(why) = one {
                            // The exceptions: across a field of 1 km the `f32` parry works in is
                            // coarser than the bar.
                            println!("field {kind}: {off:.2e} m, {why}");
                            assert!(kind == 4 && off < 2.0 * BAR, "field {kind}: {why}");
                            wide += 1;
                        }
                        let steep = ray.dir.normalize_or_zero().dot(now.normal).abs();
                        if f64::from(steep) < CLEAR {
                            grazing = grazing.max(off);
                        } else {
                            clear = clear.max(off);
                        }
                    }
                    (None, Some(_)) => new += 1,
                    (Some(old), None) => panic!("field {kind}: {old:?} is gone"),
                    (None, None) => none += 1,
                }
            }
            println!("field {kind}: clear hits within {clear:.1e} m, grazing {grazing:.1e} m");
        }
    }
    println!("{same} the same but for {wide} past the bar, {new} new, {none} meet nothing");
    assert!(same > 10_000 && none > 10_000 && new < 10);
    assert!(wide <= 4, "{wide} past the bar");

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

/// A shot that ricochets, cast on from where it met the field, is not stopped where it starts, on
/// any road: on turned fields, 2 km out, after a long way to the field, and in a world of regions.
/// parry stops about half of them.
#[test]
fn a_ricochet_is_not_stopped_where_it_starts() {
    let jobs = JobSystem::new(0);
    let filter = QueryFilter::default();
    let mut rnd = Lcg(9);
    let far = Field::new(101, 81, [200.0, 173.0], 6.0, [1990.0, -80.0, -1870.0]);
    let level = Field::new(65, 65, [64.0, 64.0], 0.0, [-2000.3, 0.7, 1999.1]);
    let tilt = Quat::from_axis_angle(Vec3::new(0.3, 0.8, -0.2).normalize_or_zero(), 0.4);
    let (mut shots, mut old, mut near) = (0, 0, 0);
    for (kind, field) in fields().iter().chain([&far, &level]).enumerate() {
        for (turn, regions) in [(Quat::IDENTITY, false), (tilt, false), (tilt, true)] {
            let grid = RegionGrid::new(WorldPos::ORIGIN, 2048.0).unwrap();
            let mut w = world_with(0, regions.then_some(grid));
            field.put_turned(&mut w, turn);
            let q = w.query();
            let half = f64::from(field.extent.x) * 0.5;
            let (mut here, mut stopped) = (0, 0);
            let mut all = Vec::new();
            for k in 0..3000 {
                // Every third comes from up to 600 m away.
                let away = if k % 3 == 0 { 600.0 } else { 2.0 * half };
                let mut p = |r: f64, y: f64| {
                    let v = [r * rnd.sym(), y, r * rnd.sym()];
                    at(field.middle, v)
                };
                let (from, to) = (p(away, 0.7 * away), p(0.9 * half, 0.0));
                let dir = to.relative_to(from).normalize_or_zero();
                let hit = q.raycast(&Ray::new(from, dir, 3000.0), &filter);
                let Some(hit) = hit.filter(|h| h.feature == 0) else {
                    continue;
                };
                let off = dir - hit.normal * (2.0 * dir.dot(hit.normal));
                let on = Ray::new(hit.position, off, 5.0);
                here += 1;
                let theirs = before(|| q.raycast(&on, &filter));
                stopped += u32::from(theirs.is_some_and(|h| h.distance < 1e-3));
                let next = q.raycast(&on, &filter);
                if let Some(h) = &next {
                    // Off the top it can only meet the top of another triangle.
                    assert_eq!(h.feature, 0, "field {kind}: {hit:?} then {h:?}");
                    let turned = h.normal.dot(hit.normal);
                    assert!(turned < 1.0 - 1e-6, "field {kind}: {hit:?} then {h:?}");
                    near += u32::from(h.distance < 1e-3);
                }
                let next = next.as_ref().map(bits);
                let exact = q.raycast_exact(&on, &filter);
                assert_eq!(exact.as_ref().map(bits), next);
                q.raycast_all(&on, &filter, &mut all);
                assert_eq!(all.first().map(bits), next);
                let mut batch = [None];
                q.batch_raycast(&jobs, &[on], &filter, &mut batch);
                assert_eq!(batch[0].as_ref().map(bits), next);
                let shot = Projectile {
                    from: on.origin,
                    velocity: off * 5.0,
                    dt: 1.0,
                    radius: 0.0,
                };
                let shot = q.sweep_projectile(&shot, &filter);
                assert!(shot.is_none_or(
                    |s| s.normal.dot(off) < 0.0 && s.normal.dot(hit.normal) < 1.0 - 1e-6
                ));
            }
            println!("field {kind}: {here} ricochets, parry stops {stopped}");
            assert!(here > 500, "{here}");
            shots += here;
            old += stopped;
        }
    }
    println!("{shots} ricochets, parry stops {old}; {near} meet a slope beside theirs within 1 mm");
    assert!(old > 1000);
}

/// How far the rule for a start on the field reaches: 2 mm at 2 km, no more, from the top only, and
/// only for a start on the field, not one in the plane of a triangle elsewhere.
#[test]
fn a_start_on_the_field_is_one_within_two_millimetres_at_two_kilometres() {
    let filter = QueryFilter::default();
    let grid = RegionGrid::new(WorldPos::ORIGIN, 2048.0).unwrap();
    // In a world of regions the coordinates are the region's: 976 m here.
    for (regions, reach) in [(None, 2.0e-3), (Some(grid), 0.98e-3)] {
        let mut w = world_with(0, regions);
        let field = Field::new(33, 33, [32.0, 32.0], 0.0, [2000.0, 0.0, 0.0]);
        field.put(&mut w);
        let q = w.query();
        let met = |x: f64, y: f64, dir: Vec3| {
            let ray = Ray::new(at(field.middle, [x, y, 0.3]), dir, 200.0);
            let hit = q.raycast(&ray, &filter);
            let exact = q.raycast_exact(&ray, &filter);
            assert_eq!(exact.as_ref().map(bits), hit.as_ref().map(bits));
            hit.map(|h| h.feature)
        };
        // Up from just under it, and from further under it.
        assert_eq!(met(0.3, -0.95 * reach, Vec3::Y), None);
        assert_eq!(met(0.3, -1.05 * reach, Vec3::Y), Some(1));
        assert_eq!(met(0.3, -100.0, Vec3::Y), Some(1));
        // Down from just over it.
        assert_eq!(met(0.3, 1e-4, -Vec3::Y), Some(0));
        // From beside it, less than that under its plane, and up through it.
        let up = Vec3::new(1.0, 2.5e-5, 0.0);
        assert_eq!(met(-30.0, -0.5e-3, up), Some(1));
    }
}

/// Tiles of `n` by `n` corners over `extent` metres whose middles are `at` tiles from `middle`, on one plane
/// of a slope: they share their borders' heights.
fn tiles(n: u32, extent: f32, slope: f64, middle: DVec3, at: &[[f64; 2]]) -> Vec<Field> {
    let step = f64::from(extent);
    let tile = |&[x, z]: &[f64; 2]| {
        let (x, z) = (x * step, z * step);
        let mut tile = Field::new(n, n, [extent, extent], 0.0, [0.0; 3]);
        let c = |k: u32| (f64::from(k) / f64::from(n - 1) - 0.5) * step;
        for i in 0..n {
            for j in 0..n {
                tile.heights[(i * n + j) as usize] = plane(slope, c(j) + x, c(i) + z) as f32;
            }
        }
        tile.middle = DVec3::new(middle.x + x, middle.y, middle.z + z);
        tile
    };
    at.iter().map(tile).collect()
}

fn plane(slope: f64, x: f64, z: f64) -> f64 {
    slope * (x + 0.6 * z)
}

/// Eight places out to 2 km.
const PLACES: [[f64; 2]; 8] = [
    [0.0, 0.0],
    [100.0, 40.0],
    [-310.7, 77.7],
    [512.0, -512.0],
    [1000.1, 900.3],
    [-1234.5, 987.25],
    [1024.0, 1536.0],
    [-1999.9, -1777.7],
];

/// The one answer every ray query gives.
fn one_answer(q: &SceneQuery, jobs: &JobSystem, ray: &Ray) -> Option<RayHit> {
    let filter = QueryFilter::default();
    let hit = q.raycast(ray, &filter);
    let want = hit.as_ref().map(bits);
    assert_eq!(q.raycast_exact(ray, &filter).as_ref().map(bits), want);
    let mut all = Vec::new();
    q.raycast_all(ray, &filter, &mut all);
    assert_eq!(all.first().map(bits), want);
    let mut batch = [None];
    q.batch_raycast(jobs, std::slice::from_ref(ray), &filter, &mut batch);
    assert_eq!(batch[0].as_ref().map(bits), want);
    hit
}

/// Two tiles that share a border, each a collider of its own, on level ground and on slopes, at
/// eight places out to 2 km: rays down and at a slant, at the border to the bit and within 5 mm of
/// it. `f32` puts the two sides of a border up to a rounding apart, and none slips through (PHYS-59).
#[test]
fn a_ray_at_the_border_of_two_tiles_meets_one() {
    let jobs = JobSystem::new(0);
    let filter = QueryFilter::default();
    let mut slipped = 0;
    for (n, extent, whole) in [(65u32, 64.0f32, true), (65, 64.0, false), (51, 73.3, false)] {
        for slope in [0.0, 0.35] {
            let (mut rays, mut old) = (0, 0);
            let mut rnd = Lcg(11);
            let step = f64::from(extent);
            for (place, across_x) in PLACES.iter().flat_map(|p| [(p, true), (p, false)]) {
                let place = place.map(|c: f64| if whole { c.round() } else { c });
                let turn = |along: f64, over: f64| {
                    if across_x {
                        [over, along]
                    } else {
                        [along, over]
                    }
                };
                let mut w = world();
                let middle = DVec3::new(place[0], 3.0, place[1]);
                for tile in tiles(n, extent, slope, middle, &[[0.0; 2], turn(0.0, 1.0)]) {
                    tile.put(&mut w);
                }
                let q = w.query();
                for k in 0..4000 {
                    let beside = k % 2;
                    let over = 0.5 * step + 5e-3 * f64::from(beside) * rnd.sym();
                    let [x, z] = turn(0.49 * step * rnd.sym(), over);
                    // Down, at a slant, and every eighth from up to 400 m away.
                    let (lean, up) = match k % 8 {
                        6 => (250.0, 200.0),
                        2 | 3 | 7 => (8.0, 9.0),
                        _ => (0.0, 9.0),
                    };
                    let aim = [x, plane(slope, x, z), z];
                    let from = [x + lean * rnd.sym(), aim[1] + up, z + lean * rnd.sym()];
                    let (from, to) = (at(middle, from), at(middle, aim));
                    let ray = Ray::new(from, to.relative_to(from), 500.0);
                    let hit = one_answer(&q, &jobs, &ray);
                    let Some(hit) = hit else {
                        panic!("tiles of {extent} m, slope {slope}: {ray:?} went through");
                    };
                    let off = hit.position.relative_to(to).length();
                    assert!(hit.feature == 0 && off < 3e-3, "{hit:?} is {off} m off");
                    rays += 1;
                    old += u32::from(before(|| q.raycast(&ray, &filter)).is_none());
                }
            }
            println!(
                "tiles of {extent} m, whole {whole}, slope {slope}: parry misses {old} of {rays}"
            );
            slipped += old;
        }
    }
    assert!(slipped > 10_000, "{slipped}");
}

/// Rays from up to 4 km away at small level tiles, whose box in the query tree has no height: the tree tests it in
/// `f32`, whose error grows with the ray's length (PHYS-59).
#[test]
fn a_ray_from_far_off_meets_a_small_level_tile() {
    let jobs = JobSystem::new(0);
    let mut rnd = Lcg(16);
    for (n, extent) in [(17u32, 16.0f32), (51, 73.3)] {
        let step = f64::from(extent);
        let mut w = world();
        let middle = DVec3::new(0.0, 3.0, 0.0);
        for tile in tiles(n, extent, 0.0, middle, &[[0.0; 2], [1.0, 0.0]]) {
            tile.put(&mut w);
        }
        let q = w.query();
        for far in [250.0, 1000.0, 4000.0] {
            for k in 0..5000 {
                let aim = [
                    0.5 * step + 2e-3 * f64::from(k % 2) * rnd.sym(),
                    0.0,
                    0.49 * step * rnd.sym(),
                ];
                let from = [
                    aim[0] + far * rnd.sym(),
                    0.5 * far,
                    aim[2] + far * rnd.sym(),
                ];
                let (from, to) = (at(middle, from), at(middle, aim));
                let ray = Ray::new(from, to.relative_to(from), 8000.0);
                assert!(
                    one_answer(&q, &jobs, &ray).is_some(),
                    "tiles of {extent} m, from {far} m: {ray:?} went through"
                );
            }
        }
    }
}

/// Every ray query names the same tile of two met at one travel, also after one was taken away and made again,
/// as streaming does: its handle's slot is used again, with a later generation.
#[test]
fn a_tile_made_again_ties_the_same_way_for_every_query() {
    let jobs = JobSystem::new(0);
    let grid = RegionGrid::new(WorldPos::ORIGIN, 256.0).unwrap();
    for regions in [None, Some(grid)] {
        let mut w = world_with(0, regions);
        let middle = DVec3::new(-32.0, 3.0, 40.0);
        let pair = tiles(17, 64.0, 0.0, middle, &[[0.0; 2], [1.0, 0.0]]);
        let body = pair[0].put(&mut w);
        pair[1].put(&mut w);
        w.destroy_body(body).unwrap();
        pair[0].put(&mut w);
        let (q, filter) = (w.query(), QueryFilter::default());
        let (mut rnd, mut ties, mut all) = (Lcg(3), 0, Vec::new());
        for _ in 0..500 {
            let from = at(middle, [32.0, 9.0, 30.0 * rnd.sym()]);
            let ray = Ray::new(from, Vec3::new(0.0, -1.0, 0.0), 20.0);
            one_answer(&q, &jobs, &ray).expect("the ground");
            q.raycast_all(&ray, &filter, &mut all);
            ties += u32::from(all.len() > 1 && all[0].distance == all[1].distance);
        }
        assert!(ties > 400, "{ties}");
    }
}

/// Where four tiles meet, and along the borders between them, in every kind of world: loose, on the corner of
/// four regions, in a static batch, and in a rewound view of tiles that stand and of ones since taken away.
#[test]
fn every_kind_of_world_closes_the_borders() {
    let jobs = JobSystem::new(0);
    let filter = QueryFilter::default();
    let (extent, slope) = (73.3f32, 0.35);
    let step = f64::from(extent);
    let quarters = [[0.0, 0.0], [1.0, 0.0], [0.0, 1.0], [1.0, 1.0]];
    let check = |q: &SceneQuery, middle: DVec3, slope: f64, name: &str| {
        let mut rnd = Lcg(59);
        let mut slipped = 0;
        for k in 0..3000 {
            let (along, half) = (step * 0.9 * rnd.sym(), 0.5 * step);
            let [x, z] = match k % 3 {
                0 => [half, half],
                1 => [half, half + along],
                _ => [half + along, half],
            };
            let lean = if k % 2 == 0 { 0.0 } else { 8.0 };
            let aim = [x, plane(slope, x, z), z];
            let from = [x + lean * rnd.sym(), aim[1] + 9.0, z + lean * rnd.sym()];
            let (from, to) = (at(middle, from), at(middle, aim));
            let ray = Ray::new(from, to.relative_to(from), 40.0);
            assert!(one_answer(q, &jobs, &ray).is_some(), "{name}: {ray:?}");
            slipped += u32::from(before(|| q.raycast(&ray, &filter)).is_none());
        }
        slipped
    };
    let mut slips = [0; 5];
    for place in PLACES {
        let middle = DVec3::new(place[0], 3.0, place[1]);
        let four = tiles(51, extent, slope, middle, &quarters);
        let corner = DVec3::new(middle.x + 0.5 * step, 0.0, middle.z + 0.5 * step);

        let mut w = world_with(16, None);
        let bodies: Vec<_> = four.iter().map(|t| t.put(&mut w)).collect();
        slips[0] += check(&w.query(), middle, slope, "loose");
        for _ in 0..8 {
            w.step(&jobs, 1.0 / 60.0);
        }
        let past = TickTime::new(w.tick() - 4, 0.5);
        let view = w.rewind().unwrap().view_at(&w.query(), past).unwrap();
        slips[1] += check(&view, middle, slope, "rewound");
        for b in bodies {
            w.destroy_body(b).unwrap();
        }
        w.step(&jobs, 1.0 / 60.0);
        let view = w.rewind().unwrap().view_at(&w.query(), past).unwrap();
        slips[2] += check(&view, middle, slope, "rewound, since taken away");

        let grid = RegionGrid::new(WorldPos(corner), 256.0).unwrap();
        let mut w = world_with(0, Some(grid));
        for t in &four {
            t.put(&mut w);
        }
        assert_eq!(w.regions().count(), 4);
        slips[3] += check(&w.query(), middle, slope, "on the corner of four regions");

        // Cooked heights are quantised, and level ones are the same in every tile.
        let cooked =
            euc_physics_format::CookedShape::HeightField(euc_physics_format::HeightField {
                rows: 51,
                cols: 51,
                scale: [extent, 1.0, extent],
                height_min: 0.0,
                height_step: 0.01,
                heights: vec![0; 51 * 51],
                holes: None,
                materials: None,
            });
        let part = |[x, z]: [f64; 2]| StaticBatchPart {
            shape: PartShape::Cooked(0),
            translation: [(x * step) as f32, 0.0, (z * step) as f32],
            rotation: [0.0, 0.0, 0.0, 1.0],
            material: 1,
            layer: 0,
            user_tag: 3,
        };
        let data = StaticBatchData {
            origin: [middle.x, middle.y, middle.z],
            shapes: vec![euc_physics_format::encode(&cooked, [0; 16]).unwrap()],
            parts: quarters.map(part).to_vec(),
        };
        let batch = PreparedStaticBatch::prepare(&data, None).unwrap();
        // At the origin it was made for, and moved to another.
        for origin in [WorldPos::ORIGIN, at(middle, [300.7, 0.0, -90.1])] {
            let mut w = PhysicsWorld::new(PhysicsWorldDesc {
                origin,
                ..PhysicsWorldDesc::default()
            })
            .unwrap();
            w.insert_static_batch(&batch).unwrap();
            slips[4] += check(&w.query(), middle, 0.0, "a static batch");
        }
    }
    println!("parry misses {slips:?} of 24000 each, and of 48000 in batches");
    assert!(slips.iter().all(|s| *s > 500), "{slips:?}");
}

/// Terrain ends where it ends: a ray 5 mm past the outermost edge misses, down, up or at a slant along the edge,
/// and so does one 1 mm past at the origin. A hole's edge does not go on at all.
#[test]
fn a_ray_past_the_outermost_edge_misses() {
    let jobs = JobSystem::new(0);
    let mut rnd = Lcg(7);
    for (place, slope) in PLACES.iter().flat_map(|p| [(p, 0.0), (p, 0.35)]) {
        let middle = DVec3::new(place[0], 3.0, place[1]);
        let mut w = world();
        let extent = 73.3f32;
        tiles(51, extent, slope, middle, &[[0.0; 2]])[0].put(&mut w);
        let q = w.query();
        let half = 0.5 * f64::from(extent);
        let near = place.iter().all(|c| *c == 0.0);
        for k in 0..2000 {
            let past = if near && k % 2 == 0 { 1e-3 } else { 5e-3 };
            let along = half * rnd.sym();
            let side = if k % 4 < 2 { 1.0 } else { -1.0 };
            let line = |along: f64, over: f64| {
                let over = side * (half + over);
                let [x, z] = if k % 8 < 4 {
                    [over, along]
                } else {
                    [along, over]
                };
                [x, plane(slope, x, z), z]
            };
            let aim = line(along, past);
            // Never over the field: from straight above or below, or from further out.
            let from = line(along + 3.0 * rnd.sym(), past + 4.0 * (k % 3) as f64);
            let up = if k % 5 == 0 { -9.0 } else { 9.0 };
            let from = [from[0], from[1] + up, from[2]];
            let (from, to) = (at(middle, from), at(middle, aim));
            // To the plane of the ground and a hair more.
            let way = to.relative_to(from);
            let ray = Ray::new(from, way, way.length() + 1e-4);
            assert!(
                one_answer(&q, &jobs, &ray).is_none(),
                "{ray:?}, {past} m past"
            );
        }
    }
}

/// A shot that ricochets at a border is not stopped where it starts by either tile, where the two lie in one
/// plane. On a ridge along the border each tile's edge stands out over the other, by up to the 4e-7 it goes on
/// for times the slope, and a shot that near the ridge can bounce twice.
#[test]
fn a_ricochet_at_a_border_is_not_stopped_where_it_starts() {
    let jobs = JobSystem::new(0);
    let mut rnd = Lcg(13);
    let mut shots = 0;
    for (place, slope) in PLACES.iter().flat_map(|p| [(p, 0.0), (p, 0.35)]) {
        let middle = DVec3::new(place[0], 3.0, place[1]);
        let mut w = world();
        for tile in tiles(51, 73.3, slope, middle, &[[0.0; 2], [1.0, 0.0]]) {
            tile.put(&mut w);
        }
        let q = w.query();
        for _ in 0..2000 {
            let (x, z) = (0.5 * f64::from(73.3f32), 30.0 * rnd.sym());
            let aim = [x, plane(slope, x, z), z];
            let from = [x + 20.0 * rnd.sym(), aim[1] + 15.0, z + 20.0 * rnd.sym()];
            let (from, to) = (at(middle, from), at(middle, aim));
            let dir = to.relative_to(from).normalize_or_zero();
            let hit = one_answer(&q, &jobs, &Ray::new(from, dir, 60.0)).unwrap();
            let off = dir - hit.normal * (2.0 * dir.dot(hit.normal));
            let next = one_answer(&q, &jobs, &Ray::new(hit.position, off, 5.0));
            assert!(next.is_none(), "{hit:?} then {next:?}");
            shots += 1;
        }
    }
    assert_eq!(shots, 32_000);
}

/// `cargo test --release -p euc_physics --test height_field_rays -- --ignored --nocapture`: 500
/// rays over 256 m of hills in cells of 1 m, by parry's ray and by the exact one, turn about in
/// each round. Prints the medians and the median of the rounds' ratios.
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
    // Within the field's box all the way, or as far as the box goes.
    row("100 m, over the hills, meeting nothing", &mut |rnd| loop {
        let dir = Vec3::new(rnd.sym() as f32, 0.0, rnd.sym() as f32);
        let ray = Ray::new(spot(rnd, 6.5), dir, 100.0);
        if q.raycast(&ray, &filter).is_none() {
            return ray;
        }
    });
    row("20 m, up from the ground", &mut |rnd| {
        let dir = Vec3::new(rnd.sym() as f32, 0.6, rnd.sym() as f32);
        Ray::new(spot(rnd, 5.0), dir, 20.0)
    });
    row("20 m, straight down", &mut |rnd| {
        Ray::new(spot(rnd, 9.0), -Vec3::Y, 20.0)
    });
}
