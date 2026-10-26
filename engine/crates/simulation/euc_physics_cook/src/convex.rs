//! Convex cooks: one hull, or parry's V-HACD followed by the in-house steps the budgets need
//! (PHYS-04 decision, 4.3): sliver absorption, a merge down to the hull budget, and a vertex
//! limit per hull.

use std::collections::BTreeMap;
use std::panic::{catch_unwind, AssertUnwindSafe};

use euc_physics_format::{ConvexHull, CookedShape};
use parry3d::math::Vector;
use parry3d::transformation::vhacd::{VHACDParameters, VHACD};
use parry3d::transformation::{try_convex_hull, voxelization::FillMode as ParryFill};

use crate::{
    budget, cross, dot, input, signed_volume, sub, ConvexMode, CookBudgets, CookError, CookReport,
    DecompositionSettings, FillMode, MeshInput,
};

/// A hull in canonical vertex order, with as many vertices as it has.
#[derive(Clone, Debug, PartialEq)]
struct Hull {
    vertices: Vec<[f32; 3]>,
    triangles: Vec<[u32; 3]>,
    volume: f64,
}

pub(crate) fn cook(
    mesh: &MeshInput<'_>,
    mode: &ConvexMode,
    budgets: &CookBudgets,
) -> Result<(CookedShape, CookReport), CookError> {
    let points = used_points(mesh);
    let (min, max) = bounds(&points);
    let extent = sub(max, min);
    let (small, large) = (
        extent.iter().copied().fold(f32::INFINITY, f32::min),
        extent.iter().copied().fold(0.0f32, f32::max),
    );
    if large <= 0.0 || small.is_nan() || small <= 1e-4 * large {
        return Err(CookError::Degenerate(
            "the mesh is flat: its smallest extent is not above 1e-4 of its largest".into(),
        ));
    }
    let mesh_volume = signed_volume(mesh.positions, mesh.triangles);
    let mut report = CookReport::default();
    let parts = match mode {
        ConvexMode::Hull => {
            let hull = hull_of(&points)
                .ok_or_else(|| CookError::Degenerate("the mesh's points have no 3D hull".into()))?;
            vec![hull]
        }
        ConvexMode::Decompose(settings) => {
            check_settings(settings, budgets)?;
            let (parts, filled) = decompose(mesh, settings)?;
            report.filled_fraction = filled;
            let total: f64 = parts.iter().map(|p| p.volume).sum();
            if total.is_nan() || total <= 0.0 {
                return Err(CookError::Degenerate(
                    "the decomposition has no volume".into(),
                ));
            }
            let tolerance = settings.hull_tolerance * length(extent);
            let parts = absorb_slivers(parts, budgets.min_part_volume_fraction as f64, tolerance)?;
            merge_to(parts, settings.max_hulls as usize)?
        }
    };
    let tolerance = match mode {
        ConvexMode::Hull => DecompositionSettings::default().hull_tolerance,
        ConvexMode::Decompose(s) => s.hull_tolerance,
    };
    let mut hulls = Vec::with_capacity(parts.len());
    for part in &parts {
        let (limited, error) = limit_vertices(part, budgets.max_hull_vertices as usize, tolerance)?;
        report.max_hull_error_m = report.max_hull_error_m.max(error);
        hulls.push(limited);
    }
    check_parts(&hulls, budgets)?;
    let volume: f64 = hulls.iter().map(|h| h.volume).sum();
    report.parts = hulls.len() as u32;
    report.vertices = hulls.iter().map(|h| h.vertices.len() as u32).sum();
    report.triangles = hulls.iter().map(|h| h.triangles.len() as u32).sum();
    report.volume_m3 = volume;
    if mesh_volume > 0.0 {
        report.hull_volume_ratio = volume / mesh_volume;
    }
    let mut out: Vec<ConvexHull> = hulls
        .into_iter()
        .map(|h| ConvexHull {
            vertices: h.vertices,
            triangles: h.triangles.iter().map(|t| t.map(|i| i as u16)).collect(),
        })
        .collect();
    let shape = if out.len() == 1 {
        CookedShape::Convex(out.pop().expect("one"))
    } else {
        CookedShape::Compound(out)
    };
    Ok((shape, report))
}

fn check_settings(s: &DecompositionSettings, budgets: &CookBudgets) -> Result<(), CookError> {
    if s.max_hulls == 0 {
        return input("max_hulls is 0");
    }
    if s.max_hulls > budgets.max_hulls {
        return budget("max_hulls", s.max_hulls as f64, budgets.max_hulls as f64);
    }
    if !(16..=256).contains(&s.resolution) {
        return input(format!("resolution {} is not 16 to 256", s.resolution));
    }
    if s.plane_downsampling == 0 || s.hull_downsampling == 0 {
        return input("downsampling must be 1 or more");
    }
    let finite = [s.concavity, s.alpha, s.beta, s.hull_tolerance];
    if finite.iter().any(|v| !v.is_finite() || *v < 0.0) || s.concavity <= 0.0 {
        return input("concavity, alpha, beta and the hull tolerance must be finite and positive");
    }
    Ok(())
}

/// The positions the triangles use, in first use.
fn used_points(mesh: &MeshInput<'_>) -> Vec<[f32; 3]> {
    let mut seen = vec![false; mesh.positions.len()];
    let mut out = Vec::new();
    for i in mesh.triangles.iter().flatten() {
        if !std::mem::replace(&mut seen[*i as usize], true) {
            out.push(mesh.positions[*i as usize]);
        }
    }
    out
}

fn bounds(points: &[[f32; 3]]) -> ([f32; 3], [f32; 3]) {
    let mut min = [f32::INFINITY; 3];
    let mut max = [f32::NEG_INFINITY; 3];
    for p in points {
        for k in 0..3 {
            min[k] = min[k].min(p[k]);
            max[k] = max[k].max(p[k]);
        }
    }
    (min, max)
}

fn length(v: [f32; 3]) -> f32 {
    dot(v, v).sqrt()
}

fn to_parry(p: [f32; 3]) -> Vector {
    Vector::new(p[0], p[1], p[2])
}

/// parry's hull of `points`, in canonical form; `None` when they have no 3D hull. parry's
/// own errors and any panic inside it are caught, so bad geometry is an error, not a crash.
fn hull_of(points: &[[f32; 3]]) -> Option<Hull> {
    if points.len() < 4 {
        return None;
    }
    let input: Vec<Vector> = points.iter().copied().map(to_parry).collect();
    let (vertices, triangles) =
        catch_unwind(AssertUnwindSafe(|| try_convex_hull(&input).ok())).ok()??;
    let vertices: Vec<[f32; 3]> = vertices.iter().map(|v| [v.x, v.y, v.z]).collect();
    canonical(vertices, triangles)
}

/// Canonical order (vertices by `(x, y, z)` with `total_cmp`, triangles rotated to their
/// smallest index and sorted) and the volume. `None` for fewer than 4 vertices or no volume.
fn canonical(vertices: Vec<[f32; 3]>, triangles: Vec<[u32; 3]>) -> Option<Hull> {
    let vertices: Vec<[f32; 3]> = vertices
        .into_iter()
        .map(|p| p.map(|v| if v == 0.0 { 0.0 } else { v }))
        .collect();
    if vertices.len() < 4 || triangles.len() < 4 {
        return None;
    }
    let mut order: Vec<usize> = (0..vertices.len()).collect();
    order.sort_by(|a, b| cmp_point(&vertices[*a], &vertices[*b]).then(a.cmp(b)));
    let mut remap = vec![0u32; vertices.len()];
    for (new, old) in order.iter().enumerate() {
        remap[*old] = new as u32;
    }
    let mut triangles: Vec<[u32; 3]> = triangles
        .iter()
        .map(|t| {
            let t = t.map(|i| remap[i as usize]);
            let first = (0..3).min_by_key(|k| t[*k]).expect("3");
            [t[first], t[(first + 1) % 3], t[(first + 2) % 3]]
        })
        .collect();
    triangles.sort();
    let vertices: Vec<[f32; 3]> = order.iter().map(|i| vertices[*i]).collect();
    let volume = signed_volume(&vertices, &triangles);
    (volume > 0.0).then_some(Hull {
        vertices,
        triangles,
        volume,
    })
}

fn cmp_point(a: &[f32; 3], b: &[f32; 3]) -> std::cmp::Ordering {
    a[0].total_cmp(&b[0])
        .then(a[1].total_cmp(&b[1]))
        .then(a[2].total_cmp(&b[2]))
}

fn cmp_hull(a: &Hull, b: &Hull) -> std::cmp::Ordering {
    for (x, y) in a.vertices.iter().zip(&b.vertices) {
        let o = cmp_point(x, y);
        if o.is_ne() {
            return o;
        }
    }
    a.vertices.len().cmp(&b.vertices.len())
}

/// parry's V-HACD on one thread with exact hulls, its parts in canonical order, and the share
/// of inside voxels.
fn decompose(
    mesh: &MeshInput<'_>,
    s: &DecompositionSettings,
) -> Result<(Vec<Hull>, f32), CookError> {
    let params = VHACDParameters {
        resolution: s.resolution,
        concavity: s.concavity,
        plane_downsampling: s.plane_downsampling,
        convex_hull_downsampling: s.hull_downsampling,
        alpha: s.alpha,
        beta: s.beta,
        max_convex_hulls: s.max_hulls as u32,
        fill_mode: match s.fill {
            FillMode::FloodFill => ParryFill::FloodFill {
                detect_cavities: false,
            },
            FillMode::SurfaceOnly => ParryFill::SurfaceOnly,
        },
        ..VHACDParameters::default()
    };
    let points: Vec<Vector> = mesh.positions.iter().copied().map(to_parry).collect();
    let run = catch_unwind(AssertUnwindSafe(|| {
        let vhacd = VHACD::decompose(&params, &points, mesh.triangles, true);
        let (mut inside, mut all) = (0usize, 0usize);
        for part in vhacd.voxel_parts() {
            all += part.len();
            inside += part.voxels().iter().filter(|v| !v.is_on_surface).count();
        }
        let filled = if all == 0 {
            0.0
        } else {
            inside as f32 / all as f32
        };
        (
            vhacd.compute_exact_convex_hulls(&points, mesh.triangles),
            filled,
        )
    }));
    let Ok((raw, filled)) = run else {
        return Err(CookError::Degenerate(
            "the decomposition failed on this mesh".into(),
        ));
    };
    let mut parts: Vec<Hull> = raw
        .into_iter()
        .filter_map(|(v, t)| canonical(v.iter().map(|p| [p.x, p.y, p.z]).collect(), t))
        .collect();
    if parts.is_empty() {
        return Err(CookError::Degenerate(
            "the decomposition gave no solid part".into(),
        ));
    }
    parts.sort_by(cmp_hull);
    Ok((parts, filled))
}

/// The volume merging two parts adds: their union hull's volume less their own.
fn merge_cost(a: &Hull, b: &Hull) -> Option<(f64, Hull)> {
    let mut points = a.vertices.clone();
    points.extend_from_slice(&b.vertices);
    let union = hull_of(&points)?;
    Some((union.volume - a.volume - b.volume, union))
}

fn touching(a: &Hull, b: &Hull, tolerance: f32) -> bool {
    let (amin, amax) = bounds(&a.vertices);
    let (bmin, bmax) = bounds(&b.vertices);
    (0..3).all(|k| amin[k] <= bmax[k] + tolerance && bmin[k] <= amax[k] + tolerance)
}

/// Step 2: a part under `min_fraction` of the total volume merges into the touching part it
/// costs least to join (ties to the lowest index). A sliver touching nothing stays, and the
/// budget check refuses it.
fn absorb_slivers(
    mut parts: Vec<Hull>,
    min_fraction: f64,
    tolerance: f32,
) -> Result<Vec<Hull>, CookError> {
    loop {
        if parts.len() < 2 {
            return Ok(parts);
        }
        let total: f64 = parts.iter().map(|p| p.volume).sum();
        let mut absorbed = false;
        for i in 0..parts.len() {
            if parts[i].volume / total >= min_fraction {
                continue;
            }
            let mut best: Option<(f64, usize, Hull)> = None;
            for j in 0..parts.len() {
                if j == i || !touching(&parts[i], &parts[j], tolerance) {
                    continue;
                }
                if let Some((cost, union)) = merge_cost(&parts[i], &parts[j])
                    && best.as_ref().is_none_or(|b| cost < b.0)
                {
                    best = Some((cost, j, union));
                }
            }
            if let Some((_, j, union)) = best {
                let (lo, hi) = (i.min(j), i.max(j));
                parts.remove(hi);
                parts[lo] = union;
                parts.sort_by(cmp_hull);
                absorbed = true;
                break;
            }
        }
        if !absorbed {
            return Ok(parts);
        }
    }
}

/// Step 1: while there are more than `max` parts, merge the pair `(i, j)`, `i < j` in canonical
/// order, whose union hull adds the least volume (ties to the lowest pair). Costs are cached
/// by part, so only pairs with the merged part are computed again.
fn merge_to(parts: Vec<Hull>, max: usize) -> Result<Vec<Hull>, CookError> {
    let mut next_id = 0usize;
    let mut parts: Vec<(usize, Hull)> = parts
        .into_iter()
        .map(|h| {
            next_id += 1;
            (next_id - 1, h)
        })
        .collect();
    let mut costs: BTreeMap<(usize, usize), Option<f64>> = BTreeMap::new();
    while parts.len() > max {
        let mut best: Option<(f64, usize, usize)> = None;
        for i in 0..parts.len() {
            for j in i + 1..parts.len() {
                let key = (parts[i].0.min(parts[j].0), parts[i].0.max(parts[j].0));
                let cost = *costs
                    .entry(key)
                    .or_insert_with(|| merge_cost(&parts[i].1, &parts[j].1).map(|c| c.0));
                if let Some(cost) = cost
                    && best.is_none_or(|b| cost < b.0)
                {
                    best = Some((cost, i, j));
                }
            }
        }
        let Some((_, i, j)) = best else {
            return Err(CookError::Degenerate("no two parts could be merged".into()));
        };
        let (_, union) = merge_cost(&parts[i].1, &parts[j].1).expect("its cost was computed");
        parts.remove(j);
        parts[i] = (next_id, union);
        next_id += 1;
        parts.sort_by(|a, b| cmp_hull(&a.1, &b.1));
    }
    Ok(parts.into_iter().map(|(_, h)| h).collect())
}

/// Step 3: a hull over `limit` vertices keeps a subset: the six axis extremes, then the vertex
/// farthest outside the hull of those kept (ties to the lowest index), until `limit` or until
/// the farthest is within `tolerance` of the part's bounding-box diagonal. The result lies
/// inside the true hull; the second value is the farthest a vertex is left outside it.
fn limit_vertices(hull: &Hull, limit: usize, tolerance: f32) -> Result<(Hull, f32), CookError> {
    if hull.vertices.len() <= limit {
        return Ok((hull.clone(), 0.0));
    }
    let v = &hull.vertices;
    let (min, max) = bounds(v);
    let tolerance = tolerance * length(sub(max, min));
    let mut kept: Vec<usize> = Vec::new();
    for k in 0..3 {
        let lo = (0..v.len())
            .min_by(|a, b| v[*a][k].total_cmp(&v[*b][k]).then(a.cmp(b)))
            .expect("vertices");
        let hi = (0..v.len())
            .max_by(|a, b| v[*a][k].total_cmp(&v[*b][k]).then(b.cmp(a)))
            .expect("vertices");
        for i in [lo, hi] {
            if !kept.contains(&i) {
                kept.push(i);
            }
        }
    }
    let mut chosen = vec![false; v.len()];
    for i in &kept {
        chosen[*i] = true;
    }
    loop {
        let points: Vec<[f32; 3]> = kept.iter().map(|i| v[*i]).collect();
        let current = hull_of(&points);
        // The farthest vertex outside the kept hull, or, while the kept points have no 3D
        // hull yet, the one farthest from every kept point.
        let mut far: Option<(f32, usize)> = None;
        for (i, p) in v.iter().enumerate() {
            if chosen[i] {
                continue;
            }
            let d = match &current {
                Some(h) => outside(h, *p),
                None => points
                    .iter()
                    .map(|q| length(sub(*p, *q)))
                    .fold(f32::INFINITY, f32::min),
            };
            if far.is_none_or(|f| d > f.0) {
                far = Some((d, i));
            }
        }
        match (current, far) {
            (Some(h), Some((d, _))) if d <= tolerance || kept.len() >= limit => {
                return Ok((h, d.max(0.0)));
            }
            (Some(h), None) => return Ok((h, 0.0)),
            (_, Some((_, i))) if kept.len() < limit => {
                chosen[i] = true;
                kept.push(i);
            }
            _ => {
                return Err(CookError::Degenerate(
                    "a hull's vertices have no 3D hull within the vertex limit".into(),
                ))
            }
        }
    }
}

/// How far `p` lies outside `hull`: the largest signed distance to its face planes.
fn outside(hull: &Hull, p: [f32; 3]) -> f32 {
    hull.triangles
        .iter()
        .filter_map(|t| {
            let [a, b, c] = t.map(|i| hull.vertices[i as usize]);
            let n = cross(sub(b, a), sub(c, a));
            let len = length(n);
            (len > 0.0).then(|| dot(n, sub(p, a)) / len)
        })
        .fold(f32::NEG_INFINITY, f32::max)
}

/// Budgets left after the in-house steps: the part volume fraction and ratio.
fn check_parts(hulls: &[Hull], budgets: &CookBudgets) -> Result<(), CookError> {
    if hulls.len() > budgets.max_hulls as usize {
        return budget("max_hulls", hulls.len() as f64, budgets.max_hulls as f64);
    }
    let total: f64 = hulls.iter().map(|h| h.volume).sum();
    if total.is_nan() || total <= 0.0 {
        return Err(CookError::Degenerate("the collider has no volume".into()));
    }
    let smallest = hulls.iter().map(|h| h.volume).fold(f64::INFINITY, f64::min);
    let largest = hulls.iter().map(|h| h.volume).fold(0.0, f64::max);
    let fraction = smallest / total;
    if fraction < budgets.min_part_volume_fraction as f64 {
        return budget(
            "min_part_volume_fraction",
            fraction,
            budgets.min_part_volume_fraction as f64,
        );
    }
    let ratio = largest / smallest;
    if ratio > budgets.max_part_volume_ratio as f64 {
        return budget(
            "max_part_volume_ratio",
            ratio,
            budgets.max_part_volume_ratio as f64,
        );
    }
    for h in hulls {
        let (min, max) = bounds(&h.vertices);
        let e = sub(max, min);
        let small = e.iter().copied().fold(f32::INFINITY, f32::min);
        let large = e.iter().copied().fold(0.0f32, f32::max);
        if small.is_nan() || small <= 1e-4 * large {
            return Err(CookError::Degenerate("a hull is flat".into()));
        }
    }
    Ok(())
}
