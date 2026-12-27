//! Closed forms: closest points of points, segments and triangles, and a point against each core.

use super::shape::{sign, Core, Solid};
use super::vec::{v, V};

/// How two cores stand to each other: the unit direction from A to B, the gap between the cores
/// along it (negative when they overlap), and where they are nearest.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Closest {
    pub normal: V,
    pub gap: f64,
    /// A point of each core, `gap` apart along the normal: where they would first touch as they close,
    /// or last touch as they part. `None` when a whole face does and nothing picked a point on it.
    pub pair: Option<[V; 2]>,
}

impl Closest {
    pub fn flipped(self) -> Closest {
        Closest {
            normal: -self.normal,
            gap: self.gap,
            pair: self.pair.map(|[a, b]| [b, a]),
        }
    }

    /// From a pair of closest points, or `None` when they are the same point.
    pub fn between(on_a: V, on_b: V) -> Option<Closest> {
        let d = on_b - on_a;
        Some(Closest {
            normal: d.unit()?,
            gap: d.len(),
            pair: Some([on_a, on_b]),
        })
    }
}

/// The point of the segment `a`–`b` nearest `p`.
pub(crate) fn on_segment(p: V, a: V, b: V) -> V {
    let ab = b - a;
    let len2 = ab.dot(ab);
    if len2 <= 0.0 {
        return a;
    }
    let t = (p - a).dot(ab) / len2;
    if t <= 0.0 {
        a
    } else if t >= 1.0 {
        b
    } else {
        a + ab * t
    }
}

/// The closest points of segments `a` and `b`. The crossing of their lines is one candidate and each
/// end against the other segment four more, so near-parallel segments, where the crossing is
/// ill-conditioned, lose nothing.
pub(crate) fn segments(a: [V; 2], b: [V; 2]) -> (V, V) {
    let ends = [
        (a[0], on_segment(a[0], b[0], b[1])),
        (a[1], on_segment(a[1], b[0], b[1])),
        (on_segment(b[0], a[0], a[1]), b[0]),
        (on_segment(b[1], a[0], a[1]), b[1]),
    ];
    let far = |(p, q): (V, V)| (q - p).dot(q - p);
    let mut best = ends[0];
    for pair in &ends[1..] {
        if far(*pair) < far(best) {
            best = *pair;
        }
    }
    let (u, w, r) = (a[1] - a[0], b[1] - b[0], a[0] - b[0]);
    let (uu, ww, uw) = (u.dot(u), w.dot(w), u.dot(w));
    let det = uu * ww - uw * uw;
    if det > 0.0 {
        let s = (uw * w.dot(r) - ww * u.dot(r)) / det;
        if s > 0.0 && s < 1.0 {
            let p = a[0] + u * s;
            let q = on_segment(p, b[0], b[1]);
            let crossing = (on_segment(q, a[0], a[1]), q);
            if far(crossing) < far(best) {
                best = crossing;
            }
        }
    }
    best
}

/// The weights of the triangle's corners at its point nearest `p`.
pub(crate) fn on_triangle(p: V, t: [V; 3]) -> [f64; 3] {
    let [a, b, c] = t;
    let n = (b - a).cross(c - a);
    let n2 = n.dot(n);
    if n2 > 0.0 {
        let areas = [
            (b - p).cross(c - p).dot(n),
            (c - p).cross(a - p).dot(n),
            (a - p).cross(b - p).dot(n),
        ];
        if areas.iter().all(|s| *s >= 0.0) {
            let sum = areas[0] + areas[1] + areas[2];
            return areas.map(|s| s / sum);
        }
    }
    let mut best = [1.0, 0.0, 0.0];
    let mut least = f64::INFINITY;
    for i in 0..3 {
        let j = (i + 1) % 3;
        let ab = t[j] - t[i];
        let len2 = ab.dot(ab);
        let s = if len2 > 0.0 {
            ((p - t[i]).dot(ab) / len2).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let d = t[i] + ab * s - p;
        if d.dot(d) < least {
            least = d.dot(d);
            best = [0.0; 3];
            best[i] = 1.0 - s;
            best[j] = s;
        }
    }
    best
}

/// A point `p` against a core in its own frame: the core as A, the point as B. `None` for a hull,
/// which has no closed form here.
pub(crate) fn point(core: &Core<'_>, p: V) -> Option<Closest> {
    // A point on the core itself has no direction of its own; `out` names one.
    let from = |on: V, out: V| {
        Closest::between(on, p).unwrap_or(Closest {
            normal: out,
            gap: 0.0,
            pair: Some([on, p]),
        })
    };
    Some(match *core {
        Core::Point => from(V::ZERO, V::Y),
        Core::Segment(half) => from(v(0.0, p.y.clamp(-half, half), 0.0), v(1.0, 0.0, 0.0)),
        Core::Triangle(t) => {
            let [i, j, k] = on_triangle(p, t);
            let normal = (t[1] - t[0]).cross(t[2] - t[0]).unit().unwrap_or(V::Y);
            let mut on = t[0] * i + t[1] * j + t[2] * k;
            if i > 0.0 && j > 0.0 && k > 0.0 {
                // Over the face: along its normal exactly, however near.
                let gap = (p - t[0]).dot(normal);
                on = p - normal * gap;
                return Some(Closest {
                    normal: normal * sign(gap, 1.0),
                    gap: gap.abs(),
                    pair: Some([on, p]),
                });
            }
            from(on, normal)
        }
        Core::Box(h) => {
            let on = v(
                p.x.clamp(-h.x, h.x),
                p.y.clamp(-h.y, h.y),
                p.z.clamp(-h.z, h.z),
            );
            if on != p {
                return Closest::between(on, p);
            }
            // Inside: out of the nearest face.
            let mut axis = 0;
            for i in 1..3 {
                if h.get(i) - p.get(i).abs() < h.get(axis) - p.get(axis).abs() {
                    axis = i;
                }
            }
            let normal = V::axis(axis) * sign(p.get(axis), 1.0);
            let gap = p.get(axis).abs() - h.get(axis);
            inside(p, normal, gap)
        }
        Core::Cylinder { half, radius } => {
            let across = v(p.x, 0.0, p.z);
            let out = across.unit().unwrap_or(v(1.0, 0.0, 0.0));
            let (side, end) = (across.len() - radius, p.y.abs() - half);
            let up = V::Y * sign(p.y, 1.0);
            match (side > 0.0, end > 0.0) {
                (true, true) => from(out * radius + up * half, out),
                (true, false) => inside(p, out, side),
                (false, true) => inside(p, up, end),
                (false, false) if side >= end => inside(p, out, side),
                (false, false) => inside(p, up, end),
            }
        }
        Core::Hull(_) => return None,
    })
}

/// `p` off a face or curved side by `gap` along its normal.
fn inside(p: V, normal: V, gap: f64) -> Closest {
    Closest {
        normal,
        gap,
        pair: Some([p - normal * gap, p]),
    }
}

/// Two capsules' core segments. Nearer than [`CROSSING`] the line between the closest points is mostly
/// rounding, so segments that cross or lie along each other part square to both instead, on B's side.
pub(crate) fn segment_pair(a: [V; 2], b: [V; 2]) -> Closest {
    /// As a part of the segments' lengths.
    const CROSSING: f64 = 1e-7;
    let (on_a, on_b) = segments(a, b);
    let (u, w) = (a[1] - a[0], b[1] - b[0]);
    let apart = on_b - on_a;
    let along = if u.dot(u) >= w.dot(w) { u } else { w };
    let Some(along) = along.unit() else {
        // Two points.
        return Closest::between(on_a, on_b).unwrap_or(Closest {
            normal: V::Y,
            gap: 0.0,
            pair: Some([on_a, on_b]),
        });
    };
    let square = Some(u.cross(w)).filter(|c| c.len() > 1e-9 * u.len() * w.len());
    // End to end in one line, they part along it however near.
    let lengths = u.len() + w.len();
    let middles = (b[0] + b[1] - a[0] - a[1]).dot(along).abs();
    let end_to_end = square.is_none() && middles >= lengths;
    if (end_to_end || apart.len() > CROSSING * lengths)
        && let Some(c) = Closest::between(on_a, on_b)
    {
        return c;
    }
    let normal = square
        .and_then(V::unit)
        .or_else(|| (apart - along * apart.dot(along)).unit())
        .unwrap_or_else(|| along.any_perpendicular());
    let side = (b[0] + b[1] - a[0] - a[1]).dot(normal);
    let normal = normal
        * sign(
            if apart.dot(normal) == 0.0 {
                side
            } else {
                apart.dot(normal)
            },
            1.0,
        );
    Closest {
        normal,
        gap: apart.dot(normal),
        pair: Some([on_a, on_b]),
    }
}

/// `face`, a triangle or a box, and `other`, when what reaches deepest into the flat nearest `other` lies
/// over the inside of that flat: the face as A. `None` when it does not, or when that is not shown to be
/// the answer.
///
/// Clear of the flat, the foot of the deepest point is in the core, so nothing is nearer. Sunk into a box
/// by `depth`, that point has to come out, and no side lets it out nearer than the flat. A triangle has no
/// inside: turned from its normal by an angle `t`, a push has to clear the deepest point of a circle of
/// the triangle round its foot, `depth * cos(t) + r * sin(t)`, which is no less than `depth` while the
/// circle's `r` is not; and past a right angle it has to clear the middle of `other`, which is at least
/// as far off and has at least as large a circle.
pub(crate) fn over_flat(face: &Solid<'_>, other: &Solid<'_>) -> Option<Closest> {
    let middle = face.at.inv_point(other.centre());
    let deepest = |n: V| face.at.inv_point(other.support(face.at.dir(-n)));
    let (normal, p, gap) = match face.core {
        Core::Triangle(t) => {
            let n = (t[1] - t[0]).cross(t[2] - t[0]).unit()?;
            let n = n * sign((middle - t[0]).dot(n), 1.0);
            let p = deepest(n);
            let gap = (p - t[0]).dot(n);
            let room = |p: V| {
                let mut least = f64::INFINITY;
                // The sides run the other way round seen from behind, so each is told by its far corner.
                for i in 0..3 {
                    let edge = t[(i + 1) % 3] - t[i];
                    let far = t[(i + 2) % 3] - t[i];
                    let inward = (far - edge * (far.dot(edge) / edge.dot(edge))).unit()?;
                    least = least.min((p - t[i]).dot(inward));
                }
                Some(least)
            };
            let around = room(p)?;
            if around <= 0.0 {
                return None;
            }
            if gap <= 0.0
                && (around < -gap || (middle - t[0]).dot(n) < -gap || room(middle)? < -gap)
            {
                return None;
            }
            (n, p, gap)
        }
        Core::Box(h) => {
            let past = |i: usize| middle.get(i).abs() - h.get(i);
            let axis = (1..3).fold(0, |best, i| if past(i) > past(best) { i } else { best });
            let n = V::axis(axis) * sign(middle.get(axis), 1.0);
            let p = deepest(n);
            let gap = p.dot(n) - h.get(axis);
            let is_over = (0..3)
                .filter(|i| *i != axis)
                .all(|i| h.get(i) - p.get(i).abs() > (-gap).max(0.0));
            // Nor through the far side.
            if !is_over || -gap > h.get(axis) {
                return None;
            }
            (n, p, gap)
        }
        _ => return None,
    };
    Some(inside(p, normal, gap))
}

/// Triangle `t` and the segment `s` that lies clear of it: the triangle as A. Nearest are an end of the
/// segment and the triangle, or the segment and a side. `None` when it goes through, or so nearly touches
/// that the line between them is mostly rounding.
pub(crate) fn triangle_segment(t: [V; 3], s: [V; 2]) -> Option<Closest> {
    /// As a part of their lengths.
    const TOUCHING: f64 = 1e-7;
    let n = (t[1] - t[0]).cross(t[2] - t[0]);
    let [below, above] = s.map(|p| (p - t[0]).dot(n));
    if below * above <= 0.0 && below != above {
        let on = s[0] + (s[1] - s[0]) * (below / (below - above));
        if on_triangle(on, t).iter().all(|w| *w > 0.0) {
            return None;
        }
    }
    let ends = s.map(|p| {
        let [i, j, k] = on_triangle(p, t);
        (t[0] * i + t[1] * j + t[2] * k, p)
    });
    let far = |(p, q): (V, V)| (q - p).dot(q - p);
    let mut best = if far(ends[1]) < far(ends[0]) {
        ends[1]
    } else {
        ends[0]
    };
    for i in 0..3 {
        let pair = segments([t[i], t[(i + 1) % 3]], s);
        if far(pair) < far(best) {
            best = pair;
        }
    }
    let lengths = (t[1] - t[0]).len() + (t[2] - t[0]).len() + (s[1] - s[0]).len();
    Closest::between(best.0, best.1).filter(|c| c.gap > TOUCHING * lengths)
}
