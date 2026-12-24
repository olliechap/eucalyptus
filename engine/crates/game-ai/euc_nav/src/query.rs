//! Spatial queries: nearest polygon through the BV-tree, surface heights, raycasts along the
//! mesh, constrained movement along the surface, wall segments and random reachable points.

use std::collections::BTreeSet;

use euc_math::{Rng, Vec3, WorldPos};

use crate::geom::{
    area_xz, clip_segment, closest_on_segment, dist_xz, inside_xz, param_along, side,
};
use crate::mesh::Conn;
use crate::{NavError, NavLayer, NavMesh, NavTile, PolyRef, QueryFilter};

/// What a raycast along the mesh found.
#[derive(Clone, Debug, PartialEq)]
pub struct NavRaycastHit {
    /// True when a wall or ledge stopped the ray before its end.
    pub hit: bool,
    /// Fraction of the segment travelled: 1 when it reached the end.
    pub t: f32,
    /// Where the ray stopped, on the surface.
    pub pos: WorldPos,
    /// Normal of the wall it hit, facing back into the mesh, on the ground plane; zero when it
    /// reached the end.
    pub normal: Vec3,
    /// Polygons the ray crossed, from the start.
    pub path: Vec<PolyRef>,
}

impl NavRaycastHit {
    /// The polygon the ray ended in.
    pub fn end_poly(&self) -> Option<PolyRef> {
        self.path.last().copied()
    }
}

/// Parameters along a polygon edge covered by portals `filter` lets through.
fn edge_portals(
    mesh: &NavMesh,
    conns: &[Conn],
    edge: usize,
    a: Vec3,
    b: Vec3,
    filter: &QueryFilter,
) -> Vec<(f32, f32, PolyRef)> {
    let mut out = Vec::new();
    for c in conns {
        if usize::from(c.edge) != edge || c.link.is_some() || !filter.passes(mesh.area_at(c.to)) {
            continue;
        }
        let (t0, t1) = (param_along(a, b, c.a), param_along(a, b, c.b));
        out.push((t0.min(t1).clamp(0.0, 1.0), t0.max(t1).clamp(0.0, 1.0), c.to));
    }
    out
}

impl NavTile {
    /// The surface point of polygon `poly` closest to tile-local `p`.
    pub(crate) fn closest_local(&self, poly: usize, p: Vec3) -> Vec3 {
        let mut pts = [Vec3::ZERO; 6];
        let n = self.poly_points_into(poly, Vec3::ZERO, &mut pts);
        let pts = &pts[..n];
        if inside_xz(pts, p)
            && let Some(y) = self.height_at(poly, p)
        {
            return Vec3::new(p.x, y, p.z);
        }
        let mut best = pts[0];
        let mut best_d = f32::INFINITY;
        for i in 0..n {
            let (c, _) = closest_on_segment(pts[i], pts[(i + 1) % n], p);
            let d = dist_xz(c, p);
            if d < best_d {
                best_d = d;
                best = c;
            }
        }
        match self.height_at(poly, best) {
            Some(y) => Vec3::new(best.x, y, best.z),
            None => best,
        }
    }
}

impl NavMesh {
    /// The highest mesh point straight below `pos` that `filter` allows, or up to 0.1 m above it.
    pub fn floor_below(
        &self,
        layer: NavLayer,
        pos: WorldPos,
        filter: &QueryFilter,
    ) -> Option<(PolyRef, WorldPos)> {
        const ABOVE_M: f32 = 0.1;
        let mut best: Option<(f64, PolyRef)> = None;
        let mut cand = Vec::new();
        let mut pts = [Vec3::ZERO; 6];
        for (slot, generation, tile) in self.tiles_in(layer) {
            let p = tile.local(pos);
            let (lo, hi) = tile.bounds();
            if p.x < lo.x || p.x > hi.x || p.z < lo.z || p.z > hi.z || p.y + ABOVE_M < lo.y {
                continue;
            }
            cand.clear();
            tile.query_bv(
                Vec3::new(p.x, lo.y - 1.0, p.z),
                Vec3::new(p.x, p.y + 1.0, p.z),
                &mut cand,
            );
            cand.sort_unstable();
            for &i in &cand {
                let at = usize::from(i);
                let n = tile.poly_points_into(at, Vec3::ZERO, &mut pts);
                if !filter.passes(tile.polys[at].area) || !inside_xz(&pts[..n], p) {
                    continue;
                }
                let Some(y) = tile.height_at(at, p).filter(|y| *y <= p.y + ABOVE_M) else {
                    continue;
                };
                let y = tile.origin().0.y + f64::from(y);
                if best.is_none_or(|(b, _)| y > b) {
                    best = Some((y, PolyRef::new(slot, generation, i, layer)));
                }
            }
        }
        best.map(|(y, poly)| {
            let mut at = pos;
            at.0.y = y;
            (poly, at)
        })
    }

    /// The polygon nearest to `pos` whose closest point lies within `extents` of it.
    pub fn nearest_poly(
        &self,
        layer: NavLayer,
        pos: WorldPos,
        extents: Vec3,
        filter: &QueryFilter,
    ) -> Option<(PolyRef, WorldPos)> {
        self.nearest_poly_with(layer, pos, extents, filter, &mut Vec::new())
    }

    /// [`NavMesh::nearest_poly`] with the candidate list held by the caller, so a caller that
    /// keeps `cand` between calls allocates nothing once it has grown.
    pub(crate) fn nearest_poly_with(
        &self,
        layer: NavLayer,
        pos: WorldPos,
        extents: Vec3,
        filter: &QueryFilter,
        cand: &mut Vec<u16>,
    ) -> Option<(PolyRef, WorldPos)> {
        let mut best: Option<(f32, PolyRef, WorldPos)> = None;
        for (slot, generation, tile) in self.tiles_in(layer) {
            let p = tile.local(pos);
            let (lo, hi) = tile.bounds();
            if p.x + extents.x < lo.x
                || p.x - extents.x > hi.x
                || p.z + extents.z < lo.z
                || p.z - extents.z > hi.z
                || p.y + extents.y < lo.y - 1.0
                || p.y - extents.y > hi.y + 1.0
            {
                continue;
            }
            cand.clear();
            tile.query_bv(p - extents, p + extents, cand);
            cand.sort_unstable();
            for &i in cand.iter() {
                let poly = &tile.polys[usize::from(i)];
                if !filter.passes(poly.area) {
                    continue;
                }
                let c = tile.closest_local(usize::from(i), p);
                let d = c - p;
                if d.x.abs() > extents.x || d.y.abs() > extents.y || d.z.abs() > extents.z {
                    continue;
                }
                let dist = d.length();
                if best.as_ref().is_none_or(|b| dist < b.0) {
                    let r = PolyRef::new(slot, generation, i, layer);
                    best = Some((dist, r, tile.origin().offset(c)));
                }
            }
        }
        best.map(|(_, r, p)| (r, p))
    }

    /// The point of polygon `poly` closest to `pos`, on its surface.
    pub fn closest_point_on_poly(
        &self,
        poly: PolyRef,
        pos: WorldPos,
    ) -> Result<WorldPos, NavError> {
        let (_, tile, p) = self.resolve_slot(poly).ok_or(NavError::StalePoly(poly))?;
        Ok(tile.origin().offset(tile.closest_local(p, tile.local(pos))))
    }

    /// The middle of polygon `poly` (the mean of its corners), on its surface.
    pub fn poly_centre(&self, poly: PolyRef) -> Option<WorldPos> {
        let (_, tile, p) = self.resolve_slot(poly)?;
        let np = &tile.polys[p];
        let n = usize::from(np.vert_count).max(1);
        let mut sum = Vec3::ZERO;
        for &i in &np.verts[..n] {
            let v = tile.verts[usize::from(i)];
            sum += Vec3::new(v[0], v[1], v[2]);
        }
        let mid = sum * (1.0 / n as f32);
        Some(tile.origin().offset(tile.closest_local(p, mid)))
    }

    /// The surface height under `pos` on polygon `poly`, when `pos` is over it.
    pub fn poly_height(&self, poly: PolyRef, pos: WorldPos) -> Option<f64> {
        let (_, tile, p) = self.resolve_slot(poly)?;
        let l = tile.local(pos);
        let mut pts = [Vec3::ZERO; 6];
        let n = tile.poly_points_into(p, Vec3::ZERO, &mut pts);
        if !inside_xz(&pts[..n], l) {
            return None;
        }
        let y = tile.height_at(p, l)?;
        Some(tile.origin().0.y + f64::from(y))
    }

    /// Casts a ray along the surface from `from` (on polygon `start`) towards `to`, stopping
    /// at the first wall, ledge or polygon `filter` refuses.
    pub fn raycast(
        &self,
        start: PolyRef,
        from: WorldPos,
        to: WorldPos,
        filter: &QueryFilter,
    ) -> Result<NavRaycastHit, NavError> {
        if !self.is_valid(start) {
            return Err(NavError::StalePoly(start));
        }
        let p1 = to.relative_to(from);
        let p0 = Vec3::ZERO;
        let mut cur = start;
        let mut path = vec![start];
        let mut pts = [Vec3::ZERO; 6];
        let surface = |poly: PolyRef, p: Vec3| -> WorldPos {
            let at = from.offset(p);
            match self.poly_height(poly, at) {
                Some(y) => WorldPos(euc_math::DVec3::new(at.0.x, y, at.0.z)),
                None => at,
            }
        };
        for _ in 0..4096 {
            let (slot, tile, pi) = self.resolve_slot(cur).ok_or(NavError::StalePoly(cur))?;
            let off = tile.origin().relative_to(from);
            let n = tile.poly_points_into(pi, off, &mut pts);
            let Some((_, tmax, _, seg_max)) = clip_segment(p0, p1, &pts[..n]) else {
                return Ok(NavRaycastHit {
                    hit: true,
                    t: 0.0,
                    pos: surface(cur, p0),
                    normal: Vec3::ZERO,
                    path,
                });
            };
            if seg_max == usize::MAX {
                return Ok(NavRaycastHit {
                    hit: false,
                    t: 1.0,
                    pos: surface(cur, p1),
                    normal: Vec3::ZERO,
                    path,
                });
            }
            let cross = p0.lerp(p1, tmax);
            let (a, b) = (pts[seg_max], pts[(seg_max + 1) % n]);
            let la = a - off;
            let lb = b - off;
            let t_edge = param_along(a, b, cross);
            let next = edge_portals(self, &slot.conns[pi], seg_max, la, lb, filter)
                .into_iter()
                .find(|(lo, hi, _)| t_edge >= lo - 1e-3 && t_edge <= hi + 1e-3)
                .map(|(_, _, to)| to);
            match next {
                Some(to) if !path.contains(&to) => {
                    path.push(to);
                    cur = to;
                }
                _ => {
                    let (ex, ez) = (b.x - a.x, b.z - a.z);
                    let normal = Vec3::new(ez, 0.0, -ex).normalize_or_zero();
                    return Ok(NavRaycastHit {
                        hit: true,
                        t: tmax,
                        pos: surface(cur, cross),
                        normal,
                        path,
                    });
                }
            }
        }
        Ok(NavRaycastHit {
            hit: true,
            t: 0.0,
            pos: from,
            normal: Vec3::ZERO,
            path,
        })
    }

    /// Moves from `from` on polygon `start` towards `to`, sliding along walls, and never
    /// leaves the mesh. Returns the polygon and point reached and the polygons crossed, from
    /// `start` to the end.
    pub fn move_along_surface(
        &self,
        start: PolyRef,
        from: WorldPos,
        to: WorldPos,
        filter: &QueryFilter,
    ) -> Result<(PolyRef, WorldPos, Vec<PolyRef>), NavError> {
        if !self.is_valid(start) {
            return Err(NavError::StalePoly(start));
        }
        let target = to.relative_to(from);
        let centre = target * 0.5;
        let radius = dist_xz(Vec3::ZERO, target) * 0.5 + 0.001;
        let mut nodes: Vec<(PolyRef, usize)> = vec![(start, usize::MAX)];
        let mut seen: BTreeSet<PolyRef> = BTreeSet::new();
        seen.insert(start);
        let mut best = (0usize, Vec3::ZERO, f32::INFINITY);
        let mut pts = [Vec3::ZERO; 6];
        let mut i = 0;
        while i < nodes.len() && i < 256 {
            let cur = nodes[i].0;
            let Some((slot, tile, pi)) = self.resolve_slot(cur) else {
                i += 1;
                continue;
            };
            let off = tile.origin().relative_to(from);
            let n = tile.poly_points_into(pi, off, &mut pts);
            if inside_xz(&pts[..n], target) {
                best = (i, target, 0.0);
                break;
            }
            for e in 0..n {
                let (a, b) = (pts[e], pts[(e + 1) % n]);
                let portals = edge_portals(self, &slot.conns[pi], e, a - off, b - off, filter);
                let walls = crate::geom::uncovered(portals.iter().map(|p| (p.0, p.1)).collect());
                for (w0, w1) in walls {
                    let (c, _) = closest_on_segment(a.lerp(b, w0), a.lerp(b, w1), target);
                    let d = dist_xz(c, target);
                    if d < best.2 {
                        best = (i, c, d);
                    }
                }
                for (t0, t1, to_poly) in portals {
                    if seen.contains(&to_poly) {
                        continue;
                    }
                    let (c, _) = closest_on_segment(a.lerp(b, t0), a.lerp(b, t1), centre);
                    if dist_xz(c, centre) > radius {
                        continue;
                    }
                    seen.insert(to_poly);
                    nodes.push((to_poly, i));
                }
            }
            i += 1;
        }
        let (bi, pos, _) = best;
        let mut visited = Vec::new();
        let mut at = bi;
        while at != usize::MAX {
            visited.push(nodes[at].0);
            at = nodes[at].1;
        }
        visited.reverse();
        let end = nodes[bi].0;
        let mut out = from.offset(pos);
        if let Some(y) = self.poly_height(end, out) {
            out.0.y = y;
        }
        Ok((end, out, visited))
    }

    /// Wall segments within `radius` of `pos`, found from polygon `start` outwards, relative
    /// to `pos`. Gaps the filter refuses count as walls.
    pub fn walls_near(
        &self,
        start: PolyRef,
        pos: WorldPos,
        radius: f32,
        filter: &QueryFilter,
        out: &mut Vec<(Vec3, Vec3)>,
    ) {
        out.clear();
        let mut queue = vec![start];
        let mut seen: BTreeSet<PolyRef> = BTreeSet::new();
        seen.insert(start);
        let mut pts = [Vec3::ZERO; 6];
        let mut i = 0;
        while i < queue.len() && i < 48 {
            let cur = queue[i];
            i += 1;
            let Some((slot, tile, pi)) = self.resolve_slot(cur) else {
                continue;
            };
            let off = tile.origin().relative_to(pos);
            let n = tile.poly_points_into(pi, off, &mut pts);
            for e in 0..n {
                let (a, b) = (pts[e], pts[(e + 1) % n]);
                let portals = edge_portals(self, &slot.conns[pi], e, a - off, b - off, filter);
                for (w0, w1) in crate::geom::uncovered(portals.iter().map(|p| (p.0, p.1)).collect())
                {
                    let (wa, wb) = (a.lerp(b, w0), a.lerp(b, w1));
                    let (c, _) = closest_on_segment(wa, wb, Vec3::ZERO);
                    if dist_xz(c, Vec3::ZERO) <= radius {
                        out.push((wa, wb));
                    }
                }
                for (t0, t1, to_poly) in portals {
                    if seen.contains(&to_poly) {
                        continue;
                    }
                    let (c, _) = closest_on_segment(a.lerp(b, t0), a.lerp(b, t1), Vec3::ZERO);
                    if dist_xz(c, Vec3::ZERO) <= radius {
                        seen.insert(to_poly);
                        queue.push(to_poly);
                    }
                }
            }
        }
    }

    /// Every wall or ledge segment on `layer`, with the polygon it bounds and the outward
    /// normal. Cover generation in behaviour starts from these.
    pub fn boundary_edges(&self, layer: NavLayer) -> Vec<(WorldPos, WorldPos, Vec3, PolyRef)> {
        let filter = QueryFilter::default();
        let mut out = Vec::new();
        let mut pts = [Vec3::ZERO; 6];
        for (slot_index, generation, tile) in self.tiles_in(layer) {
            let slot = &self.slots[slot_index as usize];
            for pi in 0..tile.polys.len() {
                let n = tile.poly_points_into(pi, Vec3::ZERO, &mut pts);
                for e in 0..n {
                    let (a, b) = (pts[e], pts[(e + 1) % n]);
                    let portals = edge_portals(self, &slot.conns[pi], e, a, b, &filter);
                    let normal = Vec3::new(-(b.z - a.z), 0.0, b.x - a.x).normalize_or_zero();
                    let r = PolyRef::new(slot_index, generation, pi as u16, layer);
                    for (w0, w1) in
                        crate::geom::uncovered(portals.iter().map(|p| (p.0, p.1)).collect())
                    {
                        out.push((
                            tile.origin().offset(a.lerp(b, w0)),
                            tile.origin().offset(a.lerp(b, w1)),
                            normal,
                            r,
                        ));
                    }
                }
            }
        }
        out
    }

    /// A random point within `radius_m` of `center` (on the ground plane) that can be reached
    /// from the polygon nearest `center`. The same `rng` state gives the same point.
    pub fn random_point(
        &self,
        layer: NavLayer,
        center: WorldPos,
        radius_m: f32,
        filter: &QueryFilter,
        rng: &mut Rng,
    ) -> Option<(PolyRef, WorldPos)> {
        let radius = if radius_m.is_finite() {
            radius_m.max(0.0)
        } else {
            0.0
        };
        let reach = Vec3::new(radius.max(0.5), 4.0, radius.max(0.5));
        let (start, start_pos) = self.nearest_poly(layer, center, reach, filter)?;
        let mut candidates: Vec<(PolyRef, f32)> = Vec::new();
        let mut total = 0.0;
        let mut cand = Vec::new();
        let mut pts = [Vec3::ZERO; 6];
        for (slot, generation, tile) in self.tiles_in(layer) {
            let c = tile.local(center);
            let ext = Vec3::new(radius, 1e4, radius);
            cand.clear();
            tile.query_bv(c - ext, c + ext, &mut cand);
            cand.sort_unstable();
            for &i in &cand {
                let poly = &tile.polys[usize::from(i)];
                let r = PolyRef::new(slot, generation, i, layer);
                if !filter.passes(poly.area) || !self.may_reach(start, r) {
                    continue;
                }
                let near = tile.closest_local(usize::from(i), c);
                if dist_xz(near, c) > radius {
                    continue;
                }
                let n = tile.poly_points_into(usize::from(i), Vec3::ZERO, &mut pts);
                total += area_xz(&pts[..n]);
                candidates.push((r, total));
            }
        }
        for _ in 0..32 {
            let pick = rng.f32() * total;
            let Some(&(r, _)) = candidates.iter().find(|(_, acc)| pick <= *acc) else {
                break;
            };
            let (_, tile, pi) = self.resolve_slot(r)?;
            let p = sample_poly(tile, pi, rng);
            if dist_xz(p, tile.local(center)) <= radius {
                return Some((r, tile.origin().offset(p)));
            }
        }
        Some((start, start_pos))
    }
}

fn sample_poly(tile: &NavTile, poly: usize, rng: &mut Rng) -> Vec3 {
    let mut pts = [Vec3::ZERO; 6];
    let n = tile.poly_points_into(poly, Vec3::ZERO, &mut pts);
    let a = pts[0];
    let mut areas = [0.0f32; 6];
    let mut total = 0.0;
    for i in 1..n - 1 {
        areas[i] = side(a, pts[i], pts[i + 1]).abs();
        total += areas[i];
    }
    let mut pick = rng.f32() * total;
    let mut tri = 1;
    for (i, area) in areas.iter().enumerate().take(n - 1).skip(1) {
        tri = i;
        if pick <= *area {
            break;
        }
        pick -= area;
    }
    let (b, c) = (pts[tri], pts[tri + 1]);
    let (mut u, mut v) = (rng.f32(), rng.f32());
    if u + v > 1.0 {
        u = 1.0 - u;
        v = 1.0 - v;
    }
    let p = a + (b - a) * u + (c - a) * v;
    match tile.height_at(poly, p) {
        Some(y) => Vec3::new(p.x, y, p.z),
        None => p,
    }
}
