//! Offline navmesh bake from triangle geometry, Recast-style: rasterise into a span heightfield,
//! filter by slope, step and clearance, erode by the agent radius, then merge walkable cells
//! into convex polygons and link them.

use euc_math::{Vec3, WorldPos};

use crate::{AgentProfile, AreaId, NavError, NavPoly, NavPortal, NavTile, NavTileKey};

/// How walkable cells become polygons.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PolyMode {
    /// Greedy merge into rectangles that follow the surface within a voxel and a half.
    Merge,
    /// One square polygon per walkable cell.
    Cells,
}

/// Bake parameters that are not part of the agent.
#[derive(Clone, Debug, PartialEq)]
pub struct NavBuildConfig {
    /// Horizontal voxel size in metres.
    pub voxel_size_m: f32,
    /// Vertical voxel size in metres.
    pub voxel_height_m: f32,
    /// Longest polygon side, in cells.
    pub max_poly_cells: u32,
    pub mode: PolyMode,
}

impl Default for NavBuildConfig {
    fn default() -> Self {
        Self {
            voxel_size_m: 0.15,
            voxel_height_m: 0.1,
            max_poly_cells: 32,
            mode: PolyMode::Merge,
        }
    }
}

/// Triangle soup in tile-local metres.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct NavGeometry {
    pub vertices: Vec<Vec3>,
    pub triangles: Vec<[u32; 3]>,
}

impl NavGeometry {
    /// Appends a quad as two triangles.
    pub fn add_quad(&mut self, a: Vec3, b: Vec3, c: Vec3, d: Vec3) {
        let base = self.vertices.len() as u32;
        self.vertices.extend([a, b, c, d]);
        self.triangles.push([base, base + 1, base + 2]);
        self.triangles.push([base, base + 2, base + 3]);
    }

    /// Appends the six faces of an axis-aligned box.
    pub fn add_box(&mut self, min: Vec3, max: Vec3) {
        let p = |x: bool, y: bool, z: bool| {
            Vec3::new(
                if x { max.x } else { min.x },
                if y { max.y } else { min.y },
                if z { max.z } else { min.z },
            )
        };
        let (f, t) = (false, true);
        self.add_quad(p(f, t, f), p(f, t, t), p(t, t, t), p(t, t, f));
        self.add_quad(p(f, f, f), p(t, f, f), p(t, f, t), p(f, f, t));
        self.add_quad(p(f, f, f), p(f, f, t), p(f, t, t), p(f, t, f));
        self.add_quad(p(t, f, f), p(t, t, f), p(t, t, t), p(t, f, t));
        self.add_quad(p(f, f, f), p(f, t, f), p(t, t, f), p(t, f, f));
        self.add_quad(p(f, f, t), p(t, f, t), p(t, t, t), p(f, t, t));
    }
}

const MAX_COLUMNS: usize = 1 << 22;
const NONE: u32 = u32::MAX;
/// Neighbour directions: -x, +z, +x, -z.
const DIRS: [(i32, i32); 4] = [(-1, 0), (0, 1), (1, 0), (0, -1)];

#[derive(Clone, Copy, Debug)]
struct Span {
    smin: i32,
    smax: i32,
    walkable: bool,
}

struct Cell {
    x: i32,
    z: i32,
    floor: i32,
    ceil: i32,
    nbr: [u32; 4],
    alive: bool,
}

struct Grid {
    w: i32,
    d: i32,
    min: Vec3,
    cs: f32,
    ch: f32,
    /// Start index and count of each column's cells.
    columns: Vec<(u32, u32)>,
    cells: Vec<Cell>,
}

impl Grid {
    fn nbr(&self, c: u32, dir: usize) -> u32 {
        let n = self.cells[c as usize].nbr[dir];
        if n != NONE && self.cells[n as usize].alive {
            n
        } else {
            NONE
        }
    }
}

/// Bakes one navmesh tile for `profile` from `geometry`, given in metres relative to `origin`.
pub fn bake_tile(
    geometry: &NavGeometry,
    origin: WorldPos,
    key: NavTileKey,
    profile: &AgentProfile,
    config: &NavBuildConfig,
) -> Result<NavTile, NavError> {
    profile.validate()?;
    let cs = config.voxel_size_m;
    let ch = config.voxel_height_m;
    if !(cs.is_finite() && ch.is_finite() && cs > 0.0 && ch > 0.0) {
        return Err(NavError::BadConfig("voxel sizes must be positive".into()));
    }
    let tris = gather(geometry)?;
    let (min, max) = bounds(&tris).ok_or(NavError::EmptyGeometry)?;
    let w = (((max.x - min.x) / cs).ceil() as i64).max(1);
    let d = (((max.z - min.z) / cs).ceil() as i64).max(1);
    if (w * d) as usize > MAX_COLUMNS {
        return Err(NavError::TooLarge(format!(
            "{w} x {d} columns; use a larger voxel or a smaller tile"
        )));
    }
    let (w, d) = (w as i32, d as i32);
    let climb = (profile.max_step_m / ch).floor() as i32;
    let height = (profile.height_m / ch).ceil() as i32;
    let radius = (profile.radius_m / cs).ceil() as i32;
    let cos_slope = profile.max_slope_rad.cos();

    let mut columns: Vec<Vec<Span>> = vec![Vec::new(); (w * d) as usize];
    for tri in &tris {
        rasterise(tri, min, cs, ch, w, d, climb, cos_slope, &mut columns);
    }
    filter(&mut columns, climb, height);
    let mut grid = open_cells(&columns, w, d, min, cs, ch);
    link(&mut grid, climb, height);
    erode(&mut grid, radius);
    let rects = merge(&grid, config);
    build_tile(&grid, &rects, origin, key, profile)
}

fn gather(geometry: &NavGeometry) -> Result<Vec<[Vec3; 3]>, NavError> {
    let mut tris = Vec::with_capacity(geometry.triangles.len());
    for t in &geometry.triangles {
        let get = |i: u32| {
            geometry.vertices.get(i as usize).copied().ok_or_else(|| {
                NavError::BadGeometry(format!(
                    "index {i} past {} vertices",
                    geometry.vertices.len()
                ))
            })
        };
        let tri = [get(t[0])?, get(t[1])?, get(t[2])?];
        if tri
            .iter()
            .all(|v| v.x.is_finite() && v.y.is_finite() && v.z.is_finite())
        {
            tris.push(tri);
        }
    }
    Ok(tris)
}

fn bounds(tris: &[[Vec3; 3]]) -> Option<(Vec3, Vec3)> {
    let first = tris.first()?[0];
    let (mut lo, mut hi) = (first, first);
    for v in tris.iter().flatten() {
        lo = Vec3::new(lo.x.min(v.x), lo.y.min(v.y), lo.z.min(v.z));
        hi = Vec3::new(hi.x.max(v.x), hi.y.max(v.y), hi.z.max(v.z));
    }
    Some((lo, hi))
}

fn clip(poly: &[Vec3], axis: usize, value: f32, keep_above: bool) -> Vec<Vec3> {
    let coord = |v: &Vec3| if axis == 0 { v.x } else { v.z };
    let inside = |v: &Vec3| {
        if keep_above {
            coord(v) >= value
        } else {
            coord(v) <= value
        }
    };
    let mut out = Vec::with_capacity(poly.len() + 2);
    for i in 0..poly.len() {
        let a = poly[i];
        let b = poly[(i + 1) % poly.len()];
        if inside(&a) {
            out.push(a);
        }
        if inside(&a) != inside(&b) {
            let t = (value - coord(&a)) / (coord(&b) - coord(&a));
            out.push(a.lerp(b, t));
        }
    }
    out
}

#[allow(clippy::too_many_arguments)]
fn rasterise(
    tri: &[Vec3; 3],
    min: Vec3,
    cs: f32,
    ch: f32,
    w: i32,
    d: i32,
    climb: i32,
    cos_slope: f32,
    columns: &mut [Vec<Span>],
) {
    let normal = (tri[1] - tri[0]).cross(tri[2] - tri[0]);
    let len = normal.length();
    if len <= 1e-12 {
        return;
    }
    let walkable = (normal.y / len).abs() >= cos_slope;
    let lo_x = tri.iter().map(|v| v.x).fold(f32::INFINITY, f32::min);
    let hi_x = tri.iter().map(|v| v.x).fold(f32::NEG_INFINITY, f32::max);
    let lo_z = tri.iter().map(|v| v.z).fold(f32::INFINITY, f32::min);
    let hi_z = tri.iter().map(|v| v.z).fold(f32::NEG_INFINITY, f32::max);
    let x0 = (((lo_x - min.x) / cs).floor() as i32).clamp(0, w - 1);
    let x1 = (((hi_x - min.x) / cs).floor() as i32).clamp(0, w - 1);
    let z0 = (((lo_z - min.z) / cs).floor() as i32).clamp(0, d - 1);
    let z1 = (((hi_z - min.z) / cs).floor() as i32).clamp(0, d - 1);
    for z in z0..=z1 {
        let zl = min.z + z as f32 * cs;
        let row = clip(&clip(tri, 2, zl, true), 2, zl + cs, false);
        if row.len() < 3 {
            continue;
        }
        for x in x0..=x1 {
            let xl = min.x + x as f32 * cs;
            let cell = clip(&clip(&row, 0, xl, true), 0, xl + cs, false);
            if cell.len() < 3 {
                continue;
            }
            let ylo = cell.iter().map(|v| v.y).fold(f32::INFINITY, f32::min);
            let yhi = cell.iter().map(|v| v.y).fold(f32::NEG_INFINITY, f32::max);
            let smin = ((ylo - min.y) / ch).floor() as i32;
            let smax = (((yhi - min.y) / ch).ceil() as i32).max(smin + 1);
            add_span(
                &mut columns[(z * w + x) as usize],
                Span {
                    smin,
                    smax,
                    walkable,
                },
                climb,
            );
        }
    }
}

fn add_span(column: &mut Vec<Span>, mut span: Span, climb: i32) {
    let mut i = 0;
    while i < column.len() {
        let s = column[i];
        if s.smin > span.smax || s.smax < span.smin {
            i += 1;
            continue;
        }
        if (s.smax - span.smax).abs() <= climb {
            span.walkable |= s.walkable;
        } else if s.smax > span.smax {
            span.walkable = s.walkable;
        }
        span.smin = span.smin.min(s.smin);
        span.smax = span.smax.max(s.smax);
        column.remove(i);
    }
    let at = column.partition_point(|s| s.smin < span.smin);
    column.insert(at, span);
}

fn filter(columns: &mut [Vec<Span>], climb: i32, height: i32) {
    for column in columns.iter_mut() {
        // A low obstacle on a walkable span, such as a kerb, can be stepped onto.
        let mut prev: Option<Span> = None;
        for span in column.iter_mut() {
            let original = *span;
            if let Some(p) = prev {
                if !span.walkable && p.walkable && (span.smax - p.smax).abs() <= climb {
                    span.walkable = true;
                }
            }
            prev = Some(original);
        }
        // Too little room above.
        for i in 0..column.len() {
            let top = column.get(i + 1).map_or(i32::MAX, |s| s.smin);
            if top.saturating_sub(column[i].smax) < height {
                column[i].walkable = false;
            }
        }
    }
}

fn open_cells(columns: &[Vec<Span>], w: i32, d: i32, min: Vec3, cs: f32, ch: f32) -> Grid {
    let mut grid = Grid {
        w,
        d,
        min,
        cs,
        ch,
        columns: Vec::with_capacity(columns.len()),
        cells: Vec::new(),
    };
    for z in 0..d {
        for x in 0..w {
            let column = &columns[(z * w + x) as usize];
            let start = grid.cells.len() as u32;
            for (i, span) in column.iter().enumerate() {
                if span.walkable {
                    grid.cells.push(Cell {
                        x,
                        z,
                        floor: span.smax,
                        ceil: column.get(i + 1).map_or(i32::MAX, |s| s.smin),
                        nbr: [NONE; 4],
                        alive: true,
                    });
                }
            }
            grid.columns.push((start, grid.cells.len() as u32 - start));
        }
    }
    grid
}

fn link(grid: &mut Grid, climb: i32, height: i32) {
    for c in 0..grid.cells.len() {
        let (x, z, floor, ceil) = {
            let cell = &grid.cells[c];
            (cell.x, cell.z, cell.floor, cell.ceil)
        };
        for (dir, (dx, dz)) in DIRS.iter().enumerate() {
            let (nx, nz) = (x + dx, z + dz);
            if nx < 0 || nz < 0 || nx >= grid.w || nz >= grid.d {
                continue;
            }
            let (start, count) = grid.columns[(nz * grid.w + nx) as usize];
            let mut best = (NONE, i32::MAX);
            for n in start..start + count {
                let other = &grid.cells[n as usize];
                let room = ceil.min(other.ceil).saturating_sub(floor.max(other.floor));
                let dy = (other.floor - floor).abs();
                if room >= height && dy <= climb && dy < best.1 {
                    best = (n, dy);
                }
            }
            grid.cells[c].nbr[dir] = best.0;
        }
    }
}

/// Removes cells closer than `radius` cells to a wall or ledge (2-3 chamfer distance).
fn erode(grid: &mut Grid, radius: i32) {
    if radius <= 0 {
        return;
    }
    let n = grid.cells.len();
    let mut dist: Vec<i32> = (0..n)
        .map(|c| {
            if grid.cells[c].nbr.contains(&NONE) {
                0
            } else {
                i32::MAX / 2
            }
        })
        .collect();
    let relax = |dist: &mut Vec<i32>, c: usize, a: u32, b_dir: usize, cells: &[Cell]| {
        if a == NONE {
            return;
        }
        dist[c] = dist[c].min(dist[a as usize] + 2);
        let b = cells[a as usize].nbr[b_dir];
        if b != NONE {
            dist[c] = dist[c].min(dist[b as usize] + 3);
        }
    };
    // Forward pass: -x then -z, and -z then +x.
    for c in 0..n {
        let nbr = grid.cells[c].nbr;
        relax(&mut dist, c, nbr[0], 3, &grid.cells);
        relax(&mut dist, c, nbr[3], 2, &grid.cells);
    }
    // Backward pass: +x then +z, and +z then -x.
    for c in (0..n).rev() {
        let nbr = grid.cells[c].nbr;
        relax(&mut dist, c, nbr[2], 1, &grid.cells);
        relax(&mut dist, c, nbr[1], 0, &grid.cells);
    }
    for (cell, d) in grid.cells.iter_mut().zip(dist) {
        if d < radius * 2 {
            cell.alive = false;
        }
    }
}

struct Rect {
    x0: i32,
    z0: i32,
    rows: Vec<Vec<u32>>,
}

impl Rect {
    fn nx(&self) -> usize {
        self.rows[0].len()
    }

    /// Floor height in voxels at continuous cell-centre coordinates.
    fn height(&self, grid: &Grid, gx: f32, gz: f32) -> f32 {
        let nx = self.nx();
        let nz = self.rows.len();
        let f = |c: u32| grid.cells[c as usize].floor as f32;
        let (h00, h10) = (f(self.rows[0][0]), f(self.rows[0][nx - 1]));
        let (h01, h11) = (f(self.rows[nz - 1][0]), f(self.rows[nz - 1][nx - 1]));
        let u = if nx > 1 {
            (gx - self.x0 as f32) / (nx - 1) as f32
        } else {
            0.0
        };
        let v = if nz > 1 {
            (gz - self.z0 as f32) / (nz - 1) as f32
        } else {
            0.0
        };
        let a = h00 + (h10 - h00) * u;
        let b = h01 + (h11 - h01) * u;
        a + (b - a) * v
    }

    fn fits(&self, grid: &Grid) -> bool {
        for (j, row) in self.rows.iter().enumerate() {
            for (i, &c) in row.iter().enumerate() {
                let h = self.height(
                    grid,
                    (self.x0 + i as i32) as f32,
                    (self.z0 + j as i32) as f32,
                );
                if (grid.cells[c as usize].floor as f32 - h).abs() > 1.5 {
                    return false;
                }
            }
        }
        true
    }
}

fn merge(grid: &Grid, config: &NavBuildConfig) -> Vec<Rect> {
    let max = match config.mode {
        PolyMode::Merge => config.max_poly_cells.max(1) as usize,
        PolyMode::Cells => 1,
    };
    let mut owner = vec![NONE; grid.cells.len()];
    let mut rects: Vec<Rect> = Vec::new();
    for c in 0..grid.cells.len() as u32 {
        let cell = &grid.cells[c as usize];
        if !cell.alive || owner[c as usize] != NONE {
            continue;
        }
        let mut rect = Rect {
            x0: cell.x,
            z0: cell.z,
            rows: vec![vec![c]],
        };
        // Grow along +x.
        while rect.rows[0].len() < max {
            let last = *rect.rows[0].last().unwrap_or(&c);
            let next = grid.nbr(last, 2);
            if next == NONE || owner[next as usize] != NONE {
                break;
            }
            rect.rows[0].push(next);
            if !rect.fits(grid) {
                rect.rows[0].pop();
                break;
            }
        }
        // Grow along +z, a whole row at a time.
        while rect.rows.len() < max {
            let prev = &rect.rows[rect.rows.len() - 1];
            let mut row = Vec::with_capacity(prev.len());
            for (i, &p) in prev.iter().enumerate() {
                let up = grid.nbr(p, 1);
                if up == NONE || owner[up as usize] != NONE {
                    break;
                }
                if i > 0 && grid.nbr(row[i - 1], 2) != up {
                    break;
                }
                row.push(up);
            }
            if row.len() != prev.len() {
                break;
            }
            rect.rows.push(row);
            if !rect.fits(grid) {
                rect.rows.pop();
                break;
            }
        }
        let index = rects.len() as u32;
        for &cell in rect.rows.iter().flatten() {
            owner[cell as usize] = index;
        }
        rects.push(rect);
    }
    rects
}

fn build_tile(
    grid: &Grid,
    rects: &[Rect],
    origin: WorldPos,
    key: NavTileKey,
    profile: &AgentProfile,
) -> Result<NavTile, NavError> {
    if rects.len() > usize::from(u16::MAX) {
        return Err(NavError::TooLarge(format!(
            "{} polygons in one tile; the limit is {}",
            rects.len(),
            u16::MAX
        )));
    }
    let mut owner = vec![NONE; grid.cells.len()];
    for (r, rect) in rects.iter().enumerate() {
        for &c in rect.rows.iter().flatten() {
            owner[c as usize] = r as u32;
        }
    }
    let world = |rect: &Rect, gx: f32, gz: f32| {
        Vec3::new(
            grid.min.x + (gx + 0.5) * grid.cs,
            grid.min.y + rect.height(grid, gx, gz) * grid.ch,
            grid.min.z + (gz + 0.5) * grid.cs,
        )
    };
    let mut tile = NavTile::empty(key, origin, profile);
    for (r, rect) in rects.iter().enumerate() {
        let nx = rect.nx() as i32;
        let nz = rect.rows.len() as i32;
        let (gx0, gz0) = (rect.x0 as f32 - 0.5, rect.z0 as f32 - 0.5);
        let (gx1, gz1) = ((rect.x0 + nx) as f32 - 0.5, (rect.z0 + nz) as f32 - 0.5);
        let first_vert = tile.verts.len() as u32;
        for (gx, gz) in [(gx0, gz0), (gx0, gz1), (gx1, gz1), (gx1, gz0)] {
            let v = world(rect, gx, gz);
            tile.verts.push([v.x, v.y, v.z]);
        }
        let first_link = tile.links.len() as u32;
        // Each side: the boundary cells, the outward direction, and how a cell maps to a
        // position along the side.
        let sides: [(Vec<u32>, usize); 4] = [
            (rect.rows.iter().map(|row| row[0]).collect(), 0),
            (rect.rows[rect.rows.len() - 1].clone(), 1),
            (rect.rows.iter().map(|row| row[row.len() - 1]).collect(), 2),
            (rect.rows[0].clone(), 3),
        ];
        for (cells, dir) in sides {
            let mut i = 0;
            while i < cells.len() {
                let n = grid.nbr(cells[i], dir);
                let other = if n == NONE { NONE } else { owner[n as usize] };
                let mut j = i;
                while j + 1 < cells.len() {
                    let m = grid.nbr(cells[j + 1], dir);
                    let o = if m == NONE { NONE } else { owner[m as usize] };
                    if o != other {
                        break;
                    }
                    j += 1;
                }
                if other != NONE && other != r as u32 {
                    let o = &rects[other as usize];
                    let (ia, ib) = (i as f32 - 0.5, j as f32 + 0.5);
                    let (pa, pb) = match dir {
                        0 => ((gx0, rect.z0 as f32 + ia), (gx0, rect.z0 as f32 + ib)),
                        2 => ((gx1, rect.z0 as f32 + ia), (gx1, rect.z0 as f32 + ib)),
                        1 => ((rect.x0 as f32 + ia, gz1), (rect.x0 as f32 + ib, gz1)),
                        _ => ((rect.x0 as f32 + ia, gz0), (rect.x0 as f32 + ib, gz0)),
                    };
                    let point = |(gx, gz): (f32, f32)| {
                        let a = world(rect, gx, gz);
                        let b = world(o, gx, gz);
                        [a.x, (a.y + b.y) * 0.5, a.z]
                    };
                    tile.links.push(NavPortal {
                        to: other as u16,
                        a: point(pa),
                        b: point(pb),
                    });
                }
                i = j + 1;
            }
        }
        tile.polys.push(NavPoly {
            first_vert,
            vert_count: 4,
            area: AreaId::WALKABLE,
            first_link,
            link_count: (tile.links.len() as u32 - first_link) as u16,
        });
    }
    tile.finish();
    Ok(tile)
}
