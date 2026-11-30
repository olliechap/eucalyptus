//! The detail mesh: extra surface points per polygon where the flat polygon strays from the
//! heightfield by more than the allowed error, triangulated by a centre fan and splits.

use euc_math::Vec3;

use crate::raster::Compact;

/// One polygon's detail: extra vertices (tile-local) and triangles over polygon vertices
/// (indices below the polygon's count) and extra vertices.
pub(crate) struct PolyDetail {
    pub verts: Vec<[f32; 3]>,
    pub tris: Vec<[u8; 4]>,
}

const MAX_EXTRA: usize = 120;

fn tri_height(a: Vec3, b: Vec3, c: Vec3, p: Vec3) -> Option<f32> {
    let det = (b.x - a.x) * (c.z - a.z) - (c.x - a.x) * (b.z - a.z);
    if det.abs() < 1e-9 {
        return None;
    }
    let u = ((p.x - a.x) * (c.z - a.z) - (c.x - a.x) * (p.z - a.z)) / det;
    let v = ((b.x - a.x) * (p.z - a.z) - (p.x - a.x) * (b.z - a.z)) / det;
    let eps = 1e-4;
    (u >= -eps && v >= -eps && u + v <= 1.0 + eps)
        .then_some(a.y + u * (b.y - a.y) + v * (c.y - a.y))
}

/// Surface height at tile-local `(x, z)` nearest `near`, from the heightfield.
fn sample(grid: &Compact, x: f32, z: f32, near: f32) -> Option<f32> {
    let s = grid.spec;
    let gx = (x / s.cs).floor() as i32 + s.border;
    let gz = (z / s.cs).floor() as i32 + s.border;
    let near_v = (near - s.min.y) / s.ch;
    let reach = (grid.climb * 2 + 2) as f32;
    let at = |gx, gz| grid.floor_near(gx, gz, near_v, reach);
    let f = at(gx, gz)
        .or_else(|| at(gx - 1, gz))
        .or_else(|| at(gx + 1, gz))
        .or_else(|| at(gx, gz - 1))
        .or_else(|| at(gx, gz + 1))?;
    Some(s.min.y + f as f32 * s.ch)
}

/// Builds the detail for a polygon with tile-local vertices `pts`.
pub(crate) fn build(grid: &Compact, pts: &[Vec3], sample_dist: f32, max_error: f32) -> PolyDetail {
    let n = pts.len();
    let mut extra: Vec<Vec3> = Vec::new();
    let mut boundary: Vec<usize> = Vec::new();
    let step = sample_dist.max(grid.spec.cs);
    for e in 0..n {
        boundary.push(e);
        let (a, b) = (pts[e], pts[(e + 1) % n]);
        let (dx, dz) = (b.x - a.x, b.z - a.z);
        let len = (dx * dx + dz * dz).sqrt();
        let segs = (len / step).floor() as usize;
        for k in 1..segs {
            if extra.len() >= MAX_EXTRA / 2 {
                break;
            }
            let p = a.lerp(b, k as f32 / segs as f32);
            if let Some(h) = sample(grid, p.x, p.z, p.y)
                && (h - p.y).abs() > max_error
            {
                extra.push(Vec3::new(p.x, h, p.z));
                boundary.push(n + extra.len() - 1);
            }
        }
    }
    let sum = pts.iter().fold(Vec3::ZERO, |s, v| s + *v) * (1.0 / n as f32);
    let centre_y = sample(grid, sum.x, sum.z, sum.y).unwrap_or(sum.y);
    extra.push(Vec3::new(sum.x, centre_y, sum.z));
    let centre = n + extra.len() - 1;
    let point = |extra: &[Vec3], i: usize| if i < n { pts[i] } else { extra[i - n] };
    let mut tris: Vec<[usize; 3]> = (0..boundary.len())
        .map(|i| [centre, boundary[i], boundary[(i + 1) % boundary.len()]])
        .collect();
    // Interior samples, worst first.
    let (mut lo, mut hi) = (pts[0], pts[0]);
    for p in pts {
        lo = Vec3::new(lo.x.min(p.x), 0.0, lo.z.min(p.z));
        hi = Vec3::new(hi.x.max(p.x), 0.0, hi.z.max(p.z));
    }
    let inside = |p: Vec3| {
        (0..n).all(|i| {
            let (a, b) = (pts[i], pts[(i + 1) % n]);
            let (dx, dz) = (b.x - a.x, b.z - a.z);
            let len = (dx * dx + dz * dz).sqrt().max(1e-6);
            ((b.z - a.z) * (p.x - a.x) - (b.x - a.x) * (p.z - a.z)) / len > grid.spec.cs * 0.5
        })
    };
    let mut samples: Vec<Vec3> = Vec::new();
    let mut z = lo.z + step * 0.5;
    while z < hi.z {
        let mut x = lo.x + step * 0.5;
        while x < hi.x {
            let p = Vec3::new(x, 0.0, z);
            if inside(p) {
                samples.push(p);
            }
            x += step;
        }
        z += step;
    }
    let mesh_height = |extra: &[Vec3], tris: &[[usize; 3]], p: Vec3| -> Option<(f32, usize)> {
        tris.iter().enumerate().find_map(|(k, t)| {
            tri_height(
                point(extra, t[0]),
                point(extra, t[1]),
                point(extra, t[2]),
                p,
            )
            .map(|y| (y, k))
        })
    };
    let mut truth: Vec<Option<f32>> = samples
        .iter()
        .map(|p| {
            let (y, _) = mesh_height(&extra, &tris, *p)?;
            sample(grid, p.x, p.z, y)
        })
        .collect();
    while extra.len() < MAX_EXTRA {
        let mut worst: Option<(f32, usize, usize, f32)> = None;
        for (i, p) in samples.iter().enumerate() {
            let Some(h) = truth[i] else { continue };
            let Some((y, k)) = mesh_height(&extra, &tris, *p) else {
                continue;
            };
            let err = (h - y).abs();
            if err > max_error && worst.is_none_or(|w| err > w.0) {
                worst = Some((err, i, k, h));
            }
        }
        let Some((_, i, k, h)) = worst else { break };
        let p = samples[i];
        extra.push(Vec3::new(p.x, h, p.z));
        truth[i] = None;
        let v = n + extra.len() - 1;
        let [a, b, c] = tris[k];
        tris[k] = [a, b, v];
        tris.push([b, c, v]);
        tris.push([c, a, v]);
    }
    PolyDetail {
        verts: extra.iter().map(|v| [v.x, v.y, v.z]).collect(),
        tris: tris
            .into_iter()
            .map(|t| [t[0] as u8, t[1] as u8, t[2] as u8, 0])
            .collect(),
    }
}
