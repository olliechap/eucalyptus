//! The least push that parts two overlapping cores, for the pairs with no list of axes.
//!
//! It grows a polytope inside the points `a - b` until its nearest face is a face of the whole, which
//! for flat-sided shapes is exact. Every direction it looks along is itself a push that parts the
//! cores, so the best one so far is an upper bound, and the nearest face a lower one: the search ends
//! when they meet. A face's distance is signed, so the search also holds when the cores only touch and
//! the origin lies on the boundary or a rounding outside it.
//!
//! Something deep inside a cylinder and near its axis has almost the same way out all round, and there the
//! steps run out first, spent evenly on every way. As many again then go to the best way alone.

use super::analytic::{on_triangle, Closest};
use super::sat::push_along;
use super::shape::{Core, Solid};
use super::vec::V;

const MAX_STEPS: usize = 128;
/// Steps more, near the best direction so far, for a search that used those up.
const LAST_STEPS: usize = 128;
/// The least cosine between a face and that direction for the face to be near it: a tenth of a radian,
/// which is over twice as far apart as the first steps leave the directions round a cylinder.
const NEAR_BEST: f64 = 0.995;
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
    normal: V,
    /// The plane's signed distance from the origin; infinite for a sliver, which has no plane worth
    /// asking about.
    off: f64,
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
    corners: Vec<Corner>,
    facets: Vec<Facet>,
    /// The facets a step removes, and the edges round them.
    patch: Vec<u32>,
    horizon: Vec<[u32; 2]>,
}

/// Room for every search: a step adds a corner, and a closed surface of `n` corners has `2n - 4`
/// triangles and `3n - 6` edges.
const MAX_CORNERS: usize = MAX_STEPS + LAST_STEPS + 4;

impl Polytope {
    pub fn new() -> Polytope {
        Polytope {
            unproven: Unproven::default(),
            corners: Vec::with_capacity(MAX_CORNERS),
            facets: Vec::with_capacity(2 * MAX_CORNERS),
            patch: Vec::with_capacity(2 * MAX_CORNERS),
            horizon: Vec::with_capacity(6 * MAX_CORNERS),
        }
    }

    fn add_facet(&mut self, corners: [u32; 3], rounding: f64) {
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
        let faces = if upward {
            [[0, 2, 1], [0, 1, 3], [1, 2, 3], [2, 0, 3]]
        } else {
            [[0, 1, 2], [1, 0, 3], [2, 1, 3], [0, 2, 3]]
        };
        for f in faces {
            self.add_facet(f, rounding);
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
            for k in 0..3 {
                let (from, to) = (f.corners[k], f.corners[(k + 1) % 3]);
                let across = self.facets.iter().position(|g| {
                    (0..3).any(|m| g.corners[m] == to && g.corners[(m + 1) % 3] == from)
                });
                let Some(across) = across else {
                    return false;
                };
                if self.patch.contains(&(across as u32)) {
                    continue;
                }
                let g = self.facets[across];
                if g.off == f64::INFINITY || g.normal.dot(c.w) - g.off > rounding {
                    self.patch.push(across as u32);
                }
            }
        }
        for i in 0..self.patch.len() {
            let f = self.facets[self.patch[i] as usize];
            for k in 0..3 {
                let (from, to) = (f.corners[k], f.corners[(k + 1) % 3]);
                match self.horizon.iter().position(|e| *e == [to, from]) {
                    Some(at) => {
                        self.horizon.swap_remove(at);
                    }
                    None => self.horizon.push([from, to]),
                }
            }
        }
        self.patch.sort_unstable();
        for i in self.patch.iter().rev() {
            self.facets.swap_remove(*i as usize);
        }
        let new = self.corners.len() as u32;
        self.corners.push(c);
        for i in 0..self.horizon.len() {
            let [from, to] = self.horizon[i];
            self.add_facet([from, to, new], rounding);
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
    seeds(a, b, |n| {
        let push = push_along(a, b, n);
        if push < best.1 {
            best = (n, push);
        }
    });

    let mut lower = f64::NEG_INFINITY;
    scratch.corners.clear();
    scratch.facets.clear();
    if scratch.start(&corner, rounding) {
        for step in 0..MAX_STEPS + LAST_STEPS {
            let anywhere = step < MAX_STEPS;
            let Some(i) = scratch.nearest(|f| anywhere || f.normal.dot(best.0) > NEAR_BEST) else {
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
            }
            if best.1 - lower <= tolerance || push - f.off <= tolerance {
                break;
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
