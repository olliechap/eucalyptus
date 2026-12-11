//! The grader of PHYS-25 PR B's rows (R79(4) of `reviews/phys25-prb-measurement-plan-review.md`):
//! independent `f64` code written here (Q3). Signed distance from a point to a box, a hull (its
//! faces as triangles and its planes), a triangle, a capsule and a segment, minimised along the
//! capsule's core segment by golden section (the distance to a convex set is convex along a
//! segment), with the normalised rotation in `f64`. Nothing here calls `local_frame`. Tests only.

#![allow(clippy::type_complexity)]

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

use euc_math::{DVec3, Quat, Vec3, WorldPos};
use rapier3d::math::{Pose, Vector};
use rapier3d::parry::shape::{Capsule, Shape};

use super::mover::{self, Sample, Stop, TAU};
use super::{CharacterShape, Ctx, MoveSettings};
use crate::query::{QueryEntry, QueryFilter, SceneQuery};
use crate::{BodyDesc, ColliderDesc, PhysicsWorld, PhysicsWorldDesc, ShapeRef};

pub(crate) type P = [f64; 3];

pub(crate) fn add(a: P, b: P) -> P {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}
pub(crate) fn sub(a: P, b: P) -> P {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
pub(crate) fn mul(a: P, k: f64) -> P {
    [a[0] * k, a[1] * k, a[2] * k]
}
pub(crate) fn dot(a: P, b: P) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
pub(crate) fn cross(a: P, b: P) -> P {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}
pub(crate) fn len(a: P) -> f64 {
    dot(a, a).sqrt()
}
pub(crate) fn pd(v: Vector) -> P {
    [f64::from(v.x), f64::from(v.y), f64::from(v.z)]
}

/// A rigid transform in `f64`: the rotation normalised in `f64` (#443's F1).
#[derive(Clone, Copy, Debug)]
pub(crate) struct Xf {
    m: [[f64; 3]; 3],
    t: P,
}

impl Xf {
    pub(crate) fn of(pose: &Pose) -> Self {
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
    pub(crate) fn rot(&self, v: P) -> P {
        [0, 1, 2].map(|i| dot(self.m[i], v))
    }
    pub(crate) fn apply(&self, v: P) -> P {
        add(self.rot(v), self.t)
    }
    pub(crate) fn inv(&self, v: P) -> P {
        let d = sub(v, self.t);
        [0, 1, 2].map(|j| (0..3).map(|i| self.m[i][j] * d[i]).sum())
    }
}

/// The closest point of triangle `a b c` to `p` (Ericson, 5.1.5).
pub(crate) fn closest_on_triangle(p: P, a: P, b: P, c: P) -> P {
    let ab = sub(b, a);
    let ac = sub(c, a);
    let ap = sub(p, a);
    let d1 = dot(ab, ap);
    let d2 = dot(ac, ap);
    if d1 <= 0.0 && d2 <= 0.0 {
        return a;
    }
    let bp = sub(p, b);
    let d3 = dot(ab, bp);
    let d4 = dot(ac, bp);
    if d3 >= 0.0 && d4 <= d3 {
        return b;
    }
    let vc = d1 * d4 - d3 * d2;
    if vc <= 0.0 && d1 >= 0.0 && d3 <= 0.0 {
        return add(a, mul(ab, d1 / (d1 - d3)));
    }
    let cp = sub(p, c);
    let d5 = dot(ab, cp);
    let d6 = dot(ac, cp);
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
    let v = vb * denom;
    let w = vc * denom;
    add(a, add(mul(ab, v), mul(ac, w)))
}

/// A part as the grader sees it, in the query's frame.
#[derive(Clone, Debug)]
pub(crate) enum RefShape {
    Cuboid {
        half: P,
        xf: Xf,
    },
    /// A hull: its boundary triangles and outward planes `(n, offset)`.
    Hull {
        tris: Vec<[P; 3]>,
        planes: Vec<(P, f64)>,
    },
    /// One triangle of a mesh or height field: unsigned (a sheet).
    Triangle([P; 3]),
    Capsule {
        a: P,
        b: P,
        r: f64,
    },
}

impl RefShape {
    pub(crate) fn kind(&self) -> &'static str {
        match self {
            RefShape::Cuboid { .. } => "cuboid",
            RefShape::Hull { .. } => "hull",
            RefShape::Triangle(_) => "triangle",
            RefShape::Capsule { .. } => "capsule",
        }
    }

    /// Signed distance from `p`, and the unit normal out of the part at its nearest point.
    pub(crate) fn sdf(&self, p: P) -> (f64, P) {
        match self {
            RefShape::Cuboid { half, xf } => {
                let l = xf.inv(p);
                let q = [0, 1, 2].map(|i| l[i].abs() - half[i]);
                let outside = [0, 1, 2].map(|i| q[i].max(0.0));
                let o = len(outside);
                if o > 0.0 {
                    let c = [0, 1, 2].map(|i| l[i].clamp(-half[i], half[i]));
                    let n = mul(sub(l, c), 1.0 / o);
                    (o, xf.rot(n))
                } else {
                    let (i, m) = (0..3)
                        .map(|i| (i, q[i]))
                        .fold((0, f64::NEG_INFINITY), |b, x| if x.1 > b.1 { x } else { b });
                    let mut n = [0.0; 3];
                    n[i] = if l[i] >= 0.0 { 1.0 } else { -1.0 };
                    (m, xf.rot(n))
                }
            }
            RefShape::Hull { tris, planes } => {
                let (k, m) = planes
                    .iter()
                    .enumerate()
                    .map(|(k, (n, o))| (k, dot(*n, p) - o))
                    .fold((0, f64::NEG_INFINITY), |b, x| if x.1 > b.1 { x } else { b });
                if m <= 0.0 {
                    return (m, planes[k].0);
                }
                let mut best = (f64::INFINITY, [0.0; 3]);
                for t in tris {
                    let c = closest_on_triangle(p, t[0], t[1], t[2]);
                    let d = len(sub(p, c));
                    if d < best.0 {
                        best = (d, c);
                    }
                }
                (best.0, mul(sub(p, best.1), 1.0 / best.0))
            }
            RefShape::Triangle(t) => {
                let c = closest_on_triangle(p, t[0], t[1], t[2]);
                let d = len(sub(p, c));
                if d > 0.0 {
                    (d, mul(sub(p, c), 1.0 / d))
                } else {
                    let n = cross(sub(t[1], t[0]), sub(t[2], t[0]));
                    (0.0, mul(n, 1.0 / len(n)))
                }
            }
            RefShape::Capsule { a, b, r } => {
                let ab = sub(*b, *a);
                let s = (dot(sub(p, *a), ab) / dot(ab, ab).max(1e-300)).clamp(0.0, 1.0);
                let c = add(*a, mul(ab, s));
                let d = len(sub(p, c));
                (d - r, mul(sub(p, c), 1.0 / d.max(1e-300)))
            }
        }
    }

    /// The gap from an upright capsule (core `center ± hh·Y`, radius `r`) and the normal out of
    /// the part towards it, at the nearest pair.
    pub(crate) fn gap(&self, center: P, hh: f64, r: f64) -> (f64, P) {
        let (d, n, _) = self.gap_at(center, hh, r);
        (d, n)
    }

    /// The nearest feature to the capsule: "face", "edge", "vertex" or "round" (M1).
    pub(crate) fn feature(&self, center: P, hh: f64, r: f64) -> &'static str {
        let (_, _, p) = self.gap_at(center, hh, r);
        let pick = |k: usize| match k {
            0 | 1 => "face",
            2 => "edge",
            _ => "vertex",
        };
        match self {
            RefShape::Cuboid { half, xf } => {
                let l = xf.inv(p);
                pick((0..3).filter(|&i| l[i].abs() > half[i] - 1e-9).count())
            }
            RefShape::Hull { planes, .. } => pick(
                planes
                    .iter()
                    .filter(|(n, o)| dot(*n, p) - o > -1e-9)
                    .count(),
            ),
            RefShape::Triangle(t) => {
                let c = closest_on_triangle(p, t[0], t[1], t[2]);
                // Barycentric weights of the closest point.
                let (v0, v1, v2) = (sub(t[1], t[0]), sub(t[2], t[0]), sub(c, t[0]));
                let (d00, d01, d11, d20, d21) = (
                    dot(v0, v0),
                    dot(v0, v1),
                    dot(v1, v1),
                    dot(v2, v0),
                    dot(v2, v1),
                );
                let den = d00 * d11 - d01 * d01;
                let v = (d11 * d20 - d01 * d21) / den;
                let w = (d00 * d21 - d01 * d20) / den;
                let u = 1.0 - v - w;
                pick(1 + [u, v, w].iter().filter(|x| x.abs() < 1e-7).count())
            }
            RefShape::Capsule { .. } => "round",
        }
    }

    /// [`Self::gap`], with the point on the capsule's axis where it is reached.
    pub(crate) fn gap_at(&self, center: P, hh: f64, r: f64) -> (f64, P, P) {
        let a = sub(center, [0.0, hh, 0.0]);
        let b = add(center, [0.0, hh, 0.0]);
        let at = |s: f64| self.sdf(add(a, mul(sub(b, a), s))).0;
        let (mut lo, mut hi) = (0.0f64, 1.0f64);
        let g = 0.5 * (5f64.sqrt() - 1.0);
        let mut x1 = hi - g * (hi - lo);
        let mut x2 = lo + g * (hi - lo);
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
        let mut best = 0.5 * (lo + hi);
        for s in [0.0, 1.0] {
            if at(s) < at(best) {
                best = s;
            }
        }
        let p = add(a, mul(sub(b, a), best));
        let (d, n) = self.sdf(p);
        (d - r, n, p)
    }
}

fn hull_of(points: &[P]) -> RefShape {
    // Every triangle of points whose plane has all points on one side is a face piece (the
    // hulls here are small).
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
                    if !planes
                        .iter()
                        .any(|(m, mo)| len(sub(*m, n)) < 1e-9 && (mo - o).abs() < 1e-9)
                    {
                        planes.push((n, o));
                    }
                }
            }
        }
    }
    RefShape::Hull { tris, planes }
}

/// The grader's view of part `part` of `e`; `None` for a shape it does not model.
pub(crate) fn ref_shape(e: &QueryEntry, part: u32) -> Option<RefShape> {
    let xf = Xf::of(&e.pose);
    let shape: &dyn Shape = &*e.shape;
    let tri = |t: rapier3d::parry::shape::Triangle| {
        RefShape::Triangle([pd(t.a), pd(t.b), pd(t.c)].map(|p| xf.apply(p)))
    };
    if let Some(b) = shape.as_cuboid() {
        Some(RefShape::Cuboid {
            half: pd(b.half_extents),
            xf,
        })
    } else if let Some(h) = shape.as_convex_polyhedron() {
        let pts: Vec<P> = h.points().iter().map(|p| xf.apply(pd(*p))).collect();
        Some(hull_of(&pts))
    } else if let Some(m) = shape.as_trimesh() {
        Some(tri(m.triangle(part)))
    } else if let Some(f) = shape.as_heightfield() {
        Some(tri(f.triangle_at_id(part)?))
    } else {
        shape.as_capsule().map(|c| RefShape::Capsule {
            a: xf.apply(pd(c.segment.a)),
            b: xf.apply(pd(c.segment.b)),
            r: f64::from(c.radius),
        })
    }
}

/// The worst graded values, per (caller, shape kind, gap bucket).
#[derive(Clone, Debug, Default)]
pub(crate) struct Worst {
    pub n: u64,
    pub err: f64,
    pub deg: f64,
    pub at: String,
}

#[derive(Default)]
pub(crate) struct Grading {
    pub rows: BTreeMap<(&'static str, &'static str, &'static str), Worst>,
    pub ungraded: u64,
    pub label: String,
    pub hh: f64,
    pub r: f64,
    pub skin: f64,
    /// Per caller: the prediction distance graded up to.
    pub reach: [f64; 7],
    /// Failures of a bar, with their row.
    pub fails: Vec<String>,
    /// M1: (shape class, feature, distance from the collider's own origin (m), gap bucket) →
    /// (queries, worst |n − n_ref| (rad), worst |d − d_ref| (m)).
    pub m1: BTreeMap<(&'static str, &'static str, u32, &'static str), (u64, f64, f64, String)>,
    /// R17(a): per caller, the smallest and largest prediction seen, and the queries skipped as
    /// beyond the prediction (with how many of those returned `None`).
    pub predictions: [(f64, f64, u64, u64); 7],
    /// R163(3)(iv): parts the I1 screen passed, measured here at P: (graded, not modelled,
    /// under their threshold, the least margin over the threshold).
    pub screened: (u64, u64, u64, f64),
}

fn bucket(gap: f64, skin: f64) -> &'static str {
    let tau = f64::from(TAU);
    if gap < 0.0 {
        "inside"
    } else if gap < skin - 2.0 * tau {
        "0 to band"
    } else if gap <= skin + tau {
        "band"
    } else {
        "above band"
    }
}

pub(crate) fn install(g: Rc<RefCell<Grading>>) {
    let gs = Rc::clone(&g);
    gs.borrow_mut().screened.3 = f64::INFINITY;
    let hook: mover::Grader = Box::new(move |e, part, center, prediction, s| {
        let caller = mover::CALLER.with(std::cell::Cell::get) as usize;
        let s = Some(s);
        let mut g = g.borrow_mut();
        let Some(shape) = ref_shape(e, part) else {
            g.ungraded += 1;
            return;
        };
        let c64 = center;
        let (rg, rn) = shape.gap(c64, g.hh, g.r);
        // R17(a): graded up to the query's own prediction (a `None` beyond it is correct).
        let reach = f64::from(prediction) - 1e-6;
        {
            let pr = &mut g.predictions[caller];
            if pr.0 == 0.0 || f64::from(prediction) < pr.0 {
                pr.0 = f64::from(prediction);
            }
            pr.1 = pr.1.max(f64::from(prediction));
        }
        if rg > reach {
            let pr = &mut g.predictions[caller];
            pr.2 += 1;
            pr.3 += u64::from(s.is_none());
            return;
        }
        let kind = shape.kind();
        let b = bucket(rg, g.skin);
        let (err, deg) = match s {
            Some(s) => {
                let n = pd(s.n);
                let c = (dot(n, rn) / len(n).max(1e-300)).clamp(-1.0, 1.0);
                ((f64::from(s.d) - rg).abs(), c.acos().to_degrees())
            }
            None => (f64::INFINITY, 180.0),
        };
        let label = g.label.clone();
        let skin = g.skin;
        // M1: the normal and gap errors by class, feature, distance from the collider's own origin
        // and gap.
        if let Some(sm) = s {
            let feat = shape.feature(c64, g.hh, g.r);
            let o = pd(e.pose.translation);
            let dist = len(sub(c64, o));
            let bucket_m = [0u32, 100, 250, 500, 1000, 1088]
                .iter()
                .rev()
                .find(|&&b| dist + 50.0 >= f64::from(b))
                .copied()
                .unwrap_or(0);
            let class = if e.shape.as_heightfield().is_some() {
                "field triangle"
            } else if e.shape.as_trimesh().is_some() {
                "mesh triangle"
            } else {
                kind
            };
            let nn = pd(sm.n);
            let ne = len(sub(mul(nn, 1.0 / len(nn).max(1e-300)), rn));
            let (hh, r) = (g.hh, g.r);
            let m = g.m1.entry((class, feat, bucket_m, b)).or_default();
            m.0 += 1;
            if ne > m.1 {
                // R21: the worst query against a central-difference gradient of the f64 reference gap.
                let c0 = c64;
                let h = 1e-6;
                let mut grad = [0.0f64; 3];
                for (k, gk) in grad.iter_mut().enumerate() {
                    let mut cp = c0;
                    let mut cm = c0;
                    cp[k] += h;
                    cm[k] -= h;
                    *gk = (shape.gap(cp, hh, r).0 - shape.gap(cm, hh, r).0) / (2.0 * h);
                }
                let nu = mul(nn, 1.0 / len(nn).max(1e-300));
                let (_, _, ap) = shape.gap_at(c0, hh, r);
                let ax = (ap[1] - (c0[1] - hh)) / (2.0 * hh);
                m.3 = format!(
                    "{label}: center {c0:?} engine n {nu:.7?} ref n {rn:.7?} grad {grad:.7?} |n−grad| {:.3e} |ref−grad| {:.3e} |grad| {:.7} axis s {ax:.4} gap ref {rg:.7} engine {:.7}",
                    len(sub(nu, grad)),
                    len(sub(rn, grad)),
                    len(grad),
                    sm.d
                );
            }
            m.1 = m.1.max(ne);
            m.2 = m.2.max((f64::from(sm.d) - rg).abs());
        }
        let w = g.rows.entry((CALLERS[caller], kind, b)).or_default();
        w.n += 1;
        if err > w.err || deg > w.deg {
            w.at = format!("{label} gap {rg:.3e}");
        }
        w.err = w.err.max(err);
        w.deg = w.deg.max(deg);
        let band_stop = kind == "cuboid" && b == "band" && err > 1e-6;
        if err > 1e-5 || deg > 0.1 || band_stop {
            let _ = skin;
            g.fails.push(format!(
                "{} {kind} {b} {label}: gap {rg:.6e} err {err:.3e} normal {deg:.4}°",
                CALLERS[caller]
            ));
        }
    });
    mover::GRADER.with(|g| *g.borrow_mut() = Some(hook));
    let screen: mover::ScreenHook = Box::new(move |e, part, pose, thr| {
        let mut g = gs.borrow_mut();
        let Some(shape) = ref_shape(e, part) else {
            g.screened.1 += 1;
            return;
        };
        let (rg, _) = shape.gap(pd(pose), g.hh, g.r);
        let margin = rg - f64::from(thr);
        g.screened.0 += 1;
        g.screened.3 = g.screened.3.min(margin);
        // The reference gap's own f64 error is under 1e-12 at these offsets.
        if margin < -1e-9 {
            g.screened.2 += 1;
            let label = g.label.clone();
            g.fails.push(format!(
                "I1 screen {label}: screened at {pose:?}, gap {rg:.9e} under threshold {thr:.9e}"
            ));
        }
    });
    mover::SCREENED.with(|h| *h.borrow_mut() = Some(screen));
}

/// The callers by [`mover::CALLER`]'s index.
pub(crate) const CALLERS: [&str; 7] = [
    "move",
    "step raise",
    "step across",
    "step descent",
    "probe (was grounded)",
    "probe (snap)",
    "probe (grounded)",
];

pub(crate) fn uninstall() {
    mover::GRADER.with(|g| *g.borrow_mut() = None);
    mover::SCREENED.with(|h| *h.borrow_mut() = None);
}

pub(crate) fn print_grading(g: &Grading) {
    println!("| caller | shape | gap bucket | queries | worst |d err| (m) | worst normal (°) | worst at |");
    println!("|---|---|---|---|---|---|---|");
    for ((c, k, b), w) in &g.rows {
        println!(
            "| {c} | {k} | {b} | {} | {:.2e} | {:.4} | {} |",
            w.n, w.err, w.deg, w.at
        );
    }
    println!(
        "ungraded queries (shapes the grader does not model): {}",
        g.ungraded
    );
    println!("\n#### R17(a): predictions per caller");
    println!("| caller | smallest prediction (m) | largest (m) | queries beyond their prediction | of those, None |");
    println!("|---|---|---|---|---|");
    for (i, c) in CALLERS.iter().enumerate() {
        let p = g.predictions[i];
        if p.1 > 0.0 {
            println!("| {c} | {:.6} | {:.6} | {} | {} |", p.0, p.1, p.2, p.3);
        }
    }
    println!("\n#### M1: normal and gap error by class, feature, distance from the collider's origin, gap");
    println!("| class | feature | origin distance (m) | gap bucket | queries | worst |n − n_ref| (rad) | worst |d − d_ref| (m) |");
    println!("|---|---|---|---|---|---|---|");
    for ((c, f, d, b), (n, ne, de, _)) in &g.m1 {
        println!("| {c} | {f} | {d} | {b} | {n} | {ne:.3e} | {de:.3e} |");
    }
    println!("\n#### R21: the worst normal of each M1 row against a central-difference gradient (h = 1e-6 m) of the f64 reference gap");
    for ((c, f, d, b), (_, ne, _, w)) in &g.m1 {
        if *ne > 1e-5 {
            println!("{c} / {f} / {d} m / {b}: |n − n_ref| {ne:.3e}; {w}");
        }
    }
    println!(
        "R163(3)(iv): parts the I1 screen passed, measured at P: {} graded, {} not modelled, {} under their threshold, least margin {:.3e} m",
        g.screened.0, g.screened.1, g.screened.2, g.screened.3
    );
    println!("failures of a per-query bar: {}", g.fails.len());
    assert!(
        g.fails.is_empty(),
        "{} failures of a per-query bar",
        g.fails.len()
    );
    for f in g.fails.iter().take(20) {
        println!("  FAIL {f}");
    }
}

pub(crate) fn wp(x: f64, y: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(x, y, z))
}

/// A world with these fixed bodies.
pub(crate) fn world_of(bodies: &[(WorldPos, Quat, ShapeRef)]) -> PhysicsWorld {
    let mut w = PhysicsWorld::new(PhysicsWorldDesc {
        deterministic: true,
        ..PhysicsWorldDesc::default()
    })
    .unwrap();
    for (at, rot, shape) in bodies {
        let b = w
            .create_body(&BodyDesc {
                rotation: *rot,
                ..BodyDesc::fixed(*at)
            })
            .unwrap();
        w.attach_collider(b, &ColliderDesc::new(shape.clone()))
            .unwrap();
    }
    w
}

pub(crate) fn ctx_of<'a>(
    q: &'a SceneQuery,
    shape: &CharacterShape,
    settings: &MoveSettings,
) -> Ctx<'a> {
    let filter = QueryFilter {
        sensors: false,
        solids: true,
        ..QueryFilter::default()
    };
    Ctx {
        query: q,
        capsule: Capsule::new_y(shape.half_height, shape.radius),
        skin: shape.skin.max(1e-4),
        cos_max_slope: settings
            .max_slope_rad
            .clamp(0.0, std::f32::consts::FRAC_PI_2)
            .cos(),
        filter,
        near: super::mover::Near::default(),
    }
}

/// Every part of the scene's colliders, as the grader sees them.
pub(crate) fn all_parts(q: &SceneQuery, near: P, reach: f64) -> Vec<RefShape> {
    let mut out = Vec::new();
    let lo = Vector::new(
        (near[0] - reach) as f32,
        (near[1] - reach) as f32,
        (near[2] - reach) as f32,
    );
    let hi = Vector::new(
        (near[0] + reach) as f32,
        (near[1] + reach) as f32,
        (near[2] + reach) as f32,
    );
    let aabb = rapier3d::parry::bounding_volume::Aabb::new(lo, hi);
    for tree in q.trees() {
        for e in tree.by_aabb(&aabb) {
            let shape: &dyn Shape = &*e.shape;
            if shape.as_trimesh().is_some() || shape.as_heightfield().is_some() {
                let local = aabb.transform_by(&e.pose.inverse());
                let mut ids = Vec::new();
                crate::local_frame::composite::for_each_part(shape, &local, &mut |i, _| {
                    ids.push(i)
                });
                out.extend(ids.into_iter().filter_map(|i| ref_shape(e, i)));
            } else if let Some(s) = ref_shape(e, 0) {
                out.push(s);
            }
        }
    }
    out
}

/// The exact minimum gap over `parts` with the capsule at `center`.
pub(crate) fn min_gap(parts: &[RefShape], center: P, hh: f64, r: f64) -> f64 {
    parts
        .iter()
        .map(|p| p.gap(center, hh, r).0)
        .fold(f64::INFINITY, f64::min)
}

/// The exact `t_skin` of one part along the move: `None` when it does not fall below
/// `skin − τ` within `len`; else the first `t` where its gap is `skin` (0 inside the skin),
/// by bisection to 1e-9 m.
pub(crate) fn exact_t_skin(
    part: &RefShape,
    start: P,
    dir: P,
    l: f64,
    hh: f64,
    r: f64,
    skin: f64,
) -> Option<f64> {
    let g = |t: f64| part.gap(add(start, mul(dir, t)), hh, r).0;
    let level = skin - f64::from(TAU);
    // The minimum along the move (convex): golden section.
    let (mut lo, mut hi) = (0.0, l);
    for _ in 0..80 {
        let m1 = lo + (hi - lo) / 3.0;
        let m2 = hi - (hi - lo) / 3.0;
        if g(m1) <= g(m2) {
            hi = m2;
        } else {
            lo = m1;
        }
    }
    // Tangency (the mechanism's rule, on the exact gap): not approaching at 0, never triggers.
    let h = 1e-7;
    if (g(h) - g(0.0)) / h >= f64::from(mover::TANGENT) {
        return None;
    }
    let tmin = [0.5 * (lo + hi), 0.0, l]
        .into_iter()
        .min_by(|a, b| g(*a).total_cmp(&g(*b)))
        .unwrap();
    if g(tmin) >= level {
        return None;
    }
    if g(0.0) <= skin {
        return Some(0.0);
    }
    let (mut a, mut b) = (0.0, tmin);
    while b - a > 1e-10 {
        let m = 0.5 * (a + b);
        if g(m) > skin {
            a = m;
        } else {
            b = m;
        }
    }
    Some(0.5 * (a + b))
}

pub(crate) fn shapes() -> [(&'static str, CharacterShape); 2] {
    let s = CharacterShape::default();
    [
        ("standing", s),
        (
            "crouched",
            CharacterShape {
                half_height: 0.2,
                ..s
            },
        ),
    ]
}

/// Prints a stop or none.
pub(crate) fn fmt_stop(s: &Option<Stop<'_>>) -> String {
    match s {
        Some(s) => format!("t {:.7} d {:.7}", s.t, s.at.d),
        None => "none".into(),
    }
}

pub(crate) fn _sample_unused(_: Sample) {}

pub(crate) const OFFSETS: [f64; 4] = [0.0, 100.0, 1000.0, 1088.0];

/// The wall kinds of rows A and Q9, their face at x = `off` (local), z around `off`.
pub(crate) fn wall_bodies(kind: &str, off: f64) -> Vec<(WorldPos, Quat, ShapeRef)> {
    wall_bodies_yaw(kind, off, 0.0)
}

/// [`wall_bodies`] with the wall turned by `yaw` (radians) about the vertical through
/// (`off`, ·, `off`), the point its face passes through.
pub(crate) fn wall_bodies_yaw(kind: &str, off: f64, yaw: f64) -> Vec<(WorldPos, Quat, ShapeRef)> {
    let rot = Quat::from_axis_angle(Vec3::new(0.0, 1.0, 0.0), yaw as f32);
    let (c, s) = (yaw.cos(), yaw.sin());
    // R·(x, 0, z) = (x cos + z sin, 0, −x sin + z cos).
    let at = |x: f64, y: f64| wp(off + x * c, y, off - x * s);
    let floor = (
        wp(off, -0.5, off),
        Quat::IDENTITY,
        ShapeRef::cuboid(Vec3::new(60.0, 0.5, 60.0)),
    );
    let wall = match kind {
        "cuboid" => (
            at(0.5, 2.0),
            rot,
            ShapeRef::cuboid(Vec3::new(0.5, 2.0, 20.0)),
        ),
        "hull" => {
            let mut points = Vec::new();
            for &x in &[-0.5f32, 0.5] {
                for &y in &[-2.0f32, 2.0] {
                    for &z in &[-4.5f32, 4.5] {
                        points.push(Vec3::new(x, y, z));
                    }
                }
            }
            (at(0.5, 2.0), rot, ShapeRef::ConvexHull { points })
        }
        "trimesh" => {
            let (n, m, cell) = (10u32, 2u32, 2.0f32);
            let mut vertices = Vec::new();
            for i in 0..=m {
                for j in 0..=n {
                    vertices.push(Vec3::new(0.0, i as f32 * cell, -10.0 + j as f32 * cell));
                }
            }
            let id = |i: u32, j: u32| i * (n + 1) + j;
            let mut indices = Vec::new();
            for i in 0..m {
                for j in 0..n {
                    indices.push([id(i, j), id(i + 1, j + 1), id(i, j + 1)]);
                    indices.push([id(i, j), id(i + 1, j), id(i + 1, j + 1)]);
                }
            }
            (at(0.0, 0.0), rot, ShapeRef::TriMesh { vertices, indices })
        }
        _ => unreachable!(),
    };
    vec![floor, wall]
}

pub(crate) fn tagged_gaps(skin: f32) -> [(&'static str, f32); 6] {
    [
        ("0", 0.0),
        ("skin/2", 0.5 * skin),
        ("skin-tau", skin - TAU),
        ("skin-tau/2", skin - 0.5 * TAU),
        ("skin", skin),
        ("skin+tau", skin + TAU),
    ]
}

/// Adds one run's counters to a total.
pub(crate) fn add_counters(acc: &mut mover::MoverCounters, c: &mover::MoverCounters) {
    acc.advances += c.advances;
    acc.static_pushes += c.static_pushes;
    acc.steep_static_pushes += c.steep_static_pushes;
    acc.casts += c.casts;
    acc.queries += c.queries;
    acc.certified += c.certified;
    acc.face_clears += c.face_clears;
    acc.reused_lines += c.reused_lines;
    acc.screened += c.screened;
    acc.end_checks += c.end_checks;
    for i in 0..5 {
        acc.final_triggers[i] += c.final_triggers[i];
    }
    acc.rounds += c.rounds;
    acc.prefix_stops += c.prefix_stops;
    acc.fallbacks += c.fallbacks;
    acc.guard_fallbacks += c.guard_fallbacks;
    for i in 0..6 {
        acc.uncertified[i] += c.uncertified[i];
    }
    acc.probe_raises += c.probe_raises;
    acc.raise_blocked += c.raise_blocked;
    acc.probe_under_skin += c.probe_under_skin;
    acc.probe_overlap += c.probe_overlap;
    acc.start_pass_screened += c.start_pass_screened;
    acc.reused_faces += c.reused_faces;
    acc.pawn_start_overlaps += c.pawn_start_overlaps;
    acc.pawn_overlap_max_um = acc.pawn_overlap_max_um.max(c.pawn_overlap_max_um);
    for (a, b) in acc.by_class.iter_mut().zip(c.by_class) {
        for (x, y) in a.iter_mut().zip(b) {
            *x += y;
        }
    }
}

/// The counters' summary cells: final-check triggers by class, rounds, start fallbacks (guard),
/// prefix stops, queries (certified), uncertified by class, I1 screens and measurements.
pub(crate) fn r4(c: &mover::MoverCounters) -> String {
    format!(
        "{:?} | {} | {} ({}) | {} | {} ({}) | {:?} | {} / {}",
        c.final_triggers,
        c.rounds,
        c.fallbacks,
        c.guard_fallbacks,
        c.prefix_stops,
        c.queries,
        c.certified,
        c.uncertified,
        c.screened,
        c.end_checks
    )
}

/// A counter's total: itself, or the sum of its classes.
pub(crate) trait Total {
    fn total(&self) -> u64;
}

impl Total for u64 {
    fn total(&self) -> u64 {
        *self
    }
}

impl<const N: usize> Total for [u64; N] {
    fn total(&self) -> u64 {
        self.iter().sum()
    }
}

/// R79(5): a row run under the mover mutant `EUC_ROWS_MUTANT` (0 when unset), restored to 0 when
/// the row ends. A mutant is caught by a row whose bar then fails.
pub(crate) struct RowMutant;

impl RowMutant {
    pub(crate) fn from_env() -> Self {
        let m: u8 = std::env::var("EUC_ROWS_MUTANT")
            .ok()
            .and_then(|s| s.parse().ok())
            .unwrap_or(0);
        if m != 0 {
            println!("## mover mutant {m}");
        }
        mover::MUTANT.with(|c| c.set(m));
        mover::SCREEN_DIFF.with(|d| d.set(([0; 4], f64::INFINITY)));
        mover::GAMMA.with(|g| g.set(([0; 5], true, 0.0)));
        mover::EPSILON.with(|e| e.set([0; 2]));
        RowMutant
    }
}

impl Drop for RowMutant {
    fn drop(&mut self) {
        mover::MUTANT.with(|c| c.set(0));
        let (k, w) = mover::SCREEN_DIFF.with(std::cell::Cell::get);
        println!(
            "R163(4) screen differences: α (ρ(n_p) passed, the shift measures) {}, of them measured under the threshold {}, least margin {:.3e}; β (the shift passes, ρ(n_p) measured) with the bound at P under the threshold {}, over it {}",
            k[0], k[1], w, k[2], k[3]
        );
        let (g, _, most) = mover::GAMMA.with(std::cell::Cell::get);
        mover::GAMMA.with(|c| c.set(([0; 5], false, 0.0)));
        println!(
            "R168 gate stops against detection without the gate: the same stop {}, (γ) the same pose at another t {}, anything else {} (another pose {}, clear {}, a prefix's end {}); greatest t without the gate {:.3e}",
            g[0], g[1], g[2] + g[3] + g[4], g[2], g[3], g[4], most
        );
        let eps = mover::EPSILON.with(std::cell::Cell::get);
        println!(
            "R168 class (ε) with a raised budget (Addendum 22 (a)): placed at s0 {}, not {}",
            eps[0], eps[1]
        );
        // R175(3): every row is a bar on R168's gate. A gate stop at another pose than detection
        // without the gate would assign, or where it finds the part clear, fails the row (mutant
        // 45 is caught here). A prefix's end is reported (R168's class ε, argued in the PR).
        if !std::thread::panicking() {
            assert_eq!(
                eps[1], 0,
                "R168: a class (ε) stop a raised budget does not place at s0"
            );
            assert!(
                g[2] == 0 && g[3] == 0,
                "R168: a gate stop at another pose ({}) or on a clear part ({})",
                g[2],
                g[3]
            );
        }
    }
}
