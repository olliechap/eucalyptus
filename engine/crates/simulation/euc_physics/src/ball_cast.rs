//! PHYS-27: a projectile's ball swept exactly into a box, a hull, a ball, a capsule, a triangle,
//! a triangle mesh, a height field or a compound of those.
//!
//! parry's shape cast of a ball is GJK-based, and against a surface that reaches far from the
//! query its `f32` simplex stops short (up to 1.5 cm against a 200 m wall), and from a start near
//! the surface it can report a hit past the face or none (`ci-logs/phys24-entry-points.md`). Here
//! the ball is a ray from its centre against the target grown by the ball's radius, solved in
//! closed form in `f64` in the collider's own frame (its rotation normalised there, as
//! `local_frame` does): the grown shape's boundary is made of the faces moved out by the radius,
//! cylinders round the edges and spheres round the vertices, and the first of those the ray meets
//! (each face only where its foot is on the face, each cylinder only along its edge) is the first
//! touch, since every point of each patch is within the radius of the shape. A start already
//! within the radius is a hit at 0, penetrating, along the direction out of the nearest point.
//!
//! Only `+ − × ÷ sqrt` and conversions, which are correctly rounded IEEE-754 on every target the
//! engine builds; no `mul_add` or transcendental function. Nothing is allocated. A cylinder, a
//! cone, a convex hull with a round border over a shape this module does not know, or a compound
//! with such a part is left to parry ([`Cast::Unsupported`]).
//!
//! [`cast_ray`] is the same for a ray (PHYS-55).

use rapier3d::math::{Pose, Vector};
use rapier3d::parry::bounding_volume::{Aabb, BoundingVolume};
use rapier3d::parry::shape::{ConvexPolyhedron, HeightField, Shape, Triangle, TypedShape};

use crate::local_frame::{normalised, rotate, rotate_by};

mod ray;
pub(crate) use ray::{cast_field_ray, cast_ray, entry_box, RayCast, RayTouch};

type D3 = [f64; 3];

fn d(v: Vector) -> D3 {
    [f64::from(v.x), f64::from(v.y), f64::from(v.z)]
}

fn add(a: D3, b: D3) -> D3 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

fn sub(a: D3, b: D3) -> D3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn mul(a: D3, k: f64) -> D3 {
    [a[0] * k, a[1] * k, a[2] * k]
}

fn dot(a: D3, b: D3) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross(a: D3, b: D3) -> D3 {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn unit(a: D3) -> Option<D3> {
    let l = dot(a, a).sqrt();
    (l > 0.0 && l.is_finite()).then(|| mul(a, 1.0 / l))
}

/// Whether the exact ball sweeps and rays are on: always, but under the `test-faults` switch that
/// restores parry's shape cast for the pins and the rows that show what it moved.
pub(crate) fn exact_balls() -> bool {
    #[cfg(feature = "test-faults")]
    {
        !crate::faults::exact_ball_off()
    }
    #[cfg(not(feature = "test-faults"))]
    {
        true
    }
}

/// The ball's centre moving from `o` along the unit `v` up to `len`, with radius `r` (the ball's
/// own plus any target distance), in one shape's frame.
#[derive(Clone, Copy)]
struct Ray {
    o: D3,
    v: D3,
    len: f64,
    r: f64,
}

impl Ray {
    fn at(&self, t: f64) -> D3 {
        add(self.o, mul(self.v, t))
    }

    /// The same ray in a frame at `pose` within this one.
    fn in_frame(&self, pose: &Pose) -> Ray {
        let turn = normalised(pose.rotation);
        Ray {
            o: rotate_by(turn, sub(self.o, d(pose.translation)), true),
            v: rotate_by(turn, self.v, true),
            ..*self
        }
    }
}

/// A touch in a shape's frame: the centre's travel, the unit normal out of the shape towards the
/// ball, the point on the shape, the part (triangle or compound part) and whether the start was
/// already within the radius.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Touch {
    pub t: f64,
    pub n: D3,
    pub p: D3,
    pub sub: u32,
    pub pen: bool,
}

impl Touch {
    /// The touch seen from the frame `pose` is in.
    fn out_of(self, pose: &Pose) -> Touch {
        Touch {
            n: rotate(pose.rotation, self.n, false),
            p: add(rotate(pose.rotation, self.p, false), d(pose.translation)),
            ..self
        }
    }
}

/// What the exact sweep found against one collider.
pub(crate) enum Cast {
    Hit(Touch),
    Miss,
    /// A shape this module does not solve: the caller asks parry.
    Unsupported,
}

/// Keeps the earlier touch; between equal travels, the lower part, then the first found.
fn keep(best: &mut Option<Touch>, t: Touch) {
    if best.is_none_or(|b| t.t < b.t || (t.t == b.t && t.sub < b.sub)) {
        *best = Some(t);
    }
}

/// The ball's sweep from `start` along the unit `dir` (query frame, `f32`) up to `len`, with
/// radius `r`, against `shape` at `pose`. The touch is in the query frame.
pub(crate) fn cast(
    start: Vector,
    dir: Vector,
    len: f32,
    r: f32,
    pose: &Pose,
    shape: &dyn Shape,
) -> Cast {
    let Some(v) = unit(d(dir)) else {
        return Cast::Miss;
    };
    let world = Ray {
        o: d(start),
        v,
        len: f64::from(len),
        r: f64::from(r),
    };
    match cast_local(&world.in_frame(pose), shape, 0) {
        Cast::Hit(t) => Cast::Hit(t.out_of(pose)),
        other => other,
    }
}

fn cast_local(ray: &Ray, shape: &dyn Shape, part: u32) -> Cast {
    let hit = |t: Option<Touch>| t.map_or(Cast::Miss, Cast::Hit);
    match shape.as_typed_shape() {
        TypedShape::Cuboid(c) => hit(cuboid(ray, d(c.half_extents), part)),
        TypedShape::RoundCuboid(c) => hit(cuboid(
            &Ray {
                r: ray.r + f64::from(c.border_radius),
                ..*ray
            },
            d(c.inner_shape.half_extents),
            part,
        )
        .map(|t| unround(t, c.border_radius))),
        TypedShape::ConvexPolyhedron(p) => hit(hull(ray, p, part)),
        TypedShape::RoundConvexPolyhedron(p) => hit(hull(
            &Ray {
                r: ray.r + f64::from(p.border_radius),
                ..*ray
            },
            &p.inner_shape,
            part,
        )
        .map(|t| unround(t, p.border_radius))),
        TypedShape::Ball(b) => hit(point(ray, [0.0; 3], f64::from(b.radius), part)),
        TypedShape::Capsule(c) => hit(segment(
            ray,
            d(c.segment.a),
            d(c.segment.b),
            f64::from(c.radius),
            part,
        )),
        TypedShape::Triangle(t) => hit(triangle(ray, t, part)),
        TypedShape::TriMesh(m) => {
            let mut best: Option<Touch> = None;
            pieces(ray, &m.local_aabb(), &mut |aabb| {
                for i in m.bvh().intersect_aabb(aabb) {
                    if let Some(t) = triangle(ray, &m.triangle(i), i) {
                        keep(&mut best, t);
                    }
                }
                best.map(|t| t.t)
            });
            hit(best)
        }
        TypedShape::HeightField(h) => {
            let mut best: Option<Touch> = None;
            pieces(ray, h.root_aabb(), &mut |aabb| {
                h.map_elements_in_local_aabb(aabb, &mut |i, tri| {
                    if let Some(t) = triangle(ray, tri, i) {
                        keep(&mut best, t);
                    }
                });
                best.map(|t| t.t)
            });
            hit(best)
        }
        TypedShape::Compound(c) => {
            let swept = swept_aabb(ray, 0.0, ray.len);
            let mut best = None;
            for (i, ((pose, part), bounds)) in c.shapes().iter().zip(c.aabbs()).enumerate() {
                if !bounds.intersects(&swept) {
                    continue;
                }
                match cast_local(&ray.in_frame(pose), &**part, i as u32) {
                    Cast::Hit(t) => keep(&mut best, t.out_of(pose)),
                    Cast::Miss => {}
                    Cast::Unsupported => return Cast::Unsupported,
                }
            }
            hit(best)
        }
        _ => Cast::Unsupported,
    }
}

/// A touch on a round shape's inner shape, grown by the ball and the border, moved out to the
/// round shape's surface.
fn unround(t: Touch, border: f32) -> Touch {
    Touch {
        p: add(t.p, mul(t.n, f64::from(border))),
        ..t
    }
}

/// The box (`f32`, outward) round the ball's centre from `a` to `b` along the ray, grown by the
/// radius and 1 mm, for picking triangles.
fn swept_aabb(ray: &Ray, a: f64, b: f64) -> Aabb {
    let (p, q) = (ray.at(a), ray.at(b));
    let lo = [0, 1, 2].map(|k| p[k].min(q[k]) - ray.r - 1e-3);
    let hi = [0, 1, 2].map(|k| p[k].max(q[k]) + ray.r + 1e-3);
    crate::local_frame::composite::outward(lo, hi)
}

/// The ray in pieces of 2 m, nearest first, each piece's box handed to `each`, which answers with
/// the best touch so far; stops once that is within the pieces done (a touch at `t` meets the box
/// of the piece holding `t`, so no later piece can hold an earlier one). Only the part of the ray
/// near `bounds`, the shape's box, is walked: the length of a query costs nothing beyond it.
fn pieces(ray: &Ray, bounds: &Aabb, each: &mut dyn FnMut(&Aabb) -> Option<f64>) {
    const PIECE: f64 = 2.0;
    let Some((mut a, end)) = near(ray, bounds) else {
        return;
    };
    while a <= end {
        let b = (a + PIECE).min(end);
        if each(&swept_aabb(ray, a, b)).is_some_and(|t| t <= b) || b <= a {
            return;
        }
        a = b;
    }
}

/// The part of the ray near `bounds`, a shape's box, from one travel to another.
fn near(ray: &Ray, bounds: &Aabb) -> Option<(f64, f64)> {
    let (lo, hi) = (d(bounds.mins), d(bounds.maxs));
    let (mut a, mut end) = (0.0f64, ray.len);
    for k in 0..3 {
        // Twice the margin a piece's box has, so that a piece this leaves out meets nothing.
        let grow = ray.r + 2e-3;
        let (lo, hi) = (lo[k] - grow - ray.o[k], hi[k] + grow - ray.o[k]);
        if ray.v[k] == 0.0 {
            if lo > 0.0 || hi < 0.0 {
                return None;
            }
            continue;
        }
        let (x, y) = (lo / ray.v[k], hi / ray.v[k]);
        a = a.max(x.min(y));
        end = end.min(x.max(y));
    }
    (a <= end).then_some((a, end))
}

/// The ball against a point grown by `rr` (a vertex, or a ball target's centre).
fn point(ray: &Ray, c: D3, rr: f64, part: u32) -> Option<Touch> {
    let r = ray.r + rr;
    let w = sub(ray.o, c);
    let cc = dot(w, w) - r * r;
    if cc < 0.0 {
        let n = unit(w).unwrap_or(mul(ray.v, -1.0));
        return Some(Touch {
            t: 0.0,
            n,
            p: add(c, mul(n, rr)),
            sub: part,
            pen: true,
        });
    }
    let t = sphere_entry(w, ray.v, cc)?;
    (t <= ray.len).then(|| {
        let n = unit(sub(ray.at(t), c)).unwrap_or(mul(ray.v, -1.0));
        Touch {
            t,
            n,
            p: add(c, mul(n, rr)),
            sub: part,
            pen: false,
        }
    })
}

/// The first `t ≥ 0` where `|w + t·v| = r`, for a unit `v`, from outside (`cc = |w|² − r² ≥ 0`).
fn sphere_entry(w: D3, v: D3, cc: f64) -> Option<f64> {
    let b = dot(w, v);
    if b >= 0.0 {
        // Moving away, or along a tangent from the surface itself.
        return None;
    }
    let disc = b * b - cc;
    if disc < 0.0 {
        return None;
    }
    // −b − √disc, written without cancellation: cc / (−b + √disc).
    let s = -b + disc.sqrt();
    Some(if s > 0.0 { cc / s } else { 0.0 })
}

/// The ball against the segment `a`–`b` grown by `rr`: the cylinder along it, then its ends.
fn segment(ray: &Ray, a: D3, b: D3, rr: f64, part: u32) -> Option<Touch> {
    let r = ray.r + rr;
    let e = sub(b, a);
    let ee = dot(e, e);
    // The start within the grown segment.
    let w = sub(ray.o, a);
    let s0 = if ee > 0.0 {
        (dot(w, e) / ee).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let q0 = add(a, mul(e, s0));
    let off = sub(ray.o, q0);
    if dot(off, off) < r * r {
        let n = unit(off).unwrap_or(mul(ray.v, -1.0));
        return Some(Touch {
            t: 0.0,
            n,
            p: add(q0, mul(n, rr)),
            sub: part,
            pen: true,
        });
    }
    let mut best = cylinder(ray, a, e, ee, r);
    for c in [a, b] {
        let w = sub(ray.o, c);
        let cc = dot(w, w) - r * r;
        if let Some(t) = sphere_entry(w, ray.v, cc)
            && t <= ray.len
            && best.is_none_or(|(bt, _)| t < bt)
        {
            best = Some((t, c));
        }
    }
    let (t, q) = best?;
    let n = unit(sub(ray.at(t), q)).unwrap_or(mul(ray.v, -1.0));
    Some(Touch {
        t,
        n,
        p: add(q, mul(n, rr)),
        sub: part,
        pen: false,
    })
}

/// The first `t` in `[0, len]` where the centre is `r` from the line through `a` along `e` with
/// its foot on the segment, and that foot. The start is outside the grown segment.
fn cylinder(ray: &Ray, a: D3, e: D3, ee: f64, r: f64) -> Option<(f64, D3)> {
    if ee <= 0.0 {
        return None;
    }
    let w = sub(ray.o, a);
    let wp = sub(w, mul(e, dot(w, e) / ee));
    let vp = sub(ray.v, mul(e, dot(ray.v, e) / ee));
    let aa = dot(vp, vp);
    let cc = dot(wp, wp) - r * r;
    if aa <= 0.0 || cc < 0.0 {
        // Parallel to the edge (its ends' spheres answer), or the start inside the infinite
        // cylinder beyond the segment's ends (its ends or faces answer).
        return None;
    }
    let b = dot(wp, vp);
    if b >= 0.0 {
        return None;
    }
    let disc = b * b - aa * cc;
    if disc < 0.0 {
        return None;
    }
    let s = -b + disc.sqrt();
    let t = if s > 0.0 { cc / s } else { 0.0 };
    if t > ray.len {
        return None;
    }
    let along = dot(sub(ray.at(t), a), e) / ee;
    (0.0..=1.0)
        .contains(&along)
        .then(|| (t, add(a, mul(e, along))))
}

/// The ball against a two-sided triangle.
fn triangle(ray: &Ray, tri: &Triangle, part: u32) -> Option<Touch> {
    let (a, b, c) = (d(tri.a), d(tri.b), d(tri.c));
    let r = ray.r;
    // The start within the radius: from the nearest point of the triangle.
    let q = closest_on_triangle(ray.o, a, b, c);
    let off = sub(ray.o, q);
    if dot(off, off) < r * r {
        let n = unit(off)
            .or_else(|| {
                unit(cross(sub(b, a), sub(c, a))).map(|n| {
                    if dot(n, ray.v) > 0.0 {
                        mul(n, -1.0)
                    } else {
                        n
                    }
                })
            })
            .unwrap_or(mul(ray.v, -1.0));
        return Some(Touch {
            t: 0.0,
            n,
            p: q,
            sub: part,
            pen: true,
        });
    }
    let mut best: Option<(f64, D3, D3)> = None;
    let mut take = |t: f64, n: D3, p: D3| {
        if best.is_none_or(|(bt, _, _)| t < bt) {
            best = Some((t, n, p));
        }
    };
    if let Some(n0) = unit(cross(sub(b, a), sub(c, a))) {
        for n in [n0, mul(n0, -1.0)] {
            let dn = dot(n, ray.v);
            let h = dot(n, sub(ray.o, a));
            if dn >= 0.0 || h < r {
                continue;
            }
            let t = (r - h) / dn;
            if t > ray.len {
                continue;
            }
            let foot = sub(ray.at(t), mul(n, r));
            if in_triangle(foot, a, b, c, n) {
                take(t, n, foot);
            }
        }
    }
    for (p, q) in [(a, b), (b, c), (c, a)] {
        let e = sub(q, p);
        if let Some((t, foot)) = cylinder(ray, p, e, dot(e, e), r) {
            let n = unit(sub(ray.at(t), foot)).unwrap_or(mul(ray.v, -1.0));
            take(t, n, foot);
        }
    }
    for p in [a, b, c] {
        let w = sub(ray.o, p);
        if let Some(t) = sphere_entry(w, ray.v, dot(w, w) - r * r)
            && t <= ray.len
        {
            let n = unit(sub(ray.at(t), p)).unwrap_or(mul(ray.v, -1.0));
            take(t, n, p);
        }
    }
    let (t, n, p) = best?;
    Some(Touch {
        t,
        n,
        p,
        sub: part,
        pen: false,
    })
}

/// Whether `p`, in the triangle's plane, is on the triangle (edges included).
fn in_triangle(p: D3, a: D3, b: D3, c: D3, n: D3) -> bool {
    let s = |u: D3, v: D3| dot(cross(sub(v, u), sub(p, u)), n);
    let (x, y, z) = (s(a, b), s(b, c), s(c, a));
    (x >= 0.0 && y >= 0.0 && z >= 0.0) || (x <= 0.0 && y <= 0.0 && z <= 0.0)
}

/// The point of the triangle nearest `p` (Ericson's regions, in `f64`).
fn closest_on_triangle(p: D3, a: D3, b: D3, c: D3) -> D3 {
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
        return add(b, mul(sub(c, b), (d4 - d3) / ((d4 - d3) + (d5 - d6))));
    }
    let den = va + vb + vc;
    if den == 0.0 {
        // Degenerate: the nearest of its edges.
        let mut best = a;
        let mut bd = f64::INFINITY;
        for (u, v) in [(a, b), (b, c), (c, a)] {
            let e = sub(v, u);
            let ee = dot(e, e);
            let s = if ee > 0.0 {
                (dot(sub(p, u), e) / ee).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let q = add(u, mul(e, s));
            let dd = dot(sub(p, q), sub(p, q));
            if dd < bd {
                (best, bd) = (q, dd);
            }
        }
        return best;
    }
    let (v, w) = (vb / den, vc / den);
    add(a, add(mul(ab, v), mul(ac, w)))
}

/// The ball against a box of half-extents `h` about the origin.
fn cuboid(ray: &Ray, h: D3, part: u32) -> Option<Touch> {
    let (o, v, r) = (ray.o, ray.v, ray.r);
    // The start: inside the box, or within the radius of it.
    let q = [0, 1, 2].map(|k| o[k].clamp(-h[k], h[k]));
    let off = sub(o, q);
    let dd = dot(off, off);
    if dd == 0.0 {
        // Inside: out through the face of least depth.
        let k = (0..3)
            .min_by(|&i, &j| (h[i] - o[i].abs()).total_cmp(&(h[j] - o[j].abs())))
            .unwrap_or(0);
        let s = if o[k] < 0.0 { -1.0 } else { 1.0 };
        let mut n = [0.0; 3];
        n[k] = s;
        let mut p = o;
        p[k] = s * h[k];
        return Some(Touch {
            t: 0.0,
            n,
            p,
            sub: part,
            pen: true,
        });
    }
    if dd < r * r {
        let n = unit(off).unwrap_or(mul(v, -1.0));
        return Some(Touch {
            t: 0.0,
            n,
            p: q,
            sub: part,
            pen: true,
        });
    }
    // The box grown by r on every side: its entry is the first touch when the entry point's
    // foot is on the face entered; otherwise the touch is on an edge or a corner.
    let (mut t0, mut t1, mut axis) = (0.0f64, ray.len, None);
    for k in 0..3 {
        let (lo, hi) = (-h[k] - r, h[k] + r);
        if v[k] == 0.0 {
            if o[k] < lo || o[k] > hi {
                return None;
            }
            continue;
        }
        let (a, b) = ((lo - o[k]) / v[k], (hi - o[k]) / v[k]);
        let (a, b) = if a <= b { (a, b) } else { (b, a) };
        if a > t0 {
            t0 = a;
            axis = Some(k);
        }
        t1 = t1.min(b);
        if t0 > t1 {
            return None;
        }
    }
    // With no entry axis the start is already in the grown box, near an edge or a corner (it is
    // more than r from the box): the touch, if any, is on an edge or a corner.
    let p = ray.at(t0);
    if let Some(k) = axis
        && (0..3).all(|j| j == k || p[j].abs() <= h[j])
    {
        let s = if v[k] > 0.0 { -1.0 } else { 1.0 };
        let mut n = [0.0; 3];
        n[k] = s;
        let mut foot = p;
        foot[k] = s * h[k];
        return Some(Touch {
            t: t0,
            n,
            p: foot,
            sub: part,
            pen: false,
        });
    }
    // Edges and corners: each of the twelve edges with its ends.
    let mut best: Option<Touch> = None;
    for k in 0..3 {
        let (i, j) = ((k + 1) % 3, (k + 2) % 3);
        for si in [-1.0, 1.0] {
            for sj in [-1.0, 1.0] {
                let mut a = [0.0; 3];
                a[i] = si * h[i];
                a[j] = sj * h[j];
                a[k] = -h[k];
                let mut b = a;
                b[k] = h[k];
                if let Some(t) = segment(ray, a, b, 0.0, part) {
                    keep(&mut best, t);
                }
            }
        }
    }
    best
}

/// The ball against a convex polyhedron: faces by their planes and polygons, then edges and
/// vertices.
fn hull(ray: &Ray, poly: &ConvexPolyhedron, part: u32) -> Option<Touch> {
    let pts = poly.points();
    let adj = poly.vertices_adj_to_face();
    let r = ray.r;
    // Each face's unit normal (normalised in `f64`) and plane offset from its first vertex.
    let plane = |normal: Vector, first: u32| {
        let n = unit(d(normal)).unwrap_or([0.0; 3]);
        (n, dot(n, d(pts[adj[first as usize] as usize])))
    };
    let on_face = |first: u32, num: u32, n: D3, p: D3| {
        let i0 = first as usize;
        let m = num as usize;
        let (mut pos, mut neg) = (false, false);
        for k in 0..m {
            let a = d(pts[adj[i0 + k] as usize]);
            let b = d(pts[adj[i0 + (k + 1) % m] as usize]);
            let s = dot(cross(sub(b, a), sub(p, a)), n);
            pos |= s > 0.0;
            neg |= s < 0.0;
        }
        !(pos && neg)
    };
    // The start: inside (every plane at or under 0), or within the radius of a face, an edge
    // or a vertex.
    let mut worst = (f64::NEG_INFINITY, [0.0; 3]);
    let mut near: Option<(f64, D3)> = None;
    let mut closer = |dd: f64, q: D3| {
        if near.is_none_or(|(b, _)| dd < b) {
            near = Some((dd, q));
        }
    };
    for f in poly.faces() {
        let (n, off) = plane(f.normal, f.first_vertex_or_edge);
        let s = dot(n, ray.o) - off;
        if s > worst.0 {
            worst = (s, n);
        }
        if s >= 0.0 {
            let foot = sub(ray.o, mul(n, s));
            if on_face(f.first_vertex_or_edge, f.num_vertices_or_edges, n, foot) {
                closer(s * s, foot);
            }
        }
    }
    if worst.0 <= 0.0 {
        let n = worst.1;
        return Some(Touch {
            t: 0.0,
            n,
            p: sub(ray.o, mul(n, worst.0)),
            sub: part,
            pen: true,
        });
    }
    for e in poly.edges() {
        let (a, b) = (
            d(pts[e.vertices[0] as usize]),
            d(pts[e.vertices[1] as usize]),
        );
        let ab = sub(b, a);
        let ee = dot(ab, ab);
        let s = if ee > 0.0 {
            (dot(sub(ray.o, a), ab) / ee).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let q = add(a, mul(ab, s));
        let w = sub(ray.o, q);
        closer(dot(w, w), q);
    }
    if let Some((dd, q)) = near
        && dd < r * r
    {
        let n = unit(sub(ray.o, q)).unwrap_or(worst.1);
        return Some(Touch {
            t: 0.0,
            n,
            p: q,
            sub: part,
            pen: true,
        });
    }
    let mut best: Option<Touch> = None;
    for f in poly.faces() {
        let (n, off) = plane(f.normal, f.first_vertex_or_edge);
        let dn = dot(n, ray.v);
        let h = dot(n, ray.o) - off;
        if dn >= 0.0 || h < r {
            continue;
        }
        let t = (r - h) / dn;
        if t > ray.len {
            continue;
        }
        let foot = sub(ray.at(t), mul(n, r));
        if on_face(f.first_vertex_or_edge, f.num_vertices_or_edges, n, foot) {
            keep(
                &mut best,
                Touch {
                    t,
                    n,
                    p: foot,
                    sub: part,
                    pen: false,
                },
            );
        }
    }
    for e in poly.edges() {
        let (a, b) = (
            d(pts[e.vertices[0] as usize]),
            d(pts[e.vertices[1] as usize]),
        );
        if let Some(t) = segment(ray, a, b, 0.0, part) {
            keep(&mut best, t);
        }
    }
    best
}

#[cfg(test)]
mod tests {
    use super::*;
    use rapier3d::parry::shape::Cuboid;

    fn ray(o: D3, v: D3, len: f64, r: f64) -> Ray {
        Ray {
            o,
            v: unit(v).unwrap(),
            len,
            r,
        }
    }

    #[test]
    fn a_box_face_edge_and_corner_by_hand() {
        let h = [1.0, 2.0, 3.0];
        // Head on into +X: the centre stops r off the face.
        let t = cuboid(&ray([5.0, 0.5, 0.5], [-1.0, 0.0, 0.0], 10.0, 0.25), h, 0).unwrap();
        assert_eq!(t.t, 3.75);
        assert_eq!(t.n, [1.0, 0.0, 0.0]);
        assert_eq!(t.p, [1.0, 0.5, 0.5]);
        // Past the +X+Y edge at 45°, grazing it: the touch is on the edge's cylinder.
        let t = cuboid(
            &ray([3.0, 2.0 + 0.1, 0.0], [-1.0, 0.0, 0.0], 10.0, 0.2),
            h,
            0,
        )
        .unwrap();
        let x = 1.0 + (0.04f64 - 0.01).sqrt();
        assert!((t.t - (3.0 - x)).abs() < 1e-12, "{t:?}");
        assert_eq!(t.p, [1.0, 2.0, 0.0]);
        // A corner, along the diagonal.
        let s = 3f64.sqrt();
        let t = cuboid(&ray([3.0, 4.0, 5.0], [-1.0, -1.0, -1.0], 10.0, 0.5), h, 0).unwrap();
        assert!((t.t - (2.0 * s - 0.5)).abs() < 1e-12, "{t:?}");
        assert_eq!(t.p, [1.0, 2.0, 3.0]);
        // A miss beside the box, and a start inside it.
        assert!(cuboid(&ray([5.0, 2.5, 0.0], [-1.0, 0.0, 0.0], 10.0, 0.4), h, 0).is_none());
        let t = cuboid(&ray([0.9, 0.0, 0.0], [1.0, 0.0, 0.0], 10.0, 0.1), h, 0).unwrap();
        assert!(t.pen && t.t == 0.0 && t.n == [1.0, 0.0, 0.0]);
    }

    #[test]
    fn a_hull_box_matches_the_box() {
        let half = Vector::new(1.0, 2.0, 3.0);
        let mut pts = Vec::new();
        for x in [-1.0, 1.0] {
            for y in [-1.0, 1.0] {
                for z in [-1.0, 1.0] {
                    pts.push(Vector::new(x * half.x, y * half.y, z * half.z));
                }
            }
        }
        let poly = ConvexPolyhedron::from_convex_hull(&pts).unwrap();
        let mut lcg = 7u64;
        let mut rnd = move || {
            lcg = lcg
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            (lcg >> 11) as f64 / (1u64 << 53) as f64 * 2.0 - 1.0
        };
        let mut hits = 0;
        for _ in 0..2000 {
            let o = [6.0 * rnd(), 6.0 * rnd(), 6.0 * rnd()];
            let v = [rnd(), rnd(), rnd()];
            let rr = 0.05 + 0.5 * (rnd() + 1.0);
            let ry = ray(o, v, 12.0, rr);
            let a = cuboid(&ry, d(half), 0);
            let b = hull(&ry, &poly, 0);
            match (a, b) {
                (None, None) => {}
                (Some(a), Some(b)) => {
                    hits += 1;
                    assert_eq!(a.pen, b.pen, "{o:?} {v:?}");
                    assert!((a.t - b.t).abs() < 1e-9, "{a:?} {b:?}");
                    if !a.pen {
                        assert!(dot(a.n, b.n) > 1.0 - 1e-9, "{a:?} {b:?}");
                    }
                }
                other => panic!("{o:?} {v:?} {rr}: {other:?}"),
            }
        }
        assert!(hits > 300, "{hits}");
        let _ = Cuboid::new(half);
    }

    fn rng(seed: u64) -> impl FnMut() -> f64 {
        let mut s = seed;
        move || {
            s = s
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            (s >> 11) as f64 / (1u64 << 53) as f64 * 2.0 - 1.0
        }
    }

    /// The first `t` where the centre is within `r` of the triangle, by marching in 1 mm steps
    /// and bisecting the crossing on the exact distance.
    fn marched(ry: &Ray, a: D3, b: D3, c: D3) -> Option<f64> {
        let gap = |t: f64| {
            let p = ry.at(t);
            let q = closest_on_triangle(p, a, b, c);
            dot(sub(p, q), sub(p, q)).sqrt() - ry.r
        };
        let mut t0 = 0.0;
        while t0 < ry.len {
            let t1 = (t0 + 1e-3).min(ry.len);
            if gap(t1) <= 0.0 {
                let (mut lo, mut hi) = (t0, t1);
                for _ in 0..60 {
                    let m = 0.5 * (lo + hi);
                    if gap(m) <= 0.0 {
                        hi = m;
                    } else {
                        lo = m;
                    }
                }
                return Some(hi);
            }
            t0 = t1;
        }
        None
    }

    #[test]
    fn a_triangle_cast_matches_a_marched_reference() {
        // Random triangles up to 4 m across and rays from up to 3 m away: the closed form's first
        // touch equals the marched one within 1e-9 m, and a touch is reported exactly when the
        // march finds one (a graze within 1e-6 m of the radius aside).
        let mut rnd = rng(27);
        let (mut hits, mut grazes) = (0, 0);
        for _ in 0..3000 {
            let p = |rnd: &mut dyn FnMut() -> f64| [2.0 * rnd(), 2.0 * rnd(), 2.0 * rnd()];
            let (a, b, c) = (p(&mut rnd), p(&mut rnd), p(&mut rnd));
            let o = [3.0 * rnd(), 3.0 * rnd(), 3.0 * rnd()];
            // Aimed near the triangle's centre, so most rays touch it and many graze an edge.
            let m = mul(add(add(a, b), c), 1.0 / 3.0);
            let v = sub(add(m, [rnd(), rnd(), rnd()]), o);
            let r = 0.02 + 0.3 * (rnd() + 1.0);
            let ry = ray(o, v, 6.0, r);
            let tri = Triangle::new(
                Vector::new(a[0] as f32, a[1] as f32, a[2] as f32),
                Vector::new(b[0] as f32, b[1] as f32, b[2] as f32),
                Vector::new(c[0] as f32, c[1] as f32, c[2] as f32),
            );
            let (a, b, c) = (d(tri.a), d(tri.b), d(tri.c));
            let got = triangle(&ry, &tri, 0);
            let want = marched(&ry, a, b, c);
            match (got, want) {
                (Some(g), Some(w)) => {
                    hits += 1;
                    assert!((g.t - w).abs() < 1e-9, "{g:?} against {w}");
                    // The touch is on the triangle, r from the centre, along the normal.
                    let q = closest_on_triangle(ry.at(g.t), a, b, c);
                    assert!(dot(sub(q, g.p), sub(q, g.p)).sqrt() < 1e-9, "{g:?}");
                    let off = sub(ry.at(g.t), g.p);
                    if !g.pen {
                        assert!((dot(off, off).sqrt() - r).abs() < 1e-9, "{g:?}");
                        assert!(dot(unit(off).unwrap(), g.n) > 1.0 - 1e-9, "{g:?}");
                    }
                }
                (None, None) => {}
                (g, w) => {
                    // Only a graze, where the least gap along the ray is within 1e-6 of r.
                    let least = (0..=6000)
                        .map(|k| {
                            let p = ry.at(k as f64 * 1e-3);
                            let q = closest_on_triangle(p, a, b, c);
                            dot(sub(p, q), sub(p, q)).sqrt() - r
                        })
                        .fold(f64::INFINITY, f64::min);
                    assert!(least.abs() < 1e-6, "{g:?} against {w:?}, least gap {least}");
                    grazes += 1;
                }
            }
        }
        assert!(hits > 1500 && grazes < 10, "{hits} hits, {grazes} grazes");
    }

    #[test]
    fn a_mesh_by_pieces_equals_every_triangle() {
        // A 0.25 m mesh 20 m across, long sweeps over it at shallow angles: the mesh's sweep, by
        // 2 m pieces and the mesh's tree, finds the same touch and triangle as every triangle
        // swept alone.
        let (n, edge) = (80u32, 0.25f32);
        let mut rnd = rng(35);
        let mut vertices = Vec::new();
        for i in 0..=n {
            for j in 0..=n {
                let y = 0.05 * rnd() as f32;
                vertices.push(Vector::new(
                    j as f32 * edge - 10.0,
                    y,
                    i as f32 * edge - 10.0,
                ));
            }
        }
        let id = |i: u32, j: u32| i * (n + 1) + j;
        let mut indices = Vec::new();
        for i in 0..n {
            for j in 0..n {
                indices.push([id(i, j), id(i + 1, j + 1), id(i, j + 1)]);
                indices.push([id(i, j), id(i + 1, j), id(i + 1, j + 1)]);
            }
        }
        let mesh = rapier3d::parry::shape::TriMesh::new(vertices, indices).unwrap();
        let mut hits = 0;
        for _ in 0..200 {
            let o = [8.0 * rnd(), 0.3 + 0.5 * (rnd() + 1.0), 8.0 * rnd()];
            let v = [rnd(), -0.02 - 0.1 * (rnd() + 1.0), rnd()];
            let ry = ray(o, v, 15.0, 0.02 + 0.1 * (rnd() + 1.0));
            let got = match cast_local(&ry, &mesh, 0) {
                Cast::Hit(t) => Some(t),
                Cast::Miss => None,
                Cast::Unsupported => unreachable!(),
            };
            let mut want = None;
            for i in 0..mesh.num_triangles() as u32 {
                if let Some(t) = triangle(&ry, &mesh.triangle(i), i) {
                    keep(&mut want, t);
                }
            }
            match (got, want) {
                (Some(g), Some(w)) => {
                    hits += 1;
                    assert_eq!((g.t, g.sub), (w.t, w.sub));
                }
                (None, None) => {}
                other => panic!("{other:?}"),
            }
        }
        assert!(hits > 100, "{hits}");
    }

    #[test]
    fn a_compound_part_equals_the_part_alone() {
        // A compound of a yawed box and a ball, itself turned and 300 m out: each sweep equals the
        // nearer of the box and the ball swept alone at their composed poses, with the part index.
        // The reference's poses are composed in `f32` (the compound's frames in `f64`), so they
        // agree only to the composed pose's rounding, a few 1e-6 m at 300 m.
        use rapier3d::math::Rotation;
        use rapier3d::parry::shape::{Ball, Compound, SharedShape};
        let part_box = Pose::from_parts(
            Vector::new(1.0, 0.5, -2.0),
            Rotation::from_axis_angle(Vector::Y, 0.4),
        );
        let part_ball = Pose::from_translation(Vector::new(-3.0, 1.0, 1.0));
        let compound = Compound::new(vec![
            (part_box, SharedShape::cuboid(1.5, 0.5, 2.0)),
            (part_ball, SharedShape::ball(0.75)),
        ]);
        let at = Pose::from_parts(
            Vector::new(300.0, 2.0, -40.0),
            Rotation::from_axis_angle(Vector::new(0.3, 1.0, 0.2).normalize(), 1.1),
        );
        let mut rnd = rng(29);
        let mut hits = [0; 2];
        for k in 0..400 {
            let centre = if k % 2 == 0 {
                (at * part_box).translation
            } else {
                (at * part_ball).translation
            };
            let start = at.translation
                + Vector::new(
                    (6.0 * rnd()) as f32,
                    (6.0 * rnd()) as f32,
                    (6.0 * rnd()) as f32,
                );
            let aim = centre
                + Vector::new(
                    (1.2 * rnd()) as f32,
                    (1.2 * rnd()) as f32,
                    (1.2 * rnd()) as f32,
                );
            let dir = (aim - start).normalize();
            let r = 0.05;
            let get = |c: Cast| match c {
                Cast::Hit(t) => Some(t),
                Cast::Miss => None,
                Cast::Unsupported => unreachable!(),
            };
            let got = get(cast(start, dir, 20.0, r, &at, &compound));
            let a = get(cast(
                start,
                dir,
                20.0,
                r,
                &(at * part_box),
                &Cuboid::new(Vector::new(1.5, 0.5, 2.0)),
            ));
            let b = get(cast(
                start,
                dir,
                20.0,
                r,
                &(at * part_ball),
                &Ball::new(0.75),
            ))
            .map(|t| Touch { sub: 1, ..t });
            let mut want = None;
            for t in [a, b].into_iter().flatten() {
                keep(&mut want, t);
            }
            // A graze (moving within about 11° of the surface's tangent) turns the reference's
            // pose rounding into a large change of travel: only the hit's part is compared there.
            let v = d(dir);
            let grazes = |t: &Option<Touch>| t.is_some_and(|t| -dot(t.n, v) < 0.2);
            if grazes(&got) || grazes(&want) {
                if let (Some(g), Some(w)) = (got, want) {
                    assert_eq!(g.sub, w.sub);
                }
                continue;
            }
            match (got, want) {
                (Some(g), Some(w)) => {
                    hits[g.sub as usize] += 1;
                    assert_eq!(g.sub, w.sub);
                    assert!((g.t - w.t).abs() < 5e-5, "{g:?} {w:?}");
                    assert!(dot(g.n, w.n) > 1.0 - 1e-6, "{g:?} {w:?}");
                    assert!(
                        dot(sub(g.p, w.p), sub(g.p, w.p)).sqrt() < 1e-4,
                        "{g:?} {w:?}"
                    );
                }
                (None, None) => {}
                other => panic!("{other:?}"),
            }
        }
        assert!(hits[0] > 100 && hits[1] > 50, "{hits:?}");
    }

    #[test]
    fn a_triangle_from_either_side_and_its_edges() {
        let tri = Triangle::new(
            Vector::new(0.0, 0.0, 0.0),
            Vector::new(4.0, 0.0, 0.0),
            Vector::new(0.0, 0.0, 4.0),
        );
        for s in [1.0, -1.0] {
            let t = triangle(
                &ray([1.0, 3.0 * s, 1.0], [0.0, -s, 0.0], 10.0, 0.5),
                &tri,
                7,
            )
            .unwrap();
            assert_eq!(t.t, 2.5);
            assert_eq!(t.n, [0.0, s, 0.0]);
            assert_eq!(t.sub, 7);
        }
        // Grazing the edge along x at z = 0 from −z.
        let t = triangle(&ray([1.0, 0.0, -2.0], [0.0, 0.0, 1.0], 10.0, 0.5), &tri, 0).unwrap();
        assert_eq!(t.t, 1.5);
        assert_eq!(t.p, [1.0, 0.0, 0.0]);
        // A start 1 mm off the face, within the radius: a hit at 0.
        let t = triangle(
            &ray([1.0, 0.001, 1.0], [0.0, -1.0, 0.0], 10.0, 0.02),
            &tri,
            0,
        )
        .unwrap();
        assert!(t.pen && t.t == 0.0 && t.n == [0.0, 1.0, 0.0]);
    }
}
