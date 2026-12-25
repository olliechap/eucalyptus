//! The least push that parts two overlapping cores, for the pairs with no list of axes.
//!
//! It grows a polytope inside the points `a - b` until its nearest face is a face of the whole, which
//! for flat-sided shapes is exact. Every direction it looks along is itself a push that parts the
//! cores, so the best one so far is an upper bound, and the nearest face a lower one: the search ends
//! when they meet. A face's distance is signed, so the search also holds when the cores only touch and
//! the origin lies on the boundary or a rounding outside it.
//!
//! Something deep inside a cylinder and near its axis has almost the same way out all round, and there the
//! steps run out first, spent evenly on every way. Each way tried is then followed down the cylinder's side,
//! and as many steps again go to one way after another, the best first, each until nothing near it can be
//! better than what was found.

use super::analytic::{on_triangle, Closest};
use super::sat::push_along;
use super::shape::{Core, Solid};
use super::vec::V;

const MAX_STEPS: usize = 128;
/// Steps more, near the best directions so far in turn, for a search that used those up.
const LAST_STEPS: usize = 128;
/// The least cosine between a face and such a direction for the face to be near it: a tenth of a radian,
/// which is over twice as far apart as the first steps leave the directions round a cylinder.
const NEAR_BEST: f64 = 0.995;
/// Ways out through a cylinder's side tried from each way.
const SIDE_TURNS: usize = 6;
/// The bounds this close, in metres, end the search.
const TOLERANCE: f64 = 1e-9;

#[derive(Clone, Copy)]
struct Corner {
    a: V,
    b: V,
    w: V,
}

#[derive(Clone, Copy)]
struct Facet {
    corners: [u32; 3],
    /// The facet across the edge from each corner to the next.
    across: [u32; 3],
    normal: V,
    /// The plane's signed distance from the origin; infinite for a sliver, which has no plane worth
    /// asking about.
    off: f64,
}

/// An edge of the hole a step makes, as the facet removed had it, and the facet left on its other side.
#[derive(Clone, Copy)]
struct Edge {
    ends: [u32; 2],
    outside: u32,
}

/// Searches that ended before the bounds met: at the step limit, on a surface that rounding left
/// open, or on one with no volume. The push they gave parts the cores, but a smaller one may do.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Unproven {
    pub count: u64,
    /// The widest a search's bounds were apart (metres).
    pub worst: f64,
}

/// The growing polytope, kept between calls so a warm search allocates nothing.
#[derive(Default)]
pub(crate) struct Polytope {
    /// Counted since the scratch was made.
    pub unproven: Unproven,
    /// The way the pair was parted last tick: tried first by the next search, and kept unless another is
    /// better by more than the tolerance.
    pub last: Option<V>,
    corners: Vec<Corner>,
    facets: Vec<Facet>,
    /// The facets a step removes, and the edges round them.
    patch: Vec<u32>,
    horizon: Vec<Edge>,
    /// The directions the first steps looked along, each with its push.
    tried: Vec<(V, f64)>,
}

/// Room for every search: a step adds a corner, and a closed surface of `n` corners has `2n - 4`
/// triangles and `3n - 6` edges.
const MAX_CORNERS: usize = MAX_STEPS + LAST_STEPS + 4;

impl Polytope {
    pub fn new() -> Polytope {
        Polytope {
            unproven: Unproven::default(),
            last: None,
            corners: Vec::with_capacity(MAX_CORNERS),
            facets: Vec::with_capacity(2 * MAX_CORNERS),
            patch: Vec::with_capacity(2 * MAX_CORNERS),
            horizon: Vec::with_capacity(6 * MAX_CORNERS),
            tried: Vec::with_capacity(MAX_STEPS),
        }
    }

    fn add_facet(&mut self, corners: [u32; 3], across: [u32; 3], rounding: f64) {
        let [a, b, c] = corners.map(|i| self.corners[i as usize].w);
        let (ab, ac) = (b - a, c - a);
        let cross = ab.cross(ac);
        let longest = ab.len().max(ac.len()).max((c - b).len());
        let (normal, off) = match cross.unit() {
            // Its height is above rounding, so its plane means something.
            Some(n) if cross.len() > 64.0 * rounding * longest => (n, n.dot(a)),
            _ => (V::Y, f64::INFINITY),
        };
        self.facets.push(Facet {
            corners,
            across,
            normal,
            off,
        });
    }

    /// Four far-apart corners, or `false` when the points have no volume.
    fn start(&mut self, corner: &impl Fn(V) -> Corner, rounding: f64) -> bool {
        let apart = 1e3 * rounding;
        let mut span = (corner(V::axis(0)), corner(-V::axis(0)));
        for i in 1..3 {
            let next = (corner(V::axis(i)), corner(-V::axis(i)));
            if (next.0.w - next.1.w).len() > (span.0.w - span.1.w).len() {
                span = next;
            }
        }
        let (a, b) = span;
        let Some(line) = (b.w - a.w).unit() else {
            return false;
        };
        let height = |w: V| (w - a.w).cross(line).len();
        let side = line.any_perpendicular();
        let other = line.cross(side);
        let mut c = corner(side);
        for d in [-side, other, -other] {
            let next = corner(d);
            if height(next.w) > height(c.w) {
                c = next;
            }
        }
        if height(c.w) <= apart {
            return false;
        }
        let Some(up) = (b.w - a.w).cross(c.w - a.w).unit() else {
            return false;
        };
        let (above, below) = (corner(up), corner(-up));
        let rise = |k: &Corner| (k.w - a.w).dot(up);
        let (d, upward) = if rise(&above) >= -rise(&below) {
            (above, true)
        } else {
            (below, false)
        };
        if rise(&d).abs() <= apart {
            return false;
        }
        self.corners.extend([a, b, c, d]);
        let (faces, across) = if upward {
            (
                [[0, 2, 1], [0, 1, 3], [1, 2, 3], [2, 0, 3]],
                [[3, 2, 1], [0, 2, 3], [0, 3, 1], [0, 1, 2]],
            )
        } else {
            (
                [[0, 1, 2], [1, 0, 3], [2, 1, 3], [0, 2, 3]],
                [[1, 2, 3], [0, 3, 2], [0, 1, 3], [0, 2, 1]],
            )
        };
        for (f, next) in faces.into_iter().zip(across) {
            self.add_facet(f, next, rounding);
        }
        true
    }

    /// Replaces the patch of facets round `nearest` that the new corner sees with ones running to it.
    /// `false` when rounding has left the surface no longer closed, and the search has to end.
    fn grow(&mut self, nearest: usize, c: Corner, rounding: f64) -> bool {
        self.horizon.clear();
        self.patch.clear();
        self.patch.push(nearest as u32);
        // One connected patch, so what is left has one hole. A sliver has no side to see it from, and
        // goes with its neighbour.
        let mut next = 0;
        while next < self.patch.len() {
            let f = self.facets[self.patch[next] as usize];
            next += 1;
            for across in f.across {
                if self.patch.contains(&across) {
                    continue;
                }
                let Some(g) = self.facets.get(across as usize) else {
                    return false;
                };
                if g.off == f64::INFINITY || g.normal.dot(c.w) - g.off > rounding {
                    self.patch.push(across);
                }
            }
        }
        for i in 0..self.patch.len() {
            let f = self.facets[self.patch[i] as usize];
            for k in 0..3 {
                let (from, to) = (f.corners[k], f.corners[(k + 1) % 3]);
                match self.horizon.iter().position(|e| e.ends == [to, from]) {
                    Some(at) => {
                        self.horizon.swap_remove(at);
                    }
                    None => self.horizon.push(Edge {
                        ends: [from, to],
                        outside: f.across[k],
                    }),
                }
            }
        }
        self.patch.sort_unstable();
        for i in self.patch.iter().rev() {
            self.facets.swap_remove(*i as usize);
            // The last facet has taken its place.
            let was = self.facets.len() as u32;
            let Some(moved) = self.facets.get(*i as usize).copied() else {
                continue;
            };
            for next in moved.across {
                // One already removed may be past the end.
                if let Some(g) = self.facets.get_mut(next as usize) {
                    for back in g.across.iter_mut().filter(|n| **n == was) {
                        *back = *i;
                    }
                }
            }
            for e in self.horizon.iter_mut().filter(|e| e.outside == was) {
                e.outside = *i;
            }
        }
        let new = self.corners.len() as u32;
        self.corners.push(c);
        let first = self.facets.len() as u32;
        for i in 0..self.horizon.len() {
            let Edge {
                ends: [from, to],
                outside,
            } = self.horizon[i];
            // The new facets on the edges that run from this one's end and to its start. The edges of a
            // hole make a loop; where rounding has left them open there is none, and the next step to
            // look there ends the search.
            let beside = |end: usize, at: u32| {
                let next = self.horizon.iter().position(|e| e.ends[end] == at);
                next.map_or(u32::MAX, |i| first + i as u32)
            };
            let across = [outside, beside(0, to), beside(1, from)];
            if let Some(g) = self.facets.get_mut(outside as usize) {
                for k in 0..3 {
                    if (g.corners[k], g.corners[(k + 1) % 3]) == (to, from) {
                        g.across[k] = first + i as u32;
                    }
                }
            }
            self.add_facet([from, to, new], across, rounding);
        }
        // A closed surface of triangles has two fewer than twice its corners.
        self.horizon.len() >= 3 && self.facets.len() <= 2 * self.corners.len() - 4
    }

    /// The nearest facet of those that `counts`.
    fn nearest(&self, counts: impl Fn(&Facet) -> bool) -> Option<usize> {
        let mut best: Option<usize> = None;
        for (i, f) in self.facets.iter().enumerate() {
            if counts(f) && f.off < best.map_or(f64::INFINITY, |b| self.facets[b].off) {
                best = Some(i);
            }
        }
        best
    }

    /// The nearest facet near the way `near`, or near the next best one tried when every facet there is
    /// at `most` or further, so that no push there is less. `None` when no way is left: ways near one
    /// already looked at are left out with it, so a push just past the edge of that look may stay unseen.
    fn nearest_open(&mut self, near: &mut V, most: f64) -> Option<usize> {
        loop {
            let i = self.nearest(|f| f.normal.dot(*near) > NEAR_BEST);
            if i.is_some_and(|i| self.facets[i].off < most) {
                return i;
            }
            *near = self.next_way(*near)?;
        }
    }

    /// Takes the ways near `done` off those tried, and then the best that is left, which it gives.
    fn next_way(&mut self, done: V) -> Option<V> {
        self.tried.retain(|t| t.0.dot(done) <= NEAR_BEST);
        let mut best = 0;
        for (i, t) in self.tried.iter().enumerate() {
            if t.1 < self.tried[best].1 {
                best = i;
            }
        }
        (best < self.tried.len()).then(|| self.tried.swap_remove(best).0)
    }

    /// The point of each core that makes up the surface's point nearest `p`: where the two would last
    /// touch as they part.
    fn touching(&self, p: V) -> Option<(V, V)> {
        let mut least = f64::INFINITY;
        let mut found = None;
        for f in self.facets.iter().filter(|f| f.off < f64::INFINITY) {
            let t = f.corners.map(|i| self.corners[i as usize]);
            let weights = on_triangle(p, t.map(|c| c.w));
            let mix =
                |of: fn(&Corner) -> V| (0..3).fold(V::ZERO, |s, i| s + of(&t[i]) * weights[i]);
            let miss = mix(|c| c.w) - p;
            if miss.dot(miss) < least {
                least = miss.dot(miss);
                found = Some((mix(|c| c.a), mix(|c| c.b)));
            }
        }
        found
    }
}

/// The least push that parts the cores. One that may be over the least by more than the tolerance is
/// counted in `scratch.unproven`.
pub(crate) fn least_push(a: &Solid<'_>, b: &Solid<'_>, scratch: &mut Polytope) -> Closest {
    let scale = a.reach() + b.reach() + b.at.at.len();
    let rounding = 4.0 * f64::EPSILON * scale;
    let tolerance = TOLERANCE.max(64.0 * rounding);
    let corner = |towards: V| {
        let (pa, pb) = (a.support(towards), b.support(-towards));
        Corner {
            a: pa,
            b: pb,
            w: pa - pb,
        }
    };

    // Directions worth trying first: they are often the answer, and then the search only has to
    // prove it.
    let mut best = (V::Y, f64::INFINITY);
    let mut slack = 0.0;
    if let Some(n) = scratch.last {
        best = (n, push_along(a, b, n));
        slack = tolerance;
    }
    seeds(a, b, |n| {
        let push = push_along(a, b, n);
        if push < best.1 - slack {
            best = (n, push);
        }
    });

    for (round, hull, out) in [(a, b, 1.0), (b, a, -1.0)] {
        if let Some(n) = through_the_side(round, hull) {
            let push = push_along(a, b, n * out);
            if push < best.1 - slack {
                best = (n * out, push);
            }
        }
    }

    let mut lower = f64::NEG_INFINITY;
    scratch.corners.clear();
    scratch.facets.clear();
    scratch.tried.clear();
    if scratch.start(&corner, rounding) {
        // The way near which the last steps look.
        let mut near = V::ZERO;
        for step in 0..MAX_STEPS + LAST_STEPS {
            let anywhere = step < MAX_STEPS;
            if step == MAX_STEPS {
                // The steps ran out.
                for t in &mut scratch.tried {
                    *t = down_the_side(a, b, *t, tolerance);
                    if t.1 < best.1 - tolerance {
                        best = *t;
                    }
                }
                near = best.0;
            }
            let next = if anywhere {
                scratch.nearest(|_| true)
            } else {
                scratch.nearest_open(&mut near, best.1 - tolerance)
            };
            let Some(i) = next else {
                break;
            };
            let f = scratch.facets[i];
            // Only the nearest facet of all bounds the push from below.
            if anywhere {
                lower = f.off;
            }
            let c = corner(f.normal);
            let push = c.w.dot(f.normal);
            // A seed keeps its place unless it is beaten by more than rounding.
            if push < best.1 - tolerance {
                best = (f.normal, push);
                near = f.normal;
            }
            if best.1 - lower <= tolerance {
                break;
            }
            if push - f.off <= tolerance {
                if anywhere {
                    break;
                }
                // The least there is near this way.
                let Some(way) = scratch.next_way(near) else {
                    break;
                };
                near = way;
                continue;
            }
            if anywhere {
                scratch.tried.push((f.normal, push));
            }
            if !scratch.grow(i, c, rounding) {
                break;
            }
        }
    }

    let (normal, push) = best;
    // A seed is kept when it is within one tolerance of the push the search ended on, and that one is
    // within another of the lower bound.
    let error = push - lower;
    if error > 2.0 * tolerance {
        scratch.unproven.count += 1;
        scratch.unproven.worst = scratch.unproven.worst.max(error);
    }
    // On a surface with no volume the search never ran, and the clip says where.
    let pair = scratch.touching(normal * push).map(|(on_a, on_b)| {
        let middle = (on_a + on_b) * 0.5;
        let half = normal * (push * 0.5);
        [middle + half, middle - half]
    });
    Closest {
        normal,
        gap: -push,
        pair,
    }
}

/// The shortest way to push a hull out through a cylinder's side, or `None` for other cores.
///
/// Seen along the cylinder's axis the hull is an outline and the push square to the axis is the radius
/// and how far the outline reaches past the axis the other way. From an axis inside the outline that is
/// least square to one of its edges, and from one outside it may be straight away from a corner.
fn through_the_side(round: &Solid<'_>, other: &Solid<'_>) -> Option<V> {
    let (Core::Cylinder { .. }, Core::Hull(hull)) = (round.core, other.core) else {
        return None;
    };
    let axis = round.at.cols[1];
    let (up, middle) = (other.at.inv_dir(axis), other.at.inv_point(round.at.at));
    let from = |i: u16| {
        let p = V::of(hull.vertices[usize::from(i)]) - middle;
        p - up * p.dot(up)
    };
    // A way across the axis, and how far the outline reaches that way: the hull goes the other way.
    let mut best: Option<(V, f64)> = None;
    let mut attempt = |n: V, reach: f64| {
        if best.is_none_or(|(_, least)| reach < least) {
            best = Some((n, reach));
        }
    };
    let centre = from_middle(hull, middle, up);
    for [p, q, f, g] in &hull.edges {
        let [f, g] = [f, g].map(|f| hull.faces[usize::from(*f)].normal.dot(up) > 0.0);
        if f == g {
            continue;
        }
        let (p, q) = (from(*p), from(*q));
        // An edge along the axis is a corner of the outline.
        if let Some(n) = (q - p).cross(up).unit() {
            let n = if centre.dot(n) <= p.dot(n) { n } else { -n };
            attempt(n, p.dot(n).max(q.dot(n)));
        }
    }
    let corners = || (0..hull.vertices.len() as u16).map(from);
    let nearest = corners().min_by(|p, q| p.dot(*p).total_cmp(&q.dot(*q)))?;
    if let Some(n) = nearest.unit() {
        let reach = corners().map(|p| p.dot(-n)).fold(f64::MIN, f64::max);
        attempt(-n, reach);
    }
    best.map(|(n, _)| other.at.dir(-n))
}

/// The hull's middle from `middle`, square to `up`.
fn from_middle(hull: &super::hull::Hull, middle: V, up: V) -> V {
    let c = hull.centre - middle;
    c - up * c.dot(up)
}

/// A way tried, or the shortest way out through a cylinder's side near it. While one point of the other
/// core stays the last to leave, that way is straight from the axis through the point, unless another
/// point is last to leave there: then it is where the two leave together. With the point near the axis
/// the push hardly differs all round, and facets would take many steps to follow it down.
fn down_the_side(a: &Solid<'_>, b: &Solid<'_>, way: (V, f64), tolerance: f64) -> (V, f64) {
    let mut best = way;
    for (round, other, out) in [(a, b, 1.0), (b, a, -1.0)] {
        if !matches!(round.core, Core::Cylinder { .. }) {
            continue;
        }
        let axis = round.at.cols[1];
        let last = |n: V| other.support(n * -out);
        let through = |point: V| {
            let from = point - round.at.at;
            ((from - axis * from.dot(axis)) * out).unit()
        };
        let mut point = last(best.0);
        let mut next = through(point);
        for _ in 0..SIDE_TURNS {
            let Some(n) = next else {
                break;
            };
            let (push, there) = (push_along(a, b, n), last(n));
            if push < best.1 - tolerance {
                best = (n, push);
                next = through(there);
                point = there;
            } else if (there - point).len() > 0.0 {
                let both = (there - point).cross(axis).unit();
                next = both.map(|t| if t.dot(best.0 + n) < 0.0 { -t } else { t });
            } else {
                break;
            }
        }
    }
    best
}

/// The flat faces a pair is likeliest to part along, and two cylinders' closest sides.
fn seeds(a: &Solid<'_>, b: &Solid<'_>, mut attempt: impl FnMut(V)) {
    let toward = b.centre() - a.centre();
    let mut both = |n: V| {
        let n = if n.dot(toward) >= 0.0 { n } else { -n };
        attempt(n);
        attempt(-n);
    };
    for s in [a, b] {
        match s.core {
            Core::Box(_) => s.at.cols.into_iter().for_each(&mut both),
            Core::Cylinder { .. } => both(s.at.cols[1]),
            Core::Triangle([p, q, r]) => {
                if let Some(n) = (q - p).cross(r - p).unit() {
                    both(s.at.dir(n));
                }
            }
            _ => {}
        }
    }
    let round = |s: &Solid<'_>| matches!(s.core, Core::Cylinder { .. } | Core::Segment(_));
    if round(a) && round(b) {
        let (u, w) = (a.at.cols[1], b.at.cols[1]);
        if let Some(n) = u.cross(w).unit() {
            both(n);
        }
        for axis in [u, w] {
            if let Some(n) = (toward - axis * toward.dot(axis)).unit() {
                both(n);
            }
        }
    }
}
