//! PHYS-32: the core contact query's precise mode, with a certificate (R31 of
//! `reviews/phys25-prb-measurement-plan-review.md`, Addendum 4).
//!
//! The default query stops when its distance is good to its tolerance Δ. A closest-point iterate
//! that good in distance can be off by about √(2Δ/D) in direction at core distance D: 8.9e-4 rad
//! for a triangle whose gap agreed to 1e-7 (`ci-logs/phys25-prb-measure-m1-m5.log`). The default
//! normal meets its 0.1° contract. A caller that uses the normal as the gap's gradient in a
//! proof needs a bound on that error, and this mode gives one with every result.
//!
//! The capsule's core segment S and the part P are taken into P's own axes in `f64`, centred on
//! the segment, from the same `f32` inputs the default mode reads (the poses, the part's
//! vertices). GJK then runs on the Minkowski difference C = S − P, in `f64`, to a relative
//! tolerance of [`REL_TOL`]. Its final iterate v is a point of C (a convex combination of real
//! points of S and P). With L the least value of v̂·c over C, found from the two support
//! functions exactly, the closest point of C lies in the slab v̂·c ≥ L and within |v| of the
//! origin. That gives two bounds, both from convexity alone:
//! - the core distance is in [L, |v|], so the gap is at least `dist_lo` = L − pad − r;
//! - the angle between v̂ and the true closest direction (the gap's gradient in the capsule's
//!   position) is at most arccos(L/|v|), reported as `theta`.
//!
//! `pad` covers the `f64` rounding of these few operations on coordinates centred on the
//! segment. A part this mode does not cover, or a result with L ≤ 0 (touching or overlapping
//! cores), has no certificate and returns `None`; the caller falls back to bounds from values.
//!
//! Opt-in only: nothing on the default path calls it, so no default result moves (R33). The
//! module keeps to the local frame's rule: `+ − × ÷ sqrt` and conversions, no fused multiply-add;
//! `asin` is used once, on the certificate, and is rounded up by [`ANGLE_PAD`].

// Its caller is PHYS-25 PR B's mover, which lands after this WP; until then only the tests
// use it.
#![cfg_attr(not(test), allow(dead_code))]

use rapier3d::math::{Pose, Rotation, Vector};
use rapier3d::parry::shape::{Capsule, Shape};

use super::{add, cross, d, f, rotate, sub, D3};

/// GJK stops when |v| − L ≤ `REL_TOL`·|v|: the certificate's angle is then at most about
/// √(2·`REL_TOL`) ≈ 1.4e-7 rad. A proof constant (R31(e)), not a setting.
pub(crate) const REL_TOL: f64 = 1e-14;

/// Iterations before GJK gives up; the result is still certified, only looser.
const MAX_ITER: usize = 64;

/// Added to `theta` for the rounding of `asin` and `sqrt` (a few ulps of a value under 1e-3).
const ANGLE_PAD: f64 = 1e-15;

/// The closest feature of the part.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Feature {
    Vertex,
    Edge,
    Face,
}

/// A certified contact: the gap from the capsule's surface to the part's.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Certified {
    /// The gap, `f32`, as the default mode reports it.
    pub dist: f32,
    /// A certified lower bound on the true gap.
    pub dist_lo: f64,
    /// The unit normal out of the part towards the capsule, world axes, `f64`.
    pub normal: D3,
    /// A certified bound on the angle between `normal` and the gap's gradient, in radians.
    pub theta: f64,
    /// The witness on the part's surface, world.
    pub point: Vector,
    pub feature: Feature,
}

/// A convex part as points and a rounding radius: its support is the points' support.
struct Poly {
    pts: Vec<D3>,
    round: f64,
}

/// One vertex of the simplex: the point of C and where it came from.
#[derive(Clone, Copy)]
struct Vert {
    c: D3,
    s: usize,
    p: usize,
}

fn dot(a: D3, b: D3) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn scale(a: D3, k: f64) -> D3 {
    [a[0] * k, a[1] * k, a[2] * k]
}

fn norm(a: D3) -> f64 {
    dot(a, a).sqrt()
}

/// `shape` (or its part `part`) as points in its own axes, `f64`, or `None` for a shape the
/// mode does not cover. A compound part's points are moved into the compound's axes.
fn poly_of(shape: &dyn Shape, part: Option<u32>) -> Option<Poly> {
    if let Some(i) = part {
        if let Some(mesh) = shape.as_trimesh() {
            if i as usize >= mesh.indices().len() {
                return None;
            }
            let t = mesh.triangle(i);
            return Some(Poly {
                pts: vec![d(t.a), d(t.b), d(t.c)],
                round: 0.0,
            });
        }
        if let Some(field) = shape.as_heightfield() {
            let t = field.triangle_at_id(i)?;
            return Some(Poly {
                pts: vec![d(t.a), d(t.b), d(t.c)],
                round: 0.0,
            });
        }
        if let Some(compound) = shape.as_compound() {
            let (pose, child) = compound.shapes().get(i as usize)?;
            let mut p = poly_of(&**child, None)?;
            let t = d(pose.translation);
            for q in &mut p.pts {
                *q = add(rotate(pose.rotation, *q, false), t);
            }
            return Some(p);
        }
        if i != 0 {
            return None;
        }
    }
    if let Some(t) = shape.as_triangle() {
        return Some(Poly {
            pts: vec![d(t.a), d(t.b), d(t.c)],
            round: 0.0,
        });
    }
    if let Some(b) = shape.as_cuboid() {
        let h = d(b.half_extents);
        let mut pts = Vec::with_capacity(8);
        for k in 0..8 {
            pts.push([0, 1, 2].map(|i| if k >> i & 1 == 1 { h[i] } else { -h[i] }));
        }
        return Some(Poly { pts, round: 0.0 });
    }
    if let Some(h) = shape.as_convex_polyhedron() {
        return Some(Poly {
            pts: h.points().iter().map(|p| d(*p)).collect(),
            round: 0.0,
        });
    }
    if let Some(c) = shape.as_capsule() {
        return Some(Poly {
            pts: vec![d(c.segment.a), d(c.segment.b)],
            round: f64::from(c.radius),
        });
    }
    if let Some(b) = shape.as_ball() {
        return Some(Poly {
            pts: vec![[0.0; 3]],
            round: f64::from(b.radius),
        });
    }
    if let Some(s) = shape.as_round_cuboid() {
        let mut p = poly_of(&s.inner_shape, None)?;
        p.round += f64::from(s.border_radius);
        return Some(p);
    }
    if let Some(s) = shape.as_round_convex_polyhedron() {
        let mut p = poly_of(&s.inner_shape, None)?;
        p.round += f64::from(s.border_radius);
        return Some(p);
    }
    None
}

/// The index of the point of `pts` with the largest `u·p` (the first on a tie).
fn support(pts: &[D3], u: D3) -> usize {
    let mut best = 0;
    let mut bv = f64::NEG_INFINITY;
    for (i, p) in pts.iter().enumerate() {
        let v = dot(*p, u);
        if v > bv {
            bv = v;
            best = i;
        }
    }
    best
}

/// The point of segment `a`–`b` nearest the origin, with its weights.
fn seg_closest(a: D3, b: D3) -> (D3, [f64; 2]) {
    let e = sub(b, a);
    let ee = dot(e, e);
    let t = if ee > 0.0 {
        (-dot(a, e) / ee).clamp(0.0, 1.0)
    } else {
        0.0
    };
    (add(a, scale(e, t)), [1.0 - t, t])
}

/// The point of triangle `a b c` nearest the origin, with its barycentric weights, by the
/// triangle's Voronoi regions (Ericson, 5.1.5): robust where the normal equations of a thin
/// triangle are not.
fn tri_closest(a: D3, b: D3, c: D3) -> (D3, [f64; 3]) {
    let (ab, ac) = (sub(b, a), sub(c, a));
    let ap = scale(a, -1.0);
    let (d1, d2) = (dot(ab, ap), dot(ac, ap));
    if d1 <= 0.0 && d2 <= 0.0 {
        return (a, [1.0, 0.0, 0.0]);
    }
    let bp = scale(b, -1.0);
    let (d3, d4) = (dot(ab, bp), dot(ac, bp));
    if d3 >= 0.0 && d4 <= d3 {
        return (b, [0.0, 1.0, 0.0]);
    }
    let vc = d1 * d4 - d3 * d2;
    if vc <= 0.0 && d1 >= 0.0 && d3 <= 0.0 {
        let v = d1 / (d1 - d3);
        return (add(a, scale(ab, v)), [1.0 - v, v, 0.0]);
    }
    let cp = scale(c, -1.0);
    let (d5, d6) = (dot(ab, cp), dot(ac, cp));
    if d6 >= 0.0 && d5 <= d6 {
        return (c, [0.0, 0.0, 1.0]);
    }
    let vb = d5 * d2 - d1 * d6;
    if vb <= 0.0 && d2 >= 0.0 && d6 <= 0.0 {
        let w = d2 / (d2 - d6);
        return (add(a, scale(ac, w)), [1.0 - w, 0.0, w]);
    }
    let va = d3 * d6 - d5 * d4;
    if va <= 0.0 && (d4 - d3) >= 0.0 && (d5 - d6) >= 0.0 {
        let w = (d4 - d3) / ((d4 - d3) + (d5 - d6));
        return (add(b, scale(sub(c, b), w)), [0.0, 1.0 - w, w]);
    }
    let denom = 1.0 / (va + vb + vc);
    let (v, w) = (vb * denom, vc * denom);
    // Inside the face: the nearest point is the origin's projection on the plane, n̂(n̂·a),
    // which loses less than a + v·ab + w·ac when the triangle is large against the distance.
    let n = cross(ab, ac);
    let nn = dot(n, n);
    let p = if nn > 0.0 {
        scale(n, dot(n, a) / nn)
    } else {
        add(a, add(scale(ab, v), scale(ac, w)))
    };
    (p, [1.0 - v - w, v, w])
}

/// The nearest point of a simplex, the vertices kept and their weights.
type Nearest = (D3, Vec<Vert>, Vec<f64>);

/// The simplex's point nearest the origin: (point, the vertices with positive weight, their
/// weights), or `None` when the origin is inside a tetrahedron (the cores overlap).
fn closest(simplex: &[Vert]) -> Option<Nearest> {
    let keep = |vs: &[Vert], w: &[f64], p: D3| {
        let (k, ws): (Vec<Vert>, Vec<f64>) = vs
            .iter()
            .zip(w)
            .filter(|(_, w)| **w > 0.0)
            .map(|(v, w)| (*v, *w))
            .unzip();
        (p, k, ws)
    };
    match simplex.len() {
        1 => Some((simplex[0].c, simplex.to_vec(), vec![1.0])),
        2 => {
            let (p, w) = seg_closest(simplex[0].c, simplex[1].c);
            Some(keep(simplex, &w, p))
        }
        3 => {
            let (p, w) = tri_closest(simplex[0].c, simplex[1].c, simplex[2].c);
            Some(keep(simplex, &w, p))
        }
        _ => {
            let c: Vec<D3> = simplex.iter().map(|v| v.c).collect();
            // Inside the tetrahedron: every face has the origin on its far vertex's side.
            let inside = (0..4).all(|k| {
                let f: Vec<D3> = (0..4).filter(|&j| j != k).map(|j| c[j]).collect();
                let n = cross(sub(f[1], f[0]), sub(f[2], f[0]));
                dot(n, sub(c[k], f[0])) * -dot(n, f[0]) > 0.0
            });
            if inside {
                return None;
            }
            let mut best: Option<(f64, Nearest)> = None;
            for k in 0..4 {
                let face: Vec<Vert> = (0..4).filter(|&j| j != k).map(|j| simplex[j]).collect();
                let (p, w) = tri_closest(face[0].c, face[1].c, face[2].c);
                let nn = dot(p, p);
                if best.as_ref().is_none_or(|b| nn < b.0) {
                    best = Some((nn, keep(&face, &w, p)));
                }
            }
            best.map(|b| b.1)
        }
    }
}

/// The precise mode of the core contact query: the capsule at `at` against `shape` at `pose2`
/// (or its part `part`), with the certificate. `None` when the shape is not covered or the
/// cores touch or overlap.
pub(crate) fn contact(
    at: &Pose,
    capsule: &Capsule,
    pose2: &Pose,
    shape: &dyn Shape,
    part: Option<u32>,
) -> Option<Certified> {
    contact_at(d(at.translation), at.rotation, capsule, pose2, shape, part)
}

/// [`contact`] with the capsule's centre given in `f64` (world), for a caller whose poses lie
/// on an exact line between `f32` poses (PHYS-25's samples along a move).
pub(crate) fn contact_at(
    centre: D3,
    rotation: Rotation,
    capsule: &Capsule,
    pose2: &Pose,
    shape: &dyn Shape,
    part: Option<u32>,
) -> Option<Certified> {
    let poly = poly_of(shape, part)?;
    let world = |p: Vector| add(rotate(rotation, d(p), false), centre);
    let (wa, wb) = (world(capsule.segment.a), world(capsule.segment.b));
    let t2 = d(pose2.translation);
    let la = rotate(pose2.rotation, sub(wa, t2), true);
    let lb = rotate(pose2.rotation, sub(wb, t2), true);
    let centre = scale(add(la, lb), 0.5);
    let seg = [sub(la, centre), sub(lb, centre)];
    let pts: Vec<D3> = poly.pts.iter().map(|p| sub(*p, centre)).collect();
    // The size of every coordinate the certificate's arithmetic touches.
    let size = pts
        .iter()
        .chain(seg.iter())
        .flat_map(|p| p.iter().map(|x| x.abs()))
        .fold(0.0f64, f64::max);
    let vert = |s: usize, p: usize| Vert {
        c: sub(seg[s], pts[p]),
        s,
        p,
    };
    let mut simplex = vec![vert(0, 0)];
    let mut v = simplex[0].c;
    let mut kept = simplex.clone();
    let mut weights = vec![1.0];
    for _ in 0..MAX_ITER {
        let vv = dot(v, v);
        if vv <= 0.0 {
            return None;
        }
        // The point of C least along v: the segment's least point less the part's greatest.
        let w = vert(support(&seg, scale(v, -1.0)), support(&pts, v));
        if vv - dot(v, w.c) <= REL_TOL * vv {
            break;
        }
        if kept.iter().any(|k| k.s == w.s && k.p == w.p) {
            break;
        }
        simplex = kept.clone();
        simplex.push(w);
        let Some((p, k, wt)) = closest(&simplex) else {
            // A tetrahedron about the origin while |v| is far from 0 is rounding in the test of
            // a nearly flat simplex: keep the last iterate (still a point of C, still certified).
            if vv > 1e-12 {
                break;
            }
            return None;
        };
        if dot(p, p) >= vv {
            break;
        }
        v = p;
        kept = k;
        weights = wt;
    }
    let len = norm(v);
    if len <= 0.0 {
        return None;
    }
    let u = scale(v, 1.0 / len);
    // L, from the supports exactly.
    let smin = seg.iter().map(|s| dot(*s, u)).fold(f64::INFINITY, f64::min);
    let pmax = pts
        .iter()
        .map(|p| dot(*p, u))
        .fold(f64::NEG_INFINITY, f64::max);
    let l = smin - pmax;
    // Rounding of the dot products and of v as a combination: a few ulps of `size` each.
    let pad = 32.0 * f64::EPSILON * (size + len);
    if l - pad <= 0.0 {
        return None;
    }
    let gap = (len - l + pad).max(0.0);
    let theta = 2.0 * (gap / (2.0 * len)).sqrt().min(1.0).asin() + ANGLE_PAD;
    let r = f64::from(capsule.radius) + poly.round;
    let witness = kept
        .iter()
        .zip(&weights)
        .fold([0.0; 3], |acc, (k, w)| add(acc, scale(pts[k.p], *w)));
    let witness = add(add(witness, centre), scale(u, -poly.round));
    let mut ps: Vec<usize> = kept.iter().map(|k| k.p).collect();
    ps.sort_unstable();
    ps.dedup();
    let feature = match ps.len() {
        1 => Feature::Vertex,
        2 => Feature::Edge,
        _ => Feature::Face,
    };
    let to_world = |p: D3| add(rotate(pose2.rotation, p, false), t2);
    Some(Certified {
        dist: (len - r) as f32,
        dist_lo: l - pad - r,
        normal: rotate(pose2.rotation, u, false),
        theta,
        point: f(to_world(witness)),
        feature,
    })
}
