//! Voxelising: rasterise triangles into a span heightfield, filter spans by step and
//! clearance, build the compact open heightfield, erode it by the agent radius and mark areas.

use euc_math::{det, Vec3};

use crate::{AreaVolume, Obstacle};

pub(crate) const NONE: u32 = u32::MAX;
/// Area code of a cell that is not walkable.
pub(crate) const NULL_AREA: u8 = u8::MAX;
/// Neighbour directions: -x, +z, +x, -z.
pub(crate) const DIRS: [(i32, i32); 4] = [(-1, 0), (0, 1), (1, 0), (0, -1)];

#[derive(Clone, Copy, Debug)]
pub(crate) struct Span {
    pub smin: i32,
    pub smax: i32,
    /// Area of the top surface, or `NULL_AREA` when it is not walkable.
    pub area: u8,
    /// A downward-facing face lies at the top: the space above is inside a solid, such as
    /// the floor under a box standing on it.
    pub solid_above: bool,
}

/// Grid placement shared by the heightfield stages.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct GridSpec {
    /// Columns along x and z, border included.
    pub w: i32,
    pub d: i32,
    /// Grid origin in level-local metres.
    pub min: Vec3,
    pub cs: f32,
    pub ch: f32,
    /// Border cells on each side of the tile proper.
    pub border: i32,
    /// Cells across the tile proper.
    pub inner: i32,
}

impl GridSpec {
    pub fn interior(&self, x: i32, z: i32) -> bool {
        x >= self.border
            && z >= self.border
            && x < self.border + self.inner
            && z < self.border + self.inner
    }
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Cell {
    pub x: i32,
    pub z: i32,
    pub floor: i32,
    pub ceil: i32,
    pub nbr: [u32; 4],
    pub area: u8,
}

/// The compact open heightfield: walkable cells with links to the cells beside them. This is
/// what the tile cache keeps, so carving obstacles skips voxelising.
#[derive(Clone, Debug)]
pub(crate) struct Compact {
    pub spec: GridSpec,
    pub climb: i32,
    /// Start index and count of each column's cells.
    pub columns: Vec<(u32, u32)>,
    pub cells: Vec<Cell>,
    /// Solid spans per column, kept for link clearance checks.
    pub solids: std::sync::Arc<Vec<Vec<(i32, i32)>>>,
}

impl Compact {
    /// Whether anything in the tile proper is walkable.
    pub fn any_interior(&self) -> bool {
        (self.cells.iter()).any(|c| c.area != NULL_AREA && self.spec.interior(c.x, c.z))
    }

    pub fn alive(&self, c: u32) -> bool {
        self.cells[c as usize].area != NULL_AREA
    }

    /// The live neighbour in `dir` with the same area, or `NONE`.
    pub fn nbr_same(&self, c: u32, dir: usize) -> u32 {
        let cell = &self.cells[c as usize];
        let n = cell.nbr[dir];
        if n != NONE && self.cells[n as usize].area == cell.area && cell.area != NULL_AREA {
            n
        } else {
            NONE
        }
    }

    /// The linked neighbour in `dir`, live or not.
    pub fn nbr_any(&self, c: u32, dir: usize) -> u32 {
        self.cells[c as usize].nbr[dir]
    }

    /// Cells in the column at `(x, z)`.
    pub fn column(&self, x: i32, z: i32) -> std::ops::Range<u32> {
        if x < 0 || z < 0 || x >= self.spec.w || z >= self.spec.d {
            return 0..0;
        }
        let (s, n) = self.columns[(z * self.spec.w + x) as usize];
        s..s + n
    }

    /// The floor height in voxels at local column `(x, z)` nearest `near` (voxels), within
    /// `reach` voxels, from any walkable cell, eroded or not.
    pub fn floor_near(&self, x: i32, z: i32, near: f32, reach: f32) -> Option<i32> {
        let mut best: Option<(f32, i32)> = None;
        for c in self.column(x, z) {
            let f = self.cells[c as usize].floor;
            let d = (f as f32 - near).abs();
            if d <= reach && best.is_none_or(|b| d < b.0) {
                best = Some((d, f));
            }
        }
        best.map(|b| b.1)
    }
}

/// A small polygon on the stack: a triangle clipped by four planes has at most seven corners.
#[derive(Clone, Copy)]
struct Clipped {
    v: [Vec3; 10],
    n: usize,
}

impl Clipped {
    fn of(tri: &[Vec3; 3]) -> Self {
        let mut v = [Vec3::ZERO; 10];
        v[..3].copy_from_slice(tri);
        Self { v, n: 3 }
    }

    fn pts(&self) -> &[Vec3] {
        &self.v[..self.n]
    }

    fn clip(&self, axis: usize, value: f32, keep_above: bool) -> Self {
        let coord = |v: &Vec3| if axis == 0 { v.x } else { v.z };
        let inside = |v: &Vec3| {
            if keep_above {
                coord(v) >= value
            } else {
                coord(v) <= value
            }
        };
        let mut out = Self {
            v: [Vec3::ZERO; 10],
            n: 0,
        };
        let poly = self.pts();
        for i in 0..poly.len() {
            let a = poly[i];
            let b = poly[(i + 1) % poly.len()];
            if inside(&a) && out.n < out.v.len() {
                out.v[out.n] = a;
                out.n += 1;
            }
            if inside(&a) != inside(&b) && out.n < out.v.len() {
                let t = (value - coord(&a)) / (coord(&b) - coord(&a));
                out.v[out.n] = a.lerp(b, t);
                out.n += 1;
            }
        }
        out
    }
}
/// Rasterises one triangle into `columns`. `area` is the triangle's area when walkable.
pub(crate) fn rasterise(
    tri: &[Vec3; 3],
    area: u8,
    spec: &GridSpec,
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
    let flat = (normal.y / len).abs() > 0.05;
    let down = normal.y / len < -0.05;
    let area = if walkable { area } else { NULL_AREA };
    let (min, cs, ch, w, d) = (spec.min, spec.cs, spec.ch, spec.w, spec.d);
    let lo_x = tri.iter().map(|v| v.x).fold(f32::INFINITY, f32::min);
    let hi_x = tri.iter().map(|v| v.x).fold(f32::NEG_INFINITY, f32::max);
    let lo_z = tri.iter().map(|v| v.z).fold(f32::INFINITY, f32::min);
    let hi_z = tri.iter().map(|v| v.z).fold(f32::NEG_INFINITY, f32::max);
    if hi_x < min.x || hi_z < min.z || lo_x > min.x + w as f32 * cs || lo_z > min.z + d as f32 * cs
    {
        return;
    }
    let x0 = (((lo_x - min.x) / cs).floor() as i32).clamp(0, w - 1);
    let x1 = (((hi_x - min.x) / cs).floor() as i32).clamp(0, w - 1);
    let z0 = (((lo_z - min.z) / cs).floor() as i32).clamp(0, d - 1);
    let z1 = (((hi_z - min.z) / cs).floor() as i32).clamp(0, d - 1);
    for z in z0..=z1 {
        let zl = min.z + z as f32 * cs;
        let row = Clipped::of(tri).clip(2, zl, true).clip(2, zl + cs, false);
        if row.n < 3 {
            continue;
        }
        for x in x0..=x1 {
            let xl = min.x + x as f32 * cs;
            let clipped = row.clip(0, xl, true).clip(0, xl + cs, false);
            let cell = clipped.pts();
            if cell.len() < 3 {
                continue;
            }
            if flat {
                // A sliver where a floor's edge lies on a cell boundary covers nothing.
                let span = |f: fn(&Vec3) -> f32| {
                    let lo = cell.iter().map(f).fold(f32::INFINITY, f32::min);
                    let hi = cell.iter().map(f).fold(f32::NEG_INFINITY, f32::max);
                    hi - lo
                };
                if span(|v| v.x) < 1e-4 || span(|v| v.z) < 1e-4 {
                    continue;
                }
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
                    area,
                    solid_above: down,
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
        span.solid_above = match s.smax.cmp(&span.smax) {
            std::cmp::Ordering::Greater => s.solid_above,
            std::cmp::Ordering::Less => span.solid_above,
            std::cmp::Ordering::Equal => s.solid_above || span.solid_above,
        };
        if (s.smax - span.smax).abs() <= climb {
            // Same top within a step: walkable wins, then the higher area id.
            if span.area == NULL_AREA || (s.area != NULL_AREA && s.area > span.area) {
                span.area = s.area;
            }
        } else if s.smax > span.smax {
            span.area = s.area;
        }
        span.smin = span.smin.min(s.smin);
        span.smax = span.smax.max(s.smax);
        column.remove(i);
    }
    let at = column.partition_point(|s| s.smin < span.smin);
    column.insert(at, span);
}

pub(crate) fn filter(columns: &mut [Vec<Span>], climb: i32, height: i32) {
    for column in columns.iter_mut() {
        for span in column.iter_mut() {
            if span.solid_above {
                span.area = NULL_AREA;
            }
        }
        // A low obstacle on a walkable span, such as a kerb, can be stepped onto.
        let mut prev: Option<Span> = None;
        for span in column.iter_mut() {
            let original = *span;
            if let Some(p) = prev
                && span.area == NULL_AREA
                && p.area != NULL_AREA
                && (span.smax - p.smax).abs() <= climb
            {
                span.area = p.area;
            }
            prev = Some(original);
        }
        // Too little room above.
        for i in 0..column.len() {
            let top = column.get(i + 1).map_or(i32::MAX, |s| s.smin);
            if top.saturating_sub(column[i].smax) < height {
                column[i].area = NULL_AREA;
            }
        }
    }
}

pub(crate) fn compact(columns: &[Vec<Span>], spec: GridSpec, climb: i32, height: i32) -> Compact {
    let mut out = Compact {
        spec,
        climb,
        columns: Vec::with_capacity(columns.len()),
        cells: Vec::new(),
        solids: std::sync::Arc::new(
            columns
                .iter()
                .map(|c| c.iter().map(|s| (s.smin, s.smax)).collect())
                .collect(),
        ),
    };
    for z in 0..spec.d {
        for x in 0..spec.w {
            let column = &columns[(z * spec.w + x) as usize];
            let start = out.cells.len() as u32;
            for (i, span) in column.iter().enumerate() {
                if span.area != NULL_AREA {
                    out.cells.push(Cell {
                        x,
                        z,
                        floor: span.smax,
                        ceil: column.get(i + 1).map_or(i32::MAX, |s| s.smin),
                        nbr: [NONE; 4],
                        area: span.area,
                    });
                }
            }
            out.columns.push((start, out.cells.len() as u32 - start));
        }
    }
    for c in 0..out.cells.len() {
        let (x, z, floor, ceil) = {
            let cell = &out.cells[c];
            (cell.x, cell.z, cell.floor, cell.ceil)
        };
        for (dir, (dx, dz)) in DIRS.iter().enumerate() {
            let mut best = (NONE, i32::MAX);
            for n in out.column(x + dx, z + dz) {
                let other = &out.cells[n as usize];
                let room = ceil.min(other.ceil).saturating_sub(floor.max(other.floor));
                let dy = (other.floor - floor).abs();
                if room >= height && dy <= climb && dy < best.1 {
                    best = (n, dy);
                }
            }
            out.cells[c].nbr[dir] = best.0;
        }
    }
    out
}

/// Kills cells closer than `radius` cells to a wall or ledge (2-3 chamfer distance).
pub(crate) fn erode(grid: &mut Compact, radius: i32) {
    if radius <= 0 {
        return;
    }
    let n = grid.cells.len();
    let mut dist: Vec<i32> = (0..n)
        .map(|c| {
            let cell = &grid.cells[c];
            let edge = cell
                .nbr
                .iter()
                .any(|&k| k == NONE || grid.cells[k as usize].area == NULL_AREA);
            if cell.area == NULL_AREA || edge {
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
    for c in 0..n {
        let nbr = grid.cells[c].nbr;
        relax(&mut dist, c, nbr[0], 3, &grid.cells);
        relax(&mut dist, c, nbr[3], 2, &grid.cells);
    }
    for c in (0..n).rev() {
        let nbr = grid.cells[c].nbr;
        relax(&mut dist, c, nbr[2], 1, &grid.cells);
        relax(&mut dist, c, nbr[1], 0, &grid.cells);
    }
    for (cell, d) in grid.cells.iter_mut().zip(dist) {
        if d < radius * 2 {
            cell.area = NULL_AREA;
        }
    }
}

/// Marks the cells whose floor centre lies in a volume with its area.
pub(crate) fn mark_volumes(grid: &mut Compact, volumes: &[AreaVolume]) {
    let s = grid.spec;
    for v in volumes {
        for cell in grid.cells.iter_mut() {
            if cell.area == NULL_AREA {
                continue;
            }
            let x = s.min.x + (cell.x as f32 + 0.5) * s.cs;
            let z = s.min.z + (cell.z as f32 + 0.5) * s.cs;
            let y = s.min.y + cell.floor as f32 * s.ch;
            if x >= v.min.x
                && x <= v.max.x
                && z >= v.min.z
                && z <= v.max.z
                && y >= v.min.y
                && y <= v.max.y
            {
                cell.area = v.area.0;
            }
        }
    }
}

/// Whether an obstacle, grown by `radius`, covers the ground at `(x, z)`. Its sines are taken once.
fn covers(obstacle: &Obstacle, radius: f32) -> impl Fn(f32, f32) -> bool {
    let obstacle = *obstacle;
    let (sin, cos) = match obstacle {
        Obstacle::Turned { yaw_rad, .. } => (det::sin(yaw_rad), det::cos(yaw_rad)),
        _ => (0.0, 1.0),
    };
    move |x, z| match obstacle {
        Obstacle::Cylinder {
            center, radius: r, ..
        } => {
            let (dx, dz) = (x - center.x, z - center.z);
            let d = (dx * dx + dz * dz).sqrt();
            d <= r + radius
        }
        Obstacle::Box { min, max } => {
            x >= min.x - radius && x <= max.x + radius && z >= min.z - radius && z <= max.z + radius
        }
        Obstacle::Turned {
            center,
            half_x,
            half_z,
            ..
        } => {
            // In the box's own axes, how far outside it.
            let (dx, dz) = (x - center.x, z - center.z);
            let across = ((dx * cos - dz * sin).abs() - half_x).max(0.0);
            let along = ((dx * sin + dz * cos).abs() - half_z).max(0.0);
            (across * across + along * along).sqrt() <= radius
        }
    }
}

/// Every column of `spec` that an obstacle grown by `radius` can cover, and one more all round.
fn columns_over(
    spec: &GridSpec,
    obstacle: &Obstacle,
    radius: f32,
) -> impl Iterator<Item = (i32, i32)> {
    let (lo, hi) = obstacle.extent();
    let from = |v: f32, min: f32| {
        (((v - radius - min) / spec.cs).floor() as i32)
            .saturating_sub(1)
            .max(0)
    };
    let to = |v: f32, min: f32, n: i32| {
        (((v + radius - min) / spec.cs).floor() as i32)
            .saturating_add(1)
            .min(n - 1)
    };
    let xs = from(lo.0, spec.min.x)..=to(hi.0, spec.min.x, spec.w);
    let zs = from(lo.1, spec.min.z)..=to(hi.1, spec.min.z, spec.d);
    zs.flat_map(move |z| xs.clone().map(move |x| (x, z)))
}

/// Kills the cells an obstacle covers, grown by `radius` metres so agents keep clear.
pub(crate) fn carve(grid: &mut Compact, obstacle: &Obstacle, radius: f32, height: f32) {
    let s = grid.spec;
    let covers = covers(obstacle, radius);
    let (base, top) = obstacle.upright();
    for (cx, cz) in columns_over(&s, obstacle, radius) {
        let column = grid.column(cx, cz);
        if column.is_empty() {
            continue;
        }
        let x = s.min.x + (cx as f32 + 0.5) * s.cs;
        let z = s.min.z + (cz as f32 + 0.5) * s.cs;
        if !covers(x, z) {
            continue;
        }
        for cell in &mut grid.cells[column.start as usize..column.end as usize] {
            let y = s.min.y + cell.floor as f32 * s.ch;
            if y + height >= base && y <= top {
                cell.area = NULL_AREA;
            }
        }
    }
}

/// Makes the columns an obstacle touches solid from its base up, so that no automatic link goes
/// through or over it: as far as what is over it, a deck or the next storey, or else without an end.
pub(crate) fn wall_off(grid: &mut Compact, obstacle: &Obstacle) {
    let s = grid.spec;
    // Half a column's diagonal: a thin post stands in one column at least.
    let touches = covers(obstacle, s.cs * 0.71);
    let (base, top) = obstacle.upright();
    let row = |y: f32| ((y - s.min.y) / s.ch).floor() as i32;
    let (base, top) = (row(base), row(top));
    let mut columns = columns_over(&s, obstacle, s.cs).peekable();
    if columns.peek().is_none() {
        return;
    }
    let solids = std::sync::Arc::make_mut(&mut grid.solids);
    for (cx, cz) in columns {
        let x = s.min.x + (cx as f32 + 0.5) * s.cs;
        let z = s.min.z + (cz as f32 + 0.5) * s.cs;
        if touches(x, z) {
            let column = &mut solids[(cz * s.w + cx) as usize];
            let over = column.iter().map(|(lo, _)| *lo).filter(|lo| *lo >= top);
            let end = over.min().unwrap_or(i32::MAX);
            column.push((base, end));
        }
    }
}

#[cfg(test)]
mod tests {
    use euc_math::{Rng, StreamId};

    use super::*;

    /// `carve` over every cell, as it was before it walked only the columns near the obstacle.
    fn carve_all(grid: &mut Compact, obstacle: &Obstacle, radius: f32, height: f32) {
        let s = grid.spec;
        let covers = covers(obstacle, radius);
        let (base, top) = obstacle.upright();
        for cell in &mut grid.cells {
            let x = s.min.x + (cell.x as f32 + 0.5) * s.cs;
            let z = s.min.z + (cell.z as f32 + 0.5) * s.cs;
            let y = s.min.y + cell.floor as f32 * s.ch;
            if covers(x, z) && y + height >= base && y <= top {
                cell.area = NULL_AREA;
            }
        }
    }

    #[test]
    fn carve_by_columns_is_carve_by_cells() {
        // Two storeys of 40 by 30 columns, one of them with a hole in it.
        let spec = GridSpec {
            w: 40,
            d: 30,
            min: Vec3::new(-3.1, -1.0, 7.7),
            cs: 0.15,
            ch: 0.1,
            border: 4,
            inner: 22,
        };
        let (mut columns, mut cells) = (Vec::new(), Vec::new());
        for z in 0..spec.d {
            for x in 0..spec.w {
                let start = cells.len() as u32;
                for floor in [10, 45] {
                    if floor == 45 && (10..14).contains(&x) {
                        continue;
                    }
                    cells.push(Cell {
                        x,
                        z,
                        floor,
                        ceil: floor + 30,
                        nbr: [u32::MAX; 4],
                        area: 1,
                    });
                }
                columns.push((start, cells.len() as u32 - start));
            }
        }
        let grid = Compact {
            spec,
            climb: 4,
            columns,
            cells,
            solids: std::sync::Arc::new(vec![Vec::new(); (spec.w * spec.d) as usize]),
        };
        let areas = |grid: &Compact| grid.cells.iter().map(|c| c.area).collect::<Vec<_>>();
        let mut rng = Rng::stream(45, StreamId::from_name("carve"));
        let mut some = 0;
        for n in 0..500 {
            // Up to 1.5 m past the grid on every side.
            let center = Vec3::new(
                spec.min.x - 1.5 + rng.f32() * 9.0,
                rng.f32() * 5.0 - 2.0,
                spec.min.z - 1.5 + rng.f32() * 7.5,
            );
            let (a, b, height) = (rng.f32() * 1.5, rng.f32() * 1.5, rng.f32() * 3.0);
            let obstacle = match n % 3 {
                0 => Obstacle::Cylinder {
                    center,
                    radius: a,
                    height,
                },
                1 => Obstacle::Box {
                    min: center,
                    max: center + Vec3::new(a, height, b),
                },
                _ => Obstacle::Turned {
                    center,
                    half_x: a,
                    half_z: b,
                    yaw_rad: rng.f32() * 7.0 - 3.5,
                    height,
                },
            };
            let radius = rng.f32() * 0.6;
            let (mut one, mut other) = (grid.clone(), grid.clone());
            carve(&mut one, &obstacle, radius, 1.8);
            carve_all(&mut other, &obstacle, radius, 1.8);
            assert!(areas(&one) == areas(&other), "{n}: {obstacle:?}, {radius}");
            some += u32::from(areas(&one) != areas(&grid));
        }
        assert!(some > 200, "{some}");
    }
}
