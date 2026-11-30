//! Small geometry helpers on the ground plane (x, z) with heights in y.

use euc_math::Vec3;

pub(crate) fn v3(a: [f32; 3]) -> Vec3 {
    Vec3::new(a[0], a[1], a[2])
}

/// Positive when `p` is on the left of `a -> b` in this crate's winding; polygons keep their
/// inside on the positive side of every edge.
pub(crate) fn side(a: Vec3, b: Vec3, p: Vec3) -> f32 {
    (b.z - a.z) * (p.x - a.x) - (b.x - a.x) * (p.z - a.z)
}

pub(crate) fn dist_xz(a: Vec3, b: Vec3) -> f32 {
    {
        let (dx, dz) = (a.x - b.x, a.z - b.z);
        (dx * dx + dz * dz).sqrt()
    }
}

/// The closest point of segment `a..b` to `p` on the ground plane, and its parameter.
pub(crate) fn closest_on_segment(a: Vec3, b: Vec3, p: Vec3) -> (Vec3, f32) {
    let (dx, dz) = (b.x - a.x, b.z - a.z);
    let len2 = dx * dx + dz * dz;
    let t = if len2 > 0.0 {
        (((p.x - a.x) * dx + (p.z - a.z) * dz) / len2).clamp(0.0, 1.0)
    } else {
        0.0
    };
    (a.lerp(b, t), t)
}

/// True when `p` lies over the convex polygon (edges included, small tolerance).
pub(crate) fn inside_xz(verts: &[Vec3], p: Vec3) -> bool {
    let n = verts.len();
    (0..n).all(|i| {
        let (a, b) = (verts[i], verts[(i + 1) % n]);
        let len = dist_xz(a, b).max(1e-6);
        side(a, b, p) / len >= -1e-4
    })
}

/// Height at `p` over triangle `a b c`, when `p` is over it.
pub(crate) fn tri_height(a: Vec3, b: Vec3, c: Vec3, p: Vec3) -> Option<f32> {
    let det = (b.x - a.x) * (c.z - a.z) - (c.x - a.x) * (b.z - a.z);
    if det.abs() < 1e-12 {
        return None;
    }
    let u = ((p.x - a.x) * (c.z - a.z) - (c.x - a.x) * (p.z - a.z)) / det;
    let v = ((b.x - a.x) * (p.z - a.z) - (p.x - a.x) * (b.z - a.z)) / det;
    let eps = 1e-4;
    if u >= -eps && v >= -eps && u + v <= 1.0 + eps {
        Some(a.y + u * (b.y - a.y) + v * (c.y - a.y))
    } else {
        None
    }
}

/// Height at `p` from a fan over the polygon, when `p` is over it.
pub(crate) fn fan_height(verts: &[Vec3], p: Vec3) -> Option<f32> {
    (1..verts.len().saturating_sub(1)).find_map(|i| tri_height(verts[0], verts[i], verts[i + 1], p))
}

pub(crate) fn centroid(verts: &[Vec3]) -> Vec3 {
    let sum = verts.iter().fold(Vec3::ZERO, |s, v| s + *v);
    sum * (1.0 / verts.len().max(1) as f32)
}

pub(crate) fn area_xz(verts: &[Vec3]) -> f32 {
    if verts.len() < 3 {
        return 0.0;
    }
    (1..verts.len() - 1)
        .map(|i| side(verts[0], verts[i], verts[i + 1]).abs() * 0.5)
        .sum()
}

/// Clips segment `p0 -> p1` against a convex polygon on the ground plane. Returns
/// `(tmin, tmax, entering edge, leaving edge)`, with `tmin` from 0 and `tmax` up to 1; an edge
/// index of `usize::MAX` means the segment starts (or ends) inside.
pub(crate) fn clip_segment(p0: Vec3, p1: Vec3, verts: &[Vec3]) -> Option<(f32, f32, usize, usize)> {
    let (mut tmin, mut tmax) = (0.0f32, 1.0f32);
    let (mut seg_min, mut seg_max) = (usize::MAX, usize::MAX);
    let dir = p1 - p0;
    let n = verts.len();
    for j in 0..n {
        let (a, b) = (verts[j], verts[(j + 1) % n]);
        let (ex, ez) = (b.x - a.x, b.z - a.z);
        let len = (ex * ex + ez * ez).sqrt().max(1e-6);
        let num = side(a, b, p0) + 1e-4 * len;
        let den = ez * dir.x - ex * dir.z;
        if den.abs() < 1e-9 {
            if num < 0.0 {
                return None;
            }
            continue;
        }
        let t = -num / den;
        if den < 0.0 {
            if t < tmax {
                tmax = t;
                seg_max = j;
            }
        } else if t > tmin {
            tmin = t;
            seg_min = j;
        }
        if tmin > tmax {
            return None;
        }
    }
    Some((tmin, tmax, seg_min, seg_max))
}

/// Subtracts sorted `[lo, hi]` intervals from `[0, 1]`.
pub(crate) fn uncovered(mut covered: Vec<(f32, f32)>) -> Vec<(f32, f32)> {
    covered.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut out = Vec::new();
    let mut at = 0.0f32;
    for (lo, hi) in covered {
        if lo > at + 1e-3 {
            out.push((at, lo.min(1.0)));
        }
        at = at.max(hi);
    }
    if at < 1.0 - 1e-3 {
        out.push((at, 1.0));
    }
    out
}

/// The parameter of `p` along `a -> b` on the ground plane, unclamped.
pub(crate) fn param_along(a: Vec3, b: Vec3, p: Vec3) -> f32 {
    let (dx, dz) = (b.x - a.x, b.z - a.z);
    let len2 = dx * dx + dz * dz;
    if len2 <= 0.0 {
        0.0
    } else {
        ((p.x - a.x) * dx + (p.z - a.z) * dz) / len2
    }
}
