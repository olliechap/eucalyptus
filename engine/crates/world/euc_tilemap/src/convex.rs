//! Convex polygon blockers (TILE-02): a solid convex polygon of up to [`MAX_CONVEX_POINTS`]
//! points beside the oriented boxes, for slopes, diagonal walls and the pieces of an object
//! layer's polygons. Its edge normals are made once when it is added; queries use only
//! + − × ÷ and `sqrt` and do not allocate.

use euc_math::Vec2;

use crate::{RayHit, TilemapError};

/// The most points one [`ConvexBlocker`] holds. A larger polygon is split into pieces
/// ([`crate::convex_pieces`]).
pub const MAX_CONVEX_POINTS: usize = 8;

/// A solid convex polygon beside the cells, in metres. The points may wind either way.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ConvexBlocker {
    points: [Vec2; MAX_CONVEX_POINTS],
    count: u8,
    /// Rays and sight stop at it.
    pub blocks_rays: bool,
}

/// The turn from edge `a -> b` to edge `b -> c`, in `f64` so it is exact for `f32` points.
pub(crate) fn cross(a: Vec2, b: Vec2, c: Vec2) -> f64 {
    let (abx, aby) = (
        f64::from(b.x) - f64::from(a.x),
        f64::from(b.y) - f64::from(a.y),
    );
    let (bcx, bcy) = (
        f64::from(c.x) - f64::from(b.x),
        f64::from(c.y) - f64::from(b.y),
    );
    abx * bcy - aby * bcx
}

/// Twice the signed area by the shoelace sum, in `f64`.
pub(crate) fn twice_area(points: &[Vec2]) -> f64 {
    let n = points.len();
    (0..n)
        .map(|i| {
            let (a, b) = (points[i], points[(i + 1) % n]);
            f64::from(a.x) * f64::from(b.y) - f64::from(b.x) * f64::from(a.y)
        })
        .sum()
}

/// The points with repeats and exactly collinear points removed, until none are left.
pub(crate) fn clean(points: &[Vec2]) -> Vec<Vec2> {
    let mut out: Vec<Vec2> = points.to_vec();
    loop {
        let n = out.len();
        if n < 3 {
            return out;
        }
        let drop = (0..n).find(|&i| {
            let (prev, here, next) = (out[(i + n - 1) % n], out[i], out[(i + 1) % n]);
            here == prev || cross(prev, here, next) == 0.0
        });
        match drop {
            Some(i) => {
                out.remove(i);
            }
            None => return out,
        }
    }
}

impl ConvexBlocker {
    /// A blocker from 3 to [`MAX_CONVEX_POINTS`] finite points that make a strictly convex
    /// polygon of non-zero area once repeated and collinear points are dropped.
    pub fn new(points: &[Vec2], blocks_rays: bool) -> Result<Self, TilemapError> {
        let err = |m: &str| Err(TilemapError::Object(format!("convex blocker: {m}")));
        if points.len() > MAX_CONVEX_POINTS {
            return err(&format!(
                "{} points is more than {MAX_CONVEX_POINTS}",
                points.len()
            ));
        }
        if !points.iter().all(|p| p.x.is_finite() && p.y.is_finite()) {
            return err("a point is not finite");
        }
        let mut cleaned = clean(points);
        if cleaned.len() < 3 {
            return err("fewer than 3 distinct, non-collinear points");
        }
        if twice_area(&cleaned) < 0.0 {
            cleaned.reverse();
        }
        if !is_convex(&cleaned) {
            return err("the points are not convex");
        }
        let mut out = [Vec2::ZERO; MAX_CONVEX_POINTS];
        out[..cleaned.len()].copy_from_slice(&cleaned);
        Ok(Self {
            points: out,
            count: cleaned.len() as u8,
            blocks_rays,
        })
    }

    /// The points, wound so the area is positive, without repeated or collinear points.
    pub fn points(&self) -> &[Vec2] {
        &self.points[..usize::from(self.count)]
    }
}

/// Whether cleaned points with positive area make a strictly convex polygon: every turn is
/// positive and the edges go round once (a star turns the same way at every point but goes
/// round twice, which its edges' signs give away).
pub(crate) fn is_convex(points: &[Vec2]) -> bool {
    let n = points.len();
    if n < 3 || twice_area(points) <= 0.0 {
        return false;
    }
    if (0..n).any(|i| cross(points[i], points[(i + 1) % n], points[(i + 2) % n]) <= 0.0) {
        return false;
    }
    let changes = |axis: fn(Vec2) -> f32| {
        let signs: Vec<bool> = (0..n)
            .map(|i| axis(points[(i + 1) % n]) - axis(points[i]))
            .filter(|d| *d != 0.0)
            .map(|d| d > 0.0)
            .collect();
        (0..signs.len())
            .filter(|&i| signs[i] != signs[(i + 1) % signs.len()])
            .count()
    };
    changes(|p| p.x) <= 2 && changes(|p| p.y) <= 2
}

/// A convex blocker ready for queries: outward unit normals and plane offsets per edge, so a
/// point `p` is inside when `normal · p - offset <= 0` for every edge.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Convex {
    points: [Vec2; MAX_CONVEX_POINTS],
    normals: [Vec2; MAX_CONVEX_POINTS],
    offsets: [f32; MAX_CONVEX_POINTS],
    count: u8,
    pub(crate) blocks_rays: bool,
}

impl Convex {
    pub(crate) fn of(blocker: &ConvexBlocker) -> Self {
        let n = usize::from(blocker.count);
        let mut normals = [Vec2::ZERO; MAX_CONVEX_POINTS];
        let mut offsets = [0.0; MAX_CONVEX_POINTS];
        for i in 0..n {
            let (a, b) = (blocker.points[i], blocker.points[(i + 1) % n]);
            let e = b - a;
            // Positive area puts the inside on the left of each edge (x right, y down as on
            // paper with y up): the outward normal is the edge turned the other way.
            let normal = Vec2::new(e.y, -e.x) * (1.0 / e.length());
            normals[i] = normal;
            offsets[i] = normal.dot(a);
        }
        Self {
            points: blocker.points,
            normals,
            offsets,
            count: blocker.count,
            blocks_rays: blocker.blocks_rays,
        }
    }

    fn len(&self) -> usize {
        usize::from(self.count)
    }

    pub(crate) fn bounds(&self, pad: f32) -> (Vec2, Vec2) {
        let mut lo = self.points[0];
        let mut hi = self.points[0];
        for p in &self.points[1..self.len()] {
            lo = Vec2::new(lo.x.min(p.x), lo.y.min(p.y));
            hi = Vec2::new(hi.x.max(p.x), hi.y.max(p.y));
        }
        (lo - Vec2::splat(pad), hi + Vec2::splat(pad))
    }

    /// The largest signed distance of `p` from an edge's line and the first edge giving it.
    fn outside(&self, p: Vec2) -> (f32, usize) {
        let mut best = (f32::NEG_INFINITY, 0);
        for i in 0..self.len() {
            let s = self.normals[i].dot(p) - self.offsets[i];
            if s > best.0 {
                best = (s, i);
            }
        }
        best
    }

    pub(crate) fn covers(&self, p: Vec2) -> bool {
        self.outside(p).0 <= 0.0
    }

    /// How to push a circle out of the polygon: the unit normal and the depth, or `None` when
    /// they do not overlap. A centre inside goes out through the edge it is nearest.
    pub(crate) fn push(&self, pos: Vec2, radius: f32) -> Option<(Vec2, f32)> {
        let (s, edge) = self.outside(pos);
        if s > 0.0 {
            let n = self.len();
            let mut nearest: Option<(f32, Vec2)> = None;
            for i in 0..n {
                let (a, b) = (self.points[i], self.points[(i + 1) % n]);
                let e = b - a;
                let t = ((pos - a).dot(e) / e.dot(e)).clamp(0.0, 1.0);
                let off = pos - (a + e * t);
                let dist_sq = off.dot(off);
                if nearest.is_none_or(|(d, _)| dist_sq < d) {
                    nearest = Some((dist_sq, off));
                }
            }
            let (dist_sq, off) = nearest?;
            if dist_sq > 0.0 {
                if dist_sq >= radius * radius {
                    return None;
                }
                let dist = dist_sq.sqrt();
                return Some((off * (1.0 / dist), radius - dist));
            }
        }
        Some((self.normals[edge], radius - s.min(0.0)))
    }

    /// Ray against the polygon by clipping to its edge planes; `d` is a unit direction.
    pub(crate) fn ray(&self, origin: Vec2, d: Vec2) -> Option<RayHit> {
        let mut t_min = f32::NEG_INFINITY;
        let mut t_max = f32::INFINITY;
        let mut normal = Vec2::ZERO;
        for i in 0..self.len() {
            let n = self.normals[i];
            let denom = n.dot(d);
            let room = self.offsets[i] - n.dot(origin);
            if denom.abs() <= f32::EPSILON {
                if room < 0.0 {
                    return None;
                }
                continue;
            }
            let t = room / denom;
            if denom < 0.0 {
                if t > t_min {
                    t_min = t;
                    normal = n;
                }
            } else {
                t_max = t_max.min(t);
            }
        }
        if t_max < t_min.max(0.0) {
            return None;
        }
        if t_min < 0.0 {
            return Some(RayHit {
                distance: 0.0,
                point: origin,
                normal: d * -1.0,
            });
        }
        Some(RayHit {
            distance: t_min,
            point: origin + d * t_min,
            normal,
        })
    }
}
