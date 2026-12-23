//! An `f64` reference for a contact between any two convex shapes, by routes the kernel does not take.
//!
//! - Apart: a proof. The contact's own pair of points must lie on the two shapes and stand the gap
//!   apart, so the true gap is no more; and the plane square to its normal must hold the shapes the gap
//!   apart, so it is no less.
//! - Overlapping: any direction's push parts the shapes, so the kernel's is checked to be a push of
//!   that size, and the least push is found by trying every face normal and every pair of edges of two
//!   flat-sided cores, every piece of the boundary of a cylinder with another core, or, with two
//!   cylinders, by searching the sphere of directions.

use euc_math::{Quat, Vec3};

use super::super::vec::{v, V};
use super::super::{Contact, Convex, Placement};

/// A shape in `f64`, placed relative to a shared origin near it.
pub(super) struct Ref {
    kind: Kind,
    pub radius: f64,
    q: [f64; 4],
    at: V,
    /// Placed corners, face normals and edges of a flat-sided core.
    corners: Vec<V>,
    normals: Vec<V>,
    edges: Vec<V>,
}

enum Kind {
    Point,
    Segment(f64),
    Box(V),
    Cylinder(f64, f64),
    /// A triangle, or a hull's triangles.
    Mesh(Vec<[V; 3]>, bool),
}

fn cross(a: V, b: V) -> V {
    v(
        a.y * b.z - a.z * b.y,
        a.z * b.x - a.x * b.z,
        a.x * b.y - a.y * b.x,
    )
}

/// `q p q*`, with `q` made a unit in `f64`: another route than the kernel's matrix.
fn turn(q: [f64; 4], p: V) -> V {
    let u = v(q[0], q[1], q[2]);
    let t = cross(u, p) * 2.0;
    p + t * q[3] + cross(u, t)
}

fn unit_quat(q: Quat) -> [f64; 4] {
    let q = [q.x, q.y, q.z, q.w].map(f64::from);
    let len = q.iter().map(|c| c * c).sum::<f64>().sqrt();
    q.map(|c| c / len)
}

impl Ref {
    pub fn new(shape: &Convex<'_>, at: &Placement, origin: Vec3) -> Ref {
        let wide = |p: Vec3| v(f64::from(p.x), f64::from(p.y), f64::from(p.z));
        let (kind, radius) = match shape {
            Convex::Sphere { radius } => (Kind::Point, *radius),
            Convex::Capsule {
                half_height,
                radius,
            } => (Kind::Segment(f64::from(*half_height)), *radius),
            Convex::Box { half_extents } => (Kind::Box(wide(*half_extents)), 0.0),
            Convex::Cylinder {
                half_height,
                radius,
            } => (
                Kind::Cylinder(f64::from(*half_height), f64::from(*radius)),
                0.0,
            ),
            Convex::Triangle(t) => (Kind::Mesh(vec![t.map(wide)], false), 0.0),
            Convex::Hull(h) => {
                // A fan over each face: the same solid, whatever triangles it came from.
                let mut triangles = Vec::new();
                for f in 0..h.faces.len() {
                    let p = |i: usize| wide(h.vertices[usize::from(h.ring(f)[i].0)]);
                    for i in 1..h.ring(f).len() - 1 {
                        triangles.push([p(0), p(i), p(i + 1)]);
                    }
                }
                (Kind::Mesh(triangles, true), 0.0)
            }
        };
        let mut out = Ref {
            kind,
            radius: f64::from(radius),
            q: unit_quat(at.rotation),
            at: wide(at.position) - wide(origin),
            corners: Vec::new(),
            normals: Vec::new(),
            edges: Vec::new(),
        };
        let place = |p: V| turn(out.q, p) + out.at;
        let dir = |p: V| turn(out.q, p);
        let (mut corners, mut normals, mut edges) = (Vec::new(), Vec::new(), Vec::new());
        let axes = [v(1.0, 0.0, 0.0), v(0.0, 1.0, 0.0), v(0.0, 0.0, 1.0)];
        match &out.kind {
            Kind::Point => corners.push(out.at),
            Kind::Segment(h) => {
                corners.extend([place(v(0.0, -h, 0.0)), place(v(0.0, *h, 0.0))]);
                edges.push(dir(axes[1]));
            }
            Kind::Box(h) => {
                for i in 0..8 {
                    let s = |bit: usize, size: f64| if i >> bit & 1 == 1 { size } else { -size };
                    corners.push(place(v(s(0, h.x), s(1, h.y), s(2, h.z))));
                }
                normals.extend(axes.map(dir));
                edges.extend(axes.map(dir));
            }
            Kind::Cylinder(..) => {}
            Kind::Mesh(triangles, solid) => {
                for t in triangles {
                    corners.extend(t.map(place));
                    let n = cross(t[1] - t[0], t[2] - t[0]).unit();
                    for i in 0..3 {
                        if let Some(e) = (t[(i + 1) % 3] - t[i]).unit() {
                            edges.push(dir(e));
                            if let (false, Some(n)) = (solid, n) {
                                normals.push(dir(cross(n, e)));
                            }
                        }
                    }
                    normals.extend(n.map(dir));
                }
            }
        }
        if let Kind::Mesh(_, true) = out.kind {
            // Each edge is seen from both sides.
            let mut kept: Vec<V> = Vec::new();
            for e in edges {
                if kept.iter().all(|k| cross(*k, e).len() > 1e-9) {
                    kept.push(e);
                }
            }
            edges = kept;
            let mut kept: Vec<V> = Vec::new();
            for p in corners {
                if kept.iter().all(|k| (*k - p).len() > 0.0) {
                    kept.push(p);
                }
            }
            corners = kept;
        }
        (out.corners, out.normals, out.edges) = (corners, normals, edges);
        out
    }

    /// The core's farthest reach along `d`.
    fn reach(&self, d: V) -> f64 {
        if let Kind::Cylinder(half, radius) = self.kind {
            let axis = turn(self.q, v(0.0, 1.0, 0.0));
            let along = d.dot(axis);
            let across = (d - axis * along).len();
            return self.at.dot(d) + along.abs() * half + across * radius;
        }
        self.corners
            .iter()
            .map(|p| p.dot(d))
            .fold(f64::NEG_INFINITY, f64::max)
    }

    /// How far `p`, placed, is outside the shape; negative inside.
    pub fn outside(&self, p: V) -> f64 {
        let [x, y, z, w] = self.q;
        let p = turn([-x, -y, -z, w], p - self.at);
        let core = match &self.kind {
            Kind::Point => p.len(),
            Kind::Segment(h) => (p - v(0.0, p.y.clamp(-h, *h), 0.0)).len(),
            Kind::Box(h) => {
                let d = v(p.x.abs() - h.x, p.y.abs() - h.y, p.z.abs() - h.z);
                let out = v(d.x.max(0.0), d.y.max(0.0), d.z.max(0.0)).len();
                out + d.x.max(d.y).max(d.z).min(0.0)
            }
            Kind::Cylinder(half, radius) => {
                let (side, end) = (v(p.x, 0.0, p.z).len() - radius, p.y.abs() - half);
                v(side.max(0.0), end.max(0.0), 0.0).len() + side.max(end).min(0.0)
            }
            Kind::Mesh(triangles, solid) => {
                let over = triangles
                    .iter()
                    .filter_map(|t| {
                        let n = cross(t[1] - t[0], t[2] - t[0]).unit()?;
                        Some((p - t[0]).dot(n))
                    })
                    .fold(f64::NEG_INFINITY, f64::max);
                if *solid && over <= 0.0 {
                    over
                } else {
                    triangles
                        .iter()
                        .map(|t| to_triangle(p, t))
                        .fold(f64::INFINITY, f64::min)
                }
            }
        };
        core - self.radius
    }

    /// Whether every face of it is flat: a box, a triangle or a hull.
    fn is_flat(&self) -> bool {
        matches!(self.kind, Kind::Box(_) | Kind::Mesh(..))
    }

    pub fn placed(&self, p: Vec3) -> V {
        turn(self.q, v(f64::from(p.x), f64::from(p.y), f64::from(p.z))) + self.at
    }
}

/// The distance from `p` to a triangle: to its plane when over it, and else to its nearest edge.
fn to_triangle(p: V, t: &[V; 3]) -> f64 {
    let n = cross(t[1] - t[0], t[2] - t[0]).unit();
    let mut over = n.is_some();
    let mut least = f64::INFINITY;
    for i in 0..3 {
        let (a, e) = (t[i], t[(i + 1) % 3] - t[i]);
        if let Some(n) = n {
            over &= cross(n, e).dot(p - a) >= 0.0;
        }
        let along = ((p - a).dot(e) / e.dot(e).max(f64::MIN_POSITIVE)).clamp(0.0, 1.0);
        least = least.min((p - a - e * along).len());
    }
    match n {
        Some(n) if over => (p - t[0]).dot(n).abs(),
        _ => least,
    }
}

/// How far moving `b` along the unit `n` must go to part the shapes.
pub(super) fn push(a: &Ref, b: &Ref, n: V) -> f64 {
    a.reach(n) + b.reach(-n) + a.radius + b.radius
}

/// The least push there is, negative when some direction shows the shapes apart (and then only the
/// widest gap these directions show).
pub(super) fn least_push(a: &Ref, b: &Ref) -> (f64, V) {
    let mut best = (f64::INFINITY, V::Y);
    let mut attempt = |n: V| {
        for n in [n, -n] {
            let p = push(a, b, n);
            if p < best.0 {
                best = (p, n);
            }
        }
    };
    let flat = |s: &Ref| !matches!(s.kind, Kind::Cylinder(..));
    if flat(a) && flat(b) {
        a.normals.iter().chain(&b.normals).for_each(|n| attempt(*n));
        for e in &a.edges {
            for f in &b.edges {
                let n = cross(*e, *f);
                if n.len() > 1e-9 {
                    attempt(n.unit().unwrap());
                }
            }
        }
        if let (Kind::Segment(_), Kind::Segment(_)) = (&a.kind, &b.kind) {
            // Parallel ones part along anything square to them.
            attempt(a.edges[0].any_perpendicular());
        }
        return best;
    }
    // A spiral over the sphere, then the best few walked downhill with a shrinking step.
    let mut tried: Vec<(f64, V)> = Vec::new();
    const COUNT: usize = 3000;
    for i in 0..COUNT {
        let y = 1.0 - 2.0 * (i as f64 + 0.5) / COUNT as f64;
        let r = (1.0 - y * y).sqrt();
        let turn = i as f64 * 2.399_963_229_728_653;
        let n = v(r * turn.cos(), y, r * turn.sin());
        tried.push((push(a, b, n), n));
    }
    tried.sort_by(|x, y| x.0.total_cmp(&y.0));
    let mut starts: Vec<(f64, V)> = Vec::new();
    for t in tried {
        if starts.iter().all(|s| s.1.dot(t.1) < 0.98) {
            starts.push(t);
            if starts.len() == 12 {
                break;
            }
        }
    }
    let mut best = (f64::INFINITY, V::Y);
    for (mut least, mut n) in starts {
        let mut step = 0.05;
        while step > 1e-9 {
            let u = n.any_perpendicular();
            let w = cross(n, u);
            let mut moved = false;
            for k in 0..8 {
                let t = f64::from(k) * std::f64::consts::FRAC_PI_4;
                let next = (n + (u * t.cos() + w * t.sin()) * step).unit().unwrap();
                let p = push(a, b, next);
                if p < least - 1e-6 * step {
                    (least, n, moved) = (p, next, true);
                }
            }
            if !moved {
                step *= 0.5;
            }
        }
        if least < best.0 {
            best = (least, n);
        }
    }
    best
}

/// The least push between a cylinder and a core of corners and edges, by every way out there can be.
/// The boundary of the two's difference is made of pieces that each fix the way out or leave it one
/// turn: a face of the flat one, an end of the cylinder, a corner against the cylinder's side (square to
/// its axis), or an edge against a rim (square to the edge). Each turn is scanned and its low points
/// closed in on, so nothing here depends on where a search starts. `None` without a cylinder. Of two
/// cylinders it leaves out a rim against a rim, which has two turns.
pub(super) fn least_push_by_pieces(a: &Ref, b: &Ref) -> Option<f64> {
    let (round, flat) = match (&a.kind, &b.kind) {
        (Kind::Cylinder(..), _) => (a, b),
        (_, Kind::Cylinder(..)) => (b, a),
        _ => return None,
    };
    let two = matches!(flat.kind, Kind::Cylinder(..));
    let either = |n: V| push(a, b, n).min(push(a, b, -n));
    let [x, axis, z] =
        [v(1.0, 0.0, 0.0), v(0.0, 1.0, 0.0), v(0.0, 0.0, 1.0)].map(|e| turn(round.q, e));
    let other = two.then(|| turn(flat.q, v(0.0, 1.0, 0.0)));
    let mut least = either(axis).min(other.map_or(f64::INFINITY, either));
    for n in &flat.normals {
        least = least.min(either(*n));
    }
    const STEPS: usize = 256;
    let step = std::f64::consts::PI / STEPS as f64;
    let mut scan = |u: V, w: V| {
        let at = |t: f64| either(u * t.cos() + w * t.sin());
        let row: Vec<f64> = (0..STEPS).map(|i| at(i as f64 * step)).collect();
        for i in 0..STEPS {
            let (before, after) = (row[(i + STEPS - 1) % STEPS], row[(i + 1) % STEPS]);
            // No low point round one well over the best can come below it.
            if row[i] > before || row[i] > after || row[i] > least + 0.05 {
                continue;
            }
            let (mut lo, mut hi) = ((i as f64 - 1.0) * step, (i as f64 + 1.0) * step);
            for _ in 0..60 {
                let (p, q) = (lo + (hi - lo) * 0.382, lo + (hi - lo) * 0.618);
                let (f, g) = (at(p), at(q));
                least = least.min(f).min(g);
                if f <= g {
                    hi = q;
                } else {
                    lo = p;
                }
            }
        }
    };
    // Half a turn is enough, since each way is tried both ways round.
    scan(x, z);
    for e in flat.edges.iter().chain(&other) {
        let u = e.any_perpendicular();
        scan(u, cross(*e, u));
    }
    Some(least)
}

/// How wrong a contact is.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Judged {
    /// The gap against the true one: how much too wide, and how much too narrow (metres).
    pub too_wide: f64,
    pub too_narrow: f64,
    /// The worst a point is off its shapes or its gap (metres).
    pub off: f64,
    pub overlapping: bool,
}

/// Holds a contact against the reference, one proof a side.
pub(super) fn judge(a: &Ref, b: &Ref, c: &Contact) -> Judged {
    let n = V::of(c.normal).unit().unwrap();
    let nearest = c
        .points()
        .iter()
        .min_by(|p, q| p.gap.total_cmp(&q.gap))
        .unwrap();
    let gap = f64::from(nearest.gap);
    let mut out = Judged {
        overlapping: gap < 0.0,
        ..Judged::default()
    };
    // The plane square to the normal parts them by `held`, so they are at least that far apart; and
    // when they overlap, moving B by `-held` parts them.
    let held = -push(a, b, n);
    if gap >= 0.0 {
        out.too_wide = (gap - held).max(0.0);
        let (p, q) = (a.placed(nearest.on_a), b.placed(nearest.on_b));
        let reached = (q - p).len() + a.outside(p).max(0.0) + b.outside(q).max(0.0);
        out.too_narrow = (reached - gap).max(0.0);
    } else {
        // A push the size of the gap must part them, and there must be none smaller.
        out.too_wide = (gap - held).max(0.0);
        let two = matches!((&a.kind, &b.kind), (Kind::Cylinder(..), Kind::Cylinder(..)));
        let pieces = least_push_by_pieces(a, b);
        // The pieces are every way out of a cylinder whose core the other's core is in, but for the
        // rims of two. While only the radii overlap the points show the gap to be the least.
        if let Some(least) = pieces.filter(|_| !two && -held > a.radius + b.radius) {
            assert!(
                -held >= least - 1e-9,
                "the reference is over a push that parts them: {least:e}, {held:e}"
            );
        }
        let least = match pieces {
            Some(least) if two => least.min(least_push(a, b).0),
            Some(least) => least,
            None => least_push(a, b).0,
        };
        out.too_narrow = (-gap - least.max(0.0)).max(0.0);
    }
    // Between two flat-sided shapes a point is on both surfaces, so it is no more inside than out.
    // A round one's outline is a polygon inside it, and its points with it.
    let flat = a.is_flat() && b.is_flat();
    let off = |s: &Ref, p: V| {
        let out = s.outside(p);
        if flat {
            out.abs()
        } else {
            out
        }
    };
    for p in c.points() {
        let (x, y) = (a.placed(p.on_a), b.placed(p.on_b));
        let apart = y - x;
        out.off = out
            .off
            .max(off(a, x))
            .max(off(b, y))
            .max((apart - n * f64::from(p.gap)).len());
    }
    out
}
