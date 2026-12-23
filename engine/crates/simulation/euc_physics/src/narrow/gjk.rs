//! GJK: the closest points of two cores that are apart.
//!
//! It works on the points `a - b`, of A's core less B's. Every step has a proof of how good its answer
//! is: the best iterate's length is a distance two real points stand at, and the farthest any plane
//! square to an iterate holds the cores apart is one they cannot be nearer than.

use super::analytic::{on_triangle, Closest};
use super::shape::Solid;
use super::vec::V;

/// Cores nearer than this, in metres, count as touching, and the overlap search answers for them:
/// rounding would show in the direction between closer points.
pub(crate) const TOUCHING: f64 = 1e-9;

const MAX_STEPS: usize = 128;

pub(crate) enum Gap {
    /// Farther apart than was asked about.
    Beyond,
    Apart(Closest),
    Touching,
}

#[derive(Clone, Copy)]
struct Corner {
    a: V,
    b: V,
    w: V,
}

struct Simplex {
    corners: [Corner; 4],
    weights: [f64; 4],
    len: usize,
}

impl Simplex {
    fn sum(&self, of: impl Fn(&Corner) -> V) -> V {
        (0..self.len).fold(V::ZERO, |s, i| s + of(&self.corners[i]) * self.weights[i])
    }

    /// Cuts the simplex down to the part holding its point nearest the origin, and returns that
    /// point, or `None` when the origin is inside.
    fn reduce(&mut self) -> Option<V> {
        let w = |i: usize| self.corners[i].w;
        let mut keep = [0usize, 1, 2];
        let mut weights = [1.0, 0.0, 0.0];
        match self.len {
            1 => {}
            2 => {
                let ab = w(1) - w(0);
                let len2 = ab.dot(ab);
                let t = if len2 > 0.0 {
                    (-w(0).dot(ab) / len2).clamp(0.0, 1.0)
                } else {
                    0.0
                };
                weights = [1.0 - t, t, 0.0];
            }
            3 => weights = on_triangle(V::ZERO, [w(0), w(1), w(2)]),
            _ => {
                let mut least = f64::INFINITY;
                for (face, apex) in [
                    ([0, 1, 2], 3),
                    ([0, 1, 3], 2),
                    ([0, 2, 3], 1),
                    ([1, 2, 3], 0),
                ] {
                    let [a, b, c] = face.map(w);
                    let n = (b - a).cross(c - a);
                    let (inner, outer) = (n.dot(w(apex) - a), -n.dot(a));
                    // The origin is behind this face, on the apex's side.
                    if inner * outer > 0.0 {
                        continue;
                    }
                    let q = on_triangle(V::ZERO, [a, b, c]);
                    let at = a * q[0] + b * q[1] + c * q[2];
                    if at.dot(at) < least {
                        (least, keep, weights) = (at.dot(at), face, q);
                    }
                }
                if least == f64::INFINITY {
                    return None;
                }
            }
        }
        let old = self.corners;
        self.len = 0;
        for (i, weight) in keep.iter().zip(weights) {
            if weight > 0.0 {
                self.corners[self.len] = old[*i];
                self.weights[self.len] = weight;
                self.len += 1;
            }
        }
        Some(self.sum(|c| c.w))
    }
}

/// How far apart the cores are, looking no farther than `within`.
pub(crate) fn distance(a: &Solid<'_>, b: &Solid<'_>, within: f64) -> Gap {
    let scale = a.reach() + b.reach() + b.at.at.len();
    let rounding = 16.0 * f64::EPSILON * scale;
    let start = (a.centre() - b.centre()).unit().unwrap_or(V::Y);
    let corner = |towards: V| {
        let (pa, pb) = (a.support(towards), b.support(-towards));
        Corner {
            a: pa,
            b: pb,
            w: pa - pb,
        }
    };
    let first = corner(-start);
    let mut simplex = Simplex {
        corners: [first; 4],
        weights: [1.0, 0.0, 0.0, 0.0],
        len: 1,
    };
    let mut near = first.w;
    let (mut held, mut normal) = (f64::NEG_INFINITY, V::Y);
    for _ in 0..MAX_STEPS {
        let len = near.len();
        if len <= TOUCHING.max(rounding) {
            return Gap::Touching;
        }
        let Some(unit) = near.unit() else {
            return Gap::Touching;
        };
        let c = corner(-unit);
        let apart = unit.dot(c.w);
        if apart > held {
            (held, normal) = (apart, -unit);
            if held > within {
                return Gap::Beyond;
            }
        }
        if len - held <= rounding + 1e-13 * len {
            break;
        }
        let so_far = Corner {
            a: simplex.sum(|c| c.a),
            b: simplex.sum(|c| c.b),
            w: near,
        };
        let known = simplex.corners[..simplex.len].iter().any(|k| k.w == c.w);
        if !known {
            simplex.corners[simplex.len] = c;
            simplex.len += 1;
            match simplex.reduce() {
                // A plane that holds the cores apart outweighs a flat simplex that says otherwise.
                None if held <= rounding => return Gap::Touching,
                Some(p) if p.dot(p) < near.dot(near) => {
                    near = p;
                    continue;
                }
                _ => {}
            }
        }
        // The corners are so close or so flat, as a round shape's are, that rounding decided which to
        // keep. Carry on from the point itself: the new corner is always a step down from it.
        simplex.corners = [so_far, c, c, c];
        simplex.len = 2;
        match simplex.reduce() {
            Some(p) if p.dot(p) < near.dot(near) => near = p,
            _ => {
                simplex.corners[0] = so_far;
                simplex.weights[0] = 1.0;
                simplex.len = 1;
                break;
            }
        }
    }
    if held <= 0.0 {
        return Gap::Touching;
    }
    Gap::Apart(Closest {
        normal,
        gap: near.len(),
        pair: Some([simplex.sum(|c| c.a), simplex.sum(|c| c.b)]),
    })
}
