//! PHYS-32's unit bars (R31(c) of `reviews/phys25-prb-measurement-plan-review.md`): the precise
//! mode against an independent `f64` reference and the central-difference gradient of its gap.
//!
//! The reference is written here and calls nothing in `local_frame`. It takes the signed distance
//! from a point to a box, a hull (its faces as triangles and its planes), a triangle or a
//! segment, and minimises it along the capsule's core segment by golden section. That works
//! because the distance to a convex set is convex along a segment. Rotations are normalised in
//! `f64`.
//!
//! `phys32_bars` runs 10⁵ queries per class and is `#[ignore]`d as a measurement (run it with
//! `--ignored --nocapture` in release). `phys32_bars_quick` runs the same code on 2,000 queries
//! per class in the suite.

use super::precise::{self, Feature};
use rapier3d::math::{Pose, Rotation, Vector};
use rapier3d::parry::shape::{Capsule, ConvexPolyhedron, Cuboid, HeightField, Shape, TriMesh};
use rapier3d::parry::utils::Array2;

type P = [f64; 3];

fn add(a: P, b: P) -> P {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}
fn sub(a: P, b: P) -> P {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn mul(a: P, k: f64) -> P {
    [a[0] * k, a[1] * k, a[2] * k]
}
fn dot(a: P, b: P) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn cross(a: P, b: P) -> P {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}
fn len(a: P) -> f64 {
    dot(a, a).sqrt()
}
fn pd(v: Vector) -> P {
    [f64::from(v.x), f64::from(v.y), f64::from(v.z)]
}

/// A pose in `f64`, its rotation normalised.
#[derive(Clone, Copy)]
struct Xf {
    m: [[f64; 3]; 3],
    t: P,
}

impl Xf {
    fn of(pose: &Pose) -> Self {
        let q = pose.rotation;
        let (mut x, mut y, mut z, mut w) = (
            f64::from(q.x),
            f64::from(q.y),
            f64::from(q.z),
            f64::from(q.w),
        );
        let n = (x * x + y * y + z * z + w * w).sqrt();
        (x, y, z, w) = (x / n, y / n, z / n, w / n);
        let m = [
            [
                1.0 - 2.0 * (y * y + z * z),
                2.0 * (x * y - z * w),
                2.0 * (x * z + y * w),
            ],
            [
                2.0 * (x * y + z * w),
                1.0 - 2.0 * (x * x + z * z),
                2.0 * (y * z - x * w),
            ],
            [
                2.0 * (x * z - y * w),
                2.0 * (y * z + x * w),
                1.0 - 2.0 * (x * x + y * y),
            ],
        ];
        Xf {
            m,
            t: pd(pose.translation),
        }
    }
    fn apply(&self, v: P) -> P {
        add([0, 1, 2].map(|i| dot(self.m[i], v)), self.t)
    }
    fn inv(&self, v: P) -> P {
        let d = sub(v, self.t);
        [0, 1, 2].map(|j| (0..3).map(|i| self.m[i][j] * d[i]).sum())
    }
}

/// The closest point of triangle `a b c` to `p` (Ericson, 5.1.5).
fn closest_on_triangle(p: P, a: P, b: P, c: P) -> P {
    let (ab, ac, ap) = (sub(b, a), sub(c, a), sub(p, a));
    let (d1, d2) = (dot(ab, ap), dot(ac, ap));
    if d1 <= 0.0 && d2 <= 0.0 {
        return a;
    }
    let bp = sub(p, b);
    let (d3, d4) = (dot(ab, bp), dot(ac, bp));
    if d3 >= 0.0 && d4 <= d3 {
        return b;
    }
    let vc = d1 * d4 - d3 * d2;
    if vc <= 0.0 && d1 >= 0.0 && d3 <= 0.0 {
        return add(a, mul(ab, d1 / (d1 - d3)));
    }
    let cp = sub(p, c);
    let (d5, d6) = (dot(ab, cp), dot(ac, cp));
    if d6 >= 0.0 && d5 <= d6 {
        return c;
    }
    let vb = d5 * d2 - d1 * d6;
    if vb <= 0.0 && d2 >= 0.0 && d6 <= 0.0 {
        return add(a, mul(ac, d2 / (d2 - d6)));
    }
    let va = d3 * d6 - d5 * d4;
    if va <= 0.0 && (d4 - d3) >= 0.0 && (d5 - d6) >= 0.0 {
        let w = (d4 - d3) / ((d4 - d3) + (d5 - d6));
        return add(b, mul(sub(c, b), w));
    }
    let denom = 1.0 / (va + vb + vc);
    add(a, add(mul(ab, vb * denom), mul(ac, vc * denom)))
}

/// A part as the reference sees it, in world axes.
enum Ref {
    Cuboid {
        half: P,
        xf: Xf,
    },
    Hull {
        tris: Vec<[P; 3]>,
        planes: Vec<(P, f64)>,
    },
    Triangle([P; 3]),
    Segment {
        a: P,
        b: P,
        r: f64,
    },
}

impl Ref {
    /// Distance from `p` (outside the part).
    fn dist(&self, p: P) -> f64 {
        match self {
            Ref::Cuboid { half, xf } => {
                let l = xf.inv(p);
                let o = [0, 1, 2].map(|i| (l[i].abs() - half[i]).max(0.0));
                len(o)
            }
            Ref::Hull { tris, planes } => {
                if planes.iter().all(|(n, o)| dot(*n, p) - o <= 0.0) {
                    return 0.0;
                }
                tris.iter()
                    .map(|t| len(sub(p, closest_on_triangle(p, t[0], t[1], t[2]))))
                    .fold(f64::INFINITY, f64::min)
            }
            Ref::Triangle(t) => len(sub(p, closest_on_triangle(p, t[0], t[1], t[2]))),
            Ref::Segment { a, b, r } => {
                let ab = sub(*b, *a);
                let s = (dot(sub(p, *a), ab) / dot(ab, ab).max(1e-300)).clamp(0.0, 1.0);
                len(sub(p, add(*a, mul(ab, s)))) - r
            }
        }
    }

    /// The gap from the segment `a`–`b` with radius `r`: the distance minimised along the
    /// segment by golden section.
    fn gap(&self, a: P, b: P, r: f64) -> f64 {
        let at = |s: f64| self.dist(add(a, mul(sub(b, a), s)));
        let g = 0.5 * (5f64.sqrt() - 1.0);
        let (mut lo, mut hi) = (0.0f64, 1.0f64);
        let (mut x1, mut x2) = (hi - g * (hi - lo), lo + g * (hi - lo));
        let (mut f1, mut f2) = (at(x1), at(x2));
        for _ in 0..90 {
            if f1 <= f2 {
                hi = x2;
                x2 = x1;
                f2 = f1;
                x1 = hi - g * (hi - lo);
                f1 = at(x1);
            } else {
                lo = x1;
                x1 = x2;
                f1 = f2;
                x2 = lo + g * (hi - lo);
                f2 = at(x2);
            }
        }
        at(0.5 * (lo + hi)).min(at(0.0)).min(at(1.0)) - r
    }
}

fn hull_of(points: &[P]) -> Ref {
    let mut tris = Vec::new();
    let mut planes: Vec<(P, f64)> = Vec::new();
    let c = mul(
        points.iter().fold([0.0; 3], |s, p| add(s, *p)),
        1.0 / points.len() as f64,
    );
    for i in 0..points.len() {
        for j in i + 1..points.len() {
            for k in j + 1..points.len() {
                let (a, b, cc) = (points[i], points[j], points[k]);
                let mut n = cross(sub(b, a), sub(cc, a));
                let l = len(n);
                if l < 1e-9 {
                    continue;
                }
                n = mul(n, 1.0 / l);
                if dot(n, sub(c, a)) > 0.0 {
                    n = mul(n, -1.0);
                }
                let o = dot(n, a);
                if points.iter().all(|p| dot(n, *p) - o <= 1e-9) {
                    tris.push([a, b, cc]);
                    planes.push((n, o));
                }
            }
        }
    }
    Ref::Hull { tris, planes }
}

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> f64 {
        self.0 = self
            .0
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        (self.0 >> 11) as f64 / (1u64 << 53) as f64
    }
    fn sym(&mut self) -> f64 {
        2.0 * self.next() - 1.0
    }
    fn unit(&mut self) -> P {
        loop {
            let v = [self.sym(), self.sym(), self.sym()];
            let l = len(v);
            if l > 0.1 && l <= 1.0 {
                return mul(v, 1.0 / l);
            }
        }
    }
}

const HH: f32 = 0.5;
const R: f32 = 0.35;
const ORIGINS: [f64; 6] = [0.0, 100.0, 250.0, 500.0, 1000.0, 1088.0];
/// The `f32` floor on the reported normal (R30): about 2·2⁻²⁴·√3.
const FLOOR: f64 = 2.1e-7;

#[derive(Default)]
struct Tally {
    n: u64,
    uncertified: u64,
    angle_fails: u64,
    lo_fails: u64,
    worst_theta: f64,
    worst_d: f64,
    worst_lo: f64,
    worst_excess: f64,
    features: [u64; 3],
    nanos: u128,
    /// The default mode's time on the same queries (`core_contact`, the whole shape).
    default_nanos: u128,
}

/// One class: `make(rng, origin)` gives the shape, its pose, the part, and its reference; the
/// capsule is put at a random gap from 1e-4 to 0.5 m from it in a random direction.
/// One case of a class: the shape, its pose, the part, its reference and a point near it.
type Case = (Box<dyn Shape>, Pose, Option<u32>, Ref, P);

fn run_class(name: &str, per_class: u64, seed: u64, make: &dyn Fn(&mut Rng, f64) -> Case) -> Tally {
    let mut rng = Rng(seed);
    let mut t = Tally::default();
    let capsule = Capsule::new_y(HH, R);
    while t.n < per_class {
        let origin = ORIGINS[(t.n % ORIGINS.len() as u64) as usize];
        let (shape, pose2, part, rf, near) = make(&mut rng, origin);
        // A capsule centre about `want` from the part, found along a random direction from a
        // point near it, then measured by the reference.
        let want = 1e-4 + 0.5 * rng.next() * rng.next();
        let dir = rng.unit();
        let tilt = Rotation::from_axis_angle(
            Vector::new(rng.sym() as f32, rng.sym() as f32, rng.sym() as f32)
                .normalize_or(Vector::Y),
            (rng.next() * 0.6) as f32,
        );
        let centre_of = |k: f64| add(near, mul(dir, k));
        // Push out until the reference gap reaches `want` (the gap grows along `dir` once outside).
        let seg = |c: P| {
            let xf = Xf::of(&Pose::from_parts(Vector::ZERO, tilt));
            let a = add(c, xf.apply(pd(capsule.segment.a)));
            let b = add(c, xf.apply(pd(capsule.segment.b)));
            (a, b)
        };
        let (mut lo, mut hi) = (0.0f64, 4.0f64);
        for _ in 0..80 {
            let m = 0.5 * (lo + hi);
            let (a, b) = seg(centre_of(m));
            if rf.gap(a, b, f64::from(R)) < want {
                lo = m;
            } else {
                hi = m;
            }
        }
        let c = centre_of(hi);
        let cf = Vector::new(c[0] as f32, c[1] as f32, c[2] as f32);
        let at = Pose::from_parts(cf, tilt);
        let (a, b) = seg(pd(cf));
        let d_ref = rf.gap(a, b, f64::from(R));
        if !(1e-5..=0.6).contains(&d_ref) {
            continue;
        }
        let start = euc_kernel::Stopwatch::start();
        let got = precise::contact(&at, &capsule, &pose2, &*shape, part);
        t.nanos += start.elapsed().as_nanos();
        let start = euc_kernel::Stopwatch::start();
        let _ = std::hint::black_box(crate::query::core_contact(
            &at,
            &capsule,
            &pose2,
            &*shape,
            d_ref as f32 + 0.1,
        ));
        t.default_nanos += start.elapsed().as_nanos();
        t.n += 1;
        let Some(got) = got else {
            println!("{name} origin {origin}: no certificate at gap {d_ref:.6e}");
            t.uncertified += 1;
            continue;
        };
        // The gradient of the reference gap in the capsule's position.
        let h = 1e-6;
        let mut grad = [0.0; 3];
        for (k, g) in grad.iter_mut().enumerate() {
            let mut e = [0.0; 3];
            e[k] = h;
            let (ap, bp) = (add(a, e), add(b, e));
            let (am, bm) = (sub(a, e), sub(b, e));
            *g = (rf.gap(ap, bp, f64::from(R)) - rf.gap(am, bm, f64::from(R))) / (2.0 * h);
        }
        let gl = len(grad);
        let angle = (dot(got.normal, grad) / gl).clamp(-1.0, 1.0).acos();
        if angle > got.theta + FLOOR {
            t.angle_fails += 1;
            if t.angle_fails <= 5 {
                println!(
                    "{name} origin {origin}: angle {angle:.3e} > θ {:.3e} at gap {d_ref:.6e}",
                    got.theta
                );
            }
        }
        t.worst_excess = t.worst_excess.max(angle - got.theta);
        // The reference works in world coordinates, so its own rounding is a few ulps of the
        // largest coordinate (about 1.5e-11 m at 1 km): a d_lo above d_ref by less than that
        // is the reference's error, not the certificate's.
        let ref_eps =
            64.0 * f64::EPSILON * a.iter().chain(b.iter()).fold(1.0f64, |m, x| m.max(x.abs()));
        if got.dist_lo > d_ref + ref_eps {
            t.lo_fails += 1;
            if t.lo_fails <= 5 {
                println!(
                    "{name} origin {origin}: d_lo {:.9e} > d_ref {d_ref:.9e}",
                    got.dist_lo
                );
            }
        }
        if got.theta > 2e-6 && got.theta > t.worst_theta {
            println!(
                "{name} origin {origin}: θ {:.3e} at gap {d_ref:.6e}, feature {:?}",
                got.theta, got.feature
            );
        }
        t.worst_theta = t.worst_theta.max(got.theta);
        t.worst_d = t.worst_d.max((f64::from(got.dist) - d_ref).abs());
        t.worst_lo = t.worst_lo.max(d_ref - got.dist_lo);
        t.features[match got.feature {
            Feature::Vertex => 0,
            Feature::Edge => 1,
            Feature::Face => 2,
        }] += 1;
    }
    println!(
        "| {name} | {} | {} | {} | {} | {:.3e} | {:.3e} | {:.3e} | {:.3e} | {}/{}/{} | {:.0} | {:.0} |",
        t.n,
        t.uncertified,
        t.angle_fails,
        t.lo_fails,
        t.worst_theta,
        t.worst_excess,
        t.worst_d,
        t.worst_lo,
        t.features[0],
        t.features[1],
        t.features[2],
        t.nanos as f64 / t.n.max(1) as f64,
        t.default_nanos as f64 / t.n.max(1) as f64
    );
    t
}

fn v32(p: P) -> Vector {
    Vector::new(p[0] as f32, p[1] as f32, p[2] as f32)
}

/// Every class at `per_class` queries: the table, and the bars.
fn bars(per_class: u64) {
    type Make = Box<dyn Fn(&mut Rng, f64) -> Case>;
    let classes: Vec<(&str, Make)> = vec![
        (
            "triangle",
            Box::new(|rng: &mut Rng, origin: f64| {
                // A triangle of 0.2 to 3 m whose own mesh origin is `origin` away, on a diagonal.
                let base = [origin / 2f64.sqrt(), 0.0, origin / 2f64.sqrt()];
                let s = 0.2 + 2.8 * rng.next();
                let p = [0; 3].map(|_| add(base, mul([rng.sym(), 0.3 * rng.sym(), rng.sym()], s)));
                let mesh =
                    TriMesh::new(p.iter().map(|q| v32(*q)).collect(), vec![[0, 1, 2]]).unwrap();
                let t = mesh.triangle(0);
                let rf = Ref::Triangle([pd(t.a), pd(t.b), pd(t.c)]);
                let w = [rng.next(), rng.next(), rng.next()];
                let ws = w[0] + w[1] + w[2];
                let near = [0, 1, 2]
                    .map(|i| (pd(t.a)[i] * w[0] + pd(t.b)[i] * w[1] + pd(t.c)[i] * w[2]) / ws);
                (
                    Box::new(mesh) as Box<dyn Shape>,
                    Pose::IDENTITY,
                    Some(0),
                    rf,
                    near,
                )
            }),
        ),
        (
            "field triangle",
            Box::new(|rng: &mut Rng, origin: f64| {
                // An 8 × 8 rough field of 1.75 m cells, its origin `origin` from the contact.
                let heights: Vec<f32> = (0..64).map(|_| (rng.next() * 0.6) as f32).collect();
                let field =
                    HeightField::new(Array2::new(8, 8, heights), Vector::new(14.0, 1.0, 14.0));
                let pose2 = Pose::from_translation(Vector::new(
                    (origin / 2f64.sqrt()) as f32,
                    0.0,
                    (origin / 2f64.sqrt()) as f32,
                ));
                let id = (rng.next() * 98.0) as u32;
                let Some(t) = field.triangle_at_id(id) else {
                    let t = field.triangle_at_id(0).unwrap();
                    let xf = Xf::of(&pose2);
                    let tri = [pd(t.a), pd(t.b), pd(t.c)].map(|p| xf.apply(p));
                    let near = mul(add(add(tri[0], tri[1]), tri[2]), 1.0 / 3.0);
                    return (
                        Box::new(field) as Box<dyn Shape>,
                        pose2,
                        Some(0),
                        Ref::Triangle(tri),
                        near,
                    );
                };
                let xf = Xf::of(&pose2);
                let tri = [pd(t.a), pd(t.b), pd(t.c)].map(|p| xf.apply(p));
                let near = mul(add(add(tri[0], tri[1]), tri[2]), 1.0 / 3.0);
                (
                    Box::new(field) as Box<dyn Shape>,
                    pose2,
                    Some(id),
                    Ref::Triangle(tri),
                    near,
                )
            }),
        ),
        (
            "cuboid",
            Box::new(|rng: &mut Rng, origin: f64| {
                let half = [
                    0.05 + 3.0 * rng.next(),
                    0.05 + 3.0 * rng.next(),
                    0.05 + 3.0 * rng.next(),
                ];
                let rot = Rotation::from_axis_angle(
                    Vector::new(rng.sym() as f32, rng.sym() as f32, rng.sym() as f32)
                        .normalize_or(Vector::Y),
                    (rng.next() * 3.1) as f32,
                );
                let pose2 =
                    Pose::from_parts(Vector::new(origin as f32, 0.5, -0.3 * origin as f32), rot);
                let b = Cuboid::new(v32(half));
                let xf = Xf::of(&pose2);
                let near = xf.apply([0, 1, 2].map(|i| rng.sym() * half[i]));
                (
                    Box::new(b) as Box<dyn Shape>,
                    pose2,
                    None,
                    Ref::Cuboid {
                        half: pd(b.half_extents),
                        xf,
                    },
                    near,
                )
            }),
        ),
        (
            "hull",
            Box::new(|rng: &mut Rng, origin: f64| {
                let s = 0.2 + 2.0 * rng.next();
                let pts: Vec<Vector> = (0..10)
                    .map(|_| v32(mul(rng.unit(), s * (0.5 + 0.5 * rng.next()))))
                    .collect();
                let hull = ConvexPolyhedron::from_convex_hull(&pts).unwrap();
                let rot = Rotation::from_axis_angle(
                    Vector::new(rng.sym() as f32, rng.sym() as f32, rng.sym() as f32)
                        .normalize_or(Vector::Y),
                    (rng.next() * 3.1) as f32,
                );
                let pose2 =
                    Pose::from_parts(Vector::new(-(origin as f32), 0.2, 0.7 * origin as f32), rot);
                let xf = Xf::of(&pose2);
                let world: Vec<P> = hull.points().iter().map(|p| xf.apply(pd(*p))).collect();
                let near = mul(
                    world.iter().fold([0.0; 3], |s, p| add(s, *p)),
                    1.0 / world.len() as f64,
                );
                (
                    Box::new(hull) as Box<dyn Shape>,
                    pose2,
                    None,
                    hull_of(&world),
                    near,
                )
            }),
        ),
        (
            "capsule",
            Box::new(|rng: &mut Rng, origin: f64| {
                let c = Capsule::new_y(
                    (0.1 + 0.9 * rng.next()) as f32,
                    (0.1 + 0.4 * rng.next()) as f32,
                );
                let rot = Rotation::from_axis_angle(
                    Vector::new(rng.sym() as f32, rng.sym() as f32, rng.sym() as f32)
                        .normalize_or(Vector::Y),
                    (rng.next() * 3.1) as f32,
                );
                let pose2 = Pose::from_parts(
                    Vector::new(0.6 * origin as f32, 1.0, origin as f32 * 0.8),
                    rot,
                );
                let xf = Xf::of(&pose2);
                let rf = Ref::Segment {
                    a: xf.apply(pd(c.segment.a)),
                    b: xf.apply(pd(c.segment.b)),
                    r: f64::from(c.radius),
                };
                (Box::new(c) as Box<dyn Shape>, pose2, None, rf, xf.t)
            }),
        ),
    ];
    println!("| class | queries | uncertified | angle over θ + floor | d_lo over d_ref | max θ (rad) | max (angle − θ) | max |d − d_ref| | max (d_ref − d_lo) | vertex/edge/face | ns per query | default mode ns |");
    println!("|---|---|---|---|---|---|---|---|---|---|---|---|");
    let mut fails = Vec::new();
    for (k, (name, make)) in classes.iter().enumerate() {
        let t = run_class(name, per_class, 0x32_0000 + k as u64, &**make);
        if t.angle_fails > 0 || t.lo_fails > 0 {
            fails.push(format!(
                "{name}: soundness ({} angle, {} d_lo)",
                t.angle_fails, t.lo_fails
            ));
        }
        if t.worst_theta > 2e-6 || t.worst_d > 1e-7 || t.worst_lo > 2e-7 {
            fails.push(format!(
                "{name}: tightness (θ {:.3e}, |d − d_ref| {:.3e}, d_ref − d_lo {:.3e})",
                t.worst_theta, t.worst_d, t.worst_lo
            ));
        }
        if t.uncertified > 0 {
            fails.push(format!(
                "{name}: {} queries without a certificate",
                t.uncertified
            ));
        }
    }
    assert!(fails.is_empty(), "R31(c) bars: {fails:#?}");
}

#[test]
fn phys32_bars_quick() {
    bars(2_000);
}

#[test]
#[ignore = "a measurement: 10⁵ queries per class, run in release"]
fn phys32_bars() {
    bars(100_000);
}

#[test]
fn a_flat_face_gives_its_normal_and_a_tight_certificate() {
    let b = Cuboid::new(Vector::new(2.0, 0.5, 2.0));
    let pose2 = Pose::from_translation(Vector::new(500.0, 0.0, -300.0));
    let capsule = Capsule::new_y(HH, R);
    let at = Pose::from_translation(Vector::new(500.3, 0.5 + HH + R + 0.02, -300.1));
    let c = precise::contact(&at, &capsule, &pose2, &b, None).expect("certified");
    assert!((f64::from(c.dist) - 0.02).abs() < 1e-6, "{c:?}");
    assert!(
        c.dist_lo <= f64::from(c.dist) && f64::from(c.dist) - c.dist_lo < 2e-7,
        "{c:?}"
    );
    assert!(c.theta < 2e-6, "{c:?}");
    assert!((c.normal[1] - 1.0).abs() < 1e-12, "{c:?}");
    assert_eq!(c.feature, Feature::Face);
    // The witness is on the top face, under the capsule.
    assert!(
        (c.point.y - 0.5).abs() < 1e-5 && (c.point.x - 500.3).abs() < 1e-3,
        "{c:?}"
    );
}
