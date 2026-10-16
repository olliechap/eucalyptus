//! Queries: nearest polygon, A* over polygons with a funnel pass, random points.

use std::cmp::Ordering;
use std::collections::BinaryHeap;

use mer_math::{Rng, Vec3, WorldPos};

use crate::{NavLayer, NavMesh, NavPoly, NavTile, PathFailure, PolyRef, QueryFilter};

/// Polygons a single path search may expand.
pub const MAX_SEARCH_NODES: usize = 65_536;

/// A found path: the polygons it crosses and the string-pulled waypoints, start and goal
/// included.
#[derive(Clone, Debug, PartialEq)]
pub struct PathCorridor {
    polys: Vec<PolyRef>,
    waypoints: Vec<WorldPos>,
}

impl PathCorridor {
    pub fn polys(&self) -> &[PolyRef] {
        &self.polys
    }

    pub fn waypoints(&self) -> &[WorldPos] {
        &self.waypoints
    }

    /// Length along the waypoints, in metres.
    pub fn length_m(&self) -> f64 {
        self.waypoints.windows(2).map(|w| w[0].distance(w[1])).sum()
    }

    /// True while every polygon still resolves.
    pub fn is_valid(&self, mesh: &NavMesh) -> bool {
        self.polys.iter().all(|p| mesh.resolve(*p).is_some())
    }
}

fn v3(a: [f32; 3]) -> Vec3 {
    Vec3::new(a[0], a[1], a[2])
}

/// Positive when `p` is left of `a -> b`, seen from above (+y).
fn side(a: Vec3, b: Vec3, p: Vec3) -> f32 {
    (b.z - a.z) * (p.x - a.x) - (b.x - a.x) * (p.z - a.z)
}

fn closest_on_segment(a: Vec3, b: Vec3, p: Vec3) -> Vec3 {
    let (dx, dz) = (b.x - a.x, b.z - a.z);
    let len2 = dx * dx + dz * dz;
    let t = if len2 > 0.0 {
        (((p.x - a.x) * dx + (p.z - a.z) * dz) / len2).clamp(0.0, 1.0)
    } else {
        0.0
    };
    a.lerp(b, t)
}

/// The surface point of a convex polygon closest to `p` (inside: straight below or above).
fn closest_on_poly(verts: &[[f32; 3]], p: Vec3) -> Vec3 {
    let n = verts.len();
    let mut inside = true;
    let mut sign = 0.0f32;
    for i in 0..n {
        let s = side(v3(verts[i]), v3(verts[(i + 1) % n]), p);
        if s.abs() > 1e-6 {
            if sign == 0.0 {
                sign = s.signum();
            } else if s.signum() != sign {
                inside = false;
                break;
            }
        }
    }
    if inside {
        if let Some(y) = height_in(verts, p) {
            return Vec3::new(p.x, y, p.z);
        }
    }
    let mut best = v3(verts[0]);
    let mut best_d = f32::INFINITY;
    for i in 0..n {
        let c = closest_on_segment(v3(verts[i]), v3(verts[(i + 1) % n]), p);
        let d = (c - p).length();
        if d < best_d {
            best_d = d;
            best = c;
        }
    }
    best
}

/// Surface height at `p` from a triangle fan, when `p` is over the polygon.
fn height_in(verts: &[[f32; 3]], p: Vec3) -> Option<f32> {
    let a = v3(verts[0]);
    for i in 1..verts.len() - 1 {
        let (b, c) = (v3(verts[i]), v3(verts[i + 1]));
        let det = (b.x - a.x) * (c.z - a.z) - (c.x - a.x) * (b.z - a.z);
        if det.abs() < 1e-12 {
            continue;
        }
        let u = ((p.x - a.x) * (c.z - a.z) - (c.x - a.x) * (p.z - a.z)) / det;
        let v = ((b.x - a.x) * (p.z - a.z) - (p.x - a.x) * (b.z - a.z)) / det;
        if u >= -1e-5 && v >= -1e-5 && u + v <= 1.0 + 1e-5 {
            return Some(a.y + u * (b.y - a.y) + v * (c.y - a.y));
        }
    }
    None
}

fn centroid(verts: &[[f32; 3]]) -> Vec3 {
    let sum = verts.iter().fold(Vec3::ZERO, |s, v| s + v3(*v));
    sum * (1.0 / verts.len() as f32)
}

fn area_xz(verts: &[[f32; 3]]) -> f32 {
    let a = v3(verts[0]);
    (1..verts.len() - 1)
        .map(|i| side(a, v3(verts[i]), v3(verts[i + 1])).abs() * 0.5)
        .sum()
}

#[derive(PartialEq)]
struct Open {
    f: f32,
    poly: u32,
}

impl Eq for Open {}

impl PartialOrd for Open {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Open {
    fn cmp(&self, other: &Self) -> Ordering {
        // Min-heap on f, then lower index first for determinism.
        other.f.total_cmp(&self.f).then(other.poly.cmp(&self.poly))
    }
}

impl NavMesh {
    /// The polygon nearest to `pos` whose closest point lies within `extents` of it.
    pub fn nearest_poly(
        &self,
        layer: NavLayer,
        pos: WorldPos,
        extents: Vec3,
        filter: &QueryFilter,
    ) -> Option<(PolyRef, WorldPos)> {
        let mut best: Option<(f32, PolyRef, WorldPos)> = None;
        for (slot, generation, tile) in self.tiles_in(layer) {
            let p = tile.local(pos);
            for (i, poly) in tile.polys.iter().enumerate() {
                if !filter.passes(poly.area) {
                    continue;
                }
                let c = closest_on_poly(tile.poly_verts(poly), p);
                let d = c - p;
                if d.x.abs() > extents.x || d.y.abs() > extents.y || d.z.abs() > extents.z {
                    continue;
                }
                let dist = d.length();
                if best.as_ref().is_none_or(|b| dist < b.0) {
                    let r = PolyRef::new(slot, generation, i as u16, layer);
                    best = Some((dist, r, tile.origin().offset(c)));
                }
            }
        }
        best.map(|(_, r, p)| (r, p))
    }

    /// A path from `from` to `to`, each snapped to the mesh within `extents`.
    pub fn find_path(
        &self,
        layer: NavLayer,
        from: WorldPos,
        to: WorldPos,
        extents: Vec3,
        filter: &QueryFilter,
    ) -> Result<PathCorridor, PathFailure> {
        let (start, start_pos) = self
            .nearest_poly(layer, from, extents, filter)
            .ok_or(PathFailure::NoStartPoly)?;
        let (goal, goal_pos) = self
            .nearest_poly(layer, to, extents, filter)
            .ok_or(PathFailure::NoGoalPoly)?;
        if !self.may_reach(start, goal) {
            return Err(PathFailure::Unreachable);
        }
        let (tile, _) = self.resolve(start).ok_or(PathFailure::TileUnloaded)?;
        let s = tile.local(start_pos);
        let g = tile.local(goal_pos);
        let route = search(tile, start.poly(), goal.poly(), s, g, filter)?;
        let mut portals = Vec::with_capacity(route.len());
        for pair in route.windows(2) {
            let poly = &tile.polys[usize::from(pair[0])];
            let Some(link) = tile.links_of(poly).iter().find(|l| l.to == pair[1]) else {
                return Err(PathFailure::Unreachable);
            };
            let (a, b) = (v3(link.a), v3(link.b));
            let c = centroid(tile.poly_verts(poly));
            let mid = (a + b) * 0.5;
            // (left, right) as seen walking from this polygon through the portal.
            if side(c, mid, a) >= side(c, mid, b) {
                portals.push((a, b));
            } else {
                portals.push((b, a));
            }
        }
        portals.push((g, g));
        let points = funnel(s, &portals);
        let make = |p: u16| PolyRef::new(start.tile_slot(), start.generation(), p, layer);
        Ok(PathCorridor {
            polys: route.into_iter().map(make).collect(),
            waypoints: points
                .into_iter()
                .map(|p| tile.origin().offset(p))
                .collect(),
        })
    }

    /// A random point within `radius_m` of `center` (measured on the ground plane) that can be
    /// reached from the polygon nearest `center`. The same `rng` state gives the same point.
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
        let (tile, _) = self.resolve(start)?;
        let component = tile.components[usize::from(start.poly())];
        let c = tile.local(center);
        let mut candidates: Vec<(u16, f32)> = Vec::new();
        let mut total = 0.0;
        for (i, poly) in tile.polys.iter().enumerate() {
            if tile.components[i] != component || !filter.passes(poly.area) {
                continue;
            }
            let verts = tile.poly_verts(poly);
            let near = closest_on_poly(verts, Vec3::new(c.x, verts[0][1], c.z));
            if ((near.x - c.x).powi(2) + (near.z - c.z).powi(2)).sqrt() > radius {
                continue;
            }
            total += area_xz(verts);
            candidates.push((i as u16, total));
        }
        for _ in 0..32 {
            let pick = rng.f32() * total;
            let Some(&(index, _)) = candidates.iter().find(|(_, acc)| pick <= *acc) else {
                break;
            };
            let p = sample_poly(tile, &tile.polys[usize::from(index)], rng);
            if ((p.x - c.x).powi(2) + (p.z - c.z).powi(2)).sqrt() <= radius {
                let r = PolyRef::new(start.tile_slot(), start.generation(), index, layer);
                return Some((r, tile.origin().offset(p)));
            }
        }
        Some((start, start_pos))
    }
}

fn sample_poly(tile: &NavTile, poly: &NavPoly, rng: &mut Rng) -> Vec3 {
    let verts = tile.poly_verts(poly);
    let a = v3(verts[0]);
    let areas: Vec<f32> = (1..verts.len() - 1)
        .map(|i| side(a, v3(verts[i]), v3(verts[i + 1])).abs())
        .collect();
    let total: f32 = areas.iter().sum();
    let mut pick = rng.f32() * total;
    let mut tri = 1;
    for (i, area) in areas.iter().enumerate() {
        tri = i + 1;
        if pick <= *area {
            break;
        }
        pick -= area;
    }
    let (b, c) = (v3(verts[tri]), v3(verts[tri + 1]));
    let (mut u, mut v) = (rng.f32(), rng.f32());
    if u + v > 1.0 {
        u = 1.0 - u;
        v = 1.0 - v;
    }
    a + (b - a) * u + (c - a) * v
}

fn search(
    tile: &NavTile,
    start: u16,
    goal: u16,
    start_pos: Vec3,
    goal_pos: Vec3,
    filter: &QueryFilter,
) -> Result<Vec<u16>, PathFailure> {
    let n = tile.polys.len();
    let mut g = vec![f32::INFINITY; n];
    let mut parent = vec![u16::MAX; n];
    let mut pos = vec![Vec3::ZERO; n];
    let mut closed = vec![false; n];
    let mut open = BinaryHeap::new();
    let s = usize::from(start);
    g[s] = 0.0;
    pos[s] = start_pos;
    open.push(Open {
        f: (goal_pos - start_pos).length(),
        poly: u32::from(start),
    });
    let mut expanded = 0;
    while let Some(Open { poly, .. }) = open.pop() {
        let p = poly as usize;
        if closed[p] {
            continue;
        }
        if p == usize::from(goal) {
            let mut route = vec![goal];
            let mut at = goal;
            while at != start {
                at = parent[usize::from(at)];
                route.push(at);
            }
            route.reverse();
            return Ok(route);
        }
        closed[p] = true;
        expanded += 1;
        if expanded > MAX_SEARCH_NODES {
            return Err(PathFailure::BudgetExceeded);
        }
        let here = &tile.polys[p];
        let cost = filter.cost(here.area);
        for link in tile.links_of(here) {
            let q = usize::from(link.to);
            if closed[q] || !filter.passes(tile.polys[q].area) {
                continue;
            }
            let entry = if q == usize::from(goal) {
                goal_pos
            } else {
                (v3(link.a) + v3(link.b)) * 0.5
            };
            let cand = g[p] + (entry - pos[p]).length() * cost;
            if cand < g[q] {
                g[q] = cand;
                parent[q] = p as u16;
                pos[q] = entry;
                open.push(Open {
                    f: cand + (goal_pos - entry).length(),
                    poly: q as u32,
                });
            }
        }
    }
    Err(PathFailure::Unreachable)
}

/// String pulling through `(left, right)` portals; the last portal is the goal twice.
fn funnel(start: Vec3, portals: &[(Vec3, Vec3)]) -> Vec<Vec3> {
    let same = |a: Vec3, b: Vec3| (a.x - b.x).abs() < 1e-5 && (a.z - b.z).abs() < 1e-5;
    let mut points = vec![start];
    let (mut apex, mut left, mut right) = (start, start, start);
    let (mut left_i, mut right_i) = (0usize, 0usize);
    let mut i = 0;
    while i < portals.len() {
        let (l, r) = portals[i];
        // Tighten the right side.
        if side(apex, right, r) >= 0.0 {
            if same(apex, right) || side(apex, left, r) < 0.0 {
                right = r;
                right_i = i;
            } else {
                apex = left;
                if !same(*points.last().unwrap_or(&start), apex) {
                    points.push(apex);
                }
                right = apex;
                right_i = left_i;
                i = left_i + 1;
                continue;
            }
        }
        // Tighten the left side.
        if side(apex, left, l) <= 0.0 {
            if same(apex, left) || side(apex, right, l) > 0.0 {
                left = l;
                left_i = i;
            } else {
                apex = right;
                if !same(*points.last().unwrap_or(&start), apex) {
                    points.push(apex);
                }
                left = apex;
                left_i = right_i;
                i = right_i + 1;
                continue;
            }
        }
        i += 1;
    }
    let goal = portals.last().map_or(start, |p| p.0);
    if !same(*points.last().unwrap_or(&start), goal) || points.len() == 1 {
        points.push(goal);
    }
    points
}
