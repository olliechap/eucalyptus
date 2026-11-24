//! Simple polygons split into convex pieces (TILE-02), so an object layer's polygon becomes
//! exact [`ConvexBlocker`](crate::ConvexBlocker)s. Ear clipping makes triangles, then
//! Hertel–Mehlhorn merging removes diagonals while the merged piece stays convex and holds at
//! most [`MAX_CONVEX_POINTS`] points. Orientation tests run in `f64`; every loop runs in point
//! order, so the same polygon always gives the same pieces.

use std::collections::BTreeMap;

use euc_math::Vec2;

use crate::convex::{clean, cross, is_convex, twice_area};
use crate::{TilemapError, MAX_CONVEX_POINTS};

/// The most points a polygon fed to [`convex_pieces`] may have.
pub const MAX_POLYGON_POINTS: usize = 256;

fn refuse<T>(message: impl Into<String>) -> Result<T, TilemapError> {
    Err(TilemapError::Object(format!("polygon: {}", message.into())))
}

/// The sign of a turn: -1, 0 or 1.
fn sign(v: f64) -> i8 {
    if v > 0.0 {
        1
    } else if v < 0.0 {
        -1
    } else {
        0
    }
}

/// Whether `p`, known to be on the line through `a` and `b`, lies on the segment between them.
fn on_segment(a: Vec2, b: Vec2, p: Vec2) -> bool {
    p.x >= a.x.min(b.x) && p.x <= a.x.max(b.x) && p.y >= a.y.min(b.y) && p.y <= a.y.max(b.y)
}

/// Whether the closed segments `a b` and `c d` meet.
fn segments_meet(a: Vec2, b: Vec2, c: Vec2, d: Vec2) -> bool {
    let (o1, o2) = (sign(cross(a, b, c)), sign(cross(a, b, d)));
    let (o3, o4) = (sign(cross(c, d, a)), sign(cross(c, d, b)));
    if o1 * o2 < 0 && o3 * o4 < 0 {
        return true;
    }
    (o1 == 0 && on_segment(a, b, c))
        || (o2 == 0 && on_segment(a, b, d))
        || (o3 == 0 && on_segment(c, d, a))
        || (o4 == 0 && on_segment(c, d, b))
}

/// Checks a polygon and returns its points without repeats or collinear points, wound so the
/// area is positive.
pub(crate) fn checked(points: &[Vec2]) -> Result<Vec<Vec2>, TilemapError> {
    if points.len() > MAX_POLYGON_POINTS {
        return refuse(format!(
            "{} points is more than {MAX_POLYGON_POINTS}",
            points.len()
        ));
    }
    if !points.iter().all(|p| p.x.is_finite() && p.y.is_finite()) {
        return refuse("a point is not finite");
    }
    let mut pts = clean(points);
    let n = pts.len();
    if n < 3 {
        return refuse("fewer than 3 distinct, non-collinear points");
    }
    for i in 0..n {
        for j in i + 2..n {
            if i == 0 && j == n - 1 {
                continue;
            }
            if segments_meet(pts[i], pts[(i + 1) % n], pts[j], pts[(j + 1) % n]) {
                return refuse(format!("edges {i} and {j} cross or touch"));
            }
        }
    }
    let area = twice_area(&pts);
    if area == 0.0 {
        return refuse("the area is zero");
    }
    if area < 0.0 {
        pts.reverse();
    }
    Ok(pts)
}

/// A simple polygon's convex pieces, each of 3 to [`MAX_CONVEX_POINTS`] points wound so its area
/// is positive. The polygon may wind either way; repeated and collinear points are dropped. A
/// polygon that is not finite, has fewer than 3 points or more than [`MAX_POLYGON_POINTS`], has
/// zero area or whose edges cross or touch is refused.
pub fn convex_pieces(points: &[Vec2]) -> Result<Vec<Vec<Vec2>>, TilemapError> {
    let pts = checked(points)?;
    if is_convex(&pts) {
        return Ok(fan(&pts));
    }
    let n = pts.len();
    // Ear clipping: the first ear in point order each round.
    let mut left: Vec<usize> = (0..n).collect();
    let mut pieces: Vec<Option<Vec<usize>>> = Vec::new();
    let mut diagonals: Vec<(usize, usize)> = Vec::new();
    while left.len() > 3 {
        let m = left.len();
        let ear = (0..m).find(|&k| {
            let (a, b, c) = (left[(k + m - 1) % m], left[k], left[(k + 1) % m]);
            cross(pts[a], pts[b], pts[c]) > 0.0
                && !left.iter().any(|&o| {
                    o != a
                        && o != b
                        && o != c
                        && cross(pts[a], pts[b], pts[o]) >= 0.0
                        && cross(pts[b], pts[c], pts[o]) >= 0.0
                        && cross(pts[c], pts[a], pts[o]) >= 0.0
                })
        });
        match ear {
            Some(k) => {
                let (a, b, c) = (left[(k + m - 1) % m], left[k], left[(k + 1) % m]);
                pieces.push(Some(vec![a, b, c]));
                diagonals.push((a, c));
                left.remove(k);
            }
            None => {
                // Only a straight point can be left without an ear: drop it, no piece lost.
                match (0..m).find(|&k| {
                    cross(
                        pts[left[(k + m - 1) % m]],
                        pts[left[k]],
                        pts[left[(k + 1) % m]],
                    ) == 0.0
                }) {
                    Some(k) => {
                        left.remove(k);
                    }
                    None => return refuse("could not be split into triangles"),
                }
            }
        }
    }
    if cross(pts[left[0]], pts[left[1]], pts[left[2]]) > 0.0 {
        pieces.push(Some(left));
    }
    // Hertel–Mehlhorn: drop each diagonal, in the order it was made, when the two pieces it
    // separates merge into one convex piece that is small enough.
    let mut owner: BTreeMap<(usize, usize), usize> = BTreeMap::new();
    for (p, piece) in pieces.iter().enumerate() {
        if let Some(piece) = piece {
            for i in 0..piece.len() {
                owner.insert((piece[i], piece[(i + 1) % piece.len()]), p);
            }
        }
    }
    for (a, b) in diagonals {
        let (Some(&p), Some(&q)) = (owner.get(&(a, b)), owner.get(&(b, a))) else {
            continue;
        };
        if p == q {
            continue;
        }
        let (Some(pp), Some(qq)) = (&pieces[p], &pieces[q]) else {
            continue;
        };
        // `pp` runs a -> b somewhere: start it at b so it ends at a; `qq` runs b -> a: start
        // it at a so it ends at b, and take its points between.
        let rotate = |piece: &[usize], start: usize| -> Vec<usize> {
            let at = piece.iter().position(|&v| v == start).unwrap_or(0);
            piece[at..].iter().chain(&piece[..at]).copied().collect()
        };
        let mut merged = rotate(pp, b);
        let q_rot = rotate(qq, a);
        merged.extend_from_slice(&q_rot[1..q_rot.len() - 1]);
        let merged_pts: Vec<Vec2> = merged.iter().map(|&v| pts[v]).collect();
        let k = merged_pts.len();
        let turns_left = (0..k).all(|i| {
            cross(
                merged_pts[i],
                merged_pts[(i + 1) % k],
                merged_pts[(i + 2) % k],
            ) >= 0.0
        });
        if !turns_left || clean(&merged_pts).len() > MAX_CONVEX_POINTS {
            continue;
        }
        owner.remove(&(a, b));
        owner.remove(&(b, a));
        for i in 0..merged.len() {
            let edge = (merged[i], merged[(i + 1) % merged.len()]);
            if owner.contains_key(&edge) {
                owner.insert(edge, p);
            }
        }
        pieces[p] = Some(merged);
        pieces[q] = None;
    }
    Ok(pieces
        .into_iter()
        .flatten()
        .map(|piece| clean(&piece.iter().map(|&v| pts[v]).collect::<Vec<_>>()))
        .filter(|piece| piece.len() >= 3)
        .collect())
}

/// A convex polygon as pieces of at most [`MAX_CONVEX_POINTS`] points, fanned from its first.
fn fan(pts: &[Vec2]) -> Vec<Vec<Vec2>> {
    if pts.len() <= MAX_CONVEX_POINTS {
        return vec![pts.to_vec()];
    }
    let mut out = Vec::new();
    let mut start = 1;
    while start < pts.len() - 1 {
        let end = (start + MAX_CONVEX_POINTS - 2).min(pts.len() - 1);
        let mut piece = vec![pts[0]];
        piece.extend_from_slice(&pts[start..=end]);
        out.push(piece);
        start = end;
    }
    out
}

/// Whether a closed polygon holds `p` by the even-odd rule, with points on an edge inside.
pub(crate) fn polygon_holds(points: &[Vec2], p: Vec2) -> bool {
    let n = points.len();
    let mut inside = false;
    for i in 0..n {
        let (a, b) = (points[i], points[(i + 1) % n]);
        if cross(a, b, p) == 0.0 && on_segment(a, b, p) {
            return true;
        }
        if (a.y > p.y) != (b.y > p.y) {
            let x = f64::from(a.x)
                + (f64::from(p.y) - f64::from(a.y)) * (f64::from(b.x) - f64::from(a.x))
                    / (f64::from(b.y) - f64::from(a.y));
            if f64::from(p.x) < x {
                inside = !inside;
            }
        }
    }
    inside
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(points: &[(f32, f32)]) -> Vec<Vec2> {
        points.iter().map(|&(x, y)| Vec2::new(x, y)).collect()
    }

    fn area(points: &[Vec2]) -> f64 {
        twice_area(points) / 2.0
    }

    /// A seeded simple polygon: a star-shaped outline round the origin with random radii.
    fn random_polygon(rng: &mut euc_math::Rng) -> Vec<Vec2> {
        let n = rng.range_u32(5..40) as usize;
        (0..n)
            .map(|i| {
                let angle = i as f32 / n as f32 * std::f32::consts::TAU;
                let r = 1.0 + rng.range_u32(0..1000) as f32 / 100.0;
                Vec2::new(r * euc_math::det::cos(angle), r * euc_math::det::sin(angle))
            })
            .collect()
    }

    fn shapes() -> Vec<Vec<Vec2>> {
        let mut out = vec![
            // An L.
            v(&[
                (0.0, 0.0),
                (4.0, 0.0),
                (4.0, 1.0),
                (1.0, 1.0),
                (1.0, 4.0),
                (0.0, 4.0),
            ]),
            // A U, wound the other way.
            v(&[
                (0.0, 0.0),
                (0.0, 3.0),
                (3.0, 3.0),
                (3.0, 0.0),
                (2.0, 0.0),
                (2.0, 2.0),
                (1.0, 2.0),
                (1.0, 0.0),
            ]),
            // A five-pointed star outline.
            v(&[
                (0.0, -5.0),
                (1.2, -1.6),
                (4.8, -1.5),
                (1.9, 0.6),
                (2.9, 4.0),
                (0.0, 2.0),
                (-2.9, 4.0),
                (-1.9, 0.6),
                (-4.8, -1.5),
                (-1.2, -1.6),
            ]),
        ];
        // A comb of eight teeth on a bar, with a straight point on its back.
        let mut comb = vec![
            Vec2::new(0.0, 0.0),
            Vec2::new(8.0, 0.0),
            Vec2::new(16.0, 0.0),
        ];
        for tooth in (0..8).rev() {
            let x = tooth as f32 * 2.0;
            comb.extend(v(&[
                (x + 2.0, 3.0),
                (x + 1.0, 3.0),
                (x + 1.0, 1.0),
                (x, 1.0),
            ]));
        }
        out.push(comb);
        // A convex 12-gon, fanned.
        out.push(
            (0..12)
                .map(|i| {
                    let a = i as f32 / 12.0 * std::f32::consts::TAU;
                    Vec2::new(3.0 * euc_math::det::cos(a), 3.0 * euc_math::det::sin(a))
                })
                .collect(),
        );
        let mut rng = euc_math::Rng::stream(7, euc_math::StreamId::from_name("tile02"));
        for _ in 0..40 {
            out.push(random_polygon(&mut rng));
        }
        out
    }

    #[test]
    fn convex_pieces_cover_the_polygon_exactly() {
        for poly in shapes() {
            let pieces = convex_pieces(&poly).unwrap();
            let total: f64 = pieces.iter().map(|p| area(p)).sum();
            let whole = area(&checked(&poly).unwrap());
            assert!(
                (total - whole).abs() <= whole * 1e-9,
                "{total} vs {whole} for {poly:?}"
            );
            // Sampled points: inside the polygon exactly when inside some piece.
            let (mut lo, mut hi) = (poly[0], poly[0]);
            for p in &poly {
                lo = Vec2::new(lo.x.min(p.x), lo.y.min(p.y));
                hi = Vec2::new(hi.x.max(p.x), hi.y.max(p.y));
            }
            for i in 0..41 {
                for j in 0..41 {
                    // Off the lattice the outlines use, so no sample sits on an edge.
                    let p = Vec2::new(
                        lo.x + (hi.x - lo.x) * (i as f32 + 0.37) / 41.0,
                        lo.y + (hi.y - lo.y) * (j as f32 + 0.61) / 41.0,
                    );
                    let held = pieces
                        .iter()
                        .filter(|piece| polygon_holds(piece, p))
                        .count();
                    assert_eq!(polygon_holds(&poly, p), held > 0, "{p:?} in {poly:?}");
                }
            }
        }
    }

    #[test]
    fn pieces_are_convex_and_small() {
        for poly in shapes() {
            let pieces = convex_pieces(&poly).unwrap();
            for piece in &pieces {
                assert!(
                    piece.len() >= 3 && piece.len() <= MAX_CONVEX_POINTS,
                    "{piece:?}"
                );
                assert!(is_convex(piece), "{piece:?}");
                crate::ConvexBlocker::new(piece, true).unwrap();
            }
        }
        // Merging keeps an L to two pieces and a U to three.
        let l = &shapes()[0];
        assert_eq!(convex_pieces(l).unwrap().len(), 2);
        assert_eq!(convex_pieces(&shapes()[1]).unwrap().len(), 3);
        assert_eq!(convex_pieces(&shapes()[4]).unwrap().len(), 2);
    }

    #[test]
    fn self_intersecting_and_degenerate_polygons_are_refused() {
        let bowtie = v(&[(0.0, 0.0), (2.0, 2.0), (2.0, 0.0), (0.0, 2.0)]);
        assert!(convex_pieces(&bowtie).is_err());
        let line = v(&[(0.0, 0.0), (1.0, 1.0), (2.0, 2.0)]);
        assert!(convex_pieces(&line).is_err());
        assert!(convex_pieces(&v(&[(0.0, 0.0), (1.0, 0.0)])).is_err());
        let nan = v(&[(0.0, 0.0), (1.0, 0.0), (f32::NAN, 1.0)]);
        assert!(convex_pieces(&nan).is_err());
        // Two squares touching at one corner: edges touch.
        let touching = v(&[
            (0.0, 0.0),
            (1.0, 0.0),
            (1.0, 1.0),
            (2.0, 1.0),
            (2.0, 2.0),
            (1.0, 2.0),
            (1.0, 1.0),
            (0.0, 1.0),
        ]);
        assert!(convex_pieces(&touching).is_err());
        let many: Vec<Vec2> = (0..=MAX_POLYGON_POINTS)
            .map(|i| Vec2::new(i as f32, (i % 2) as f32))
            .collect();
        assert!(convex_pieces(&many).is_err());
        // Repeated points are dropped, not refused.
        let repeated = v(&[(0.0, 0.0), (0.0, 0.0), (1.0, 0.0), (1.0, 1.0)]);
        assert_eq!(convex_pieces(&repeated).unwrap().len(), 1);
    }

    #[test]
    fn decomposition_repeats_exactly() {
        for poly in shapes() {
            let a = convex_pieces(&poly).unwrap();
            let b = convex_pieces(&poly).unwrap();
            let bits = |pieces: &[Vec<Vec2>]| -> Vec<u32> {
                pieces
                    .iter()
                    .flatten()
                    .flat_map(|p| [p.x.to_bits(), p.y.to_bits()])
                    .collect()
            };
            assert_eq!(bits(&a), bits(&b));
        }
    }
}
