//! Erosion of the authored sources (TERR-25): thermal and hydraulic, as a brush op
//! ([`BrushOp::Erode`](crate::BrushOp::Erode)) and as a whole-rectangle edit
//! ([`TerrainEdit::Erode`](crate::TerrainEdit::Erode)).
//!
//! An erosion runs on one lattice over its rectangle: the fine-lattice points at the spacing of
//! the finest tile it touches. A point a tile holds starts at its owner's height (the cook's
//! edge rule), a point between a standard tile's samples on that tile's bilinear surface, and a
//! point no tile covers is absent and acts as a wall. The rectangle's edge is closed, so
//! nothing crosses it: material is kept and nothing outside changes. Each sample then takes
//! `start + weight × (eroded − start)` in every tile that holds it, so tile edges agree; a
//! sample whose change is zero keeps its bits.
//!
//! The kernels are the models of procgen's `terrain.erode_thermal@1` and
//! `terrain.erode_hydraulic@1` (talus slides; the virtual pipe model of Mei, Decaudin and Hu,
//! 2007), in `f32` with only add, multiply, divide and square root, in a fixed order, so every
//! machine gets the same bits. They are terrain's own: procgen depends on terrain, not the
//! other way round (module spec, Dependencies), and an edit's erosion must not change when a
//! procgen node's version does.

use std::collections::BTreeMap;

use euc_world::CellId;

use crate::{SourceSet, SourceTile, TerrainCookError, FINE, MAX_SOURCE_HEIGHT_M};

/// The most iterations one erosion runs.
pub const MAX_EROSION_ITERATIONS: u16 = 256;
/// The most lattice points one erosion simulates: 1,025², 8 × 8 standard tiles edge to edge.
pub const MAX_EROSION_SAMPLES: usize = 1025 * 1025;
/// The steepest talus a thermal erosion accepts, as rise over run.
pub const MAX_TALUS_SLOPE: f32 = 16.0;
/// The heaviest rain a hydraulic erosion accepts, in metres of water a second.
pub const MAX_RAIN_M_PER_S: f32 = 1.0;

/// How an erosion weathers the ground.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Erosion {
    /// Ground steeper than `talus_slope` (rise over run) slides to its four side neighbours, an
    /// eighth of the excess an iteration each, until it holds.
    Thermal { iterations: u16, talus_slope: f32 },
    /// Rain of `rain_m_per_s` runs downhill for `iterations` steps of 0.05 s, picks up soil
    /// where it runs fast and drops it where it slows; what the water still carries at the end
    /// settles where it is.
    Hydraulic { iterations: u16, rain_m_per_s: f32 },
}

impl Erosion {
    pub fn iterations(&self) -> u16 {
        match *self {
            Erosion::Thermal { iterations, .. } | Erosion::Hydraulic { iterations, .. } => {
                iterations
            }
        }
    }

    /// Why the parameters are refused, if they are.
    pub(crate) fn check(&self) -> Result<(), &'static str> {
        if !(1..=MAX_EROSION_ITERATIONS).contains(&self.iterations()) {
            return Err("an erosion runs 1 to 256 iterations");
        }
        match *self {
            Erosion::Thermal { talus_slope, .. }
                if !(0.0..=MAX_TALUS_SLOPE).contains(&talus_slope) =>
            {
                Err("the talus slope is not 0 to 16")
            }
            Erosion::Hydraulic { rain_m_per_s, .. }
                if !(0.0..=MAX_RAIN_M_PER_S).contains(&rain_m_per_s) =>
            {
                Err("the rain is not 0 to 1 m/s")
            }
            _ => Ok(()),
        }
    }
}

/// Erosion of every point in a rectangle on the ground, weighed by `strength`: one undoable
/// edit.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct ErodeRegion {
    /// The rectangle's lower `x, z` corner, world metres.
    pub min: [f64; 2],
    /// The rectangle's upper `x, z` corner, world metres.
    pub max: [f64; 2],
    pub erosion: Erosion,
    /// 0 to 1: how far each sample moves from where it was towards where the erosion took it.
    pub strength: f32,
}

/// The lattice an erosion runs on: `nx × ny` fine-lattice points `step` apart from `(px0,
/// py0)`.
pub(crate) struct Area {
    px0: i64,
    py0: i64,
    step: i64,
    pub(crate) nx: usize,
    pub(crate) ny: usize,
    /// World `x, z` of fine point `(0, 0)`.
    origin: [f64; 2],
    /// Metres per fine unit.
    fine_m: f64,
}

impl Area {
    /// World `x, z` of lattice point `(ix, iy)`.
    pub(crate) fn world(&self, ix: usize, iy: usize) -> [f64; 2] {
        [
            self.origin[0] + (self.px0 + ix as i64 * self.step) as f64 * self.fine_m,
            self.origin[1] + (self.py0 + iy as i64 * self.step) as f64 * self.fine_m,
        ]
    }

    /// The lattice indices along one axis (0 `x`, 1 `z`) within `[lo, hi]` world metres.
    pub(crate) fn span(&self, axis: usize, lo: f64, hi: f64) -> Option<(usize, usize)> {
        let (p0, n) = if axis == 0 {
            (self.px0, self.nx)
        } else {
            (self.py0, self.ny)
        };
        let unit = self.step as f64 * self.fine_m;
        let base = self.origin[axis] + p0 as f64 * self.fine_m;
        let a = ((lo - base) / unit).ceil().max(0.0);
        let b = ((hi - base) / unit).floor().min(n as f64 - 1.0);
        (a <= b).then_some((a as usize, b as usize))
    }
}

/// Erodes the sources over the rectangle `[min, max]` (world `x, z`). `weigh` fills each
/// lattice point's weight (row-major, `x` fastest, 0 to 1; it starts at 0). Returns the tiles
/// with a changed sample, changed.
pub(crate) fn erode_sources(
    sources: &SourceSet,
    min: [f64; 2],
    max: [f64; 2],
    erosion: Erosion,
    weigh: &mut dyn FnMut(&Area, &mut [f64]),
) -> Result<BTreeMap<CellId, SourceTile>, TerrainCookError> {
    let bad = TerrainCookError::BadEdit;
    erosion.check().map_err(bad)?;
    if !(min.iter().chain(&max).all(|v| v.is_finite()) && min[0] <= max[0] && min[1] <= max[1]) {
        return Err(bad(
            "the erosion's rectangle is not finite with min at most max",
        ));
    }
    let grid = *sources.grid();
    let Some(first) = sources.tiles.values().next() else {
        return Ok(BTreeMap::new());
    };
    let corner = first.cell.bounds(&grid).min.0;
    let leaf = grid.leaf_size_m;
    let origin = [
        corner.x - f64::from(first.cell.x()) * leaf,
        corner.z - f64::from(first.cell.y()) * leaf,
    ];
    let fine_m = leaf / FINE as f64;
    let side = i64::from(grid.cells_per_side(0)) * FINE;
    let to_fine = |v: f64, axis: usize| (v - origin[axis]) / fine_m;
    let (fx0, fx1) = (to_fine(min[0], 0), to_fine(max[0], 0));
    let (fy0, fy1) = (to_fine(min[1], 1), to_fine(max[1], 1));
    if fx1 < 0.0 || fy1 < 0.0 || fx0 > side as f64 || fy0 > side as f64 {
        return Ok(BTreeMap::new());
    }
    let clamp = |v: f64| v.clamp(0.0, side as f64) as i64;
    let (lo_x, hi_x) = (clamp(fx0.ceil()), clamp(fx1.floor()));
    let (lo_y, hi_y) = (clamp(fy0.ceil()), clamp(fy1.floor()));

    // The tiles that hold or cover a point of the rectangle, and the finest spacing among them.
    let mut touched: Vec<&SourceTile> = Vec::new();
    for cy in (lo_y - 1).div_euclid(FINE)..=hi_y.div_euclid(FINE) {
        for cx in (lo_x - 1).div_euclid(FINE)..=hi_x.div_euclid(FINE) {
            if let Some(tile) = sources.tile_at(cx, cy) {
                touched.push(tile);
            }
        }
    }
    let Some(finest) = touched.iter().map(|t| t.resolution).max() else {
        return Ok(BTreeMap::new());
    };
    let step = FINE / (i64::from(finest) - 1);
    let px0 = lo_x.div_euclid(step) * step + if lo_x.rem_euclid(step) == 0 { 0 } else { step };
    let py0 = lo_y.div_euclid(step) * step + if lo_y.rem_euclid(step) == 0 { 0 } else { step };
    let (px1, py1) = (hi_x.div_euclid(step) * step, hi_y.div_euclid(step) * step);
    if px1 < px0 || py1 < py0 {
        return Ok(BTreeMap::new());
    }
    let nx = ((px1 - px0) / step + 1) as usize;
    let ny = ((py1 - py0) / step + 1) as usize;
    if nx.saturating_mul(ny) > MAX_EROSION_SAMPLES {
        return Err(bad("the erosion covers more than 1,050,625 samples"));
    }
    let area = Area {
        px0,
        py0,
        step,
        nx,
        ny,
        origin,
        fine_m,
    };

    let mut start = vec![0.0f32; nx * ny];
    let mut present = vec![false; nx * ny];
    for iy in 0..ny {
        for ix in 0..nx {
            let (px, py) = (px0 + ix as i64 * step, py0 + iy as i64 * step);
            if let Some(h) = start_height(sources, px, py) {
                start[iy * nx + ix] = h;
                present[iy * nx + ix] = true;
            }
        }
    }
    let mut weight = vec![0.0f64; nx * ny];
    weigh(&area, &mut weight);
    if weight.iter().all(|w| *w <= 0.0) {
        return Ok(BTreeMap::new());
    }

    let lattice = Lattice {
        w: nx,
        h: ny,
        present,
        spacing_m: (step as f64 * fine_m) as f32,
    };
    let eroded = match erosion {
        Erosion::Thermal {
            iterations,
            talus_slope,
        } => lattice.thermal(&start, iterations, talus_slope),
        Erosion::Hydraulic {
            iterations,
            rain_m_per_s,
        } => lattice.hydraulic(&start, iterations, rain_m_per_s),
    };

    let max_h = f64::from(MAX_SOURCE_HEIGHT_M);
    let mut out = BTreeMap::new();
    for tile in touched {
        let n = usize::from(tile.resolution);
        let tile_step = FINE / (n as i64 - 1);
        let (bx, by) = (
            i64::from(tile.cell.x()) * FINE,
            i64::from(tile.cell.y()) * FINE,
        );
        let mut changed: Option<SourceTile> = None;
        for j in 0..n {
            let py = by + j as i64 * tile_step;
            if py < py0 || py > py1 {
                continue;
            }
            for i in 0..n {
                let px = bx + i as i64 * tile_step;
                if px < px0 || px > px1 {
                    continue;
                }
                let k = ((py - py0) / step) as usize * nx + ((px - px0) / step) as usize;
                let w = weight[k].clamp(0.0, 1.0);
                let change = w * (f64::from(eroded[k]) - f64::from(start[k]));
                if change == 0.0 {
                    continue;
                }
                let next = (f64::from(start[k]) + change).clamp(-max_h, max_h) as f32;
                let at = j * n + i;
                if next.to_bits() == tile.heights[at].to_bits() {
                    continue;
                }
                changed.get_or_insert_with(|| tile.clone()).heights[at] = next;
            }
        }
        if let Some(tile) = changed {
            out.insert(tile.cell, tile);
        }
    }
    Ok(out)
}

/// The starting height of fine point `(px, py)`: its owner's for a point a tile holds, the
/// covering tile's bilinear surface between a standard tile's samples, `None` where no tile
/// covers it.
fn start_height(sources: &SourceSet, px: i64, py: i64) -> Option<f32> {
    if let Some((owner, i, j)) = sources.point(px, py).holders[0] {
        return Some(owner.heights[j * usize::from(owner.resolution) + i]);
    }
    let (cx, cy) = (px.div_euclid(FINE), py.div_euclid(FINE));
    for (x, y) in [(cx, cy), (cx - 1, cy), (cx, cy - 1), (cx - 1, cy - 1)] {
        let Some(tile) = sources.tile_at(x, y) else {
            continue;
        };
        let (lx, ly) = (px - x * FINE, py - y * FINE);
        if !((0..=FINE).contains(&lx) && (0..=FINE).contains(&ly)) {
            continue;
        }
        let n = usize::from(tile.resolution);
        let step = FINE / (n as i64 - 1);
        let (i, j) = (
            (lx / step).min(n as i64 - 2) as usize,
            (ly / step).min(n as i64 - 2) as usize,
        );
        let tx = (lx - i as i64 * step) as f64 / step as f64;
        let ty = (ly - j as i64 * step) as f64 / step as f64;
        let h = |a: usize, b: usize| f64::from(tile.heights[b * n + a]);
        let bottom = h(i, j) + (h(i + 1, j) - h(i, j)) * tx;
        let top = h(i, j + 1) + (h(i + 1, j + 1) - h(i, j + 1)) * tx;
        return Some((bottom + (top - bottom) * ty) as f32);
    }
    None
}

/// Side neighbours in the kernels' order: −x, +x, −z, +z.
const SIDES: [(isize, isize); 4] = [(-1, 0), (1, 0), (0, -1), (0, 1)];

/// A closed grid of points; an absent point, like the space past the edge, is a wall.
struct Lattice {
    w: usize,
    h: usize,
    present: Vec<bool>,
    spacing_m: f32,
}

impl Lattice {
    /// The present neighbour of point `at` on `side`, if there is one.
    fn neighbour(&self, at: usize, side: usize) -> Option<usize> {
        let (x, z) = ((at % self.w) as isize, (at / self.w) as isize);
        let (dx, dz) = SIDES[side];
        let (nx, nz) = (x + dx, z + dz);
        if nx < 0 || nz < 0 || nx >= self.w as isize || nz >= self.h as isize {
            return None;
        }
        let other = nz as usize * self.w + nx as usize;
        self.present[other].then_some(other)
    }

    /// Talus erosion (procgen's `terrain.erode_thermal@1` model at a rate of one half).
    fn thermal(&self, start: &[f32], iterations: u16, talus_slope: f32) -> Vec<f32> {
        const RATE: f32 = 0.5 * 0.25;
        let talus = talus_slope * self.spacing_m;
        // What a point gains from one neighbour: from the neighbour's side the exact negative.
        let gain = |here: f32, there: f32| -> f32 {
            let diff = there - here;
            if diff > talus {
                RATE * (diff - talus)
            } else if diff < -talus {
                RATE * (diff + talus)
            } else {
                0.0
            }
        };
        let mut grid = start.to_vec();
        let mut next = grid.clone();
        for _ in 0..iterations {
            for at in 0..grid.len() {
                let here = grid[at];
                if !self.present[at] {
                    next[at] = here;
                    continue;
                }
                let mut moved = 0.0;
                for side in 0..4 {
                    if let Some(other) = self.neighbour(at, side) {
                        moved += gain(here, grid[other]);
                    }
                }
                // Nothing moved: keep the value's exact bits (−0 + 0 would become +0).
                next[at] = if moved == 0.0 { here } else { here + moved };
            }
            std::mem::swap(&mut grid, &mut next);
        }
        grid
    }

    /// The virtual pipe model (procgen's `terrain.erode_hydraulic@1` at its default rates).
    fn hydraulic(&self, start: &[f32], iterations: u16, rain: f32) -> Vec<f32> {
        const GRAVITY: f32 = 9.81;
        const DT: f32 = 0.05;
        const EVAPORATION: f32 = 0.05;
        const CAPACITY: f32 = 1.0;
        const EROSION: f32 = 0.3;
        const DEPOSITION: f32 = 0.3;
        const MIN_TILT: f32 = 0.01;
        const MAX_STEP_M: f32 = 0.25;
        let cell = self.spacing_m;
        let area = cell * cell;
        let flux_gain = DT * area * GRAVITY / cell;
        let keep = (1.0 - EVAPORATION * DT).max(0.0);
        let len = start.len();

        let mut bed = start.to_vec();
        let mut bed_after = bed.clone();
        let mut water = vec![0.0f32; len];
        let mut water_after = vec![0.0f32; len];
        let mut sediment = vec![0.0f32; len];
        let mut carried = vec![0.0f32; len];
        let mut discharge = vec![0.0f32; len];
        // Outflow to the −x, +x, −z and +z neighbours.
        let mut flux = vec![[0.0f32; 4]; len];

        for _ in 0..iterations {
            // 1. Rain.
            for (w, present) in water.iter_mut().zip(&self.present) {
                if *present {
                    *w += rain * DT;
                }
            }
            // 2. Outflow: grows with the drop of the water surface, never more than the point
            // holds. No pipe leads to a wall.
            for at in 0..len {
                if !self.present[at] {
                    continue;
                }
                let surface = bed[at] + water[at];
                let mut out = [0.0f32; 4];
                for (side, slot) in out.iter_mut().enumerate() {
                    if let Some(other) = self.neighbour(at, side) {
                        let there = bed[other] + water[other];
                        *slot = non_negative(flux[at][side] + flux_gain * (surface - there));
                    }
                }
                let total = out[0] + out[1] + out[2] + out[3];
                let held = water[at] * area;
                let scale = if total * DT > held {
                    held / (total * DT)
                } else {
                    1.0
                };
                for side in 0..4 {
                    flux[at][side] = out[side] * scale;
                }
            }
            // 3. Water moves; 4. the discharge (speed times depth) through each point.
            for at in 0..len {
                if !self.present[at] {
                    continue;
                }
                // What arrives from each side: the neighbour's pipe pointing back here.
                let from = |side: usize, back: usize| -> f32 {
                    self.neighbour(at, side).map_or(0.0, |o| flux[o][back])
                };
                let (from_left, from_right) = (from(0, 1), from(1, 0));
                let (from_up, from_down) = (from(2, 3), from(3, 2));
                let [to_left, to_right, to_up, to_down] = flux[at];
                let inflow = from_left + from_right + from_up + from_down;
                let outflow = to_left + to_right + to_up + to_down;
                let before = water[at];
                let after = non_negative(before + DT * (inflow - outflow) / area);
                water_after[at] = after;
                let mean = 0.5 * (before + after);
                let (vx, vz) = if mean > 1.0e-6 {
                    (
                        0.5 * (from_left - to_left + to_right - from_right) / (cell * mean),
                        0.5 * (from_up - to_up + to_down - from_down) / (cell * mean),
                    )
                } else {
                    (0.0, 0.0)
                };
                discharge[at] = (vx * vx + vz * vz).sqrt() * mean;
            }
            // 5. Erode or deposit toward what the water can carry.
            for at in 0..len {
                if !self.present[at] {
                    bed_after[at] = bed[at];
                    carried[at] = 0.0;
                    continue;
                }
                let b = |side: usize| self.neighbour(at, side).map_or(bed[at], |o| bed[o]);
                let gx = (b(1) - b(0)) / (2.0 * cell);
                let gz = (b(3) - b(2)) / (2.0 * cell);
                let slope = gx * gx + gz * gz;
                let tilt = (slope / (1.0 + slope)).sqrt().max(MIN_TILT);
                let can_carry = CAPACITY * tilt * discharge[at];
                let has = sediment[at];
                let change = if can_carry > has {
                    (EROSION * (can_carry - has)).min(MAX_STEP_M)
                } else {
                    (DEPOSITION * (can_carry - has)).max(-MAX_STEP_M)
                };
                bed_after[at] = bed[at] - change;
                carried[at] = has + change;
            }
            // 6. Sediment rides the water: the share of a point's water that leaves through a
            // pipe takes the same share of its sediment, so none is lost.
            let share = |at: usize, side: usize| -> f32 {
                let held = water[at] * area;
                if held > 0.0 {
                    (flux[at][side] * DT / held).min(1.0)
                } else {
                    0.0
                }
            };
            for at in 0..len {
                if !self.present[at] {
                    sediment[at] = 0.0;
                    continue;
                }
                let leaves = (share(at, 0) + share(at, 1) + share(at, 2) + share(at, 3)).min(1.0);
                let mut arrives = 0.0;
                for (side, back) in [(0, 1), (1, 0), (2, 3), (3, 2)] {
                    if let Some(o) = self.neighbour(at, side) {
                        arrives += carried[o] * share(o, back);
                    }
                }
                sediment[at] = carried[at] * (1.0 - leaves) + arrives;
            }
            // 7. Evaporation.
            for (w, after) in water.iter_mut().zip(&water_after) {
                *w = after * keep;
            }
            std::mem::swap(&mut bed, &mut bed_after);
        }
        // What the water still carries settles where it is.
        for ((b, s), present) in bed.iter_mut().zip(&sediment).zip(&self.present) {
            if *present && *s != 0.0 {
                *b += s;
            }
        }
        bed
    }
}

/// `v` where it is above zero, else `+0.0` (NaN included). `f32::max(v, 0.0)` leaves the sign
/// of a zero result to the platform, so water and flux use this, and a zero is `+0.0` on every
/// machine (TERR-36).
fn non_negative(v: f32) -> f32 {
    if v > 0.0 {
        v
    } else {
        0.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lattice(w: usize, h: usize) -> Lattice {
        Lattice {
            w,
            h,
            present: vec![true; w * h],
            spacing_m: 1.0,
        }
    }

    fn total(v: &[f32]) -> f64 {
        v.iter().map(|h| f64::from(*h)).sum()
    }

    #[test]
    fn thermal_relaxes_a_spike_to_the_talus_and_keeps_the_material() {
        let l = lattice(17, 17);
        let mut start = vec![0.0f32; 17 * 17];
        start[8 * 17 + 8] = 40.0;
        let out = l.thermal(&start, 256, 1.0);
        assert!((total(&out) - total(&start)).abs() < 1e-3);
        for at in 0..out.len() {
            for side in 0..4 {
                if let Some(o) = l.neighbour(at, side) {
                    assert!(out[at] - out[o] <= 1.0 + 1e-3, "{} {}", out[at], out[o]);
                }
            }
        }
        assert!(out[8 * 17 + 8] < 10.0);
    }

    #[test]
    fn thermal_on_ground_within_the_talus_keeps_every_bit() {
        let l = lattice(9, 9);
        let start: Vec<f32> = (0..81).map(|k| (k % 9) as f32 * 0.5 - 0.0).collect();
        assert_eq!(l.thermal(&start, 16, 0.6), start);
    }

    #[test]
    fn hydraulic_carves_a_cone_and_keeps_the_material() {
        let n = 33;
        let l = Lattice {
            w: n,
            h: n,
            present: vec![true; n * n],
            spacing_m: 2.0,
        };
        let c = (n / 2) as f32;
        let start: Vec<f32> = (0..n * n)
            .map(|k| {
                let (x, z) = ((k % n) as f32 - c, (k / n) as f32 - c);
                (20.0 - (x * x + z * z).sqrt() * 1.5).max(0.0)
            })
            .collect();
        let out = l.hydraulic(&start, 96, 0.05);
        assert!((total(&out) - total(&start)).abs() < total(&start) * 1e-4);
        assert_ne!(out, start);
        // The flanks lose soil and the foot gains it.
        let lost: f64 = (0..n * n)
            .filter(|k| start[*k] > 5.0)
            .map(|k| f64::from(start[k] - out[k]))
            .sum();
        assert!(lost > 0.0, "lost {lost}");
    }

    #[test]
    fn an_absent_point_is_a_wall_and_never_changes() {
        let mut l = lattice(9, 9);
        l.present[4 * 9 + 5] = false;
        let mut start = vec![0.0f32; 81];
        start[4 * 9 + 4] = 20.0;
        start[4 * 9 + 5] = 99.0;
        let thermal = l.thermal(&start, 64, 0.5);
        assert_eq!(thermal[4 * 9 + 5], 99.0);
        let hydraulic = l.hydraulic(&start, 32, 0.1);
        assert_eq!(hydraulic[4 * 9 + 5], 99.0);
        let kept = |v: &[f32]| total(v) - 99.0;
        assert!((kept(&thermal) - 20.0).abs() < 1e-3);
        assert!((kept(&hydraulic) - 20.0).abs() < 1e-2);
    }

    #[test]
    fn parameters_out_of_range_are_refused() {
        let ok = Erosion::Thermal {
            iterations: 8,
            talus_slope: 1.0,
        };
        assert!(ok.check().is_ok());
        for bad in [
            Erosion::Thermal {
                iterations: 0,
                talus_slope: 1.0,
            },
            Erosion::Thermal {
                iterations: 257,
                talus_slope: 1.0,
            },
            Erosion::Thermal {
                iterations: 8,
                talus_slope: f32::NAN,
            },
            Erosion::Thermal {
                iterations: 8,
                talus_slope: 17.0,
            },
            Erosion::Hydraulic {
                iterations: 8,
                rain_m_per_s: -0.1,
            },
            Erosion::Hydraulic {
                iterations: 8,
                rain_m_per_s: f32::INFINITY,
            },
        ] {
            assert!(bad.check().is_err(), "{bad:?}");
        }
    }
}
