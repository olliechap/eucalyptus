//! PHYS-24's C8: the other entry points that test shapes against static geometry, measured on
//! the same rows as the character capsule's contact (`reviews/phys24-plan-review.md`, C8 and the
//! addendum's §8). PHYS-24 does not change either path. Since PHYS-27 a projectile's ball is
//! swept exactly in `f64` (`ball_cast.rs`), with parry's shape cast under the `phys27` switch;
//! overlaps use parry's intersection test (GJK only, a height field triangle by triangle since
//! PHYS-28). PHYS-55 gives a scene query the same ball (`SceneQuery::sweep_ball`) and an exact ray
//! (`raycast_exact`), on the same rows. These rows say how exact they are, so a later change to either is measured against
//! them.

use euc_math::{DVec3, Quat, Vec3, WorldPos};
use euc_physics::*;

/// A world-space vector in `f64`, for exact setups.
#[derive(Clone, Copy, Debug, PartialEq)]
struct D(f64, f64, f64);

impl D {
    const ZERO: D = D(0.0, 0.0, 0.0);
    const Y: D = D(0.0, 1.0, 0.0);

    fn of(v: Vec3) -> D {
        D(v.x.into(), v.y.into(), v.z.into())
    }

    fn f32(self) -> Vec3 {
        Vec3::new(self.0 as f32, self.1 as f32, self.2 as f32)
    }
}

impl std::ops::Add for D {
    type Output = D;
    fn add(self, o: D) -> D {
        D(self.0 + o.0, self.1 + o.1, self.2 + o.2)
    }
}

impl std::ops::Mul<f64> for D {
    type Output = D;
    fn mul(self, k: f64) -> D {
        D(self.0 * k, self.1 * k, self.2 * k)
    }
}

fn wp(v: D) -> WorldPos {
    WorldPos(DVec3::new(v.0, v.1, v.2))
}

/// One face to test against: the world it is in, a point on the face, the face's outward normal
/// (towards the shape), a tangent along it and how far the face runs along the tangent.
struct Face {
    label: &'static str,
    world: PhysicsWorld,
    point: D,
    normal: D,
    tangent: D,
    length: f64,
}

fn world() -> PhysicsWorld {
    PhysicsWorld::new(PhysicsWorldDesc {
        deterministic: true,
        ..PhysicsWorldDesc::default()
    })
    .unwrap()
}

fn fixed(world: &mut PhysicsWorld, at: D, rot: Quat, shape: ShapeRef) {
    let body = world
        .create_body(&BodyDesc {
            rotation: rot,
            ..BodyDesc::fixed(wp(at))
        })
        .unwrap();
    world
        .attach_collider(body, &ColliderDesc::new(shape))
        .unwrap();
}

fn box_points(half: Vec3) -> Vec<Vec3> {
    let mut p = Vec::new();
    for x in [-1.0, 1.0] {
        for y in [-1.0, 1.0] {
            for z in [-1.0, 1.0] {
                p.push(Vec3::new(x * half.x, y * half.y, z * half.z));
            }
        }
    }
    p
}

/// Two triangles a side, outward, the corners numbered as `box_points` makes them.
const BOX_SIDES: [[u16; 3]; 12] = [
    [0, 1, 3],
    [0, 3, 2],
    [4, 7, 5],
    [4, 6, 7],
    [0, 5, 1],
    [0, 4, 5],
    [2, 3, 7],
    [2, 7, 6],
    [0, 2, 6],
    [0, 6, 4],
    [1, 5, 7],
    [1, 7, 3],
];

/// A cooked compound of boxes, each a middle and half extents.
fn cooked_boxes(boxes: &[(Vec3, Vec3)]) -> ShapeRef {
    let hull = |(middle, half): &(Vec3, Vec3)| euc_physics_format::ConvexHull {
        vertices: box_points(*half)
            .into_iter()
            .map(|p| *middle + p)
            .map(|p| [p.x, p.y, p.z])
            .collect(),
        triangles: BOX_SIDES.to_vec(),
    };
    let shape = euc_physics_format::CookedShape::Compound(boxes.iter().map(hull).collect());
    let bytes = euc_physics_format::encode(&shape, [0; 16]).unwrap();
    ShapeRef::Cooked(CookedShapeRef::decode(&bytes).unwrap())
}

/// A wall whose face, through the origin, faces the yawed −X, of each kind, plus a height-field
/// floor whose surface is `y = 0`. The walls are 200 m long but for the hull, which is at
/// PHYS-24's 10 m cap (`MAX_HULL_HALF_EXTENT_M`): a larger hull is refused.
fn faces(yaw_deg: f32) -> Vec<Face> {
    let rot = Quat::from_axis_angle(Vec3::Y, yaw_deg.to_radians());
    let hx = 0.5f32;
    let half = Vec3::new(hx, 4.0, 100.0);
    let hull_half = Vec3::new(hx, 4.0, euc_physics_format::MAX_HULL_HALF_EXTENT_M);
    let centre = D::of(rot.rotate(Vec3::new(hx, 0.0, 0.0)));
    let n = rot.rotate(-Vec3::X);
    let t = rot.rotate(Vec3::Z);
    let d = D::of;
    let mut out = Vec::new();
    for (label, shape, at, length) in [
        ("cuboid wall", ShapeRef::cuboid(half), centre, half.z),
        (
            "convex hull (box) wall, 20 m",
            ShapeRef::ConvexHull {
                points: box_points(hull_half),
            },
            centre,
            hull_half.z,
        ),
        (
            "trimesh wall",
            ShapeRef::TriMesh {
                vertices: vec![
                    Vec3::new(0.0, -4.0, -100.0),
                    Vec3::new(0.0, 4.0, -100.0),
                    Vec3::new(0.0, 4.0, 100.0),
                    Vec3::new(0.0, -4.0, 100.0),
                ],
                indices: vec![[0, 1, 2], [0, 2, 3]],
            },
            D::ZERO,
            100.0,
        ),
    ] {
        let mut w = world();
        fixed(&mut w, at, rot, shape);
        out.push(Face {
            label,
            world: w,
            point: D::ZERO,
            normal: d(n),
            tangent: d(t),
            length: length.into(),
        });
    }
    let mut w = world();
    fixed(
        &mut w,
        D::ZERO,
        rot,
        ShapeRef::HeightField {
            rows: 9,
            cols: 9,
            heights: vec![0.0; 81],
            scale: Vec3::new(400.0, 1.0, 400.0),
        },
    );
    out.push(Face {
        label: "height-field floor",
        world: w,
        point: D::ZERO,
        normal: D::Y,
        tangent: d(t),
        length: 200.0,
    });
    out
}

/// The worst errors over a row's cases. `short` is how far from the face the ball stopped, along
/// the face's normal, when it stopped early; `through` how far past the face it went.
#[derive(Default, Debug)]
struct Row {
    cases: u32,
    missed: u32,
    short: f64,
    through: f64,
    deg: f32,
}

/// Which entry point a row asks.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Ask {
    Projectile,
    /// PHYS-55's two.
    SweepBall,
    /// A ray: its ball has no radius.
    RayExact,
    /// The plain ones, parry's.
    Sweep,
    Raycast,
}

impl Ask {
    /// How far it goes from `from` to the first hit within `dist`, and the hit's normal.
    fn hit(
        self,
        q: &SceneQuery,
        from: WorldPos,
        radius: f32,
        dir: Vec3,
        dist: f32,
    ) -> Option<(f32, Vec3)> {
        let filter = QueryFilter::default();
        let sweep = |h: SweepHit| (h.distance, h.normal);
        let ray = |h: RayHit| (h.distance, h.normal);
        match self {
            Ask::Projectile => {
                let speed = 300.0f32;
                let shot = Projectile {
                    from,
                    velocity: dir * speed,
                    radius,
                    dt: dist / speed,
                };
                q.sweep_projectile(&shot, &filter).map(sweep)
            }
            Ask::SweepBall => q.sweep_ball(radius, from, dir, dist, &filter).map(sweep),
            Ask::Sweep => q
                .sweep(
                    &ShapeRef::Sphere { radius },
                    from,
                    Quat::IDENTITY,
                    dir,
                    dist,
                    &filter,
                )
                .map(sweep),
            Ask::RayExact => q
                .raycast_exact(&Ray::new(from, dir, dist), &filter)
                .map(ray),
            Ask::Raycast => q.raycast(&Ray::new(from, dir, dist), &filter).map(ray),
        }
    }

    fn radii(self) -> &'static [f32] {
        match self {
            // The last two are wheels.
            Ask::SweepBall | Ask::Sweep => &[0.02, 0.05, 0.2, 0.32, 0.5],
            Ask::Projectile => &RADII,
            Ask::RayExact | Ask::Raycast => &[0.0],
        }
    }
}

/// A ball of `radius` starting `gap` off the face, moving into it at `angle` off the face. The
/// exact travel to the touch is `gap / sin(angle)`. A case whose touch would be past the face's
/// end is not counted.
fn sweep(ask: Ask, face: &Face, radius: f32, gap: f64, angle_deg: f64, row: &mut Row) {
    let a = angle_deg.to_radians();
    let from = face.point + face.normal * (f64::from(radius) + gap) + face.tangent * 0.37;
    let dir = face.normal * -a.sin() + face.tangent * a.cos();
    let exact = gap / a.sin();
    if 0.37 + exact * a.cos() + f64::from(radius) > face.length {
        return;
    }
    row.cases += 1;
    let (from, dist) = (wp(from), (exact + 0.5) as f32);
    let Some((distance, normal)) = ask.hit(&face.world.query(), from, radius, dir.f32(), dist)
    else {
        row.missed += 1;
        return;
    };
    let off = (exact - f64::from(distance)) * a.sin();
    row.short = row.short.max(off);
    row.through = row.through.max(-off);
    let deg = normal
        .dot(face.normal.f32())
        .clamp(-1.0, 1.0)
        .acos()
        .to_degrees();
    row.deg = row.deg.max(deg);
}

const FAR_GAPS: [f64; 3] = [1.0, 0.1, 0.01];
/// A muzzle against a wall: starts within 2e-3 m of the surface (the addendum's §8).
const NEAR_GAPS: [f64; 5] = [2e-3, 1e-3, 5e-4, 2e-4, 1e-4];
const ANGLES: [f64; 5] = [1.0, 5.0, 30.0, 60.0, 90.0];
const YAWS: [f32; 3] = [0.0, 17.0, 63.0];
const RADII: [f32; 3] = [0.02, 0.05, 0.2];

fn sweep_rows(ask: Ask, gaps: &[f64], angles: &[f64]) -> Vec<(String, Row)> {
    let mut rows = Vec::new();
    for &radius in ask.radii() {
        for kind in 0..4 {
            let mut row = Row::default();
            let mut label = "";
            for yaw in YAWS {
                let face = faces(yaw).swap_remove(kind);
                label = face.label;
                for &gap in gaps {
                    for &angle in angles {
                        sweep(ask, &face, radius, gap, angle, &mut row);
                    }
                }
            }
            rows.push((format!("{label}, ball r = {radius} m"), row));
        }
    }
    rows
}

/// The character's step-up probe (`euc_gameplay`'s `clear_at`), a capsule a skin thinner than the
/// pawn, standing `gap` off the face (overlapping when negative). Whether the overlap test got
/// it wrong: it should report the face exactly when the gap is below zero.
fn overlap_wrong(face: &Face, probe: &ShapeRef, reach: (f64, f64), gap: f64) -> bool {
    // The probe's nearest point to a wall is its side; to the floor, its bottom.
    let reach = if face.normal == D::Y {
        reach.1
    } else {
        reach.0
    };
    let at = face.point + face.normal * (reach + gap) + face.tangent * 0.37;
    let mut out = Vec::new();
    face.world.query().overlap(
        probe,
        wp(at),
        Quat::IDENTITY,
        &QueryFilter::default(),
        &mut out,
    );
    out.is_empty() == (gap < 0.0)
}

fn probe() -> (ShapeRef, (f64, f64)) {
    let (hh, r) = (0.55f32, 0.33f32);
    (ShapeRef::capsule(hh, r), (f64::from(r), f64::from(hh + r)))
}

const OVERLAP_GAPS: [f64; 8] = [-1e-2, -1e-3, -1e-4, -1e-5, 1e-5, 1e-4, 1e-3, 1e-2];

#[test]
fn canary_a_ball_cast_stops_short_of_a_large_wall() {
    // parry's ball cast stops short of a 200 m cuboid wall, more so the larger the wall
    // (`ci-logs/phys24-entry-points.md`); since PHYS-27 projectiles no longer take it, and its
    // `phys27` switch puts it back. It pins parry's wrong value on purpose: a parry bump that
    // moves it fails here and gets looked at.
    let was = euc_physics::faults::set_exact_ball_off(true);
    let mut row = Row::default();
    for yaw in YAWS {
        sweep(
            Ask::Projectile,
            &faces(yaw).swap_remove(0),
            0.02,
            0.1,
            90.0,
            &mut row,
        );
    }
    euc_physics::faults::set_exact_ball_off(was);
    assert!(row.missed == 0 && row.short > 5e-3, "{row:?}");
}

#[test]
fn a_ball_sweep_is_exact_on_a_large_surface() {
    // PHYS-27: every projectile row of PHYS-24's C8 (a 200 m cuboid and trimesh wall, a hull at
    // its 10 m cap and an 800 m height-field floor; balls of 2, 5 and 20 cm; three yaws; five
    // angles from 1° to 90°) touches the face within 0.1 mm along the normal with the face's
    // normal within 0.1°, from 1 m to 1 cm away and from a muzzle 2 mm to 0.1 mm off it, and
    // none is missed.
    for (gaps, angles) in [(&FAR_GAPS[..], &ANGLES[..]), (&NEAR_GAPS[..], &ANGLES[..])] {
        for (label, row) in sweep_rows(Ask::Projectile, gaps, angles) {
            assert!(
                row.missed == 0 && row.short <= 1e-4 && row.through <= 1e-4 && row.deg <= 0.1,
                "{label}, gaps {gaps:?}: {row:?}"
            );
        }
    }
}

/// PHYS-55: the same rows for a scene query's ball, wheels' sizes included, and for a ray.
#[test]
fn a_query_ball_and_ray_are_exact_on_a_large_surface() {
    for ask in [Ask::SweepBall, Ask::RayExact] {
        for gaps in [&FAR_GAPS[..], &NEAR_GAPS[..]] {
            for (label, row) in sweep_rows(ask, gaps, &ANGLES) {
                assert!(
                    row.cases > 0
                        && row.missed == 0
                        && row.short <= 1e-4
                        && row.through <= 1e-4
                        && row.deg <= 0.1,
                    "{ask:?}, {label}, gaps {gaps:?}: {row:?}"
                );
            }
        }
    }
}

/// How far 2,000 casts at a tilted box `half` metres to a side are off its top, along the top's
/// normal, and how many miss. From 1.2 m over a point anywhere on it, up to 30 degrees off its
/// normal, as a vehicle's suspension points. `reach` is how far from the middle the points go.
fn tilted(ask: Ask, half: f32, reach: f64, radius: f32) -> (u32, f64, f32) {
    let mut seed = 55u64;
    let mut rnd = move || {
        seed = seed
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        (seed >> 11) as f64 / (1u64 << 53) as f64 * 2.0 - 1.0
    };
    let (mut missed, mut worst, mut deg) = (0, 0.0f64, 0.0f32);
    for degrees in [5.0f32, 10.0, 20.0, 35.0] {
        let rot = Quat::from_axis_angle(
            Vec3::new(1.0, 0.0, 0.3).normalize_or_zero(),
            degrees.to_radians(),
        );
        // The top's axes, to `f64`'s precision: a rotation is the unit one nearest its numbers.
        let turned = |v: D| {
            let q = [rot.x, rot.y, rot.z, rot.w].map(f64::from);
            let k = 2.0 / (q[0] * q[0] + q[1] * q[1] + q[2] * q[2] + q[3] * q[3]);
            let cross = |a: D, b: D| {
                D(
                    a.1 * b.2 - a.2 * b.1,
                    a.2 * b.0 - a.0 * b.2,
                    a.0 * b.1 - a.1 * b.0,
                )
            };
            let u = D(q[0], q[1], q[2]);
            let c = cross(u, v);
            v + c * (k * q[3]) + cross(u, c) * k
        };
        let (x, n, z) = (
            turned(D(1.0, 0.0, 0.0)),
            turned(D::Y),
            turned(D(0.0, 0.0, 1.0)),
        );
        let mut w = world();
        let centre = Vec3::new(3.0, -7.0, 2.0);
        fixed(
            &mut w,
            D::of(centre),
            rot,
            ShapeRef::cuboid(Vec3::new(half, 1.0, half)),
        );
        let q = w.query();
        for _ in 0..500 {
            let on = D::of(centre) + n * 1.0 + x * (reach * rnd()) + z * (reach * rnd());
            let from = on + n * (1.2 + f64::from(radius));
            let dir = (n * -1.0 + x * (0.4 * rnd()) + z * (0.4 * rnd()))
                .f32()
                .normalize_or_zero();
            let Some((distance, normal)) = ask.hit(&q, wp(from), radius, dir, 2.0) else {
                missed += 1;
                continue;
            };
            let d = D::of(dir);
            let falls = -(d.0 * n.0 + d.1 * n.1 + d.2 * n.2);
            worst = worst.max((1.2 - f64::from(distance) * falls).abs());
            deg = deg.max(normal.dot(n.f32()).clamp(-1.0, 1.0).acos().to_degrees());
        }
    }
    (missed, worst, deg)
}

/// What a wheel meets on a tilted slab 200 m and 8 km across. On the larger the bound is what `f32`
/// coordinates 4 km out leave: half of 2^-11 m on each axis, twice, for the start and the slab.
#[test]
fn a_ball_and_a_ray_find_a_tilted_slab_of_any_size() {
    for (half, reach, most) in [(100.0, 95.0, 1e-4), (4000.0, 3900.0, 6e-4)] {
        for (ask, radius) in [(Ask::SweepBall, 0.32), (Ask::RayExact, 0.0)] {
            let (missed, worst, deg) = tilted(ask, half, reach, radius);
            println!("{ask:?}, {half} m: {missed} missed, {worst:.2e} m, {deg:.3} degrees");
            assert!(missed == 0 && worst <= most && deg <= 0.1);
        }
    }
}

/// The exact queries are asked for: `sweep` and `raycast`, which cameras use, are parry's to the
/// bit whether the exact ones are on or off, and a 200 m wall shows that the two differ.
#[test]
fn plain_sweeps_and_rays_do_not_take_the_exact_path() {
    for ask in [Ask::Sweep, Ask::Raycast] {
        let on = format!("{:?}", sweep_rows(ask, &FAR_GAPS, &ANGLES));
        let was = euc_physics::faults::set_exact_ball_off(true);
        let off = format!("{:?}", sweep_rows(ask, &FAR_GAPS, &ANGLES));
        euc_physics::faults::set_exact_ball_off(was);
        assert_eq!(on, off, "{ask:?}");
    }
    let short = sweep_rows(Ask::Sweep, &FAR_GAPS, &ANGLES)
        .iter()
        .fold(0.0, |worst: f64, (_, row)| worst.max(row.short));
    assert!(short > 5e-3, "{short}");
}

/// On shapes a few metres across, where parry is good, the exact ray gives `raycast`'s hit: its
/// distance, normal, feature, material, tag and body, inside a shape and out, filters included.
#[test]
fn an_exact_ray_reports_what_a_ray_reports() {
    let mut seed = 5u64;
    let mut rnd = move || {
        seed = seed
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        (seed >> 11) as f32 / (1u64 << 53) as f32 * 2.0 - 1.0
    };
    let half = Vec3::new(1.2, 0.7, 0.9);
    let shapes = [
        ShapeRef::cuboid(half),
        ShapeRef::sphere(0.9),
        ShapeRef::capsule(0.6, 0.5),
        ShapeRef::ConvexHull {
            points: box_points(half),
        },
        ShapeRef::Cylinder {
            half_height: 0.8,
            radius: 0.6,
        },
        ShapeRef::TriMesh {
            vertices: box_points(half),
            indices: BOX_SIDES.map(|t| t.map(u32::from)).to_vec(),
        },
        ShapeRef::HeightField {
            rows: 4,
            cols: 5,
            heights: (0..20).map(|i| 0.1 * ((i * 7) % 5) as f32).collect(),
            scale: Vec3::new(3.0, 1.0, 3.0),
        },
        // A step of two boxes and a third apart from them. No `ShapeRef` makes a rounded shape:
        // `ball_cast::ray::tests::a_ray_into_a_rounded_shape_meets_its_surface` covers those.
        cooked_boxes(&[
            (Vec3::new(-0.6, 0.0, 0.0), Vec3::new(0.6, 0.7, 0.9)),
            (Vec3::new(0.3, -0.3, 0.0), Vec3::new(0.3, 0.4, 0.9)),
            (Vec3::new(1.1, 0.2, 0.1), Vec3::new(0.2, 0.5, 0.6)),
        ]),
    ];
    for (kind, shape) in shapes.into_iter().enumerate() {
        let mut w = world();
        let body = w
            .create_body(&BodyDesc {
                rotation: Quat::from_axis_angle(
                    Vec3::new(rnd(), rnd(), rnd()).normalize_or_zero(),
                    rnd(),
                ),
                ..BodyDesc::fixed(wp(D(4.0, 1.0, -2.0)))
            })
            .unwrap();
        let mut collider = ColliderDesc::new(shape);
        collider.user_tag = 6;
        collider.material = PhysicsMaterialId(1);
        w.attach_collider(body, &collider).unwrap();
        let q = w.query();
        let filter = QueryFilter::default();
        let (mut hits, mut inside, mut edges) = (0, 0, 0);
        for i in 0..2_000 {
            let near = if i % 10 == 0 { 0.4 } else { 3.0 };
            let from = Vec3::new(4.0 + near * rnd(), 1.0 + near * rnd(), -2.0 + near * rnd());
            let aim = Vec3::new(4.0 + rnd(), 1.0 + rnd(), -2.0 + rnd());
            let ray = Ray::new(wp(D::of(from)), aim - from, 2.5 + 2.0 * rnd());
            let (a, b) = (q.raycast(&ray, &filter), q.raycast_exact(&ray, &filter));
            let (Some(a), Some(b)) = (a, b) else {
                // One may just reach what the other just does not, and GJK, which parry casts
                // into a hull, is now and then a few millimetres off at an edge.
                edges += u32::from(a.is_some() != b.is_some());
                continue;
            };
            if a.distance == 0.0 {
                inside += 1;
                assert_eq!(b.distance, 0.0, "shape {kind}");
                // A cylinder, shape 4, is parry's either way, and parry gives it a normal.
                assert!(b.normal == Vec3::ZERO || kind == 4, "shape {kind}");
                continue;
            }
            hits += 1;
            if (a.distance - b.distance).abs() > 1e-4 || a.normal.dot(b.normal) < 0.9999 {
                edges += 1;
                continue;
            }
            assert!(a.position.distance(b.position) < 2e-4, "shape {kind}");
            assert_eq!(
                (a.body, a.collider, a.material, a.user_tag, a.part, a.feature),
                (b.body, b.collider, b.material, b.user_tag, b.part, b.feature),
                "shape {kind}: {a:?} {b:?}"
            );
        }
        println!("shape {kind}: {hits} hits, {inside} from inside, {edges} at an edge");
        assert!(hits > 400 && edges <= 4);
        let hollow = kind == 5 || kind == 6;
        assert_eq!(inside > 20, !hollow, "solids alone have an inside");
        let ray = Ray::new(wp(D(4.0, 9.0, -2.0)), -Vec3::Y, 20.0);
        assert!(q.raycast_exact(&ray, &filter).is_some());
        assert!(q.raycast_exact(&ray, &filter.exclude_body(body)).is_none());
        for bad in [f32::NAN, f32::INFINITY, -1.0] {
            assert!(q
                .raycast_exact(
                    &Ray {
                        max_dist: bad,
                        ..ray
                    },
                    &filter
                )
                .is_none());
            assert!(q
                .sweep_ball(bad, ray.origin, ray.dir, 20.0, &filter)
                .is_none());
            assert!(q
                .sweep_ball(0.1, ray.origin, ray.dir, bad, &filter)
                .is_none());
        }
        // The length costs nothing: a mesh is walked only where it is.
        let far = Ray {
            max_dist: f32::MAX,
            ..ray
        };
        assert_eq!(
            q.raycast_exact(&far, &filter).map(|h| h.distance),
            q.raycast_exact(&ray, &filter).map(|h| h.distance)
        );
        assert!(q
            .raycast_exact(
                &Ray {
                    dir: Vec3::Y,
                    ..far
                },
                &filter
            )
            .is_none());
    }
}

#[test]
fn an_overlapping_probe_is_never_missed_against_a_wall() {
    // Against the cuboid, hull and trimesh walls an overlap is never missed. A probe 1 cm or
    // less clear of a box or hull can be reported as touching, which is conservative; the
    // trimesh wall is exact at every gap.
    let (shape, reach) = probe();
    for yaw in YAWS {
        for face in faces(yaw).into_iter().take(3) {
            for gap in OVERLAP_GAPS {
                if gap < 0.0 || face.label == "trimesh wall" {
                    assert!(
                        !overlap_wrong(&face, &shape, reach, gap),
                        "{} at {yaw}°, gap {gap}",
                        face.label
                    );
                }
            }
        }
    }
}

#[test]
fn a_ball_overlap_is_exact_everywhere() {
    let ball = ShapeRef::sphere(0.33);
    for yaw in YAWS {
        for face in faces(yaw) {
            for gap in OVERLAP_GAPS {
                assert!(
                    !overlap_wrong(&face, &ball, (0.33, 0.33), gap),
                    "{} at {yaw}°, gap {gap}",
                    face.label
                );
            }
        }
    }
}

#[test]
fn a_probe_overlapping_a_height_field_is_reported() {
    // PHYS-28: parry's intersection test has no capsule, box, hull or cylinder against a height
    // field (`Unsupported`), so `overlap` tests the field's triangles under the probe. An overlap
    // is never missed, and a probe 1 cm clear is not reported; nothing is refused along the way.
    let half = Vec3::new(0.3, 0.4, 0.25);
    let probes: [(&str, ShapeRef, f64); 4] = [
        ("capsule", ShapeRef::capsule(0.55, 0.33), 0.88),
        ("box", ShapeRef::cuboid(half), 0.4),
        (
            "hull",
            ShapeRef::ConvexHull {
                points: box_points(half),
            },
            0.4,
        ),
        (
            "cylinder",
            ShapeRef::Cylinder {
                half_height: 0.5,
                radius: 0.3,
            },
            0.5,
        ),
    ];
    let errors = euc_physics::query_errors();
    for yaw in YAWS {
        let floor = faces(yaw).swap_remove(3);
        for (label, shape, down) in &probes {
            for gap in OVERLAP_GAPS.into_iter().chain([-0.2]) {
                if gap < 0.0 || gap >= 1e-2 {
                    assert!(
                        !overlap_wrong(&floor, shape, (0.0, *down), gap),
                        "{label} at {yaw}°, gap {gap}"
                    );
                }
            }
        }
    }
    assert_eq!(
        euc_physics::query_errors(),
        errors,
        "a pair query was refused"
    );
}

/// The table for `ci-logs/phys24-entry-points.md`:
/// `cargo test -p euc_physics --test entry_points -- --ignored --nocapture`.
#[test]
#[ignore = "measurement: prints PHYS-24's C8 table"]
fn entry_point_table() {
    println!("Projectile sweeps: 3 yaws, 5 angles (1°, 5°, 30°, 60°, 90° off the face).");
    println!();
    println!("| Projectile sweep | Start gaps | Cases | Missed | Worst stop short of the face (m) | Worst past the face (m) | Worst normal error (°) |");
    println!("|---|---|---|---|---|---|---|");
    let asks = [
        Ask::Projectile,
        Ask::SweepBall,
        Ask::Sweep,
        Ask::RayExact,
        Ask::Raycast,
    ];
    for (ask, (gaps, name)) in asks.into_iter().flat_map(|a| {
        [
            (a, (&FAR_GAPS[..], "0.01 to 1 m")),
            (a, (&NEAR_GAPS[..], "1e-4 to 2e-3 m")),
        ]
    }) {
        for (label, row) in sweep_rows(ask, gaps, &ANGLES) {
            println!(
                "| {ask:?}, {label} | {name} | {} | {} | {:.2e} | {:.2e} | {:.3} |",
                row.cases, row.missed, row.short, row.through, row.deg
            );
        }
    }
    println!();
    println!("Projectile sweeps by angle, every shape, radius and yaw, from 0.01 to 1 m:");
    println!();
    println!("| Angle off the face | Worst stop short (m) | Worst past (m) |");
    println!("|---|---|---|");
    for angle in ANGLES {
        let (mut short, mut through) = (0.0f64, 0.0f64);
        for (_, row) in sweep_rows(Ask::Projectile, &FAR_GAPS, &[angle]) {
            short = short.max(row.short);
            through = through.max(row.through);
        }
        println!("| {angle}° | {short:.2e} | {through:.2e} |");
    }
    println!();
    let ball = (ShapeRef::sphere(0.33), (0.33, 0.33));
    let (capsule, reach) = probe();
    for (name, shape, reach) in [
        ("step-up probe capsule", &capsule, reach),
        ("ball r = 0.33 m", &ball.0, ball.1),
    ] {
        println!("| Overlap, {name} | Gap (m) | Wrong of 3 yaws |");
        println!("|---|---|---|");
        for kind in 0..4 {
            for gap in OVERLAP_GAPS {
                let mut wrong = 0;
                let mut label = "";
                for yaw in YAWS {
                    let face = faces(yaw).swap_remove(kind);
                    label = face.label;
                    wrong += u32::from(overlap_wrong(&face, shape, reach, gap));
                }
                println!("| {label} | {gap:+e} | {wrong} |");
            }
        }
        println!();
    }
}
