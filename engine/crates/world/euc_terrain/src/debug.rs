//! Debug views (TERR-12): what the resident terrain holds, as numbers on a grid of points
//! ([`Terrain::debug_grid`]) and as lines ([`draw_tiles`]), for tools, the studio's overlays
//! and tests. The level view of the drawn terrain is the render feature's; these read only
//! the cooked tiles and foliage, so a server or a headless session has them too.

use euc_diagnostics::DebugDraw;
use euc_math::{DVec3, WorldPos};
use euc_world::CellId;

use crate::{FoliageInstances, RoadCellData, SamplePrecision, Terrain, TerrainLayerId};

/// Most points a debug grid may have.
pub const MAX_DEBUG_GRID_POINTS: usize = 65_536;

/// What a debug grid shows at each point.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum TerrainDebugView {
    /// The ground's height in metres.
    Height,
    /// The slope of the triangle under the point, in degrees from flat.
    Slope,
    /// The id of the quad's dominant layer.
    Layer,
    /// One layer's weight at the nearest sample, 0 to 1 (0 where the tile lacks it).
    Weight(TerrainLayerId),
    /// The surface type of the quad's dominant layer (`Terrain::surface_at`).
    Surface,
    /// 1 where the quad is cut out, 0 where it is not.
    Holes,
    /// Persistent foliage instances per square metre in each grid square, of one type or of
    /// every type. Read from the [`FoliageInstances`] given.
    Density(Option<u16>),
}

/// A grid of points on the ground: `columns` along world X and `rows` along world Z,
/// `spacing_m` apart, the first square's near corner at `min`. A point is a square's centre.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct DebugGrid {
    pub min: [f64; 2],
    pub spacing_m: f64,
    pub columns: u32,
    pub rows: u32,
}

impl DebugGrid {
    /// A grid over the rectangle `min..max` with squares of `spacing_m`, or `None` when the
    /// corners or spacing are not finite, the spacing is not above 0, `min` is past `max`, or
    /// the grid would have more than [`MAX_DEBUG_GRID_POINTS`] points.
    pub fn over(min: [f64; 2], max: [f64; 2], spacing_m: f64) -> Option<DebugGrid> {
        let finite = min.iter().chain(&max).all(|v| v.is_finite()) && spacing_m.is_finite();
        if !finite || spacing_m <= 0.0 || min[0] > max[0] || min[1] > max[1] {
            return None;
        }
        let count = |a: f64, b: f64| ((b - a) / spacing_m).ceil().max(1.0);
        let (columns, rows) = (count(min[0], max[0]), count(min[1], max[1]));
        if columns * rows > MAX_DEBUG_GRID_POINTS as f64 {
            return None;
        }
        Some(DebugGrid {
            min,
            spacing_m,
            columns: columns as u32,
            rows: rows as u32,
        })
    }

    pub fn len(&self) -> usize {
        self.columns as usize * self.rows as usize
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// The world X and Z of point `(column, row)`.
    pub fn point(&self, column: u32, row: u32) -> [f64; 2] {
        [
            self.min[0] + (f64::from(column) + 0.5) * self.spacing_m,
            self.min[1] + (f64::from(row) + 0.5) * self.spacing_m,
        ]
    }
}

impl Terrain {
    /// Writes `view` at every point of `grid` into `out` (cleared first), row by row along Z.
    /// NaN where no leaf tile is resident (or, for `Layer` and `Surface`, where the quad has
    /// none). `Density` reads `foliage` and is 0 without it.
    pub fn debug_grid(
        &self,
        view: TerrainDebugView,
        grid: &DebugGrid,
        foliage: Option<&FoliageInstances>,
        out: &mut Vec<f32>,
    ) {
        out.clear();
        if let TerrainDebugView::Density(type_index) = view {
            self.density(grid, foliage, type_index, out);
            return;
        }
        out.reserve(grid.len());
        for row in 0..grid.rows {
            for column in 0..grid.columns {
                let [x, z] = grid.point(column, row);
                let pos = WorldPos(DVec3::new(x, 0.0, z));
                let sample = self.sample(pos);
                let value = if sample.precision != SamplePrecision::Tile {
                    f32::NAN
                } else {
                    match view {
                        TerrainDebugView::Height => sample.height_m as f32,
                        TerrainDebugView::Slope => {
                            sample.normal.y.clamp(-1.0, 1.0).acos().to_degrees()
                        }
                        TerrainDebugView::Layer => {
                            sample.layer.map_or(f32::NAN, |l| f32::from(l.0))
                        }
                        TerrainDebugView::Weight(layer) => self.weight_at(pos, layer),
                        TerrainDebugView::Surface => {
                            self.surface_at(pos).map_or(f32::NAN, f32::from)
                        }
                        TerrainDebugView::Holes => f32::from(u8::from(sample.hole)),
                        TerrainDebugView::Density(_) => 0.0,
                    }
                };
                out.push(value);
            }
        }
    }

    /// One layer's weight at the sample nearest `pos`, 0 to 1.
    fn weight_at(&self, pos: WorldPos, layer: TerrainLayerId) -> f32 {
        let cell = CellId::from_world(pos, 0, self.grid());
        let Some(tile) = self.tile(cell) else {
            return f32::NAN;
        };
        let Some(slot) = tile.layer_ids().iter().position(|id| *id == layer) else {
            return 0.0;
        };
        let min = cell.bounds(self.grid()).min.0;
        let step = f64::from(tile.spacing_m());
        let last = f64::from(tile.resolution() - 1);
        let i = ((pos.0.x - min.x) / step).round().clamp(0.0, last) as usize;
        let j = ((pos.0.z - min.z) / step).round().clamp(0.0, last) as usize;
        let n = usize::from(tile.resolution());
        f32::from(tile.weights(slot / 4)[j * n + i][slot % 4]) / 255.0
    }

    fn density(
        &self,
        grid: &DebugGrid,
        foliage: Option<&FoliageInstances>,
        type_index: Option<u16>,
        out: &mut Vec<f32>,
    ) {
        out.resize(grid.len(), 0.0);
        let Some(foliage) = foliage else {
            return;
        };
        let max = [
            grid.min[0] + f64::from(grid.columns) * grid.spacing_m,
            grid.min[1] + f64::from(grid.rows) * grid.spacing_m,
        ];
        let area = (grid.spacing_m * grid.spacing_m) as f32;
        for cell in foliage.cells() {
            let b = cell.bounds(self.grid());
            if b.max.0.x < grid.min[0]
                || b.min.0.x > max[0]
                || b.max.0.z < grid.min[1]
                || b.min.0.z > max[1]
            {
                continue;
            }
            let origin = RoadCellData::origin(cell, self.grid()).0;
            for instance in foliage.cell(cell) {
                if type_index.is_some_and(|t| t != instance.type_index) {
                    continue;
                }
                let x = origin.x + f64::from(instance.offset[0]);
                let z = origin.z + f64::from(instance.offset[2]);
                let column = ((x - grid.min[0]) / grid.spacing_m).floor();
                let row = ((z - grid.min[1]) / grid.spacing_m).floor();
                if column < 0.0
                    || row < 0.0
                    || column >= f64::from(grid.columns)
                    || row >= f64::from(grid.rows)
                {
                    continue;
                }
                out[row as usize * grid.columns as usize + column as usize] += 1.0 / area;
            }
        }
    }
}

/// Draws the resident leaf tiles that touch the rectangle `min..max` on the ground: each
/// tile's outline along its surface (a point every 8 samples), and with `holes` a cross over
/// every cut-out quad. In metres from `origin`. Returns the lines drawn.
pub fn draw_tiles(
    terrain: &Terrain,
    min: [f64; 2],
    max: [f64; 2],
    holes: bool,
    origin: WorldPos,
    draw: &mut DebugDraw,
) -> usize {
    let before = draw.lines().len();
    let grid = *terrain.grid();
    let mut cells = terrain.resident_cells();
    cells.sort();
    for cell in cells {
        let b = cell.bounds(&grid);
        if b.max.0.x < min[0] || b.min.0.x > max[0] || b.max.0.z < min[1] || b.min.0.z > max[1] {
            continue;
        }
        let Some(tile) = terrain.tile(cell) else {
            continue;
        };
        let (x0, z0) = (b.min.0.x, b.min.0.z);
        let step = f64::from(tile.spacing_m());
        let last = tile.resolution() - 1;
        let at = |i: u16, j: u16| {
            let h = tile.height(i, j).unwrap_or(0.0);
            WorldPos(DVec3::new(
                x0 + f64::from(i) * step,
                h,
                z0 + f64::from(j) * step,
            ))
            .relative_to(origin)
        };
        let stride = 8.min(last);
        let mut edge = |from: (u16, u16), to: (u16, u16)| {
            let mut k = 0;
            while k < last {
                let next = (k + stride).min(last);
                let p = |t: u16| {
                    (
                        from.0 + (to.0 - from.0) / last * t,
                        from.1 + (to.1 - from.1) / last * t,
                    )
                };
                let (a, b) = (p(k), p(next));
                draw.line(at(a.0, a.1), at(b.0, b.1));
                k = next;
            }
        };
        edge((0, 0), (last, 0));
        edge((0, last), (last, last));
        edge((0, 0), (0, last));
        edge((last, 0), (last, last));
        if holes {
            for qz in 0..last {
                for qx in 0..last {
                    if tile.is_hole(qx, qz) {
                        draw.line(at(qx, qz), at(qx + 1, qz + 1));
                        draw.line(at(qx + 1, qz), at(qx, qz + 1));
                    }
                }
            }
        }
    }
    draw.lines().len() - before
}
