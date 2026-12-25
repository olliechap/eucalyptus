//! Separating axes: the least push that parts two of a segment, a triangle and a box.
//!
//! The points `a - b` of such a pair form a polytope whose every face is square to a face normal of
//! one or an edge of each, so trying those directions finds the least push exactly.

use super::analytic::{segments, Closest};
use super::shape::{sign, Core, Solid};
use super::vec::{v, V};

/// An edge direction must beat every face by this much, in metres, so a resting face contact does not
/// change its mind on rounding.
pub(crate) const FACE_FIRST: f64 = 5e-7;

#[derive(Default)]
struct Axes {
    faces: [V; 3],
    face_count: usize,
    edges: [V; 3],
    edge_count: usize,
}

fn axes(s: &Solid<'_>) -> Option<Axes> {
    let mut out = Axes::default();
    match s.core {
        Core::Segment(_) => (out.edges[0], out.edge_count) = (s.at.cols[1], 1),
        Core::Box(_) => {
            (out.faces, out.face_count) = (s.at.cols, 3);
            (out.edges, out.edge_count) = (s.at.cols, 3);
        }
        Core::Triangle([a, b, c]) => {
            if let Some(n) = (b - a).cross(c - a).unit() {
                (out.faces[0], out.face_count) = (s.at.dir(n), 1);
            }
            // An edge of no length stays zero, and is square to nothing.
            out.edges = [b - a, c - b, a - c].map(|e| s.at.dir(e.unit().unwrap_or(V::ZERO)));
            out.edge_count = 3;
        }
        _ => return None,
    }
    Some(out)
}

/// Whether [`least_push`] covers this core.
pub(crate) fn covers(core: &Core<'_>) -> bool {
    matches!(core, Core::Segment(_) | Core::Triangle(_) | Core::Box(_))
}

/// How far the cores overlap along the unit `n` from A to B: moving B this far along `n` parts them.
/// Negative when they are already apart along it.
pub(crate) fn push_along(a: &Solid<'_>, b: &Solid<'_>, n: V) -> f64 {
    (a.support(n) - b.support(-n)).dot(n)
}

/// The least push, as a [`Closest`] with a negative gap; or, when some axis parts the cores, the one
/// that parts them farthest, whose gap is then only a lower bound: the first found by more than `within`,
/// past which nobody asks. `None` for a core this does not cover, or two shapes with no axis at all.
pub(crate) fn least_push(a: &Solid<'_>, b: &Solid<'_>, within: f64) -> Option<Closest> {
    let (xa, xb) = (axes(a)?, axes(b)?);
    let toward = b.centre() - a.centre();
    let mut best: Option<(V, f64)> = None;
    for n in xa.faces[..xa.face_count]
        .iter()
        .chain(&xb.faces[..xb.face_count])
    {
        attempt(a, b, *n, toward, 0.0, &mut best);
        if let Some((normal, push)) = best.filter(|(_, push)| -push > within) {
            return Some(Closest {
                normal,
                gap: -push,
                pair: None,
            });
        }
    }
    let mut edges = None;
    for (i, e) in xa.edges[..xa.edge_count].iter().enumerate() {
        for (j, f) in xb.edges[..xb.edge_count].iter().enumerate() {
            let cross = e.cross(*f);
            // Parallel edges: the faces beside them already speak for this direction.
            if cross.dot(cross) > 1e-16
                && let Some(n) = cross.unit()
            {
                let before = best;
                let handicap = if edges.is_none() { FACE_FIRST } else { 0.0 };
                attempt(a, b, n, toward, handicap, &mut best);
                if best != before {
                    edges = Some((i, j));
                }
            }
        }
    }
    let (normal, push) = best?;
    // Two edges last touch where they cross once B has been moved clear.
    let pair = edges.map(|(i, j)| {
        let moved = edge_at(b, j, -normal).map(|p| p + normal * push);
        let (on_a, on_b) = segments(edge_at(a, i, normal), moved);
        let middle = (on_a + on_b) * 0.5;
        [middle, middle - normal * push]
    });
    Some(Closest {
        normal,
        gap: -push,
        pair,
    })
}

/// Tries `n` both ways, B's side first.
fn attempt(
    a: &Solid<'_>,
    b: &Solid<'_>,
    n: V,
    toward: V,
    handicap: f64,
    best: &mut Option<(V, f64)>,
) {
    let n = n * sign(n.dot(toward), 1.0);
    let ((a_low, a_high), (b_low, b_high)) = (span(a, n), span(b, n));
    for (n, push) in [(n, a_high - b_low), (-n, b_high - a_low)] {
        if best.is_none_or(|(_, least)| push < least - handicap) {
            *best = Some((n, push));
        }
    }
}

/// The stretch of the line along `n` that a core [`covers`] knows takes up.
fn span(s: &Solid<'_>, n: V) -> (f64, f64) {
    let (middle, half) = match s.core {
        Core::Triangle(t) => {
            let [p, q, r] = t.map(|p| s.at.point(p).dot(n));
            return (p.min(q).min(r), p.max(q).max(r));
        }
        Core::Box(h) => {
            let [x, y, z] = s.at.cols.map(|c| c.dot(n).abs());
            (s.at.at.dot(n), x * h.x + y * h.y + z * h.z)
        }
        Core::Segment(half) => (s.at.at.dot(n), s.at.cols[1].dot(n).abs() * half),
        _ => (s.at.at.dot(n), 0.0),
    };
    (middle - half, middle + half)
}

/// The edge in direction `i` of [`axes`] that lies farthest along `d`.
fn edge_at(s: &Solid<'_>, i: usize, d: V) -> [V; 2] {
    let local = match s.core {
        Core::Segment(half) => [v(0.0, -half, 0.0), v(0.0, half, 0.0)],
        Core::Triangle(t) => [t[i], t[(i + 1) % 3]],
        Core::Box(h) => {
            let corner = Core::Box(h).support(s.at.inv_dir(d));
            let along = V::axis(i) * corner.get(i);
            [corner - along * 2.0, corner]
        }
        _ => [V::ZERO; 2],
    };
    local.map(|p| s.at.point(p))
}
