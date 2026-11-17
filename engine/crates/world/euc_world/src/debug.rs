//! Debug views of the partition as data (WPART-14): what a cell overlay and the look-ahead
//! cones are drawn from. A client's overlay, or an agent, turns these into pictures.

use euc_diagnostics::DebugDraw;
use euc_math::{DAabb, WorldPos};

use crate::hlod_runtime::has_content;
use crate::stats::CELL_STATES;
use crate::{lookahead_samples, CellId, CellState, LookaheadSample, PlannerSource, WorldPartition};

/// One cell as the overlay shows it.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct DebugCell {
    pub cell: CellId,
    /// The cell's bounds on the ground, between its content's lowest and highest points.
    pub bounds: DAabb,
    pub state: CellState,
    /// The planner wants the cell.
    pub wanted: bool,
    /// The cell is released but kept active until its proxy is on screen.
    pub held: bool,
    /// How far the cell's own HLOD proxy has faded in; 0 when it has none or it is hidden.
    pub proxy_opacity: f32,
    /// The cell has content of its own, not only a proxy.
    pub has_content: bool,
}

/// One look-ahead sample of one source at one level.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct DebugLookahead {
    /// Index of the source in the list given.
    pub source: usize,
    pub level: u8,
    pub sample: LookaheadSample,
    /// The level's load radius at this sample, with the sample's spread.
    pub radius_m: f32,
}

impl<B: AsRef<[u8]>> WorldPartition<B> {
    /// Every cell the partition is doing anything with, ascending by id: each cell that is
    /// wanted or not yet back at rest, and each cell whose proxy is being drawn.
    pub fn debug_cells(&self, out: &mut Vec<DebugCell>) {
        out.clear();
        let manifest = self.manifest();
        let grid = manifest.grid();
        let streamer = self.streamer();
        let mut cells: Vec<(CellId, CellState)> = Vec::new();
        for state in CELL_STATES {
            cells.extend(streamer.cells_in_state(state).map(|cell| (cell, state)));
        }
        for draw in self.hlod().shown() {
            if !cells.iter().any(|(cell, _)| *cell == draw.cell) {
                cells.push((draw.cell, streamer.state(draw.cell)));
            }
        }
        cells.sort_by_key(|(cell, _)| *cell);
        for (cell, state) in cells {
            let record = manifest.find(cell);
            let bounds = match &record {
                Some(record) => {
                    let mut bounds = cell.bounds(grid);
                    bounds.min.0.y = f64::from(record.min_y);
                    bounds.max.0.y = f64::from(record.max_y);
                    bounds
                }
                None => cell.bounds(grid),
            };
            out.push(DebugCell {
                cell,
                bounds,
                state,
                wanted: streamer.is_wanted(cell),
                held: self.hlod().holds(cell),
                proxy_opacity: self.hlod().opacity(cell),
                has_content: record.is_some_and(|record| has_content(manifest, &record)),
            });
        }
    }

    /// The look-ahead samples the planner takes for `sources`, level by level: where each
    /// source is expected to be, and how far around that point cells are wanted.
    pub fn debug_lookahead(&self, sources: &[PlannerSource], out: &mut Vec<DebugLookahead>) {
        out.clear();
        let grid = self.manifest().grid();
        let config = self.planner().config();
        let mut samples = Vec::new();
        for (index, source) in sources.iter().enumerate() {
            for level in 0..grid.levels {
                let radius = config.load_radius_m[usize::from(level)];
                if !radius.is_finite() || radius < 0.0 {
                    continue;
                }
                lookahead_samples(source, config, grid.cell_size_m(level), &mut samples);
                out.extend(samples.iter().map(|sample| DebugLookahead {
                    source: index,
                    level,
                    sample: *sample,
                    radius_m: radius * source.radius_scale.max(0.0) + sample.spread_m,
                }));
            }
        }
    }
}

/// Draws each cell's outline on the ground as four lines, in metres from `origin` (the
/// partition's local origin). A held cell also gets its two diagonals. Cells whose corners
/// are too far from the origin for `f32` to hold are left out.
pub fn draw_debug_cells(cells: &[DebugCell], origin: WorldPos, draw: &mut DebugDraw) {
    let near = |pos: WorldPos| {
        (pos.0.x - origin.0.x).abs() <= f64::from(WorldPos::MAX_LOCAL_RANGE) * 16.0
            && (pos.0.z - origin.0.z).abs() <= f64::from(WorldPos::MAX_LOCAL_RANGE) * 16.0
    };
    for cell in cells {
        let (min, max) = (cell.bounds.min, cell.bounds.max);
        if !(near(min) && near(max)) {
            continue;
        }
        let y = min.0.y;
        let corner = |x: f64, z: f64| WorldPos(euc_math::DVec3::new(x, y, z)).relative_to(origin);
        let corners = [
            corner(min.0.x, min.0.z),
            corner(max.0.x, min.0.z),
            corner(max.0.x, max.0.z),
            corner(min.0.x, max.0.z),
        ];
        for i in 0..4 {
            draw.line(corners[i], corners[(i + 1) % 4]);
        }
        if cell.held {
            draw.line(corners[0], corners[2]);
            draw.line(corners[1], corners[3]);
        }
    }
}
